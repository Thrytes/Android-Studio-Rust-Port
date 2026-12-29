## Phase 13R–14 verification

Verified developer subset and engine packages documented in DEVELOPER_PLATFORM_FINAL_REPORT.md. Remaining qualification includes launch-under-debugger, connectedAndroidTest, DevTools memory recording, broader frameworks, repeated large-APK performance, ANR/TSC investigation and a post-fix extended dual run. No GUI integration started.

---

# Roadmap

Phased plan for the independent Rust Android emulator. Each phase has explicit
exit criteria; a phase is only marked complete when its tests are verified.

Status legend: **complete**, **in progress**, **planned**, **blocked**.

Current position: **Phases 0–9, 10E (GPU acceleration, SMP, automatic memory management), 10F.1 (ARM64 feasibility: NO-GO for v1.0), and 10G (multi-instance implementation & live 2-instance validation)** complete! See `AI_HANDOFF.md`, `MEMORY_PERFORMANCE_REPORT.md`, `ARM64_COMPATIBILITY_HANDOFF.md`, and `MULTI_INSTANCE_PERFORMANCE_REPORT.md`. Baseline: **620 passed, 0 failed, 10 ignored** (default & `--features gfxstream`).
(Windows 11 x86-64, WHPX; see `EMULATOR_PROGRESS.md` sections 20–30 and
`RELEASE_NOTES.md`). Android 17 Cuttlefish (`17174557`) runs as a
**720×1600 @ 320 DPI portrait phone** with native APK picker + drag-and-drop
(single/split/files), explicit `Ctrl+Shift+V` clipboard paste, `push`/`pull`/
`battery` CLI, dual-slot multitouch + `Ctrl`+Wheel pinch-to-zoom, fullscreen
(`F11`), durable `adb shell sync` shutdown, and **542** passing tests in each graphics configuration.
See GPU_ACCELERATION_HANDOFF.md section 35 for the current graphics checkpoint.

## Phase 0 - Project foundation (complete)

Goals: an independent, documented workspace with a clear architecture.

Deliverables:

- [x] Standalone Cargo workspace, separate from any IDE repository.
- [x] Modular crates: `remu-core`, `remu-whpx`, `remu-cli`.
- [x] Public API boundaries and hypervisor abstraction.
- [x] Host CPU detection module.
- [x] Coding standards (`CONTRIBUTING.md`), testing strategy.
- [x] Architecture documentation and this roadmap.
- [x] Integration strategy for third-party IDEs (`INTEGRATION.md`).
- [x] Dependency evaluation (`DEPENDENCIES.md`) and notices.

Exit criteria: `cargo check`/`test` succeed without any IDE dependency;
documentation reviewed for accuracy; no placeholder crates.

## Phase 1 - Virtualization foundation (complete)

Goals: prove real hardware virtualization end to end on WHPX.

Deliverables:

- [x] Host CPU capability detection (CPUID, hypervisor-aware).
- [x] WHPX availability detection (`WHvGetCapability`).
- [x] Hypervisor partition creation (`WHvCreatePartition`/`WHvSetupPartition`).
- [x] Guest physical memory allocation (`VirtualAlloc`) and mapping/unmapping
      (`WHvMapGpaRange`/`WHvUnmapGpaRange`).
- [x] Virtual CPU creation and register configuration
      (`WHvCreateVirtualProcessor`, `WHvSetVirtualProcessorRegisters`).
- [x] Guest instruction execution (`WHvRunVirtualProcessor`) in 64-bit long mode.
- [x] VM exit handling (I/O port, memory access, CPUID, MSR, exception, halt,
      unsupported feature, cancellation, unknown).
- [x] Safe shutdown and resource cleanup with explicit tests.
- [x] Structured error reporting.
- [x] Standalone diagnostic CLI (`remu info`, `remu check`, `remu smoke`).
- [x] Real smoke test executing a minimal guest sequence and verifying results
      in memory, including an on-demand page mapping and register write-back.

