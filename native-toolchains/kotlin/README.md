# Kotlin + Compose language plugin

Rust-native Kotlin language plugin for Rust Studio. One stdio LSP server
serves Kotlin documents (and Compose-annotated sources); no external Kotlin
compiler, Gradle or JVM is spawned.

## What it does

- **Lexer** — Kotlin tokens with byte-offset spans: keywords, identifiers,
  strings, numbers, chars, annotations (qualified names), operators, Eof.
- **Parser** — error-tolerant and total: package, imports (incl. wildcards),
  classes (+ nested classes), interfaces, objects, enums, data classes,
  annotation classes, top-level and nested functions (suspend, extension
  receivers), properties, type aliases. Any malformed input still yields a
  file with symbols and diagnostics.
- **Symbols** — document symbols with scopes, hover, go-to-definition,
  find-all-references, completion (symbols + `@Composable`/`@Preview`/`Modifier`
  helpers + keywords), incremental `didChange` (ranged + full-text), stale
  version guards, code lenses over `@Composable`/`@Preview` lines.
- **Diagnostics** — missing closing braces, unexpected tokens.

## Layout

| Path | Role |
|---|---|
| `src/lib.rs` | Facade — wires the canonical `src/toolchain/` sources via `#[path]` |
| `src/bin/rstudio-kotlin-lsp.rs` | The stdio server binary |
| `fixtures/` | Realistic Kotlin sources used by tests |
| `tests/` | Integration tests over the fixtures |
| `plugin.toml` | Host plugin manifest (API 305) |

The canonical implementation lives in `src/toolchain/` of the repository. This
plugin is a **wiring facade**: do not duplicate the implementation here.

## Build and test

```powershell
cd native-toolchains/kotlin
cargo build --offline
cargo test --offline
cargo run --offline --bin rstudio-kotlin-lsp
```
