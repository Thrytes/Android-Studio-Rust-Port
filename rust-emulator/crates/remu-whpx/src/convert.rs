//! Translation between `remu-core` types and the WHPX ABI.
//!
//! Every union read in this module is guarded by the exit reason or register
//! name that selected the union member; the safety comments state the invariant.

use remu_core::{
    error::{Error, Result},
    exit::{
        AccessSize, CpuidAccess, CpuidResult, ExceptionInfo, ExitReason, InstructionBytes,
        IoDirection, IoPortAccess, MemoryAccess, MemoryAccessType, MsrAccess,
    },
    register::{RegisterKind, RegisterName, RegisterValue, SegmentRegister, TableRegister},
};
use windows::Win32::System::Hypervisor::*;

/// Maximum instruction bytes WHPX can report.
const MAX_INSTRUCTION_BYTES: usize = 16;

/// Maps an engine register name to the WHPX register name.
pub(crate) fn register_name(name: RegisterName) -> Result<WHV_REGISTER_NAME> {
    Ok(match name {
        RegisterName::Rax => WHvX64RegisterRax,
        RegisterName::Rbx => WHvX64RegisterRbx,
        RegisterName::Rcx => WHvX64RegisterRcx,
        RegisterName::Rdx => WHvX64RegisterRdx,
        RegisterName::Rsi => WHvX64RegisterRsi,
        RegisterName::Rdi => WHvX64RegisterRdi,
        RegisterName::Rbp => WHvX64RegisterRbp,
        RegisterName::Rsp => WHvX64RegisterRsp,
        RegisterName::R8 => WHvX64RegisterR8,
        RegisterName::R9 => WHvX64RegisterR9,
        RegisterName::R10 => WHvX64RegisterR10,
        RegisterName::R11 => WHvX64RegisterR11,
        RegisterName::R12 => WHvX64RegisterR12,
        RegisterName::R13 => WHvX64RegisterR13,
        RegisterName::R14 => WHvX64RegisterR14,
        RegisterName::R15 => WHvX64RegisterR15,
        RegisterName::Rip => WHvX64RegisterRip,
        RegisterName::Rflags => WHvX64RegisterRflags,
        RegisterName::Cr0 => WHvX64RegisterCr0,
        RegisterName::Cr2 => WHvX64RegisterCr2,
        RegisterName::Cr3 => WHvX64RegisterCr3,
        RegisterName::Cr4 => WHvX64RegisterCr4,
        RegisterName::Cr8 => WHvX64RegisterCr8,
        RegisterName::Efer => WHvX64RegisterEfer,
        RegisterName::Cs => WHvX64RegisterCs,
        RegisterName::Ds => WHvX64RegisterDs,
        RegisterName::Es => WHvX64RegisterEs,
        RegisterName::Fs => WHvX64RegisterFs,
        RegisterName::Gs => WHvX64RegisterGs,
        RegisterName::Ss => WHvX64RegisterSs,
        RegisterName::Tr => WHvX64RegisterTr,
        RegisterName::Ldtr => WHvX64RegisterLdtr,
        RegisterName::Gdtr => WHvX64RegisterGdtr,
        RegisterName::Idtr => WHvX64RegisterIdtr,
        RegisterName::Pat => WHvX64RegisterPat,
        RegisterName::InternalActivity => WHvRegisterInternalActivityState,
        RegisterName::ApicId => WHvX64RegisterApicId,
        RegisterName::ApicVersion => WHvX64RegisterApicVersion,
        RegisterName::ApicBase => WHvX64RegisterApicBase,
        RegisterName::ApicTpr => WHvX64RegisterApicTpr,
        RegisterName::ApicEoi => WHvX64RegisterApicEoi,
        RegisterName::ApicIsr0 => WHvX64RegisterApicIsr0,
        RegisterName::ApicIsr1 => WHvX64RegisterApicIsr1,
        RegisterName::ApicIsr2 => WHvX64RegisterApicIsr2,
        RegisterName::ApicIsr3 => WHvX64RegisterApicIsr3,
        RegisterName::ApicIsr4 => WHvX64RegisterApicIsr4,
        RegisterName::ApicIsr5 => WHvX64RegisterApicIsr5,
        RegisterName::ApicIsr6 => WHvX64RegisterApicIsr6,
        RegisterName::ApicIsr7 => WHvX64RegisterApicIsr7,
        RegisterName::ApicIrr0 => WHvX64RegisterApicIrr0,
        RegisterName::ApicIrr1 => WHvX64RegisterApicIrr1,
        RegisterName::ApicIrr2 => WHvX64RegisterApicIrr2,
        RegisterName::ApicIrr3 => WHvX64RegisterApicIrr3,
        RegisterName::ApicIrr4 => WHvX64RegisterApicIrr4,
        RegisterName::ApicIrr5 => WHvX64RegisterApicIrr5,
        RegisterName::ApicIrr6 => WHvX64RegisterApicIrr6,
        RegisterName::ApicIrr7 => WHvX64RegisterApicIrr7,
        RegisterName::ApicCurrentCount => WHvX64RegisterApicCurrentCount,
        RegisterName::ApicInitCount => WHvX64RegisterApicInitCount,
        RegisterName::ApicDivide => WHvX64RegisterApicDivide,
        other => {
            return Err(Error::invalid_config(format!(
                "register {other} is not supported by the WHPX backend yet"
            )));
        }
    })
}

