//! The virtualization smoke test.
//!
//! The test drives a real guest through the [`VirtualMachine`] abstraction: it maps
//! guest RAM, enters 64-bit long mode, executes instructions, handles VM exits and
//! verifies the architectural effects afterwards. It is used both by the diagnostic
//! CLI and by the backend integration tests, so a passing run proves that partition
//! creation, memory mapping, vCPU execution, exit handling and register write-back
//! all work end to end.

use crate::{
    address::{GuestAddress, MemoryFlags, MemoryRegion},
    error::{Error, Result},
    exit::{AccessSize, ExitReason, IoDirection, IoPortAccess, MemoryAccessType},
    guest_x86_64 as guest,
    hypervisor::{VirtualCpu, VirtualMachine},
    register::{RegisterAssignment, RegisterName},
};

/// Options controlling the smoke test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmokeOptions {
    /// Maximum number of VM exits to process before declaring the guest stuck.
    pub step_limit: u32,
}

impl Default for SmokeOptions {
    fn default() -> Self {
        Self { step_limit: 32 }
    }
}

/// What the engine did in response to an exit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitAction {
    /// The exit was emulated and the guest continued.
    Handled,
    /// A previously unmapped GPA was mapped and the instruction was retried.
    MappedMemory {
        /// Page that was mapped.
        gpa: GuestAddress,
        /// Size of the new mapping.
        size: u64,
    },
    /// The guest stopped (halt).
    Stopped,
}

/// One processed VM exit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExitRecord {
    /// 1-based exit number.
    pub index: u32,
    /// What the hypervisor reported.
    pub reason: ExitReason,
    /// What the engine did about it.
    pub action: ExitAction,
}

/// Result of comparing guest memory against an expected value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryCheck {
    /// Address that was checked.
    pub gpa: GuestAddress,
    /// Bytes the guest was expected to produce.
    pub expected: Vec<u8>,
    /// Bytes actually found in guest memory.
    pub actual: Vec<u8>,
    /// Set when the memory could not be read at all (for example unmapped).
    pub error: Option<String>,
}

impl MemoryCheck {
    /// Returns `true` if the read succeeded and the guest produced the expected bytes.
    pub fn passed(&self) -> bool {
        self.error.is_none() && self.expected == self.actual
    }
}

/// Outcome of a smoke-test run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SmokeReport {
    /// Number of exits processed.
    pub exit_count: u32,
    /// Every processed exit, in order.
    pub exits: Vec<ExitRecord>,
    /// Memory checks performed after the guest stopped.
    pub checks: Vec<MemoryCheck>,
}

impl SmokeReport {
    /// Returns `true` only if the guest halted after exercising both a handled
    /// I/O exit and an on-demand memory mapping, and every memory check passed.
    pub fn passed(&self) -> bool {
        self.exits
            .last()
            .is_some_and(|record| matches!(record.reason, ExitReason::Halt))
            && self
                .exits
                .iter()
                .any(|record| matches!(record.reason, ExitReason::IoPort(_)))
            && self
                .exits
                .iter()
                .any(|record| matches!(record.action, ExitAction::MappedMemory { .. }))
            && !self.checks.is_empty()
            && self.checks.iter().all(MemoryCheck::passed)
    }
}

/// Runs the smoke-test guest against `vm`.
///
/// The VM is left running: the caller decides when to call
/// [`VirtualMachine::shutdown`]. All virtual CPU handles created here are dropped
/// before returning, so shutdown can succeed immediately afterwards.
pub fn run_smoke_test(vm: &mut dyn VirtualMachine, options: &SmokeOptions) -> Result<SmokeReport> {
    vm.map_memory(guest::guest_memory_region()?)?;
    vm.write_memory(GuestAddress::ZERO, &guest::build_guest_ram())?;

    let mut vcpu = vm.create_vcpu(0)?;
    vcpu.set_registers(&guest::initial_registers())?;

    let mut report = SmokeReport::default();
    let mut dynamic_page_mapped = false;
    let mut halted = false;

    for step in 0..options.step_limit {
        let index = step + 1;
        let exit = vcpu.run()?;
        let action = match &exit {
            ExitReason::Halt => {
                halted = true;
                ExitAction::Stopped
            }
            ExitReason::IoPort(io) => handle_io_exit(&mut *vcpu, io)?,
            ExitReason::MemoryAccess(memory)
                if memory.access == MemoryAccessType::Write
                    && memory.gpa == guest::DYNAMIC_PAGE_GPA
                    && !dynamic_page_mapped =>
            {
                vm.map_memory(MemoryRegion::new(
                    guest::DYNAMIC_PAGE_GPA,
                    guest::DYNAMIC_PAGE_SIZE,
                    MemoryFlags::READ_WRITE,
                )?)?;
                dynamic_page_mapped = true;
                ExitAction::MappedMemory {
                    gpa: guest::DYNAMIC_PAGE_GPA,
                    size: guest::DYNAMIC_PAGE_SIZE,
                }
            }
            other => {
                return Err(Error::unexpected_exit(format!(
                    "exit {index} cannot be handled: {other}"
                )));
            }
        };
        report.exit_count = index;
        report.exits.push(ExitRecord {
            index,
            reason: exit,
            action,
        });
        if halted {
            break;
        }
    }

    if !halted {
        return Err(Error::StepLimitExceeded {
            limit: options.step_limit,
        });
    }

    drop(vcpu);

    check_u64(vm, &mut report, guest::DATA_GPA, guest::MAGIC_VALUE)?;
    check_u64(
        vm,
        &mut report,
        GuestAddress::new(guest::DATA_GPA.raw() + 8),
        guest::MAGIC_VALUE.wrapping_add(guest::ADDEND),
    )?;
    check_u64(
        vm,
        &mut report,
        GuestAddress::new(guest::DATA_GPA.raw() + 16),
        guest::IO_MARKER,
    )?;
    check_u64(
        vm,
        &mut report,
        guest::DYNAMIC_PAGE_GPA,
        guest::DYNAMIC_VALUE,
    )?;

    Ok(report)
}

