//! Platform-independent descriptions of VM exits.

use core::fmt;

use crate::address::GuestAddress;

/// Size of a port or memory access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessSize {
    /// One byte.
    Byte,
    /// Two bytes.
    Word,
    /// Four bytes.
    Dword,
    /// Eight bytes.
    Qword,
}

impl AccessSize {
    /// Size in bytes.
    pub const fn bytes(self) -> u8 {
        match self {
            Self::Byte => 1,
            Self::Word => 2,
            Self::Dword => 4,
            Self::Qword => 8,
        }
    }

    /// Returns the access size for a byte count of 1, 2, 4 or 8.
    pub const fn from_bytes(bytes: u8) -> Option<Self> {
        match bytes {
            1 => Some(Self::Byte),
            2 => Some(Self::Word),
            4 => Some(Self::Dword),
            8 => Some(Self::Qword),
            _ => None,
        }
    }
}

impl fmt::Display for AccessSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Byte => "byte",
            Self::Word => "word",
            Self::Dword => "dword",
            Self::Qword => "qword",
        })
    }
}

/// Up to 16 bytes of the instruction that caused an exit.
///
/// The buffer is fixed-size: exit handling never allocates.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct InstructionBytes {
    bytes: [u8; 16],
    len: u8,
}

impl InstructionBytes {
    /// Maximum number of instruction bytes retained.
    pub const CAPACITY: usize = 16;

    /// Captures at most [`Self::CAPACITY`] bytes from `source`.
    pub fn new(source: &[u8]) -> Self {
        let mut bytes = [0u8; Self::CAPACITY];
        let len = source.len().min(Self::CAPACITY);
        bytes[..len].copy_from_slice(&source[..len]);
        Self {
            bytes,
            len: len as u8,
        }
    }

    /// Captured bytes.
    pub fn as_slice(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }

    /// Returns `true` if no bytes were captured.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl fmt::Debug for InstructionBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("InstructionBytes(")?;
        for (index, byte) in self.as_slice().iter().enumerate() {
            if index > 0 {
                f.write_str(" ")?;
            }
            write!(f, "{byte:02x}")?;
        }
        f.write_str(")")
    }
}

/// Direction of an I/O port access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IoDirection {
    /// Guest reads from the port (`in`).
    In,
    /// Guest writes to the port (`out`).
    Out,
}

impl fmt::Display for IoDirection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::In => "in",
            Self::Out => "out",
        })
    }
}

/// Details of an I/O port VM exit.
///
/// For an `out` access the value written by the guest is already in
/// [`IoPortAccess::rax`]. For an `in` access the handler must place the value
/// into `RAX` before resuming the guest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IoPortAccess {
    /// Port number.
    pub port: u16,
    /// Direction of the access.
    pub direction: IoDirection,
    /// Access width.
    pub size: AccessSize,
    /// `true` for string I/O (`ins`/`outs`).
    pub string_op: bool,
    /// `true` when the string I/O instruction had a `rep` prefix.
    pub rep_prefix: bool,
    /// Value of `RAX` at the time of the exit.
    pub rax: u64,
    /// Guest instruction pointer of the accessing instruction.
    pub rip: u64,
    /// Length of the accessing instruction when the backend reports it.
    ///
    /// Backends that do not decode instructions for the caller leave this as
    /// `None`; the handler is then responsible for decoding
    /// [`IoPortAccess::instruction`].
    pub instruction_length: Option<u8>,
    /// Leading bytes of the accessing instruction.
    pub instruction: InstructionBytes,
}

impl IoPortAccess {
    /// Returns the instruction length reported by the backend, or decodes it
    /// from the instruction bytes for the common x86 I/O encodings.
    ///
    /// The decode covers `in`/`out` with the `DX` or `imm8` port forms
    /// (`0xE4`-`0xEF`) without prefixes. Returns `None` when the length is
    /// unknown and the bytes are not one of those forms.
    pub fn effective_instruction_length(&self) -> Option<u8> {
        if let Some(length) = self.instruction_length.filter(|length| *length > 0) {
            return Some(length);
        }
        match self.instruction.as_slice().first().copied() {
            Some(0xEC..=0xEF) => Some(1),
            Some(0xE4..=0xE7) => Some(2),
            _ => None,
        }
    }
}

/// Type of a memory access that caused a VM exit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryAccessType {
    /// Guest read.
    Read,
    /// Guest write.
    Write,
    /// Guest instruction fetch.
    Execute,
}

impl fmt::Display for MemoryAccessType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Execute => "execute",
        })
    }
}

/// Details of a guest-memory VM exit (for example an unmapped GPA).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryAccess {
    /// Guest-physical address that was accessed.
    pub gpa: GuestAddress,
    /// Guest-virtual address when the backend can translate it.
    pub gva: Option<u64>,
    /// Kind of access.
    pub access: MemoryAccessType,
    /// Leading bytes of the accessing instruction.
    pub instruction: InstructionBytes,
}

