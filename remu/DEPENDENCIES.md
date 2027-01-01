# Dependencies and technology evaluation

This document records every dependency, its license, why it is present, and the
evaluation of the technologies named in the project brief. It is intentionally
conservative: a crate is only adopted when it solves a real problem for the
current phase.

Metadata was queried from the crates.io API on 2026-12-20 (latest version at
that time), and licenses of the current lockfile were confirmed with
`cargo metadata`. Phase 7 added `smoltcp` 0.14.0 and its locked dependencies,
and reused `mio` 1.2.4. Versions in `Cargo.lock` are the exact ones used.

## 1. Current dependencies

### Runtime

| Crate | Version | License | Platform | Why |
| --- | --- | --- | --- | --- |
| `windows` | 0.62.2 | MIT OR Apache-2.0 | Windows | Official Microsoft bindings for `WinHvPlatform.dll` (`WHv*`), `kernel32` memory APIs and Win32 error codes. Hand-writing the WHPX ABI was rejected as error-prone. |
| `thiserror` | 2.0.21 | MIT OR Apache-2.0 | all | Derives `std::error::Error` for the structured error enum without boilerplate. |
| `mio` | 1.2.4 | MIT | all | Event-driven socket readiness for the local ADB vsock bridge and the `remu-net` network worker. Default features are off; only `net` and `os-poll` are enabled. |
| `smoltcp` | 0.14.0 | 0BSD | all | User-mode TCP/IP for virtio-net: ARP and terminated guest TCP connections. Default features are off; enabled features are `std`, `medium-ethernet`, `proto-ipv4`, `socket-tcp`, `iface-max-addr-count-4`, `iface-max-route-count-2`. |

Enabled `windows` features: `Win32_Foundation`, `Win32_System_Hypervisor`,
`Win32_System_Memory`, `Win32_System_Power`. `Win32_System_Power` is required
because the generated binding gates `WHvSetupPartition` behind it; it does not
mean the emulator uses power management.

Phase 10D.2 (device controls, native settings panel, host webcam preview) added
**no new external crates**: `crates/remu-control` and the front-end crates reuse
the same `windows` 0.62.2 dependency with additional features. `remu-control`
enables `Win32_Foundation`, `Win32_Media_MediaFoundation` and `Win32_System_Com`
(Media Foundation host camera enumeration/capture); `remu-window` enables
`Win32_Foundation`, `Win32_Graphics_Gdi`, `Win32_System_DataExchange`,
`Win32_System_LibraryLoader`, `Win32_System_Memory`,
`Win32_UI_Controls_Dialogs`, `Win32_UI_HiDpi`, `Win32_UI_Shell`,
`Win32_UI_WindowsAndMessaging` and `Win32_UI_Input_KeyboardAndMouse`;
`remu-cli` enables `Win32_Media_Audio` for the Windows `waveOut`/`waveIn`
backend. `Cargo.lock` remains unchanged in crate set by these additions.

`mio` 1.2.4 is shared by the optional local ADB stream and the Phase 7
`remu-net` worker, always with default features off and only `net` and
`os-poll` enabled. Its Windows dependency is `windows-sys` 0.61.2. Cargo also
locks libc 0.2.191 and wasi 0.11.1+wasi-snapshot-preview1 for other targets.
`remu-net` also depends on `smoltcp` 0.14.0; the resolved smoltcp tree adds
`bitflags` 1.3.2, `byteorder` 1.5.1, `cfg-if` 1.0.5, `heapless` 0.9.4 and
`managed` 0.8.0. Standalone adb is an external executable for developer
commands. The optional fixture build uses Python, JDK, SDK and NDK tools. None
are embedded in the Rust VM. No Windows driver, administrator privilege,
external networking service or firewall change is required for networking.

### Transitive (via `windows` and `thiserror`)

