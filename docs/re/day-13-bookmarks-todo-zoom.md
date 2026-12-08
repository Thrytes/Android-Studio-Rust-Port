# Day 13 - Bookmarks, TODO tool window, editor zoom

More Android Studio / IntelliJ surface, all local (no language server needed).

## What landed

- **Bookmarks** (F11 toggles, Shift+F11 lists) - `Bookmark { path, line, label }`
  in `studio.rs`; the label is the trimmed line text. Toggling on the same
  line removes it; the list is sorted by file then line and clicking an entry
  opens it. Session-scoped (not persisted to the project).
- **TODO tool window** - new `TODO` tab in the Build panel. Scans the project
  tree (same skip list as the file tree, capped at 2000 files / 500 hits /
  512 KB per file) for `TODO`, `FIXME`, `HACK`, `XXX` markers that appear
  inside comments. A small scanner ignores markers inside string literals,
  so a URL containing `//` or `XXX` is not a hit. Rescan button re-runs it.
- **Editor zoom** - Ctrl+Plus/Ctrl+Equals, Ctrl+Minus, Ctrl+0 through egui's
  zoom factor.

## Tests

- `todo_scan_finds_commented_markers_only` - comment markers found, code
  identifier and string contents skipped, block-comment continuation handled.
- `bookmark_toggles_on_the_caret_line` - add, label, remove.
- Full suite: 126 library tests plus all integration suites pass.
