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

// The hardware tests share the partition-creation lock above.
#[test]
fn supported_partition_sizes_are_explicit() {
    assert_eq!(VmConfig::default().validate_processor_count().unwrap(), 1);
    for count in [1, 2, 4] {
        assert_eq!(
            VmConfig::new()
                .with_processor_count(count)
                .validate_processor_count()
                .unwrap(),
            count
        );
    }
    for count in [0, 3, 5, u32::MAX] {
        assert!(matches!(
            remu_whpx::WhpxVm::create_live(&VmConfig::new().with_processor_count(count)),
            Err(Error::InvalidConfig(_))
        ));
    }
}

#[test]
fn exclusive_slots_reject_stale_kicks_and_aperture_aliases() {
    let Some((_backend, _guard)) = available_backend() else {
        return;
    };
    let mut vm = remu_whpx::WhpxVm::create_live(&VmConfig::new().with_processor_count(2)).unwrap();
    // Tracked LiveWhpxAperture is allowed on SMP; diagnostic with_vcpu_workers still rejects it.
    let aperture = vm.live_aperture().unwrap();
    assert!(vm.with_vcpu_workers(|_| vec![], |_| Ok(())).is_err());
    drop(aperture);
    assert!(matches!(vm.create_vcpu(2), Err(Error::InvalidConfig(_))));
    let vp = vm.create_vcpu(1).unwrap();
    assert!(matches!(vm.create_vcpu(1), Err(Error::ResourceBusy { .. })));
    assert!(vm.with_vcpu_workers(|_| vec![], |_| Ok(())).is_err());
    let old = vp.run_handle().unwrap();
    drop(vp);
    let replacement = vm.create_vcpu(1).unwrap();
    assert!(matches!(old.cancel(), Err(Error::InvalidState(_))));
    drop(replacement);
    assert!(vm.shutdown().is_err());
    drop(old);
    vm.shutdown().unwrap();

    let mut vm = remu_whpx::WhpxVm::create_live(&VmConfig::new()).unwrap();
    drop(vm.live_aperture().unwrap());
    assert!(vm.with_vcpu_workers(|_| vec![], |_| Ok(())).is_err());
    vm.shutdown().unwrap();
}

#[test]
fn failed_worker_initialization_rolls_back_prior_slots() {
    let Some((_backend, _guard)) = available_backend() else {
        return;
    };
    let mut vm = remu_whpx::WhpxVm::create_live(&VmConfig::new().with_processor_count(4)).unwrap();
    let failure = vm.with_vcpu_workers(
        |index| {
            if index == 2 {
                vec![RegisterAssignment::scalar64(RegisterName::Cs, 0)]
            } else {
                guest::initial_registers()
            }
        },
        |_| -> remu_core::error::Result<()> { panic!("ran after partial initialization") },
    );
    assert!(matches!(failure, Err(Error::InvalidConfig(_))));
    vm.with_vcpu_workers(
        |_| guest::initial_registers(),
        |workers| {
            assert_eq!(workers.len(), 4);
            Ok(())
        },
    )
    .unwrap();
    vm.shutdown().unwrap();
}

fn sample(label: &str, n: u32) {
    if std::env::var_os("REMU_VP_METRICS").is_none() {
        return;
    }
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile","-Command",&format!("$p=Get-Process -Id {}; Write-Output ($p.Threads.Count.ToString()+' '+$p.PrivateMemorySize64)",std::process::id())])
        .output().unwrap();
    assert!(output.status.success());
    eprintln!(
        "vp-metrics {n} {label} {}",
        String::from_utf8_lossy(&output.stdout).trim()
    );
}

