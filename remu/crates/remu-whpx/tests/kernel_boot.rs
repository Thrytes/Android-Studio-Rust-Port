//! Real Linux kernel boot through WHPX.
//!
//! Requires the guest fixture produced by `guest/build.sh`:
//! `guest/artifacts/bzImage` and `guest/artifacts/initramfs.cpio.gz`. When the
//! fixture is absent the test prints why and returns, so the suite stays green
//! on machines without a built guest.
//!
//! This is the Phase 2 acceptance test: a real kernel must reach userspace and
//! the init program must print `REMU_BOOT_OK` on the serial console.

#![cfg(windows)]

use std::{
    path::PathBuf,
    sync::{Mutex, MutexGuard},
    time::Duration,
};

use remu_core::hypervisor::{Hypervisor, VmConfig};
use remu_machine::machine::{self, BootConfig, BootResult, CleanupStatus};
use remu_whpx::WhpxHypervisor;

/// WHPX rejects several partitions created concurrently by parallel test
/// threads in one process, so the tests in this binary are serialized.
static WHPX_TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    WHPX_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn fixture(name: &str) -> Option<PathBuf> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../guest/artifacts")
        .join(name);
    if path.is_file() {
        Some(path)
    } else {
        eprintln!(
            "SKIPPED: fixture {} not found; run guest/build.sh",
            path.display()
        );
        None
    }
}

fn backend() -> Option<(WhpxHypervisor, MutexGuard<'static, ()>)> {
    let guard = lock();
    let backend = WhpxHypervisor::new();
    let info = backend.probe();
    if !info.available {
        eprintln!("SKIPPED: WHPX is unavailable: {}", info.details);
        return None;
    }
    Some((backend, guard))
}

fn kernel_config(initrd: PathBuf, kernel: PathBuf, timeout: Duration) -> BootConfig {
    BootConfig::new(std::fs::read(kernel).unwrap())
        .with_initrd(std::fs::read(initrd).unwrap())
        .with_cmdline("console=ttyS0 earlyprintk=serial,ttyS0,115200")
        .with_timeout(timeout)
}

#[test]
fn linux_kernel_boots_to_userspace() {
    let (Some(kernel), Some(initrd)) = (fixture("bzImage"), fixture("initramfs.cpio.gz")) else {
        return;
    };
    let Some((backend, _guard)) = backend() else {
        return;
    };

    let config = kernel_config(initrd, kernel, Duration::from_secs(60));
    let mut serial = Vec::new();
    let vm = backend
        .create_vm(&VmConfig::default().with_local_apic(true))
        .unwrap();
    let outcome = machine::boot(vm, &config, &mut serial).expect("boot should not fail the engine");

    let text = outcome.serial_text();
    assert_eq!(
        outcome.result,
        BootResult::Success,
        "kernel did not reach a clean userspace exit.\nserial console:\n{text}"
    );
    assert!(
        text.contains("REMU_BOOT_OK"),
        "init marker missing from the serial console:\n{text}"
    );
    assert!(
        text.contains("PM-Timer IO Port: 0x608"),
        "the guest did not discover the ACPI PM timer:\n{text}"
    );
    assert_eq!(outcome.cleanup, CleanupStatus::Released);
}

#[test]
fn linux_boot_times_out_and_releases_resources() {
    let (Some(kernel), Some(initrd)) = (fixture("bzImage"), fixture("initramfs.cpio.gz")) else {
        return;
    };
    let Some((backend, _guard)) = backend() else {
        return;
    };

    // One millisecond cannot boot a kernel, so this deterministically exercises
    // the timeout path and its cleanup.
    let config = kernel_config(initrd, kernel, Duration::from_millis(1));
    let mut serial = Vec::new();
    let vm = backend
        .create_vm(&VmConfig::default().with_local_apic(true))
        .unwrap();
    let outcome = machine::boot(vm, &config, &mut serial).expect("boot should not fail the engine");

    assert!(
        matches!(outcome.result, BootResult::Timeout { .. }),
        "expected a timeout, got {:?}",
        outcome.result
    );
    assert_eq!(outcome.cleanup, CleanupStatus::Released);
}

