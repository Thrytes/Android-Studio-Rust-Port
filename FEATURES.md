# Rust Studio - feature inventory

A human overview of where the port stands. The per-row record is
`.coding-progress/features.json` (800 catalog rows) and
`docs/re/parity-ledger.md`; pending shared-file work is in
`docs/WIRING-QUEUE.md` and `.coding-progress/proposals/STATUS.md`.

## How to read the states

| State | Means |
|---|---|
| **passed** | End-to-end verified: the user-visible behaviour was exercised and a regression test proves it. |
| **wired** | The call path from the UI/model into the module exists and a regression test proves the behaviour. Not necessarily verified on a real device. |
| **helper** | The module is implemented and unit-tested but nothing in the app calls it yet. |
| **blocked** | Cannot progress without an authorized device/emulator, the Android SDK/JDK, or the Kotlin/Compose host. |

`partial` is the ledger's word for a wired slice with a documented gap; it is
counted separately below.

## Totals

800 catalog rows (ledger snapshot, 2026-12-21):

| passed | wired | partial | helper |
|---:|---:|---:|---:|
| 9 | 387 | 231 | 173 |

Since that snapshot the shared-file work kept moving: the wiring queue has 39
rows (29 `studio.rs` + 10 `gui.rs` functions), each with a support claim or a
recorded assessment, and the consolidated `studio.rs` / debugger patches have
been applied to the live tree. The library suite is **11194 passed** after that
(current suite; the latest full gate, `GATE-REPORT-14.md` at `447440d`,
recorded lib 11176 and GUI 169).

## Verified working (passed)

RS-013 close other tabs · RS-031 toggle line comments · RS-039 convert line
endings · RS-050 go to line and column · RS-083 Gradle task execution ·
RS-151 discover preview functions · RS-223 test results tree · RS-432 toggle
case of selection · RS-452 incremental editor search.

## By area

### IDE core

State: mixed - a broad wired surface.
Editors, tabs, project tree, search, navigation, history, terminal and the
inspectors are wired (`studio.rs`, `gui.rs` and their modules). Remaining gaps
are per-row and tracked in the wiring queue.

### Android integration

State: wired for sync/build/deploy; live device acceptance is recorded
(`.coding-progress/DEVICE-EVIDENCE.md`: 40 rows PASS, 0 FAIL, 1 SKIPPED-API28,
9 BLOCKED on the Redmi 6A, API 28, `dea7de7b7d29`, disconnected now).
Gradle sync, variant-aware resources, build through the project wrapper and
ADB deploy/launch are wired (`sync.rs`, `resources.rs`, `build.rs`, `adb.rs`).
The device and AVD managers are wired; emulator launch/stop, wireless QR
scanning and anything that needs a running guest still need a running
emulator/guest or a specific AVD profile (the Redmi 6A, `dea7de7b7d29`, is
disconnected now).

### Compose preview and layout editor

State: partial - discovery and configuration wired, rendering blocked.
Preview discovery, multipreview expansion, resource/locale/font-scale
configuration, interactive state toggles and the layout design tree are wired
(`composepreview.rs`, `multipreview.rs`, `layout_editor.rs`, `uicheck.rs`).
Compiling and drawing the composable is blocked on the Kotlin/Compose host;
canvas drag-and-drop for the layout editor is still gui work.

### Debugger

State: wired attach and event loop; stepping needs a live device.
JDWP transport, breakpoints, conditionals, logpoints, watches, coroutines,
smart step, run-to-cursor and the event poll are wired
(`debugger.rs`, `debugger_client.rs`, `studio_debug.rs`). Real stepping and
thread inspection still need a debuggable app and a recorded debug session
(not recorded; the Redmi 6A, `dea7de7b7d29`, is disconnected now).

### Rust Connect (device mirroring)

State: partial - helpers and the external mirror wired; the embedded pipeline
is implemented and unit/simulated-verified; live stream acceptance is not recorded.
External scrcpy mirroring and screenshot capture are wired. The embedded
mirror pipeline (protocol -> H.264 -> texture) is implemented and wired into
Studio/GUI; its live acceptance and the recording UI await a recorded device
session.

### Headless CLI, MCP and benchmarks

State: wired. `rstudio` subcommands (run/open/sync/build/test/inspect/
dependencies/profile), the read-only MCP stdio server and the benchmark
harness are wired (`main.rs`, `benchmarks/`).

### Language intelligence (Kotlin LSP)

State: wired; the server must be installed separately. Diagnostics, hover,
completion, go-to-definition, usages, rename, formatting, quick fixes,
parameter info and document/workspace symbols are wired through `lsp.rs` and
`kotlin_lsp.rs`.

### Plugins

State: M1 done, M2 in progress - manifest model, registry, Dart language routing and the Plugins dialog are in; plugin run configurations, the Flutter App wizard template and Dart/Flutter interactive debugging (plugin DAP adapter, breakpoint sync, Debugger pane frames/variables, continue/pause/step/stop) are wired, with the debug workflow covered by fake-adapter unit and GUI tests but not yet by a real-device breakpoint session. Android and Compose stay built-in; other toolchains are plugins (`docs/plugins.md`).

