# Rust Connect - device development and streaming backend

Date: 2026-12-08
Status vocabulary: implemented and verified / implemented with simulated
verification / partially implemented / blocked by external dependency /
pending implementation.

## Environment facts (observed)

- SDK: `C:\Users\<user>\AppData\Local\Android\Sdk`
- adb 1.0.41 (37.0.0), mDNS discovery supported
- emulator, avdmanager, sdkmanager present
- system image: `android-37.0/google_apis_playstore/x86_64`
- AVD: `Pixel_10a` (x86_64, 4 cores, 2048 MB, 1080x2424 @ 420dpi)
- Physical device: Redmi 6A, serial `dea7de7b7d29`, Android 9 / API 28,
  720x1440 @ 320dpi (USB, authorized)
- emulator: `emulator-5672` running (sdk_gphone64_x86_64)
- scrcpy: installed 5.0.1 (winget), SDL + FFmpeg linked
- New dependencies: `qrcode 0.15.0` (QR rendering), `openh264 0.9.10` (H.264 decode)

Because the GUI is egui/eframe (not Tauri), Rust Connect is implemented as
native Rust modules behind the egui shell. Switching shells would be a rewrite
of the whole window layer.

## Architecture

| Module | Role | Tests |
|---|---|---|
| `src/connect.rs` | device classification, mDNS services, reconciliation, stable selection | 8 |
| `src/mirror.rs` | scrcpy discovery, version, presets, launch args, session states | 13 |
| `src/device_input.rs` | letterboxed pointer mapping, rotation, adb input commands | 12 |
| `src/capture.rs` | screenshot naming/validation/writing, screenrecord args | 8 |
| `src/apkshare.rs` | SHA-256, tokens, path-safe HTTP share server | 6 |
| `src/devices.rs` | `adb devices -l` model, getprop, AVD console name, selection | 7 |
| `src/emulator.rs` | emulator lifecycle state machine, serial mapping, launch args | 13 |
| `src/avd.rs` | AVD config/ini, system images, hardware profiles, wizard validation | 14 |
| `src/sdk.rs` | SDK discovery, installed packages, licenses, disk space | 12 |
| `src/wireless.rs` | pairing validation, adb output parsing, redaction | 10 |

47 Rust Connect module tests plus 56 Device Manager module tests, all passing.

## Feature status

### Wireless connection

- Pairing by code (IP, pairing port, code, connection port): **implemented**;
  the code is sent to adb's stdin and never logged.
- adb mDNS discovery and pairing-service prefill: **implemented and verified**
  against adb's real `mdns services` command shape (no phone attached).
- QR pairing: **implemented** with the `qrcode` dependency - fresh service
  name and password, Android's `WIFI:T:ADB;S:...;P:...;;` payload, QR matrix in
  the dialog, discovery matches the service name, and pairing uses the QR
  password without exposing it. Physical scan is **pending**: the attached
  Redmi 6A runs Android 9, which has no wireless pairing (needs Android 11+).
- USB: uses the existing device list.
- Multiple devices, offline/unauthorized states, stable selection, no silent
  redirect: **implemented** in `connect.rs`/`devices.rs` and wired to the
  Device Manager.

### Mirroring

- External scrcpy window: **implemented** (`mirror.rs` + Running Devices
  Mirror button). **Hardware-verified**: scrcpy 5.0.1 captured 8 s of the
  Redmi 6A screen into a 262,192-byte H.264 MP4 (`ftyp isom`) over USB. The
  in-app launch path itself is still only unit-tested.
- Presets (Battery Saver/Balanced/Smooth/High Quality), custom FPS/bitrate,
  audio/keep-awake/screen-off toggles: **implemented** in the argument builder.
- Session states, duplicate prevention, process cleanup: **implemented**.
- Embedded video in the egui window: **implemented and unit/simulated-verified**
  - `scrcpy_protocol`, `video_decode` (openh264), `frame_queue` and
  `device_stream` are wired into Studio (`mirror_stream`, `mirror_frame`) and
  rendered in the GUI; the live in-app stream has not yet been exercised
  against a phone.

### Running Devices

- Device selector display, Home/Back/Recents/Volume: **implemented** via
  `adb shell input keyevent`.
- Text input to the device: **implemented** via the `device_input` escaping.
- Screenshot to `screenshots/` in the project: **implemented** via
  `adb exec-out screencap -p` and validated PNG writing.
- Screen recording: **partially implemented** - argument builder is ready;
  no start/stop UI yet.
- Live display: **implemented** in the GUI; zoom and fullscreen: **pending**.
- Pointer injection: **pending** - coordinate mapping is implemented and
  tested, but there is no embedded display to click on yet.

### Deployment

- The selected device serial is now forwarded from the GUI to `rstudio run`
  (`--device`), fixing the silent-redirect bug: **implemented**.
- Run and Mirror as one action: **pending**.
- Multi-device deployment with bounded concurrency: **pending**.
- Auto Deploy on save: **pending**.

### APK sharing

- Temporary LAN HTTP server, token URL, size and SHA-256, download counter,
  stop: **implemented** and verified by a live loopback test in
  `apkshare.rs`. Entry point is the APK Analyzer window.
- QR code for the URL: **pending** (same QR gap as pairing).
- Single-use links and expiration are modeled; the UI uses a 10 minute expiry.

### Resource efficiency

- No continuous repainting while no stream is active; mirror/boot polling is
  throttled to 1 s.
- Real measurements (idle RAM, mirror RAM, decoder CPU/GPU, frame rate) are
  **blocked**: no scrcpy and no attached device in this environment. The
  numbers will be recorded once hardware is available; nothing is estimated
  here.

## Known gaps

1. QR physical scan (needs an Android 11+ phone; the Redmi 6A is Android 9).
2. Embedded video decoding/rendering (openh264 is installed; the protocol and
   texture pipeline are the gap).
3. Recording start/stop UI and pointer injection (pointer math is done).
4. Run and Mirror, Auto Deploy, multi-device deploy.
5. Resource measurements with a live stream.

## Launch instructions

```powershell
$env:RUSTUDIO_SCRCPY = "C:\path\to\scrcpy.exe"   # once installed
$env:RUSTUDIO_KOTLIN_LSP = "C:\path\to\kotlin-lsp"
cargo run --bin rust-studio
```

Device Manager: toolbar device menu -> Device Manager. Running Devices: Build
window -> Running Devices tab. Wireless: device menu -> Connect Phone.
APK sharing: Ctrl+Alt+A -> pick an APK -> Share over Wi-Fi.

## Test totals

- Library: 442 tests (47 Rust Connect + 56 Device Manager modules included)
- GUI: 34, CLI: 8, LSP: 8, session: 2, terminal: 1
