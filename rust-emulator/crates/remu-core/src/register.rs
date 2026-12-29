//! Architectural register names and values exchanged with a hypervisor backend.
//!
//! The model is intentionally close to the x86-64 architectural state while
//! staying backend-neutral: segment descriptors are described by semantic fields
//! instead of a packed descriptor word, so each backend can translate them into
//! its own representation (WHPX attributes, `kvm_segment`, ...).

use core::fmt;

use crate::error::{Error, Result};

/// Registers that can be read or written through the hypervisor abstraction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RegisterName {
    /// Accumulator.
    Rax,
    /// Base.
    Rbx,
    /// Counter.
    Rcx,
    /// Data.
    Rdx,
    /// Source index.
    Rsi,
    /// Destination index.
    Rdi,
    /// Base pointer.
    Rbp,
    /// Stack pointer.
    Rsp,
    /// General-purpose register 8.
    R8,
    /// General-purpose register 9.
    R9,
    /// General-purpose register 10.
    R10,
    /// General-purpose register 11.
    R11,
    /// General-purpose register 12.
    R12,
    /// General-purpose register 13.
    R13,
    /// General-purpose register 14.
    R14,
    /// General-purpose register 15.
    R15,
    /// Instruction pointer.
    Rip,
    /// Flags register.
    Rflags,
    /// Control register 0.
    Cr0,
    /// Control register 2 (page-fault address).
    Cr2,
    /// Control register 3 (page-table root).
    Cr3,
    /// Control register 4.
    Cr4,
    /// Control register 8 (task priority).
    Cr8,
    /// Extended feature enable register.
    Efer,
    /// Code segment.
    Cs,
    /// Data segment.
    Ds,
    /// Extra segment.
    Es,
    /// FS segment.
    Fs,
    /// GS segment.
    Gs,
    /// Stack segment.
    Ss,
    /// Task register.
    Tr,
    /// Local descriptor table register.
    Ldtr,
    /// Global descriptor table register (base + limit).
    Gdtr,
    /// Interrupt descriptor table register (base + limit).
    Idtr,
    /// Page attribute table MSR.
    Pat,
    /// Architectural startup, halt and idle suspension flags (diagnostics).
    InternalActivity,
    /// Local APIC identifier.
    ApicId,
    /// Local APIC version.
    ApicVersion,
    /// Local APIC base MSR.
    ApicBase,
    /// Local APIC task priority.
    ApicTpr,
    /// Local APIC end-of-interrupt register.
    ApicEoi,
    /// Local APIC in-service register 0.
    ApicIsr0,
    /// Local APIC in-service register 1.
    ApicIsr1,
    /// Local APIC in-service register 2.
    ApicIsr2,
    /// Local APIC in-service register 3.
    ApicIsr3,
    /// Local APIC in-service register 4.
    ApicIsr4,
    /// Local APIC in-service register 5.
    ApicIsr5,
    /// Local APIC in-service register 6.
    ApicIsr6,
    /// Local APIC in-service register 7.
    ApicIsr7,
    /// Local APIC interrupt-request register 0.
    ApicIrr0,
    /// Local APIC interrupt-request register 1.
    ApicIrr1,
    /// Local APIC interrupt-request register 2.
    ApicIrr2,
    /// Local APIC interrupt-request register 3.
    ApicIrr3,
    /// Local APIC interrupt-request register 4.
    ApicIrr4,
    /// Local APIC interrupt-request register 5.
    ApicIrr5,
    /// Local APIC interrupt-request register 6.
    ApicIrr6,
    /// Local APIC interrupt-request register 7.
    ApicIrr7,
    /// Local APIC timer current count.
    ApicCurrentCount,
    /// Local APIC timer initial count.
    ApicInitCount,
    /// Local APIC timer divide configuration.
    ApicDivide,
}

impl RegisterName {
    /// Returns the kind of value this register holds.
    pub const fn kind(self) -> RegisterKind {
        match self {
            Self::Cs
            | Self::Ds
            | Self::Es
            | Self::Fs
            | Self::Gs
            | Self::Ss
            | Self::Tr
            | Self::Ldtr => RegisterKind::Segment,
            Self::Gdtr | Self::Idtr => RegisterKind::Table,
            _ => RegisterKind::Scalar64,
        }
    }

