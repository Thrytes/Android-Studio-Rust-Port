# REMU v0.1.0 Release Notes (Phase 9 Checkpoint)

**Date:** 2026-12-24  
**Platform:** Windows 10/11 x86-64 with Windows Hypervisor Platform (WHPX)  
**Executable:** `remu.exe` (`1,080,320` B, SHA-256 `C0AC26D747DAE11DA38B3509A8E794F3370D9E27B52A0B99BA8D3736B2FA2351`)

## Highlights

- **Independent Rust Android Emulator**: zero runtime dependency on QEMU,
  `crosvm`, Google's `emulator.exe`, Electron, WebView, or Qt.
- **Native Portrait Phone Display (Phase 9A/9B)**:
  - Default guest display is now a real **720×1600 @ 320 DPI** portrait phone
    virtual panel (no tablet layout, no black margins at default window size).
  - Selectable display profiles independent of RAM profiles:
    - `--display lightweight`: `576×1280 @ 240 DPI` (multiple-of-8 width for DRM/KMS)
    - `--display balanced` (default): `720×1600 @ 320 DPI`
    - `--display high-res`: `1080×2400 @ 480 DPI`
    - `--display landscape`: `1024×768 @ 160 DPI`
    - Custom: `--display-size WxH --display-dpi N` (checked arithmetic, `128..=4096`)
  - Per-monitor DPI-aware (`PER_MONITOR_AWARE_V2`) native Win32 window sized to
    the monitor work area with exact aspect-ratio preservation.
  - Slim `40 px` native Win32 control bar: **Back**, **Home**, **Power**,
    **Rotate**, and **Shot** (saves timestamped PPM directly from framebuffer).
- **Memory Profiles**: `--profile low-memory` (`1536 MiB`), `--profile balanced`
  (`2048 MiB`, default), `--profile performance` (`4096 MiB`), or `--ram-mib N`.
- **Durable Shutdown**: `ShutdownStatus` (`Synced`, `Failed`, `TimedOut`,
  `Skipped`, `NotRequested`) runs `adb shell sync` on `WM_CLOSE`, control-stdin
  EOF, and managed `Session::shutdown`, exiting immediately on completion and
  killing any timed-out child process.
- **Security Preserved**: SELinux `Enforcing`, `dm-default-key` + `fscrypt`
  encrypted `/data`, `ro.adb.secure=1`, exclusive disk locking after exit.
- **Portable Distribution (Phase 9D)**:
  - Path resolution checks `REMU_HOME` / `REMU_DATA_DIR`, then portable
    exe-relative layout (`kernel/`, `images/`, `data/`), then dev workspace.
  - Safe factory reset: `remu reset-userdata --yes` (refuses without `--yes`).
  - Double-clickable launcher: `scripts/Start-REMU.bat`.
  - Reproducible bundler: `scripts/package-release.ps1 [-IncludeImages]`.

## Quick Start

```powershell
# Launch default portrait phone (720x1600@320, 2048 MiB RAM)
target\release\remu.exe start

# Compact profile on low-RAM laptops
target\release\remu.exe start --profile low-memory --display lightweight

# High-resolution phone with 4 GiB RAM
target\release\remu.exe start --profile performance --display high-res

# Package a portable distribution folder (add -IncludeImages to copy guest images)
powershell -ExecutionPolicy Bypass -File scripts\package-release.ps1
```

## Runtime Dependencies

- Windows 10/11 x86-64 with **Windows Hypervisor Platform** enabled in Windows
  Features and CPU virtualization (SVM/VT-x) enabled in firmware.
- Standalone Android SDK `platform-tools` (`adb.exe`) on `PATH` for ADB/app
  deployment and durable guest `sync` on shutdown.
- Prepared AOSP Cuttlefish Android 17 guest images (`kernel/bzImage`,
  `images/ramdisk-adb.cpio`, `images/super_gpt.img`, `data/metadata.img`,
  `data/aux_gpt.img`, `data/userdata.img`).

## Known Limitations & Honest Notes

- **Google Play Store (Phase 9C)**: Absent from the AOSP Cuttlefish image
  (verified: zero `com.android.vending` / `com.google.gms` packages). Official
  Play Store emulator images are proprietary/redistributable-restricted and
  rely on Google certification / Ranchu stacks; Play Store support is deferred
  pending licensing and compatibility approval.
- **Single-vCPU software rendering**: `ANGLE` → `SwiftShader` on 1 vCPU; host
  3D acceleration and multi-vCPU are future roadmap items.
- **Rotation**: The `Rotate` button toggles Android `user_rotation` (`0..3`),
  which rotates guest content inside the fixed panel orientation and persists
  across reboots until reset.
- **15-minute single-session mixed-workload soak**: Not yet executed
  separately (Phase 8E verified `19/19` cold boots spanning `15 m 5 s` total).
- **Windows-only window backend**: `remu-window` returns `Unsupported` on
  non-Windows targets.
