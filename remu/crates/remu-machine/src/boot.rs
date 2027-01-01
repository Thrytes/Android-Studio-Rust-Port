//! Planning and construction of the Linux x86-64 boot environment.
//!
//! The machine enters the kernel at the 32-bit protected-mode entry point
//! (documented in the Linux/x86 boot protocol, section "32-bit Boot Protocol")
//! with paging disabled. The kernel's own decompressor switches to long mode,
//! decompresses the kernel and hands over to it, so the emulator only has to
//! provide a valid zero page, the protected-mode payload and a consistent
//! memory layout.
//!
//! Required entry state:
//!
//! - 32-bit protected mode, paging disabled, interrupts disabled,
//! - `CS = 0x10` (4 GiB flat 32-bit code), `DS/ES/SS = 0x18` (4 GiB flat data),
//! - `%esi` = address of `struct boot_params`, `%ebp/%edi/%ebx` = 0.

use remu_boot::linux::{BzImage, E820Map, E820Type};
use remu_core::{
    address::{GuestAddress, MemoryRegion},
    error::{Error, Result},
    hypervisor::VirtualMachine,
    register::{RegisterAssignment, RegisterName, SegmentRegister, TableRegister},
};

/// Address of the protected-mode kernel entry point.
pub const KERNEL_ADDRESS: u64 = 0x0010_0000;
/// Address of the 4 KiB zero page (`struct boot_params`).
pub const BOOT_PARAMS_ADDRESS: u64 = 0x0001_0000;
/// Address of the kernel command line.
pub const CMDLINE_ADDRESS: u64 = 0x0002_0000;
/// Capacity reserved for the command line.
pub const CMDLINE_CAPACITY: u32 = 0x0000_8000;
/// Traditional address of the real-mode setup block.
pub const SETUP_ADDRESS: u64 = 0x0009_0000;
/// Highest address the setup block may occupy (below the EBDA hole).
pub const SETUP_LIMIT: u64 = 0x0009_F000;
/// Stack top for the kernel's early 32-bit code.
pub const STACK_TOP: u64 = 0x0008_0000;
/// Address of the flat GDT built for the entry state.
pub const GDT_ADDRESS: u64 = 0x0000_9000;
/// Number of GDT entries (null, reserved, 32-bit code, data).
pub const GDT_ENTRIES: u16 = 4;

/// Start of the 32-bit PCI/MMIO hole (3.25 GiB). All virtio-mmio devices,
/// I/O APIC (`0xFEC0_0000`), and local APIC (`0xFEE0_0000`) live inside
/// `[MMIO_HOLE_START, MMIO_HOLE_END)`.
pub const MMIO_HOLE_START: u64 = 0xD000_0000;
/// End of the 32-bit MMIO hole (4 GiB). High guest RAM begins here when
/// configured RAM exceeds [`MMIO_HOLE_START`].
pub const MMIO_HOLE_END: u64 = 0x1_0000_0000;
/// Reserved opt-in host-visible virtio-gpu shared-memory aperture (region 1).
/// Sits strictly inside `[MMIO_HOLE_START, MMIO_HOLE_END)`, above virtio-mmio
/// devices (`0xD000_xxxx`) and below I/O APIC (`0xFEC0_0000`) / LAPIC (`0xFEE0_0000`).
/// Never advertised or mapped unless an accelerated GPU backend is active.
pub const GPU_SHM_BASE: u64 = 0xD800_0000;
/// Size of the reserved opt-in virtio-gpu host-visible aperture (96 MiB).
pub const GPU_SHM_SIZE: u64 = 96 * 1024 * 1024;
/// Maximum guest RAM supported by the layout planner (64 GiB safety cap).
pub const MAX_GUEST_RAM: u64 = 64 * 1024 * 1024 * 1024;
/// Minimum guest RAM required to boot a kernel.
pub const MIN_GUEST_RAM: u64 = 32 * 1024 * 1024;
/// Guest page size (4 KiB).
const GUEST_PAGE_SIZE: u64 = 0x1000;

