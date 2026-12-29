//! Minimal x86-64 long-mode guest used by the virtualization smoke test.
//!
//! The guest is deliberately tiny and deterministic. It exercises:
//!
//! - real instruction execution in 64-bit long mode (arithmetic, memory operands),
//! - an I/O port VM exit (`out dx, al`) whose handler writes a marker back into `RAX`,
//! - a second-level address translation fault (a write to an unmapped GPA) that the
//!   handler resolves by mapping a page, after which the instruction is retried,
//! - a halt exit.
//!
//! No bootloader, firmware or operating system is involved.

use crate::{
    address::{GuestAddress, MemoryFlags, MemoryRegion},
    error::Result,
    register::{RegisterAssignment, RegisterName, SegmentRegister, TableRegister},
};

/// Size of the guest RAM region mapped for the smoke test (32 KiB).
pub const GUEST_RAM_SIZE: u64 = 0x8000;
/// GPA of the guest entry point.
pub const CODE_GPA: GuestAddress = GuestAddress::new(0x1000);
/// GPA of the scratch data area observed by the host after the run.
pub const DATA_GPA: GuestAddress = GuestAddress::new(0x2000);
/// GPA of the top-level page table.
pub const PML4_GPA: GuestAddress = GuestAddress::new(0x3000);
/// GPA of the page-directory pointer table.
pub const PDPT_GPA: GuestAddress = GuestAddress::new(0x4000);
/// GPA of the page directory (one 2 MiB identity page).
pub const PD_GPA: GuestAddress = GuestAddress::new(0x5000);
/// Initial stack pointer (the stack grows down into the mapped RAM).
pub const STACK_TOP: u64 = 0x8000;
/// GPA deliberately left unmapped until the guest writes to it.
pub const DYNAMIC_PAGE_GPA: GuestAddress = GuestAddress::new(0x1_0000);
/// Size of the dynamically mapped page.
pub const DYNAMIC_PAGE_SIZE: u64 = 0x1000;

/// Magic value stored by the guest at [`DATA_GPA`].
pub const MAGIC_VALUE: u64 = 0x1122_3344_5566_7788;
/// Addend applied by the guest.
pub const ADDEND: u64 = 0x1234;
/// I/O port used for the exit test.
pub const IO_PORT: u16 = 0xE9;
/// Byte written to [`IO_PORT`] by the guest.
pub const IO_BYTE: u8 = 0x41;
/// Marker the host writes into `RAX` while handling the I/O exit.
pub const IO_MARKER: u64 = 0xCAFE_BABE_DEAD_BEEF;
/// Value stored by the guest in the dynamically mapped page.
pub const DYNAMIC_VALUE: u64 = 0xFEED_FACE;

// Guest RAM offsets (equal to the GPAs above because the first 2 MiB are
// identity mapped).
const CODE_OFFSET: usize = CODE_GPA.raw() as usize;
const PML4_OFFSET: usize = PML4_GPA.raw() as usize;
const PDPT_OFFSET: usize = PDPT_GPA.raw() as usize;
const PD_OFFSET: usize = PD_GPA.raw() as usize;

// x86-64 instruction encoders used by the smoke guest. Each helper is small on
// purpose so the guest program below reads like assembly.

fn mov_rax_imm64(code: &mut Vec<u8>, value: u64) {
    code.extend_from_slice(&[0x48, 0xB8]);
    code.extend_from_slice(&value.to_le_bytes());
}

fn mov_rsi_imm32(code: &mut Vec<u8>, value: u32) {
    // mov rsi, sign_extended_imm32
    code.extend_from_slice(&[0x48, 0xC7, 0xC6]);
    code.extend_from_slice(&value.to_le_bytes());
}

fn mov_rdi_imm32(code: &mut Vec<u8>, value: u32) {
    // mov rdi, sign_extended_imm32
    code.extend_from_slice(&[0x48, 0xC7, 0xC7]);
    code.extend_from_slice(&value.to_le_bytes());
}

fn mov_edx_imm32(code: &mut Vec<u8>, value: u32) {
    // mov edx, imm32 (zero-extends into rdx)
    code.push(0xBA);
    code.extend_from_slice(&value.to_le_bytes());
}