fn exercise_workers(n: u32) {
    use remu_core::exit::ExitReason;
    use std::time::{Duration, Instant};
    use RegisterAssignment as A;
    use RegisterName::*;
    // This test explicitly seeds long mode. AP startup under xAPIC is a
    // separate boot path (10E.3C), so do not enable it for this payload.
    let mut vm = remu_whpx::WhpxVm::create_live(&VmConfig::new().with_processor_count(n)).unwrap();
    vm.map_memory(guest::guest_memory_region().unwrap())
        .unwrap();
    let mut ram = guest::build_guest_ram();
    // Shared identity-mapped RAM. No stack access. CPUID.1:EBX[31:24]
    // identifies the processor independently of the host-provided RDI slot.
    let code = [
        0xb8, 1, 0, 0, 0, 0x0f, 0xa2, 0xc1, 0xeb, 24, // mov eax,1; cpuid; shr ebx,24
        0x89, 0x1f, // mov [rdi],ebx
        0xf0, 0xff, 0x06, // lock inc dword [rsi]
        0x39, 0x2e, 0x75, 0xfc, // wait for [rsi] == ebp
        0x45, 0x85, 0xc0, 0x74, 0x06, // test r8d,r8d; jz signal
        0x83, 0x7e, 4, 0, 0x74, 0xfa, // wait for release flag
        0xe6, 0xe9, // signal: out 0xe9,al
    ];
    let base = guest::CODE_GPA.raw() as usize;
    ram[base..base + code.len()].copy_from_slice(&code);
    let release = base + 64;
    ram[release..release + 9].copy_from_slice(&[0xc7, 0x46, 4, 1, 0, 0, 0, 0xe6, 0xe9]); // release peers and OUT
    let spin = base + 80;
    ram[spin..spin + 2].copy_from_slice(&[0xeb, 0xfe]);
    vm.write_memory(GuestAddress::ZERO, &ram).unwrap();
    sample("mapped", n);
    let data = guest::DATA_GPA.raw();
    vm.with_vcpu_workers(
        |i| {
            let mut regs = guest::initial_registers();
            for (name, value) in [
                (Rsi, data),
                (Rdi, data + 8 + 4 * u64::from(i)),
                (Rbp, u64::from(n)),
                (R8, u64::from(i)),
            ] {
                *regs.iter_mut().find(|r| r.name == name).unwrap() = A::scalar64(name, value);
            }
            regs
        },
        |workers| {
            sample("ready", n);
            let deadline = || Instant::now() + Duration::from_secs(5);
            for worker in workers.iter_mut() {
                worker.start(vec![], vec![R8, Rbx])?;
                assert!(worker.start(vec![], vec![]).is_err());
            }
            let (exit, regs) = workers[0].wait(deadline())?;
            eprintln!("VP0 {exit:?} {regs:?}");
            assert!(matches!(exit,ExitReason::IoPort(io) if io.port==0xe9));
            assert_eq!(regs[0], RegisterValue::Scalar64(0));

            // VP 0 has proved all peers entered WHPX. Only the selected VP
            // should exit as cancelled. It then releases all remaining peers.
            let target = workers.len() - 1;
            if target == 0 {
                workers[0].start(vec![A::scalar64(Rip, spin as u64)], vec![R8, Rbx])?;
            }
            let (exit, regs) = workers[target].cancel_and_wait(deadline())?;
            eprintln!("VP{target} {exit:?} {regs:?}");
            assert_eq!(exit, ExitReason::Canceled);
            assert_eq!(regs[0], RegisterValue::Scalar64(target as u64));
            workers[target].start(vec![A::scalar64(Rip, release as u64)], vec![R8, Rbx])?;
            let until = deadline();
            for worker in &mut workers[usize::from(n > 1)..] {
                let (exit, regs) = worker.wait(until)?;
                eprintln!("VP{} {exit:?} {regs:?}", worker.index());
                assert!(matches!(exit,ExitReason::IoPort(io) if io.port==0xe9));
                assert_eq!(regs[0], RegisterValue::Scalar64(worker.index().into()));
            }
            // Leave all runners blocked or about to enter. Scope exit must
            // close admission, kick each pending run and join every worker.
            for worker in workers {
                worker.start(vec![A::scalar64(Rip, spin as u64)], vec![])?;
            }
            Ok(())
        },
    )
    .unwrap();
    let mut shared = [0u8; 24];
    vm.read_memory(guest::DATA_GPA, &mut shared).unwrap();
    eprintln!("count={n} shared={shared:?}");
    assert_eq!(&shared[..4], &n.to_le_bytes());
    assert_eq!(shared[4], 1);
    for i in 0..n {
        let offset = 8 + 4 * i as usize;
        assert_eq!(&shared[offset..offset + 4], &i.to_le_bytes());
    }
    vm.unmap_memory(GuestAddress::ZERO, guest::GUEST_RAM_SIZE)
        .unwrap();
    vm.shutdown().unwrap();
    sample("closed", n);
}