| Crate | Version | License |
| --- | --- | --- |
| `windows-core` | 0.62.2 | MIT OR Apache-2.0 |
| `windows-collections` | 0.3.2 | MIT OR Apache-2.0 |
| `windows-future` | 0.3.2 | MIT OR Apache-2.0 |
| `windows-implement` | 0.60.2 | MIT OR Apache-2.0 |
| `windows-interface` | 0.59.3 | MIT OR Apache-2.0 |
| `windows-link` | 0.2.1 | MIT OR Apache-2.0 |
| `windows-numerics` | 0.3.1 | MIT OR Apache-2.0 |
| `windows-result` | 0.4.1 | MIT OR Apache-2.0 |
| `windows-strings` | 0.5.1 | MIT OR Apache-2.0 |
| `windows-threading` | 0.2.1 | MIT OR Apache-2.0 |
| `thiserror-impl` | 2.0.21 | MIT OR Apache-2.0 |
| `proc-macro2` | 1.0.107 | MIT OR Apache-2.0 |
| `quote` | 1.0.47 | MIT OR Apache-2.0 |
| `syn` | 2.0.119 / 3.0.10 | MIT OR Apache-2.0 |
| `unicode-ident` | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| `bitflags` (via `smoltcp`) | 1.3.2 | MIT OR Apache-2.0 |
| `byteorder` (via `smoltcp`) | 1.5.1 | Unlicense OR MIT |
| `cfg-if` (via `smoltcp`) | 1.0.5 | MIT OR Apache-2.0 |
| `heapless` (via `smoltcp`) | 0.9.4 | MIT OR Apache-2.0 |
| `managed` (via `smoltcp`) | 0.8.0 | 0BSD |
| `windows-sys` (via `mio`) | 0.61.2 | MIT OR Apache-2.0 |
| `libc` (via `mio`, non-Windows targets) | 0.2.191 | MIT OR Apache-2.0 |
| `wasi` (via `mio`, non-Windows targets) | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR MIT OR Apache-2.0 WITH LLVM-exception |

No dependency is Android-related, and none comes from Google's emulator or
QEMU.

### Local test inputs (not dependencies)

The Android bring-up uses inputs that are never linked into `remu` and are not
distributed with it:

| Input | Purpose | Notes |
| --- | --- | --- |
| Android SDK system image (`android-37.0`, `google_apis_playstore`, `x86_64`) | boot target | Proprietary Google image, installed locally by the user; not redistributed. |
| AOSP system image (`android-34`, `default`, `x86_64`) | boot target | AOSP open-source build, downloaded from the SDK repository with approval and kept under `guest/android/images/` (git-ignored); not redistributed. |
| Linux 6.12.123 source (kernel.org) | Android-capable guest kernel | GPL-2.0. Built by `guest/android/build-kernel.sh` with the SDK kernel config as a base. |
| `dm-default-key.c` (Android common kernel, `android16-6.12`) | dm-default-key target for metadata encryption | GPL-2.0, Google. Stored in `guest/android/patches/` and compiled into the guest kernel; not linked into `remu`. |
| Debian bookworm container (`remu-guest-builder`) | reproducible guest builds | Only used to build guest artifacts, not part of the emulator. |

The emulator host side that normally provisions these images (metadata
encryption keys, AVD disks) is not a dependency and is not used; its absence is
documented as a bring-up limitation in `EMULATOR_PROGRESS.md`.

### Build and platform requirements

| Requirement | Purpose | Notes |
| --- | --- | --- |
| Rust stable (`rustc 1.99.1`, MSVC target) | build | MSRV is not established yet; the workspace has no `rust-version`. |
| `WinHvPlatform.dll` / `WinHvEmulation.dll` (Windows 10/11) | WHPX | System components; the Windows Hypervisor Platform feature provides them. |
| Hyper-V hypervisor + CPU virtualization firmware setting | WHPX | Already present on the development machine. |
| Windows SDK headers | documentation only | Not a build dependency. |

## 2. Technology evaluation

Legend for "Decision": **adopted** (used now), **deferred** (suitable later, not
needed yet), **not adopted** (evaluated and rejected for now).

### Windows Hypervisor Platform (WHPX) - adopted

- Windows API for user-mode VMMs; a thin, documented boundary to the Hyper-V
  hypervisor.
- Requires Windows 10 1803+ and the "Windows Hypervisor Platform" feature.
- Already enabled and verified on the development host (Windows 11 26300,
  AMD Ryzen AI 9 HX 370).
- Risk: the host must already run the Hyper-V hypervisor; this is the standard
  Windows setup for WSL2/Android Emulator/Docker users. `remu check` explains
  remediation.

### crosvm - not adopted as a dependency (reference architecture)

- Not published as a reusable library crate on crates.io (the API returns 404);
  upstream is a complete VMM application.
- BSD-3-Clause upstream; verify before copying any code.
- Useful as a reference for virtio device structure and Rust VMM layering.
- We keep our own small abstraction instead of depending on its internals.

### rust-vmm family

