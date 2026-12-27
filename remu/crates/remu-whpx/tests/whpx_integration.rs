//! Integration tests against the real Windows Hypervisor Platform.
//!
//! WHPX must be enabled for these tests to exercise the hypervisor. When it is
//! not available they print the reason and return without asserting, so the suite
//! stays green on unsupported hosts; `remu check` reports the same reason with
//! remediation hints. No mock stands in for the real backend here.

#![cfg(windows)]

use remu_core::{
    address::{GuestAddress, MemoryFlags, MemoryRegion},
    error::Error,
    guest_x86_64 as guest,
    hypervisor::{Hypervisor, VirtualMachine, VmConfig},
    register::{RegisterAssignment, RegisterName, RegisterValue},
    smoke::{run_smoke_test, SmokeOptions},
};
use remu_whpx::WhpxHypervisor;
use std::sync::{Mutex, MutexGuard};

/// WHPX partition creation is serialized inside this test binary.
///
/// Creating several partitions from parallel test threads trips a WHPX/VMS
/// error about a duplicate partition name. Production code uses one partition
/// per emulator process, so this only constrains the parallel test harness.
static WHPX_TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    WHPX_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn available_backend() -> Option<(WhpxHypervisor, MutexGuard<'static, ()>)> {
    let guard = lock();
    let backend = WhpxHypervisor::new();
    let info = backend.probe();
    if !info.available {
        eprintln!("SKIPPED: WHPX is unavailable: {}", info.details);
        return None;
    }
    Some((backend, guard))
}

fn create_vm(backend: &WhpxHypervisor) -> Box<dyn VirtualMachine> {
    backend
        .create_vm(&VmConfig::default())
        .expect("WHPX should create a partition")
}

#[test]
fn smoke_guest_runs_on_real_hardware() {
    let Some((backend, _guard)) = available_backend() else {
        return;
    };
    let mut vm = create_vm(&backend);
    let report =
        run_smoke_test(&mut *vm, &SmokeOptions::default()).expect("smoke guest should run");
    assert!(report.passed(), "smoke report: {report:#?}");
    vm.shutdown().expect("clean shutdown");
}

#[test]
fn guest_memory_map_read_write_unmap() {
    let Some((backend, _guard)) = available_backend() else {
        return;
    };
    let mut vm = create_vm(&backend);
    let gpa = GuestAddress::new(0x10_0000);
    let region = MemoryRegion::new(gpa, 0x2000, MemoryFlags::READ_WRITE).unwrap();

    vm.map_memory(region).unwrap();
    vm.write_memory(gpa, b"remu").unwrap();
    let mut buffer = [0u8; 4];
    vm.read_memory(gpa, &mut buffer).unwrap();
    assert_eq!(&buffer, b"remu");

    // Overlapping and unaligned mappings are rejected with structured errors.
    assert!(matches!(
        vm.map_memory(region),
        Err(Error::MemoryOverlap { .. })
    ));
    let unaligned =
        MemoryRegion::new(GuestAddress::new(0x20_0001), 0x1000, MemoryFlags::READ).unwrap();
    assert!(matches!(
        vm.map_memory(unaligned),
        Err(Error::InvalidConfig(_))
    ));

    vm.unmap_memory(gpa, 0x2000).unwrap();
    assert!(matches!(
        vm.read_memory(gpa, &mut buffer),
        Err(Error::UnmappedGuestMemory { .. })
    ));
    vm.shutdown().unwrap();
}

#[test]
fn registers_round_trip_through_whpx() {
    let Some((backend, _guard)) = available_backend() else {
        return;
    };
    let mut vm = create_vm(&backend);
    let mut vcpu = vm.create_vcpu(0).unwrap();

    vcpu.set_registers(&guest::initial_registers()).unwrap();
    let values = vcpu
        .get_registers(&[
            RegisterName::Rax,
            RegisterName::Rip,
            RegisterName::Cs,
            RegisterName::Cr3,
        ])
        .unwrap();
    assert_eq!(values[0], RegisterValue::Scalar64(0));
    assert_eq!(values[1], RegisterValue::Scalar64(guest::CODE_GPA.raw()));
    let cs = values[2].as_segment().expect("CS is a segment register");
    assert_eq!(cs.selector, 0x8);
    assert!(cs.long_mode);
    assert_eq!(values[3], RegisterValue::Scalar64(guest::PML4_GPA.raw()));

    // A register name and value of different kinds is rejected before reaching WHPX.
    let mismatch = RegisterAssignment {
        name: RegisterName::Cs,
        value: RegisterValue::Scalar64(0),
    };
    assert!(matches!(
        vcpu.set_registers(&[mismatch]),
        Err(Error::InvalidConfig(_))
    ));

    drop(vcpu);
    vm.shutdown().unwrap();
}

#[test]
fn shutdown_refuses_to_run_with_live_vcpu_handles() {
    let Some((backend, _guard)) = available_backend() else {
        return;
    };
    let mut vm = create_vm(&backend);
    let vcpu = vm.create_vcpu(0).unwrap();
    assert!(matches!(vm.shutdown(), Err(Error::ResourceBusy { .. })));
    drop(vcpu);
    vm.shutdown().unwrap();
    // Shutdown is idempotent.
    vm.shutdown().unwrap();
}

#[test]
fn zero_processor_count_is_rejected() {
    let Some((backend, _guard)) = available_backend() else {
        return;
    };
    let config = VmConfig::default().with_processor_count(0);
    assert!(matches!(
        backend.create_vm(&config),
        Err(Error::InvalidConfig(_))
    ));
}

#[test]
fn acpi_tables_survive_guest_memory_placement() {
    let Some((backend, _guard)) = available_backend() else {
        return;
    };
    let mut vm = create_vm(&backend);
    vm.map_memory(
        MemoryRegion::new(GuestAddress::ZERO, 0x20_0000, MemoryFlags::READ_WRITE).unwrap(),
    )
    .unwrap();
    let tables = remu_machine::acpi::AcpiTables::build();
    tables.load(&mut *vm).unwrap();
    for (address, expected) in [
        (remu_machine::acpi::RSDP_ADDRESS, &tables.rsdp),
        (remu_machine::acpi::FADT_ADDRESS, &tables.fadt),
    ] {
        let mut actual = vec![0u8; expected.len()];
        vm.read_memory(GuestAddress::new(address), &mut actual)
            .unwrap();
        if &actual != expected {
            let first = actual.iter().zip(expected.iter()).position(|(a, b)| a != b);
            panic!(
                "table at {address:#x} differs at {:?}: actual {:02x?} expected {:02x?}",
                first,
                first.map(|i| &actual[i..(i + 8).min(actual.len())]),
                first.map(|i| &expected[i..(i + 8).min(expected.len())])
            );
        }
    }
    vm.shutdown().unwrap();
}
