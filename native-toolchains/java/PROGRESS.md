# Java + Android — progress

## State: shared toolchain implementation complete; plugin crate green

- **Lexer** — Java tokens — `src/toolchain/java/lexer.rs`. Tests: lexes
  class/string; qualified annotations; unterminated block comment tolerated.
- **Parser** — error-tolerant and total — `src/toolchain/java/parser.rs`.
  Tests: class with members; constructor + fields; missing brace; unexpected
  tokens; **nested classes**; **annotation capture** (`@Override` etc. on
  classes and members).
- **Symbols** — document symbols with scopes — `src/toolchain/java/mod.rs`.
  Imports are surfaced as symbols. Tests: top-level + members; nested +
  imports; annotations captured.
- **LSP** — `src/toolchain/server.rs`. Hover, definition-across-open-files,
  references, incremental `didChange`, stale-version guards.
- **Android integration notes** — the plugin reads only source text; it does
  not resolve Android SDK classpaths. Android-specific manifest parsing is
  available in the sibling Gradle plugin (`gradlestructure.rs`).
- Plugin crate (`rstudio-java-plugin`) builds and its 4 integration tests
  pass over the bundled fixtures.
- **Known gaps** — full Java grammar is not implemented (no generics-aware
  resolution, no type inference, no Android SDK index). Best-effort reader.

## Files

- `src/toolchain/java/{lexer,parser,mod}.rs` — canonical implementation
- `src/toolchain/server.rs` — shared LSP server (Kotlin + Java + C++ arms)
- `src/toolchain/{source,diag}.rs` — shared source model + diagnostics
- `native-toolchains/java/` — plugin crate (facade + fixtures + tests)
