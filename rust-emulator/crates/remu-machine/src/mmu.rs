//! Guest virtual-address translation for host-side emulation helpers.
//!
//! The VMM occasionally needs to read guest memory at a *virtual* address that
//! the guest CPU itself would translate (for example the IDT while delivering an
//! interrupt, or the interrupt stack). This module walks the guest's x86-64 page
//! tables over a physical-memory reader.
//!
//! It supports 4-level and 5-level paging, 4 KiB, 2 MiB and 1 GiB pages, and
//! reports non-present or non-canonical addresses as `None`.

use remu_core::{address::GuestAddress, error::Result};

/// Read access to the guest's physical address space.
pub trait PhysicalMemoryReader {
    /// Copies `buffer.len()` bytes starting at `gpa`.
    fn read_physical(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()>;
}

/// Physical-address bits valid in a page-table entry (52-bit physical width).
const PHYSICAL_ADDRESS_MASK: u64 = 0x000F_FFFF_FFFF_F000;
/// 1 GiB page mask.
const ONE_GIB_MASK: u64 = 0x000F_FFFF_C000_0000;
/// 2 MiB page mask.
const TWO_MIB_MASK: u64 = 0x000F_FFFF_FFE0_0000;
/// Present bit in a page-table entry.
const PRESENT: u64 = 1 << 0;
/// Page-size bit in a page-directory entry.
const PAGE_SIZE: u64 = 1 << 7;

/// Translates `virtual_address` using the page tables rooted at `cr3`.
///
/// `five_level_paging` must reflect `CR4.LA57`. Returns `Ok(None)` when the
/// address is non-canonical or not mapped.
pub fn translate(
    memory: &dyn PhysicalMemoryReader,
    cr3: u64,
    virtual_address: u64,
    five_level_paging: bool,
) -> Result<Option<GuestAddress>> {
    if !is_canonical(virtual_address, five_level_paging) {
        return Ok(None);
    }

    let table = cr3 & PHYSICAL_ADDRESS_MASK;
    // (shift, large pages allowed at this level)
    let levels: [(u32, bool); 5] = [
        (48, false), // PML5
        (39, false), // PML4
        (30, true),  // PDPT: 1 GiB pages
        (21, true),  // PD: 2 MiB pages
        (12, false), // PT
    ];
    // With 4-level paging the PML5 level is skipped.
    let start = if five_level_paging { 0 } else { 1 };
    let mut table = table;

    for (level, allows_large_page) in levels.iter().skip(start).copied() {
        let index = (virtual_address >> level) & 0x1FF;
        let entry_address = table
            .checked_add(index * 8)
            .ok_or_else(|| remu_core::Error::invalid_config("page-table address overflow"))?;
        let entry = read_u64(memory, entry_address)?;

        if entry & PRESENT == 0 {
            return Ok(None);
        }
        if allows_large_page && entry & PAGE_SIZE != 0 {
            let (mask, offset_mask) = match level {
                30 => (ONE_GIB_MASK, 0x3FFF_FFFF),
                21 => (TWO_MIB_MASK, 0x1F_FFFF),
                _ => unreachable!("large pages are only valid at PDPT and PD levels"),
            };
            let base = entry & mask;
            return Ok(Some(GuestAddress::new(
                base + (virtual_address & offset_mask),
            )));
        }
        table = entry & PHYSICAL_ADDRESS_MASK;
    }

    Ok(Some(GuestAddress::new(table + (virtual_address & 0xFFF))))
}

/// Returns `true` if the address is canonical for the paging mode.
pub fn is_canonical(address: u64, five_level_paging: bool) -> bool {
    let sign_bit = if five_level_paging { 56 } else { 47 };
    let upper = address >> (sign_bit + 1);
    let sign = (address >> sign_bit) & 1;
    if sign == 1 {
        upper == u64::MAX >> (sign_bit + 1)
    } else {
        upper == 0
    }
}

fn read_u64(memory: &dyn PhysicalMemoryReader, address: u64) -> Result<u64> {
    let mut bytes = [0u8; 8];
    memory.read_physical(GuestAddress::new(address), &mut bytes)?;
    Ok(u64::from_le_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use remu_core::error::Error;

    /// Flat 1 MiB physical memory used as a synthetic page-table store.
    struct TestMemory {
        data: Vec<u8>,
    }

    impl TestMemory {
        fn new() -> Self {
            Self {
                data: vec![0u8; 0x10_0000],
            }
        }

        fn write_u64(&mut self, address: u64, value: u64) {
            let offset = address as usize;
            self.data[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
    }

    impl PhysicalMemoryReader for TestMemory {
        fn read_physical(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()> {
            let start = gpa.raw() as usize;
            let end = start + buffer.len();
            if end > self.data.len() {
                return Err(Error::UnmappedGuestMemory {
                    gpa,
                    size: buffer.len() as u64,
                });
            }
            buffer.copy_from_slice(&self.data[start..end]);
            Ok(())
        }
    }

    const CR3: u64 = 0x1000;

    fn primitive_tables() -> TestMemory {
        let mut memory = TestMemory::new();
        memory.write_u64(CR3, 0x2000 | PRESENT); // PML4[0] -> PDPT
        memory.write_u64(0x2000, 0x3000 | PRESENT); // PDPT[0] -> PD
        memory
    }

    #[test]
    fn walks_a_four_kib_page() {
        let mut memory = primitive_tables();
        memory.write_u64(0x3000, 0x4000 | PRESENT); // PD[0] -> PT
        memory.write_u64(0x4000 + 511 * 8, 0x9000 | PRESENT); // PT[511] -> phys 0x9000
        let va = 0x1FF005; // PML4 0, PDPT 0, PD 0, PT 511, offset 5
        assert_eq!(
            translate(&memory, CR3, va, false).unwrap(),
            Some(GuestAddress::new(0x9005))
        );
    }

    #[test]
    fn walks_a_two_mib_page() {
        let mut memory = primitive_tables();
        memory.write_u64(0x3000 + 2 * 8, 0x40_0000 | PRESENT | PAGE_SIZE);
        assert_eq!(
            translate(&memory, CR3, 0x40_0123, false).unwrap(),
            Some(GuestAddress::new(0x40_0123))
        );
    }

    #[test]
    fn walks_a_one_gib_page() {
        let mut memory = TestMemory::new();
        memory.write_u64(CR3, 0x2000 | PRESENT);
        memory.write_u64(0x2000 + 8, 0x4000_0000 | PRESENT | PAGE_SIZE);
        assert_eq!(
            translate(&memory, CR3, 0x4000_0123, false).unwrap(),
            Some(GuestAddress::new(0x4000_0123))
        );
    }

    #[test]
    fn not_present_returns_none() {
        let memory = primitive_tables();
        assert_eq!(translate(&memory, CR3, 0x1234, false).unwrap(), None);
    }

    #[test]
    fn non_canonical_returns_none() {
        let memory = primitive_tables();
        let high = 0x0001_0000_0000_0000;
        assert!(!is_canonical(high, false));
        assert!(is_canonical(high, true));
        assert_eq!(translate(&memory, CR3, high, false).unwrap(), None);
        // Canonical in 5-level mode, but unmapped in these primitive tables.
        assert_eq!(translate(&memory, CR3, high, true).unwrap(), None);
        // Negative addresses are canonical in 4-level mode.
        assert!(is_canonical(u64::MAX - 0xFFF, false));
        assert!(is_canonical(0xFFFF_8000_0000_0000, false));
    }

    #[test]
    fn five_level_paging_uses_the_pml5_entry() {
        let mut memory = TestMemory::new();
        let va = (1u64 << 48) | 0x1234;
        memory.write_u64(CR3 + 8, 0x2000 | PRESENT); // PML5[1] -> PML4
        memory.write_u64(0x2000, 0x3000 | PRESENT); // PML4[0] -> PDPT
        memory.write_u64(0x3000, 0x4000 | PRESENT); // PDPT[0] -> PD
        memory.write_u64(0x4000, 0x60_0000 | PRESENT | PAGE_SIZE); // PD[0] 2 MiB
        assert_eq!(
            translate(&memory, CR3, va, true).unwrap(),
            Some(GuestAddress::new(0x60_1234))
        );
    }
}