    /// Short architectural name, used in diagnostics.
    pub const fn mnemonic(self) -> &'static str {
        match self {
            Self::Rax => "RAX",
            Self::Rbx => "RBX",
            Self::Rcx => "RCX",
            Self::Rdx => "RDX",
            Self::Rsi => "RSI",
            Self::Rdi => "RDI",
            Self::Rbp => "RBP",
            Self::Rsp => "RSP",
            Self::R8 => "R8",
            Self::R9 => "R9",
            Self::R10 => "R10",
            Self::R11 => "R11",
            Self::R12 => "R12",
            Self::R13 => "R13",
            Self::R14 => "R14",
            Self::R15 => "R15",
            Self::Rip => "RIP",
            Self::Rflags => "RFLAGS",
            Self::Cr0 => "CR0",
            Self::Cr2 => "CR2",
            Self::Cr3 => "CR3",
            Self::Cr4 => "CR4",
            Self::Cr8 => "CR8",
            Self::Efer => "EFER",
            Self::Cs => "CS",
            Self::Ds => "DS",
            Self::Es => "ES",
            Self::Fs => "FS",
            Self::Gs => "GS",
            Self::Ss => "SS",
            Self::Tr => "TR",
            Self::Ldtr => "LDTR",
            Self::Gdtr => "GDTR",
            Self::Idtr => "IDTR",
            Self::Pat => "PAT",
            Self::InternalActivity => "INTERNAL_ACTIVITY",
            Self::ApicId => "APIC_ID",
            Self::ApicVersion => "APIC_VERSION",
            Self::ApicBase => "APIC_BASE",
            Self::ApicTpr => "APIC_TPR",
            Self::ApicEoi => "APIC_EOI",
            Self::ApicIsr0 => "APIC_ISR0",
            Self::ApicIsr1 => "APIC_ISR1",
            Self::ApicIsr2 => "APIC_ISR2",
            Self::ApicIsr3 => "APIC_ISR3",
            Self::ApicIsr4 => "APIC_ISR4",
            Self::ApicIsr5 => "APIC_ISR5",
            Self::ApicIsr6 => "APIC_ISR6",
            Self::ApicIsr7 => "APIC_ISR7",
            Self::ApicIrr0 => "APIC_IRR0",
            Self::ApicIrr1 => "APIC_IRR1",
            Self::ApicIrr2 => "APIC_IRR2",
            Self::ApicIrr3 => "APIC_IRR3",
            Self::ApicIrr4 => "APIC_IRR4",
            Self::ApicIrr5 => "APIC_IRR5",
            Self::ApicIrr6 => "APIC_IRR6",
            Self::ApicIrr7 => "APIC_IRR7",
            Self::ApicCurrentCount => "APIC_CURRENT_COUNT",
            Self::ApicInitCount => "APIC_INIT_COUNT",
            Self::ApicDivide => "APIC_DIVIDE",
        }
    }
}

impl fmt::Display for RegisterName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.mnemonic())
    }
}

/// The kind of value a register accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisterKind {
    /// A plain 64-bit value.
    Scalar64,
    /// A segment descriptor.
    Segment,
    /// A table descriptor (base + limit).
    Table,
}

impl fmt::Display for RegisterKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Scalar64 => "64-bit value",
            Self::Segment => "segment descriptor",
            Self::Table => "table descriptor",
        })
    }
}

/// x86 segment descriptor state as exchanged with a hypervisor.
///
/// The fields mirror the architectural descriptor bits rather than any
/// backend's packed representation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SegmentRegister {
    /// Segment base address.
    pub base: u64,
    /// Segment limit.
    pub limit: u32,
    /// Visible selector.
    pub selector: u16,
    /// 4-bit descriptor type field.
    pub segment_type: u8,
    /// `true` for code/data descriptors (`S = 1`), `false` for system descriptors.
    pub non_system: bool,
    /// Descriptor privilege level (0-3).
    pub descriptor_privilege_level: u8,
    /// Descriptor present bit.
    pub present: bool,
    /// Available bit (software usable).
    pub available: bool,
    /// 64-bit code segment (`CS.L`).
    pub long_mode: bool,
    /// Default operand size (`CS.D` / `SS.B`).
    pub default_operand_size: bool,
    /// Limit granularity (4 KiB units).
    pub granularity: bool,
}

impl SegmentRegister {
    /// 64-bit kernel code segment.
    pub const fn code64(selector: u16) -> Self {
        Self {
            base: 0,
            limit: 0xFFFF_FFFF,
            selector,
            segment_type: 0xB,
            non_system: true,
            descriptor_privilege_level: 0,
            present: true,
            available: false,
            long_mode: true,
            default_operand_size: false,
            granularity: true,
        }
    }

    /// 32-bit flat code segment (the Linux `__BOOT_CS` state).
    pub const fn code32(selector: u16) -> Self {
        Self {
            base: 0,
            limit: 0xFFFF_FFFF,
            selector,
            segment_type: 0xB,
            non_system: true,
            descriptor_privilege_level: 0,
            present: true,
            available: false,
            long_mode: false,
            default_operand_size: true,
            granularity: true,
        }
    }

    /// Read/write data segment.
    pub const fn data(selector: u16) -> Self {
        Self {
            base: 0,
            limit: 0xFFFF_FFFF,
            selector,
            segment_type: 0x3,
            non_system: true,
            descriptor_privilege_level: 0,
            present: true,
            available: false,
            long_mode: false,
            default_operand_size: true,
            granularity: true,
        }
    }

