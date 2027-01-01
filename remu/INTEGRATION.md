# Integration

How other software (IDEs, CI, automation, headless services) will integrate with
`remu`. The emulator is independent by design: an integration talks to the
emulator's public API or IPC protocol, never to its internals, and the emulator
never depends on a particular IDE.

**Status** The CLI and Rust libraries support a native window, input,
a device-scoped ADB client, child process supervision and user-mode IPv4
networking through virtio-net. Managed session startup, readiness, headless
shutdown and real Android internet connectivity were verified end to end
(`EMULATOR_PROGRESS.md` sections 23–24). JSON IPC remains planned.

## 1. Integration surfaces

| Surface | Status | Use case |
| --- | --- | --- |
| Rust library (`remu-core`) | available (0.1) | Embedding the engine in a Rust host |
| Standalone CLI (`remu`) | available (0.1) | Diagnostics, scripting, CI |
| Standalone native window (`remu-window`) | available (0.1) | Opt-in `--window` live framebuffer viewer (Win32, zero-copy `BI_RGB`, event-driven) |
| JSON IPC service | planned | IDE adapters, non-Rust hosts, headless control |
| Shared-memory framebuffer | planned | Display without copying frames through JSON; the engine currently has a headless host framebuffer (`FramebufferDisplay`) only |
| Input injection API | Rust API available | Direct touch and keyboard, Win32 mouse gestures |
| ADB bridge | available (Phase 6) | App install/launch, device management |
| Network backend (`remu-net`) | available (Phase 7) | User-mode IPv4 NAT, status, explicit host-loopback access |

Any IDE integration is a client of these surfaces. It must not link against
`remu-whpx` internals or assume the emulator's crate layout.

## 2. Rust library API

Current foundation (see `ARCHITECTURE.md` for the exact types):

```rust
use remu_core::{
    GuestAddress, MemoryFlags, MemoryRegion,
    Hypervisor, VmConfig,
    smoke::{run_smoke_test, SmokeOptions},
};
use remu_whpx::WhpxHypervisor;

let backend = WhpxHypervisor::new();
let info = backend.probe();
if !info.available {
    eprintln!("{}", info.details);
    return;
}
let mut vm = backend.create_vm(&VmConfig::default())?;
vm.map_memory(MemoryRegion::new(
    GuestAddress::new(0),
    0x8000,
    MemoryFlags::READ_WRITE_EXECUTE,
)?)?;
let mut vcpu = vm.create_vcpu(0)?;
// configure registers, run, handle exits ...
drop(vcpu);
vm.shutdown()?;
```

Planned additions (Phase 6+): `Emulator`, `DeviceConfig`, `DeviceStatus`,
`DisplayFrame`, `InputEvent`, `Snapshot`, `ResourceUsage`, `RuntimeEvent`, with
a stable error type. The traits in `remu-core` are the foundation those types
will sit on.

## 3. Standalone executable

```text
remu info                     # host/backend capabilities
remu check                    # readiness check, exit code 0/1
remu smoke [--steps N]        # real virtualization smoke test
remu boot --kernel <path> [--initrd <path>] [--disk <path>[:ro]]
          [--gpu] [--window] [--cmdline <text>] [--ram-mib <n>] [--timeout <secs>] [--verbose]
          [--net] [--no-net] [--net-host-loopback] [--net-dns LIST]
                              # boot a Linux/Android bzImage on the virtual platform
remu start [--headless] [--no-net] [--net-host-loopback] [--net-dns LIST]
           [--timeout SEC] [--control-stdin] [--adb-port N]
                              # Android 17 developer profile (network on by default)
```

Planned:

```text
remu run    --config device.json [--headless]
remu serve  --port 0 --json-events
remu list | start | stop | pause | resume
```

The CLI is a front-end only: every command maps to the same library API the IPC
service uses.

## 4. Versioned JSON IPC protocol (planned)

Transport: JSON Lines over stdin/stdout or a named pipe (`\\.\pipe\remu-<id>`),
one JSON object per line, UTF-8.

### 4.1 Envelope

