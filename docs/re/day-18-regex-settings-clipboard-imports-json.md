# Day 18 - Fourth five-feature batch (regex, settings, clipboard, imports, JSON outline)

Five dependency-free modules from parallel subagents, wired into
`studio.rs` / `gui.rs`.

## Features

1. **Regex find & replace** (`src/regexlite.rs`) - `.*` toggle in the find bar.
   Own backtracking engine: literals, `.`, classes, anchors, `* + ?`, groups,
   alternation, `\d \w \s` and negations, case-insensitive option. Replace and
   Replace All work in regex mode too (match ranges from the engine).
2. **Editor settings** (`src/editorsettings.rs`, Ctrl+Alt+S) - font size,
   tab size and soft wrap, persisted under `editor` in the workspace settings.
   Font size now drives the editor and gutter; soft wrap switches the text
   width. Sort Lines moved to Ctrl+Alt+Shift+S to free the Android Studio
   binding.
3. **Clipboard history** (`src/cliphistory.rs`, Ctrl+Shift+V) - ring of the
   last 30 copies inside the app; copy/cut events feed it, choosing an entry
   pastes over the selection as one undo step.
4. **Optimize Imports** (`src/imports.rs`, Ctrl+Alt+O) - removes imports whose
   simple name is never used; wildcard imports are kept, Kotlin aliases and
   Java static imports use the member name.
5. **JSON outline** (`src/jsonoutline.rs`) - the Structure window now lists
   JSON keys and `[index]` array items with depth, as a token scan that cannot
   be confused by braces or colons inside strings.

## Subagent modules and their own tests

| Module | Tests |
|---|---|
| `regexlite.rs` | 16 |
| `editorsettings.rs` | 5 |
| `cliphistory.rs` | 8 |
| `imports.rs` | 7 |
| `jsonoutline.rs` | 5 |

## Verification

- Build clean, zero warnings.
- Full suite: 302 library tests plus all integration suites pass.
