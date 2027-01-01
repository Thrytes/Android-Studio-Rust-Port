# Kotlin + Compose — host integration

## How the host consumes this plugin

1. Copy `plugin.toml` to `%APPDATA%\RustStudio\plugins\rstudio-kotlin\plugin.toml`.
2. Build the executable (`cargo build --release --offline` in this folder).
3. Copy `target\release\rstudio-kotlin-lsp.exe` to
   `%APPDATA%\RustStudio\tools\bin\rstudio-kotlin-lsp.exe` (or on PATH).
4. Restart Studio. The manifest declares `[contributes.lsp.kotlin]` for the
   `.kt`/`.kts` suffixes; `Studio::plugin_lsp_for` routes Kotlin documents to
   the binary.

## Sync semantics

- `textDocumentSync: 2` (incremental). The server accepts ranged
  `contentChanges` with `start`/`end`/`text` and full-text replacements from
  older clients; both are applied.
- Stale versions are dropped (`version <= existing_version` is ignored) for
  both `didOpen` and `didChange`.
- `publishDiagnostics` follows accepted opens/changes; `didClose` publishes an
  empty diagnostic set.
- Methods served (initialize, initialized, didOpen, didChange, didClose,
  documentSymbol, definition, hover, completion, references, codeLens,
  shutdown, exit).

## Notes

- The host currently does not have a Kotlin plugin registered in
  `src/studio.rs` — this is wiring for the host, not a behavior of the host.
  Do not modify `src/studio.rs`/`src/lib.rs`/`src/gui.rs` to force a launch;
  the shared crate remains the source of truth.
- The binary uses only the toolchain's canonical sources — no duplicated
  implementation.
