# Day 20 - Small-feature batch 1 (5 of 20)

Five dependency-free modules from parallel subagents, wired into the app.

## Features

1. **Live templates** (`livetemplates.rs`, Ctrl+J) - 12 Kotlin/Java templates
   (`sout`, `logd`, `toast`, `fori`, ...), prefix filter, insertion indents
   multiline bodies and leaves the caret where `$0$` was.
2. **Word statistics** (`wordstats.rs`) - status bar shows words/chars, or the
   selected character count while a selection exists.
3. **Text conversions** (`textconvert.rs`, Ctrl+Alt+Shift+C) - Base64, URL,
   hex and JSON escape/unescape on the selection or whole file, one undo step.
4. **Find in Files masks** (`filemask.rs`) - `*.kt,*.java !build/**` include /
   exclude filter applied to search results.
5. **Reopen closed tab** (`reopen.rs`, Ctrl+Shift+T) - LIFO stack, duplicate
   paths replaced, caret restored.

## Module tests

| Module | Tests |
|---|---|
| `livetemplates.rs` | 9 |
| `wordstats.rs` | 7 |
| `textconvert.rs` | 7 |
| `filemask.rs` | 11 |
| `reopen.rs` | 6 |

Plus one Studio-level reopen test. Library total after this batch: 521 tests.