/// Returns `(low_ram_bytes, high_ram_bytes)` for `ram_size`.
///
/// RAM up to [`MMIO_HOLE_START`] is placed contiguously at GPA `0`. Any
/// remainder above [`MMIO_HOLE_START`] is placed starting at
/// [`MMIO_HOLE_END`] (4 GiB), leaving the MMIO/APIC hole unmapped for devices.
pub fn split_ram(ram_size: u64) -> Result<(u64, u64)> {
    if ram_size < MIN_GUEST_RAM {
        return Err(Error::invalid_config(format!(
            "guest RAM must be at least 32 MiB, got {ram_size:#x} bytes"
        )));
    }
    if ram_size > MAX_GUEST_RAM {
        return Err(Error::invalid_config(format!(
            "guest RAM {ram_size:#x} exceeds maximum supported {MAX_GUEST_RAM:#x}"
        )));
    }
    if !ram_size.is_multiple_of(GUEST_PAGE_SIZE) {
        return Err(Error::invalid_config(format!(
            "guest RAM {ram_size:#x} must be 4 KiB page-aligned"
        )));
    }
    if ram_size <= MMIO_HOLE_START {
        Ok((ram_size, 0))
    } else {
        Ok((MMIO_HOLE_START, ram_size - MMIO_HOLE_START))
    }
}
/// Selector of the 32-bit code segment (`__BOOT_CS`).
pub const BOOT_CS: u16 = 0x10;
/// Selector of the flat data segment (`__BOOT_DS`).
pub const BOOT_DS: u16 = 0x18;

/// Offsets inside `struct boot_params` used by the loader.
mod zero_page {
    pub const ALT_MEM_K: usize = 0x1E0;
    pub const ACPI_RSDP: usize = 0x070;
    pub const E820_ENTRIES: usize = 0x1E8;
    pub const SETUP_HEADER: usize = 0x1F1;
    pub const SETUP_HEADER_END: usize = 0x270;
    pub const TYPE_OF_LOADER: usize = 0x210;
    pub const LOADFLAGS: usize = 0x211;
    pub const CODE32_START: usize = 0x214;
    pub const RAMDISK_IMAGE: usize = 0x218;
    pub const RAMDISK_SIZE: usize = 0x21C;
    pub const CMD_LINE_PTR: usize = 0x228;
    pub const E820_TABLE: usize = 0x2D0;
    pub const SIZE: usize = 4096;
}

/// Size of one e820 entry in the zero page.
const E820_ENTRY_SIZE: usize = 20;

/// Physical memory layout chosen for one boot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootLayout {
    /// Zero page address.
    pub boot_params: GuestAddress,
    /// Command line address.
    pub cmdline: GuestAddress,
    /// Kernel protected-mode payload address.
    pub kernel: GuestAddress,
    /// Real-mode setup block address.
    pub setup: GuestAddress,
    /// GDT address.
    pub gdt: GuestAddress,
    /// Initial stack pointer.
    pub stack_top: u64,
    /// Initramfs address, if one is provided.
    pub initrd: Option<GuestAddress>,
    /// Initramfs size in bytes.
    pub initrd_size: u64,
}

impl BootLayout {
    /// Plans a layout for the given image sizes.
    ///
    /// `initrd_addr_max` comes from the kernel header (highest legal initrd
    /// address); `ram_size` is the guest RAM size.
    pub fn plan(
        ram_size: u64,
        setup_size: u64,
        payload_size: u64,
        initrd_size: u64,
        cmdline_len: usize,
        initrd_addr_max: u32,
    ) -> Result<Self> {
        let (low_ram, _high_ram) = split_ram(ram_size)?;
        if cmdline_len as u64 + 1 > u64::from(CMDLINE_CAPACITY) {
            return Err(Error::invalid_config(format!(
                "kernel command line is {cmdline_len} bytes, capacity is {CMDLINE_CAPACITY}"
            )));
        }

        let setup_end = SETUP_ADDRESS
            .checked_add(setup_size)
            .ok_or_else(|| Error::invalid_config("setup block address overflow"))?;
        if setup_end > SETUP_LIMIT {
            return Err(Error::invalid_config(format!(
                "setup block ends at {setup_end:#x}, above the safe limit {SETUP_LIMIT:#x}"
            )));
        }

        let kernel_end = KERNEL_ADDRESS
            .checked_add(payload_size)
            .ok_or_else(|| Error::invalid_config("kernel payload address overflow"))?;
        if kernel_end > low_ram {
            return Err(Error::invalid_config(format!(
                "kernel payload ends at {kernel_end:#x}, beyond low guest RAM ({low_ram:#x})"
            )));
        }

        let initrd = if initrd_size == 0 {
            None
        } else {
            let ceiling = low_ram.min(u64::from(initrd_addr_max).saturating_add(1));
            let margin = 0x1_0000u64;
            let available = ceiling.saturating_sub(margin);
            if available < initrd_size + KERNEL_ADDRESS {
                return Err(Error::invalid_config(format!(
                    "low guest RAM ({low_ram:#x}) is too small for a {initrd_size:#x}-byte initrd"
                )));
            }
            let address = (available - initrd_size) & !0xFFF;
            if address < kernel_end {
                return Err(Error::invalid_config(format!(
                    "initrd at {address:#x} would overlap the kernel ending at {kernel_end:#x}"
                )));
            }
            Some(GuestAddress::new(address))
        };

        Ok(Self {
            boot_params: GuestAddress::new(BOOT_PARAMS_ADDRESS),
            cmdline: GuestAddress::new(CMDLINE_ADDRESS),
            kernel: GuestAddress::new(KERNEL_ADDRESS),
            setup: GuestAddress::new(SETUP_ADDRESS),
            gdt: GuestAddress::new(GDT_ADDRESS),
            stack_top: STACK_TOP,
            initrd,
            initrd_size,
        })
    }

