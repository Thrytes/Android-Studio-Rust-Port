//! `remu info` and `remu check` implementations.

use std::process::ExitCode;

use remu_core::host::{detect_cpu_info, CpuInfo, HardwareVirtualization};

/// Prints host and hypervisor capabilities.
pub fn run_info() -> ExitCode {
    println!(
        "remu {} - Android emulator (Rust) diagnostics",
        env!("CARGO_PKG_VERSION")
    );
    println!();
    print_host();
    println!();
    print_backend();
    println!();
    print_graphics();
    ExitCode::SUCCESS
}

fn print_graphics() {
    let backend = remu_gpu::GpuBackendKind::default();
    let caps = backend.capabilities();
    println!("Graphics backend");
    println!("  {:<17} {}", "Selected", backend.name());
    println!(
        "  {:<17} {}",
        "Host present",
        yes_no(caps.host_presentation)
    );
    println!("  {:<17} {}", "Virtio-gpu 2D", yes_no(caps.virtio_gpu_2d));
    println!(
        "  {:<17} {}",
        "Guest GLES accel",
        yes_no(caps.guest_gles_acceleration)
    );
    println!(
        "  {:<17} {}",
        "Guest Vulkan accel",
        yes_no(caps.guest_vulkan_acceleration)
    );
    println!("  {:<17} {}", "VIRGL advert", yes_no(caps.virgl_advertised));
    println!(
        "  {:<17} {}",
        "Capsets advert",
        yes_no(caps.capset_advertised)
    );
    println!(
        "  {:<17} opt-in only after renderer validation",
        "Accelerated"
    );
    println!(
        "  {:<17} {}",
        "Gfxstream probe",
        if crate::renderer::COMPILED {
            "compiled (run remu renderer gfxstream ABSOLUTE_DLL)"
        } else {
            "disabled"
        }
    );
}

/// Verifies that hardware-assisted virtualization is usable.
pub fn run_check() -> ExitCode {
    let cpu = detect_cpu_info();
    println!("Host CPU: {}", cpu.summary());
    if let Some(virtualization) = cpu.features.hardware_virtualization {
        match virtualization {
            HardwareVirtualization::HiddenByHypervisor => println!(
                "  CPU virtualization extensions are masked by the running hypervisor; \
                 WHPX can still be usable through the hypervisor platform API."
            ),
            HardwareVirtualization::Supported => {
                println!("  CPU virtualization extensions are visible.")
            }
            HardwareVirtualization::NotSupported => println!(
                "  CPU virtualization extensions are not visible. Enable AMD-V/VT-x in firmware."
            ),
        }
    }

    let (available, details) = backend_status();
    if available {
        println!("WHPX: available - {details}");
        println!("Result: READY - hardware-assisted virtualization can be used");
        ExitCode::SUCCESS
    } else {
        println!("WHPX: unavailable - {details}");
        println!("Result: NOT READY");
        ExitCode::FAILURE
    }
}

fn print_host() {
    let cpu = detect_cpu_info();
    println!("Host");
    println!(
        "  {:<17} {} {}",
        "OS / arch",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("  {:<17} {}", "CPU", cpu.summary());
    println!("  {:<17} {}", "Logical CPUs", cpu.logical_processors);
    println!("  {:<17} {}", "Long mode", yes_no(cpu.features.long_mode));
    println!(
        "  {:<17} {} / {} / {}",
        "SSE2 / AVX / AVX2",
        yes_no(cpu.features.sse2),
        yes_no(cpu.features.avx),
        yes_no(cpu.features.avx2)
    );
    println!(
        "  {:<17} {}",
        "Hypervisor",
        if cpu.features.hypervisor_present {
            "running"
        } else {
            "not detected"
        }
    );
    if let Some(virtualization) = cpu.features.hardware_virtualization {
        println!("  {:<17} {}", "Virt extensions", virtualization);
    }
    println!("  {:<17} {}", "SLAT", slat(cpu));
}

#[cfg(windows)]
fn print_backend() {
    use remu_whpx::WhpxHypervisor;

    let info = WhpxHypervisor::new().probe_detailed();
    println!("Hypervisor backend: whpx");
    println!("  {:<17} {}", "Available", yes_no(info.available));
    println!("  {:<17} {}", "Details", info.details);
    if let Some(vendor) = info.processor_vendor {
        println!("  {:<17} {}", "Processor vendor", vendor.as_str());
    }
    if let Some(size) = info.cl_flush_size {
        println!("  {:<17} {size} (raw WHPX value)", "CL flush size");
    }
    if let Some(features) = info.processor_features {
        println!("  {:<17} {features:#018x}", "Feature bits");
    }
    if let Some(exits) = info.extended_vm_exits {
        println!("  {:<17} {exits:#018x}", "Extended exits");
    }
}

#[cfg(not(windows))]
fn print_backend() {
    println!("Hypervisor backend: whpx");
    println!("  {:<17} no", "Available");
    println!(
        "  {:<17} the WHPX backend is only available on Windows",
        "Details"
    );
}

#[cfg(windows)]
pub(crate) fn backend_status() -> (bool, String) {
    use remu_whpx::WhpxHypervisor;

    let info = WhpxHypervisor::new().probe_detailed();
    (info.available, info.details)
}

#[cfg(not(windows))]
pub(crate) fn backend_status() -> (bool, String) {
    (
        false,
        "the WHPX backend is only available on Windows".to_owned(),
    )
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

fn slat(cpu: CpuInfo) -> &'static str {
    match cpu.features.slat {
        Some(true) => "supported",
        Some(false) => "not supported",
        None => "unknown (not exposed to user mode)",
    }
}
