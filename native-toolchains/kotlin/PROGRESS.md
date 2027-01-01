# Kotlin + Compose — progress

## State: shared toolchain implementation complete; plugin crate green

- **Lexer** — Kotlin tokens (keywords, qualified annotations, strings,
  chars, numbers, operators) — `src/toolchain/kotlin/lexer.rs`. Tests: lexes
  keywords/identifiers/strings/numbers/operators/annotations; malformed
  input tolerated.
- **Parser** — error-tolerant and total — `src/toolchain/kotlin/parser.rs`.
  Tests: package/imports/class with members; missing brace; unexpected
  tokens; suspend + extension functions; **nested classes**; **annotation
  capture** (`@Composable` etc. on classes/functions/properties).
- **Symbols** — document symbols with scopes — `src/toolchain/kotlin/mod.rs`.
  Imports are surfaced as symbols. Tests: top-level + members; nested +
  imports; annotations captured.
- **LSP** — `src/toolchain/server.rs`. Tests: initialize capabilities;
  Kotlin Compose symbols/hover/completion; cpp arm; stdio framing round-trip.
- **Kotlin + Compose specifics** — Compose annotation completions
  (`@Composable`, `@Preview`, `Modifier`, `remember`, `mutableStateOf`),
  code lenses over `@Composable`/`@Preview` lines, incremental ranged
  `didChange`, stale-version guard on didOpen/didChange.
- Plugin crate (`rstudio-kotlin-plugin`) builds and its 5 integration tests
  pass over the bundled fixtures.
- **Known gaps** — full Kotlin grammar is not implemented (no generics-aware
  resolution, no type inference, no Compose runtime analysis). That is
  expected: the parser is a best-effort reader, not a compiler frontend.

## Files

- `src/toolchain/kotlin/{lexer,parser,mod}.rs` — canonical implementation
- `src/toolchain/server.rs` — shared LSP server (Kotlin + Java + C++ arms)
- `src/toolchain/{source,diag}.rs` — shared source model + diagnostics
- `native-toolchains/kotlin/` — plugin crate (facade + fixtures + tests)