#[test]
fn concurrent_whpx_rendezvous_and_targeted_cancel() {
    let Some((_backend, _guard)) = available_backend() else {
        return;
    };
    for _ in 0..2 {
        for count in [1, 2, 4] {
            exercise_workers(count);
        }
    }
}

#[test]
fn lapic_identity_before_guest_startup() {
    let Some((_backend, _guard)) = available_backend() else {
        return;
    };
    for n in [1, 2, 4] {
        let mut vm = remu_whpx::WhpxVm::create_live(
            &VmConfig::new()
                .with_processor_count(n)
                .with_local_apic(true),
        )
        .unwrap();
        let mut vps = Vec::new();
        for i in 0..n {
            let mut vp = vm.create_vcpu(i).unwrap();
            let values = vp
                .get_registers(&[
                    RegisterName::ApicId,
                    RegisterName::ApicBase,
                    RegisterName::InternalActivity,
                    RegisterName::Cs,
                    RegisterName::Rip,
                ])
                .unwrap();
            eprintln!("lapic {n} VP{i} {values:?}");
            assert_eq!(values[2], RegisterValue::Scalar64(u64::from(i != 0)));
            if i != 0 {
                vp.set_registers(&guest::initial_registers()).unwrap();
                assert_eq!(
                    vp.get_registers(&[RegisterName::InternalActivity]).unwrap(),
                    [RegisterValue::Scalar64(1)]
                );
            }
            assert_eq!(values[0], RegisterValue::Scalar64(i.into()));
            let RegisterValue::Scalar64(base) = values[1] else {
                panic!("non-scalar APIC base")
            };
            assert_eq!(base & 0x100 != 0, i == 0);
            vps.push(vp);
        }
        drop(vps);
        vm.shutdown().unwrap();
    }
}

#[test]
fn timeout_and_unwind_quiesce_before_memory_reuse() {
    use std::time::Instant;
    let Some((_backend, _guard)) = available_backend() else {
        return;
    };
    let mut vm = remu_whpx::WhpxVm::create_live(&VmConfig::new().with_processor_count(2)).unwrap();
    vm.map_memory(guest::guest_memory_region().unwrap())
        .unwrap();
    vm.write_memory(GuestAddress::ZERO, &guest::build_guest_ram())
        .unwrap();
    vm.write_memory(guest::CODE_GPA, &[0xeb, 0xfe]).unwrap();
    let mut reached = false;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        vm.with_vcpu_workers(
            |_| guest::initial_registers(),
            |workers| -> remu_core::error::Result<()> {
                for worker in workers.iter_mut() {
                    worker.start(vec![], vec![])?;
                }
                assert!(matches!(
                    workers[1].wait(Instant::now()),
                    Err(Error::InvalidState(_))
                ));
                reached = true;
                panic!("coordinator unwind");
            },
        )
        .unwrap()
    }));
    assert!(result.is_err() && reached);
    vm.write_memory(guest::CODE_GPA, &[0xf4]).unwrap();
    vm.unmap_memory(GuestAddress::ZERO, guest::GUEST_RAM_SIZE)
        .unwrap();
    vm.shutdown().unwrap();
}

// Architectural xAPIC ICR writes. The BSP maps the LAPIC at linear 2 MiB.
fn apic_write(code: &mut Vec<u8>, offset: u32, value: u32) {
    code.extend([0xc7, 0x83]); // mov dword ptr [rbx+disp32],imm32
    code.extend(offset.to_le_bytes());
    code.extend(value.to_le_bytes());
}

