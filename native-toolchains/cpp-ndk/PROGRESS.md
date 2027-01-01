# C++ + NDK — progress

## State: shared toolchain implementation complete; NDK tooling wired; plugin crate green

- **Lexer** — C/C++ tokens — `src/toolchain/cpp/lexer.rs`. Tests: keywords,
  strings, comments, preprocessor directives, greedy operators, numbers, chars.
- **Parser** — error-tolerant and total — `src/toolchain/cpp/parser.rs`.
  Tests: top-level function; class with member function; namespace with inner
  class; typedef alias; include/define symbols; malformed-input tolerance.
  Handles nested namespaces, `enum class`, `enum class` bodies, constructors
  (marked `<init>` instead of a function named after the class).
- **Symbols** — document symbols with scopes — `src/toolchain/cpp/mod.rs`.
  Tests: top-level + members; nested namespaces; classes.
- **LSP** — `src/toolchain/server.rs`. Tests: initialize capabilities;
  cpp symbols/completions; stdio framing round-trip. Function scan stops at
  block boundaries (`}`/`;`/`{`) so it never consumes a caller's brace.
- **NDK tooling** — `ndkbuild` / `cmakeimport` / `ndkversion` / `nativedeps` /
  `nativevariant` / `nativeintel` / `cxxsource` / `preprocessor` /
  `cmakecache` / `cmakepreset` / `cmaketarget` / `nativesymbols` /
  `nativealloc` / `nativearchive` / `nativewizard` — all self-contained,
  no `crate::` refs. Fixtures: `native.cpp`, `Android.mk`, `CMakeLists.txt`.
- Plugin crate (`rstudio-cpp-ndk-plugin`) builds and its 8 integration tests
  pass over the bundled fixtures.
- **Known gaps** — full C++ grammar is not implemented (no generics-aware
  resolution, no type inference, no STL index). ndk-build / CMake integration
  parses build files but never spawns the NDK; official NDK compilers stay
  available. Build output parsing is not part of this plugin.

## Files

- `src/toolchain/cpp/{lexer,parser,mod}.rs` — canonical implementation
- `src/toolchain/server.rs` — shared LSP server (Kotlin + Java + C++ arms)
- `native-toolchains/cpp-ndk/` — plugin crate (facade + fixtures + tests)
