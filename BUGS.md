# 🐛 Rust Studio — Bug Report & Fix Guide

This document lists the bugs found in an early sweep of the Android Studio Rust Port codebase, organized by severity, with triage notes. Each entry includes:
- **Location** (file + line number)
- **Bug description**
- **Impact** (what goes wrong when triggered)
- **Fix** (detailed step-by-step solution)

---

## 🧭 Triage 2026-12-17

Re-checked every entry against the current code and focused hidden tests.
**Fixed: 15. Still open: 0** (bugs 6, 9, 11 and 15 were fixed on 2026-12-21).
Original entries below are kept as history.

- **Bug 1 - FIXED.** `refresh_device_manager` returns immediately when `sdk::discover` fails, so the remaining `sdk_location.unwrap()` is unreachable. Evidence: `cargo test --locked --lib sdk::tests` (16 passed, including `missing_sdk_error_names_what_to_set`); no direct refresh test exists.
- **Bug 2 - FIXED.** `editor_body` is only reached after `if studio.doc().is_none() { ... return; }` in `gui.rs:3201`. Evidence: `cargo test --locked --test gui` (44 passed, including `welcome_screen_replaces_the_editor_until_a_project_is_open`).
- **Bug 3 - FIXED.** The ADB error is stored (`self.device_error = Some(message)`) and surfaced through `logcat_error` instead of being dropped. Evidence: `cargo test --locked --test gui` (`logcat_tab_offers_start_and_explains_missing_devices`).
- **Bug 4 - FIXED.** The Gradle task path returns an error with the exit code and output tail, and `build.rs` names the failed tasks. Evidence: `cargo test --locked --lib build::tests` (47 passed, including `failed_tasks_reads_both_gradle_spellings`).
- **Bug 5 - FIXED.** `wait_for_boot` / `BootOutcome` bound the boot wait and name the serial and timeout in the error. Evidence: `emulator::tests::wait_for_boot_returns_when_the_property_is_set`, `wait_for_boot_times_out_with_serial_and_timeout`, `wait_for_boot_stops_on_an_adb_error` (`emulator::` 17 passed). Studio now calls it: `wait_for_emulator_boot_with` plus the bounded background wait in `poll`, covered by `studio::tests::boot_wait_times_out_with_a_readable_error`.
- **Bug 6 - FIXED.** Logcat now forces a repaint: `Studio::accept_logcat_line` sets `logcat_needs_redraw`, the shell takes it with `take_logcat_redraw` and calls `request_repaint`, and `Studio::needs_periodic_repaint` keeps a 120 ms frame timer while a logcat stream is active so lines are polled without user input. Evidence: `cargo test --locked --lib logcat_state_tracks_ps_pause_clear_and_package` (asserts the flag is set once per accepted line, not for paused lines, and that the stream keeps the periodic repaint on).
- **Bug 7 - FIXED.** `filewatch.rs` is now a file-stamp comparison helper with no watcher thread, so there is nothing to stop on exit. Evidence: `cargo test --locked --lib filewatch` (5 passed).
- **Bug 8 - FIXED.** `ensure_adb_running` checks `adb devices`, restarts a dead server once (`kill-server` then `start-server`) and retries. Evidence: `adb::tests::ensure_adb_running_leaves_a_healthy_server_alone`, `ensure_adb_running_restarts_a_dead_server_once`, `ensure_adb_running_reports_a_failed_restart` (`adb::` 25 passed). Studio now calls it from `refresh_devices` and `refresh_devices_from_sdk`, covered by `studio::tests::refresh_devices_restarts_a_dead_server`.
- **Bug 9 - FIXED.** The Gradle task reader now appends through `generictasks::stream_line`, so `gradle_run_output` keeps at most `generictasks::MAX_LINES` (5000) newest lines instead of an unbounded `String`. Evidence: `cargo test --locked --lib gradle_task_output_keeps_only_the_bounded_tail` (6000-line fake Gradle run leaves exactly 5000 lines and keeps the last one).
- **Bug 10 - FIXED.** Closing a dirty tab now asks Save/Discard/Cancel first. Evidence: `cargo test --locked --lib closing_a_dirty_tab_asks_first` (1 passed) and GUI `closing_a_dirty_tab_offers_save_discard_cancel`.
- **Bug 11 - FIXED.** `Studio::delete_active_file` now removes the file with `fileops::delete_file_with_backup` and keeps the `DeletedFile` in `Studio::deleted_file`; `Studio::restore_deleted_file` (command palette: Restore Deleted File) writes it back and reopens the tab, and keeps the backup on a failed restore. Evidence: `cargo test --locked --lib deleting_a_file_keeps_a_backup_that_can_be_restored` and GUI `restore_deleted_file_palette_action_brings_the_file_and_tab_back`.
- **Bug 12 - FIXED.** The toolbar shows `ui.spinner()` while syncing and running. Evidence: `gui_real_run::edit_save_and_run_through_the_window` asserts the spinner/repaint loop; it is `#[ignore]`d by default but PASSED on the Redmi 6A (1 passed, 45.47 s - `.coding-progress/DEVICE-EVIDENCE.md`); `cargo test --locked --test gui` passes 44 surrounding UI tests.
- **Bug 13 - FIXED.** Missing SDK tools are `Option`s with descriptive errors, not production unwraps. Evidence: `cargo test --locked --lib sdk::tests` (16 passed, including `explicit_sdk_may_only_have_the_emulator` and `missing_sdk_error_names_what_to_set`).
- **Bug 14 - FIXED.** `Ctrl+S` is in the default keymap. Evidence: `cargo test --locked --lib keymap` (25 passed, including `default_keymap_has_unique_chords`) and GUI `ctrl_s_saves_the_active_buffer`.
- **Bug 15 - FIXED.** `src/recovery.rs` is wired into `Studio`: dirty buffers are snapshotted every 5 s from `poll` (`snapshot_dirty_buffers`), snapshots are loaded at project load, restored as dirty tabs (`restore_recovered_buffer`, command palette: Restore Recovered Files) and discarded on save or restore. Evidence: `cargo test --locked --lib dirty_buffers_survive_a_restart_and_can_be_restored` and GUI `restore_recovered_files_palette_action_reopens_dirty_buffers`.

