# REMU — Team Setup Guide (`v0.1.0-beta.1`)

REMU is a standalone, lightweight, Windows-first Android emulator written in Rust using **Windows Hypervisor Platform (WHPX)**.

This source ZIP intentionally excludes downloaded dependencies, generated Rust `target/` outputs, Android system images, Linux/gfxstream source trees, release binaries, credentials, and personal userdata.

---

## A. Windows Prerequisites

- **OS:** Windows 11 x64 (tested on build `10.0.26300.0`). *Windows 10 x64 is not yet live-qualified.*
- **CPU:** x86-64 processor with hardware virtualization (`AMD-V` / `VT-x`) and SLAT enabled in firmware/BIOS.
- **WHPX:** Enable **Windows Hypervisor Platform** (requires Administrator once):
  ```powershell
  Enable-WindowsOptionalFeature -Online -FeatureName HypervisorPlatform -All
  # Reboot if prompted
  ```
- **RAM:** 8 GiB minimum (software profile); 16+ GiB recommended (especially for `gfxstream` or building kernel/renderer).
- **Disk space estimates:**
  - Source ZIP extracted: ~15 MiB
  - Rust build outputs (`target/`): ~2–6 GiB (release) / ~10–25 GiB (debug + tests)
  - Android Cuttlefish guest images: ~10–15 GiB
  - Optional Linux kernel build (Docker): ~8–12 GiB
  - Optional `gfxstream` renderer build: ~5–8 GiB
  - **Recommended free space:** 40+ GiB SSD

---

## B. Rust Build Tools

1. Install **Visual Studio Build Tools** with the **Desktop development with C++** workload (MSVC x64 tools + Windows 10/11 SDK).
2. Install **Rust** via `rustup` (verified with `rustc 1.99.1` / `cargo 1.99.1`, target `x86_64-pc-windows-msvc`):
   ```powershell
   rustup default stable
   rustc --version
   cargo --version
   ```
3. Cargo automatically downloads crates locked in `Cargo.lock` on the first build (no IDE plugin required).

---

## C. Android Environment (No Android Studio Required)

1. Install **Android SDK command-line tools** and **platform-tools (`adb.exe`)** from https://developer.android.com/studio#command-line-tools-only.
   Ensure `adb.exe` is on `PATH` or set `REMU_ADB=C:\path\to\adb.exe`.
2. **Guest Android image used by REMU:**
   - Official AOSP Cuttlefish **Android 17 (API 37)** `aosp_cf_x86_64_only_phone-userdebug`
   - Verified build ID: **`17174557`** (branch: `aosp-android-latest-release`, fingerprint: `Android/generic_system/generic:17/CP4A.261205.010/17174557:userdebug/test-keys`)
   - Source: Android Continuous Integration (`https://ci.android.com`) / `https://android.googlesource.com`
   - Place prepared guest images under:
     ```text
     REMU/
       guest/android/artifacts/bzImage
       guest/android/images/cuttlefish-17174557/work/
         ramdisk-adb.cpio
         super_gpt.img
         metadata.img
         aux_gpt.img
         userdata.img
     ```
   - Or point `REMU_HOME` (and optional `REMU_DATA_DIR`) to your own guest image directory (see `USER_GUIDE.md`).

---

## D. Kernel Preparation (Optional if You Supply a Prebuilt `bzImage`)

- **Kernel version:** Linux **`6.12.123`** (LTS)
- **Source URL:** `https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-6.12.123.tar.xz`
- **Verified SHA-256:** `392e4f76ff9c70efabf4dc6d35ed340934b8b8c58e1c02fe8e19c53d842d37d5`
- **Included REMU patches (`guest/android/patches/`):**
  - `dm-default-key.c` (Android metadata encryption target)
  - `bpf-get-netns-cookie-skb.pl` (Android 17 `netbpfload`)
  - `hvc-max-ports.pl` (Cuttlefish 20+ `/dev/hvc*` ports)
  - `drm-render-allow-dumb.pl` (minigbm dumb buffers on `renderD128`)
  - `selinux-memfd-class.pl`
  - `virtgpu-formats.pl`
