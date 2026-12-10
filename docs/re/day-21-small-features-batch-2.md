# Day 21 - Small-feature batch 2 (10 of 20)

Five more dependency-free modules from parallel subagents, wired into the app.

## Features

6. **Scratch files** (`scratch.rs`, Ctrl+Alt+Shift+Insert) - throwaway buffers
   stored under `%APPDATA%\RustStudio\scratch`, unique monotonic names, opened
   as normal tabs outside the project.
7. **Save actions** (`saveactions.rs`) - trim trailing whitespace, ensure a
   final newline, collapse trailing blank lines; toggles in Settings. Applied
   only when the save can actually proceed, so a refused save never mutates
   the buffer.
8. **Color markers** (`colormarker.rs`) - gutter swatches next to `#RGB`,
   `#RRGGBB`, `#AARRGGBB` and `0x...` color literals, like Android Studio.
9. **Path actions** (`pathactions.rs`) - Ctrl+Shift+C copies `File.kt:12:5`,
   Ctrl+Alt+Shift+X reveals the active file in the OS file manager.
10. **Git blame** (`gitblame.rs`, Ctrl+Alt+B) - background `git blame
    --line-porcelain`, per-line author and summary in a dialog.

## Module tests

| Module | Tests |
|---|---|
| `scratch.rs` | 9 |
| `saveactions.rs` | 9 |
| `colormarker.rs` | 7 |
| `pathactions.rs` | 7 |
| `gitblame.rs` | 7 |

Library total after this batch: 560 tests.

## Notes

- The save-action conflict interaction was caught by the existing
  `a_conflicted_save_blocks_run_and_keeps_the_buffer_dirty` test: the first
  version cleaned the buffer before discovering the conflict. Fixed by
  pre-checking the disk state and skipping cleanup when the save will be
  refused.
- The GUI Find in Files test needed an explicit first-field selector after the
  new Mask row added a second TextInput.
