//! `remu smoke` implementation: runs the real virtualization smoke test.

use std::{process::ExitCode, time::Instant};

/// Runs the smoke test with the given exit budget and prints a trace.
pub fn run(step_limit: u32) -> ExitCode {
    #[cfg(windows)]
    {
        windows_smoke(step_limit)
    }
    #[cfg(not(windows))]
    {
        let _ = step_limit;
        eprintln!("error: the WHPX backend is only available on Windows");
        ExitCode::FAILURE
    }
}

#[cfg(windows)]
fn windows_smoke(step_limit: u32) -> ExitCode {
    use remu_core::{
        guest_x86_64,
        hypervisor::Hypervisor,
        smoke::{run_smoke_test, SmokeOptions},
    };
    use remu_whpx::WhpxHypervisor;

    let backend = WhpxHypervisor::new();
    let info = backend.probe_detailed();
    println!("WHPX virtualization smoke test");
    println!("  {:<14} whpx", "Backend");
    println!(
        "  {:<14} {} KiB guest RAM, {} KiB dynamic page, x86-64 long mode",
        "Guest",
        guest_x86_64::GUEST_RAM_SIZE / 1024,
        guest_x86_64::DYNAMIC_PAGE_SIZE / 1024
    );
    if !info.available {
        eprintln!("error: {}", info.details);
        return ExitCode::FAILURE;
    }
    println!();

    let started = Instant::now();
    let mut vm = match backend.create_vm(&remu_core::hypervisor::VmConfig::default()) {
        Ok(vm) => vm,
        Err(error) => {
            eprintln!("error: could not create the virtual machine: {error}");
            return ExitCode::FAILURE;
        }
    };

    let report = match run_smoke_test(&mut *vm, &SmokeOptions { step_limit }) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("error: smoke test failed: {error}");
            let _ = vm.shutdown();
            return ExitCode::FAILURE;
        }
    };
    let elapsed = started.elapsed();

    for record in &report.exits {
        print_exit(record);
    }
    for check in &report.checks {
        print_check(check);
    }

    match vm.shutdown() {
        Ok(()) => println!(
            "  {:<7} virtual CPU deleted, guest memory unmapped, partition deleted",
            "cleanup"
        ),
        Err(error) => {
            eprintln!("  cleanup  FAILED: {error}");
            return ExitCode::FAILURE;
        }
    }

    println!();
    if report.passed() {
        println!(
            "Result: PASS ({} exits, {} checks, {:.2} ms)",
            report.exit_count,
            report.checks.len(),
            elapsed.as_secs_f64() * 1000.0
        );
        ExitCode::SUCCESS
    } else {
        println!(
            "Result: FAIL ({} exits, {} checks)",
            report.exit_count,
            report.checks.len()
        );
        ExitCode::FAILURE
    }
}

#[cfg(windows)]
fn print_exit(record: &remu_core::smoke::ExitRecord) {
    use remu_core::smoke::ExitAction;

    let action = match record.action {
        ExitAction::Handled => "handled".to_owned(),
        ExitAction::MappedMemory { gpa, size } => {
            format!("mapped {gpa} (+{size:#x}), retrying")
        }
        ExitAction::Stopped => "stopped".to_owned(),
    };
    println!(
        "  exit {:<2} {:<58} -> {}",
        record.index, record.reason, action
    );
}

#[cfg(windows)]
fn print_check(check: &remu_core::smoke::MemoryCheck) {
    let status = if check.passed() {
        "ok"
    } else if check.error.is_some() {
        "ERROR"
    } else {
        "MISMATCH"
    };
    println!(
        "  check    {:<10} {:<8} expected {} actual {}",
        check.gpa.to_string(),
        status,
        hex(&check.expected),
        if check.actual.is_empty() {
            "-".to_owned()
        } else {
            hex(&check.actual)
        }
    );
    if let Some(error) = &check.error {
        println!("           {}: {error}", check.gpa);
    }
}

#[cfg(windows)]
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;

    let mut result = String::with_capacity(bytes.len() * 3);
    for (index, byte) in bytes.iter().enumerate() {
        if index > 0 {
            result.push(' ');
        }
        let _ = write!(result, "{byte:02x}");
    }
    result
}
