# Rust Studio host integration

## Windows installation

1. Build with `cargo build --release --locked`. Stop on failure.
2. Copy plugin.toml to `%APPDATA%\RustStudio\plugins\rstudio-files\plugin.toml`. The folder ID is rstudio-files. Remove a sibling marker named `disabled` to enable it.
3. Copy `target\release\rstudio-files.exe` to `%APPDATA%\RustStudio\tools\bin\rstudio-files.exe`. Create the directories as needed. Alternatively put the executable on the PATH inherited by Studio. Check for an older copy with `where.exe rstudio-files`.
4. Start Studio with a project open and language services available. Restart Studio after replacing an executable. For manifest changes use `Studio::reload_plugins` and reopen the document. Reload updates the registry and highlighter. A previously running client may survive.

The manifest uses API 305. `pluginmanifest::compatible` requires the same major and an API at most HOST_PLUGIN_API. `pluginregistry::api_compatible` currently compares just the major. `Registry::load_dir` scans immediate children in sorted order, skips disabled folders and already loaded IDs, and `add_manifest` keeps the first provider per language. Filetype pairs accumulate. `Studio::plugin_lsp_for` selects the first matching server across those pairs. Disable competing providers when testing. This is a manual installation. The marketplace catalog has no dedicated installer for this artifact.

Each [contributes.lsp.ID] runs `rstudio-files` with an empty args array. `pluginlsp::command_for` uses `resolve`, checking PATH with PATHEXT before managed tool directories from `plugincatalog::managed_tools_root`. The manifest folder alone does not put the binary on PATH. Both spawn and project-read are declared. `Studio::ensure_plugin_lsp` explicitly checks project-read, the performance mode and project availability, then uses `processext::hide_window` and `LspClient::start`. The LSP path lacks the separate spawn check used by plugin run commands.

## Routing

[contributes.filetypes] maps suffixes to server IDs. [contributes.grammars.EXT] provides keyword and slash/hash/dash comment tables. `Studio::sync_plugged_grammars` updates `highlight::set_plugged_grammars`. Built-in entries in `highlight::language_spec` take priority. The manifest cannot express all comment forms or full filename rules.

| File | Host behavior with only this plugin |
|---|---|
| Every declared suffix, including upper-case variants | Case-insensitive extension matching in pluginlsp::language_matches_with_filetypes. The declared sh → bash mapping wins over the shellscript fallback. |
| Dockerfile | lsp::language_id matches the basename case-insensitively. |
| BUILD.bazel, WORKSPACE.bazel, MODULE.bazel | The bazel suffix selects Starlark. |
| Dockerfile.dev, Makefile, GNUmakefile, CMakeLists.txt, .editorconfig, .bashrc, .bash_profile, BUILD, WORKSPACE | Server recognizes these. Host needs basename routes. Dockerfile with a registered suffix such as Dockerfile.json can reach the wrong provider. |
| .mk, .sh, .cmake, .editorconfig as a suffix on rules.editorconfig | Reach Make, Bash, CMake and EditorConfig respectively. |

`Studio::lsp_did_open` handles Kotlin first. For other languages it resolves the registry server and sends didOpen. `lsp_restarts_for` compares language IDs, so changing language drops the previous process even when two IDs share the executable. `lsp_language_for` guards requests against the active ID. The server independently supports multiple buffers and keeps exact URI strings for location and diagnostic identity. The host percent-encodes Windows paths. URI decoding in the server is for file recognition only.

The protocol uses Content-Length in bytes, UTF-16 positions, 8 KiB headers and 8 MiB input frames/documents. Supported methods include initialize, initialized, didOpen, didChange, didClose, documentSymbol, hover, completion, definition, references, formatting, shutdown and exit. Sync kind 2 accepts sequential ranged edits and full replacements. Invalid batches and stale versions are discarded. publishDiagnostics follows accepted opens/changes and clears on close. A malformed JSON body yields a parse error. Invalid framing ends the connection.

## Main integrator changes and regressions

* Add a shared basename matcher in `lsp::language_id` and consult it from `pluginlsp::language_matches_with_filetypes` before suffix matching for recognized special names. Cover every gap above, Dockerfile.json, mixed case and Windows paths, ordinary .txt and unrelated dotfiles. Update tests/host/client.rs gap assertions to require the intended IDs when the host changes. Pass equivalent grammar keys into the editor highlighter for extensionless files.
* In `Studio::lsp_format_active`, route a serving plugin with document formatting support through the existing client edit path before the local JSON/XML early returns. Keep the local fallback when no plugin serves the file. Verify Android string whitespace, duplicate JSON keys, undo and unsaved edits. When a selection exists the host currently requests rangeFormatting. This server offers whole-document formatting only. Test an explicit whole-document command with a selection and preserve selection semantics for range-only commands.
* In `Studio::ensure_plugin_lsp`, check spawn alongside project-read before launch and test each missing permission. Align `pluginregistry::api_compatible` with the manifest version ceiling and test 304/305/306 and another major. On provider replacement restart the old same-language client and resend the active buffer. Check a disabled marker, duplicate IDs, two competing providers, tab switches and returning to an unsaved buffer.
* For marketplace installation add a catalog entry and a verified native binary distribution in the host catalog data used by `Studio::install_catalog_plugin`. Keep the manual PATH and managed-tools routes working.

## Verification

Run these repository-only checks from the plugin folder after the release build. Check each command's exit code. Use the rstudio rlib produced by the current host build.

```powershell
rustc --edition 2021 tests/host/check.rs -o target/host.exe
.\target\host.exe
cargo test --locked --manifest-path ../../Cargo.toml --test plugins
$deps = Resolve-Path ../../target/debug/deps
$lib = Get-ChildItem $deps -Filter 'librstudio-*.rlib' | Sort-Object LastWriteTime -Descending | Select-Object -First 1
$windowsLib = Get-Item "$env:USERPROFILE\.cargo\registry\src\*\windows_x86_64_msvc-0.52.6\lib\windows.0.52.0.lib" | Select-Object -First 1
rustc --edition 2021 tests/host/client.rs --extern "rstudio=$($lib.FullName)" -L "dependency=$deps" -L "native=$($windowsLib.DirectoryName)" -o target/client.exe
.\target\client.exe
```

The parser check loads a temporary plugin folder. The client check uses a process-local PATH, temporary APPDATA and the actual Studio state methods. The GUI smoke test is separate. Open fixtures/app.yaml and hover over defaults, then navigate from *base to &base. Remove a closing bracket in a flow collection, check the diagnostic, then repair it. Open fixtures/guide.md, clear any selection and format. Expect one space after the first # and preserved fenced code. Open app.tsv, format, verify the unquoted name header and embedded tab, then undo. Switch back to YAML and check the hover again. Check the JSON and XML dispatch cases above after the host edits.