Exit criteria: all of the above verified on real WHPX hardware (see
`EMULATOR_PROGRESS.md`); unsupported hosts produce meaningful errors.

## Phase 2 - Linux/Android boot foundation (complete)

Goals: load and start an Android system image on the virtual platform.

- [x] Linux x86-64 boot protocol (bzImage parsing, 32-bit entry, boot params, e820).
- [x] Initramfs loading and a real Linux userspace boot to a deterministic marker.
- [x] Virtual serial console (16550) and the legacy platform chips (PIC, PIT, CMOS).
- [x] Validated Android boot image v0-v4 and vendor_boot parsing.
- [x] Boot runtime with timeout, structured events and diagnostics.
- [x] Phase 2.2: ACPI PM timer and minimal ACPI tables give Linux a
      jitter-immune TSC calibration reference. 100/100 idle and 100/100 loaded
      cold boots measured without priority hints or retries.
- [ ] Legacy PIC interrupt delivery for device IRQs.
- [x] Android kernel boot on this platform (own kernel built from the SDK
      ranchu config, adapted to virtio-mmio; real Android 17 image boots).
- [x] Android kernel boots on this platform (own kernel built from the SDK
      ranchu config, adapted to virtio-mmio; real Android images boot).
- [x] Android bring-up through first-stage mount, second-stage init, APEX
      bootstrap, dm-default-key metadata encryption and persistent userdata.
- [x] Android framework bring-up is tracked as part of Phase 4 below.

Exit criteria: a documented Android image boots to early userspace with a
captured serial log; failures produce structured diagnostics.

Status note: the Linux userspace boot is verified and reliable (100/100 idle
and loaded cold boots). The Android boot foundation is complete: real AOSP and
Android 17 SDK x86-64 images reach first-stage mount, second-stage init, the
APEX bootstrap, encrypted `/data` and persistent userdata on REMU's own kernel.
The remaining framework blocker is tracked in Phase 4; see
`EMULATOR_PROGRESS.md`.

## Phase 3 - Core devices and virtio (complete)

- [x] 8259A PIC pair and 8254 PIT device models.
- [x] 16550 UART with interrupt-driven TX/RX support (host side).
- [x] Interrupt controller: x86 APIC/IOAPIC model (legacy PIC delivery still
      not wired into the guest; the I/O APIC path is).
- [x] Virtio MMIO transport (modern, version 2) with the split virtqueue.
- [x] Virtio-block backed by a raw disk image, verified in a real guest
      (mount ext4, read, write, persistence, read-only rejection).
- [x] Android disk parsing: sparse images, GPT and `super` (liblp) metadata.
- [x] Device tree / ACPI tables for the guest (RSDP/RSDT/XSDT/FADT/FACS/DSDT/MADT).

Virtio-console and virtio-vsock for ADB are tracked in Phase 5; snapshot-safe
device state interfaces are tracked in Phase 8.

Exit criteria: core devices, virtio-mmio transport, virtio-blk and Android disk
parsing work and are verified by tests and real guest execution. Block I/O works.

## Phase 4 - Android boot (complete)

Goals: boot a real Android system image to `sys.boot_completed=1` on REMU's own
kernel, with verified Android graphics, persistent encrypted userdata and
multi-minute stability.

- [x] Android kernel boots on REMU's platform; first-stage mount, second-stage
      init and APEX bootstrap work with AOSP API 34, Android 17 SDK and
      Cuttlefish Android 17 (`17174557`).
- [x] Metadata-encrypted `/data` mounts with the GPL-2.0 `dm-default-key` driver
      and persists across independent VM sessions.
- [x] Multiport `virtio-console` (`/dev/hvc0..hvc19`), Cuttlefish sensors
      control protocol, `DMABUF_HEAPS_SYSTEM`, `DRM_RENDER_ALLOW` on dumb
      ioctls, and 8-format `virtio_gpu` 2D KMS plane support.