#[test]
fn xapic_startup() {
    use std::time::{Duration, Instant};
    use RegisterName::*;
    let Some((_backend, _guard)) = available_backend() else {
        return;
    };
    for n in [2, 4] {
        let mut vm = remu_whpx::WhpxVm::create_live(
            &VmConfig::new()
                .with_processor_count(n)
                .with_local_apic(true),
        )
        .unwrap();
        let (ram, out) = xapic_ram(n);
        vm.map_memory(guest::guest_memory_region().unwrap())
            .unwrap();
        vm.write_memory(GuestAddress::ZERO, &ram).unwrap();
        vm.with_vcpu_workers(
            |i| {
                if i == 0 {
                    guest::initial_registers()
                } else {
                    vec![]
                }
            },
            |workers| {
                for round in 0..2 {
                    for w in workers.iter_mut().rev() {
                        let write = if round == 0 {
                            vec![]
                        } else {
                            // Complete OUT. The BSP starts another INIT/SIPI round.
                            // APs can reach the trampoline again only via the ICR.
                            vec![RegisterAssignment::scalar64(
                                Rip,
                                if w.index() == 0 { 0x1100 } else { out + 2 },
                            )]
                        };
                        w.start(write, vec![Rip, Rbx, InternalActivity, ApicId, Rcx])?;
                    }
                    let until = Instant::now() + Duration::from_secs(3);
                    for w in workers.iter_mut() {
                        let (exit, r) = w.wait(until)?;
                        eprintln!("xAPIC n={n} round={round} VP{} {exit:?} {r:?}", w.index());
                        assert!(
                            matches!(exit,remu_core::exit::ExitReason::IoPort(io) if io.port==0xe9)
                        );
                        assert_eq!(r[2], RegisterValue::Scalar64(0));
                        assert_eq!(r[3], RegisterValue::Scalar64(w.index().into()));
                        if w.index() != 0 {
                            assert_eq!(r[0], RegisterValue::Scalar64(out));
                            assert_eq!(r[1], r[3]);
                            assert_eq!(r[4], RegisterValue::Scalar64(1));
                        }
                    }
                }
                // Independently wake each running AP through its local
                // one-shot timer, using the same interrupt gate as the IPI.
                for ap in &mut workers[1..] {
                    ap.start(
                        vec![RegisterAssignment::scalar64(Rip, 0x6200)],
                        vec![Rcx, ApicId],
                    )?;
                }
                let until = Instant::now() + Duration::from_secs(3);
                for ap in &mut workers[1..] {
                    let (exit, r) = ap.wait(until)?;
                    eprintln!("xAPIC n={n} VP{} local timer {exit:?} {r:?}", ap.index());
                    assert!(
                        matches!(exit,remu_core::exit::ExitReason::IoPort(io) if io.port==0xe9)
                    );
                    assert_eq!(
                        r,
                        [
                            RegisterValue::Scalar64(2),
                            RegisterValue::Scalar64(ap.index().into())
                        ]
                    );
                }
                Ok(())
            },
        )
        .unwrap();
        let mut arrivals = [0; 4];
        vm.read_memory(guest::DATA_GPA, &mut arrivals).unwrap();
        assert_eq!(u32::from_le_bytes(arrivals), n - 1);
        vm.shutdown().unwrap();
    }
}