/// Converts an engine register value into the WHPX union.
///
/// The assignment is validated before this is called, so the union member
/// matches the register name.
pub(crate) fn register_value(value: RegisterValue) -> WHV_REGISTER_VALUE {
    let mut result = WHV_REGISTER_VALUE::default();
    match value {
        RegisterValue::Scalar64(value) => result.Reg64 = value,
        RegisterValue::Segment(segment) => result.Segment = segment_to_whv(segment),
        RegisterValue::Table(table) => {
            result.Table = WHV_X64_TABLE_REGISTER {
                Pad: [0; 3],
                Limit: table.limit,
                Base: table.base,
            }
        }
    }
    result
}

/// Reads one register value returned by WHPX for a register that was requested.
pub(crate) fn read_register_value(
    name: RegisterName,
    value: &WHV_REGISTER_VALUE,
) -> Result<RegisterValue> {
    Ok(match name.kind() {
        RegisterKind::Scalar64 => {
            // SAFETY: `name` was requested from WHPX, which fills the union
            // member matching the register; scalar registers use Reg64.
            RegisterValue::Scalar64(unsafe { value.Reg64 })
        }
        RegisterKind::Segment => {
            // SAFETY: same invariant; segment registers use Segment.
            let segment = unsafe { value.Segment };
            RegisterValue::Segment(segment_from_whv(&segment))
        }
        RegisterKind::Table => {
            // SAFETY: same invariant; descriptor-table registers use Table.
            let table = unsafe { value.Table };
            RegisterValue::Table(TableRegister::new(table.Base, table.Limit))
        }
    })
}

fn segment_to_whv(segment: SegmentRegister) -> WHV_X64_SEGMENT_REGISTER {
    WHV_X64_SEGMENT_REGISTER {
        Base: segment.base,
        Limit: segment.limit,
        Selector: segment.selector,
        Anonymous: WHV_X64_SEGMENT_REGISTER_0 {
            Attributes: pack_segment_attributes(&segment),
        },
    }
}

fn segment_from_whv(segment: &WHV_X64_SEGMENT_REGISTER) -> SegmentRegister {
    // SAFETY: WHV_X64_SEGMENT_REGISTER_0 is a union of a bitfield struct and a
    // u16; reading the u16 member is always valid.
    let attributes = unsafe { segment.Anonymous.Attributes };
    SegmentRegister {
        base: segment.Base,
        limit: segment.Limit,
        selector: segment.Selector,
        segment_type: (attributes & 0xF) as u8,
        non_system: attributes & (1 << 4) != 0,
        descriptor_privilege_level: ((attributes >> 5) & 0x3) as u8,
        present: attributes & (1 << 7) != 0,
        available: attributes & (1 << 12) != 0,
        long_mode: attributes & (1 << 13) != 0,
        default_operand_size: attributes & (1 << 14) != 0,
        granularity: attributes & (1 << 15) != 0,
    }
}

/// Packs semantic segment fields into the WHV attribute word.
///
/// Layout (WinHvPlatformDefs.h): type[0:4], S[4], DPL[5:7], P[7], reserved[8:12],
/// AVL[12], L[13], DB[14], G[15].
fn pack_segment_attributes(segment: &SegmentRegister) -> u16 {
    let mut attributes = u16::from(segment.segment_type & 0xF);
    if segment.non_system {
        attributes |= 1 << 4;
    }
    attributes |= (u16::from(segment.descriptor_privilege_level) & 0x3) << 5;
    if segment.present {
        attributes |= 1 << 7;
    }
    if segment.available {
        attributes |= 1 << 12;
    }
    if segment.long_mode {
        attributes |= 1 << 13;
    }
    if segment.default_operand_size {
        attributes |= 1 << 14;
    }
    if segment.granularity {
        attributes |= 1 << 15;
    }
    attributes
}