- [x] Framework boot: `zygote64`, `system_server`, `surfaceflinger`,
      `com.android.systemui`, `com.android.launcher3`, and
      `com.android.settings` stay up cleanly under SELinux `Enforcing` and reach
      `sys.boot_completed=1` with live host framebuffer output (`boot37`,
      `boot38`, `boot31` 320 s stability, `rel-01..10`).
- [ ] Android graphics integration (see the graphics bring-forward below).

Exit criteria: an Android image reaches `sys.boot_completed=1` with a captured
serial log, and the Android UI renders and responds to injected input.

### Graphics brought forward from Phase 6

Essential 2D virtio-gpu graphics functionality originally scheduled for Phase 6
was brought forward into Phase 4 to unblock and verify the guest display path.
Linux 2D graphics is verified, but Android EGL/GLES/gralloc is not implemented.

- [x] Architecture: virtio-gpu 2D command protocol with a `HostDisplay` backend
      boundary; an independent virtual panel, scanout state and headless
      `FramebufferDisplay` backend; `RecordingDisplay` retained for lightweight
      command diagnostics (`remu-gpu`).
- [x] Protocol and robustness: corrected GET_DISPLAY_INFO (408 bytes),
      SET_SCANOUT and TRANSFER_TO_HOST_2D layouts; aggregate graphics budget
      (256 MiB default) with checked accounting, resource destruction and reset;
      malformed guest requests return protocol errors instead of terminating the VM.
- [x] virtio-mmio transport for the GPU device, platform wiring and
      `remu boot --gpu` (control and cursor queues, config space, reset).
- [x] Linux guest proof: real Linux 6.12 guest initializes DRM/fbdev, shows a
      connected 1024x768 panel, sets the mode, transfers and flushes the
      framebuffer twice, and the host verifies exact pixels in the automated
      `linux_gpu_boot_renders_guest_pattern` integration test.
- [x] Virtio-GPU 2D correctness and direct DRM/KMS atomic proof: fixed
      `TRANSFER_TO_HOST_2D` resource-stride handling, explicit 8-format
      validation and channel conversion (forcing alpha `0xFF` for `X` formats),
      scanout-isolated `RESOURCE_FLUSH` with intersection/offset mapping,
      clamped display source stride, sub-dword config-space access, and
      reusable scratch buffers; verified with real Linux 6.12 DRM/KMS atomic
      modesetting, multi-buffer flip, `FB_DAMAGE_CLIPS` partial damage,
      offscreen isolation, and exact host pixels in
      `linux_drm_kms_atomic_renders_multi_buffer_and_partial_damage`.
- [x] Shared Android platform prerequisites (Phase 4F.1): Linux/Android
      `bootconfig` trailer support (`remu-boot::bootconfig`, CLI
      `--bootconfig`/`--bootprop`, verified with real Android 6.12 kernel
      `/proc/bootconfig`), generalized multi-fragment ramdisk/fstab assembly
      (`guest/android/tools/assemble_ramdisk.py`), and split low/high guest RAM
      layout around `[0xD000_0000, 0x1_0000_0000)` verified at 4 GiB in a real
      Linux guest (`linux_guest_discovers_and_uses_ram_above_4gib`).
- [ ] Guest-specific Android platform prerequisites (guest image choice,
      `CONFIG_DRM_VIRTIO_GPU`/`CONFIG_DRM_VIRTIO_GPU_KMS`, optional
      PCI/`hvc*`/vsock/multi-vCPU per `GRAPHICS_ARCHITECTURE.md` section 14).
- [ ] 3D backend (virgl/gfxstream via `rutabaga_gfx`) with a Windows evaluation.
- [ ] External framebuffer access API (shared memory, pixel formats); the current
      host backend is headless.
- [ ] Android virtio-gpu kernel config, compatible Android graphics HALs,
      EGL/GLES/gralloc and Windows-compatible 3D backend selection.