fn mov_eax_imm32(code: &mut Vec<u8>, value: u32) {
    // mov eax, imm32 (zero-extends into rax)
    code.push(0xB8);
    code.extend_from_slice(&value.to_le_bytes());
}

fn mov_al_imm8(code: &mut Vec<u8>, value: u8) {
    code.extend_from_slice(&[0xB0, value]);
}

fn store_rax_rsi_disp8(code: &mut Vec<u8>, displacement: u8) {
    // mov [rsi + disp8], rax
    code.extend_from_slice(&[0x48, 0x89, 0x46, displacement]);
}

fn store_rax_rdi(code: &mut Vec<u8>) {
    // mov [rdi], rax
    code.extend_from_slice(&[0x48, 0x89, 0x07]);
}

fn add_rax_rdx(code: &mut Vec<u8>) {
    // add rax, rdx
    code.extend_from_slice(&[0x48, 0x01, 0xD0]);
}

fn out_dx_al(code: &mut Vec<u8>) {
    // out dx, al
    code.push(0xEE);
}

fn hlt(code: &mut Vec<u8>) {
    code.push(0xF4);
}

/// Encodes the smoke-test guest program.
///
/// The program:
/// 1. stores [`MAGIC_VALUE`] at [`DATA_GPA`],
/// 2. adds [`ADDEND`] and stores the sum at `DATA_GPA + 8`,
/// 3. performs an `out` to [`IO_PORT`] and stores the host-updated `RAX` at `DATA_GPA + 16`,
/// 4. writes [`DYNAMIC_VALUE`] to the not-yet-mapped [`DYNAMIC_PAGE_GPA`],
/// 5. halts.
fn build_code() -> Vec<u8> {
    let mut code = Vec::new();
    mov_rax_imm64(&mut code, MAGIC_VALUE);
    mov_rsi_imm32(&mut code, DATA_GPA.raw() as u32);
    store_rax_rsi_disp8(&mut code, 0);
    mov_edx_imm32(&mut code, ADDEND as u32);
    add_rax_rdx(&mut code);
    store_rax_rsi_disp8(&mut code, 8);
    mov_edx_imm32(&mut code, u32::from(IO_PORT));
    mov_al_imm8(&mut code, IO_BYTE);
    out_dx_al(&mut code);
    // The I/O exit handler sets RAX to IO_MARKER; the guest records it so the
    // host can verify that register writes from the handler really reach the
    // guest's architectural state.
    store_rax_rsi_disp8(&mut code, 16);
    mov_rdi_imm32(&mut code, DYNAMIC_PAGE_GPA.raw() as u32);
    mov_eax_imm32(&mut code, DYNAMIC_VALUE as u32);
    store_rax_rdi(&mut code);
    hlt(&mut code);
    code
}

