# REMU virtual device integration (2026-12-25)

REMU is an independent Rust Android emulator (WHPX) that serves as a virtual
device beside the SDK's AVDs. Its source lives in `remu/` (updated from
`REMU-v0.1.0-beta.1-source.zip` on 2026-12-29); build output and runtime images
stay ignored and inside the project tree.

## Update 2026-12-29: REMU-v0.1.0-beta.1 source

- The tracked `remu/` source, docs and `Cargo.lock` were replaced with the new
  package; local ignored artifacts (`remu/target`, guest images, tools) were kept.
- `remu/target/release/remu.exe` was rebuilt (`cargo build --locked --release --offline`).
- The new CLI keeps the `start --control-stdin --adb-port <port> --timeout <secs>`
  surface that `src/remu.rs` uses, and adds `capabilities`, `instances`, and the
  `api app|instances` JSON envelope (protocol 1), documented in
  `remu/RUST_STUDIO_INTEGRATION.md`.
- `src/remu.rs` and the `tests/remu.rs` lifecycle are unchanged and compatible.

## What the archive contains

- 14 Rust crates under `remu/crates/`, guest kernel build scripts and configs
  under `remu/guest/`, and the documentation (`README.md`, `INTEGRATION.md`,
  `SOURCE_DISTRIBUTION.md`, `EMULATOR_PROGRESS.md`).
- Not included: Android system image, compiled guest kernel (`bzImage`), the
  `gfxstream_backend.dll` renderer, vendored Cargo dependencies, and personal
  ADB keys. `remu/crates/remu-cli` resolves images from `REMU_HOME`, a portable
  `images/`+`kernel/` folder beside `remu.exe`, or the workspace layout
  (`remu/guest/android/artifacts/bzImage` and
  `remu/guest/android/images/cuttlefish-17174557/work/`).

## Rust Studio wiring

- `src/remu.rs`: `RemuConfig` builds `start --control-stdin --adb-port 15555
  --timeout 86400` (plus `--headless`, `--no-net` when chosen); `RemuSession`
  spawns `remu.exe`, keeps stdin piped, reads stderr into a bounded tail, and
  reuses `crate::emulator::EmulatorLaunch` for the lifecycle. One byte on stdin
  requests shutdown.
- `src/studio.rs`: `remu_path` (explicit override), `remu_headless`,
  `remu_executable()`, `launch_remu()`, `stop_remu()`, `remu_state()`,
  `remu_serial()`. `Studio::poll()` detects exit every poll and, at most once a
  second, runs `adb connect 127.0.0.1:15555`, refreshes devices, and probes
  `getprop sys.boot_completed`.
- `src/gui.rs`: Device Manager shows a REMU row (state, serial, Headless check
  box, Start REMU / Stop REMU) and a hint when `remu.exe` is missing.
- `src/bin/fake_remu.rs` and `tests/remu.rs`, plus the GUI test in
  `tests/gui.rs`, cover launch, duplicate-launch refusal, stop byte and state.

## Behavior notes (completed 2026-12-25)

- REMU is **not embedded** in the Rust Studio window. It runs as its own OS
  process with its own Win32 window, or headless when `remu_headless` is on.
  Embedding would need a renderer rewrite and is out of scope.
- Deployment targets the managed REMU serial (`127.0.0.1:<port>`) because
  `launch_remu()` sets `selected_device` to it. `refresh_devices()` prefers the
  managed REMU serial when nothing is selected and never retargets an explicit
  selection; a missing selected serial sets `device_error`.
- `RemuSession::spawn` sets `TEMP`/`TMP` for the child to `<workspace>/tmp`
  (`remu/tmp` for the project build). REMU scratch files stay in the project
  folder; test scratch folders use `target/tmp`, and `scripts/verify.ps1` logs
  go to `target/verify-logs`.
- Regression coverage in `tests/remu.rs`: startup failure with stderr tail and
  retry, startup timeout with the process kept owned, unexpected exit code,
  ADB loss while the process is alive, duplicate-launch refusal (running,
  disconnected, failed-but-alive), port conflict before spawn, graceful stop
  and relaunch, device selection/deployment routing, and child temp inside the
  workspace.

## Running it

Build inside the project folder and launch from the Device Manager:

```powershell
cd remu
cargo build --locked --release --offline
```

Rust Studio finds `remu/target/release/remu.exe` in the project (or
`RUSTUDIO_REMU`, or `remu.exe` beside Rust Studio). When that path is
`<root>/target/<profile>/remu.exe`, the child working directory is `<root>`, so
REMU's workspace images and userdata stay inside the project folder. Without the
guest kernel and Android image files, `remu start` stops with a missing-artifact
message that Rust Studio shows from stderr.

## Prepared guest artifacts (2026-12-25, local and ignored)

All of these are inside `remu/` and excluded from git:

| Artifact | Size (bytes) | Notes |
| --- | --- | --- |
| `guest/android/artifacts/bzImage` | 15,815,680 | Linux 6.12.123 + `guest/android/patches/`, built in the local WSL distro with GCC 13.3; SHA-256 `97f6daa3ed532ff491d67e44df9b35fc6193d70b2627e2d3c84593dd0851f421` |
| `guest/android/images/cuttlefish-17174557/work/ramdisk-adb.cpio` | 40,962,140 | `init_boot` + `vendor_boot` ramdisk, fstab `cutf_cvm`, `ro.debuggable=1`, `lib/modules/` excluded, `ro.adb.secure=1`; SHA-256 `43a70c922e375c039280eb9272cd96e4c6e140e54b38db2eb1faae113cd28544` |
| `.../work/super_gpt.img` | 8,592,031,744 | GPT disk with the 8 GiB `super` partition expanded from the stock sparse `super.img` |
| `.../work/metadata.img` | 67,108,864 | GPT `metadata` partition (blank, formatted on first boot) |
| `.../work/aux_gpt.img` | 84,934,656 | GPT with `misc`, `vbmeta*_a`, `boot_a`, `init_boot_a`, `frp` |
| `.../work/userdata.img` | 2,147,483,648 | GPT `userdata` partition (blank, `dm-default-key` + fscrypt encrypted on first boot) |

