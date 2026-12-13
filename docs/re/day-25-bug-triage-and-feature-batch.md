# Day 25 - bug report triage and feature batch

Source docs: `BUGS.md` and `FEATURES.md` at the repo root.

## BUGS.md - what was real

Each entry was checked against the code before touching it; the report was
produced by a scanner, so several entries described code that no longer exists.

Fixed in this pass:

- **Bug 1** (`studio.rs`, `refresh_device_manager`): the `sdk_location`
  unwrap became a `let ... else`, which reports "Android SDK location not
  configured" instead of panicking.
- **Bug 2** (`gui.rs`, `editor_body`): the `doc_mut().unwrap()` became a
  `let ... else` that shows "Open a file to begin editing". The block still
  returns a tuple, so the rest of the editor code is unchanged.
- **Bug 6** (logcat latency): the window only requested repaints while a
  build/sync ran. `Studio::logcat_running()` is now part of the repaint
  condition, so streamed lines appear immediately.
- **Bug 11** (no undo for file deletion): `fileops` gained
  `delete_file_with_backup` / `restore_deleted_file` (safety checks shared
  with `delete_file`), and `Studio::undo_file_delete()` restores the newest
  deleted file. Ctrl+Alt+Z triggers it; the delete dialog now says so.
- **Bug 15** (no crash recovery): new std-only `recovery` module. Dirty
  buffers are snapshotted every 30 s to
  `%APPDATA%\RustStudio\recovery\<project hash>`, a successful save discards
  the snapshot, and a recovered session offers Restore/Discard in a dialog.

Already handled by the code, left untouched:

- **Bug 3**: the `devices_long` error sets `device_error`.
- **Bug 4**: the CLI prints the failure reason and tail; the GUI also lists
  located errors under the header.
- **Bug 5**: emulator boot never blocks - `emulator.rs` is an event-driven
  state machine fed by `try_wait`.
- **Bug 7**: `filewatch.rs` has no watcher thread at all; it polls metadata.
- **Bug 8**: adb is spawned per command, so there is no long-lived connection
  to go stale.
- **Bug 9**: `LogBuffer` is capped at 4 000 lines / 512 KiB.
- **Bug 10**: `request_close_tab` already prompts Save/Discard/Cancel.
- **Bug 13**: `sdk.rs` has no production unwraps (all in tests).
- **Bug 14**: Ctrl+S is wired.

## FEATURES.md - implemented

- **#1 Rust syntax highlighting**: the keyword scanner in `highlight.rs` is
  now generic (`code(text, font, keywords)`); `.rs` files use a Rust keyword
  list.
- **#2 Fold regions**: new std-only `foldregions` module (brace blocks, XML
  elements, block comments, import groups).
- **#3 Project-wide replace**: Find in Files gained a replacement field, a
  per-file preview and Replace All; open buffers are saved through the normal
  encoding-aware path, and the search re-runs afterwards.
- **#4 Rename file**: `fileops::rename_file` (same escape checks as delete),
  the F2 dialog, and the tab/history follow the new path.
- **#5 Logcat filter**: the text filter and level selector already existed.
- **#6 Import organisation**: already existed (Optimize Imports).
- **#7 Build output filter**: a filter field in the Build window header.
- **#8/#16/#19 Editor settings**: line-number toggle, current-line highlight,
  format on save, all persisted in `workspace.json`.
- **#9 Keymap editor**: new std-only `keymap` module, a Keymap dialog
  (rebind/reset/export/import), persisted, and the main shortcuts now
  dispatch through it.
- **#10 Format on save**: `save_active` runs the formatter first and only
  reports errors as a banner (a broken document must never block the save).
- **#11 Gutter markers**: breakpoint dots already existed; numbered
  bookmarks now draw an accent bar and colour the line number.
- **#12 Smart indent**: Enter keeps the line's indentation, adds a level
  after an opening bracket, and splits matched brackets.
- **#13/#17/#18 Build feedback**: running builds show a spinner; logcat
  already had its clear button and now keeps the window repainting.
- **#14 Encoding**: detection and the status-bar label already existed.
- **#15 Recent files**: already existed.
- **E Database Inspector**: `sqlitefile` (read-only SQLite parser) plus a
  device read through `adb run-as` and a table browser window.
- **F Profiler**: `profilerdata` parsers plus a CPU/Memory/Frames window
  that refreshes from `dumpsys` while open.
- **D Debugger event loop**: delegated work on `debugger.rs` and
  `debugger_client.rs` for the JDWP event loop.

Remaining FEATURES.md items: code-folding gutter wiring, terminal command
palette, new-project template selector, and the debugger's UI panel.

## Verification

`cargo test -j 1`: library suite and every integration suite green
(real-SDK tests stay `#[ignore]`d).
