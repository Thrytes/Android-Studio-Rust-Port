# Handoff - Rust Studio (Performance Changes & Studio Tasks Live Proof)

Snapshot: `2026-12-23 23:14` local, branch `main`, HEAD `f09f139` (`feat(plugins): add a built-in catalog with one-click install for 19 languages`), in sync with `origin/main`.

Workspace: `D:\PROJECTS\ANDROID STUDIO RUST PORT` (Windows, PowerShell, Rust/egui IDE `rstudio`).

## Hard rules

- **Never commit** `fixtures/variants-app/products/client/src/main/res/values/strings.xml` (pre-existing user change, +420 lines).
- **Never commit** `HANDOFF-NEXT-AGENT.md` or `assets/marketing/` (untracked local files). Use explicit `git add Cargo.toml src/gui.rs src/studio.rs`, never `git add -A`.
- Never weaken or delete assertions to make a check pass.
- Report only what a command actually showed.

## Current dirty files (performance slice — code edits complete)

| File | Diff | Summary of changes |
|---|---|---|
| `Cargo.toml` | `+10` | Adds `[profile.dev]` (`opt-level = 1`) and `[profile.dev.package."*"]` (`opt-level = 2`) so dev GUI builds redraw without unoptimized egui lag. |
| `src/studio.rs` | `+73 / -...` | Adds `LogBuffer::get(index)`; `Run.attached: bool` + `Run::is_attached()` (set in `Run::poll()` when `crate::pluginrun::vm_service_from_log(&line)` matches); `Studio.highlight_version: u64` fast-path skip in `refresh_highlight()` when path + version match; `Studio::run_is_attached()` and `Studio::periodic_repaint_interval()` (`120 ms` sync/logcat/unattached run, `250 ms` attached run), with `needs_periodic_repaint()` delegating to it. **Fixed in this session:** added `attached: false` to 3 remaining test `Run { ... }` initializers (lines `40208`, `40427`, `43226`; no other missing `Run {` initializers found in `src/` or `tests/`), and updated `refresh_highlight_tracks_edits_and_reuses_the_cache` (around line `33790`) to call `doc.record_typed_change(caret, caret)` so `doc.version` increments like real edits. |
| `src/gui.rs` | `482` changed | Adds `busy_spinner(ui)` (30 Hz cap via `request_repaint_after(33ms)` instead of `egui::Spinner`'s back-to-back redraws); `StatusFacts` + `status_facts(ui, doc)` cached in temp context data per `(path, version, caret, anchor)`; `toolbar` shows a static green dot when `running && studio.run_is_attached()` and `busy_spinner` otherwise; `build_panel` uses `ScrollArea::vertical().show_rows(...)` instead of laying out up to 2,000 rows every frame; `editor_body` caches `method_separators` per `(path, version, show_method_separators)`; adds env-gated `FrameTrace` (`RUSTUDIO_FRAME_TRACE=<file>`); `StudioApp::ui` uses `periodic_repaint_interval()` and records `FrameTrace`. **Fixed in this session:** 2 `rustfmt` diffs in `status_facts` / `status_bar`. |

## Verification status (honest)

- `cargo fmt -- --check`: **PASS** (exit 0, verified after the `src/gui.rs` formatting fixes; also first step of the interrupted `task-77` chain).
- Lib test run #1 (`task-26`): failed to compile with 3 `E0063` errors (missing `attached` field in `src/studio.rs` tests at lines `40208`, `40427`, `43226`) — **fixed**.
- Lib test run #2 (`task-48`): compiled in `6m 53s`. **7/8 passed**:
  - `studio::tests::closing_a_project_stops_a_running_build` — ok
  - `studio::tests::log_buffer_stays_bounded` — ok
  - `studio::tests::logcat_state_tracks_ps_pause_clear_and_package` — ok
  - `studio::tests::method_separator_lines_follow_the_setting` — ok
  - `studio::tests::resource_usage_and_active_workers_track_the_build_child` — ok
  - `studio::tests::cancel_stops_only_the_build_process_tree` — ok
  - `studio::tests::switching_projects_stops_a_running_build` — ok
  - `studio::tests::refresh_highlight_tracks_edits_and_reuses_the_cache` — **FAILED** (mutated `doc.text` directly without bumping `doc.version`) — **fixed** by calling `doc.record_typed_change(caret, caret)`.
  - Note: every real `Document` edit path in `src/studio.rs` (`revert`, `record_typed_change`, `record_command`, `undo`, `redo`, etc.) already bumps `self.version += 1`.
- Verification run #3 (`task-77`): **interrupted by server restart before completing.** Needs to be rerun for:
  - `refresh_highlight_tracks_edits_and_reuses_the_cache` (lib)
  - 4 focused `gui` tests (`occurrence_counter_highlights_only_the_caret_symbol`, `build_toolbar_toggle_reopens_the_collapsed_output`, `task_output_palette_action_opens_the_build_output_window`, `plugin_tools_dialog_starts_a_contributed_tool_window_and_shows_its_output`)

## Current runtime & device state

- Processes: **none** (`rust-studio`, `dart`, `flutter`, `rustc`, `cargo` are not running).
- Device: **`adb devices -l` currently shows NO devices attached.** The Redmi 6A (`dea7de7b7d29`, API 28, MIUI) was attached earlier and will need to be reconnected for the live proof.
- Plugin manifest: installed at `%APPDATA%/RustStudio/plugins/dart-flutter/plugin.toml`.
- Test Flutter app: `C:\Users\ADMIN\AppData\Local\Temp\opencode\rs-device\task_app` (Material 3 "Studio Tasks", `lib/main.dart` + `lib/task_board.dart`, package `com.example.probe_app`).
  - Good visible label to edit in `lib/task_board.dart`: line `139` (`'Plan the day. Ship one thing at a time.'`) or line `131` (`'Studio Tasks'`).
- Existing helper artifacts in `C:\Users\ADMIN\AppData\Local\Temp\opencode\rs-device\`:
  - `drive.ps1`, `click_window.ps1`, `input_window.ps1` (Win32 GUI driving helpers)
  - `trace.log` (earlier live trace showed `~30 fps` / `avg_work_ms ~4.9–5.8 ms` while spinner ran, and `4.0 fps` / `avg_work_ms ~7.5–8.8 ms` once attached)
  - `phone-before.png` (`224008` bytes, baseline pulled cleanly)

## Next steps (in order)

1. **Run remaining verification** (note: `opt-level = 1` + `CARGO_BUILD_JOBS=2` takes several minutes per compile on `src/studio.rs` and `src/gui.rs`):
   ```powershell
   Set-Location 'D:\PROJECTS\ANDROID STUDIO RUST PORT'
   cargo fmt -- --check
   if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   $env:CARGO_INCREMENTAL='0'
   $env:RUST_MIN_STACK='67108864'
   $env:CARGO_PROFILE_TEST_DEBUG='0'
   $env:CARGO_PROFILE_DEV_DEBUG='0'
   $env:CARGO_BUILD_JOBS='2'
   cargo test --locked --lib -- --test-threads=2 refresh_highlight_tracks_edits_and_reuses_the_cache
   if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   cargo test --locked --test gui -- --test-threads=2 `
     occurrence_counter_highlights_only_the_caret_symbol `
     build_toolbar_toggle_reopens_the_collapsed_output `
     task_output_palette_action_opens_the_build_output_window `
     plugin_tools_dialog_starts_a_contributed_tool_window_and_shows_its_output
   ```
   (Do not re-run the 7 lib tests that already passed unless you edit `src/studio.rs` again.)

2. **Commit & push ONLY the performance slice**:
   ```powershell
   git add Cargo.toml src/gui.rs src/studio.rs
   git commit -m "perf(gui): cap spinner repaint rate, virtualize build log, cache editor/status facts"
   git fetch origin
   git rebase --autostash origin/main
   git push origin main
   git ls-remote origin main
   git rev-parse HEAD
   ```
   Confirm `fixtures/variants-app/products/client/src/main/res/values/strings.xml`, `HANDOFF-NEXT-AGENT.md`, and `assets/marketing/` remain uncommitted.

3. **Finish the live Studio Tasks proof** (once Redmi 6A is reconnected):
   - Build `rust-studio.exe`: `cargo build --locked --bin rust-studio` (or reuse `target/debug/rust-studio.exe` if already built after edits).
   - Launch with `--open C:\Users\ADMIN\AppData\Local\Temp\opencode\rs-device\task_app` (optionally with `RUSTUDIO_FRAME_TRACE=C:\Users\ADMIN\AppData\Local\Temp\opencode\rs-device\trace.log`).
   - Select device `dea7de7b7d29`, click **Run**, wait for `com.example.probe_app` to launch and attach.
   - Open `lib/task_board.dart` inside Rust Studio, edit a visible label (e.g. line `139`), save (`Ctrl+S`), click **Hot Reload**, and confirm `Reloaded` in the Build panel.
   - Capture the phone screenshot cleanly on Windows (avoid PowerShell `exec-out > file.png`, which corrupts binary PNGs):
     ```powershell
     adb -s dea7de7b7d29 shell screencap -p /sdcard/rs_after.png
     adb -s dea7de7b7d29 pull /sdcard/rs_after.png "C:\Users\ADMIN\AppData\Local\Temp\opencode\rs-device\phone-after.png"
     adb -s dea7de7b7d29 shell rm /sdcard/rs_after.png
     ```
   - Show the phone screen image to the user.