fn handle_io_exit(vcpu: &mut dyn VirtualCpu, io: &IoPortAccess) -> Result<ExitAction> {
    if io.port != guest::IO_PORT || io.direction != IoDirection::Out {
        return Err(Error::unexpected_exit(format!(
            "unexpected I/O access: port {:#x} direction {}",
            io.port, io.direction
        )));
    }
    if io.size != AccessSize::Byte {
        return Err(Error::unexpected_exit(format!(
            "I/O access at port {:#x} has unexpected size {}",
            io.port, io.size
        )));
    }
    if (io.rax & 0xFF) as u8 != guest::IO_BYTE {
        return Err(Error::unexpected_exit(format!(
            "I/O access at port {:#x} wrote {:#x}, expected {:#x}",
            io.port,
            io.rax & 0xFF,
            guest::IO_BYTE
        )));
    }

    let length = io_instruction_length(io)?;
    let rip = io
        .rip
        .checked_add(u64::from(length))
        .ok_or_else(|| Error::unexpected_exit("I/O instruction pointer overflow"))?;

    // Emulate the I/O write and prove register write-back: the guest stores RAX
    // to memory right after the `out`, so the marker must come back on the host
    // side.
    vcpu.set_registers(&[
        RegisterAssignment::scalar64(RegisterName::Rax, guest::IO_MARKER),
        RegisterAssignment::scalar64(RegisterName::Rip, rip),
    ])?;
    Ok(ExitAction::Handled)
}

/// Returns the length of the instruction that performed the I/O access.
///
/// Backends that report it (WHPX) are trusted; otherwise the few x86 I/O
/// encodings the smoke guest can use are decoded from the instruction bytes.
fn io_instruction_length(io: &IoPortAccess) -> Result<u8> {
    io.effective_instruction_length().ok_or_else(|| {
        Error::unexpected_exit(format!(
            "cannot decode I/O instruction bytes {:02x?}",
            io.instruction.as_slice()
        ))
    })
}

fn check_u64(
    vm: &dyn VirtualMachine,
    report: &mut SmokeReport,
    gpa: GuestAddress,
    expected: u64,
) -> Result<()> {
    let mut buffer = [0u8; 8];
    let (actual, error) = match vm.read_memory(gpa, &mut buffer) {
        Ok(()) => (buffer.to_vec(), None),
        // Not finding the value is a failed expectation, not an engine error.
        Err(error @ Error::UnmappedGuestMemory { .. }) => (Vec::new(), Some(error.to_string())),
        Err(error) => return Err(error),
    };
    report.checks.push(MemoryCheck {
        gpa,
        expected: expected.to_le_bytes().to_vec(),
        actual,
        error,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exit::InstructionBytes;

    fn io_exit(bytes: &[u8], length: Option<u8>) -> IoPortAccess {
        IoPortAccess {
            port: guest::IO_PORT,
            direction: IoDirection::Out,
            size: AccessSize::Byte,
            string_op: false,
            rep_prefix: false,
            rax: u64::from(guest::IO_BYTE),
            rip: 0x1000,
            instruction_length: length,
            instruction: InstructionBytes::new(bytes),
        }
    }

    #[test]
    fn reported_instruction_length_wins() {
        assert_eq!(
            io_instruction_length(&io_exit(&[0xEE], Some(1))).unwrap(),
            1
        );
    }

    #[test]
    fn instruction_bytes_are_decoded_when_length_is_missing() {
        assert_eq!(io_instruction_length(&io_exit(&[0xEE], None)).unwrap(), 1);
        assert_eq!(
            io_instruction_length(&io_exit(&[0xE6, 0xE9], None)).unwrap(),
            2
        );
        assert!(io_instruction_length(&io_exit(&[0x90], None)).is_err());
    }

    #[test]
    fn report_requires_halt_io_mapping_and_passing_checks() {
        let io = ExitReason::IoPort(io_exit(&[0xEE], Some(1)));
        let mapped = ExitAction::MappedMemory {
            gpa: guest::DYNAMIC_PAGE_GPA,
            size: guest::DYNAMIC_PAGE_SIZE,
        };
        let mut report = SmokeReport {
            exit_count: 3,
            exits: vec![
                ExitRecord {
                    index: 1,
                    reason: io,
                    action: ExitAction::Handled,
                },
                ExitRecord {
                    index: 2,
                    reason: ExitReason::MemoryAccess(crate::exit::MemoryAccess {
                        gpa: guest::DYNAMIC_PAGE_GPA,
                        gva: None,
                        access: MemoryAccessType::Write,
                        instruction: InstructionBytes::default(),
                    }),
                    action: mapped,
                },
                ExitRecord {
                    index: 3,
                    reason: ExitReason::Halt,
                    action: ExitAction::Stopped,
                },
            ],
            checks: vec![MemoryCheck {
                gpa: guest::DATA_GPA,
                expected: vec![1],
                actual: vec![1],
                error: None,
            }],
        };
        assert!(report.passed());

        report.checks[0].actual = vec![2];
        assert!(!report.passed());
    }
}
