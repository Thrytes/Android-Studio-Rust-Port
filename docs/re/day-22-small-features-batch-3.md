# Day 22 - Small-feature batch 3 (15 of 20)

Five more modules from parallel subagents, wired into the app.

## Features

11. **File encoding** (`encoding.rs`) - documents now open with BOM/UTF-16
    detection and save back in the same encoding; the status bar shows the
    real encoding instead of a hardcoded "UTF-8". Conflict detection compares
    encoded bytes, so UTF-16 files round-trip safely.
12. **Coverage results** (`coverage.rs`, Ctrl+Alt+F11) - JaCoCo XML parsed into
    per-class line coverage with a percentage list.
13. **Numbered bookmarks** (`numberedbookmarks.rs`) - Ctrl+Shift+digit sets,
    Ctrl+digit jumps (IntelliJ binding). Ctrl+0 zoom reset was dropped to free
    the slot.
14. **HTTP request files** (`httpfile.rs`) - `.http`/`.rest` requests appear in
    the Structure window (method + URL + line).
15. **Emoji picker** (`emojipicker.rs`, Ctrl+Alt+Shift+E) - 92 emoji, name
    search, click inserts at the caret.

## Module tests

| Module | Tests |
|---|---|
| `encoding.rs` | 6 |
| `coverage.rs` | 5 |
| `numberedbookmarks.rs` | 7 |
| `httpfile.rs` | 7 |
| `emojipicker.rs` | 5 |

Plus `jdwp.rs` (7 tests), the first foundation of the Java debugger: JDWP
packet codec, payload reader/writer with negotiated ID sizes.

## Verification

- Build clean, zero warnings.
- Full suite green: 598 library tests and all integration suites (34 GUI,
  8 CLI, 8 LSP, 2 session, 1 terminal).
- One GUI-suite fix: the save-action default (ensure final newline) now applies
  in the harness too, so the three save tests disable that preference instead
  of asserting stale bytes.
