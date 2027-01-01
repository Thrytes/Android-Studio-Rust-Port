# Additional native languages (`rstudio-lang-lsp`)

Shared Rust language service for Rust Studio's language-server catalog entries. One stdio LSP binary serves **75 language profiles** and generates **74 marketplace plugin manifests** (73 existing catalog IDs plus the approved new AsciiDoc ID `asciidoc-lsp`).

## Scope and honesty

This crate is **partial and lexical/structural**, not a compiler frontend. It does not claim semantic resolution, type inference, project-wide indexing or parity with Pyright, rust-analyzer, gopls, ElixirLS, HLS, clangd or other established servers.

What every profile provides:

- Tokenization with language-specific comments, strings, delimiters and identifier characters.
- Document symbols from declared declaration patterns (functions, classes, types, headings, directives, labels, etc.).
- Syntax diagnostics: unterminated block comments/strings, unbalanced delimiters where enabled, and a few language rules (for example RST title underline length).
- Hover for symbols, keywords and identifiers, labelled as lexical match when no declaration exists.
- Completion from keywords, document symbols and small language tables.
- Go to definition and references resolved by name within the **same document** only.
- Conservative formatting: CRLF to LF, trim trailing horizontal whitespace, one final newline.
- Incremental `didChange` with UTF-16 positions, stale-version rejection, multiple-document isolation, bounded document count/size, shutdown and exit.
- Workspace symbols across open documents, capped at 200 items.

External providers remain the default. `install.py` preserves an existing manifest as `plugin.external.toml` before writing a native manifest and restores it on uninstall.

## Layout

```text
native-toolchains/additional-languages/
  Cargo.toml              crate `rstudio-lang-lsp` (lib + bin)
  src/lib.rs              public API and self-check
  src/types.rs            UTF-16 positions, incremental edits, diagnostics, symbols
  src/protocol.rs         Content-Length framing and JSON-RPC helpers
  src/lexer.rs            shared tokenizer and region masking
  src/languages.rs        75 language profiles, 74 plugin specs, manifest generation
  src/engine.rs           symbols, diagnostics, hover, completion, navigation, format
  src/server.rs           stdio LSP lifecycle and request dispatch
  src/main.rs             binary entry (`--version`, `--languages`, `--plugins`, `--emit-manifests`, `--emit-bundle`, `--self-test`)
  fixtures/               75 representative source files plus README
  tests/languages.rs      unit/integration coverage across every profile
  tests/wire.py           end-to-end stdio wire and marketplace install lifecycle
  tests/measure.py        startup, memory and 53-document footprint measurement
  manifests/              74 generated per-catalog-ID manifests
  plugin.toml             generated combined bundle manifest
  install.py              standalone marketplace installer (local bundle)
```

## Build and verify

From `native-toolchains/additional-languages`:

```bash
cargo test --offline
cargo build --release --offline
./target/release/rstudio-lang-lsp.exe --self-test
./target/release/rstudio-lang-lsp.exe --emit-manifests manifests
./target/release/rstudio-lang-lsp.exe --emit-bundle plugin.toml
python tests/wire.py
python tests/measure.py
```

Latest results: **12 unit tests passed, 8 integration tests passed, 0 failed, 0 ignored**; `wire.py` passed startup/shutdown, 16 language wire samples, incremental edits, diagnostics, formatting, malformed frames and installation lifecycle for **74 manifests**; `measure.py` measured 3 launches (see `PROGRESS.md`).

Release binary: `target/release/rstudio-lang-lsp.exe`, **2,167,296 bytes**, SHA-256 `7dd50ecf99500e3a3f4c74eddc65b698dca0e931a3485fa71baae155f5d38cac`.

## Marketplace installation (standalone)

```bash
python install.py --binary target/release/rstudio-lang-lsp.exe [--home <RustStudioHome>]
python install.py --list
python install.py --disable --ids nim-lsp
python install.py --enable --ids nim-lsp
python install.py --uninstall --ids nim-lsp
```

The installer copies and self-tests the binary in `<home>/tools/bin`, then writes one `plugin.toml` per catalog ID under `<home>/plugins/<id>/`. It prints `Ready` only after the installed binary passes `--self-test`. Distribution is a **locally bundled executable**; no published release download is configured yet. Host catalog registration (`native_binary` mapping and one-click marketplace binding) is implemented and verified in `tests/native_languages.rs`; see `INTEGRATION.md`.
