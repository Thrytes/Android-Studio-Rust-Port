# Additional native languages — progress

Date: 2026-12-30

## Current status

| Item | Count / result |
|---|---|
| Language profiles | 75 |
| Catalog plugin manifests | 74 (73 existing catalog IDs + 1 approved new ID `asciidoc-lsp`) |
| Existing catalog entries covered | 73 of 201 distinct IDs |
| Shared server binary | `rstudio-lang-lsp.exe` (version 0.1.0, 2,167,296 bytes, SHA-256 `7dd50ecf99500e3a3f4c74eddc65b698dca0e931a3485fa71baae155f5d38cac`) |
| Unit tests (`cargo test --offline`) | 12 passed, 0 failed, 0 ignored |
| Integration tests (`tests/languages.rs`) | 8 passed, 0 failed, 0 ignored |
| Wire + install lifecycle (`tests/wire.py`) | Passed: 16 languages over stdio, 74 manifests installed, disable/enable, external-provider preservation |
| Fixtures | 75 source samples (one per profile) plus README |
| Host IDE integration | Integrated; `tests/native_languages.rs` matrix covers all 74 manifests (3 passed) |
| Marketplace package status | Host catalog one-click binding and shared executable copy verified |

## What is implemented

- Shared LSP server: Content-Length framing, UTF-16 positions, incremental ranged/full document changes, stale-version guards, document caps (256 documents / 8 MiB), multiple-document isolation, cancellation notification tolerance, shutdown/exit.
- Shared engine: tokenizer with per-language comments/strings/delimiters, symbol extraction from declaration regexes, symbol kinds, lexical hover, keyword/symbol completion, same-document definition and references, workspace symbols, conservative formatting.
- Diagnostics: unterminated strings and block comments for every profile, unbalanced delimiter checks where enabled, RST title underline check.
- Language profiles: Python, JavaScript, TypeScript, Go, Ruby, PHP, Swift, Scala, C#, Vue, Svelte, Astro, Elixir, Haskell, Zig, Nix, OCaml, F#, Clojure, Asm, LaTeX, Typst, Prisma, Fortran, Gleam, Vimscript, Solidity, reStructuredText, R, Perl, Elm, PureScript, Jsonnet, CUE, Robot Framework, Bicep, VHDL, Verilog, Erlang, Groovy, D, Ada, Nim, Odin, Dhall, Racket, Cairo, Pascal, Puppet, PowerShell, Haxe, Fennel, AsciiDoc, Rust, C/C++, Java, Kotlin, Lua, YAML, JSON, HTML, CSS, Shell (Bash), SQL, TOML, XML, Markdown, GraphQL, Protocol Buffers, Terraform, Dockerfile, CMake, Luau, Starlark/Bazel, WGSL.
- Marketplace generator: per-ID manifests with `id`, `name`, `version`, `api = 305`, `capabilities = ["spawn", "project-read"]`, `contributes.filetypes`, `contributes.lsp.<language>`, and `contributes.grammars.<ext>` rows; combined bundle manifest.
- Installer: copies binary into managed `tools/bin`, runs `--self-test` before reporting Ready, writes only selected IDs, supports disable/enable/uninstall/list, preserves and restores external manifests.

## Test coverage and exact results

Run from `native-toolchains/additional-languages`:

| Command | Result |
|---|---|
| `cargo test --offline` | **20 passed, 0 failed, 0 ignored** (12 unit + 8 integration; doc-tests 0) |
| `python tests/wire.py` | **PASS**: `WIRE_PASS: 16 languages, startup/shutdown, edits, diagnostics, formatting`; `INSTALL_PASS: manifest install, executable verification, disable/enable, external-provider preservation`; 74 manifests |
| `python tests/measure.py` | Passed 3 launches; output in `measurements.json` |

Coverage by requirement:

- Valid source: every profile's fixture parses cleanly with symbols (`every_language_fixture_parses_cleanly_with_symbols`).
- Incomplete/malformed source: `malformed_input_reports_diagnostics_for_every_profile` covers every profile; additional unterminated tests for Nim/Python; RST underline warning test.
- Unicode: UTF-16 position tests and Python Unicode hover/completion/navigation/formatting integration test; incremental edit test on Unicode text.
- Symbols, hover, completion, definition, references: exercised for every profile in `every_language_supports_hover_completion_definition_references`.
- Formatting: unit + integration tests; CRLF/trailing whitespace/newline normalization.
- Incremental edits, stale versions, multiple documents: server unit test, integration test, and wire test.
- Startup, shutdown, malformed frames, unknown methods: wire test and server unit test.
- Marketplace installation and lifecycle: `wire.py` temporary home install of 74 manifests, installed-binary self-test, disable/enable, external manifest preservation/restoration.
- Host routing: `tests/native_languages.rs` installs every manifest through `Studio::install_catalog_plugin`, then exercises open, symbols, hover, completion, definition, references, formatting, incremental edits, diagnostics, disable/enable and uninstall through Studio.

## Measured on this host (Windows 11, 12 logical CPUs)

`python tests/measure.py` (3 launches, release binary):

- Start to `initialize` response: median **7.90 ms** (including Python pipe setup).
- Open + diagnostics for all 75 fixtures: median **6.83 ms**.
- After initialize: working set **4,222,976 B** (~4.03 MiB), private **688,128 B** (~0.66 MiB).
- After 75 open documents: working set **4,472,832 B** (~4.27 MiB), private **761,856 B** (~0.73 MiB).

Earlier 53-document run: initialize median 6.74 ms, open all 4.40 ms, after initialize 4,222,976 B working set, after 53 documents 4,419,584 B. The extra 22 profiles add about 2.4 ms to open all fixtures and about 53 KiB to the working set after all documents are open; no speedup is claimed.

## Known gaps

- Lexical/structural only; no semantic resolution, type checking or cross-file indexing.
- Same-document navigation only; no project indexing.
- Formatting is whitespace normalization, not language-specific pretty-printing.
- 74 plugin manifests cover 73 existing catalog IDs and one new approved ID (`asciidoc-lsp`).
- External language servers remain available; native installs keep `plugin.external.toml` and restore it on uninstall.
- Only 16 of the 75 profiles were sampled end-to-end over the stdio wire test; all 75 are covered by fixture/diagnostic/navigation tests.
- No published binary release or download URL; distribution is a local bundle.