- **Build with Docker:**
  ```powershell
  docker build -t remu-guest-builder guest
  docker run --rm -v "${PWD}:/work" -w /work remu-guest-builder bash guest/build.sh
  docker run --rm -v "${PWD}:/work" -w /work remu-guest-builder bash guest/android/build-kernel.sh
  ```
- Output: `guest/android/artifacts/bzImage` and `guest/android/kernel.config`.

---

## E. Optional GPU Acceleration (`gfxstream`)

Software rendering (`software-2d`) does **not** require Clang, CMake, Ninja, or `gfxstream`.

To enable hardware Vulkan/GLES acceleration:
- **Pinned `gfxstream` commit:** `f2a035a1d2cbc05f77c235b4ea6654f0c2610ae5` (see `crates/remu-gfxstream/src/ffi.rs` and `GPU_ACCELERATION_HANDOFF.md`)
- **Build tools:** CMake, Ninja, Clang (Windows x64), Vulkan SDK/driver
- **Runtime:** Set `REMU_GFXSTREAM_DLL` to the full path of your built `gfxstream_backend.dll` (or pass `--gfxstream-dll <path>`).
- **Dynamic adapter check:**
  ```powershell
  .\scripts\qualify-host.ps1 -RemuExe target\release\remu.exe
  ```
- **Fallback:** Use `remu renderer auto <path-to-dll>` or `--gpu-backend software-2d` to fall back cleanly to software rendering.

---

## F. Build and Launch REMU

```powershell
# 1. Verify WHPX & host capabilities
cargo build --release --bin remu --locked
.\target\release\remu.exe check
.\target\release\remu.exe capabilities

# 2. Build optional gfxstream-enabled binary
cargo build --release --features gfxstream --bin remu --locked

# 3. Create & manage an isolated instance (lightweight profile)
.\target\release\remu.exe instances create dev1 --vcpus 1 --ram-mib 1536 --adb-port 15555 --gpu-backend software-2d --display 576x1280
.\target\release\remu.exe instances list
.\target\release\remu.exe start --instance dev1

# 4. Connect ADB, install an APK, and launch
adb connect 127.0.0.1:15555
adb -s 127.0.0.1:15555 install -r app.apk
adb -s 127.0.0.1:15555 shell am start -n com.example.app/.MainActivity

# 5. Stop cleanly
.\target\release\remu.exe instances stop dev1

# 6. Run tests (software & gfxstream)
cargo test --workspace --locked
cargo test --workspace --features gfxstream --locked
```

---

## G. Directory Structure After Setup

```text
REMU/
  Cargo.toml, Cargo.lock          # Rust workspace manifest
  crates/                         # 14 standalone Rust crates
  scripts/                        # Build, packaging, qualification & benchmark scripts
  guest/                          # Kernel patches, configs, Docker recipe & test-app sources
    android/artifacts/bzImage     # Generated by build-kernel.sh (excluded from source ZIP)
    android/images/cuttlefish-... # Downloaded Android images (excluded from source ZIP)
  target/                         # Generated by Cargo (excluded from source ZIP)
  dist/                           # Generated by scripts/package-release.ps1 (excluded)
```

---

## H. Known Limitations

- **ARM64-only APKs:** Cuttlefish x86-64 guest has no proprietary ARM64 binary translator (`ro.dalvik.vm.native.bridge=0`). `remu app install` rejects ARM64-only APKs on the host before calling `adb`.
- **Experimental / deferred features:** `PresentationMode::NativeWindow` child-HWND swap, accelerated ballooning (fail-closed guard retained), full live snapshots, and `4-vCPU gfxstream` (opt-in only).
- **Unverified hardware/OS:** Windows 10 x64, Intel integrated GPUs, and physical low-end laptops have not yet been live-qualified.