/// Result of a `CPUID` instruction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuidResult {
    /// `EAX` result.
    pub eax: u32,
    /// `EBX` result.
    pub ebx: u32,
    /// `ECX` result.
    pub ecx: u32,
    /// `EDX` result.
    pub edx: u32,
}

/// Details of a `CPUID` VM exit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuidAccess {
    /// Requested leaf (`EAX`).
    pub leaf: u32,
    /// Requested subleaf (`ECX`).
    pub subleaf: u32,
    /// Result the hypervisor would have returned without interception.
    pub default_result: CpuidResult,
}

/// Details of an MSR VM exit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MsrAccess {
    /// MSR index.
    pub msr: u32,
    /// `true` for a write, `false` for a read.
    pub is_write: bool,
    /// Value being written, or zero for a read.
    pub value: u64,
}

/// Details of a guest exception exit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExceptionInfo {
    /// Architectural exception vector.
    pub vector: u8,
    /// Error code pushed by the CPU, when the exception has one.
    pub error_code: Option<u32>,
    /// Guest instruction pointer that raised the exception.
    pub rip: u64,
}

/// Reason a virtual CPU returned to the host.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExitReason {
    /// The guest executed `hlt`.
    Halt,
    /// A local APIC retired a level-triggered vector.
    ApicEoi(u8),
    /// The guest accessed an I/O port.
    IoPort(IoPortAccess),
    /// The guest accessed memory that the hypervisor could not translate.
    MemoryAccess(MemoryAccess),
    /// The guest executed `cpuid`.
    Cpuid(CpuidAccess),
    /// The guest accessed a model-specific register.
    MsrAccess(MsrAccess),
    /// The guest raised an exception.
    Exception(ExceptionInfo),
    /// The guest is ready to receive an interrupt.
    InterruptWindow,
    /// Execution was canceled by the host.
    Canceled,
    /// The guest used a feature the hypervisor does not support.
    UnsupportedFeature {
        /// Hypervisor-specific feature code.
        code: u32,
    },
    /// The virtual processor holds an invalid register value.
    InvalidVpRegisterValue,
    /// The guest hit an unrecoverable exception (for example a triple fault).
    UnrecoverableException,
    /// An exit reason this version of the engine does not know about.
    Unknown {
        /// Raw platform exit reason.
        reason: u32,
    },
}

impl fmt::Display for ExitReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ApicEoi(v) => write!(f, "APIC EOI {v}"),
            Self::Halt => f.write_str("halt"),
            Self::IoPort(io) => write!(
                f,
                "io {} port {:#06x} ({}) rax={:#x} rip={:#x}",
                io.direction, io.port, io.size, io.rax, io.rip
            ),
            Self::MemoryAccess(memory) => {
                write!(f, "memory {} gpa {}", memory.access, memory.gpa)?;
                if let Some(gva) = memory.gva {
                    write!(f, " gva {gva:#x}")?;
                }
                Ok(())
            }
            Self::Cpuid(cpuid) => {
                write!(
                    f,
                    "cpuid leaf {:#x} subleaf {:#x}",
                    cpuid.leaf, cpuid.subleaf
                )
            }
            Self::MsrAccess(msr) => write!(
                f,
                "msr {} {:#x} value {:#x}",
                if msr.is_write { "write" } else { "read" },
                msr.msr,
                msr.value
            ),
            Self::Exception(exception) => write!(
                f,
                "exception vector {:#04x} rip {:#x}",
                exception.vector, exception.rip
            ),
            Self::InterruptWindow => f.write_str("interrupt window"),
            Self::Canceled => f.write_str("canceled"),
            Self::UnsupportedFeature { code } => write!(f, "unsupported feature {code:#x}"),
            Self::InvalidVpRegisterValue => f.write_str("invalid vp register value"),
            Self::UnrecoverableException => f.write_str("unrecoverable exception"),
            Self::Unknown { reason } => write!(f, "unknown exit reason {reason:#x}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instruction_bytes_are_bounded() {
        let bytes = InstructionBytes::new(&[0xAA; 32]);
        assert_eq!(bytes.as_slice().len(), InstructionBytes::CAPACITY);
        assert!(bytes.as_slice().iter().all(|byte| *byte == 0xAA));

        let short = InstructionBytes::new(&[0xEE]);
        assert_eq!(short.as_slice(), &[0xEE]);
        assert!(!short.is_empty());
        assert!(InstructionBytes::default().is_empty());
    }

    #[test]
    fn access_sizes_round_trip() {
        for size in [
            AccessSize::Byte,
            AccessSize::Word,
            AccessSize::Dword,
            AccessSize::Qword,
        ] {
            assert_eq!(AccessSize::from_bytes(size.bytes()), Some(size));
        }
        assert_eq!(AccessSize::from_bytes(3), None);
    }
}