- [ ] Android SurfaceFlinger bring-up with a real EGL/GLES implementation.
- [x] Phase 5C native input. Win32 mouse gestures drive the direct
      touchscreen, and PC scan codes drive a separate virtio keyboard.
      Android 17 unlock, launcher, Settings, scrolling, typing, resize and
      close evidence is in `EMULATOR_PROGRESS.md` section 22.
- [x] GPU acceleration evaluation: `rutabaga_gfx`, `gfxstream`, host Vulkan/GL — Phase 10E.1A verified and documented (recommended upstream Apache-2.0 gfxstream host backend with the already-shipped Cuttlefish gfxstream guest; `rutabaga_gfx` evaluated as a frontend-only deferral; virglrenderer/Venus rejected for lack of verified Windows support and guest drivers; ANGLE/wgpu evaluated as host-translation/presentation-only, not guest acceleration; Android SDK `libgfxstream_backend.dll` prohibited by dependency policy). See `GPU_ACCELERATION_HANDOFF.md`.
- [x] Phase 10E.2C.4 experimental ASG ring validation (`ShadowRing`,
      `RingConfig`, `HostState`), bounded concurrent multi-fence timelines
      (`global`, `ring 0`, `ring 1`, context-scoped cancellation), verified on
      2 fresh NVIDIA RTX 5070 Ti workers (`529 passed, 0 failed, 10 ignored`
      in both default and `gfxstream` builds). Production Android remains on
      `software-2d`.
- [~] Phase 10E.2D opt-in Android hardware trial (`vulkan.ranchu.so` encoder
      over ASG, async VM fence wakeup/IRQ, `SET_SCANOUT_BLOB`, pixel proof) —
      **10E.2D.1–D.2 live negotiation verified** (`--gpu-backend gfxstream`
      booted Android 17 with `+virgl +resource_blob +host_visible`, 3 capsets,
      NVIDIA RTX 5070 Ti); **10E.2D.3 progress**: `0x204`, multi-context
      `0x202`, `0x205`, and safe zero-fill `0x206` now pass live across 5
      contexts; `ranchu`/`emulation` trial confirmed `+context_init` &
      `0xd8000000 +0x4000000`; keeping `egl=angle` + `vulkan=ranchu` +
      `gltransport=virtio-gpu-asg` eliminated `virtio-gpu-pipe` and verified
      live `CREATE_BLOB` (`1060864 B -> 0x1100`). **Live `MAP_BLOB` &
      SurfaceFlinger on physical NVIDIA RTX 5070 Ti verified** (`OpenGL ES
      3.2`, `Vulkan 1.4.357`, `33,061+` ASG bytes consumed, `err=0`).
      **Windowed RTX 5070 Ti boot verified** (`6,579` live ASG requests,
      `errors=0`, `LiveWhpxAperture` test added). Next (`10E.2D.4B`):
      `SET_SCANOUT_BLOB` (`0x20a`) / `0xa003` presentation onto native window.

## Phase 5 - Audio and networking (networking complete in Phase 7; audio planned)

- [ ] Audio backend (`cpal` evaluation) with bounded buffers.
- [x] Virtio-net with user-mode IPv4 NAT, DHCP, gateway/DNS, UDP, TCP, HTTP and
  HTTPS. Delivered as Phase 7; see below and `EMULATOR_PROGRESS.md` section 24.
- [x] Local ADB uses the scoped Phase 6 vsock bridge, independent of networking.

Exit criteria: audio playback works; network is available to the guest (met in
Phase 7); ADB works independently.

## Phase 6 - Lifecycle, app management and ADB (complete)

- [x] 6A. Authenticated standalone platform-tools over a restricted local
  vsock stream. Reconnect and scoped disconnect verified.
- [x] 6B. Install, launch, update, native input, persistence, logcat,
  screenshots, stop, uninstall and failure reporting exercised.
- [x] 6C. CLI and Rust integration verified end to end. Managed `Session::start`,
  `wait_ready` and cooperative headless shutdown passed through the example.
