# Day 7 — Bug sweep

Reviewed the model code added in days 3–6 for edge cases and fixed what was
actually wrong.

## Fixed

1. **Closed tabs came back after a restart.** `remember_tabs` saved nothing when
   the tab strip was empty, so "Close All" left the previous session's file list
   in `workspace.json`. Empty strips now remove that project's `open_files` entry
   (`forget_open_files`) without touching `last_file`.
2. **Back did not know about tab switches.** Clicking an already-open file or tab
   only changed `active_tab`. A shared `focus_tab` now records the switch (and
   marks the file recent, and persists the active file) both when a tree row
   re-selects an open file and when `open_tab` hits an existing tab.
3. **Delete-last-line caret clamped to the wrong line.** For `a\nb\n`, deleting
   line 2 left the caret on line 1 because `str::lines()` hides the trailing empty
   line. Line count is now newline count + 1, so the caret stays on the empty
   line 2; the column is clamped to that line's width.
4. **`Ctrl+/` could not uncomment `//foo`.** Toggling only recognised `// ` with a
   space, so a second press nested a new comment. It now strips `//` plus at most
   one space, and XML strips `<!--`/`-->` with optional single spaces.
5. **Duplicate-line caret could point past the new line.** Column is clamped to
   the duplicated line's width.
6. **Stale close prompt after Close Project.** `close_project` left
   `pending` pointing at a tab that no longer existed; it is now cleared.

## Added regression tests

- last-line delete keeps the caret on the empty final line;
- duplicate on a final line with no trailing newline;
- uncommenting `  //plain` and re-commenting to `  // plain`;
- switching back to an open tab is walkable with Back/Forward;
- plus the existing suite.

`cargo test`: 46 library, 6 CLI-binary, 6 CLI-integration and 23 GUI tests pass;
2 real-Gradle tests remain ignored. `cargo check --all-targets` is clean and the
release build succeeds.

## Known, not fixed (deliberate)

- Back/Forward store the destination file at line 1 for tab switches, so Back can
  land at the top of the previous file rather than the exact scroll position.
  Fixing it needs per-tab cursor memory.
- No undo/redo stack; edits are recoverable only by reverting via the close
  prompt or reloading the file.
- Logcat/device paths are unit tested but not exercised against a live device.