fn write_u64(ram: &mut [u8], offset: usize, value: u64) {
    ram[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

/// Builds the 32 KiB guest RAM image: code at [`CODE_GPA`], a 2 MiB identity
/// mapping in the page tables, and an empty data area at [`DATA_GPA`].
pub fn build_guest_ram() -> Vec<u8> {
    let mut ram = vec![0u8; GUEST_RAM_SIZE as usize];

    let code = build_code();
    ram[CODE_OFFSET..CODE_OFFSET + code.len()].copy_from_slice(&code);

    // PML4[0] -> PDPT, PDPT[0] -> PD, PD[0] = 2 MiB identity page
    // (present | writable | page size).
    write_u64(&mut ram, PML4_OFFSET, PDPT_GPA.raw() | 0x3);
    write_u64(&mut ram, PDPT_OFFSET, PD_GPA.raw() | 0x3);
    write_u64(&mut ram, PD_OFFSET, 0x83);

    ram
}

/// Guest memory region used by the smoke test.
pub fn guest_memory_region() -> Result<MemoryRegion> {
    MemoryRegion::new(
        GuestAddress::ZERO,
        GUEST_RAM_SIZE,
        MemoryFlags::READ_WRITE_EXECUTE,
    )
}

/// Initial vCPU register state for entering 64-bit long mode at [`CODE_GPA`].
pub fn initial_registers() -> Vec<RegisterAssignment> {
    use RegisterName::*;

    let mut registers = Vec::with_capacity(40);
    for name in [
        Rax, Rbx, Rcx, Rdx, Rsi, Rdi, Rbp, R8, R9, R10, R11, R12, R13, R14, R15,
    ] {
        registers.push(RegisterAssignment::scalar64(name, 0));
    }

    registers.push(RegisterAssignment::scalar64(Rsp, STACK_TOP));
    registers.push(RegisterAssignment::scalar64(Rip, CODE_GPA.raw()));
    registers.push(RegisterAssignment::scalar64(Rflags, 0x2));

    // Long mode: protected mode + paging, PAE, LME.
    registers.push(RegisterAssignment::scalar64(Cr0, 0x8000_0001));
    registers.push(RegisterAssignment::scalar64(Cr3, PML4_GPA.raw()));
    registers.push(RegisterAssignment::scalar64(Cr4, 0x20));
    registers.push(RegisterAssignment::scalar64(Efer, 0x100));
    // Architectural reset value of the page attribute table.
    registers.push(RegisterAssignment::scalar64(Pat, 0x0007_0406_0007_0406));

    registers.push(RegisterAssignment::segment(
        Cs,
        SegmentRegister::code64(0x8),
    ));
    for name in [Ds, Es, Ss, Fs, Gs] {
        registers.push(RegisterAssignment::segment(
            name,
            SegmentRegister::data(0x10),
        ));
    }
    registers.push(RegisterAssignment::segment(
        Tr,
        SegmentRegister::tss64_busy(0x18),
    ));
    registers.push(RegisterAssignment::segment(Ldtr, SegmentRegister::ldt(0)));
    registers.push(RegisterAssignment::table(Gdtr, TableRegister::new(0, 0)));
    registers.push(RegisterAssignment::table(Idtr, TableRegister::new(0, 0)));

    registers
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn code_fits_between_entry_point_and_data_area() {
        let code = build_code();
        assert!(!code.is_empty());
        assert!(
            CODE_OFFSET + code.len() <= DATA_GPA.raw() as usize,
            "guest code ({} bytes) overlaps the data area",
            code.len()
        );
        assert_eq!(code.last(), Some(&0xF4), "guest must end with hlt");
    }

    #[test]
    fn page_tables_identity_map_the_first_two_mebibytes() {
        let ram = build_guest_ram();
        let read = |offset: usize| {
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&ram[offset..offset + 8]);
            u64::from_le_bytes(bytes)
        };
        assert_eq!(read(PML4_OFFSET), PDPT_GPA.raw() | 0x3);
        assert_eq!(read(PDPT_OFFSET), PD_GPA.raw() | 0x3);
        assert_eq!(read(PD_OFFSET), 0x83);
    }

    #[test]
    fn expected_arithmetic_is_stable() {
        assert_eq!(MAGIC_VALUE.wrapping_add(ADDEND), 0x1122_3344_5566_89BC);
    }

    #[test]
    fn initial_registers_are_unique_and_well_typed() {
        let registers = initial_registers();
        let mut seen = HashSet::new();
        for assignment in &registers {
            assignment.validate().unwrap();
            assert!(
                seen.insert(assignment.name),
                "duplicate register {} in initial state",
                assignment.name
            );
        }

        let values: std::collections::HashMap<_, _> =
            registers.iter().map(|a| (a.name, a.value)).collect();
        assert_eq!(
            values[&RegisterName::Rip].as_scalar64(),
            Some(CODE_GPA.raw())
        );
        assert_eq!(
            values[&RegisterName::Cr3].as_scalar64(),
            Some(PML4_GPA.raw())
        );
        assert!(values[&RegisterName::Cs].as_segment().unwrap().long_mode);
    }

    #[test]
    fn guest_memory_region_is_valid() {
        let region = guest_memory_region().unwrap();
        assert_eq!(region.gpa(), GuestAddress::ZERO);
        assert_eq!(region.size(), GUEST_RAM_SIZE);
        assert!(region.flags().execute);
        assert!(region.flags().write);
    }
}