- [x] Repeated connected/disconnected measurements after the Windows socket
  interest fix: connected idle `remu-adb` worker used 0.00% CPU in 5 s samples;
  transfer, reconnect, screenshot and cleanup passed. See
  `EMULATOR_PROGRESS.md` section 23 for measured results.

See `EMULATOR_PROGRESS.md` section 23. Earlier proposals for concurrent
instances, pause/resume and structured IPC remain outside this milestone.

## Phase 7 - Virtual networking and internet connectivity (complete)

- [x] 7A. Modern virtio-net on virtio-mmio: feature negotiation, MAC, status,
  RX/TX queues, interrupts, reset/shutdown, bounded queues, malformed handling
  and link-state reporting. Kernel rebuilt with `CONFIG_VIRTIO_NET=y`.
- [x] 7B. Windows user-mode IPv4 networking in `remu-net`: DHCP, gateway,
  ARP, DNS forwarding, UDP NAT, gateway ICMP echo, outbound TCP bridged to host
  sockets with `mio` and `smoltcp`. No driver, administrator right, firewall
  change or external VM runtime.
- [x] 7C. Real Android 17 verification: `eth2` DHCP `10.0.2.15/24`, route/DNS
  `10.0.2.2`, ConnectivityManager `VALIDATED`, DNS, HTTP/HTTPS, concurrent
  connections, reconnect, 1 MiB SHA-verified transfers, WebView online content,
  windowed touch/keyboard/input, persistence and clean resource release.
- [x] 7D. Rust networking API and CLI flags: enable/disable, settings, status,
  explicit host-loopback access, safe defaults, offline launch, ADB independent.
- Deferred: IPv6 service, external ICMP echo, host-to-guest port forwarding,
  inbound guest exposure. See `EMULATOR_PROGRESS.md` section 24.

Exit criteria met: real Android applications communicate with internet servers
through the virtual network while SELinux, AVB, encrypted userdata and ADB
authentication remain enforced. Evidence is recorded in
`EMULATOR_PROGRESS.md` section 24 and `AI_HANDOFF.md`.

## Phase 7B - Public API and IPC (planned follow-up)

- Freeze the public Rust library API for 0.x.
- Versioned JSON IPC protocol (see `INTEGRATION.md`).
- Headless service mode and external display/input access.
- Backward-compatibility policy and protocol versioning.

Exit criteria: an external IDE adapter can drive a headless emulator through
the IPC protocol without linking Rust internals.

## Phase 8 - Snapshots and state (planned)

- Save/restore guest RAM, vCPU state and device state.
- Fast boot from a snapshot.
- Snapshot compatibility/versioning rules.

Exit criteria: snapshot round-trip reproduces a running Android session.

## Phase 9 - Performance and footprint (planned)

- Memory footprint reduction (lazy allocation, ballooning where possible).
- Startup time optimization.
- vCPU threading and exit batching.
- Benchmarks with reproducible methodology (no fabricated numbers).

Exit criteria: documented benchmarks against the baseline, with measured
startup time, RAM and CPU usage.

## Phase 10D - Audio, Battery, GPS, Sensors & Camera (complete; host-webcam frame injection blocked)