fn instruction_bytes(bytes: &[u8], count: u8) -> InstructionBytes {
    let count = usize::from(count).min(MAX_INSTRUCTION_BYTES);
    InstructionBytes::new(&bytes[..count])
}

/// Converts a WHPX exit context into the platform-independent exit reason.
pub(crate) fn exit_reason(context: &WHV_RUN_VP_EXIT_CONTEXT) -> Result<ExitReason> {
    let reason = context.ExitReason;

    if reason == WHvRunVpExitReasonX64ApicEoi {
        // SAFETY: the WHPX exit tag selects the ApicEoi union field.
        let vector = unsafe { context.Anonymous.ApicEoi.InterruptVector };
        Ok(ExitReason::ApicEoi(vector.try_into().map_err(|_| {
            remu_core::Error::InvalidState("invalid WHPX EOI vector".into())
        })?))
    } else if reason == WHvRunVpExitReasonX64Halt {
        Ok(ExitReason::Halt)
    } else if reason == WHvRunVpExitReasonX64IoPortAccess {
        io_port_access(context)
    } else if reason == WHvRunVpExitReasonMemoryAccess {
        memory_access(context)
    } else if reason == WHvRunVpExitReasonX64Cpuid {
        Ok(cpuid_access(context))
    } else if reason == WHvRunVpExitReasonX64MsrAccess {
        Ok(msr_access(context))
    } else if reason == WHvRunVpExitReasonException {
        Ok(exception(context))
    } else if reason == WHvRunVpExitReasonX64InterruptWindow {
        Ok(ExitReason::InterruptWindow)
    } else if reason == WHvRunVpExitReasonCanceled {
        Ok(ExitReason::Canceled)
    } else if reason == WHvRunVpExitReasonUnsupportedFeature {
        // SAFETY: ExitReason selects the UnsupportedFeature member of the union.
        let unsupported = unsafe { context.Anonymous.UnsupportedFeature };
        Ok(ExitReason::UnsupportedFeature {
            code: unsupported.FeatureCode.0 as u32,
        })
    } else if reason == WHvRunVpExitReasonInvalidVpRegisterValue {
        Ok(ExitReason::InvalidVpRegisterValue)
    } else if reason == WHvRunVpExitReasonUnrecoverableException {
        Ok(ExitReason::UnrecoverableException)
    } else {
        Ok(ExitReason::Unknown {
            reason: reason.0 as u32,
        })
    }
}

fn io_port_access(context: &WHV_RUN_VP_EXIT_CONTEXT) -> Result<ExitReason> {
    // SAFETY: the caller checked ExitReason == WHvRunVpExitReasonX64IoPortAccess,
    // which selects the IoPortAccess member of the union.
    let io = unsafe { context.Anonymous.IoPortAccess };
    // SAFETY: AccessInfo is a union of a bitfield struct and a u32; reading the
    // u32 member is always valid.
    let info = unsafe { io.AccessInfo.AsUINT32 };

    // Layout (WinHvPlatformDefs.h): IsWrite[0], AccessSize[1:4], StringOp[4],
    // RepPrefix[5].
    let is_write = info & 1 != 0;
    let size = access_size((info >> 1) & 0x7)?;
    let instruction_length = match context.VpContext._bitfield & 0xF {
        0 => None,
        length => Some(length),
    };

    Ok(ExitReason::IoPort(IoPortAccess {
        port: io.PortNumber,
        direction: if is_write {
            IoDirection::Out
        } else {
            IoDirection::In
        },
        size,
        string_op: info & (1 << 4) != 0,
        rep_prefix: info & (1 << 5) != 0,
        rax: io.Rax,
        rip: context.VpContext.Rip,
        instruction_length,
        instruction: instruction_bytes(&io.InstructionBytes, io.InstructionByteCount),
    }))
}

/// Decodes `WHV_X64_IO_PORT_ACCESS_INFO.AccessSize`.
///
/// WHPX reports the access width in bytes: 1 = byte, 2 = word, 4 = dword. This
/// matches QEMU's WHPX backend and was verified for the 1-byte case on real
/// hardware by the smoke test. The field is only 3 bits wide, so the encoding of
/// 8-byte port I/O is unverified; it is rejected instead of being guessed.
fn access_size(raw: u32) -> Result<AccessSize> {
    match raw {
        1 => Ok(AccessSize::Byte),
        2 => Ok(AccessSize::Word),
        4 => Ok(AccessSize::Dword),
        other => Err(Error::Backend {
            backend: "whpx",
            details: format!("WHPX reported unsupported I/O access size encoding {other}"),
        }),
    }
}

