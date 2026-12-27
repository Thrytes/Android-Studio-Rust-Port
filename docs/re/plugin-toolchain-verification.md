# Plugin and toolchain workflows — verification and gaps (Milestone H)

Date: 2026-12-26. This file records what the production code paths do for
plugin/toolchain workflows, with source and test references, and names the
smallest incomplete user workflow. It does not add new manifest features.

## Verified production paths (from source and existing tests)

| Workflow | Production path | Existing coverage | Status on 2026-12-26 |
|---|---|---|---|
| Plugin install | `Studio::install_plugin` / `install_catalog_plugin` / `install_marketplace_plugin` (`src/studio.rs`) → `src/plugininstall.rs::install_from`; catalog install from `src/plugincatalog.rs` | `tests/plugins.rs::install_round_trips_a_fixture_through_a_scratch_home`; CLI MCP `install_plugin` (`docs/mcp.md`) | Implemented; `tests/plugins.rs` ran 2026-12-26: 12 passed, 0 failed |
| Plugin enable/disable and reload | `Studio::reload_plugins`, `disable_plugin`; `PluginRegistry::reload_from_dir` (`src/pluginregistry.rs`) | `tests/plugins.rs::disabled_plugin_is_excluded_from_the_registry`; fixture manifests checked by `fixture_manifests_match_their_files` | Implemented; `tests/plugins.rs` ran 2026-12-26: 12 passed |
| Manifest model and registry | `src/pluginmanifest.rs`, `src/pluginregistry.rs`; registry resolves LSP, DAP, run configurations, templates and file types | `tests/plugins.rs::registry_resolves_lsp_and_dap_from_the_fixtures`, `registry_scales_to_a_hundred_plugins_deterministically`, `perf_smoke_registry_load_and_run_config_expansion` | Implemented; `tests/plugins.rs` ran 2026-12-26: 12 passed |
| Language-server selection and routing | `Studio::lsp_language_for` selects the plugin server for the document language; editor commands call `lsp_complete_at_caret`, `lsp_hover_at_caret`, `lsp_goto_definition`, `lsp_find_usages_at_caret`, `lsp_document_symbols`, formatting, rename, signature help, `lsp_code_actions_at_caret` | `src/studio.rs::dart_editor_commands_ask_the_plugin_server` (fake Dart plugin server; now also covers code actions fetch/apply/didChange); real-server acceptance tests recorded in `.coding-progress/DART-FLUTTER-AS-PARITY.md` (Dart, Pyright, TypeScript, YAML, Bash) | Implemented; Dart code-action regression test added this session; real-server code actions still unproven |
| Diagnostics freshness | `src/lsp.rs` reader thread stores `publishDiagnostics` only when the published `version` is not older than the last version sent; `did_close` clears cached diagnostics and version | New unit test `published_diagnostics_older_than_the_document_version_are_stale` and integration test `tests/lsp.rs::stale_publish_diagnostics_do_not_overwrite_newer_results` (fake LSP publishes stale/fresh versions and checks didClose clearing) | Fixed this session |
| Debug launch and execution events | `Studio::debug_active` → `start_plugin_debug` for Dart/Flutter (DAP) or JDWP for Android; `dapdebug::language_for_run` picks the plugin DAP adapter; `Studio::poll` pumps DAP events; stop uses `terminate` → bounded wait → `disconnect(terminateDebuggee)` → kill | `studio_debug::tests` fake-adapter cases; GUI Dart debug tests; real-device test recorded 2026-12-24 (old cleanup behavior) | Stop lifecycle fixed and fake-adapter tested this session; real-device re-verification pending (no device attached) |
| Run configurations and run/stop | `refresh_plugin_configs` expands plugin run contributions (for example `Flutter Run` with `{device}` and `requires = ["device"]`); `start_plugin_run` runs hidden and streams output; Stop cancels the process tree; Hot Reload/Reload keys write to a running plugin child | `tests/plugins.rs::contributed_run_config_expands_device_and_project`, `typescript_run_config_expands_project`; GUI `hot_reload_and_hot_restart_buttons_write_to_a_running_plugin_run`; real device `flutter run` acceptance recorded | Implemented; `tests/plugins.rs` 12 passed on 2026-12-26; the GUI hot-key test failed in the full GUI run only because this shell sets `NoDefaultCurrentDirectoryInExePath=1` and passed when re-run with it unset |
| Tool windows | `Flutter DevTools` tool window starts `dart devtools --no-launch-browser --machine {vm_service}`; plugin-declared tools appear in tool windows | Recorded in `.coding-progress/DART-FLUTTER-AS-PARITY.md` row 10; started server reported on device acceptance, page not opened | Partial: external DevTools page only |
| Flutter SDK discovery | Commands are resolved from the plugin manifest command (`flutter`, `dart`) via `src/pluginlsp.rs::command_for`, i.e. PATH / standard Windows shims | Real Flutter adapter and device acceptance tests ran with `flutter` on PATH | Works when Flutter is on PATH; no in-IDE SDK path selection |
| Standalone Flutter/Dart package commands | `flutter pub get` is recognized as a network-using command in `src/pluginrun.rs` and templates/run configs can invoke it, but no dedicated "Pub get" project action exists in the GUI | `src/pluginrun.rs` unit tests (`uses_network("flutter pub get")`) | Gap: no standalone package-command action |

## Smallest incomplete workflow with high user impact

**Flutter/Dart SDK discovery and standalone package commands.**

- On Windows, plugin commands assume `flutter`/`dart` are on PATH. A user
  whose Flutter SDK is installed elsewhere (common with fvm, zipped SDKs or a
  separate drive) has no UI to point Rust Studio at it; LSP, DAP and run
  configurations all fail with a generic spawn error.
- The same gap appears in the Flutter project wizard (parity matrix rows 3–4:
  no Flutter SDK path step and no Dart SDK page) and in project use (no
  standalone `flutter pub get` / `dart pub get` action after editing
  `pubspec.yaml`).

Recommended smallest slice, in order:

1. **Settings entry: Flutter SDK path.** Persist an optional directory in
   settings; resolve `bin/flutter.bat` and `bin/dart.bat` from it and prefer
   those over PATH in `pluginlsp::command_for` (and for run/DAP child
   processes). Validate the path on entry and show the resolved `flutter
   --version` result. This touches one setting, command resolution and one
   dialog test.
2. **Project action: Pub get.** Add a "Pub get" action that runs `flutter pub
   get` (or `dart pub get` for pure Dart) hidden in the Build panel with the
   existing Stop/Rerun streaming, using the SDK path from step 1. The run
   infrastructure and network-command classification already exist.

Not implemented in this session: no settings/UI code was changed for these
two items. The rest of the plugin infrastructure listed above is already
present and was not duplicated.

## Notes and limits

- Real-server checks were recorded on 2026-12-24 (see parity matrix); they
  were not re-run on 2026-12-26.
- The Dart code-action regression added this session runs against the fake
  Dart plugin server in `src/studio.rs::dart_editor_commands_ask_the_plugin_server`;
  it proves the production routing and edit application path, not a real Dart
  Analysis Server response.
- Plugin fixture counts asserted by `tests/plugins.rs` were left unchanged
  (no new plugin manifests or fixture contributions were added).