- [x] `virtio-snd` device, Windows `waveOut`/`waveIn` backend, real-time pacing, and `CONFIG_SND_VIRTIO=y` kernel.
- [x] SELinux `memfd_class` backport (`POLICYDB_CAP_MEMFD_CLASS=13`) and duplex `pcmC0D0p`/`pcmC0D0c` enabling stock Android 17 `AudioTrack` playback and `AudioRecord` capture.
- [x] Framework-level Battery simulation (`dumpsys battery`), GPS mock location + CSV/GPX route playback with AppOps cleanup.
- [x] Cuttlefish motion sensors on `/dev/hvc18` (control) + `/dev/hvc19` (data): 11 sensors registered, subscription-driven `poll_rx()` delivering per-line `RawMessage` events (`ACCEL count=38`, `GYRO count=12`, `MAG count=12`) with zero wakeups when unsubscribed.
- [x] Synthetic camera: stock `com.google.emulated.camera.provider.hal.apex` verified live via Camera2 (`CAM_DENIED`, Back `id=0` `8985 B` JPEG `soi=true`, Front `id=1` `8976 B` JPEG `soi=true`; panel live run camera 0 `9252 B` / camera 1 `8926 B`, both `CAM_CLOSED`).
- [x] Optional opt-in host webcam enumeration and **local-only preview**. Implemented in `remu-control::webcam` (Windows Media Foundation, disabled by default, no recording/transmission, device released on Stop/opt-in clear/panel close/shutdown) and live-verified in the native panel (`ASUS FHD webcam`, `640x480 @ 15 fps`). Verification: `target/p10d2/verify_panel_live.py` (113 PASS), `EMULATOR_PROGRESS.md` section 33e.
- [ ] Host webcam frames injected live into Android. **Blocked**: the stock Google Emulated Camera Provider HAL (`com.google.emulated.camera.provider.hal.apex`) synthesizes frames in-guest with no host-shared camera transport (`/dev/video*` or equivalent); a virtio-camera/v4l2 guest path or protected HAL APEX replacement is required. Synthetic guest Camera2 remains the Android camera; the panel documents this blocker and labels host preview as local-only.
- [x] Compact native Win32 device-settings panel. Implemented in `crates/remu-control` (GUI-independent public API) and `crates/remu-window/src/panel.rs` (native `RemuControlPanelClass`, toolbar `Settings`, one bounded single-flight worker, 250 ms timer/5 s battery refresh). Verified 25 Dec 2026: native panel regression test passes; live `verify_panel_live.py` **113 PASS / 0 FAIL** (toolbar open, header/profile/status, battery auto-query/apply/refresh/reset, GPS apply/clear, CSV route 3/3, sensors/orientation, audio/mute/mic opt-in, webcam opt-in/enumerate/local preview/release/synthetic, component launch, APK install/list/launch, uninstall No/Yes modal, live SensorManager callbacks after panel apply, Camera2 permission/synthetic back+front still with closure, file upload/download checksum, Android screenshot, resize/reflow, responsiveness during ADB job, route stop on panel close, reopen new HWND, clean shutdown); 15-minute mixed-workload soak PASS with 60 s settled idle benchmark; workspace gates **480 passed, 0 failed, 10 ignored**, clippy clean, release `remu.exe` `1,610,240 B` SHA-256 `89BB787E05B8865FEAB586209726056EA010DB299BE71C2108102E787A9AC54E`. See `EMULATOR_PROGRESS.md` section 33e and `AI_HANDOFF.md`.

## Phase 10 - Cross-platform and ARM64 (planned)

(Cross-platform work beyond the original Phase 0-9 sequence; it does not change
the numbering of Phases 0-9.)

- Linux/KVM backend implementing the same traits.
- macOS/Hypervisor.framework backend.
- ARM64 hosts and guests (separate guest architecture, no initial translation).
- CI matrix for all supported hosts.

Exit criteria: the smoke test and Android boot work on each supported platform,
or the platform is documented as unsupported with a reason.

## Non-goals

- x86-on-ARM or ARM-on-x86 binary translation in the initial phases.
- Reusing Google's emulator or QEMU binaries.
- Shipping a GUI in the engine crates.
- Depending on a specific IDE.

## How to update this roadmap

Move a deliverable to `[x]` only when the code path exists and a test proves the
user-visible behaviour. Record the verification command and date in
`EMULATOR_PROGRESS.md` at the same time.

## Phase 10E - GPU acceleration (planned)

### Phase 10E.1A - GPU acceleration preparation (25 December 2026, COMPLETE)

Host/guest graphics inspection, verified backend comparison, performance
baseline, minimal backend-separation/capability-reporting infrastructure, and
the self-contained Codex handoff `GPU_ACCELERATION_HANDOFF.md`. Stopping before
a full accelerated renderer; the default stays `software-2d` and no guest
GLES/Vulkan capability is advertised.

