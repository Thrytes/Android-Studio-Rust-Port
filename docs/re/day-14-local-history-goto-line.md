# Day 14 - Local History and Go to Line

## Local History

IntelliJ-style revisions without a server.

- Stored under `%APPDATA%\RustStudio\local-history\<file-name>-<path hash>\<stamp>.txt`.
- A snapshot is written before a save replaces the previous disk version, and
  before a conflict resolution overwrites the disk or reloads it (the reload
  case keeps the unsaved buffer text).
- Ctrl+Alt+H lists the active file's revisions newest first; choosing one
  restores it into the buffer as a single undo step.
- Retention: newest 50 revisions per file, pruned on every snapshot.
- Timestamps are formatted as UTC without a date-time dependency.

## Go to Line

Ctrl+G opens a small dialog; the typed line is clamped to the file, then the
existing `open_at_line` reveals it.

## Tests

- `history_snapshots_are_listed_newest_first_and_pruned` - round trip, per-file
  isolation, retention cap.
- `timestamps_render_utc` - epoch and a known 2026 instant.
- `goto_line_clamps_to_the_file` - exact line and past-the-end clamp.
- Full suite: 129 library tests plus all integration suites pass.

A bug found by the retention test: snapshot names are `<stamp>.txt`, so the
stamp parser had to split on `.` as well as `-`; splitting only on `-` silently
dropped every entry.