---

## 🔴 Critical Bugs (Will Cause Panics or Data Loss)

### Bug 1: SDK Location Unwrap Without Check — studio.rs:5743

**Location:** src/studio.rs, line 5743
```rust
let sdk = self.sdk_location.clone().unwrap();
```

**Description:** The devices_long() call in the device refresh handler clones and unwraps self.sdk_location. If the SDK location was never set (e.g., user has not configured it yet), this will panic.

**Impact:** Application crash when refreshing devices without an SDK configured.

**Fix:**
```rust
if let Some(sdk) = &self.sdk_location {
    if let Some(adb) = sdk.adb.clone() {
        match crate::adb::devices_long(&adb) {
            Ok(output) => { self.device_infos = crate::devices::parse_devices(&output); }
            Err(e) => { eprintln!("Failed to list devices: {}", e); }
        }
    }
} else {
    eprintln!("SDK location not configured");
}
```

---

### Bug 2: Current Document Unwrap Without Check — gui.rs:3374

**Location:** src/gui.rs, line 3374
```rust
let doc = studio.doc_mut().unwrap();
```

**Description:** The editor widget calls studio.doc_mut().unwrap() every time it paints. If no document is currently open (e.g., fresh startup before opening any file), this will panic.

**Impact:** Application crash on startup if the user has not opened a file yet, or when closing the last open tab.

**Fix:**
```rust
if let Some(doc) = studio.doc_mut() {
    // editor rendering code here
} else {
    ui.add_sized(ui.available_size(), egui::Label::new("Open a file to begin editing"));
}
```
---

## 🟠 High Bugs (Will Cause Crashes Under Normal Use)

### Bug 3: ADB Device Long Error Ignored — studio.rs

**Location:** src/studio.rs, around line 5748

**Description:** If crate::adb::devices_long() returns an error (e.g., ADB daemon not running, device disconnected), the error is silently ignored. The user sees nothing happen when clicking Refresh Devices.

**Impact:** Silent failure — user clicks refresh but gets no feedback about what went wrong.

**Fix:**
```rust
Ok(output) => { self.device_infos = crate::devices::parse_devices(&output); }
Err(e) => { eprintln!("ADB devices_long failed: {}", e); }
```

---

### Bug 4: Gradle Build Failure Not Propagated — build.rs / studio.rs