Notes:

- `guest/android/tools/prepare_cuttlefish.py` builds the four GPT disks from the
  extracted stock images. Its sparse expander handles `CHUNK_FILL` chunks by the
  full chunk size (`chunk_blocks * block_size`); the first version advanced only
  4 bytes per fill chunk and shifted `super` metadata.
- The stock Cuttlefish ramdisk's GKI `lib/modules/*.ko` are incompatible with
  the built-in kernel (`struct module` size mismatch), so the ramdisk is
  assembled with `--exclude-prefix lib/modules/`.
- `crates/remu-cli/src/developer.rs` adds `no_timer_check` to the `start`
  kernel cmdline. Without it the kernel's boot-time IO-APIC/PIT timer probe
  panics (`IO-APIC + timer doesn't work!`) in WHPX on this host; with it,
  `remu start` reaches `sys.boot_completed=1` (android 17, 2048 MiB, SELinux
  enforcing, virtio-gpu 2D scanout active).
- `ramdisk-adb.cpio` keeps `ro.adb.secure=1`. On a fresh `userdata.img`, ADB
  reports `unauthorized` until the user accepts the RSA prompt in the REMU
  device window; the key is then remembered in `/data`. A headless first boot
  has no way to accept that prompt.
- The local kernel build used an imported Ubuntu 24.04 WSL distro under
  `remu/tools/wsl/` (about 7.7 GiB, ignored by git). The built kernel was
  copied from `/build/linux-6.12.123/arch/x86/boot/bzImage`.

Verified boot:

- `remu boot` with the prepared images: `sys.boot_completed=1` at about 24 s
  after the kernel starts; `bootanim` exits 0; virtio-gpu flushes 720p/1024p
  frames.
- `remu start --headless --no-net --no-audio --timeout 180`: serial log shows
  `processing action (sys.boot_completed=1)`, `Service 'bootanim' ... exited
  with status 0`, and ADB at `127.0.0.1:15555` is reachable (`unauthorized`
  until approved). The run ends with `TIMEOUT` because the stop byte was not
  delivered through the background harness; it was not a guest failure.

## Real lifecycle run (2026-12-25, local)

Run from the project with `remu/target/release/remu.exe start --headless
--control-stdin --adb-port 15555 --timeout 600`, child `TEMP`/`TMP` set to
`remu/tmp`, working directory `remu/`, real `adb.exe` from the installed SDK,
and the prebuilt `fixtures/demo-app/app/build/outputs/apk/free/debug/
app-free-debug.apk` (test driver and logs are under `target/tmp/` and are not
committed):

| Step | Result |
| --- | --- |
| First launch: ADB `offline` -> `device` | 10.6 s -> 13.7 s |
| `sys.boot_completed=1` | 29.3 s after spawn |
| `adb install -r app-free-debug.apk` | exit 0, `Success` |
| `am start -n dev.rstudio.fixture.free/dev.rstudio.fixture.MainActivity` | exit 0 |
| App process after 4 s (`pidof`) | pid 1930, still running |
| SELinux | `Enforcing` |
| Stop byte on stdin | exit code 0 |
| Relaunch: `sys.boot_completed=1` | 26.1 s after spawn |
| Second stop | exit code 0 |

All files written by the run (guest disks, child log, driver) stayed inside the
project folder. The lifecycle tests in `tests/remu.rs` (11 tests) use `fake-remu`
and `fake-adb` and need no VM, Hyper-V or device.

## Real lifecycle rerun (2026-12-26, local)

The same headless driver (`target/tmp/remu_live.py`, not committed) was run
again from the repository on 2026-12-26 with the real
`remu/target/release/remu.exe start --headless --control-stdin --adb-port
15555 --timeout 600`. It exercises the REMU binary and the host ADB bridge
directly; Rust Studio's own launch/poll/stop path is covered deterministically
by `tests/remu.rs` with `fake-remu`/`fake-adb`, and a GUI-clicked REMU run was
not performed in this session.

| Step | Result |
| --- | --- |
| First launch: ADB `offline` -> `device` | 10.6 s -> 13.7 s |
| `sys.boot_completed=1` | 32.4 s after spawn |
| `adb install -r app-free-debug.apk` | exit 0, `Success` |
| `am start -n dev.rstudio.fixture.free/dev.rstudio.fixture.MainActivity` | exit 0 |
| App process after 4 s (`pidof`) | pid 1872, still running |
| SELinux | `Enforcing` |
| Stop byte on stdin | exit code 0 |
| Relaunch: ADB `offline` -> `device` | 10.6 s -> 13.7 s |
| Relaunch `sys.boot_completed=1` | 29.3 s after spawn |
| Second stop | exit code 0 |

Driver output: `RESULTS: app_stays_open=True, stop_exit_0=True,
relaunch_booted=True, relaunch_stop_exit_0=True`, exit code 0 (saved at
`target/tmp/remu-live-run-2026-12-26.out`). The `mResumedActivity` grep line
was empty on Android 17 (the dumpsys format changed); app liveness was
confirmed by `pidof` instead.
