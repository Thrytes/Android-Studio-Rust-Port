# REMU — Source Code Distribution Guide

This archive (`REMU-Source.zip`) is a clean, lightweight source-only distribution
of **REMU** (`v0.1.0`, MIT License). It excludes all build artifacts (`target/`),
cached third-party checkouts, compiled native libraries (`gfxstream_backend.dll`),
Linux kernel build caches/binaries, Android disk images, personal userdata,
screenshots, logs, Python bytecode caches, and redundant backups.

> **Important:** Do **not** distribute `guest/android/images/`, `userdata.img`,
> host ADB private keys (`%USERPROFILE%\.android\adbkey`), or proprietary Google
> Play Store system images. Each developer obtains runtime images locally using
> the instructions below.

---

## 1. Prerequisites

### Required (building & running REMU with default `software-2d`)

- **OS:** Windows 10 (1803+) or Windows 11, x86-64.
- **Hardware virtualization:** CPU virtualization (AMD SVM / Intel VT-x) enabled
  in firmware, plus the **Windows Hypervisor Platform** optional Windows feature.
- **Rust toolchain:** Stable Rust with the `x86_64-pc-windows-msvc` target and
  Visual Studio 2022 C++ Build Tools (developed and verified with `rustc 1.99.1`
  / `cargo 1.99.1`; no `rust-version` MSRV is pinned in `Cargo.toml` yet).
- **Network / crates.io access** on first build (to fetch crates pinned in
  `Cargo.lock`). Use `--offline` only after crates are cached.

### Required for Android runtime & guest kernel builds

- **Android SDK `platform-tools` (`adb.exe`)** on `PATH` for ADB connectivity,
  app management, and graceful guest `sync` on shutdown.
- **Python 3.11+** (standard library only) for `guest/android/tools/assemble_ramdisk.py`
  and `guest/android/tools/secure_adb.py`.
- **Docker Desktop** (Linux containers) to build the Linux 6.12.123 guest
  kernels and minimal fixture via `guest/Dockerfile`.
- **Optional (test APKs only):** Android SDK `build-tools/36.0.0`,
  `platforms/android-36`, `ndk/28.2.13676358`, and JDK (`javac`, `keytool`) for
  `guest/android/{test-app,hw-test-app,audio-test-app}/build.py`.

### Optional (hardware-accelerated `--features gfxstream`)

- **Visual Studio 2022 Build Tools** with:
  - **C++ Clang Compiler for Windows (`ClangCL`)** — tested with ClangCL 19.1.5
    at `VC\Tools\Llvm\x64\bin\clang-cl.exe`.
  - **CMake 3.20+** (VS Build Tools bundles CMake 3.31.6 under
    `Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe`).
  - **Windows 10/11 SDK** (tested with `10.0.26100.0`).
- **Vulkan driver & loader** (`C:\Windows\System32\vulkan-1.dll` + NVIDIA/AMD
  physical GPU Vulkan ICD; software adapters such as SwiftShader/llvmpipe/lavapipe
  are rejected by `remu-gfxstream`).

---

## 2. Building REMU from Source

From the extracted `REMU-Source/` directory:

```powershell
# Verify formatting and lints (optional, recommended for contributors)
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings

# Run unit tests (locked to Cargo.lock)
cargo test --locked --workspace

# Build the default release binary (software-2d, no gfxstream DLL required)
cargo build --locked --release

# Verify host readiness and run the WHPX smoke test
target\release\remu.exe info
target\release\remu.exe check
target\release\remu.exe smoke
```

The default executable is written to `target\release\remu.exe` and requires no
external renderer DLL.

---

## 3. Optional: Obtaining & Building the Pinned `gfxstream` Dependency

`remu-gfxstream` binds to the **upstream open-source** `google/gfxstream` C API
(`STREAM_RENDERER_VERSION 0.1.2`, Apache-2.0). Never substitute or bundle the
proprietary Android SDK Emulator `libgfxstream_backend.dll` (different ABI and
license terms).

### 3.1 Checkout the exact pinned commit