    /// Guest RAM region covering the whole address space below `ram_size`.
    ///
    /// Fails if `ram_size` exceeds [`MMIO_HOLE_START`]; use
    /// [`Self::memory_regions`] for split low/high RAM layouts.
    pub fn memory_region(ram_size: u64) -> Result<MemoryRegion> {
        let (_low, high) = split_ram(ram_size)?;
        if high > 0 {
            return Err(Error::invalid_config(
                "RAM above MMIO hole requires split memory_regions()",
            ));
        }
        MemoryRegion::new(
            GuestAddress::ZERO,
            ram_size,
            remu_core::address::MemoryFlags::READ_WRITE_EXECUTE,
        )
    }

    /// Guest RAM regions for `ram_size`, split around
    /// `[MMIO_HOLE_START, MMIO_HOLE_END)` when RAM exceeds 3.25 GiB.
    pub fn memory_regions(ram_size: u64) -> Result<Vec<MemoryRegion>> {
        let (low, high) = split_ram(ram_size)?;
        let mut regions = Vec::with_capacity(if high > 0 { 2 } else { 1 });
        regions.push(MemoryRegion::new(
            GuestAddress::ZERO,
            low,
            remu_core::address::MemoryFlags::READ_WRITE_EXECUTE,
        )?);
        if high > 0 {
            let end = MMIO_HOLE_END
                .checked_add(high)
                .ok_or_else(|| Error::invalid_config("high RAM address overflow"))?;
            let _ = end;
            regions.push(MemoryRegion::new(
                GuestAddress::new(MMIO_HOLE_END),
                high,
                remu_core::address::MemoryFlags::READ_WRITE_EXECUTE,
            )?);
        }
        Ok(regions)
    }
}

/// Builds the 4 KiB zero page for the 32-bit boot protocol.
pub fn build_boot_params(
    image: &BzImage<'_>,
    e820: &E820Map,
    layout: &BootLayout,
    cmdline: &str,
    ram_size: u64,
) -> Result<Vec<u8>> {
    let mut params = vec![0u8; zero_page::SIZE];

    // Mirror the kernel's setup header into the zero page.
    let header = image.setup_header();
    let header_end = zero_page::SETUP_HEADER + header.len();
    if header_end > zero_page::SETUP_HEADER_END {
        return Err(Error::invalid_config(format!(
            "setup header is {} bytes, larger than the zero-page header area",
            header.len()
        )));
    }
    params[zero_page::SETUP_HEADER..header_end].copy_from_slice(header);

    // Boot loader identity: 0xFF = undefined/generic loader.
    params[zero_page::TYPE_OF_LOADER] = 0xFF;
    // Request early messages (clear QUIET_FLAG, bit 5).
    params[zero_page::LOADFLAGS] &= !0x20;

    // Entry point and initrd.
    write_u32(&mut params, zero_page::CODE32_START, KERNEL_ADDRESS as u32);
    if let Some(initrd) = layout.initrd {
        write_u32(&mut params, zero_page::RAMDISK_IMAGE, initrd.raw() as u32);
        write_u32(
            &mut params,
            zero_page::RAMDISK_SIZE,
            layout.initrd_size as u32,
        );
    }

    // Command line.
    write_u32(
        &mut params,
        zero_page::CMD_LINE_PTR,
        layout.cmdline.raw() as u32,
    );
    let _ = cmdline; // the command line itself is written separately

    // Memory above 1 MiB (below the MMIO hole), in KiB, for legacy consumers.
    let low_ram = ram_size.min(MMIO_HOLE_START);
    let alt_mem_k = low_ram.saturating_sub(KERNEL_ADDRESS) / 1024;
    write_u32(&mut params, zero_page::ALT_MEM_K, alt_mem_k as u32);

    // ACPI root pointer so the kernel finds the PM timer without scanning.
    write_u64(&mut params, zero_page::ACPI_RSDP, crate::acpi::RSDP_ADDRESS);

    // E820 table.
    let entries = e820.entries();
    let count = u8::try_from(entries.len())
        .map_err(|_| Error::invalid_config("too many e820 entries for the zero page"))?;
    params[zero_page::E820_ENTRIES] = count;
    for (index, entry) in entries.iter().enumerate() {
        let offset = zero_page::E820_TABLE + index * E820_ENTRY_SIZE;
        params[offset..offset + 8].copy_from_slice(&entry.address.to_le_bytes());
        params[offset + 8..offset + 16].copy_from_slice(&entry.size.to_le_bytes());
        params[offset + 16..offset + 20].copy_from_slice(&entry.kind.as_u32().to_le_bytes());
    }

    Ok(params)
}