fn memory_access(context: &WHV_RUN_VP_EXIT_CONTEXT) -> Result<ExitReason> {
    // SAFETY: the caller checked ExitReason == WHvRunVpExitReasonMemoryAccess,
    // which selects the MemoryAccess member of the union.
    let memory = unsafe { context.Anonymous.MemoryAccess };
    // SAFETY: AccessInfo is a union of a bitfield struct and a u32; reading the
    // u32 member is always valid.
    let info = unsafe { memory.AccessInfo.AsUINT32 };

    // Layout (WinHvPlatformDefs.h): AccessType[0:2], GpaUnmapped[2],
    // GvaValid[3].
    let access = match info & 0x3 {
        0 => MemoryAccessType::Read,
        1 => MemoryAccessType::Write,
        2 => MemoryAccessType::Execute,
        other => {
            return Err(Error::Backend {
                backend: "whpx",
                details: format!("WHPX reported an unknown memory access type {other}"),
            });
        }
    };
    let gva_valid = info & (1 << 3) != 0;

    Ok(ExitReason::MemoryAccess(MemoryAccess {
        gpa: remu_core::address::GuestAddress::new(memory.Gpa),
        gva: gva_valid.then_some(memory.Gva),
        access,
        instruction: instruction_bytes(&memory.InstructionBytes, memory.InstructionByteCount),
    }))
}

fn cpuid_access(context: &WHV_RUN_VP_EXIT_CONTEXT) -> ExitReason {
    // SAFETY: the caller checked ExitReason == WHvRunVpExitReasonX64Cpuid,
    // which selects the CpuidAccess member of the union.
    let cpuid = unsafe { context.Anonymous.CpuidAccess };
    ExitReason::Cpuid(CpuidAccess {
        leaf: cpuid.Rax as u32,
        subleaf: cpuid.Rcx as u32,
        default_result: CpuidResult {
            eax: cpuid.DefaultResultRax as u32,
            ebx: cpuid.DefaultResultRbx as u32,
            ecx: cpuid.DefaultResultRcx as u32,
            edx: cpuid.DefaultResultRdx as u32,
        },
    })
}

fn msr_access(context: &WHV_RUN_VP_EXIT_CONTEXT) -> ExitReason {
    // SAFETY: the caller checked ExitReason == WHvRunVpExitReasonX64MsrAccess,
    // which selects the MsrAccess member of the union.
    let msr = unsafe { context.Anonymous.MsrAccess };
    // SAFETY: AccessInfo is a union of a bitfield struct and a u32; reading the
    // u32 member is always valid.
    let info = unsafe { msr.AccessInfo.AsUINT32 };
    ExitReason::MsrAccess(MsrAccess {
        msr: msr.MsrNumber,
        is_write: info & 1 != 0,
        value: (msr.Rdx << 32) | (msr.Rax & 0xFFFF_FFFF),
    })
}

fn exception(context: &WHV_RUN_VP_EXIT_CONTEXT) -> ExitReason {
    // SAFETY: the caller checked ExitReason == WHvRunVpExitReasonException,
    // which selects the VpException member of the union.
    let exception = unsafe { context.Anonymous.VpException };
    // SAFETY: ExceptionInfo is a union of a bitfield struct and a u32; reading
    // the u32 member is always valid.
    let info = unsafe { exception.ExceptionInfo.AsUINT32 };
    ExitReason::Exception(ExceptionInfo {
        vector: exception.ExceptionType,
        error_code: (info & 1 != 0).then_some(exception.ErrorCode),
        rip: context.VpContext.Rip,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_attributes_round_trip() {
        for segment in [
            SegmentRegister::code64(0x8),
            SegmentRegister::data(0x10),
            SegmentRegister::tss64_busy(0x18),
            SegmentRegister::ldt(0),
        ] {
            let whv = segment_to_whv(segment);
            let back = segment_from_whv(&whv);
            assert_eq!(back, segment);
        }
    }

    #[test]
    fn code_segment_attributes_match_architectural_layout() {
        let attributes = pack_segment_attributes(&SegmentRegister::code64(0x8));
        // type=0xB, S=1, DPL=0, P=1, L=1, G=1
        assert_eq!(attributes, 0xA09B);
    }

    #[test]
    fn access_size_encoding_is_rejected_when_unknown() {
        assert_eq!(access_size(1).unwrap(), AccessSize::Byte);
        assert_eq!(access_size(2).unwrap(), AccessSize::Word);
        assert_eq!(access_size(4).unwrap(), AccessSize::Dword);
        assert!(access_size(0).is_err());
        assert!(access_size(8).is_err());
    }
}