#[test]
fn invalid_kernel_is_rejected() {
    let Some((backend, _guard)) = backend() else {
        return;
    };

    // The VM is created before the kernel is parsed, so this also covers the
    // failure path's shutdown.
    let config = BootConfig::new(vec![0u8; 1024]);
    let mut serial = Vec::new();
    let vm = backend
        .create_vm(&VmConfig::default().with_local_apic(true))
        .unwrap();
    let error = machine::boot(vm, &config, &mut serial).expect_err("garbage must be rejected");
    assert!(
        matches!(error, remu_core::Error::InvalidConfig(_)),
        "unexpected error: {error}"
    );
}

/// Boots the Linux GPU fixture through Virtio-GPU and verifies the exact
/// guest-generated BGRA pattern reaches the headless host framebuffer after
/// at least two complete updates.
#[test]
fn linux_gpu_boot_renders_guest_pattern() {
    let (Some(kernel), Some(initrd)) = (fixture("bzImage"), fixture("initramfs.cpio.gz")) else {
        return;
    };
    let Some((backend, _guard)) = backend() else {
        return;
    };

    let config = kernel_config(initrd, kernel, Duration::from_secs(30))
        .with_gpu(true)
        .with_cmdline("console=ttyS0 earlyprintk=serial,ttyS0,115200 remu.test=gpu");
    let mut serial = Vec::new();
    let vm = backend
        .create_vm(&VmConfig::default().with_local_apic(true))
        .unwrap();
    let outcome = machine::boot(vm, &config, &mut serial).expect("boot should not fail the engine");

    let text = outcome.serial_text();
    assert_eq!(
        outcome.result,
        BootResult::Success,
        "GPU boot did not exit cleanly.
serial console:
{text}"
    );
    assert_eq!(outcome.cleanup, CleanupStatus::Released);
    for marker in [
        "REMU_GPU_INFO 1024x768 bpp=32",
        "REMU_GPU_MODESET 1024x768 32",
        "REMU_GPU_KMS 0 0 0",
        "REMU_GPU_COMMIT pass=0 3145728 0",
        "REMU_GPU_COMMIT pass=1 3145728 0",
        "REMU_GPU_DONE",
    ] {
        assert!(
            text.contains(marker),
            "missing guest marker {marker:?}:
{text}"
        );
    }

    let gpu = outcome.gpu.as_ref().expect("GPU outcome missing");
    assert_eq!(gpu.panel.width, 1024);
    assert_eq!(gpu.panel.height, 768);
    assert!(gpu.panel.connected);
    assert!(gpu.scanout.enabled);
    assert_ne!(gpu.scanout.resource_id, 0);
    assert_eq!(gpu.scanout.rect.x, 0);
    assert_eq!(gpu.scanout.rect.y, 0);
    assert_eq!(gpu.scanout.rect.width, 1024);
    assert_eq!(gpu.scanout.rect.height, 768);
    assert!(
        gpu.flushes >= 2,
        "expected at least two framebuffer updates, got {}",
        gpu.flushes
    );
    assert!(
        gpu.pixels_flushed >= 2 * 1024 * 768,
        "expected at least two full updates, got {} pixels",
        gpu.pixels_flushed
    );
    assert_eq!(gpu.pixels.len(), 1024 * 768);

    // Pass 1 pattern: BGRA bytes are blue = x, green = 0xff, red = y, alpha = 0xff.
    let expected = |x: u32, y: u32| 0xff00_0000 | ((y & 0xff) << 16) | (0xff << 8) | (x & 0xff);
    for (x, y) in [(0usize, 0usize), (1, 0), (0, 1), (500, 300), (1023, 767)] {
        let pixel = gpu.pixels[y * 1024 + x];
        assert_eq!(
            pixel,
            expected(x as u32, y as u32),
            "unexpected pixel at ({x},{y})"
        );
    }
    assert_eq!(gpu.last_pixel, expected(0, 0));
}