/// Builds the flat GDT used by the 32-bit entry state.
pub fn build_gdt() -> [u8; 32] {
    // null, reserved, 32-bit code (0x10), flat data (0x18)
    let descriptors: [u64; 4] = [0, 0, 0x00CF_9A00_0000_FFFF, 0x00CF_9200_0000_FFFF];
    let mut gdt = [0u8; 32];
    for (index, descriptor) in descriptors.iter().enumerate() {
        gdt[index * 8..index * 8 + 8].copy_from_slice(&descriptor.to_le_bytes());
    }
    gdt
}

/// Register state for entering the kernel's 32-bit protected-mode entry point.
pub fn entry_registers(layout: &BootLayout) -> Vec<RegisterAssignment> {
    use RegisterName::*;

    let mut registers = Vec::with_capacity(40);
    for name in [
        Rax, Rbx, Rcx, Rdx, Rdi, Rbp, R8, R9, R10, R11, R12, R13, R14, R15,
    ] {
        registers.push(RegisterAssignment::scalar64(name, 0));
    }
    // Protocol requirements: %esi = boot_params, %ebp/%edi/%ebx = 0.
    registers.push(RegisterAssignment::scalar64(Rsi, layout.boot_params.raw()));
    registers.push(RegisterAssignment::scalar64(Rsp, layout.stack_top));
    registers.push(RegisterAssignment::scalar64(Rip, KERNEL_ADDRESS));
    registers.push(RegisterAssignment::scalar64(Rflags, 0x2));

    // 32-bit protected mode, paging disabled.
    registers.push(RegisterAssignment::scalar64(Cr0, 0x11));
    registers.push(RegisterAssignment::scalar64(Cr3, 0));
    registers.push(RegisterAssignment::scalar64(Cr4, 0));
    registers.push(RegisterAssignment::scalar64(Efer, 0));
    registers.push(RegisterAssignment::scalar64(Pat, 0x0007_0406_0007_0406));

    registers.push(RegisterAssignment::segment(
        Cs,
        SegmentRegister::code32(BOOT_CS),
    ));
    for name in [Ds, Es, Ss, Fs, Gs] {
        registers.push(RegisterAssignment::segment(
            name,
            SegmentRegister::data(BOOT_DS),
        ));
    }
    registers.push(RegisterAssignment::segment(
        Tr,
        SegmentRegister::tss64_busy(0x20),
    ));
    registers.push(RegisterAssignment::segment(
        Ldtr,
        SegmentRegister::ldt(0x28),
    ));
    registers.push(RegisterAssignment::table(
        Gdtr,
        TableRegister::new(GDT_ADDRESS, (GDT_ENTRIES * 8) - 1),
    ));
    registers.push(RegisterAssignment::table(Idtr, TableRegister::new(0, 0)));

    registers
}

