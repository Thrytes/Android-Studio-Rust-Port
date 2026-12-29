# REMU — Reproducible Dependency Manifest (`v0.1.0-beta.1`)

| Dependency | Version / Pinned Revision | Official Source | Required / Optional | Output Location | License |
|---|---|---|---|---|---|
| **Rust toolchain** | `1.99.1` (`x86_64-pc-windows-msvc`) | https://rustup.rs | Required | `%USERPROFILE%\.rustup` | MIT / Apache-2.0 |
| **MSVC Build Tools & Windows SDK** | VS Build Tools (C++ workload) | https://visualstudio.microsoft.com/downloads/ | Required | System | Proprietary (Microsoft) |
| **Windows Hypervisor Platform** | Windows 11 x64 built-in feature | OS optional feature (`HypervisorPlatform`) | Required | System | Windows OS |
| **Cargo crates** | Locked in `Cargo.lock` (`thiserror 2.0`, `windows 0.62`, etc.) | https://crates.io | Required (auto-fetched) | `%USERPROFILE%\.cargo` | See `THIRD_PARTY_NOTICES.md` |
| **Android platform-tools (`adb`)** | Latest official SDK platform-tools | https://developer.android.com/tools/releases/platform-tools | Required (runtime) | `PATH` or `REMU_ADB` | Apache-2.0 |
| **Linux kernel source** | `6.12.123` LTS (SHA-256: `392e4f76ff9c70efabf4dc6d35ed340934b8b8c58e1c02fe8e19c53d842d37d5`) | `https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-6.12.123.tar.xz` | Required (guest rebuild) | `guest/cache/linux-6.12.123.tar.xz` → `guest/android/artifacts/bzImage` | GPL-2.0 |
| **Docker** | Docker Desktop (Debian bookworm builder) | https://www.docker.com/products/docker-desktop/ | Optional (kernel build only) | System | Proprietary / Apache-2.0 |
| **Android Cuttlefish guest** | Android 17 / API 37, build `17174557` (`aosp_cf_x86_64_only_phone-userdebug`) | `https://ci.android.com` / `https://android.googlesource.com` | Required (runtime) | `guest/android/images/cuttlefish-17174557/work/` | Apache-2.0 (AOSP) |
| **`gfxstream` renderer** | Commit `f2a035a1d2cbc05f77c235b4ea6654f0c2610ae5` | Upstream gfxstream (`virtio-gpu-gfxstream-renderer.h 0.1.2`) | Optional (GPU accel) | `REMU_GFXSTREAM_DLL` (`gfxstream_backend.dll`) | Apache-2.0 |
| **CMake / Ninja / Clang** | Windows x64 | LLVM / Kitware / Ninja | Optional (`gfxstream` build only) | System | Apache-2.0 / BSD-3 |
| **Vulkan Runtime / GPU ICD** | Dynamic Windows Registry discovery (`VulkanDriverName`) | GPU vendor driver (NVIDIA / AMD / Intel) | Optional (GPU accel) | System DriverStore | Vendor license |

For full per-crate attribution, see `THIRD_PARTY_NOTICES.md`.