- **M1** Manifest (`plugin.toml` parse/install/disable/update, `HOST_PLUGIN_API = 305` in `src/pluginlifecycle.rs`), the contribution registry (`pluginregistry`) and the install directory under `%APPDATA%\RustStudio\plugins\`, with a `disabled` marker file to switch a plugin off - done.
- **Commands (helper)** `contributes.commands.<id>` parses `label` (defaults to the id) and `command` (required; a table without it fails with an error naming `contributes.commands.<id>`); repeated tables for one id merge and `to_text` writes them back (tests `parses_command_contribution_and_defaults_its_label`, `parses_command_label_and_merges_repeated_tables`, `missing_command_contribution_command_is_an_error`). No consumer yet - no command palette entry or other UI lists them.
- **M1** `.dart` files routed to the plugin's `dart language-server` through `LspClient`, restarting the client on a language switch (`lsp_serving`); Plugins dialog in the Build panel - done.
- **Registry reload (helper)** `Registry::reload_from_dir` clears the manifest-derived contributions and rescans the plugin folder, keeps host-added DAP adapters and keeps the previous registry when the folder is unreadable; unit tests cover added/removed/disabled plugins and the missing-dir error; the Plugins dialog Reload button calls it through `Studio::reload_plugins` (`pluginregistry`, `gui`).
- **M1** Real Dart Analysis Server acceptance passed (Dart 3.14, `cargo test --locked --lib real_dart_analysis_server -- --ignored`) - done. The sample acceptance `tests/dart_flutter_acceptance.rs` (ignored; needs Dart 3.14 on PATH and `RUSTUDIO_DART_LSP=1`) now proves diagnostics, completion, hover and document symbols through the real server over the plugin path; the UI wiring for completion, hover and the outline now routes to the plugin server (fake-server tested; real-server requests not yet driven from the UI). Parity summary against Android Studio: 5 PROVEN / 10 PARTIAL / 4 NOT IMPLEMENTED / 0 BLOCKED (`.coding-progress/DART-FLUTTER-AS-PARITY.md`); row 7 (debugging) is PARTIAL because a real-device breakpoint/step/continue/stop session passed on 2026-12-24 but clean app shutdown and advanced debugger UI remain.
- **M2** Run configurations from manifest entries join the run picker; `{device}` expands from the selected device, `requires = ["device"]` is enforced (`Select a device first.`) and plugin runs stream into the Build panel (`refresh_plugin_configs`, `start_plugin_run`; tests `plugin_run_configs_join_the_synced_variants`, `plugin_run_expands_the_selected_device`, `start_plugin_run_streams_a_fake_command_into_the_build_panel`) - wired; Flutter run on a Redmi 6A is recorded in `tests/flutter_device_acceptance.rs`.
- **M2** Hot reload plumbing: plugin runs spawn with piped stdin and `Studio::send_run_input(line)` writes one line to the running child (tests `run_stdin_reaches_the_child`, `send_run_input_without_a_running_build_is_an_error`); the Build panel has Hot Reload (`r`) and Hot Restart (`R`) buttons for a running plugin config - Hot Reload, DevTools and `q` quit are proven on a Redmi 6A; Hot Restart is covered by a GUI test only, and Stop still cancels the process instead of sending `q` (`docs/plugins.md`).
- **M2** Project templates in the New Project wizard: `Flutter App` runs `flutter create` as a hidden background child and opens the new project (`start_plugin_template`, `TemplateJob`; GUI test `welcome_wizard_lists_a_plugin_template`) - in progress.
- **M2** Dart/Flutter debugging: the Debug button on a plugin run configuration selects the plugin DAP adapter (`Studio::debug_active`), sends `initialize`/`launch`, syncs Dart gutter breakpoints with `setBreakpoints` and verification, drains DAP events in bounded `Studio::poll` batches, opens the paused source, shows threads/frames/scopes/variables, and routes Continue/Pause/Step Over/Into/Out/Stop; Stop, project close and project switch clean up the adapter; Android configurations keep JDWP. Covered by 11 `dapdebug` unit tests, 20 `studio_debug::tests` fake-adapter cases and two GUI tests (`debug_button_runs_a_dart_session_with_gutter_breakpoint_and_debugger_controls`, `debug_button_reports_a_plugin_configuration_without_a_debug_adapter`) - implemented and automated-tested; the real Flutter debug adapter answered `initialize`, and a real-device breakpoint/step/continue/stop session passed on the Redmi 6A on 2026-12-24 (67.87 s; the app process needed a manual force-stop after Stop).
- **M2 evidence** Flutter 3.50.1 stable on the machine: `flutter create` works, `flutter build apk --debug` succeeds (150.79 MB APK, 299.4 s), `flutter debug-adapter` answers a DAP `initialize` (611-byte response) - `.coding-progress/PLUGIN-M2-EVIDENCE.md`. Other plugin language servers passed real-server LSP acceptance on 2026-12-24: Dart 3.14, Pyright 1.1.414, TypeScript 6.1.0 / tsc 5.9.3, YAML 2.0.0 and Bash 5.8.1 (`tests/*_acceptance.rs --ignored`).
- **M2 remaining** Clean app shutdown after Stop, Hot Restart device run, Widget Inspector page inside DevTools (grouped with M3).
- **M3** Declarative tool windows (`Plugin Tools` dialog; parsed in the manifest), basic built-in syntax colouring for Dart and common plugin languages (`src/highlight.rs`: keywords, comments, strings, numbers, annotations), a per-plugin settings page (`[contributes.settings.<key>]` tables; edited in the Plugins dialog, persisted in the workspace settings, expanded as `{settings.<key>}` in run/tool-window templates), plugin commands (`[contributes.commands.<id>]` listed in the Plugin Tools dialog and run into the Build panel), and plugin-declared grammars (`[contributes.grammars.<lang>]` keyword/comment tables registered into the highlighter) - done for the command-backed / built-in path. Opening the Widget Inspector page from DevTools is still planned; unknown manifest tables are skipped, so a manifest that carries them still loads.
- **Headless agent control (MCP)** `rstudio mcp` now offers `write_source` and `run_command` (hidden child in the project root, timeout, bounded output) plus plugin tools `list_plugins`, `plugin_catalog`, `install_plugin`, `set_plugin_enabled` and `run_plugin`, so an agent can inspect, edit, execute and manage plugins without the GUI or mouse (`docs/mcp.md`; bin tests + `tests/cli.rs` fake-adapter end-to-end, including a plugin install/list/disable/run round trip) - implemented and tested.
- **M4** Host capability enforcement - the `spawn` gate (plugin runs, tool windows, DAP adapters), the `project-read` gate (language servers), the `project-write` gate (project templates) and the `network` gate are live through `Studio::require_plugin_capability` (unit + GUI tests). The `network` gate applies both to entries that `requires = ["network"]` and to commands whose program tokens are known network verbs (`git`, `curl`, `npm install`, `flutter pub get`, ...). A searchable Marketplace dialog (catalog + external JSON listing, one-click install, `curl.exe` downloads of remote manifests and zip packages with SHA-256 verification before extraction) ships; public-key package signing is still planned. Stop sends `q` to a running plugin command (Flutter) before killing it, so the app shuts down cleanly.

### VS Code settings import

State: helper - the mapping function is unit-tested; no UI entry.

`vscodeimport::map_settings` maps a VS Code `settings.json` (JSONC) to Rust Studio portable settings for exactly `editor.fontSize`, `editor.tabSize` and `editor.formatOnSave`; every other key - and a mapped key whose value is an object, array or null - is reported as skipped (`src/vscodeimport.rs`, 10 unit tests). Nothing calls it yet: the Settings dialog's portable import accepts Rust Studio's own string-valued JSON, not VS Code's. Keybindings, snippets and extensions are not imported (`docs/vscode-import.md`).

## Blocked

- Compiling and drawing a Compose preview - needs the external Kotlin compiler
  and Compose runtime.
- Live emulator/device sessions: emulator launch, embedded mirror, screen
  recording, logcat from a device, stepping a debugger, wireless pairing by QR.
  Device rows are recorded (`DEVICE-EVIDENCE.md`: 40 PASS, 0 FAIL, 1
  SKIPPED-API28, 9 BLOCKED); the Redmi 6A (API 28, `dea7de7b7d29`) is
  disconnected now, and emulator/AVD-specific rows still need a running guest.
- Real Gradle build/test acceptance - 4/4 real-environment suites PASS
  (`REAL-TOOLCHAIN-REPORT.md`); no pinned public project yet (`realProjects`
  is empty).
- Packaging output is unsigned.

Formatting/lint status (verified 2026-12-23): `cargo clippy --locked --lib -- -D warnings`
passes (exit 0). `cargo fmt --check` currently fails only on files with uncommitted
worker edits (plugininstall.rs, pluginlifecycle.rs, pluginlsp.rs, pluginmanifest.rs,
studio.rs, tests/gui.rs, tests/plugins.rs) - not pre-existing debt; re-run once the
concurrent workers land (see `.coding-progress/blockers.md`).

## Test totals

- Library: 11194 passed (current suite; the latest full gate, `GATE-REPORT-14.md`
  at `447440d`, recorded 11176)
- GUI: 173 passed (current suite; the latest full gate, `GATE-REPORT-14.md` at
  `447440d`, recorded 169)
- CLI 18, LSP 14, terminal 5, workflow_e2e 12, subprocess_output 6
  (`GATE-REPORT-14.md` at `447440d`; counts drift as rows land)