| Crate | Latest (2026-12-20) | License | Decision |
| --- | --- | --- | --- |
| `vm-memory` | 0.18.0 (2025-12-11) | Apache-2.0 OR BSD-3-Clause | deferred |
| `linux-loader` | 0.14.0 (2026-06-26) | Apache-2.0 AND BSD-3-Clause | deferred |
| `virtio-queue` | 0.18.0 (2026-07-07) | Apache-2.0 AND BSD-3-Clause | deferred |
| `vhost` | 0.18.1 (2026-11-13) | Apache-2.0 OR BSD-3-Clause | deferred |
| `kvm-ioctls` | 0.25.1 (2026-10-08) | Apache-2.0 OR MIT | deferred |
| `kvm-bindings` | 0.14.2 (2026-10-08) | (crates.io metadata empty) | deferred |
| `vmm-sys-util` | 0.15.0 (2025-08-07) | (crates.io metadata empty) | deferred |
| `vm-fdt` | 0.3.0 (2023-11-15) | Apache-2.0 OR BSD-3-Clause | deferred |

Reasoning:

- `vm-memory` is useful when several backends share guest-memory abstractions.
  Phase 1 maps one `VirtualAlloc` region per region through WHPX; adopting it now
  would add indirection without a second backend to justify it. Revisit with the
  KVM backend.
- `linux-loader` loads Linux kernels/initrds; Android uses its own boot image
  format, so it will be evaluated in Phase 2 alongside that parser.
- `virtio-queue` fits Phase 3 when virtio devices exist.
- `kvm-ioctls`/`kvm-bindings` are for the future Linux backend, not Windows.
- Empty license metadata is a warning: check each crate's `Cargo.toml` before
  adoption.

### virtio - in-house

The virtio-mmio transport, split virtqueue, virtio-blk, virtio-gpu control
transport, virtio-console, virtio-input, virtio-vsock and virtio-net are
implemented in `remu-virtio`. The `virtio-queue` crate was not adopted; no
external virtio crate is a dependency.

### rutabaga_gfx - deferred (verified 2026-12-25)

- `rutabaga_gfx` 0.1.90, BSD-3-Clause, MSRV 1.81, last release 2026-11-24;
  repository `magma-gpu/rutabaga_gfx`; features `gbm`, `gfxstream`,
  `virgl_renderer`, `vulkano` (prototype); deps cfg-if, libc, log, remain,
  serde, serde_json, thiserror, zerocopy, magma-gpu 0.1.91, build-dep pkg-config.
- A Rust VGI command-stream frontend, but it still needs a renderer backend
  (virglrenderer/gfxstream, largely C/C++) and platform graphics libraries. It is
  **not cached locally** and has no complete Windows renderer of its own; its
  `gfxstream` feature requires the native gfxstream host library built for
  Windows. Kumquat notes full windowing only on dma_buf/dma_fence platforms and
  headless apps mostly on Nvidia.
- The display device contract (`remu-gpu` 2D protocol and `HostDisplay`) now
  exists and the Linux/Android 2D path is verified. `rutabaga_gfx` remains
  deferred for the Android 3D backend; it is an optional Rust wrapper once the
  native gfxstream host works on Windows, not a substitute for the native
  renderer and not needed for the first spike. Any non-Rust renderer dependency
  must be documented in `THIRD_PARTY_NOTICES.md` if adopted.

### gfxstream - deferred host backend (verified 2026-12-25)

- Upstream `google/gfxstream` (not a Rust crate; not on crates.io) is the C++
  graphics streaming layer of the Android Emulator ecosystem. Host C API
  (`host/include/gfxstream/virtio-gpu-gfxstream-renderer.h`, version 0.1.2)
  exports `stream_renderer_init/teardown/resource_create/unref/context_create/
  destroy/ctx_attach_resource/ctx_detach_resource/submit_cmd/transfer_read_iov/
  transfer_write_iov/get_cap_set/fill_caps/resource_attach_iov/detach_iov/
  create_blob/export_blob/resource_map/unmap/map_info/create_fence/vulkan_info`;
  host build via CMake/Bazel/Meson (`host/CMakeLists.txt` links `D3d9.lib` on
  WIN32; Windows EGL platform option in `meson_options.txt`).
- License Apache-2.0 (verified in headers/README/NOTICE). Compatible with REMU's
  MIT project provided it is **built from upstream source**; the Android SDK
  Emulator 37.2.13 `lib64\libgfxstream_backend.dll` is a proprietary local
  test artifact only (exports `gfxstream_backend_*`, not the upstream
  `stream_renderer_*` ABI) and must not be linked, bundled or probed by REMU
  code/tests as a dependency (dependency policy rule 5).