/// Loads the kernel, zero page, command line, initrd and GDT into the VM.
pub fn load_guest(
    vm: &mut dyn VirtualMachine,
    layout: &BootLayout,
    params: &[u8],
    cmdline: &str,
    setup_block: &[u8],
    initrd: Option<&[u8]>,
) -> Result<()> {
    load_guest_with_trailer(vm, layout, params, cmdline, setup_block, initrd, &[])
}

/// Like [`load_guest`], but writes an optional trailer (for example a Linux
/// bootconfig) immediately after the initrd bytes without allocating a
/// combined initrd buffer.
pub fn load_guest_with_trailer(
    vm: &mut dyn VirtualMachine,
    layout: &BootLayout,
    params: &[u8],
    cmdline: &str,
    setup_block: &[u8],
    initrd: Option<&[u8]>,
    initrd_trailer: &[u8],
) -> Result<()> {
    vm.write_memory(layout.setup, setup_block)?;
    vm.write_memory(layout.boot_params, params)?;
    vm.write_memory(layout.cmdline, cmdline.as_bytes())?;
    vm.write_memory(
        GuestAddress::new(layout.cmdline.raw() + cmdline.len() as u64),
        &[0u8],
    )?;
    match (initrd, layout.initrd) {
        (Some(base), Some(address)) => {
            let total = (base.len() as u64)
                .checked_add(initrd_trailer.len() as u64)
                .ok_or_else(|| Error::invalid_config("initrd size overflow"))?;
            if total != layout.initrd_size {
                return Err(Error::invalid_config(format!(
                    "initrd payload is {total} bytes, layout reserved {}",
                    layout.initrd_size
                )));
            }
            vm.write_memory(address, base)?;
            if !initrd_trailer.is_empty() {
                let trailer_address = GuestAddress::new(address.raw() + base.len() as u64);
                vm.write_memory(trailer_address, initrd_trailer)?;
            }
        }
        (None, None) => {
            if !initrd_trailer.is_empty() {
                return Err(Error::invalid_config(
                    "initrd trailer provided without an initrd image",
                ));
            }
        }
        (Some(_), None) => {
            return Err(Error::invalid_config(
                "initrd bytes provided without a planned initrd address",
            ));
        }
        (None, Some(_)) => {
            return Err(Error::invalid_config(
                "initrd address planned without initrd bytes",
            ));
        }
    }
    vm.write_memory(layout.gdt, &build_gdt())?;
    crate::acpi::AcpiTables::for_processors(vm.processor_count())?.load(vm)?;
    Ok(())
}

/// Builds the standard e820 map for `ram_size` bytes of guest RAM.
///
/// When `ram_size` exceeds [`MMIO_HOLE_START`], RAM is split around the
/// `[MMIO_HOLE_START, MMIO_HOLE_END)` device hole and the remainder is placed
/// starting at [`MMIO_HOLE_END`] (4 GiB).
pub fn standard_e820(ram_size: u64) -> Result<E820Map> {
    let (low_ram, high_ram) = split_ram(ram_size)?;
    let mut map = E820Map::new();
    map.add(0x0000_0000, 0x0009_FC00, E820Type::Usable)?;
    map.add(0x0009_FC00, 0x0000_0400, E820Type::Reserved)?;
    map.add(0x000F_0000, 0x0001_0000, E820Type::Reserved)?;
    let low_usable = low_ram
        .checked_sub(KERNEL_ADDRESS)
        .ok_or_else(|| Error::invalid_config("guest RAM must extend above 1 MiB"))?;
    map.add(KERNEL_ADDRESS, low_usable, E820Type::Usable)?;
    if high_ram > 0 {
        map.add(MMIO_HOLE_END, high_ram, E820Type::Usable)?;
    }
    map.finalize()?;
    Ok(map)
}

