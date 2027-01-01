# remu

A native Android emulator written in Rust, built directly on hardware-assisted
virtualization. `remu` is an independent Thrytes project: it does not use
Google's `emulator.exe` or QEMU, and it has
no dependency on any IDE.

## Android graphics checkpoint 10E.2E.5

The default `cargo build --release --locked` keeps software-2d independent
of gfxstream. Windows x64 users with a trusted Cuttlefish image can opt
into the experimental Vulkan path with the separately built pinned DLL.
See [the graphics handoff](GPU_ACCELERATION_HANDOFF.md) sections 38–40 for
measurements, reproducibility and known limits. Use a fresh process for
each session. The native renderer increases memory use and attack surface.

```powershell
cargo build --locked --release --features gfxstream
$dll = (Resolve-Path target/p10e2/build_clang/Release/gfxstream_backend.dll).Path
& target/release/remu.exe start --gpu-backend gfxstream --gfxstream-dll $dll
```

Live resources are cleared before use. Full-panel presentation uses
portable packed conversion and exchanges reusable buffers. An optional
[small GLES fixture](scripts/gles-probe/Probe.java) validates guest
readback and native touch delivery. Acceleration remains opt-in.

## Historical Phase 10D.2 checkpoint

Historical checkpoint in [AI_HANDOFF.md](AI_HANDOFF.md),
[EMULATOR_PROGRESS.md](EMULATOR_PROGRESS.md) section 33e, and
[INTEGRATION.md](INTEGRATION.md#phase-10d2---device-control-api-and-native-settings-panel-2026-12-25-complete).
The windowed `remu start` toolbar now has a **Settings** button that opens a
native Win32 device-controls panel: battery simulation (with 5 s live refresh),
GPS mock location + CSV/GPX route playback, live motion sensors and orientation
presets, audio volume/mute and microphone opt-in, host webcam opt-in/local
preview, APK install/list/launch/uninstall with confirmation, explicit
component launch, file upload/download, and Android screenshot. Device behavior
is exposed as a GUI-independent public API in `crates/remu-control`.

**Webcam status (honest):** opt-in Windows Media Foundation host webcam
enumeration and local-only preview are implemented and verified live; the host
camera is released on Stop/opt-in clear/panel close. Injecting host webcam
frames into Android is **not implemented**: the stock Google Emulated Camera
Provider HAL synthesizes frames in-guest with no host-shared camera transport,
so a virtio-camera/v4l2 guest path or protected HAL APEX replacement is still
required. Synthetic guest Camera2 remains the Android camera.

Verified on 25 December 2026 with `480 passed, 0 failed, 10 ignored`, clean
`cargo fmt --check` and `cargo clippy --workspace --all-targets --offline -- -D
warnings`, live panel verification **113 PASS / 0 FAIL**, and a 15-minute
mixed-workload soak **PASS** (60 s settled idle CPU 9.755% of one core / 0.406%
of 24-logical-CPU capacity, working set ~2.03 GiB). Release artifact
`target/release/remu.exe` is `1,610,240 B`, SHA-256
`89BB787E05B8865FEAB586209726056EA010DB299BE71C2108102E787A9AC54E`.

```powershell
cargo build --release --offline
# Only if the prepared ramdisk-adb.cpio is absent
python guest/android/tools/secure_adb.py
# Windowed Android 17 session; click toolbar "Settings" to open the panel
target\release\remu.exe start --timeout 900 --audio-volume 60
# Headless:
target\release\remu.exe start --headless --control-stdin --timeout 180
# Disable networking:
target\release\remu.exe start --no-net --timeout 600
# Opt in to host loopback for a local development server:
target\release\remu.exe start --net-host-loopback --timeout 600
# Repeated live verification / soak scripts (outputs under target\p10d2\):
python -u target\p10d2\verify_panel_live.py
python -u target\p10d2\soak_15min.py
```

Previous Phase 9 checkpoint: `remu start` defaults to a **720×1600 @ 320 DPI
portrait phone** (`--display lightweight|balanced|high-res|landscape`,
`--display-size WxH`, `--display-dpi N`) with a DPI-aware Win32 window, slim
`Back | Home | Power | Rotate | Shot` control bar, portable path resolution
(`REMU_HOME`, `REMU_DATA_DIR`, exe-relative bundle), `remu reset-userdata
--yes`, `scripts/Start-REMU.bat`, and `scripts/package-release.ps1` (see
`EMULATOR_PROGRESS.md` section 28 and `RELEASE_NOTES.md`).

Generic `remu boot` has networking off by default; add `--net` to enable it.
`--net-host-loopback` maps guest connections to gateway `10.0.2.2:port` to host
`127.0.0.1:port` and is off by default. `--net-dns LIST` sets upstream DNS.
In another terminal run `target\release\remu.exe app wait`. Verify the key
fingerprint in the guest. Scope tools to `adb -s 127.0.0.1:15555`. See
[networking commands](INTEGRATION.md#9a-virtual-networking) and
[developer commands](INTEGRATION.md#9-adb-connectivity-and-app-management).
Close the window or send the control byte to stop. Run one VM per writable disk
set.

Limitations: IPv6 is not implemented beyond kernel link-local addresses;
external ICMP ping is not forwarded (gateway echo works); inbound guest
ports and host-to-guest port forwarding are not exposed by default and port
forwarding is deferred. Host loopback access needs the explicit option.

## Running the local Android 17 image without ADB

With the prepared Cuttlefish files and input-enabled kernel described in
[the progress log](EMULATOR_PROGRESS.md#22-phase-5c-native-android-input-2026-12-24),
run from the workspace root. Omit `-Window` for headless operation. Use
distinct log names and run one instance at a time with the writable images.

```powershell
cargo build --release --offline
powershell -ExecutionPolicy Bypass -File guest\android\images\cuttlefish-17174557\work\boot-cutf.ps1 -LogName interactive.log -Timeout 300 -UseAux -Window
```

Close the window to release the VM. The timeout is a host runtime limit.

## Status

**Phase 0, Phase 1 (virtualization foundation), Phase 2 (Linux boot
foundation), Phase 3 (storage and virtio), Phase 4 (Android boot), Phase
5A–5C (native window and input), Phase 6 (ADB and developer lifecycle), Phase 7
(virtual networking and internet connectivity), and the Phase 10D/10D.2 audio,
battery, GPS, sensor, camera and device-settings work are complete. Android 17
Cuttlefish (`17174557`) boots on `remu`'s own kernel to
`sys.boot_completed=1` under SELinux `Enforcing`, renders live full-color UI
frames through `remu-gpu` / `remu-virtio::gpu` into either headless output or
the DPI-aware Win32 window (`remu-window`, with native toolbar, virtual
touch/keyboard input and the `Settings` device panel), launches Settings,
persists `dm-default-key` + `fscrypt` encrypted userdata across independent VM
sessions, reaches the internet through virtio-net user-mode IPv4 networking,
plays and captures audio, and passed a 15-minute mixed-workload soak with 0
errors. See [EMULATOR_PROGRESS.md](EMULATOR_PROGRESS.md) sections 20–24 and
33e.**

What works today:

- Host CPU capability detection (CPUID) and honest reporting under a running
  hypervisor.
- Windows Hypervisor Platform (WHPX) availability detection.
- Real hypervisor partition creation, guest physical memory mapping and
  unmapping, virtual CPU creation, register configuration and guest instruction
  execution.
- VM exit handling for I/O ports, guest memory faults, `cpuid`, MSRs,
  exceptions, halt and the other WHPX exit reasons.
- Deterministic shutdown and resource cleanup.
- A virtual x86-64 platform: 16550 UART, 8259A PIC pair, 8254 PIT, CMOS RTC,
  ACPI PM timer, I/O APIC and legacy port devices.
- The x86-64 Linux boot protocol: bzImage parsing, boot parameters, e820,
  initramfs loading and 32-bit protected-mode entry.
- Validated Android boot/vendor_boot image parsing (header versions 0-4).
- A boot runtime with a bounded watchdog, serial console capture, boot timeout
  and structured events.
- Virtio storage: a modern virtio-mmio transport, a split virtqueue and a
  virtio-blk device over raw disk images (`--disk <path>[:ro]`), with
  interrupt delivery through the I/O APIC.
- Android disk parsing: sparse images, GPT and `super` (liblp) metadata.
- Graphics: virtio-gpu 2D device (`remu-gpu` over `remu-virtio::gpu`) with a
  connected 1024x768 virtual panel, separate scanout state, strict resource
  format validation/conversion (all 8 `enum virtio_gpu_formats` 32-bit formats),
  scanout-isolated `RESOURCE_FLUSH`, resource-stride `TRANSFER_TO_HOST_2D`, and a
  headless framebuffer backend (`--dump-fb <path.ppm>`). Verified on both Linux
  6.12 (fbdev + direct DRM/KMS atomic multi-buffer) and Android 17 Cuttlefish
  (guest `minigbm` + `ANGLE` + `SwiftShader` + `drm_hwcomposer`).
- Multiport `virtio-console` (`--console-ports <N>`, disabled by default) with
  bounded TX/RX/control queues and Cuttlefish sensors control protocol support.
- Standalone native Win32 window (`remu-window`, opt-in `--window`) with
  event-driven `GetMessageW` rendering, coalesced notifications, zero-copy
  32-bit `BI_RGB` `StretchDIBits`, aspect-ratio-preserving resize, and graceful
  VM shutdown on close.
- A standalone diagnostic CLI: `remu info`, `remu check`, `remu smoke`,
  `remu boot`.
- Native input through two virtio-input devices. Drag up to unlock the
  swipe-only guest, click to tap, and drag lists to scroll. Type with the
  focused PC keyboard. Esc sends Back, F1 sends Home and F12 sends Power.
  The guest selects the keyboard layout. Only one contact is driven.
- Virtio-net with a lightweight user-mode IPv4 backend: DHCP, gateway/DNS
  `10.0.2.2`, ARP, DNS forwarding, UDP NAT, gateway ICMP echo, and outbound TCP
  over IPv4 with HTTP/HTTPS. One event-driven `remu-net` worker uses `smoltcp`
  and `mio`; default policy blocks private/loopback destinations and inbound
  exposure. `--net-host-loopback` explicitly enables host loopback access.
  Android 17 reports `VALIDATED`; HTTP, HTTPS, concurrent connections, reconnect,
  WebView online content and windowed networking were verified.
- Audio: `virtio-snd` with a Windows `waveOut`/`waveIn` backend and real-time
  pacing; stock Android 17 `AudioTrack` playback and `AudioRecord` capture are
  verified live, with microphone capture disabled until explicit panel opt-in.
- Device controls (`remu-control` public API + native Win32 `Settings` panel):
  battery simulation and live refresh, GPS mock location + CSV/GPX route
  playback with AppOps cleanup, live motion sensors and orientation presets,
  audio volume/mute/mic opt-in, opt-in host webcam local preview, APK
  install/list/launch/uninstall, explicit component launch, file upload/
  download and Android screenshot. Key controls run through one bounded
  single-flight worker so the UI stays responsive.
- Motion sensors & camera: 11 Cuttlefish sensors served on `/dev/hvc18`/`19`
  with subscription-driven periodic events visible in Android `SensorManager`;
  stock Google Emulated Camera Provider HAL verified live through Camera2
  (`CAM_DENIED`, synthetic back/front JPEG stills with clean release).
- Stability: 15-minute mixed-workload soak PASS (graphics/input, APK execution,
  network validation, audio playback, battery/GPS/sensors/route controls, files/
  screenshots, panel reopen, encrypted userdata, SELinux and authenticated ADB)
  with a settled idle benchmark (9.755% of one core, ~2.03 GiB working set).
- `480` passing automated tests, `0` failed, `10` ignored (including the
  opt-in live host-webcam test). Tests include real-WHPX integration tests, real
  Linux kernel boots, bootconfig delivery, 4 GiB high-memory verification, ext4
  disk tests, virtio-console and virtio-net tests, native input, window geometry
  and native panel tests, shutdown tests, network packet/backend/cleanup tests,
  audio/sensor/device-control tests, and Linux virtio-gpu fbdev and DRM/KMS
  atomic pixel verification tests.

Phase 2.2 made the boot reliable: the platform provides an ACPI PM timer
(port 0x608) with the minimal ACPI tables, which Linux uses as a jitter-immune
TSC calibration reference. Phase 3 added I/O APIC interrupt delivery and virtio
storage; see [EMULATOR_PROGRESS.md](EMULATOR_PROGRESS.md) for the measured boot
statistics.

See [EMULATOR_PROGRESS.md](EMULATOR_PROGRESS.md) for verified results and
[ROADMAP.md](ROADMAP.md) for what comes next.

## Requirements

- Windows 10 or Windows 11, x86-64 (initial platform).
- AMD or Intel CPU with virtualization extensions enabled in firmware.
- The **Windows Hypervisor Platform** optional feature enabled.
- A stable Rust toolchain with the MSVC target installed (developed with
  `rustc 1.99.1`).

`remu check` verifies the setup and prints remediation hints when something is
missing. The emulator never changes host settings itself.

## Quick start

```powershell
cargo build --release
cargo run -p remu-cli -- info     # host CPU + WHPX capabilities
cargo run -p remu-cli -- check    # is hardware-assisted virtualization ready?
cargo run -p remu-cli -- smoke    # real guest execution through WHPX
```

Booting a Linux kernel (after building the guest fixture described in
[guest/README.md](guest/README.md)):

```powershell
cargo run -p remu-cli -- boot --kernel guest/artifacts/bzImage --initrd guest/artifacts/initramfs.cpio.gz --cmdline "console=ttyS0 earlyprintk=serial,ttyS0,115200"
```

With a disk (the fixture's ext4 image; `:ro` opens it read-only):

```powershell
cargo run -p remu-cli -- boot --kernel guest/artifacts/bzImage --initrd guest/artifacts/initramfs.cpio.gz --disk guest/artifacts/disk.img --cmdline "console=ttyS0 earlyprintk=serial,ttyS0,115200 remu.test=write"
```

With the virtio-gpu fixture (Linux guest renders two 1024x768 pixel-pattern
passes and the host verifies the flushed pixels):

```powershell
cargo run -p remu-cli -- boot --gpu --kernel guest/artifacts/bzImage --initrd guest/artifacts/initramfs.cpio.gz --ram-mib 512 --cmdline "console=ttyS0 earlyprintk=serial,ttyS0,115200 remu.test=gpu"
```

`remu boot` streams the guest serial console and prints a structured summary,
including a `gpu` line with panel, scanout, flush, pixel and memory statistics.
Exit code 0 means the guest requested a clean exit through the test-exit port.

A successful smoke run looks like:

```text
WHPX virtualization smoke test
  Backend        whpx
  Guest          32 KiB guest RAM, 4 KiB dynamic page, x86-64 long mode

  exit 1  io out port 0x00e9 (byte) rax=0x1122334455668941 rip=0x1028 -> handled
  exit 2  memory write gpa 0x10000 -> mapped 0x10000 (+0x1000), retrying
  exit 3  halt -> stopped
  check    0x2000     ok       expected 88 77 66 55 44 33 22 11 actual 88 77 66 55 44 33 22 11
  check    0x2008     ok       expected bc 89 66 55 44 33 22 11 actual bc 89 66 55 44 33 22 11
  check    0x2010     ok       expected ef be ad de be ba fe ca actual ef be ad de be ba fe ca
  check    0x10000    ok       expected ce fa ed fe 00 00 00 00 actual ce fa ed fe 00 00 00 00
  cleanup virtual CPU deleted, guest memory unmapped, partition deleted

Result: PASS (3 exits, 4 checks, 2.32 ms)
```

The exact timing varies per machine; the exit and check lines are deterministic.

## Workspace

```text
rust-emulator/
├── Cargo.toml                 # workspace + shared dependency versions
├── Cargo.lock
├── LICENSE
├── crates/
│   ├── remu-core/             # platform-independent engine, public API, smoke test
│   ├── remu-devices/          # UART, PIC, PIT, RTC, ACPI PM, I/O APIC, legacy ports
│   ├── remu-storage/          # DiskImage, raw, sparse, GPT, super (liblp), SHA-256
│   ├── remu-virtio/           # split virtqueue, virtio-mmio transport, virtio-blk, virtio-gpu transport
│   ├── remu-gpu/              # virtio-gpu 2D protocol, panel/scanout, host framebuffer backend
│   ├── remu-boot/             # Linux bzImage/boot params/e820, Android boot images
│   ├── remu-machine/          # platform assembly, boot planner, run loop, MMU walker, ACPI
│   ├── remu-whpx/             # Windows Hypervisor Platform backend
│   ├── remu-window/           # standalone native Win32 framebuffer viewer
│   ├── remu-adb/             # standalone ADB client and session supervision
│   ├── remu-net/             # user-mode IPv4 NAT backend for virtio-net
│   ├── remu-control/         # GUI-independent device-control API + host webcam backend
│   └── remu-cli/              # standalone CLI (binary `remu`)
├── guest/                     # reproducible Linux kernel + initramfs build (local artifacts)
├── README.md
├── ARCHITECTURE.md
├── ROADMAP.md
├── GRAPHICS_ARCHITECTURE.md
├── INTEGRATION.md
├── DEPENDENCIES.md
├── SECURITY.md
├── EMULATOR_PROGRESS.md
├── THIRD_PARTY_NOTICES.md
└── CONTRIBUTING.md
```

## Design principles

- Kernel/user boundary is the security boundary: the guest is untrusted.
- Hardware-assisted virtualization first (WHPX now; KVM and Hypervisor.framework
  later), no CPU translation in the initial phases.
- Minimal, documented `unsafe`: every block states its invariant.
- No GUI in the engine; front-ends (CLI, IDE, IPC service) are separate.
- Structured errors instead of panics.
- Bounded buffers and queues; no unbounded background threads.
- Dependencies are adopted only after verifying license, maintenance and
  platform support (see [DEPENDENCIES.md](DEPENDENCIES.md)).

## Documentation

| Document | Contents |
| --- | --- |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Layers, API boundaries, ownership model, WHPX details |
| [ROADMAP.md](ROADMAP.md) | Phased development plan and exit criteria |
| [INTEGRATION.md](INTEGRATION.md) | Library API, JSON IPC, headless mode, IDE integration |
| [DEPENDENCIES.md](DEPENDENCIES.md) | Dependency and technology evaluation |
| [SECURITY.md](SECURITY.md) | Threat model, unsafe policy, disclosure |
| [EMULATOR_PROGRESS.md](EMULATOR_PROGRESS.md) | Current state, verified results, handoff |
| [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) | Attribution and licenses |
| [CONTRIBUTING.md](CONTRIBUTING.md) | Coding standards and testing strategy |

## License

MIT. See [LICENSE](LICENSE). The choice of license is provisional and should be
confirmed by Thrytes before the first public release.

## Graphics verification evidence

Phase 10E.2E.5 passed the 660-second accelerated soak on the tested Windows
host with an NVIDIA RTX 5070 Ti Laptop GPU. The harness recorded 29 cycles
in 669.08 seconds including final checks. All 15 workload GLES screenshots
matched the expected quadrants. Native window checks passed and Android
framework processes stayed up. Live contexts peaked at 16 of 22 and
returned to 13 before teardown.

Private commit rose by 107.38 MiB and active ASG rings rose from 20 to 45
during this workload. Tracked resources cleared at reset. Software rendering
remains the default. Both builds passed 561 tests with 10 ignored.
See [the graphics handoff](GPU_ACCELERATION_HANDOFF.md) sections 38–40 for
the matched benchmark, scope, resource measurements and limitations.

### Earlier verification

Phase 10E.2E.2 passed 542 tests per configuration with 10 ignored.
The accelerated 905.52 s soak ran 41 cycles with stable SurfaceFlinger
and system_server PIDs, native touch and exact GLES quadrant checks.
The software fallback verified encrypted userdata persistence. Graphics
memory use remains higher. See [section 34 of the graphics handoff](GPU_ACCELERATION_HANDOFF.md)
for the benchmark, retained resources, startup errors and guest service
limitations.