    /// Busy 64-bit TSS descriptor.
    pub const fn tss64_busy(selector: u16) -> Self {
        Self {
            base: 0,
            limit: 0x67,
            selector,
            segment_type: 0xB,
            non_system: false,
            descriptor_privilege_level: 0,
            present: true,
            available: false,
            long_mode: false,
            default_operand_size: false,
            granularity: false,
        }
    }

    /// LDT descriptor.
    pub const fn ldt(selector: u16) -> Self {
        Self {
            base: 0,
            limit: 0xFFFF,
            selector,
            segment_type: 0x2,
            non_system: false,
            descriptor_privilege_level: 0,
            present: true,
            available: false,
            long_mode: false,
            default_operand_size: false,
            granularity: false,
        }
    }

    /// Returns `true` if the bit-field values fit their architectural widths.
    pub const fn is_valid(&self) -> bool {
        self.segment_type <= 0xF && self.descriptor_privilege_level <= 3
    }
}

/// Descriptor-table register state (`GDTR` / `IDTR`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableRegister {
    /// Table base address.
    pub base: u64,
    /// Table limit in bytes.
    pub limit: u16,
}

impl TableRegister {
    /// Creates a table register from a base and limit.
    pub const fn new(base: u64, limit: u16) -> Self {
        Self { base, limit }
    }
}

/// Value assigned to a register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisterValue {
    /// Value for a [`RegisterKind::Scalar64`] register.
    Scalar64(u64),
    /// Value for a [`RegisterKind::Segment`] register.
    Segment(SegmentRegister),
    /// Value for a [`RegisterKind::Table`] register.
    Table(TableRegister),
}

impl RegisterValue {
    /// Returns the kind of this value.
    pub const fn kind(&self) -> RegisterKind {
        match self {
            Self::Scalar64(_) => RegisterKind::Scalar64,
            Self::Segment(_) => RegisterKind::Segment,
            Self::Table(_) => RegisterKind::Table,
        }
    }

    /// Returns the scalar value, if this is one.
    pub const fn as_scalar64(&self) -> Option<u64> {
        match self {
            Self::Scalar64(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the segment value, if this is one.
    pub const fn as_segment(&self) -> Option<SegmentRegister> {
        match self {
            Self::Segment(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the table value, if this is one.
    pub const fn as_table(&self) -> Option<TableRegister> {
        match self {
            Self::Table(value) => Some(*value),
            _ => None,
        }
    }
}

/// A register name paired with the value to write into it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegisterAssignment {
    /// Register to write.
    pub name: RegisterName,
    /// Value to write.
    pub value: RegisterValue,
}

impl RegisterAssignment {
    /// Creates an assignment for a 64-bit scalar register.
    pub const fn scalar64(name: RegisterName, value: u64) -> Self {
        Self {
            name,
            value: RegisterValue::Scalar64(value),
        }
    }

    /// Creates an assignment for a segment register.
    pub const fn segment(name: RegisterName, value: SegmentRegister) -> Self {
        Self {
            name,
            value: RegisterValue::Segment(value),
        }
    }

    /// Creates an assignment for a descriptor-table register.
    pub const fn table(name: RegisterName, value: TableRegister) -> Self {
        Self {
            name,
            value: RegisterValue::Table(value),
        }
    }

    /// Checks that the value kind matches the register kind.
    pub fn validate(&self) -> Result<()> {
        let expected = self.name.kind();
        let actual = self.value.kind();
        if expected != actual {
            return Err(Error::invalid_config(format!(
                "register {} expects a {expected}, got a {actual}",
                self.name
            )));
        }
        if let RegisterValue::Segment(segment) = self.value {
            if !segment.is_valid() {
                return Err(Error::invalid_config(format!(
                    "register {} has an out-of-range segment descriptor",
                    self.name
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn register_kinds_match_constructors() {
        let assignments = [
            RegisterAssignment::scalar64(RegisterName::Rip, 0x1000),
            RegisterAssignment::segment(RegisterName::Cs, SegmentRegister::code64(0x8)),
            RegisterAssignment::table(RegisterName::Gdtr, TableRegister::new(0, 0)),
        ];
        for assignment in assignments {
            assignment.validate().unwrap();
        }
    }

    #[test]
    fn mismatched_value_kind_is_rejected() {
        let assignment = RegisterAssignment::scalar64(RegisterName::Cs, 0);
        assert!(assignment.validate().is_err());
    }

    #[test]
    fn all_named_registers_round_trip_their_mnemonic() {
        for name in [
            RegisterName::Rax,
            RegisterName::Rip,
            RegisterName::Cr0,
            RegisterName::Efer,
            RegisterName::Cs,
            RegisterName::Tr,
            RegisterName::Gdtr,
            RegisterName::Pat,
        ] {
            assert_eq!(name.to_string(), name.mnemonic());
        }
    }
}
