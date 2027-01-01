//! Minimal ACPI firmware tables for the remu virtual platform.
//!
//! The tables exist so that Linux can discover the ACPI PM timer at
//! [`remu_devices::acpi_pm::PM_TIMER_PORT`], which it uses as a jitter-immune
//! reference for TSC calibration. They are intentionally small:
//!
//! - `RSDP` at [`RSDP_ADDRESS`] (revision 2, both checksums),
//! - `RSDT` and `XSDT` pointing at the `FADT`,
//! - `FADT` (revision 2) describing the PM1 event/control blocks, the PM timer,
//!   the `FACS` and the `DSDT`,
//! - a minimal `FACS`,
//! - an empty `DSDT` (no AML objects).
//!
//! The MADT lists enabled xAPIC IDs and a single I/O APIC. All tables live in the reserved firmware window
//! `0xF0000..0x100000`, which the e820 map marks reserved.

use remu_core::{address::GuestAddress, error::Result, hypervisor::VirtualMachine};
use remu_devices::acpi_pm::{PM1_CONTROL_PORT, PM1_STATUS_PORT, PM_TIMER_PORT};

/// Address of the ACPI RSDP (root pointer).
pub const RSDP_ADDRESS: u64 = 0x000F_0000;
/// Address of the RSDT.
pub const RSDT_ADDRESS: u64 = 0x000F_0040;
/// Address of the XSDT.
pub const XSDT_ADDRESS: u64 = 0x000F_0080;
/// Address of the FADT (244 bytes, ending at 0xF01B4).
pub const FADT_ADDRESS: u64 = 0x000F_00C0;
/// Address of the FACS.
pub const FACS_ADDRESS: u64 = 0x000F_0200;
/// Address of the DSDT.
pub const DSDT_ADDRESS: u64 = 0x000F_0280;
/// Address of the MADT.
pub const MADT_ADDRESS: u64 = 0x000F_0300;
/// Base address of the local APIC MMIO page (emulated by WHPX).
pub const LOCAL_APIC_ADDRESS: u32 = 0xFEE0_0000;
/// Base address of the I/O APIC MMIO page (emulated by remu).
pub const IO_APIC_ADDRESS: u32 = 0xFEC0_0000;

/// Firmware window reserved for ACPI tables.
pub const FIRMWARE_WINDOW: (u64, u64) = (0x000F_0000, 0x0010_0000);

/// ACPI 2.0 FADT length.
const FADT_LENGTH: usize = 244;
/// FACS length.
const FACS_LENGTH: usize = 64;
/// SCI interrupt used by the platform (no GPE events are wired).
const SCI_INTERRUPT: u16 = 9;

/// The generated ACPI table set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcpiTables {
    /// RSDP blob.
    pub rsdp: Vec<u8>,
    /// RSDT blob.
    pub rsdt: Vec<u8>,
    /// XSDT blob.
    pub xsdt: Vec<u8>,
    /// FADT blob.
    pub fadt: Vec<u8>,
    /// FACS blob.
    pub facs: Vec<u8>,
    /// DSDT blob.
    pub dsdt: Vec<u8>,
    /// MADT blob.
    pub madt: Vec<u8>,
}

impl AcpiTables {
    /// Builds the table set.
    pub fn build() -> Self {
        Self::tables(1)
    }

    /// Derive MADT processor IDs from the validated partition count.
    pub fn for_processors(count: u32) -> Result<Self> {
        let n = remu_core::hypervisor::VmConfig::new()
            .with_processor_count(count)
            .validate_processor_count()?;
        Ok(Self::tables(n as usize))
    }
    fn tables(n: usize) -> Self {
        let fadt = build_fadt();
        let madt = build_madt(n);
        let rsdt = build_rsdt(&[FADT_ADDRESS, MADT_ADDRESS]);
        let xsdt = build_xsdt(&[FADT_ADDRESS, MADT_ADDRESS]);
        let rsdp = build_rsdp();
        let facs = build_facs();
        let dsdt = build_empty_dsdt();
        Self {
            rsdp,
            rsdt,
            xsdt,
            fadt,
            facs,
            dsdt,
            madt,
        }
    }