/// Boots the Linux fixture through direct DRM/KMS atomic modesetting (no
/// fbdev): creates two dumb buffers, switches scanout from fb_a to fb_b,
/// submits a partial damage rectangle (exercising resource-stride
/// `TRANSFER_TO_HOST_2D`), flushes offscreen fb_a to verify scanout isolation,
/// tears down both framebuffers, and checks exact host pixels.
#[test]
fn linux_drm_kms_atomic_renders_multi_buffer_and_partial_damage() {
    let (Some(kernel), Some(initrd)) = (fixture("bzImage"), fixture("initramfs.cpio.gz")) else {
        return;
    };
    let Some((backend, _guard)) = backend() else {
        return;
    };

    let config = kernel_config(initrd, kernel, Duration::from_secs(30))
        .with_gpu(true)
        .with_cmdline("console=ttyS0 earlyprintk=serial,ttyS0,115200 remu.test=drm");
    let mut serial = Vec::new();
    let vm = backend
        .create_vm(&VmConfig::default().with_local_apic(true))
        .unwrap();
    let outcome = machine::boot(vm, &config, &mut serial).expect("boot should not fail the engine");

    let text = outcome.serial_text();
    assert_eq!(
        outcome.result,
        BootResult::Success,
        "DRM/KMS boot did not exit cleanly.\nserial console:\n{text}"
    );
    assert_eq!(outcome.cleanup, CleanupStatus::Released);
    for marker in [
        "REMU_DRM_FORMATS ",
        "REMU_DRM_INFO 1024x768 ",
        "REMU_DRM_MODESET fb_a=",
        "REMU_DRM_FLIP fb_b=",
        "REMU_DRM_DAMAGE method=atomic 100,80 200x120",
        "REMU_DRM_OFFSCREEN fb_a=",
        "REMU_DRM_CLEANUP fb_a=ok",
        "REMU_DRM_DONE",
    ] {
        assert!(
            text.contains(marker),
            "missing guest marker {marker:?}:\n{text}"
        );
    }

    let gpu = outcome.gpu.as_ref().expect("GPU outcome missing");
    assert_eq!(gpu.panel.width, 1024);
    assert_eq!(gpu.panel.height, 768);
    assert!(gpu.panel.connected);
    // Active fb_b remains on scanout after inactive fb_a is destroyed.
    assert!(gpu.scanout.enabled, "expected active fb_b scanout");
    assert_ne!(gpu.scanout.resource_id, 0);
    assert_eq!(gpu.scanout.rect.width, 1024);
    assert_eq!(gpu.scanout.rect.height, 768);
    assert!(
        gpu.flushes >= 3,
        "expected modeset + flip + damage flushes, got {}",
        gpu.flushes
    );
    assert_eq!(gpu.pixels.len(), 1024 * 768);

    // Background gradient (both ABGR8888 [R=x,G=y,B=0xAA,A=0xFF] and
    // XRGB8888 [B=0xAA,G=y,R=x,X=0x00] convert to host 0xFF0000AA|(x<<16)|(y<<8)).
    let bg = |x: u32, y: u32| 0xFF00_00AA | ((x & 0xFF) << 16) | ((y & 0xFF) << 8);
    let damage = 0xFFF0_5511u32;

    // Pixels inside the partial damage rect (100, 80) .. (300, 200).
    for (x, y) in [
        (100u32, 80u32),
        (299, 80),
        (100, 199),
        (200, 140),
        (299, 199),
    ] {
        let actual = gpu.pixels[y as usize * 1024 + x as usize];
        assert_eq!(
            actual, damage,
            "expected damage pixel {damage:#010x} at ({x},{y}), got {actual:#010x}"
        );
    }
    // Immediate neighbors outside the damage rect must retain the fb_b gradient
    // (proves row-stride accuracy and no offscreen magenta leakage).
    for (x, y) in [
        (0u32, 0u32),
        (99, 80),
        (300, 80),
        (100, 79),
        (100, 200),
        (500, 400),
        (1023, 767),
    ] {
        let actual = gpu.pixels[y as usize * 1024 + x as usize];
        assert_eq!(
            actual,
            bg(x, y),
            "expected background pixel {:#010x} at ({x},{y}), got {actual:#010x}",
            bg(x, y)
        );
    }
    // Confirm the offscreen magenta DIRTYFB on fb_a never leaked into the host display.
    assert!(
        !gpu.pixels.contains(&0xFFFF_00FF),
        "offscreen fb_a magenta pixels leaked onto the host framebuffer"
    );
}

fn android_fixture(name: &str) -> Option<PathBuf> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../guest/android/artifacts")
        .join(name);
    if path.is_file() {
        Some(path)
    } else {
        eprintln!(
            "SKIPPED: Android fixture {} not found; run guest/android/build-kernel.sh",
            path.display()
        );
        None
    }
}

