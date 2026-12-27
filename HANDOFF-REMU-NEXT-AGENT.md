# Handoff - Rust Studio REMU Virtual Device Integration

Snapshot: local working tree, branch `main`, HEAD `554a871` (`feat(ui): modern marketplace cards, detailed learn guides, visible home action`).

Workspace: `D:\PROJECTS\ANDROID STUDIO RUST PORT` (Windows, PowerShell, Rust/egui IDE `rstudio`).

## Hard rules

- Preserve all existing uncommitted changes. Never revert, overwrite, stage or commit unrelated files.
- Never commit `fixtures/variants-app/products/client/src/main/res/values/strings.xml`, `HANDOFF-NEXT-AGENT.md`, `assets/marketing/`, or this handoff file unless the user asks.
- Never weaken or delete assertions to make a check pass.
- Report only what a command actually showed.
- Use explicit `git add` for specific files; never `git add -A`.

## Current dirty files (REMU slice)

| File | Status | Summary |
|---|---|---|
| `src/remu.rs` | modified | Managed REMU process module: spawn, stop byte, diagnostics, bounded log, port check, lifecycle helpers. |
| `src/emulator.rs` | modified | `EmulatorState`/`EmulatorLaunch` state machine; `on_stop_requested` now also accepts `Failed`. |
| `src/studio.rs` | modified | `launch_remu`, `stop_remu`, `remu_state`, `remu_serial`, `remu_process_alive`, `remu_status_detail`, `remu_startup_timeout_secs`, `remu_port`; background probe; startup timeout; device routing. |
| `src/gui.rs` | modified | Device Manager REMU section with state labels, serial, headless checkbox, Start/Stop buttons, missing-exe hint. |
| `src/bin/fake_remu.rs` | new | Test stand-in for `remu.exe` with fail/exit/stop-delay/pid switches. |
| `tests/remu.rs` | new | 3 integration tests against fake REMU and fake ADB. |
| `Cargo.toml` | modified | Adds `fake-remu` binary target (and dev profile changes from prior slice). |
| `src/bin/fake_adb.rs` | modified | Fake ADB improvements. |
| `src/lib.rs` | modified | Module registration for `remu`. |
| `docs/re/remu-emulator.md` | new | REMU integration notes. |
| `remu/` | new (untracked) | REMU source tree (Cuttlefish-like virtual device). |

## What was verified

Commands run in this session:

- `cargo build --locked --offline` -> PASS (finished, no errors).
- `cargo test --locked --offline --test remu` -> PASS (3 tests: `studio_launches_and_stops_the_managed_remu_emulator`, `spawn_failure_is_reported_without_panicking`, `adb_connect_serial_is_the_loopback_bridge`).
- `cargo test --locked --offline --lib` partially: not fully rerun in this session; prior session reported 7/8 pass with one failure fixed. Needs rerun after latest edits.

## Root cause investigation: reported "goes back to Android Studio"

Evidence gathered:

- REMU runs as a separate OS process with its own window (or headless). It is not embedded in Rust Studio. This is by design: `remu.exe start --control-stdin --adb-port <port>`.
- Rust Studio does not lose focus to a separate REMU window by code path; the REMU window is independent. This is expected behavior, not a crash.
- `launch_remu()` sets `selected_device = Some(REMU serial)` so deployment routes to REMU, not a stale Android Studio emulator.
- `refresh_devices()` keeps an explicit selection and never retargets to another device. If REMU is offline, it sets `device_error` but keeps the REMU serial selected.
- Process liveness (`is_alive`) and bridge connectivity (`observe_adb`) are tracked separately. A lost bridge moves state to `Disconnected`, not `Stopped`.
- Duplicate launch is blocked when the process is alive, including `Disconnected` and `Failed` states.
- Port conflicts are checked before spawn via `port_available`.
- Startup timeout moves state to `Failed` instead of staying `Booting` forever.

Conclusion: The reported "return to Android Studio" is most consistent with the device remaining selected as an Android Studio emulator serial, or with REMU not becoming `Ready` before deployment. The code now routes deployment to the REMU serial on launch and refuses to treat ADB presence as boot completion. Real-device proof is still missing.

## Real runtime evidence

- No real `remu.exe` binary was found/built in this session for end-to-end boot. `remu/target/release/remu.exe` may exist on the dev machine; check with `Test-Path`.
- ADB devices: none attached in prior session. Redmi 6A (`dea7de7b7d29`) disconnected.
- The REMU source tree is present under `remu/`. Building it requires the Windows Hypervisor Platform and guest images under `guest/android/`.

## Remaining work

1. Build REMU: `cargo build --release` inside `remu/` (or use existing binary). Verify `remu/target/release/remu.exe`.
2. Run the full REMU lifecycle test with a real binary: launch, wait for ready, select device, build/install/run a sample app, confirm app stays open, stop cleanly, relaunch.
3. Add regression tests for: startup failure, slow/unavailable bridge, startup timeout, disconnection while alive, duplicate launch prevention, graceful stop, unexpected exit, repeated launch/stop, device selection and deployment routing. Some exist in `tests/remu.rs`; more needed.
4. Run `cargo fmt -- --check`, `cargo test --locked --test gui`, `scripts/verify.ps1`.
5. Document whether REMU is intended to run in its own window (current: yes) vs embedded (not implemented). Embedding would need a renderer rewrite; out of scope.
6. Clarify UX: banner and Device Manager status text now distinguish booting vs failed vs disconnected.

## Known limitations

- REMU is not embedded; it opens its own window unless `--headless`.
- Real boot acceptance not proven in this session.
- `cargo fmt --check` / clippy may fail on pre-existing files; see `.coding-progress/blockers.md`.
- `remu/` is large and untracked; do not commit unless asked.

## Suggested next commands

```powershell
Set-Location 'D:\PROJECTS\ANDROID STUDIO RUST PORT'
Test-Path .\remu\target\release\remu.exe
cargo fmt -- --check
cargo test --locked --offline --lib
cargo test --locked --offline --test gui
cargo test --locked --offline --test remu
```

## Unrelated working-tree changes preserved

- `fixtures/variants-app/products/client/src/main/res/values/strings.xml` (pre-existing user change).
- `HANDOFF-NEXT-AGENT.md`, `assets/marketing/`, `.pluto/`, `PLUTO.md` (local files).