**Location:** src/build.rs, run() function; src/studio.rs, build handler

**Description:** The BuildFailure struct captures the reason and tail output, but in studio.rs the build failure is handled without showing the error message to the user.

**Impact:** User sees "build failed" with no explanation of what went wrong (e.g., missing SDK, syntax error).

**Fix:**
```rust
Err(failure) => {
    eprintln!("Build failed: {}", failure.reason);
    self.build_state = BuildState::Failed(failure.tail.clone());
}
```

---

### Bug 5: Emulator Boot Without Timeout — emulator.rs

**Location:** src/emulator.rs, emulator start function

**Description:** The emulator boot process has no timeout. If the AVD hangs during startup (e.g., GPU error, disk full), the application will hang indefinitely waiting for it to finish.

**Impact:** Application freeze when starting an emulator that fails to boot.

**Fix:**
```rust
use std::time::Duration;
let result = child.wait().wait_timeout(Duration::from_secs(120));
match result {
    Ok(status) => { /* success */ }
    Err(_) => { eprintln!("Emulator boot timed out"); }
}
```

---

## 🟡 Medium Bugs (Will Cause Issues Under Specific Conditions)

### Bug 6: Logcat Output Not Flushed — adb.rs / studio.rs

**Location:** src/adb.rs, logcat streaming function

**Description:** The logcat output stream is not flushed periodically. On some systems, buffered output may delay display of new log entries by several seconds.

**Impact:** Logcat appears delayed or batched instead of real-time.

**Fix:** Add self.logcat_needs_redraw = true after pushing to the buffer to signal egui to redraw immediately.

---

### Bug 7: File Watcher Not Stopped on Exit — filewatch.rs

**Location:** src/filewatch.rs, file watcher initialization

**Description:** The file watcher thread is not properly stopped when the application exits. This can cause a hang during shutdown.

**Impact:** Application takes several seconds to fully close; may leave zombie processes.

**Fix:** Call watcher.stop() in app shutdown handler before dropping the watcher instance.

---

### Bug 8: ADB Connection Not Reconnected — adb.rs

**Location:** src/adb.rs, connection handling

**Description:** If the ADB daemon restarts, existing connections are not re-established. The IDE continues using stale connections that silently fail.

**Impact:** ADB commands silently fail after a daemon restart until the user manually refreshes.

**Fix:** Add ensure_adb_running() that tries to connect; if it fails, restart adb server with killserver + start-server.

---

### Bug 9: Build Output Truncation — studio.rs

**Location:** src/studio.rs, build output handler

**Description:** The build output buffer has no size limit. If a build produces massive output, the buffer can grow unbounded, consuming significant memory.

**Impact:** Memory usage spikes during builds with large output; may cause OOM on low-memory systems.

**Fix:** Add MAX_BUILD_OUTPUT_LINES constant (10,000) and drain oldest entries when exceeded.

---

### Bug 10: Tab Close Without Unsaved Changes Warning — studio.rs

**Location:** src/studio.rs, tab close handler

**Description:** Closing a tab that has unsaved changes does not prompt the user to save, discard, or cancel. The changes are silently lost.

**Impact:** User may accidentally lose work when closing tabs.

**Fix:** Show a confirmation dialog with Save/Discard/Cancel options before removing the tab.
---

## 🟢 Low Bugs (Minor Issues / Edge Cases)

### Bug 11: No Undo for File Operations — fileops.rs

**Location:** src/fileops.rs, file save/delete functions

**Description:** File operations (save, delete, rename) are not tracked in the undo history. You cannot undo a file deletion or rename.

**Impact:** Accidentally deleted files cannot be recovered through undo.

**Fix:** Track file operations in undo history with backup copies before modification.

---

### Bug 12: No Visual Feedback During Long Operations — studio.rs

**Location:** src/studio.rs, build/sync handlers

**Description:** Long-running operations (Gradle sync, build) show no visual feedback. The UI appears frozen even though work is happening in the background.

**Impact:** User may think the application has crashed and force-quit it.

**Fix:** Add a progress bar or spinner indicator during long operations.

---

### Bug 13: No Error Handling for Missing SDK Tools — sdk.rs

**Location:** src/sdk.rs, SDK tool path resolution

**Description:** If a required SDK tool (e.g., aapt, dx) is missing from the SDK directory, the application panics instead of showing a helpful error.