Every message carries the protocol version:

```json
{
  "protocol": "remu.ipc",
  "version": 1,
  "id": 17,
  "method": "device.create",
  "params": { }
}
```

- `version` is an integer, incremented only for breaking changes.
- Clients must ignore unknown fields (forward compatibility).
- Servers must reject unknown methods with a structured error, not a crash.
- A response echoes `id`:

```json
{
  "protocol": "remu.ipc",
  "version": 1,
  "id": 17,
  "result": { "device_id": "emulator-5554" }
}
```

Errors replace `result`:

```json
{
  "protocol": "remu.ipc",
  "version": 1,
  "id": 17,
  "error": {
    "code": "hypervisor_unavailable",
    "message": "Windows Hypervisor Platform is not enabled",
    "details": { "backend": "whpx", "hresult": "0x80070139" },
    "retryable": false
  }
}
```

### 4.2 Methods (draft v1)

| Method | Params | Result |
| --- | --- | --- |
| `device.create` | `{ name?, cpu?, ram_mib?, system_image?, gpu? }` | `{ device_id }` |
| `device.start` | `{ device_id, headless? }` | `{ state: "running" }` |
| `device.stop` | `{ device_id }` | `{ state: "stopped" }` |
| `device.pause` | `{ device_id }` | `{ state: "paused" }` |
| `device.resume` | `{ device_id }` | `{ state: "running" }` |
| `device.status` | `{ device_id }` | `{ state, uptime_ms, resources }` |
| `device.destroy` | `{ device_id }` | `{ state: "destroyed" }` |
| `display.frame` | `{ device_id }` | `{ width, height, format, shm_name, seq, damage }` |
| `input.send` | `{ device_id, events: [...] }` | `{ accepted: n }` |
| `app.install` | `{ device_id, apk_path }` | `{ package }` |
| `app.launch` | `{ device_id, package, activity? }` | `{ pid }` |
| `snapshot.save` | `{ device_id, name }` | `{ snapshot_id }` |
| `snapshot.load` | `{ device_id, snapshot_id }` | `{ state }` |
| `events.subscribe` | `{ topics: [...] }` | `{ subscription_id }` |

Event messages are server-initiated, with `method: "event"` and no `id`:

```json
{ "protocol": "remu.ipc", "version": 1, "method": "event",
  "params": { "topic": "device.state", "device_id": "emulator-5554",
              "data": { "state": "running" } } }
```

### 4.3 Error codes

Stable snake_case codes: `invalid_argument`, `not_found`, `invalid_state`,
`hypervisor_unavailable`, `unsupported_host`, `guest_crashed`,
`resource_exhausted`, `timeout`, `internal`.

### 4.4 Versioning rules

- Additive fields and new methods: same `version`.
- Removed/renamed fields, changed semantics: new `version`; the server may keep
  serving the previous version for a documented deprecation window.
- The protocol version is independent of the crate/emulator release version.

## 5. Headless operation (planned)

`remu serve --headless` runs without a window:

- No display device required; the framebuffer is still available through
  `display.frame`.
- Logs are structured events on the IPC channel, plus an optional text log.
- Exit code 0 on requested shutdown, non-zero on failure.
- Designed for CI: deterministic startup, machine-readable status.

## 6. External display and framebuffer access (planned)

Frames are not sent through JSON. The protocol returns a descriptor:

```json
{ "width": 1080, "height": 2400, "format": "rgba8888",
  "shm_name": "remu-fb-<device>-<seq>", "stride": 4320,
  "seq": 42, "damage": [ { "x": 0, "y": 0, "w": 1080, "h": 120 } ] }
```

- Producer/consumer synchronisation uses a sequence counter: read `seq`, copy,
  read again; retry if it changed.
- Double or triple buffering; the emulator never blocks on a slow consumer.
- Pixel formats are negotiated; `rgba8888` is the baseline.
- An IDE can render into its own toolkit (egui, Qt, Electron, ...) without
  linking any GUI library into the emulator.

## 7. Input injection