    /// Loads every table into guest memory at its fixed address.
    pub fn load(&self, vm: &mut dyn VirtualMachine) -> Result<()> {
        vm.write_memory(GuestAddress::new(RSDP_ADDRESS), &self.rsdp)?;
        vm.write_memory(GuestAddress::new(RSDT_ADDRESS), &self.rsdt)?;
        vm.write_memory(GuestAddress::new(XSDT_ADDRESS), &self.xsdt)?;
        vm.write_memory(GuestAddress::new(FADT_ADDRESS), &self.fadt)?;
        vm.write_memory(GuestAddress::new(FACS_ADDRESS), &self.facs)?;
        vm.write_memory(GuestAddress::new(DSDT_ADDRESS), &self.dsdt)?;
        vm.write_memory(GuestAddress::new(MADT_ADDRESS), &self.madt)?;
        Ok(())
    }

    /// All placed tables as `(address, bytes)` pairs.
    pub fn placed_tables(&self) -> [(u64, &[u8]); 7] {
        [
            (RSDP_ADDRESS, &self.rsdp),
            (RSDT_ADDRESS, &self.rsdt),
            (XSDT_ADDRESS, &self.xsdt),
            (FADT_ADDRESS, &self.fadt),
            (FACS_ADDRESS, &self.facs),
            (DSDT_ADDRESS, &self.dsdt),
            (MADT_ADDRESS, &self.madt),
        ]
    }
}

/// Builds a 36-byte ACPI table header.
fn table_header(signature: &[u8; 4], length: usize, revision: u8) -> Vec<u8> {
    let mut table = vec![0u8; length];
    table[0..4].copy_from_slice(signature);
    table[4..8].copy_from_slice(&(length as u32).to_le_bytes());
    table[8] = revision;
    // checksum at 9, filled later
    table[10..16].copy_from_slice(b"REMU  ");
    table[16..24].copy_from_slice(b"REMUACPI");
    table[24..28].copy_from_slice(&1u32.to_le_bytes());
    table[28..32].copy_from_slice(b"REMU");
    table[32..36].copy_from_slice(&1u32.to_le_bytes());
    table
}

/// Computes the 8-bit checksum that makes `bytes` sum to zero.
fn checksum(bytes: &[u8]) -> u8 {
    (0u8).wrapping_sub(bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)))
}