/// Verifies that the real Linux 6.12 Android kernel (`CONFIG_BOOT_CONFIG=y`)
/// parses REMU's appended `#BOOTCONFIG` trailer and exposes the supplied
/// Android properties in `/proc/bootconfig`.
#[test]
fn android_kernel_receives_bootconfig_trailer() {
    let (Some(kernel), Some(initrd)) = (android_fixture("bzImage"), fixture("initramfs.cpio.gz"))
    else {
        return;
    };
    let Some((backend, _guard)) = backend() else {
        return;
    };

    let mut bc = remu_boot::bootconfig::BootConfig::new();
    bc.insert("androidboot.hardware", "remutest").unwrap();
    bc.insert("androidboot.hardware.egl", "angle").unwrap();
    bc.insert("androidboot.opengles.version", "196609").unwrap();

    let config = kernel_config(initrd, kernel, Duration::from_secs(30))
        .with_cmdline(
            "console=ttyS0 earlyprintk=serial,ttyS0,115200 8250.nr_uarts=1 remu.test=bootconfig",
        )
        .with_bootconfig(bc);
    let mut serial = Vec::new();
    let vm = backend
        .create_vm(&VmConfig::default().with_local_apic(true))
        .unwrap();
    let outcome = machine::boot(vm, &config, &mut serial).expect("boot should not fail the engine");
    let text = outcome.serial_text();
    assert_eq!(
        outcome.result,
        BootResult::Success,
        "bootconfig boot failed.\nserial console:\n{text}"
    );
    assert_eq!(outcome.cleanup, CleanupStatus::Released);
    for expected in [
        "REMU_BOOTCONFIG_BEGIN",
        "androidboot.hardware = \"remutest\"",
        "androidboot.hardware.egl = \"angle\"",
        "androidboot.opengles.version = \"196609\"",
        "REMU_BOOTCONFIG_END",
    ] {
        assert!(
            text.contains(expected),
            "missing bootconfig output {expected:?}:\n{text}"
        );
    }
}

/// Boots the Linux fixture with 4 GiB guest RAM (split around the 3.25-4 GiB
/// MMIO/APIC hole) and verifies the guest discovers usable System RAM above
/// 4 GiB (`0x100000000`), reports >3.5 GiB in `/proc/meminfo`, and accesses
/// anonymous pages cleanly without overlapping MMIO.
#[test]
fn linux_guest_discovers_and_uses_ram_above_4gib() {
    let (Some(kernel), Some(initrd)) = (fixture("bzImage"), fixture("initramfs.cpio.gz")) else {
        return;
    };
    let Some((backend, _guard)) = backend() else {
        return;
    };

    let config = kernel_config(initrd, kernel, Duration::from_secs(30))
        .with_ram_size(4 * 1024 * 1024 * 1024)
        .with_gpu(true)
        .with_cmdline("console=ttyS0 earlyprintk=serial,ttyS0,115200 remu.test=highmem");
    let mut serial = Vec::new();
    let vm = backend
        .create_vm(&VmConfig::default().with_local_apic(true))
        .unwrap();
    let outcome = machine::boot(vm, &config, &mut serial).expect("boot should not fail the engine");
    let text = outcome.serial_text();
    assert_eq!(
        outcome.result,
        BootResult::Success,
        "4 GiB highmem boot failed.\nserial console:\n{text}"
    );
    assert_eq!(outcome.cleanup, CleanupStatus::Released);
    assert!(
        text.contains("REMU_RAM_RANGE 0000000100000000-000000012fffffff"),
        "missing expected high RAM range above 4 GiB:\n{text}"
    );
    assert!(
        text.contains("REMU_HIGHMEM_SAW_ABOVE_4G 1"),
        "guest did not observe RAM above 4 GiB:\n{text}"
    );
    assert!(
        text.contains("REMU_HIGHMEM_DONE"),
        "highmem test marker missing:\n{text}"
    );
    // Verify MemTotal > 3.5 GiB (3,670,016 KiB).
    let total_kb: u64 = text
        .lines()
        .find_map(|line| line.strip_prefix("REMU_MEM_TOTAL_KB "))
        .and_then(|value| value.trim().parse().ok())
        .expect("missing REMU_MEM_TOTAL_KB");
    assert!(
        total_kb > 3_670_016,
        "expected MemTotal > 3.5 GiB, got {total_kb} KiB"
    );
}