Use one `remu_core::input::InputQueue` per VM. Pass a clone via
`BootOptions.input` to `boot_with_options` and another via `WindowConfig.input`
or a custom producer. Both options default to `None`. No window is required
for an embedding host to supply input. The CLI enables both with `--window`.

```rust
use remu_core::input::{InputEvent, InputQueue, PointerAction};
let queue = InputQueue::default();
// Attach queue.clone() to the machine before sending transitions.
queue.send(InputEvent::Touch { action: PointerAction::Down, x: 0.5, y: 0.25 });
queue.send(InputEvent::Touch { action: PointerAction::Up, x: 0.5, y: 0.25 });
queue.send(InputEvent::Key { code: 30, down: true });
queue.send(InputEvent::Key { code: 30, down: false });
queue.send(InputEvent::ReleaseAll);
```

Send normalized panel coordinates in [0, 1], with origin at top left.
A single pointer supports Down, Move and Up. Send Linux evdev key codes.
Send ReleaseAll on focus loss. Each lane holds 256 transitions. Overflow
drops its backlog and queues cancellation before the latest transition.

Proposed JSON events for future IPC (no wire protocol implemented):

```json
{ "type": "touch", "action": "down", "x": 0.5, "y": 0.25, "pressure": 1.0, "pointer_id": 0 }
{ "type": "key", "action": "down", "keysym": "A", "scan_code": 30 }
{ "type": "mouse", "action": "move", "x": 0.5, "y": 0.25, "buttons": 0 }
```

Coordinates are normalized so clients do not need to know the device resolution.
The emulator translates them to the guest input device.

## 8. Device lifecycle (planned)

```text
defined -> starting -> running <-> paused -> stopping -> stopped
                           \-> failed
```

Rules:

- Transitions are serialized per device and reported as events.
- `stop` is idempotent; `destroy` releases all resources.
- A failed start keeps the device in `failed` with a structured error until
  destroyed.
- Multiple devices per host process are supported with isolated state.

## 9. ADB connectivity and app management

From the REMU workspace use `target\release\remu.exe start`. Options include
`--headless`, `--adb-port N`, `--timeout SEC` (default 86400), and
`--control-stdin`. With control enabled the parent holds stdin open and sends
one byte or closes the pipe to request host teardown. Never combine this with
`--serial-in`. A normal window close also stops the VM. For custom images
`remu boot --adb-port 15555` opts into the same bridge.

Standalone Android platform-tools must be on PATH or set `REMU_ADB` to the
adb executable. First authorization needs the visible Android dialog. Use a
remembered key for unattended starts. All app commands take an optional
`--port N` immediately after `app`. Use a dedicated endpoint and one VM
per writable disk set. These commands target a disposable test package.

```powershell
# Optional fixture build with standalone JDK 17, SDK 36, build-tools 36.0.0,
# NDK 28.2.13676358 and Python. No Java process is needed to run REMU.
python guest/android/test-app/build.py
$r = 'target\release\remu.exe'
& $r app connect
& $r app wait
& $r app ready
& $r app install target\remu-probe\v1.apk
& $r app launch dev.remu.probe/.MainActivity
& $r app list
& $r app logs RemuProbe
& $r app screenshot target\new-shot.png
& $r app stop dev.remu.probe
& $r app deploy target\remu-probe\v2.apk dev.remu.probe/.MainActivity
& $r app uninstall dev.remu.probe
& $r app disconnect
```

`wait` retries during startup for up to 240 seconds between synchronous
platform-tools calls. `ready` prints a boolean when reachable. `list` returns
third-party packages. `logs TAG --follow` streams logcat. Screenshots require
a new file. Install uses replacement mode. `deploy` installs then launches a
specified component. Check activity and logs on hot updates. Android may show
PackageUpdateActivity temporarily. Errors go to stderr with nonzero exit.
`adb -s 127.0.0.1:15555 shell` and other standard debugging commands work
independently. x86_64 and DEX-only APKs were verified. ARM64 native code
failed to load even though the image accepted the APK. No ARM translation.