```powershell
mkdir target\p10e2 -Force | Out-Null
git clone --depth 1 https://github.com/google/gfxstream.git target\p10e2\gfxstream
git -C target\p10e2\gfxstream fetch --depth 1 origin f2a035a1d2cbc05f77c235b4ea6654f0c2610ae5
git -C target\p10e2\gfxstream checkout f2a035a1d2cbc05f77c235b4ea6654f0c2610ae5
```

- Repository: `https://github.com/google/gfxstream`
- Pinned commit: `f2a035a1d2cbc05f77c235b4ea6654f0c2610ae5`
- License: Apache-2.0 (`target\p10e2\gfxstream\LICENSE`)

### 3.2 Configure and build with ClangCL (MSVC-only builds fail)

```powershell
$cmake = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe"
$clangCl = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\Llvm\x64\bin\clang-cl.exe"

& $cmake -S target\p10e2\gfxstream -B target\p10e2\build_clang `
    -G "Visual Studio 17 2022" -A x64 -T ClangCL `
    -DENABLE_VKCEREAL_TESTS=OFF `
    -DWITH_BENCHMARK=OFF `
    -DGFXSTREAM_ENABLE_HOST_TRACING=OFF `
    -DASTC_CPU_DECODING=OFF `
    -DUSE_ANGLE_SHADER_PARSER=OFF

& $cmake --build target\p10e2\build_clang --target gfxstream_backend_static --config Release
& $cmake --build target\p10e2\build_clang --target gfxstream_backend --config Release
```

Output DLL: `target\p10e2\build_clang\Release\gfxstream_backend.dll`.

### 3.3 Verify C ABI compatibility

```powershell
& $clangCl /nologo /Zs /std:c++17 `
    /Itarget/p10e2/gfxstream/host/include `
    /Itarget/p10e2/gfxstream/host `
    scripts/check-gfxstream-abi.cpp
```

### 3.4 Binary integrity pin (`crates/remu-gfxstream/src/host.rs`)

For security and ABI safety, `crates/remu-gfxstream/src/host.rs` enforces an
exact file size and SHA-256 check on `gfxstream_backend.dll`:

- Expected `SIZE`: `7,817,216` bytes
- Expected `SHA256`: `f8234fa5bf235c6c792725526f00c25e233d363ba0371dd369f8ba72f0efe7bc`

Because C++ builds embed toolchain/timestamp differences, an independently
rebuilt DLL on another machine will typically have a different size/SHA-256.
After confirming `scripts/check-gfxstream-abi.cpp` passes and reviewing the
build, update `SIZE` and `SHA256` in `crates/remu-gfxstream/src/host.rs` to
match your team's verified build (compute with `Get-FileHash -Algorithm SHA256`).

### 3.5 Build and test with `--features gfxstream`

```powershell
cargo test --locked --workspace --features gfxstream
cargo build --locked --release --features gfxstream

$dll = (Resolve-Path target\p10e2\build_clang\Release\gfxstream_backend.dll).Path
target\release\remu.exe renderer gfxstream $dll
```

Note: Running `cargo build --locked --release` without `--features gfxstream`
restores the default `software-2d` executable.

---

## 4. Building the Guest Kernels (GPL-2.0)

Both guest kernels are built from pinned mainline **Linux 6.12.123** inside the
reproducible Debian bookworm container defined in `guest/Dockerfile`.

- Kernel tarball: `https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-6.12.123.tar.xz`
- Expected SHA-256: `392e4f76ff9c70efabf4dc6d35ed340934b8b8c58e1c02fe8e19c53d842d37d5`
- Base Docker image: `debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c`

From `REMU-Source/`:

```powershell
# 1. Build the reusable container image
docker build -t remu-guest-builder guest

# 2. Build the minimal Linux test fixture (downloads & verifies linux-6.12.123.tar.xz into guest/cache/)
#    Outputs: guest/artifacts/{bzImage,initramfs.cpio.gz,disk.img}
docker run --rm -v "${PWD}:/work" -w /work remu-guest-builder bash guest/build.sh