fn xapic_ram(n: u32) -> (Vec<u8>, u64) {
    let mut ram = guest::build_guest_ram();
    ram[0x5008..0x5010].copy_from_slice(&0xfee00083u64.to_le_bytes());
    let mut bsp = vec![0xbb, 0, 0, 0x20, 0]; // mov ebx,0x200000
    apic_write(&mut bsp, 0xf0, 0x1ff);
    bsp.extend([0xc7, 0x04, 0x25, 0, 0x20, 0, 0, 0, 0, 0, 0]); // clear shared arrivals
    for i in 1..n {
        apic_write(&mut bsp, 0x310, i << 24);
        for cmd in [0xc500, 0x8500, 0x4606] {
            apic_write(&mut bsp, 0x300, cmd);
        }
    }
    // Wait for all APs to publish readiness. A second SIPI must not
    // restart a running AP. A fixed IPI then wakes each STI/HLT loop.
    bsp.extend([0xbe, 0, 0x20, 0, 0, 0x83, 0x3e, (n - 1) as u8, 0x75, 0xfb]);
    for i in 1..n {
        apic_write(&mut bsp, 0x310, i << 24);
        apic_write(&mut bsp, 0x300, 0x4606);
        apic_write(&mut bsp, 0x300, 0x4040);
    }
    bsp.extend([0xe6, 0xe9]);
    ram[0x1000..0x1000 + bsp.len()].copy_from_slice(&bsp);
    // On restart wait until every AP has actually resumed past OUT.
    // Queueing a worker command alone does not guarantee its RIP write
    // has happened. A late write could overwrite the new SIPI entry.
    let restart = [
        0xbe,
        4,
        0x20,
        0,
        0,
        0x83,
        0x3e,
        (n - 1) as u8,
        0x75,
        0xfb,
        0xe9,
        0xf1,
        0xfe,
        0xff,
        0xff, // jmp 0x1000
    ];
    ram[0x1100..0x1100 + restart.len()].copy_from_slice(&restart);
    // SIPI 6 enters 0600:0000. Load a flat 32-bit GDT and IDT
    // before MMIO (real-mode segment limits exclude the LAPIC).
    ram[0x6808..0x6810].copy_from_slice(&0x00cf9a000000ffffu64.to_le_bytes());
    ram[0x6810..0x6818].copy_from_slice(&0x00cf92000000ffffu64.to_le_bytes());
    ram[0x6900..0x690c].copy_from_slice(&[23, 0, 0, 0x68, 0, 0, 0xff, 7, 0, 0x70, 0, 0]);
    ram[0x7200..0x7208].copy_from_slice(&[0, 0x61, 8, 0, 0, 0x8e, 0, 0]);
    let trampoline = [
        0x0f, 1, 0x16, 0, 0x69, // lgdt [6900]
        0x0f, 0x20, 0xc0, 0x0c, 1, 0x0f, 0x22, 0xc0, // set PE
        0xea, 0x20, 0x60, 8, 0,
    ]; // jmp 8:6020
    ram[0x6000..0x6000 + trampoline.len()].copy_from_slice(&trampoline);
    let ap = [
        0xb8, 16, 0, 0, 0, 0x8e, 0xd8, 0x8e, 0xd0, // flat DS and SS
        0x0f, 1, 0x1d, 6, 0x69, 0, 0, // lidt [6906]
        0xb8, 1, 0, 0, 0, 0x0f, 0xa2, 0xc1, 0xeb, 24, // CPUID
        0x89, 0xd8, 0xc1, 0xe0, 8, 0xbc, 0xf0, 0x7f, 0, 0, 0x29, 0xc4, // private stack
        0xc7, 0x05, 0xf0, 0, 0xe0, 0xfe, 0xff, 1, 0, 0, // SVR
        0x31, 0xc9, 0xf0, 0xff, 0x05, 0, 0x20, 0, 0, // xor ecx,ecx; lock inc [2000]
        0xfb, 0xf4, 0xe6, 0xe9, 0xfa, 0xf0, 0xff, 0x05, 4, 0x20, 0, 0, // lock inc [2004]
        0xf4, 0xeb, 0xfd,
    ]; // sti; hlt; out
    ram[0x6020..0x6020 + ap.len()].copy_from_slice(&ap);
    let timer = [
        0xfa, // cli
        0xc7, 0x05, 0x20, 3, 0xe0, 0xfe, 0x40, 0, 0, 0, // LAPIC LVT timer vector 0x40
        0xc7, 0x05, 0x80, 3, 0xe0, 0xfe, 0xa0, 0x86, 1, 0, // initial count 100000
        0xfb, 0xf4, 0xe6, 0xe9, // sti; hlt; out
    ];
    ram[0x6200..0x6200 + timer.len()].copy_from_slice(&timer);
    let handler = [0x41, 0xc7, 0x05, 0xb0, 0, 0xe0, 0xfe, 0, 0, 0, 0, 0xcf]; // inc ecx; EOI; iretd
    ram[0x6100..0x6100 + handler.len()].copy_from_slice(&handler);

    (ram, 0x6020 + ap.len() as u64 - 13)
}