- Windows host feasibility is plausible but unproven in this environment: CMake
  3.31.6 exists inside VS BuildTools but is not on PATH, **no `clang-cl` was
  found**, and there are no host EGL/GLES vendor ICD DLLs (`opengl32.dll` is
  the Microsoft GDI generic path). Vulkan 1.4/1.3 drivers and the loader are
  present for both NVIDIA RTX 5070 Ti Laptop and AMD Radeon 890M adapters, so a
  Vulkan-backed host renderer is the preferred first spike; a GLES/EGL path
  would additionally need EGL/GLES DLLs built from ANGLE or equivalent.
- `gfxstream` remains deferred for the Android 3D backend; Phase 10E.1A
  verified the comparison and recommends it as the target backend once a Windows
  host build spike passes (see `GPU_ACCELERATION_HANDOFF.md` sections 4 and 14).
- No gfxstream code is used in this project; no new external crate was added in
  Phase 10E.1A.

### Phase 10E.2A gfxstream Windows build findings (25 December 2026, GO)

- Shallow clone of upstream `google/gfxstream` @
  `f2a035a1d2cbc05f77c235b4ea6654f0c2610ae5` at `target/p10e2/gfxstream`
  (gitignored experiment dir, not part of repo). Clean source — no experimental
  MSVC compatibility patches applied.
- CMake configure (ClangCL x64, VS 2022 generator, `-T ClangCL`,
  Windows SDK 10.0.26100.0): SUCCEEDED.
- Build `gfxstream_backend_static` + `gfxstream_backend` (ClangCL, Release):
  SUCCEEDED (warnings only).
- Artifacts: `gfxstream_backend.dll` 7,817,216 B;
  `gfxstream_backend_static.lib` 14,196,962 B at
  `target/p10e2/build_clang/Release/`.
- All `stream_renderer_*` C API exports present (`dumpbin /exports` validated).
- Runtime validation: `stream_renderer_init` returned 0 and selected the physical
  `NVIDIA GeForce RTX 5070 Ti Laptop GPU` (Vulkan 1.4.357) via host
  `vulkan-1.dll`; `stream_renderer_teardown` clean. Not SwiftShader/llvmpipe/
  lavapipe.
- Upstream gfxstream README (Windows) requires the Clang C++ toolchain and
  `-A x64 -T ClangCL`. ClangCL 19.1.5 is installed at
  `VC\Tools\Llvm\x64\bin\clang-cl.exe`.
- Go/No-Go: **GO.** gfxstream builds and initializes on the physical GPU with
  ClangCL. To proceed to 10E.2B, implement the feature-gated Rust FFI wrapper
  over `gfxstream_backend.dll` (off by default; upstream source only — never the
  Android SDK DLL).
- Local MSVC-compat patch scripts (`target/p10e2/patch_*.py`) were from the
  earlier blocked attempt only; they are NOT part of rust-emulator and NOT
  committed, and were not used for the GO build.

### Phase 10E.1A dependency review (2026-12-25)

- No new external crates were added; all new backend/telemetry code is std-only.
- Candidate backends evaluated against upstream sources/metadata: gfxstream
  (Apache-2.0, recommended target), rutabaga_gfx 0.1.90 (BSD-3-Clause,
  frontend-only deferral), virglrenderer/Venus (rejected: no verified Windows
  host support and no guest Mesa virgl/venus drivers or ICD JSONs in the stock
  Cuttlefish image), ANGLE (BSD-3-Clause; translator only, not a guest
  command-stream transport; host EGL/GLES absent on this host), wgpu 30.0.2
  (cached; host rendering/presentation only, no guest GLES/Vulkan
  virtualization). See `GPU_ACCELERATION_HANDOFF.md` section 4.
- Native non-Rust libraries are adopted only when documented and bundled/
  distributed legally (dependency policy rule 6); any gfxstream/ANGLE host
  library adopted later must be built from upstream source, pinned, and recorded
  in this file and `THIRD_PARTY_NOTICES.md`.

### smoltcp - adopted (Phase 7)

- `smoltcp` 0.14.0, 0BSD, MSRV 1.91, last release 2026-08-17.
- Adopted for Phase 7 because it provides a mature, small, no-allocator-style
  IPv4/ARP/TCP stack for ARP and guest TCP termination in `remu-net`, without a
  driver, host network configuration or QEMU/crosvm dependency.
- Used with default features off and only the needed features (`std`,
  `medium-ethernet`, `proto-ipv4`, `socket-tcp`, `iface-max-addr-count-4`,
  `iface-max-route-count-2`). DHCP, DNS forwarding, UDP NAT, ICMP echo and host
  socket bridging are handled by REMU code around it.

### cpal - deferred

