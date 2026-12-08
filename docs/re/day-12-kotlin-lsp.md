# Day 12 - Kotlin LSP boundary (Milestone 0)

Goal: get IntelliJ-grade Kotlin intelligence without the Android Studio IDE
shell. The engine is `Kotlin/kotlin-lsp`: JetBrains' official Kotlin language
server, built on the IntelliJ IDEA Kotlin plugin and exposed over LSP.

## What landed

- `src/lsp.rs` - minimal LSP client over a child process's stdio:
  Content-Length framing, initialize handshake, full-text document sync,
  published diagnostics, go-to-definition. Reader thread dispatches responses,
  diagnostics notifications, and answers server requests so the server never
  blocks. Lines/columns are 0-based LSP positions; columns count UTF-16 units.
- `src/kotlin_lsp.rs` - locates the server (explicit path, `RUSTUDIO_KOTLIN_LSP`
  binary or install dir, `kotlin-lsp` on PATH) and starts it.
- `studio.rs` - lazily starts the server for the first Kotlin file, forwards
  open/change events, exposes per-file diagnostics, and falls back to LSP
  go-to-definition when the local `@string`/`R.string` resolver finds nothing.
- `gui.rs` - gutter line numbers colored by worst severity, diagnostics counts
  and LSP status in the status bar; LSP diagnostics merged into the Problems tab.
- `src/bin/fake_lsp.rs` + `tests/lsp.rs` - JVM-free stand-in proving handshake,
  diagnostics delivery, definition, hover, references and formatting.

## Slice 2 - more IntelliJ actions on the same boundary

- **Quick Documentation** (F1) - `textDocument/hover`, shown in a popup.
- **Find Usages** (Alt+F7) - `textDocument/references`, listed in a chooser that
  jumps to the chosen location.
- **Reformat Code** (Ctrl+Alt+L) - `textDocument/formatting`, edits applied from
  the end backwards as one undo step, then pushed back to the server.

## Slice 3 - completion

- **Code Completion** (Ctrl+Space) - `textDocument/completion`, popup list with
  Up/Down navigation and Enter/Tab to accept. Uses the server's exact
  `textEdit` range when supplied, otherwise replaces the identifier prefix
  before the caret. Accepted completion is one undo step and re-syncs the file.
- Supports both response shapes: `CompletionList.items` and a bare array, and
  both `TextEdit` and `InsertReplaceEdit` edit ranges.

## Slice 4 - quick fixes

- **Quick Fixes / Intentions** (Alt+Enter) - `textDocument/codeAction` with the
  diagnostics at the caret; chooser lists actions. Workspace edits apply to open
  buffers as one undo step each and to closed files atomically on disk; server
  commands run through `workspace/executeCommand`.

## Slice 5 - rename

- **Rename Symbol** (Shift+F6) - `textDocument/rename` with the typed name, then
  the returned workspace edit is applied across every affected file through the
  same undoable path as quick fixes.

## Slice 6 - parameter info

- **Parameter Info** (Ctrl+P) - `textDocument/signatureHelp`, showing the active
  overload and parameter index.

## Slice 7 - incremental sync

- When the server advertises `textDocumentSync.change = 2`, `didChange` sends
  only the smallest changed range (computed from the previously sent text,
  UTF-16 positions) instead of the whole document. Full sync stays the
  fallback for servers that ask for it.

## Slice 8 - outline and symbol search

- **Structure tool window from the server** - `textDocument/documentSymbol`
  feeds the existing outline when Kotlin LSP is running; the local
  line-oriented parser remains the fallback.
- **Go to Symbol** (Ctrl+Alt+Shift+N) - `workspace/symbol`, query with Enter,
  arrow keys to move, Enter to open the selected hit (reuses the go-to-file
  dialog conventions).
- **Inline diagnostic underlines** - drawn under each diagnostic range using
  the laid-out galley's cursor positions, one segment per row, colored by
  severity and capped per range so a huge diagnostic cannot stall a frame.


## Enable

The integration is opt-in so tests and CLI runs never spawn a JVM:

```powershell
$env:RUSTUDIO_KOTLIN_LSP = "C:\path\to\kotlin-lsp"      # or install dir
cargo run --bin rust-studio
```

The server is JVM-based; a JDK 21+ (Android Studio's bundled JBR works) must be
available. Without the variable the editor behaves exactly as before.

## Limits of this slice

- Full-text sync (no incremental ranges yet).
- Definition, hover, references and formatting run on the UI thread with a
  10 s timeout; the first call after indexing can be slow.
- Only Kotlin files are synced; XML/Java keep the local resolver.
- Diagnostics shown in gutter/status/Problems; inline squiggles and quick fixes
  come later.