fn write_u32(buffer: &mut [u8], offset: usize, value: u32) {
    buffer[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn write_u64(buffer: &mut [u8], offset: usize, value: u64) {
    buffer[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn write_u16(buffer: &mut [u8], offset: usize, value: u16) {
    buffer[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

/// Writes a generic address structure (ACPI 2.0).
fn write_gas(buffer: &mut [u8], offset: usize, address: u64, bit_width: u8, access_width: u8) {
    buffer[offset] = 1; // address space: system I/O
    buffer[offset + 1] = bit_width;
    buffer[offset + 2] = 0; // bit offset
    buffer[offset + 3] = access_width;
    buffer[offset + 4..offset + 12].copy_from_slice(&address.to_le_bytes());
}

fn build_rsdp() -> Vec<u8> {
    let mut rsdp = vec![0u8; 36];
    rsdp[0..8].copy_from_slice(b"RSD PTR ");
    rsdp[9..15].copy_from_slice(b"REMU  ");
    rsdp[15] = 2; // ACPI 2.0+
    write_u32(&mut rsdp, 16, RSDT_ADDRESS as u32);
    write_u32(&mut rsdp, 20, 36);
    write_u64(&mut rsdp, 24, XSDT_ADDRESS);
    rsdp[8] = checksum(&rsdp[0..20]);
    rsdp[32] = checksum(&rsdp[0..36]);
    rsdp
}

fn build_rsdt(tables: &[u64]) -> Vec<u8> {
    let length = 36 + tables.len() * 4;
    let mut rsdt = table_header(b"RSDT", length, 1);
    for (index, address) in tables.iter().enumerate() {
        write_u32(&mut rsdt, 36 + index * 4, *address as u32);
    }
    rsdt[9] = checksum(&rsdt);
    rsdt
}

fn build_xsdt(tables: &[u64]) -> Vec<u8> {
    let length = 36 + tables.len() * 8;
    let mut xsdt = table_header(b"XSDT", length, 1);
    for (index, address) in tables.iter().enumerate() {
        write_u64(&mut xsdt, 36 + index * 8, *address);
    }
    xsdt[9] = checksum(&xsdt);
    xsdt
}

/// Builds a minimal MADT: one enabled BSP local APIC and one I/O APIC.
///
/// No interrupt-source overrides are emitted, so ISA IRQ `n` maps to GSI `n`
/// on this platform (the machine wires its devices accordingly).
fn build_madt(n: usize) -> Vec<u8> {
    let io = 44 + 8 * n;
    let mut madt = table_header(b"APIC", io + 12, 4);
    write_u32(&mut madt, 36, LOCAL_APIC_ADDRESS);
    for id in 0..n {
        let off = 44 + 8 * id;
        madt[off..off + 4].copy_from_slice(&[0, 8, id as u8, id as u8]);
        write_u32(&mut madt, off + 4, 1);
    }
    // Existing IOAPIC ID 0, GSI base 0, no source overrides.
    madt[io] = 1;
    madt[io + 1] = 12;
    write_u32(&mut madt, io + 4, IO_APIC_ADDRESS);
    madt[9] = checksum(&madt);
    madt
}

fn build_fadt() -> Vec<u8> {
    let mut fadt = table_header(b"FACP", FADT_LENGTH, 2);
    // Firmware ACPI control structure and DSDT.
    write_u32(&mut fadt, 36, FACS_ADDRESS as u32);
    write_u32(&mut fadt, 40, DSDT_ADDRESS as u32);
    fadt[45] = 0; // preferred PM profile: unspecified
    write_u16(&mut fadt, 46, SCI_INTERRUPT);
    // smi_cmd / acpi_enable / acpi_disable stay zero: the platform is always
    // in ACPI mode and has no SMI.

    // Legacy PM register blocks.
    write_u32(&mut fadt, 56, u32::from(PM1_STATUS_PORT));
    write_u32(&mut fadt, 64, u32::from(PM1_CONTROL_PORT));
    write_u32(&mut fadt, 76, u32::from(PM_TIMER_PORT));
    fadt[88] = 4; // PM1 event block length
    fadt[89] = 2; // PM1 control block length
    fadt[91] = 4; // PM timer length

    // ACPI 2.0 extended addresses (struct acpi_table_fadt offsets).
    write_u64(&mut fadt, 140, DSDT_ADDRESS);
    write_gas(&mut fadt, 148, u64::from(PM1_STATUS_PORT), 32, 3);
    write_gas(&mut fadt, 172, u64::from(PM1_CONTROL_PORT), 16, 2);
    write_gas(&mut fadt, 208, u64::from(PM_TIMER_PORT), 32, 3);

    fadt[9] = checksum(&fadt);
    fadt
}

fn build_facs() -> Vec<u8> {
    let mut facs = vec![0u8; FACS_LENGTH];
    facs[0..4].copy_from_slice(b"FACS");
    write_u32(&mut facs, 4, FACS_LENGTH as u32);
    facs[8] = 0; // version
    facs
}

fn build_empty_dsdt() -> Vec<u8> {
    let mut dsdt = table_header(b"DSDT", 36, 2);
    dsdt[9] = checksum(&dsdt);
    dsdt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn madt_matches_partition_and_preserves_single_cpu() {
        assert!(AcpiTables::for_processors(3).is_err());
        for n in [1, 2, 4] {
            let tables = AcpiTables::for_processors(n).unwrap();
            let m = &tables.madt;
            if n == 1 {
                assert_eq!(*m, AcpiTables::build().madt);
            }
            assert_eq!(m.len(), 56 + 8 * n as usize);
            assert_eq!(&m[4..8], &(56 + 8 * n).to_le_bytes());
            assert!(table_checksum_ok(m));
            for id in 0..n as u8 {
                let off = 44 + 8 * usize::from(id);
                assert_eq!(&m[off..off + 8], &[0, 8, id, id, 1, 0, 0, 0]);
            }
            assert_eq!(
                &m[m.len() - 12..],
                &[1, 12, 0, 0, 0, 0, 0xc0, 0xfe, 0, 0, 0, 0]
            );
        }
    }
    fn table_checksum_ok(table: &[u8]) -> bool {
        table.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) == 0
    }

    #[test]
    fn rsdp_is_valid_and_points_at_both_root_tables() {
        let tables = AcpiTables::build();
        let rsdp = &tables.rsdp;
        assert_eq!(&rsdp[0..8], b"RSD PTR ");
        assert_eq!(rsdp[15], 2);
        assert_eq!(checksum(&rsdp[0..20]), 0);
        assert_eq!(checksum(rsdp), 0);
        assert_eq!(
            u32::from_le_bytes(rsdp[16..20].try_into().unwrap()),
            RSDT_ADDRESS as u32
        );
        assert_eq!(
            u64::from_le_bytes(rsdp[24..32].try_into().unwrap()),
            XSDT_ADDRESS
        );
    }

    #[test]
    fn root_tables_reference_the_fadt_and_madt() {
        let tables = AcpiTables::build();
        assert_eq!(&tables.rsdt[0..4], b"RSDT");
        assert_eq!(
            u32::from_le_bytes(tables.rsdt[36..40].try_into().unwrap()),
            FADT_ADDRESS as u32
        );
        assert_eq!(
            u32::from_le_bytes(tables.rsdt[40..44].try_into().unwrap()),
            MADT_ADDRESS as u32
        );
        assert!(table_checksum_ok(&tables.rsdt));
        assert_eq!(&tables.xsdt[0..4], b"XSDT");
        assert_eq!(
            u64::from_le_bytes(tables.xsdt[36..44].try_into().unwrap()),
            FADT_ADDRESS
        );
        assert_eq!(
            u64::from_le_bytes(tables.xsdt[44..52].try_into().unwrap()),
            MADT_ADDRESS
        );
        assert!(table_checksum_ok(&tables.xsdt));
    }

    #[test]
    fn madt_describes_the_bsp_and_ioapic() {
        let tables = AcpiTables::build();
        let madt = &tables.madt;
        assert_eq!(&madt[0..4], b"APIC");
        assert_eq!(
            u32::from_le_bytes(madt[36..40].try_into().unwrap()),
            LOCAL_APIC_ADDRESS
        );
        // Local APIC entry.
        assert_eq!(madt[44], 0);
        assert_eq!(madt[45], 8);
        assert_eq!(madt[47], 0);
        assert_eq!(u32::from_le_bytes(madt[48..52].try_into().unwrap()), 1);
        // I/O APIC entry.
        assert_eq!(madt[52], 1);
        assert_eq!(madt[53], 12);
        assert_eq!(
            u32::from_le_bytes(madt[56..60].try_into().unwrap()),
            IO_APIC_ADDRESS
        );
        assert_eq!(u32::from_le_bytes(madt[60..64].try_into().unwrap()), 0);
        assert_eq!(u32::from_le_bytes(madt[4..8].try_into().unwrap()), 64);
        assert!(table_checksum_ok(madt));
    }

    #[test]
    fn fadt_reports_the_pm_timer_and_pm1_blocks() {
        let tables = AcpiTables::build();
        let fadt = &tables.fadt;
        assert_eq!(&fadt[0..4], b"FACP");
        assert_eq!(
            u32::from_le_bytes(fadt[4..8].try_into().unwrap()) as usize,
            FADT_LENGTH
        );
        assert_eq!(fadt[8], 2);
        assert!(table_checksum_ok(fadt));
        assert_eq!(
            u32::from_le_bytes(fadt[36..40].try_into().unwrap()),
            FACS_ADDRESS as u32
        );
        assert_eq!(
            u32::from_le_bytes(fadt[40..44].try_into().unwrap()),
            DSDT_ADDRESS as u32
        );
        assert_eq!(
            u32::from_le_bytes(fadt[76..80].try_into().unwrap()),
            u32::from(PM_TIMER_PORT)
        );
        assert_eq!(
            u64::from_le_bytes(fadt[212..220].try_into().unwrap()),
            u64::from(PM_TIMER_PORT)
        );
        assert_eq!(fadt[91], 4);
    }

    #[test]
    fn facs_and_dsdt_have_expected_headers() {
        let tables = AcpiTables::build();
        assert_eq!(&tables.facs[0..4], b"FACS");
        assert_eq!(
            u32::from_le_bytes(tables.facs[4..8].try_into().unwrap()),
            FACS_LENGTH as u32
        );
        assert_eq!(&tables.dsdt[0..4], b"DSDT");
        assert!(table_checksum_ok(&tables.dsdt));
    }

    #[test]
    fn every_table_fits_the_reserved_firmware_window() {
        let tables = AcpiTables::build();
        let placed = tables.placed_tables();
        for (address, table) in placed {
            assert!(address >= FIRMWARE_WINDOW.0);
            assert!(address + table.len() as u64 <= FIRMWARE_WINDOW.1);
        }
        // Tables must not overlap: an earlier layout placed the FACS inside the
        // 244-byte FADT, which corrupted its extended fields.
        for (index, (address, table)) in placed.iter().enumerate() {
            let end = address + table.len() as u64;
            for (other_address, other) in &placed[index + 1..] {
                let other_end = other_address + other.len() as u64;
                assert!(
                    end <= *other_address || other_end <= *address,
                    "tables at {address:#x} and {other_address:#x} overlap"
                );
            }
        }
    }

    #[test]
    fn checksum_helper_makes_tables_sum_to_zero() {
        let mut bytes = vec![1u8, 2, 3, 250];
        let sum = checksum(&bytes);
        bytes.push(sum);
        assert_eq!(bytes.iter().map(|b| u32::from(*b)).sum::<u32>() % 256, 0);
    }
}
