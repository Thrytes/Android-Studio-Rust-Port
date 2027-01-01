# Java + Android language plugin

Rust-native Java language plugin for Rust Studio. One stdio LSP server serves
Java documents; no external JVM, Android SDK or Gradle is spawned.

## What it does

- **Lexer** — Java tokens with byte-offset spans: keywords, identifiers,
  strings, chars, numbers, qualified annotations, operators.
- **Parser** — error-tolerant and total: package, imports (incl. wildcards),
  classes (+ nested classes), interfaces, enums, records, constructors,
  methods, fields. Malformed input still yields symbols and diagnostics.
- **Symbols** — document symbols with scopes, hover, go-to-definition,
  references, completion (symbols + `@Override`/`@Nullable`/`@NonNull` +
  keywords), incremental `didChange`, stale-version guards.
- **Diagnostics** — missing closing braces, unexpected tokens.

## Layout

| Path | Role |
|---|---|
| `src/lib.rs` | Facade — wires the canonical `src/toolchain/` sources via `#[path]` |
| `src/bin/rstudio-java-lsp.rs` | The stdio server binary |
| `fixtures/` | Realistic Java sources used by tests |
| `tests/` | Integration tests over the fixtures |
| `plugin.toml` | Host plugin manifest (API 305) |

The canonical implementation lives in `src/toolchain/` of the repository. This
plugin is a **wiring facade**: do not duplicate the implementation here.

## Build and test

```powershell
cd native-toolchains/java
cargo build --offline
cargo test --offline
cargo run --offline --bin rstudio-java-lsp
```
