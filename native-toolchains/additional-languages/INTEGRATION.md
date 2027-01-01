# Integration request — additional native languages

**Status 2026-12-30: COMPLETED (expanded to 74 manifests).** All 74
generated manifests (the original 52 plus the 22 remaining catalog language
servers: `rust-analyzer`, `clangd`, `java-lsp`, `kotlin-lsp`, `lua-lsp`,
`yaml-lsp`, `json-lsp`, `html-lsp`, `css-lsp`, `shellscript-lsp`, `sql-lsp`,
`toml-lsp`, `xml-lsp`, `markdown-lsp`, `graphql-lsp`, `protobuf-lsp`,
`terraform-lsp`, `dockerfile-lsp`, `cmake-lsp`, `luau-lsp`, `starlark-lsp`,
`wgsl-lsp`) are wired into the Rust Studio catalog/marketplace
(`src/plugincatalog.rs`, `src/plugincatalog_data.rs`), install path
(`src/studio.rs`, `src/mcp/tools_plugin.rs`), uninstall path
(`src/plugininstall.rs`), and manifest-filetypes routing (`src/pluginlsp.rs`
already prefers declared filetypes). The bundled executable lives at
`native-toolchains/additional-languages/dist/rstudio-lang-lsp.exe` and is
embedded once via `include_bytes!`. `asciidoc-lsp` is a real catalog entry.
The host integration matrix is `tests/native_languages.rs` (74 manifests,
3 tests passed), and MCP coverage is
`tests/mcp.rs::native_language_plugin_tools_work_over_mcp`.

The original request text is kept below for reference; all items 1–5 are
implemented except that `src/lsp.rs` direct aliases were not needed because
the registry routes declared manifest filetypes before the built-in table.

## 1. Build and release artifact

- Build from `native-toolchains/additional-languages`: `cargo build --release --offline`.
- Artifact: `target/release/rstudio-lang-lsp.exe`, version `0.1.0`, size `2,167,296` bytes, SHA-256 `7dd50ecf99500e3a3f4c74eddc65b698dca0e931a3485fa71baae155f5d38cac`.
- Bundle this local executable with the release (or publish it and add a download source). Current distribution is a **local bundle**, not a published release download.
- Do not embed a second copy of the sources; the shared crate is the canonical server for all 52 manifests.

## 2. Catalog entries and native binary mapping (`src/plugincatalog_data.rs`)

1. Add the approved new catalog entry **`asciidoc-lsp`** (language `asciidoc`, extensions `adoc`, `asciidoc`, `asc`), matching `manifests/asciidoc-lsp.toml`. It was explicitly listed for Batch A but is absent from the current 201 catalog rows.
2. Extend `native_binary(id: &str) -> Option<NativeBinary>` for all 52 IDs in `manifests/` (51 existing IDs plus `asciidoc-lsp`), using the shared `rstudio-lang-lsp.exe` bytes and SHA-256. The existing `NativeBinary` struct holds one binary; either return the shared binary for each ID or add a bundle variant that embeds it once.
3. Extend `metadata(id)` for these IDs with `Verification::Server` only after the host starts the installed binary and receives an LSP response; do not promote to semantic/compiler parity. The proven capabilities are lexical/structural: initialize, diagnostics, hover, completion, definition, references, symbols, formatting, shutdown.
4. Keep existing catalog entries' external manifests and guided install commands as the default provider. Native installation must be an explicit action and must not overwrite an external choice silently. `install.py` already preserves `plugin.external.toml` and restores it on uninstall; mirror that behavior in the host installer.

Existing catalog IDs covered (51): `python-lsp`, `typescript-lsp`, `gopls`, `ruby-lsp`, `php-lsp`, `swift-lsp`, `csharp-lsp`, `vue`, `svelte`, `astro`, `scala-metals`, `elixir-ls`, `haskell-hls`, `zig-zls`, `nix-nil`, `ocaml-lsp`, `fsharp-lsp`, `clojure-lsp`, `asm-lsp`, `texlab`, `tinymist`, `prisma-lsp`, `fortls`, `gleam-lsp`, `vim-lsp`, `solidity-lsp`, `esbonio`, `r-lsp`, `perl-lsp`, `elm-lsp`, `purescript-lsp`, `jsonnet-lsp`, `cue-lsp`, `robotframework-lsp`, `bicep-lsp`, `vhdl-lsp`, `verilog-lsp`, `erlang-ls`, `groovy-lsp`, `d-lsp`, `ada-lsp`, `nim-lsp`, `odin-lsp`, `dhall-lsp`, `racket-lsp`, `cairo-lsp`, `pascal-lsp`, `puppet-lsp`, `powershell-lsp`, `haxe-lsp`, `fennel-lsp`.