- Host: NVIDIA GeForce RTX 5070 Ti Laptop GPU (`10de:2f58`, Vulkan 1.4.357,
  D3D12 FL 12_2, 11,944 MB VRAM) + AMD Radeon 890M (`1002:150e`, Vulkan 1.3.302,
  D3D12 FL 12_2); no host EGL/GLES/GL vendor ICD DLLs; Vulkan loader 1.4.357
  with external memory/semaphore extensions; Android SDK Emulator 37.2.13
  `libgfxstream_backend.dll` observed only (prohibited dependency); cargo cache
  has `wgpu`/`glow`, no `rutabaga_gfx`/`gfxstream`/`virglrenderer`/`ash`.
- Guest: Android 17 Cuttlefish 17174557, kernel 6.12.123; software stack
  `minigbm`+`ANGLE`+`SwiftShader`+`Pastel`+`drm_hwcomposer`; unused gfxstream
  guest userspace already present (`vulkan.ranchu.so`,
  `libEGL_emulation`/`libGLESv2_emulation`, `VirtioGpuPipeStream`); no
  `/vendor/etc/vulkan`/ICD JSONs; virtio-gpu 2D-only (no VIRGL/capsets/SHM;
  `GETPARAM` all 3D/capset params 0).
- Verified backend comparison separating host presentation from guest
  GLES/Vulkan acceleration; recommended upstream Apache-2.0 gfxstream host
  backend built from source with the existing Cuttlefish gfxstream guest.
- Baseline across 4 profiles: host 2D pipeline work is small vs WHPX guest
  execution; guest software rendering is the bottleneck; DPI pass-through
  caveat (`remu start --display` does not pass `androidboot.lcd_density`) documented.
- Code: backend selection + capability reporting + telemetry in `remu-gpu`,
  `remu-virtio`, `remu-machine`, `remu-cli`; all std-only; no new crates;
  unimplemented backends rejected explicitly.
- Gates: `cargo fmt --all -- --check` exit 0; `cargo clippy ... -D warnings`
  exit 0; `cargo test --locked --offline --workspace` 485 passed/0 failed/10
  ignored; `cargo build --release --offline` exit 0; `remu info` verified.
- Logs: `target/p10e/gate-*.log`; evidence: `target/p10e/`.

### Original 10E.2 target (in progress)

- Phase 10E.2: implement upstream gfxstream host renderer + virtio-gpu
  3D/blob/capset transport + virtio-mmio SHM window; opt-in gfxstream guest
  properties (`egl=emulation`, `vulkan=ranchu`); live physical-GPU acceptance
  per `GPU_ACCELERATION_HANDOFF.md` section 15 (renderer identity, guest
  renderer identity, debugfs/GETPARAM truth, GPU engine counters, pixel checks,
  regression of the software-2d path).

### Historical 10E.2C.3 diagnostic

The worker now verifies WHPX blob visibility, revocation and the first
ASG type-1 write. Deferred fences cover two serial context timelines.
Continue with 10E.2C.4 in the order in GPU_ACCELERATION_HANDOFF.md
section 21.5. Establish VM ownership and decoder isolation, then event
delivery, driver negotiation, the required imports and scanout.
Keep production software-only until guest security and rendering checks pass.

### 10E.2E.2 correctness and performance checkpoint verified

Native image initialization, lifecycle tests, portable conversion,
framebuffer exchange, GLES pixel proof and touch with audio passed.
The 905.52 s accelerated workload and software persistence boot passed.
Keep software-2d as the default. Next measure and explain the remaining
ASG mappings, growing native thread count and inconsistent GPU memory
counters. Trace eight startup attachment errors before expanding support.
Then profile native readback with proven synchronization and damage.
See GPU_ACCELERATION_HANDOFF.md sections 34.7 and 34.8.

### 10E.2E.3 resource lifetime and long-session verification

Verified the 30-minute workload, 96 MiB sparse live aperture, valid
software GEM memberships, reset accounting, native interaction and
default fallback. See GPU_ACCELERATION_HANDOFF.md section 35 for
failed attempts, test gates and accounting limits.