The public `remu-adb` crate depends only on std. Use `Session::start` with
the executable, workspace root, port, window flag and a serial log sink.
`Session::wait_ready` checks child exit, `status` reads process state,
`shutdown` closes stdin and joins. Drop also waits. Use `session.adb` or
`Adb::new(port)` for connect, ready, wait_ready, install, launch, deploy,
list, stop, uninstall, screenshot and disconnect. `logs` returns a Command
for piping stdout. `command` targets the selected serial for additional tools.
See [the minimal Rust example](crates/remu-adb/examples/deploy.rs).
Managed `Session::start`, `wait_ready`, authenticated ADB deploy and
cooperative headless shutdown were verified end to end on Android 17.
See `EMULATOR_PROGRESS.md` section 23 for measured results.

## 9A. Virtual networking

`remu start` enables virtio-net user-mode IPv4 networking by default. The guest
receives `10.0.2.15/24` by DHCP, uses gateway and DNS `10.0.2.2`, and Android
ConnectivityManager validates the default network. Generic `remu boot` is
offline unless `--net` is given. ADB is independent on its virtio-vsock bridge.
Use `--no-net` to launch without a network device.

Default policy blocks loopback, private, link-local, multicast, broadcast and
other non-public IPv4 destinations, and exposes no inbound guest port.
`--net-host-loopback` (or `NetworkConfig::with_allow_host_loopback(true)`) is an
explicit opt-in that lets guest connections to gateway `10.0.2.2:port` reach a
local host server on `127.0.0.1:port`.

```powershell
$r = 'target\release\remu.exe'
& $r start --timeout 600                         # network on, safe default policy
& $r start --no-net --timeout 600                # offline Android
& $r start --net-host-loopback --timeout 600     # local dev servers only when explicit
& $r start --net-dns 8.8.8.8,1.1.1.1 --timeout 600
& $r boot --net --kernel guest/android/artifacts/bzImage --initrd guest/android/images/cuttlefish-17174557/work/ramdisk-adb.cpio --disk guest/android/images/cuttlefish-17174557/work/super_gpt.img:ro --disk guest/android/images/cuttlefish-17174557/work/metadata.img --disk guest/android/images/cuttlefish-17174557/work/aux_gpt.img --disk guest/android/images/cuttlefish-17174557/work/userdata.img --gpu --adb-port 15555
```

Rust API (`remu-net`):

```rust
use remu_net::{NetworkBackend, NetworkConfig};

let config = NetworkConfig::new()
    .with_enabled(true)
    .with_allow_host_loopback(false)
    .with_upstream_dns(vec!["8.8.8.8".parse()?, "1.1.1.1".parse()?])
    .with_max_tcp_connections(32)
    .with_max_udp_flows(32);
config.validate()?;
// BootOptions.network = Some(config);
// During or after a run, NetworkHandle::status() returns NetworkStatus.
// NetworkHandle::set_enabled(false) brings the link down and clears flows.
```

`NetworkConfig` also supports MAC, guest IP, gateway, prefix, advertised DNS and
`validate`. `NetworkBackend::start` returns the backend and a `NetworkPort`
for the virtio-net device. `NetworkHandle` exposes `status()`, `config()`,
`set_enabled()` and `is_enabled()`. `NetworkStatus` reports `enabled`, `link_up`,
`running`, addresses, `allow_host_loopback`, active/total TCP connections and
UDP flows, frame/DHCP/DNS counters, dropped/malformed frames and `last_error`.

Limits and deferred work: default 32 TCP connections and 32 UDP flows (config
range `1..=64`), 256 frames and 512 KiB per queue direction. IPv6 service,
external ICMP echo forwarding, inbound guest exposure and host-to-guest port
forwarding are not implemented. DNS is forwarded as UDP to the configured
upstream servers. Verification evidence is in `EMULATOR_PROGRESS.md` section 24.

## 10. Structured events and errors (planned)

Event topics: `device.state`, `device.log`, `display.frame`, `input.ack`,
`app.installed`, `snapshot`, `resource.usage`, `error`.

