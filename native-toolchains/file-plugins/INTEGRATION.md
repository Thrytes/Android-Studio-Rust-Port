# Rust Studio host integration

Status: installed routing, marketplace install, formatting dispatch, provider
switching and the MCP exposure are implemented in the host working tree. This
document records how the plugin is wired and how it is verified. The plugin
source and its release executable live in this package; all host changes are
in `src/` (see the handoff document `.coding-progress/MCP-PLUGIN-INTEGRATION-HANDOFF.md`).

## Installation

One-click (marketplace / catalog):

- Catalog id: `rstudio-files`, name "Native file languages and formatters".
- `Studio::install_catalog_plugin("rstudio-files")` writes
  `%APPDATA%\RustStudio\plugins\rstudio-files\plugin.toml` and copies the
  verified embedded executable `rstudio-files.exe` to
  `%APPDATA%\RustStudio\tools\bin\rstudio-files.exe`.
- The embedded bytes come from
  `native-toolchains/file-plugins/dist/rstudio-files.exe` and are checked
  against their SHA-256 before writing.
- `pluginlsp::resolve("rstudio-files")` checks PATH (with PATHEXT) first and
  then the managed tools directory, so the installed plugin starts without
  changing PATH.
- `rstudio-files` is listed by `plugin_catalog`, `search_plugins`,
  `list_plugins`, `plugin_get_status` and `plugin_verify` (the verify probe is
  a real LSP initialize or `--version` run).

Manual installation:

1. Build with `cargo build --release --locked`. Stop on failure.
2. Copy `plugin.toml` to
   `%APPDATA%\RustStudio\plugins\rstudio-files\plugin.toml`. Remove a sibling
   marker named `disabled` to enable it.
3. Copy `target\release\rstudio-files.exe` to
   `%APPDATA%\RustStudio\tools\bin\rstudio-files.exe` (or put it on PATH).
4. Restart Studio after replacing an executable. For manifest changes use
   `Studio::reload_plugins` and reopen the document.

The manifest uses API 305. `pluginregistry::api_compatible` now requires the
same API major line and an API at most `HOST_PLUGIN_API`, matching
`pluginmanifest::compatible`. `Registry::load_dir` scans immediate children in
sorted order, skips disabled folders and already loaded IDs, and
`add_manifest` keeps the first provider per language. Filetype pairs
accumulate.

## Routing completed in the host

- `lsp::special_basename_language` recognises `Dockerfile`,
  `Dockerfile.*`, `Makefile`, `GNUmakefile`, `CMakeLists.txt`,
  `.editorconfig`, `.bashrc`, `.bash_profile`, `BUILD` and `WORKSPACE`
  case-insensitively, with both path separators.
- `lsp::language_id` and
  `pluginlsp::language_matches_with_filetypes` consult that table before the
  declared suffix table, so `Dockerfile.json` stays Dockerfile rather than
  reaching a JSON provider.
- `Studio::plugin_lsp_for` selects the first matching server in the registry;
  competing providers are predictable (sorted folder order, first provider
  wins; disable the other plugin to switch).
- `highlight::grammar_key_for_path` maps the same conventional filenames to
  their contributed grammar keys (`Makefile` -> `mk`, `BUILD` -> `bazel`,
  `Dockerfile` -> `dockerfile`, `CMakeLists.txt` -> `cmake`, etc.) and
  `src/gui.rs` uses it for the editor highlighter.
- `Studio::ensure_plugin_lsp` checks `project-read` and `spawn`, the
  performance mode and project availability, and keys the running client by
  provider identity (plugin, language, command, args), so replacing a
  provider for the same language restarts the client and resends the active
  buffer. `Studio::lsp_sent` skips duplicate didChange text.
- `Studio::lsp_format_active` routes a serving plugin that advertises
  document formatting through the LSP edit path before the local JSON/XML
  formatters. When the server advertises no range formatter, a selection
  still formats the whole document. Edits go through the normal undoable
  buffer command and never write the file.