Next measure system_server ASG retention with separate launch-only,
capture-only and idle intervals. Determine whether guest consumers
can retire rings safely. Track largest free span and remaining ID
budgets alongside peak bytes. Reconcile process-local and adapter
measurements before setting a GPU memory target. Retain software
as default, the pinned renderer process and existing safety checks.
Guest Thread HAL remains a separate issue.

## 2026-12-26 | Phase 10E.3A multi-vCPU preparation (design only)

[Design checkpoint](MULTI_VCPU_HANDOFF.md) complete. Pending work covers 10E.3B WHPX workers and safe shutdown, 10E.3C SMP boot, ACPI and interrupt routing, 10E.3D live Android validation and 10E.3E matched 1/2/4-vCPU resource and performance measurements. Retain the one-vCPU default pending evidence. The subsequent graphics soak is recorded below.

## 27 December 2026 | 10E.2E.5G.2 verified

**10E.2E.5 complete.** The 660 s accelerated gate passed 29 cycles (669.08 s including final checks). All 15 workload GLES captures matched exactly, ten Settings captures were nonblank and both native window color checks passed. Zero context rejections, invalid readbacks or framework restarts. Contexts started at 13, peaked at 16/22 and ended at 13 before reset. Active ASG rings rose 20 to 45 and process private commit grew 107.38 MiB. Long-session growth remains a limitation. Reset cleared tracked GPU resources. Synced shutdown, encrypted software persistence, disk release and process/port cleanup passed. See [graphics handoff](GPU_ACCELERATION_HANDOFF.md) §40.

The graphics gate for [10E.3B](MULTI_VCPU_HANDOFF.md) is closed. Begin the WHPX foundation in the next implementation session. Keep one vCPU and software rendering as defaults.

## 27 December 2026 | Phase 10E.3B complete

- [x] WHPX foundation for 1/2/4 VPs. Concurrent synthetic rendezvous, cancellation, scoped memory exclusion, rollback and one-CPU Android regressions passed.

## Phase 10E.3C | 27 December 2026

- [x] [Experimental SMP boot foundation](MULTI_VCPU_HANDOFF.md). Native xAPIC startup, MADT, IRQs and coordinated WHPX runs. Two and four CPUs booted Android and ran pinned workloads. One-VP software and accelerated regressions passed.
- [x] Subsequent [3D.3 and 3E qualification](SMP_PERFORMANCE_REPORT.md) supersedes this early experimental status. Software and accelerated SMP passed, including extended accelerated workloads and the matched comparison. Keep one VP and software graphics as defaults.

## 27 December 2026 | Memory reclamation

- [x] [10E.4A feasibility and safety design](MEMORY_OPTIMIZATION_HANDOFF.md). WHPX subrange release and restoration demonstrated in isolation. No live Android savings claimed.
- [x] 10E.4B isolated WHPX backing control, joined 1/2/4 VP barriers, checked host access, recovery and measured release through 48 MiB. See [memory evidence](MEMORY_OPTIMIZATION_HANDOFF.md).
- [ ] Before live reclaim, prove persistent VP quiescence, shared DMA leases, retained buffer pins and reset safety. The diagnostic excludes devices.
- [x] 10E.4C.1 [isolated virtio-balloon protocol](MEMORY_OPTIMIZATION_HANDOFF.md), mock backend and guest inventory. Packaged 6.18.32 module does not match the running 6.12.123 kernel.
- [ ] 10E.4C.2 establish live memory protections, persistent VP barriers and DMA lifetime safety. Validate deflate and teardown ordering in isolation. Require trusted driver delivery and transport validation before opt-in Android exposure.
- [ ] 10E.4D pressure-aware policy and recovery.
- [ ] 10E.4E Android reliability, security and measured physical release under matched load.
- [ ] 10E.4F tune and compare profiles. Preserve the one-VP 2048 MiB software default pending evidence.