#[test]
fn xapic_boot_group_drains_peers_before_host_access() {
    use remu_core::exit::ExitReason;
    use std::time::{Duration, Instant};
    let Some((_backend, _guard)) = available_backend() else {
        return;
    };
    for n in [2, 4] {
        let mut vm = remu_whpx::WhpxVm::create_live(
            &VmConfig::new()
                .with_processor_count(n)
                .with_local_apic(true),
        )
        .unwrap();
        let (ram, _) = xapic_ram(n);
        vm.map_memory(guest::guest_memory_region().unwrap())
            .unwrap();
        vm.write_memory(GuestAddress::ZERO, &ram).unwrap();
        let mut cpu = vm.create_boot_cpu().unwrap();
        cpu.set_registers(&guest::initial_registers()).unwrap();
        let mut seen = 0;
        let until = Instant::now() + Duration::from_secs(4);
        let kick = cpu.run_handle().unwrap();
        let (stop, rx) = std::sync::mpsc::channel();
        let guard = std::thread::spawn(move || {
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                rx.recv_timeout(Duration::from_millis(100))
            {
                if kick.cancel().is_err() {
                    break;
                }
            }
        });
        // OUT exits can race each other and peer cancellation. Complete
        // each exactly once, parking finished VPs on CLI/HLT.
        while seen != (1 << n) - 1 {
            assert!(Instant::now() < until);
            match cpu.run().unwrap() {
                ExitReason::Canceled => continue,
                ExitReason::IoPort(io) => {
                    let bit = 1 << cpu.index();
                    assert_eq!(seen & bit, 0);
                    seen |= bit;
                    assert_eq!(io.port, 0xe9);
                    let rip = io.rip + 2;
                    vm.write_memory(GuestAddress::new(rip), &[0xfa, 0xf4, 0xeb, 0xfd])
                        .unwrap();
                    cpu.set_registers(&[RegisterAssignment::scalar64(RegisterName::Rip, rip)])
                        .unwrap();
                    let gpa = guest::DYNAMIC_PAGE_GPA;
                    vm.map_memory(MemoryRegion::new(gpa, 4096, MemoryFlags::READ_WRITE).unwrap())
                        .unwrap();
                    vm.unmap_memory(gpa, 4096).unwrap();
                }
                exit => panic!("unexpected group exit {exit:?}"),
            }
        }
        assert_eq!(cpu.run().unwrap(), ExitReason::Canceled);
        stop.send(()).unwrap();
        guard.join().unwrap();
        eprintln!("xAPIC boot group {n} exit mask={seen:#x} halted cancellation OK");
        drop(cpu);
        vm.shutdown().unwrap();
    }
}

// Stop inside a real x86 IRQ handler and again after EOI. A double
// submission while IF=0 must produce just one handler invocation.
#[test]
fn irq0_probe_coalesces_until_lapic_consumption() {
    use remu_core::{exit::ExitReason, hypervisor::InterruptRequest, register::TableRegister};
    use RegisterName::*;
    let Some((_backend, _guard)) = available_backend() else {
        return;
    };
    for n in [1, 2, 4] {
        let mut vm = remu_whpx::WhpxVm::create_live(
            &VmConfig::new()
                .with_processor_count(n)
                .with_local_apic(true),
        )
        .unwrap();
        let (mut ram, _) = xapic_ram(n);
        // Reuse the BSP's SVR enable, install a 64-bit interrupt gate for IRQ0.
        ram[0x6808..0x6810].copy_from_slice(&0x00af9a000000ffffu64.to_le_bytes());
        ram[0x7300..0x7308].copy_from_slice(&[0, 0x12, 8, 0, 0, 0x8e, 0, 0]);
        let code = [
            0x31, 0xc9, 0xe6, 0xe9, 0xfb, 0x90, 0x90, 0xfa, 0xe6, 0xe9, 0xeb, 0xf8,
        ]; // xor ecx,ecx; out; sti; nop; nop; cli; out; repeat
        ram[0x100f..0x100f + code.len()].copy_from_slice(&code);
        let mut handler = vec![0xff, 0xc1, 0xe6, 0xe9]; // inc ecx; out
        apic_write(&mut handler, 0xb0, 0);
        handler.extend([0x48, 0xcf]); // iretq
        ram[0x1200..0x1200 + handler.len()].copy_from_slice(&handler);
        vm.map_memory(guest::guest_memory_region().unwrap())
            .unwrap();
        vm.write_memory(GuestAddress::ZERO, &ram).unwrap();
        let mut cpu = vm.create_boot_cpu().unwrap();
        cpu.set_registers(&guest::initial_registers()).unwrap();
        cpu.set_registers(&[
            RegisterAssignment::table(Gdtr, TableRegister::new(0x6800, 23)),
            RegisterAssignment::table(Idtr, TableRegister::new(0x7000, 4095)),
        ])
        .unwrap();
        let mut step = |rip: u64, expected: u64, busy: bool| {
            let ExitReason::IoPort(io) = cpu.run().unwrap() else {
                panic!("expected OUT")
            };
            assert_eq!(io.rip, rip);
            assert_eq!(
                cpu.get_registers(&[Rcx]).unwrap()[0],
                RegisterValue::Scalar64(expected)
            );
            assert_eq!(cpu.is_vector_busy(0, 0x30).unwrap(), busy);
            cpu.set_registers(&[RegisterAssignment::scalar64(Rip, rip + 2)])
                .unwrap();
            if !busy && expected < 2 {
                for _ in 0..(2 - expected) {
                    cpu.request_interrupt(InterruptRequest::fixed(0x30))
                        .unwrap();
                    assert!(cpu.is_vector_busy(0, 0x30).unwrap());
                }
            }
        };
        step(0x1011, 0, false);
        step(0x1202, 1, true);
        step(0x1017, 1, false);
        step(0x1202, 2, true);
        step(0x1017, 2, false);
        eprintln!("n={n} unguarded pair -> 1 handler, after EOI -> 2 handlers");
    }
}