- `cpal` 0.18.2, Apache-2.0, MSRV 1.85, last release 2026-08-16.
- Cross-platform audio output for Phase 5. Bounded ring buffers and a real-time
  thread policy must be designed before adopting it.

The `windows` crate gained the `Win32_System_Threading` feature in Phase 2 (same
crate, same license) for a boot-time thread priority hint; that hint was removed
in Phase 2.2 together with the feature, after the ACPI PM timer made it
unnecessary.

`linux-loader` and `vm-memory` were re-evaluated for the Linux boot stack and
**not adopted**: `remu-boot` implements a strictly validated bzImage parser of
our own and the machine owns WHPX-backed guest memory, so the rust-vmm memory
abstraction would add indirection without a second backend. They remain
candidates for the virtio device phase. No new external crate was added in
Phase 2.

The Linux kernel guest fixture (`guest/`) is a GPL-2.0 build output produced from
kernel.org source. It is a guest artifact, not a linked dependency, and is not
distributed with this repository. Its kernel is built with `CONFIG_ACPI=y` so
the guest can discover the platform's ACPI PM timer, and with
`CONFIG_DRM_VIRTIO_GPU=y` / fbdev emulation for the Linux 2D graphics fixture.
The Android bring-up kernel in `guest/android/` is GPL-2.0 and includes the
GPL-2.0 `dm-default-key.c` driver from the Android common kernel; see
`THIRD_PARTY_NOTICES.md` for attribution, modifications and redistribution
obligations. The guest kernel is not MIT-licensed.

## 3. Dependency policy

1. A dependency must be justified by a current phase; "might be useful" is not
   enough.
2. Check license, latest release date, supported platforms and transitive
   weight before adoption.
3. Prefer a small, well-maintained crate over reimplementing a protocol, but
   prefer a small local abstraction over a large framework that dictates the
   architecture.
4. Every new dependency updates this file and `THIRD_PARTY_NOTICES.md`.
5. No dependency may come from the Android Emulator/QEMU codebase.
6. Native (non-Rust) libraries are only adopted when documented as such and
   bundled/distributed legally.

## 4. Verifying the current tree

```powershell
cargo tree --workspace
cargo metadata --format-version 1
```

The first command is the authoritative current tree; the tables above describe
the Phase 7 state.

## Phase 10E.2B optional host diagnostic

remu-cli feature `gfxstream` adds local remu-gfxstream on Windows x64.
It directly uses the existing locked windows-sys 0.61.2 (MIT OR Apache-2.0)
for Foundation, Security/Cryptography (system bcrypt.dll), LibraryLoader,
ProcessStatus, Diagnostics/ToolHelp and Threading. No new registry package,
build script, link library or SDK emulator runtime. Workspace tests compile
the crate independently even with the CLI feature disabled.

The accepted upstream build is google/gfxstream at
f2a035a1d2cbc05f77c235b4ea6654f0c2610ae5, C API 0.1.2. The 7,817,216-byte
DLL SHA-256 is f8234fa5bf235c6c792725526f00c25e233d363ba0371dd369f8ba72f0efe7bc.
There is no runtime API version getter. Recheck headers, ABI and hardware
before updating the pin for any rebuild. The 14,196,962-byte static library
is unused. Direct DLL imports verified by dumpbin include MSVCP140, VCRUNTIME140,
VCRUNTIME140_1, KERNEL32, ADVAPI32, SHLWAPI, USER32 and api-ms-win-crt
(time, locale, stdio, heap, runtime, filesystem, string, environment, convert,
math). Vulkan requires the system vulkan-1.dll and a working vendor ICD.
Use a trusted installation directory. The default CLI needs none of the
additional renderer files. Commands are in GPU_ACCELERATION_HANDOFF.md §19.

## 10E.2C.3 local feature wiring

remu-gfxstream uses workspace remu-whpx with gpu-lab, which enables the
optional workspace remu-gpu dependency for shared slot and ASG definitions.
No new registry package, DLL or redistribution is required. The compile-only
ClangCL check also reads the pinned host ring_buffer.h. The release
diagnostic needs working WHPX and the existing vendor Vulkan installation.
The default executable requires no gfxstream library.

## 10E.2E.2 test tooling

No new Rust registry, runtime or renderer dependency. remu-machine
unit tests explicitly enable the existing remu-gpu gpu-lab feature for
aperture layout checks. The optional scripts/gles-probe fixture uses
the installed JDK 17, Android platform 36 and build-tools 36.0.0.
The Python pixel checker requires Pillow. Local process sampling used
psutil, Windows GPU counters and nvidia-smi. None ship with REMU.
The local test certificate is for the probe only.