# 3. Build the Android-compatible guest kernel (applies all 6 patches in guest/android/patches/)
#    Outputs: guest/android/artifacts/bzImage and guest/android/kernel.config
docker run --rm -v "${PWD}:/work" -w /work remu-guest-builder bash guest/android/build-kernel.sh

# 4. Optional: build the static first-stage init tracing helper
#    Output: guest/android/artifacts/first_stage_trace
docker run --rm -v "${PWD}:/work" -w /work remu-guest-builder bash guest/android/build-tools.sh
```

> **GPL-2.0 Notice:** The compiled guest kernels (`bzImage`) are **GPL-2.0**,
> not MIT-licensed. If you redistribute a compiled `bzImage`, you must also
> provide the complete corresponding source (exact Linux 6.12.123 tarball,
> `guest/android/kernel-base.config`, `guest/android/kernel.config`,
> `guest/android/build-kernel.sh`, and all files under `guest/android/patches/`).

---

## 5. Obtaining Compatible Android Images (Not Redistributed)

Android system images are excluded from this archive and must be downloaded
locally by each developer.

### Tested Cuttlefish Android 17 image (AOSP, Apache-2.0)

- Build: `aosp_cf_x86_64_only_phone-userdebug` build `17174557`
- Fingerprint: `generic/aosp_cf_x86_64_only_phone/vsoc_x86_64_only:17/CP4A.261205.010/17174557:userdebug/test-keys`
- Source: `https://ci.android.com/builds/submitted/17174557/aosp_cf_x86_64_only_phone-userdebug/latest/raw/`
- Archive: `aosp_cf_x86_64_only_phone-img-17174557.zip` (`1,382,687,685` bytes)
- Verified SHA-256: `08fb01061d87741336e027e1e46cfb3c5244a484b62e07aa0550687937923d74`
- Do **not** download or depend on `cvd-host_package`.

Extract to `guest/android/images/cuttlefish-17174557/extracted/` and prepare
the runtime work images under `guest/android/images/cuttlefish-17174557/work/`
(or a portable `REMU_HOME` layout):

| File | Location (`REMU_HOME` layout) | Location (workspace default) |
| --- | --- | --- |
| `bzImage` | `%REMU_HOME%\kernel\bzImage` | `guest\android\artifacts\bzImage` |
| `ramdisk-adb.cpio` | `%REMU_HOME%\images\ramdisk-adb.cpio` | `guest\android\images\cuttlefish-17174557\work\ramdisk-adb.cpio` |
| `super_gpt.img` | `%REMU_HOME%\images\super_gpt.img` | `guest\android\images\cuttlefish-17174557\work\super_gpt.img` |
| `metadata.img` | `%REMU_DATA_DIR%\metadata.img` | `guest\android\images\cuttlefish-17174557\work\metadata.img` |
| `aux_gpt.img` | `%REMU_DATA_DIR%\aux_gpt.img` | `guest\android\images\cuttlefish-17174557\work\aux_gpt.img` |
| `userdata.img` | `%REMU_DATA_DIR%\userdata.img` | `guest\android\images\cuttlefish-17174557\work\userdata.img` |

Details on assembling the GPT disks (`super_gpt.img`, `aux_gpt.img` with `misc`,
`vbmeta*`, `boot_a`, `init_boot_a`, and 1 MiB zeroed `frp`) and `ramdisk-cutf.cpio`
using `guest/android/tools/assemble_ramdisk.py` and `guest/android/fstab.cutf_cvm`
are recorded in `EMULATOR_PROGRESS.md` (sections 20–24).

Once `ramdisk-cutf.cpio` is assembled, enforce authenticated ADB (`ro.adb.secure=1`):

```powershell
python guest\android\tools\secure_adb.py
```

`REMU_DATA_DIR` can be set separately from `REMU_HOME` so each developer keeps
writable `userdata.img`, `metadata.img`, and `aux_gpt.img` outside read-only
system images.

---

## 6. Launching REMU

### Minimal Linux fixture (after step 4.2)