// Measure WHPX native periodic LAPIC timer ticks vs host wall clock and guest
// RDTSC on 1/2/4 VPs: quiet (HLT) vs peer OUT exit storm via Group::run().
#[test]
fn lapic_periodic_timekeeping_under_exits() {
    use remu_core::{exit::ExitReason, register::TableRegister};
    use std::time::{Duration, Instant};
    use RegisterName::*;
    let Some((backend, _guard)) = available_backend() else {
        return;
    };
    let khz = backend.processor_clock_khz().unwrap_or(1_996_204);
    for n in [1u32, 2, 4] {
        for storm in [false, true] {
            if n == 1 && storm {
                continue;
            }
            let mut vm = remu_whpx::WhpxVm::create_live(
                &VmConfig::new()
                    .with_processor_count(n)
                    .with_local_apic(true),
            )
            .unwrap();
            let (mut ram, _) = xapic_ram(n);
            // 64-bit code segment (0x08) and IDT entry for vector 0x40 -> 0x1200.
            ram[0x6808..0x6810].copy_from_slice(&0x00af9a000000ffffu64.to_le_bytes());
            ram[0x7400..0x7408].copy_from_slice(&[0, 0x12, 8, 0, 0, 0x8e, 0, 0]);
            // Use the exact 4 ms PIT-period equivalent assuming WHPX 1 GHz or
            // measure raw ticks directly: set divide=16 (0x3), init=400_000 (4ms @ 100MHz).
            // Actually use divide=1 (0xb) and init=8_000_000 (~4ms @ 2GHz or 8ms @ 1GHz);
            // compare quiet vs storm ratios directly!
            let mut bsp = vec![0xbb, 0, 0, 0x20, 0]; // mov ebx, 0x200000
            apic_write(&mut bsp, 0xf0, 0x1ff); // SVR enable
            if n > 1 && storm {
                // Boot AP1 to 0600:0000; replace AP1 trampoline with tight OUT 0xe9 loop.
                apic_write(&mut bsp, 0x310, 1 << 24);
                for cmd in [0xc500, 0x8500, 0x4606] {
                    apic_write(&mut bsp, 0x300, cmd);
                }
            }
            // Program BSP LAPIC periodic timer: vector 0x40, periodic (bit 17 = 0x20000).
            // WHPX LAPIC bus clock is 200 MHz (divide=1, init=800_000 -> 4.00 ms / 250 Hz).
            apic_write(&mut bsp, 0x3e0, 0x0000_000b); // divide by 1
            apic_write(&mut bsp, 0x320, 0x0002_0040); // LVT timer periodic vec 0x40
            apic_write(&mut bsp, 0x380, 0x000c_3500); // initial count = 800,000 (4 ms @ 200 MHz)
                                                      // Record start TSC to [0x2100] and loop sti; hlt.
            bsp.extend([
                0x0f, 0x31, // rdtsc
                0x48, 0xc1, 0xe2, 0x20, // shl rdx, 32
                0x48, 0x09, 0xd0, // or rax, rdx
                0x48, 0x89, 0x04, 0x25, 0x00, 0x21, 0x00, 0x00, // mov [0x2100], rax
                0xfb, // sti
                0xf4, // hlt
                0xeb, 0xfd, // jmp hlt
            ]);
            ram[0x1000..0x1000 + bsp.len()].copy_from_slice(&bsp);

            // IRQ 0x40 handler: lock inc dword ptr [0x2108]; store latest TSC to [0x2110]; EOI; iretq
            let mut handler = vec![
                0x50, 0x52, // push rax; push rdx
                0xf0, 0xff, 0x04, 0x25, 0x08, 0x21, 0x00, 0x00, // lock inc dword [0x2108]
                0x0f, 0x31, // rdtsc
                0x48, 0xc1, 0xe2, 0x20, // shl rdx, 32
                0x48, 0x09, 0xd0, // or rax, rdx
                0x48, 0x89, 0x04, 0x25, 0x10, 0x21, 0x00, 0x00, // mov [0x2110], rax
            ];
            apic_write(&mut handler, 0xb0, 0); // EOI
            handler.extend([0x5a, 0x58, 0x48, 0xcf]); // pop rdx; pop rax; iretq
            ram[0x1200..0x1200 + handler.len()].copy_from_slice(&handler);

            if n > 1 && storm {
                // Real-mode AP trampoline at 0x6000: tight OUT 0xe9 loop!
                ram[0x6000..0x6004].copy_from_slice(&[0xe6, 0xe9, 0xeb, 0xfc]);
            }

            vm.map_memory(guest::guest_memory_region().unwrap())
                .unwrap();
            vm.write_memory(GuestAddress::ZERO, &ram).unwrap();
            let mut cpu = vm.create_boot_cpu().unwrap();
            cpu.set_registers(&guest::initial_registers()).unwrap();
            cpu.set_registers(&[
                RegisterAssignment::table(Gdtr, TableRegister::new(0x6800, 23)),
                RegisterAssignment::table(Idtr, TableRegister::new(0x7000, 4095)),
            ])
            .unwrap();
            let handle = cpu.run_handle().unwrap();
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let stop_t = stop.clone();
            let k = std::thread::spawn(move || {
                let end = Instant::now() + Duration::from_millis(500);
                while Instant::now() < end && !stop_t.load(std::sync::atomic::Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(4));
                    let _ = handle.cancel();
                }
            });
            let t0 = Instant::now();
            let mut exits = 0u64;
            while t0.elapsed() < Duration::from_millis(500) {
                match cpu.run().unwrap() {
                    ExitReason::IoPort(io) => {
                        exits += 1;
                        let rip = io.rip + 2;
                        cpu.set_registers(&[RegisterAssignment::scalar64(Rip, rip)])
                            .unwrap();
                    }
                    ExitReason::Halt | ExitReason::Canceled => {}
                    other => panic!("unexpected exit {other:?}"),
                }
            }
            stop.store(true, std::sync::atomic::Ordering::Release);
            let _ = k.join();
            let wall_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let mut buf = [0u8; 24];
            vm.read_memory(GuestAddress::new(0x2100), &mut buf).unwrap();
            let tsc0 = u64::from_le_bytes(buf[0..8].try_into().unwrap());
            let ticks = u32::from_le_bytes(buf[8..12].try_into().unwrap());
            let tsc1 = u64::from_le_bytes(buf[16..24].try_into().unwrap());
            let tsc_ms = tsc1.saturating_sub(tsc0) as f64 / khz as f64;
            eprintln!(
                "LAPIC_PROBE n={n} storm={storm} wall_ms={wall_ms:.1} tsc_ms={tsc_ms:.1} ticks={ticks} hz={:.1} exits={exits}",
                ticks as f64 / (wall_ms / 1000.0)
            );
            drop(cpu);
            vm.shutdown().unwrap();
        }
    }
}
