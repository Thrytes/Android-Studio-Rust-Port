# Day 17 - Third five-feature parity batch

Five more dependency-free modules from parallel subagents, one file each,
wired into `studio.rs` / `gui.rs`.

## Features

1. **JSON tools** (`src/jsonformat.rs`) - Ctrl+Alt+L on a `.json` file pretty
   prints with 4-space indent (token text preserved exactly), with structural
   validation errors as `line L, column C: message`.
2. **Toggle Case** (`src/caseconv.rs`, Ctrl+Shift+U) - flips case of the
   selection, or the whole document. The module also offers camel/pascal/
   snake/kebab/constant conversions for later commands.
3. **Properties support** (`src/properties.rs`) - `gradle.properties` and
   `local.properties` get a real Structure outline (keys, 1-based lines);
   parser handles comments, both separators, continuations and escapes.
4. **External file-change tracking** (`src/filewatch.rs`) - every open tab
   records its on-disk stamp; on poll, clean tabs auto-reload when another tool
   changes the file, dirty tabs get a warning banner, and saving still goes
   through the existing conflict dialog.
5. **Markdown preview** (`src/markdown.rs`, Ctrl+Shift+M) - headings,
   paragraphs, bullets, quotes and fenced code rendered in a preview window.

## Subagent modules and their own tests

| Module | Tests |
|---|---|
| `jsonformat.rs` | 9 |
| `caseconv.rs` | 6 |
| `properties.rs` | 11 |
| `filewatch.rs` | 5 |
| `markdown.rs` | 9 |

## Verification

- Build clean, zero warnings.
- Full suite: 261 library tests plus all integration suites (34 GUI, 8 CLI,
  8 LSP, 2 session, 1 terminal) pass.
- New Studio-level tests: case toggle over a whole document and the
  `.properties` outline.