Every event has `topic`, `device_id`, `timestamp_ms`, `data`. Errors carry a
stable code, a human message, optional details and a `retryable` flag.

## 11. Multiple instances (planned)

- Each instance gets a unique `device_id` and isolated guest memory, disk
  overlays, snapshots and port allocations.
- Instances can run in one process (threads) or separate processes; the IPC
  contract is identical.
- WHPX partitions are per process; the current test harness serializes partition
  creation because WHPX rejects parallel partitions in one process. The
  production design therefore favours one emulator process per running device
  until this is characterised further (see `EMULATOR_PROGRESS.md`).

## 12. Versioned releases and backward compatibility

- Workspace version follows SemVer once published: `0.x` while unstable,
  `1.0` when the public API and IPC v1 are frozen.
- Backward-compatible additions are allowed in minor releases; removals and
  semantic changes require a major release (or a new IPC version).
- Deprecations are documented for at least one minor release.
- The IPC protocol version is negotiated at connection time.

## 13. Integration with third-party IDEs

An IDE adapter should:

1. Launch the emulator (or connect to a running instance) through the IPC
   protocol.
2. Render frames from the shared framebuffer into its own UI.
3. Forward input events normalized as in section 7.
4. Subscribe to lifecycle and log events.
5. Use ADB methods for app install/launch.

It should not:

- link against `remu-whpx` internals,
- assume a specific GUI toolkit,
- manage guest ports or memory itself,
- depend on the emulator's internal threading model.

This keeps the emulator usable from any IDE (Rust Studio, Android Studio,
VS Code, JetBrains, or a custom shell) without changes to the engine.

## Phase 8C shutdown reporting update (2026-12-24)

`BootOutcome::shutdown` exposes `ShutdownStatus` (`NotRequested`, `Skipped`,
`Synced`, `Failed`, `TimedOut`) so hosts and IDE adapters can distinguish
verified guest sync from failed or forced stops. `remu boot`/`remu start` print
a `shutdown` summary line and terminate any timed-out `adb shell sync` child.

## Phase 9E — Rust Studio integration guide (2026-12-24)

### Subprocess integration (recommended first path)
Invoke `remu.exe start --headless --control-stdin` (or windowed without
`--headless`) with `REMU_HOME` / `REMU_DATA_DIR` set. Connect ADB on
`127.0.0.1:15555` (configurable via `--adb-port`). Request durable shutdown by
writing one byte or closing stdin; `remu.exe` runs `adb shell sync` and prints
`shutdown synced` / `FAILED` / `TIMED OUT` plus `cleanup released`.

### Direct Rust library integration
- **Required crates**: `remu-core`, `remu-adb` (for `Session`, `Adb`, `deploy`,
  `logs`, `screenshot`).
- **Optional embedding crates**: `remu-gpu` (`DisplayPanel`, `DisplayProfile`,
  `FramebufferDisplay`), `remu-window` (standalone Win32 viewer),
  `remu-machine` (`BootConfig`, `BootOptions`, `ShutdownStatus`), `remu-whpx`.
- **Example**: `crates/remu-adb/examples/deploy.rs` launches REMU, waits for
  readiness, deploys an APK, prints logcat, and shuts down cleanly via
  `Session::shutdown()`.
- Keep REMU versioned independently and never link `remu-whpx` internals into
  IDE UI crates.

## Phase 10D.2 - Device control API and native settings panel (2026-12-25, complete)

Status: implemented and fully verified live on Windows 11 x86-64 / WHPX with
the real Android 17 Cuttlefish guest; **not committed** (workspace is
uncommitted). See `EMULATOR_PROGRESS.md` section 33e and `AI_HANDOFF.md` for
the full evidence.

### Public, GUI-independent Rust API (`crates/remu-control`)

- `DeviceControl::new(summary: DeviceSummary, adb_port: u16, sensors:
  Option<SensorsHandle>, audio: Option<AudioControl>)` - built in
  `crates/remu-cli/src/boot.rs` for windowed `remu start` when ADB is enabled.
- `DeviceSummary` / `header_lines()` / `PROFILES` / `profile_info()` /
  `profile_label_for_ram()` / `status_text()`.