## 3. Manifest installation and resolution

- Ensure one-click installation copies the verified `rstudio-lang-lsp.exe` into `<home>/tools/bin/` and writes the matching `manifests/<id>.toml` to `<home>/plugins/<id>/plugin.toml` (same layout as `install.py`).
- Report `Ready` only after running the installed executable with `--self-test` and receiving `PASS: 53 languages, 52 plugins`.
- Ensure `src/pluginlsp.rs` resolves `rstudio-lang-lsp` from the managed tools directory, and prefers manifest `contributes.filetypes` before any built-in extension map. The manifest filetypes must route the extensions for all 52 profiles, including extensions not in `src/lsp.rs` today such as `nim`, `nims`, `nimble`, `pas`, `dpr`, `adb`, `ads`, `d`, `di`, `odin`, `hx`, `groovy`, `gradle`, `dhall`, `rkt`, `scrbl`, `fnl`, `adoc`, `asciidoc`, `asc`, `ps1`, `psm1`, `psd1`, `vhd`, `v`, `sv`, `pp`, `cue`, `bicep`, `robot`, `cairo`.
- If direct (non-manifest) routing is also wanted, add those extensions/language IDs to `src/lsp.rs::language_id` and add tests proving each new extension selects the intended language. Until then, do not remove existing LSP behavior for files the host already recognizes.
- Keep language IDs identical to manifest `contributes.lsp.<language>` keys (`asciidoc`, not `adoc`; `robotframework`; `pascal`; `powershell`; etc.).

## 4. IDE integration checks required

1. Open each new file extension through `Studio::open_tab` and verify `pluginlsp` starts `rstudio-lang-lsp`.
2. Verify hover, completion, document symbols, definition, references and formatting route to the plugin when the native plugin is installed and enabled.
3. Verify disable (`disabled` marker) stops routing and uninstall restores `plugin.external.toml` where one existed.
4. Verify no external provider is replaced unless the user explicitly installs the native plugin.
5. Add a host regression test that the catalog exposes all 51 existing IDs plus `asciidoc-lsp` with native binary mappings and that the catalog still contains every previous entry unchanged.

## 5. Suggested host edits (ownership owned by host/integration worker)

| File | Required change |
|---|---|
| `src/plugincatalog_data.rs` | Add `asciidoc-lsp` entry; map 52 IDs in `native_binary`; add metadata/verification; keep external defaults. |
| `src/plugininstall.rs` / marketplace install path | Native install/verify/Ready path and external manifest preservation for the shared binary. |
| `src/pluginlsp.rs` | Ensure managed-tools lookup and manifest-first filetype routing for all new extensions. |
| `src/lsp.rs` | Optional direct language-id aliases/extensions (list above) if direct routing is required. |
| Release packaging | Include `rstudio-lang-lsp.exe` locally or publish it; record checksum. |

## 6. Verification results after host integration (2026-12-30)

- `cargo test --locked --offline --test native_languages -- --test-threads=1`:
  3 passed. For all 74 manifests: catalog id/language/filetypes match,
  shared binary checksum matches, marketplace install writes manifest +
  backup + one executable copy, `Studio::open_tab` starts the server, and
  symbols, hover, completion, definition, references, diagnostics, incremental
  edits, formatting, disable/enable/uninstall and provider switching work.
- `cargo test --locked --offline --test mcp`: 10 passed, including the
  native `python-lsp` install and all language tools over MCP.
- `cargo test --locked --offline --test plugins`: 12 passed.
- `cargo test --locked --offline --test catalog_acceptance`: 4 passed,
  1 ignored.
- Standalone crate `cargo test --offline`: 20 passed (12 unit + 8 integration).
- Uninstall restores `plugin.external.toml` for the 73 ids that had an
  external provider; `asciidoc-lsp` is removed. The shared executable stays in
  the managed tools folder so other installed native languages keep working.
- Kotlin files use the opt-in built-in Kotlin LSP only when
  `RUSTUDIO_KOTLIN_LSP` is set; with the built-in server off, `.kt` files route
  to the installed native `kotlin-lsp` plugin.

## 7. Remaining work outside this crate

- 126 external-only tool-window catalog entries remain (the 22 language
  servers are now native, with external providers preserved); see
  `.coding-progress/NATIVE-PLUGIN-MASTER-STATUS.md` for the full accounting
  and suggested next batches.
- The native server remains lexical/structural; it is not a full replacement
  for established compilers or semantic servers.

## 8. Not requested / do not do

- Do not change Dart/Flutter entries or files.
- Do not make a lexical/structural server the default provider for a working external integration.
- Do not claim 200 complete native plugins; this crate is partial for 74 packages, with 1 existing integrated native file bundle (`rstudio-files`).
