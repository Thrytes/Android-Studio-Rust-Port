# REMU Windows Compatibility Report (Phase 16)

## Verified Runtime & Build Configuration

- **Verified host:** Windows 11 Home Single Language (`10.0.26300.0`), AMD Ryzen AI 9 HX 370 (24 logical CPUs), 31.1 GiB RAM, AMD Radeon 890M (`32.0.13062.3005`) + NVIDIA GeForce RTX 5070 Ti Laptop GPU (`32.0.16.2147`).
- **Rust target:** Portable **`x86_64-pc-windows-msvc`** (default SSE2 baseline). **Zero** `.cargo/config.toml`, **zero** `target-cpu=native`, **zero** AVX/AVX2/SSE4/BMI compiler lock-in detected in `Cargo.toml` or crate manifests.
- **Required OS feature:** Windows Hypervisor Platform (`WinHvPlatform.dll`, `WHvGetCapability(HypervisorPresent)`). Feature-detected cleanly at startup with descriptive errors when disabled.
- **Default engine (`software-2d`):** Requires **no** GPU driver, **no** Vulkan loader, **no** `gfxstream_backend.dll`, **no** QEMU, **no** Docker, and **no** Android Studio.
- **Optional hardware acceleration (`--features gfxstream`):** Requires pinned `gfxstream_backend.dll` and a compatible host Vulkan driver. Falls back cleanly to `software-2d` when unconfigured or explicitly disabled.

## Compatibility Status (Honest Distinction)

| Platform / Hardware | Status | Evidence |
|---|---|---|
| Windows 11 x64 (`26300`) + AMD CPU + NVIDIA RTX 5070 Ti | **Verified** | Full Phases 0–16C live suite (`636/0/10`), `Vulkan 1.4.357` / `GLES 3.2` |
| **Windows 11 x64 (`26300`) + AMD Radeon 890M iGPU** | **Verified (Phase 16C–16D)** | Dynamically discovered via `scripts/qualify-host.ps1` (`amd-vulkan64.json`): `Vulkan 1.3.302` / `GLES 3.2`, **`54.9 FPS`** (`630` frames), **`43` threads**, `boot=47.97–49.77s`, `tsc`, native `x86_64` v1→v2 deploy/update OK, 2× H.264 `360×800` MP4 recordings (zero restarts, `1` frame each), `pid_stable=True`, `Enforcing/encrypted`, `rc=0` |
| Windows 10 x64 (1803+/WHPX-capable) | Theoretical (untested on physical Win10 host) | Portable `x86_64-pc-windows-msvc` target + standard Win32/WHPX APIs |
| Intel x64 CPUs + Intel iGPU | Theoretical (untested on physical Intel host) | No AMD-specific instructions; software-2d has zero GPU dependency |
| Windows ARM64 / 32-bit Windows | **Unsupported** | Separate architecture targets |