- Battery: `battery_status()`, `battery_state()`, `set_battery(&BatteryState)`,
  `reset_battery()`; helpers `parse_battery_dump()`, `format_battery()`.
- GPS: `gps_apply(&LocationFix)`, `gps_clear()`, `gps_simulated()`,
  `simulated_fix(lat, lon, acc)`. Routes: `route_load_file(Path)`,
  `route_load_text(format, text)`, `route_start(interval_ms)`, `route_stop()`,
  `route_clear()`, `route_poll_due()`, `route_status()` with `RouteStatus`;
  `RoutePlayback::{load_text, set_fixes, start, stop, clear, poll_due, status}`.
- Sensors: `sensors_handle()`, `sensor_snapshot() -> Option<(SensorState, u64)>`,
  `set_sensors(SensorState)`, `apply_orientation(OrientationPreset)`,
  `reset_sensors()`, `orientation_degrees()`; presets in
  `OrientationPreset::ALL` (Portrait, LandscapeLeft, LandscapeRight,
  UpsideDown) with `label()`, `degrees()`, `parse()`.
- Display: `set_display_rotation(degrees)` (authenticated ADB, blocking).
- Audio: `audio_control()`, `set_volume`, `set_muted`,
  `set_microphone_enabled`, `audio_status() -> Option<AudioStatus>` through the
  shared `AudioControl`; microphone stays closed until explicitly enabled.
- Webcam: `enumerate_webcams()`, `MediaFoundationWebcam::open()`,
  `WebcamPreview` (synthetic/host), `synthetic_rgb_frame`,
  `convert_rgb32_to_rgb24`, `webcam_android_blocker()`. Opt-in only, local
  preview only, no recording/transmission; blocked from reaching Android
  without a new guest camera transport.
- Apps/files: `install_apk(Path)`, `list_packages()`,
  `launch_package(package)`, `launch_component(component)`,
  `uninstall_package(package)`, `push_file(local, remote)`,
  `pull_file(remote, local)`, `android_screenshot(local)` and
  `default_screenshot_path()` through authenticated ADB.
- `WorkQueue`: one bounded single-flight worker queue used by the panel so
  ADB never blocks the Win32 message loop or spawns a thread per control.

### Front-end integration

- `remu_window::WindowConfig` gains `device_control:
  Option<Arc<remu_control::DeviceControl>>`. When present, the toolbar shows
  `Settings` (command `1010`), opening the owned non-modal native panel
  `RemuControlPanelClass` pumped by the existing `GetMessageW` loop. Toolbar
  also gains `Fullscreen (F11)` (command `1014`). Without `device_control` the
  window behaves as before.
- Panel headings/controls: Android version/build/display/DPI/RAM/ADB header and
  restart-required notice; profile + fullscreen + VM/ADB status and uptime;
  battery level/status/temperature/AC/USB + Apply/Reset/Refresh + live label;
  GPS lat/lon/accuracy + Apply/Clear + `SIMULATED` indicator; CSV/GPX route
  Browse/Load/interval/Start/Stop/Clear; accel/gyro/mag XYZ + Apply, orientation
  preset + Apply/Reset; audio volume Set, Mute, microphone opt-in + permission
  label; host webcam opt-in, Enumerate cameras, camera/width/height/fps,
  Start/Stop/Synthetic, local preview, Android blocker text; APK
  path/Browse/Install, package list (double-click launches),
  Refresh/Launch/Uninstall (modal confirmation), explicit component launch;
  file upload/download; Android screenshot; Status/Busy labels.
- Launch (windowed): `target\release\remu.exe start --timeout 900
  --audio-volume 60` (add `--headless --control-stdin` for headless runs).
  Click the toolbar `Settings` button to open the panel; `F11` toggles
  fullscreen. The release binary on disk is `1,610,240 B`, SHA-256
  `89BB787E05B8865FEAB586209726056EA010DB299BE71C2108102E787A9AC54E` (built
  2026-12-25 00:27:11; confirmed current by the final release gate).