```powershell
target\release\remu.exe boot `
    --kernel guest\artifacts\bzImage `
    --initrd guest\artifacts\initramfs.cpio.gz `
    --cmdline "console=ttyS0 earlyprintk=serial,ttyS0,115200"
```

### Android 17 portrait phone (after steps 4.3 and 5)

```powershell
# Default windowed session (720x1600 @ 320 DPI, 2048 MiB RAM, networking on)
target\release\remu.exe start --timeout 900 --audio-volume 60

# Or via the portable launcher script:
scripts\Start-REMU.bat

# Headless session:
target\release\remu.exe start --headless --control-stdin --timeout 180

# Compact / performance profiles:
target\release\remu.exe start --profile low-memory --display lightweight
target\release\remu.exe start --profile performance --display high-res

# Disable networking, or opt in to host loopback (10.0.2.2 -> 127.0.0.1):
target\release\remu.exe start --no-net
target\release\remu.exe start --net-host-loopback

# Reset writable userdata (requires --yes):
target\release\remu.exe reset-userdata --yes
```

In a second terminal, wait for authenticated ADB:

```powershell
target\release\remu.exe app wait
adb -s 127.0.0.1:15555 shell getprop sys.boot_completed
```

Only run **one** VM instance per writable disk set (`metadata.img`,
`aux_gpt.img`, `userdata.img`).

---

## 7. Licensing & Audit Notes for Distributors

1. **REMU host source (`crates/`, `scripts/`, `guest/init/init.c`, docs):** MIT
   License (`LICENSE`). `README.md` notes the license choice is provisional and
   should be confirmed by Thrytes before the first public release.
2. **Rust dependencies (`Cargo.lock`):**
   - See `THIRD_PARTY_NOTICES.md` for direct and transitive crate notices.
   - **Audit gap found during packaging:** `hash32 0.3.1` and
     `stable_deref_trait 1.2.1` (both `MIT OR Apache-2.0`, pulled in transitively
     by `heapless 0.9.4` -> `smoltcp 0.14.0` -> `remu-net`) are active in the
     Windows build tree and should be added to `THIRD_PARTY_NOTICES.md` and
     `DEPENDENCIES.md`. `Cargo.lock` also records three optional/inactive crates
     (`defmt 1.2.0`, `defmt-macros 1.2.0`, `defmt-parser 1.1.0`, all
     `MIT OR Apache-2.0`).
   - Binary distributions must bundle `THIRD_PARTY_NOTICES.md` plus the full
     upstream license texts (including Unicode-3.0 for `unicode-ident`).
3. **Guest kernel patches (`guest/android/patches/`):**
   - All 6 files apply to the GPL-2.0 Linux 6.12.123 kernel tree.
   - `dm-default-key.c` carries an explicit `SPDX-License-Identifier: GPL-2.0`
     and `Copyright (C) 2017 Google, Inc.` notice.
   - **Audit gap found during packaging:** `THIRD_PARTY_NOTICES.md` lists 5 of
     the 6 patch files and omits `selinux-memfd-class.pl` (backports SELinux
     `POLICYDB_CAP_MEMFD_CLASS` / `memfd_file`). Add it before a public release.
4. **Optional `gfxstream`:** Not bundled. Upstream `google/gfxstream` is
   Apache-2.0; preserve its `LICENSE` and notices if you distribute a built DLL,
   and review linked runtime dependencies separately.
5. **Disposable test APK scripts:** `guest/android/*-test-app/build.py` generate
   a throwaway local `fixture.jks` keystore at runtime with literal password
   `fixture` for debug probing only. Never commit or reuse generated `.jks` or
   `.apk` files.
6. **Historical handoff docs:** `AI_HANDOFF.md`, `EMULATOR_PROGRESS.md`, and
   `GPU_ACCELERATION_HANDOFF.md` contain 3 informational references to the
   original author's local Windows SDK / temp AVD paths. No secrets, tokens,
   private keys, or userdata are included in this archive.

---

## 8. Recommended `.gitignore`

See `RECOMMENDED.gitignore` in this package for suggested ignore rules to keep
the Git repository lightweight (note: the original repository's `.gitignore` was
left unmodified during packaging).