- Duplicate didChange suppression and tab switching preserve unsaved buffers;
  returning to an unsaved tab resends buffer text, not disk.

## MCP exposure

The MCP server (`rstudio mcp`, `src/mcp/tools_language.rs`) starts a plugin
language server that matches the requested file's type when Kotlin LSP is not
applicable. With `rstudio-files` installed:

- `get_hover`, `go_to_definition`, `find_references`, `get_completions`,
  `get_code_actions`, `apply_code_action` and `rename_symbol` use that server
  for the native language files.
- `get_diagnostics` returns native inspections plus server diagnostics.
- `format_document` dispatches through the plugin for CSV/TSV, JSON, XML,
  YAML and Markdown (and passes through other supported file types), and
  updates an open MCP buffer without saving.

The language id sent to the shared server is resolved per file from the
plugin's filetype table, so one `rstudio-files` process can serve JSON, YAML,
Markdown and CSV in the same workspace.

## Verification

Run from this plugin folder after the release build. Check each exit code.

```powershell
cargo test --locked
cargo build --release --locked
python -B tests/wire.py target/release/rstudio-files.exe
rustc --edition 2021 tests/host/check.rs -o target/host.exe
.\target\host.exe
```

Link `tests/host/client.rs` against the host rlib produced by the current
host build (from the repository root):

```powershell
cargo test --locked --test plugins
$deps = Resolve-Path target/debug/deps
$lib = Get-ChildItem $deps -Filter 'librstudio-*.rlib' | Sort-Object LastWriteTime -Descending | Select-Object -First 1
$windowsLib = Get-Item "$env:USERPROFILE\.cargo\registry\src\*\windows_x86_64_msvc-0.52.6\lib\windows.0.52.0.lib" | Select-Object -First 1
rustc --edition 2021 native-toolchains/file-plugins/tests/host/client.rs --extern "rstudio=$($lib.FullName)" -L "dependency=$deps" -L "native=$($windowsLib.DirectoryName)" -o native-toolchains/file-plugins/target/client.exe
.\native-toolchains\file-plugins\target\client.exe
```

`tests/host/check.rs` covers manifest parsing, API compatibility, duplicate
IDs, competing providers and disabled markers. `tests/host/client.rs` covers:
case-insensitive suffix routing for every declared extension; special names
including `Dockerfile.dev`, `Dockerfile.json`, `Makefile`, `GNUmakefile`,
`CMakeLists.txt`, `.editorconfig`, `.bashrc`, `.bash_profile`, `BUILD`,
`WORKSPACE`; unrelated files not routed; the release binary on PATH; a real
LSP session (open, diagnostics, symbols, change, hover, completion,
definition, references, formatting with Unicode and CRLF, close, shutdown);
`Studio` hover for every language fixture including conventional names;
`Studio` formatting for all five formatters, unsaved buffers, duplicate JSON
keys, undo, selection, provider/tab switching; and catalog installation of the
manifest and managed executable followed by a hover through the installed
binary.

The GUI smoke test is separate. Open `fixtures/app.yaml` and hover over
`defaults`, navigate from `*base` to `&base`, remove a closing bracket in a
flow collection, check the diagnostic, then repair it. Open
`fixtures/guide.md`, clear any selection and format; expect one space after
the first `#` and preserved fenced code. Open `app.tsv`, format, check the
unquoted header and embedded tab, then undo. Switch back to YAML and check
hover again. Check `Dockerfile.json` uses Docker highlighting and the Docker
server.

## Known limits

- The MCP and host language services are lexical (server declarations, hover,
  completion, definition, references) and formatting only; they are not full
  semantic analysis or cross-file indexing.
- `rstudio-files` is Windows-only in the catalog distribution
  (`rstudio-files.exe`).
- The MCP server exposes the plugin features only when the plugin is installed
  in the default per-user plugin folder and its executable resolves.
- Real Android device, emulator and JDWP hardware acceptance is manual; see
  `docs/mcp.md` and the handoff document.
