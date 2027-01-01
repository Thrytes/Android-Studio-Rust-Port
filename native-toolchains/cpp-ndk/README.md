# C++ + NDK plugin

Rust-native C++/NDK plugin for Rust Studio. One stdio LSP server serves
C/C++ sources; the NDK tooling is a pure library wiring the canonical
ndk-build / CMake / presets / cache / Prefab helpers. Official NDK
compilers stay available — this plugin never ships a compiler.

## What it does

### Language server (`cpp`)

- **Lexer** — C/C++ tokens with byte-offset spans: keywords, identifiers,
  strings, raw strings, chars, numbers, qualified annotations, `#`
  preprocessor directives, operators.
- **Parser** — error-tolerant and total: `#include` imports, `#define`
  constants, nested namespaces, classes/structs/unions (with nested members),
  enums (incl. `enum class`), typedefs/using aliases, functions, template
  declarations. Any malformed input still yields symbols and diagnostics.
- **Symbols** — document symbols with scopes, hover, go-to-definition,
  references, completion (symbols + `#include`/`#define`/keywords),
  incremental `didChange`, stale-version guards.

### NDK tooling

| Module | Purpose |
|---|---|
| `ndkbuild` | `Android.mk`/`Application.mk` parsing: modules, ABIs, platform, flags; build command assembly |
| `cmakeimport` | `CMakeLists.txt` parsing: targets, ABIs, build types; `-DANDROID_ABI=` / `abiFilters` / `buildTypes` |
| `ndkversion` | NDK install detection, `ndkVersion` pins, version comparison |
| `nativedeps` | Prefab `prefab.json` + imported CMake targets: header dirs, link config |
| `nativevariant` | Per-ABI / per-build-type variant config, rebuild detection |
| `nativeintel` | Compile-command flags, completion context, definition hints |
| `cxxsource` | New-source scaffolding: `default_content`/`header_content`, CMake/mk attachment |
| `preprocessor` | `#define` parsing + bounded macro expansion for the expansion viewer |
| `cmakecache` | CMake cache parsing/setting, reconfigure commands |
| `cmakepreset` | CMake preset resolution with `inherits` chains |
| `cmaketarget` | `add_library`/`add_executable` parsing, `target_link_libraries` closure |
| `nativesymbols` | Debug/symbol-file parsing, address resolution, build-id |
| `nativealloc` | Native allocation-stack parsing (symbols, by-library totals) |
| `nativearchive` | Native library/symbol-file matching, missing symbols |
| `nativewizard` | New native project scaffolding (CMake + JNI + Gradle blocks) |

## Layout

| Path | Role |
|---|---|
| `src/lib.rs` | Facade — wires canonical `src/toolchain/` + `src/` files via `#[path]` |
| `src/bin/rstudio-cpp-lsp.rs` | The stdio server binary |
| `fixtures/` | Realistic C++/NDK sources used by tests |
| `tests/` | Integration tests over the fixtures |
| `plugin.toml` | Host plugin manifest (API 305) |

## Build and test

```powershell
cd native-toolchains/cpp-ndk
cargo build --offline
cargo test --offline
cargo run --offline --bin rstudio-cpp-lsp
```
