# Day 23 - Small-feature batch 4 (20 of 20)

The last five small features. All twenty are now in.

## Features

16. **Filter lines** (`linefilter.rs`, Ctrl+Alt+Shift+L) - keep or remove
    lines containing a query, over the selection or the whole file.
17. **Selection highlighting** (`selectionhighlight.rs`) - status bar shows
    the occurrence count of the identifier under the caret (capped for very
    large files).
18. **Markdown export** (`markdownexport.rs`, Ctrl+Alt+Shift+M) - converts the
    active Markdown file to HTML beside it and opens the result.
19. **Terminal history** (`terminalhistory.rs`) - Up/Down recall of commands
    typed in the Terminal tab.
20. **Bracket matching** (`bracketmatch.rs`) - the matching bracket under the
    caret is underlined with the same painter as diagnostics.

## Module tests

| Module | Tests |
|---|---|
| `linefilter.rs` | 8 |
| `selectionhighlight.rs` | 10 |
| `markdownexport.rs` | 10 |
| `terminalhistory.rs` | 10 |
| `bracketmatch.rs` | 10 |

## Big-feature foundations also landed

- `jdwp.rs` - JDWP packet codec and payload reader/writer (7 tests): the wire
  layer for the Java debugger.
- `xmlattr.rs` - XML start-tag element scan and attribute source-range editing
  (8 tests): the core of the Design panel's "change only this attribute".

## Verification

- Build clean, zero warnings.
- Full suite: 654 library tests plus all integration suites (34 GUI, 8 CLI,
  8 LSP, 2 session, 1 terminal) pass.