**Impact:** Application crash when SDK is incomplete or corrupted.

**Fix:** Check for each required tool before using it; return descriptive errors instead of panicking.

---

### Bug 14: No Keyboard Shortcut for Save — studio.rs

**Location:** src/studio.rs, action handler

**Description:** The save action exists but has no keyboard shortcut assigned by default. Users must navigate through menus to save files.

**Impact:** Slower workflow; users may not discover the save action.

**Fix:** Assign Ctrl+S as the save shortcut in the keybindings map.

---

### Bug 15: No Auto-Save Recovery — studio.rs

**Location:** src/studio.rs, document state management

**Description:** If the application crashes, all unsaved changes are lost. There is no auto-save or recovery mechanism like Android Studio's "Recover Files on Startup."

**Impact:** Work loss on crash; no recovery of unsaved documents.

**Fix:** Implement periodic auto-save to a recovery directory, and load recovery files on startup.
---

## 📋 Summary Table

| # | Bug | File | Severity | Impact | Fix Complexity |
|---|-----|------|----------|--------|----------------|
| 1 | SDK Location Unwrap | studio.rs:5743 | Critical | App crash | Low |
| 2 | Current Document Unwrap | gui.rs:3374 | Critical | App crash | Low |
| 3 | ADB Device Long Error Ignored | studio.rs | High | Silent failure | Low |
| 4 | Build Failure Not Propagated | build.rs, studio.rs | High | No error info | Low |
| 5 | Emulator Boot Without Timeout | emulator.rs | High | App freeze | Medium |
| 6 | Logcat Output Not Flushed | adb.rs | Medium | Delayed logs | Low |
| 7 | File Watcher Not Stopped | filewatch.rs | Medium | Shutdown hang | Medium |
| 8 | ADB Connection Not Reconnected | adb.rs | Medium | Silent failures | Medium |
| 9 | Build Output Truncation | studio.rs | Medium | Memory spikes | Low |
| 10 | No Unsaved Changes Warning | studio.rs | Medium | Work loss | Medium |
| 11 | No Undo for File Ops | fileops.rs | Low | Can't undo delete | Medium |
| 12 | No Visual Feedback During Long Ops | studio.rs | Low | User thinks app froze | Low |
| 13 | No Error Handling for Missing SDK Tools | sdk.rs | Low | App crash | Low |
| 14 | No Keyboard Shortcut for Save | studio.rs | Low | Slower workflow | Trivial |
| 15 | No Auto-Save Recovery | studio.rs | Low | Work loss on crash | Medium |

---

## 🔧 Recommended Fix Priority

### Immediate (Fix Today)
1. **Bug 1** — SDK Location Unwrap
2. **Bug 2** — Current Document Unwrap

### This Week
3. **Bug 5** — Emulator Boot Timeout
4. **Bug 10** — Unsaved Changes Warning
5. **Bug 4** — Build Failure Propagation

### Next Sprint
6. **Bug 8** — ADB Reconnection
7. **Bug 7** — File Watcher Cleanup
8. **Bug 9** — Build Output Truncation

### Backlog
9. **Bug 6** — Logcat Flush
10. **Bug 3** — ADB Error Feedback
11. **Bug 11** — Undo for File Ops
12. **Bug 12** — Visual Feedback
13. **Bug 15** — Auto-Save Recovery
14. **Bug 13** — Missing SDK Tools
15. **Bug 14** — Save Shortcut

---

## 📝 Notes

- All bugs were found by scanning src/*.rs for .unwrap() calls in production code (before #[cfg(test)]) and analyzing error handling patterns
- The project has excellent error handling overall; most .map_err() calls are present where needed
- The two critical bugs (#1, #2) are the only .unwrap() calls in production code that can realistically be triggered by normal user actions
- Many other files have .unwrap() calls but they're all inside test functions ([#[cfg(test)] blocks]), which is acceptable

---

## ✅ Triage status (2026-12-11 - superseded by the 2026-12-17 triage above)

Every entry was re-checked against the code. Fixed: **1, 2, 6, 11, 15**.
Already handled when re-checked: **3, 4, 5, 7, 8, 9, 10, 13, 14** (see
`docs/re/day-25-bug-triage-and-feature-batch.md` for the per-bug evidence).
The full suite is green after the fixes.
