//! Control-flow tests for the smoke runner using a scripted in-memory backend.
//!
//! These verify the engine's exit handling without a hypervisor. The real
//! virtualization path is covered by `remu-whpx`'s integration tests; the
//! scripted backend below is a test double only and is not shipped as a backend.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
};

use remu_core::{
    address::{GuestAddress, MemoryFlags, MemoryRegion},
    error::{Error, Result},
    exit::{
        AccessSize, ExitReason, InstructionBytes, IoDirection, IoPortAccess, MemoryAccess,
        MemoryAccessType,
    },
    guest_x86_64 as guest,
    hypervisor::{InterruptRequest, MmioDispatcher, RunHandle, VirtualCpu, VirtualMachine},
    register::{RegisterAssignment, RegisterName, RegisterValue},
    smoke::{run_smoke_test, ExitAction, SmokeOptions},
};

#[derive(Default)]
struct State {
    script: VecDeque<ExitReason>,
    registers: HashMap<RegisterName, RegisterValue>,
}

struct ScriptedVm {
    state: Rc<RefCell<State>>,
    memory: RefCell<Vec<(MemoryRegion, Vec<u8>)>>,
}

impl ScriptedVm {
    fn new(script: Vec<ExitReason>) -> Self {
        Self {
            state: Rc::new(RefCell::new(State {
                script: script.into(),
                ..State::default()
            })),
            memory: RefCell::new(Vec::new()),
        }
    }
}

struct ScriptedVcpu {
    state: Rc<RefCell<State>>,
    index: u32,
}

impl VirtualMachine for ScriptedVm {
    fn map_memory(&mut self, region: MemoryRegion) -> Result<()> {
        let mut memory = self.memory.borrow_mut();
        if memory
            .iter()
            .any(|(existing, _)| existing.overlaps(region.gpa(), region.size()))
        {
            return Err(Error::MemoryOverlap {
                gpa: region.gpa(),
                size: region.size(),
            });
        }
        memory.push((region, vec![0u8; region.size() as usize]));
        Ok(())
    }

    fn unmap_memory(&mut self, gpa: GuestAddress, size: u64) -> Result<()> {
        let mut memory = self.memory.borrow_mut();
        let index = memory
            .iter()
            .position(|(region, _)| region.gpa() == gpa && region.size() == size)
            .ok_or(Error::UnmappedGuestMemory { gpa, size })?;
        memory.remove(index);
        Ok(())
    }

