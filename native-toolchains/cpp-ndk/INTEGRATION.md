# C++ + NDK — host integration

## How the host consumes this plugin

1. Copy `plugin.toml` to `%APPDATA%\RustStudio\plugins\rstudio-cpp-ndk\plugin.toml`.
2. Build the executable (`cargo build --release --offline` in this folder).
3. Copy `target\release\rstudio-cpp-lsp.exe` to
   `%APPDATA%\RustStudio\tools\bin\rstudio-cpp-lsp.exe` (or on PATH).
4. Restart Studio. The manifest declares `[contributes.lsp.cpp]` and
   `[contributes.lsp.c]` for the `.cpp`/`.cc`/`.cxx`/`.h`/`.hh`/`.hxx`/`.hpp`/`.c` suffixes; `Studio::plugin_lsp_for` routes those documents to the binary.

## Sync semantics

- `textDocumentSync: 2` (incremental). The server accepts ranged
  `contentChanges` with `start`/`end`/`text` and full-text replacements from
  older clients; both are applied.
- Stale versions are dropped (`version <= existing_version` is ignored) for
  both `didOpen` and `didChange`.
- `publishDiagnostics` follows accepted opens/changes; `didClose` publishes
  an empty diagnostic set.
- Methods served (initialize, initialized, didOpen, didChange, didClose,
  documentSymbol, definition, hover, completion, references, codeLens,
  shutdown, exit).

## NDK tooling

The NDK tooling modules (`ndkbuild`, `cmakeimport`, `ndkversion`, `nativedeps`,
`nativevariant`, `nativeintel`, `cxxsource`, `preprocessor`, `cmakecache`,
`cmakepreset`, `cmaketarget`, `nativesymbols`, `nativealloc`, `nativearchive`,
`nativewizard`) are a pure library — the host wires them to its panels and
never spawns the NDK from this crate. Official NDK compilers stay available.

## Notes

- The host currently does not have a C++ plugin registered in
  `src/studio.rs` — this is wiring for the host, not a behavior of the host.
  Do not modify `src/studio.rs`/`src/lib.rs`/`src/gui.rs` to force a launch.
- Do not duplicate the canonical implementation: the crate wires the shared
  sources through `#[path]` includes so the host and plugin stay in sync.