fn write_u32(buffer: &mut [u8], offset: usize, value: u32) {
    buffer[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn write_u64(buffer: &mut [u8], offset: usize, value: u64) {
    buffer[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const MIB: u64 = 1024 * 1024;

    #[derive(Default)]
    struct RecordingMemory {
        writes: RefCell<Vec<(u64, Vec<u8>)>>,
    }

    impl VirtualMachine for RecordingMemory {
        fn map_memory(&mut self, _region: MemoryRegion) -> Result<()> {
            Ok(())
        }

        fn unmap_memory(&mut self, _gpa: GuestAddress, _size: u64) -> Result<()> {
            Ok(())
        }

        fn read_memory(&self, _gpa: GuestAddress, buffer: &mut [u8]) -> Result<()> {
            buffer.fill(0);
            Ok(())
        }

        fn write_memory(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()> {
            self.writes.borrow_mut().push((gpa.raw(), buffer.to_vec()));
            Ok(())
        }

        fn memory_regions(&self) -> Vec<MemoryRegion> {
            Vec::new()
        }

        fn create_vcpu(
            &mut self,
            _index: u32,
        ) -> Result<Box<dyn remu_core::hypervisor::VirtualCpu>> {
            Err(Error::invalid_config("not used"))
        }

        fn shutdown(&mut self) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn load_guest_with_trailer_writes_adjacent_initrd_regions() {
        let layout = BootLayout::plan(64 * MIB, 0x4E00, MIB, 8, 64, u32::MAX).unwrap();
        let mut vm = RecordingMemory::default();
        load_guest_with_trailer(
            &mut vm,
            &layout,
            b"params",
            "cmdline",
            b"setup",
            Some(b"init!"),
            b"trl",
        )
        .unwrap();
        let address = layout.initrd.unwrap().raw();
        let writes = vm.writes.borrow();
        assert!(writes
            .iter()
            .any(|(gpa, bytes)| *gpa == address && bytes == b"init!"));
        assert!(writes
            .iter()
            .any(|(gpa, bytes)| *gpa == address + 5 && bytes == b"trl"));

        let mut vm = RecordingMemory::default();
        assert!(load_guest_with_trailer(
            &mut vm,
            &layout,
            b"params",
            "cmdline",
            b"setup",
            Some(b"init!"),
            b"",
        )
        .is_err());
    }

    #[test]
    fn layout_places_initrd_high_and_kernel_at_one_mib() {
        let layout =
            BootLayout::plan(512 * MIB, 0x4E00, 16 * MIB, 4 * MIB, 64, 0x37FF_FFFF).unwrap();
        assert_eq!(layout.kernel, GuestAddress::new(KERNEL_ADDRESS));
        assert_eq!(layout.boot_params, GuestAddress::new(BOOT_PARAMS_ADDRESS));
        let initrd = layout.initrd.unwrap();
        assert!(initrd.raw() > KERNEL_ADDRESS + 16 * MIB);
        assert!(initrd.raw() + layout.initrd_size <= 512 * MIB);
        assert_eq!(initrd.raw() % 0x1000, 0);
    }

    #[test]
    fn layout_rejects_tiny_ram_and_huge_kernel() {
        assert!(BootLayout::plan(16 * MIB, 0x4E00, 16 * MIB, 0, 0, u32::MAX).is_err());
        assert!(BootLayout::plan(512 * MIB, 0x4E00, 600 * MIB, 0, 0, u32::MAX).is_err());
    }

    #[test]
    fn layout_rejects_oversized_cmdline_and_setup() {
        assert!(BootLayout::plan(512 * MIB, 0x4E00, 16 * MIB, 0, 0x9000, u32::MAX).is_err());
        assert!(BootLayout::plan(512 * MIB, 0x20000, 16 * MIB, 0, 0, u32::MAX).is_err());
    }

    #[test]
    fn gdt_has_expected_flat_descriptors() {
        let gdt = build_gdt();
        let desc = |index: usize| {
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&gdt[index * 8..index * 8 + 8]);
            u64::from_le_bytes(bytes)
        };
        assert_eq!(desc(0), 0);
        assert_eq!(desc(2), 0x00CF_9A00_0000_FFFF);
        assert_eq!(desc(3), 0x00CF_9200_0000_FFFF);
    }

    #[test]
    fn entry_registers_satisfy_the_protocol() {
        let layout = BootLayout::plan(512 * MIB, 0x4E00, 16 * MIB, 0, 0, u32::MAX).unwrap();
        let registers = entry_registers(&layout);
        let mut seen = std::collections::HashSet::new();
        for assignment in &registers {
            assignment.validate().unwrap();
            assert!(
                seen.insert(assignment.name),
                "duplicate register {}",
                assignment.name
            );
        }
        let get = |name: RegisterName| {
            registers
                .iter()
                .find(|assignment| assignment.name == name)
                .map(|assignment| assignment.value)
                .unwrap()
        };
        assert_eq!(
            get(RegisterName::Rsi).as_scalar64(),
            Some(BOOT_PARAMS_ADDRESS)
        );
        assert_eq!(get(RegisterName::Rip).as_scalar64(), Some(KERNEL_ADDRESS));
        assert_eq!(get(RegisterName::Rbp).as_scalar64(), Some(0));
        assert_eq!(get(RegisterName::Rdi).as_scalar64(), Some(0));
        assert_eq!(get(RegisterName::Rbx).as_scalar64(), Some(0));
        assert_eq!(get(RegisterName::Rflags).as_scalar64(), Some(0x2));
        assert_eq!(get(RegisterName::Cr0).as_scalar64(), Some(0x11));
        let cs = get(RegisterName::Cs).as_segment().unwrap();
        assert_eq!(cs.selector, BOOT_CS);
        assert!(!cs.long_mode);
        assert!(cs.default_operand_size);
        let ds = get(RegisterName::Ds).as_segment().unwrap();
        assert_eq!(ds.selector, BOOT_DS);
        let gdtr = get(RegisterName::Gdtr).as_table().unwrap();
        assert_eq!(gdtr.base, GDT_ADDRESS);
        assert_eq!(gdtr.limit, 31);
    }

    #[test]
    fn e820_covers_ram_and_legacy_holes() {
        let map = standard_e820(512 * MIB).unwrap();
        let entries = map.entries();
        assert_eq!(entries[0].address, 0);
        assert_eq!(entries[0].kind, E820Type::Usable);
        let last = entries.last().unwrap();
        assert_eq!(last.address, KERNEL_ADDRESS);
        assert_eq!(last.address + last.size, 512 * MIB);
        // Entries are sorted and non-overlapping.
        for pair in entries.windows(2) {
            assert!(pair[0].address + pair[0].size <= pair[1].address);
        }
    }

    #[test]
    fn high_ram_splits_around_mmio_hole() {
        let total = 4 * 1024 * MIB; // 4 GiB
        let (low, high) = split_ram(total).unwrap();
        assert_eq!(low, MMIO_HOLE_START);
        assert_eq!(high, total - MMIO_HOLE_START);

        let regions = BootLayout::memory_regions(total).unwrap();
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].gpa(), GuestAddress::ZERO);
        assert_eq!(regions[0].size(), MMIO_HOLE_START);
        assert_eq!(regions[1].gpa(), GuestAddress::new(MMIO_HOLE_END));
        assert_eq!(regions[1].size(), 768 * MIB);
        assert!(BootLayout::memory_region(total).is_err());

        let map = standard_e820(total).unwrap();
        let entries = map.entries();
        assert_eq!(entries.len(), 5);
        assert_eq!(entries[3].address, KERNEL_ADDRESS);
        assert_eq!(entries[3].address + entries[3].size, MMIO_HOLE_START);
        assert_eq!(entries[4].address, MMIO_HOLE_END);
        assert_eq!(entries[4].size, 768 * MIB);
        assert_eq!(entries[4].kind, E820Type::Usable);
        // Boot structures and initrd remain below the MMIO hole.
        let layout = BootLayout::plan(total, 0x4E00, 16 * MIB, 4 * MIB, 64, u32::MAX).unwrap();
        let initrd = layout.initrd.unwrap();
        assert!(initrd.raw() + layout.initrd_size <= MMIO_HOLE_START);
        // Reject unaligned and over-limit RAM.
        assert!(split_ram(512 * MIB + 1).is_err());
        assert!(split_ram(MAX_GUEST_RAM + 0x1000).is_err());
    }

    #[test]
    fn gpu_shm_aperture_is_isolated_in_mmio_hole() {
        const {
            let end = GPU_SHM_BASE + GPU_SHM_SIZE;
            assert!(GPU_SHM_BASE >= MMIO_HOLE_START);
            assert!(end <= MMIO_HOLE_END);
            // Must sit well above up to 64 virtio-mmio 4 KiB windows at 0xD000_0000.
            assert!(GPU_SHM_BASE >= crate::machine::VIRTIO_MMIO_BASE + 64 * 0x1000);
            // Must sit strictly below I/O APIC and local APIC MMIO pages.
            assert!(end <= crate::acpi::IO_APIC_ADDRESS as u64);
            assert!(end <= crate::acpi::LOCAL_APIC_ADDRESS as u64);
            // Must match the experimental aperture constants verbatim.
            assert!(GPU_SHM_BASE == remu_gpu::experimental::aperture::BASE);
            assert!(GPU_SHM_SIZE == remu_gpu::experimental::aperture::LIVE_LENGTH);
        }
    }
}