    fn read_memory(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()> {
        let memory = self.memory.borrow();
        let (region, data) = memory
            .iter()
            .find(|(region, _)| region.contains_range(gpa, buffer.len() as u64))
            .ok_or(Error::UnmappedGuestMemory {
                gpa,
                size: buffer.len() as u64,
            })?;
        let offset = (gpa.raw() - region.gpa().raw()) as usize;
        buffer.copy_from_slice(&data[offset..offset + buffer.len()]);
        Ok(())
    }

    fn write_memory(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()> {
        let mut memory = self.memory.borrow_mut();
        let (region, data) = memory
            .iter_mut()
            .find(|(region, _)| region.contains_range(gpa, buffer.len() as u64))
            .ok_or(Error::UnmappedGuestMemory {
                gpa,
                size: buffer.len() as u64,
            })?;
        let offset = (gpa.raw() - region.gpa().raw()) as usize;
        data[offset..offset + buffer.len()].copy_from_slice(buffer);
        Ok(())
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        self.memory
            .borrow()
            .iter()
            .map(|(region, _)| *region)
            .collect()
    }

    fn create_vcpu(&mut self, index: u32) -> Result<Box<dyn VirtualCpu>> {
        Ok(Box::new(ScriptedVcpu {
            state: Rc::clone(&self.state),
            index,
        }))
    }

    fn shutdown(&mut self) -> Result<()> {
        Ok(())
    }
}

impl VirtualCpu for ScriptedVcpu {
    fn index(&self) -> u32 {
        self.index
    }

    fn set_registers(&mut self, assignments: &[RegisterAssignment]) -> Result<()> {
        let mut state = self.state.borrow_mut();
        for assignment in assignments {
            assignment.validate()?;
            state.registers.insert(assignment.name, assignment.value);
        }
        Ok(())
    }

    fn get_registers(&mut self, names: &[RegisterName]) -> Result<Vec<RegisterValue>> {
        let state = self.state.borrow();
        names
            .iter()
            .map(|name| {
                state
                    .registers
                    .get(name)
                    .copied()
                    .ok_or_else(|| Error::InvalidConfig(format!("register {name} was not set")))
            })
            .collect()
    }

    fn run(&mut self) -> Result<ExitReason> {
        self.state
            .borrow_mut()
            .script
            .pop_front()
            .ok_or(Error::StepLimitExceeded { limit: 0 })
    }

    fn run_handle(&self) -> Option<Box<dyn RunHandle>> {
        None
    }

    fn request_interrupt(&mut self, _request: InterruptRequest) -> Result<()> {
        Ok(())
    }

    fn emulate_mmio(
        &mut self,
        _dispatcher: &mut dyn MmioDispatcher,
        _memory: &dyn remu_core::mmio::GuestMemoryIo,
    ) -> Result<bool> {
        Ok(false)
    }
}

fn io_exit() -> ExitReason {
    ExitReason::IoPort(IoPortAccess {
        port: guest::IO_PORT,
        direction: IoDirection::Out,
        size: AccessSize::Byte,
        string_op: false,
        rep_prefix: false,
        rax: u64::from(guest::IO_BYTE),
        rip: guest::CODE_GPA.raw(),
        instruction_length: Some(1),
        instruction: InstructionBytes::new(&[0xEE]),
    })
}

fn memory_write(gpa: GuestAddress) -> ExitReason {
    ExitReason::MemoryAccess(MemoryAccess {
        gpa,
        gva: Some(gpa.raw()),
        access: MemoryAccessType::Write,
        instruction: InstructionBytes::default(),
    })
}

#[test]
fn step_limit_stops_a_guest_that_never_halts() {
    let mut vm = ScriptedVm::new(vec![io_exit(); 10]);
    let error = run_smoke_test(&mut vm, &SmokeOptions { step_limit: 3 }).unwrap_err();
    assert!(matches!(error, Error::StepLimitExceeded { limit: 3 }));

    // The I/O handler really ran and wrote the marker back into the vCPU.
    let state = vm.state.borrow();
    assert_eq!(
        state.registers[&RegisterName::Rax],
        RegisterValue::Scalar64(guest::IO_MARKER)
    );
}

#[test]
fn unexpected_exit_is_reported() {
    let mut vm = ScriptedVm::new(vec![ExitReason::Canceled]);
    let error = run_smoke_test(&mut vm, &SmokeOptions::default()).unwrap_err();
    assert!(matches!(error, Error::UnexpectedExit { .. }));
}

#[test]
fn unmapped_memory_exit_maps_a_page_and_retries() {
    let mut vm = ScriptedVm::new(vec![
        memory_write(guest::DYNAMIC_PAGE_GPA),
        ExitReason::Halt,
    ]);
    let report = run_smoke_test(&mut vm, &SmokeOptions::default()).unwrap();

    assert_eq!(report.exits.len(), 2);
    assert!(matches!(
        report.exits[0].action,
        ExitAction::MappedMemory { gpa, size }
            if gpa == guest::DYNAMIC_PAGE_GPA && size == guest::DYNAMIC_PAGE_SIZE
    ));
    assert!(vm
        .memory
        .borrow()
        .iter()
        .any(|(region, _)| region.gpa() == guest::DYNAMIC_PAGE_GPA));
    // The scripted backend does not execute the guest, so the memory checks
    // fail; this test covers the mapping/retry path, not guest execution.
    assert!(!report.passed());
}

#[test]
fn halt_without_io_or_mapping_does_not_pass() {
    let mut vm = ScriptedVm::new(vec![ExitReason::Halt]);
    let report = run_smoke_test(&mut vm, &SmokeOptions::default()).unwrap();
    assert_eq!(report.exits.len(), 1);
    assert_eq!(report.checks.len(), 4);
    assert!(!report.passed());
}

#[test]
fn guest_region_is_mapped_before_execution() {
    let mut vm = ScriptedVm::new(vec![ExitReason::Halt]);
    run_smoke_test(&mut vm, &SmokeOptions::default()).unwrap();
    let memory = vm.memory.borrow();
    let (region, image) = &memory[0];
    assert_eq!(region.gpa(), GuestAddress::ZERO);
    assert_eq!(region.size(), guest::GUEST_RAM_SIZE);
    assert_eq!(region.flags(), MemoryFlags::READ_WRITE_EXECUTE);
    // The guest image was written into guest RAM: the entry point is not zero.
    let entry = guest::CODE_GPA.raw() as usize;
    assert!(image[entry..entry + 16].iter().any(|byte| *byte != 0));
}