- Headless embedding: construct `DeviceControl` from your own `DeviceSummary`,
  ADB port and optional `SensorsHandle`/`AudioControl`; call methods directly
  (run blocking ADB calls off the UI thread) or reuse `WorkQueue`.

### Verification (25 December 2026)

- Workspace gates: `cargo fmt --all -- --check` pass;
  `cargo clippy --workspace --all-targets --offline -- -D warnings` pass
  (0 warnings); `cargo test --locked --offline --workspace` **480 passed,
  0 failed, 10 ignored**; `cargo build --release --offline` pass.
- Live panel script `python -u target\p10d2\verify_panel_live.py`:
  `ALL_LIVE_PANEL_CHECKS_PASSED` (113 PASS / 0 FAIL) covering every panel
  control, modal uninstall No/Yes, upload/download checksum, Android
  screenshot, resize/reflow, responsiveness during ADB work, route stop on panel
  close, reopen with new HWND, clean shutdown markers.
- Soak script `python -u target\p10d2\soak_15min.py`: PASS (901.52 s soak, 78
  samples, 0 errors, 0 missing actions; 60 s settle + 60.06 s settled idle).
  Idle CPU 9.755% of one core (0.406% of 24-logical-CPU capacity), working set
  ~2.03 GiB, private commit ~2.05 GiB, 6-11 threads. Soak CPU avg 20.428% of
  one core; working-set growth +25.5 MiB, private-commit growth +2.39 MiB;
  graphics/input, APK execution, audio playback, network validation, battery/
  GPS/sensors/orientation/audio, files/screenshot, panel reopen, encrypted
  userdata (`ro.crypto.state=encrypted`, `ro.crypto.type=file`), SELinux
  `Enforcing`, authenticated ADB (`ro.adb.secure=1`) all verified.

### Remaining integration limitations

- Live host webcam frames reaching Android is not implemented; only host-local
  preview and the guest synthetic Camera2 HAL are available. The stock Google
  Emulated Camera HAL synthesizes frames in-guest with no host transport; a
  virtio-camera/v4l2 path or protected HAL APEX replacement is required. See
  `EMULATOR_PROGRESS.md` section 33e and `AI_HANDOFF.md`.
- Profile, resolution/DPI and camera-source controls are labelled as requiring
  a REMU restart; they display current configuration and do not live-reconfigure
  the VM.
- ADB-backed controls require an authenticated ADB endpoint
  (`127.0.0.1:15555`); without ADB the panel degrades gracefully.
- Host webcam preview is opt-in, local-only, no recording/transmission, and
  releases the device on Stop, opt-in clear, panel close and shutdown.
- Snapshots remain unavailable. The default executable uses software-2d.
  The experimental Windows graphics path is described below.
- Real-Gradle/device tests stay `#[ignore]`d; verification is offline on the
  local host.

## Optional renderer diagnostics (10E.2C.1 and C.2)

A managed host may start a feature-enabled REMU subprocess with
`renderer gfxstream ABSOLUTE_DLL` and wait for exit. Zero confirms the
isolated renderer and control-queue test only. Capture stdout and stderr.
An explicit failure returns nonzero. `renderer auto ABSOLUTE_DLL` can exit
successfully after software fallback, so check the reported renderer.
A fresh invocation starts a fresh native lifetime. Never reload the DLL
in the IDE or treat a device reset as a native restart. The default executable rejects
`--gpu-backend gfxstream`. See the opt-in path below.
There is no live renderer switching API.

## 10E.2E.2 opt-in live graphics

Use a fresh feature-enabled process for each Android VM and pass
`start --gpu-backend gfxstream --gfxstream-dll ABSOLUTE_DLL` with the
separately built and pinned renderer. Preserve the default executable
for independent software fallback. The same control-stdin, authenticated
ADB and synced shutdown flows apply. Check SurfaceFlinger GLES identity
and the gpu-lab profile. The 2D subdevice footer alone is insufficient
to identify a live accelerated session. See GPU_ACCELERATION_HANDOFF.md
section 34 for the build, tests and limits.
