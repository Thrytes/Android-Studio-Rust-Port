# Day 16 - Second five-feature parity batch

Five more dependency-free modules written in parallel by subagents, one file
each, then wired into `studio.rs` / `gui.rs`.

## Features

1. **Diff viewer** (`src/diff.rs`) - LCS line diff with hunks and context.
   Local History entries get a `Diff` button that opens a unified +/- view
   against the current buffer. Large inputs fall back to prefix/suffix instead
   of quadratic work.
2. **Surround With** (`src/surround.rs`, Ctrl+Alt+T) - wraps the selection (or
   caret) in `if`, `try / catch`, braces, block comment or line comment; block
   templates indent the body and preserve the line's base indentation.
3. **XML formatting** (`src/xmlformat.rs`) - Ctrl+Alt+L on an XML file now
   formats locally (the Kotlin server has nothing for XML): one tag per line,
   4-space indent, text-only elements stay inline, idempotent, never panics on
   malformed input.
4. **File templates** (`src/filetemplate.rs`) - New File writes starter content:
   Kotlin/Java class with package derived from the `java`/`kotlin` source root,
   XML declaration for XML files.
5. **Go to Class** (`src/symbolindex.rs`, Ctrl+N) - local declaration index
   (classes, interfaces, enums, functions, fields) scanned from the project tree
   with the same caps as the TODO scan; case-insensitive filtering, 200 hits max.

## Subagent modules and their own tests

| Module | Tests |
|---|---|
| `diff.rs` | 8 |
| `surround.rs` | 8 |
| `xmlformat.rs` | 8 |
| `filetemplate.rs` | 5 |
| `symbolindex.rs` | 4 |

## Verification

- Build clean, zero warnings.
- Full suite: 219 library tests plus all integration suites (34 GUI, 8 CLI,
  8 LSP, 2 session, 1 terminal) pass.
- New Studio-level tests: surround wrapping, class-search indexing, and the
  earlier replace test that caught `replace_all_active` returning the count
  after a refresh (always 0) instead of the real replacement count - fixed to
  return the count from the edit.

## Honest parity note

This is parity at the level of daily workflows, not 1:1 internals. Android
Studio's intelligence lives in a multi-million-method IntelliJ/PSI platform;
the Rust port deliberately delegates (Gradle, adb, LSP) or approximates
(line scanners, local formatting). Each batch closes one more workflow gap.
