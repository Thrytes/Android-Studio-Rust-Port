# Dart & Flutter in Rust Studio

Rust Studio drives Dart and Flutter as plugin-provided child processes: the IDE
never loads Dart code into its own process, it starts `dart`, `flutter` and the
debug adapter and reads their output. Dart language support is M1-complete;
the Flutter run/debug work (M2) is in progress. [`plugins.md`](plugins.md) is
the full plugin reference; this page is the practical guide.

## Prerequisites

- `dart` and `flutter` on `PATH`. On Windows these are usually `.bat` shims
  (`flutter.bat`); Rust Studio resolves them through `PATHEXT` and runs them as
  `cmd.exe /c <shim> <args>`, so they start the same way they would in a shell.
- An Android toolchain (Android SDK + Gradle) to build a generated Flutter
  app. Verified on this machine with Flutter 3.50.1 stable / Dart 3.14.0:
  `flutter create` and `flutter build apk --debug` both succeed - the debug APK
  was 150.79 MB and took 299.4 s to build (`.coding-progress/PLUGIN-M2-EVIDENCE.md`).
  Sample acceptance (`.coding-progress/DART-FLUTTER-ACCEPTANCE.md`):
  `flutter create` wrote 162 files, `flutter analyze` was clean, flagged
  `Undefined name` at `lib\main.dart:5:3` after an injected symbol (exit 1) and
  was clean again after a byte-identical revert, and `flutter test` passed -
  every command exited 0 except the injected-error analyze.
- `adb` on `PATH` and a connected device or running emulator for anything that
  deploys.

## Install the Dart & Flutter plugin

A plugin is a folder with a `plugin.toml` manifest and optional assets - there
is no code to compile. Easiest: open **Plugin Registry** in the Build panel and
press **Install Dart & Flutter** in the built-in catalog (it writes the
manifest and reloads the registry). Or copy the fixture by hand:

1. Create `%APPDATA%\RustStudio\plugins\dart-flutter\`.
2. Copy `fixtures\plugins\dart-flutter\plugin.toml` into it, directly inside
   the plugin folder.
3. Make sure there is no file named `disabled` next to `plugin.toml`.
4. Restart Rust Studio: the plugins folder is scanned at startup. It can also
   be reloaded from the Plugins dialog (Build panel, **Plugin Registry**,
   **Reload**): a folder with a `disabled` marker stays skipped, and a bad path
   keeps the old registry.

The manifest contributes:

- `[contributes.lsp.dart]` - `dart language-server --protocol=lsp`, the Dart
  Analysis Server for `.dart` files;
- `[contributes.dap.dart]` - `flutter debug-adapter`, the Dart debug adapter;
- `[contributes.run.flutter]` - the run target `Flutter Run`, command
  `flutter run -d {device}`, requires a device;
- `[contributes.templates.flutter_app]` - the wizard template `Flutter App`,
  command `flutter create --org {org} {name}`;
- `[contributes.toolwindows.devtools]` - the tool window `Flutter DevTools`,
  command `dart devtools --no-launch-browser --machine {vm_service}`, needs a
  running app's VM service URI;
- `[contributes.toolwindows.pub_get]` - `Flutter Pub Get`, command
  `flutter pub get`;
- `[contributes.toolwindows.pub_upgrade]` - `Flutter Pub Upgrade`, command
  `flutter pub upgrade`;
- `[contributes.toolwindows.analyze]` - `Flutter Analyze`, command
  `flutter analyze`;
- `[contributes.toolwindows.doctor]` - `Flutter Doctor`, command
  `flutter doctor`;
- `[contributes.filetypes]` - `.dart` maps to language `dart`.

To check it loaded, open the Build panel's **Plugin Registry** button: the
dialog shows the summary (`N plugin(s), N server(s), N error(s)`), the loaded
plugin ids, every resolved server and every load error.

## Create a Flutter project from the wizard

1. Open **New Project** from Welcome.
2. On the template page choose **Flutter App** - the card only appears when the
   plugin is loaded. It shows the command template.
3. **Next**, then fill in Name, Package name and Save location. The name must
   be a Dart package name (lowercase letters, digits and underscores): the
   template uses it as the folder `flutter create` makes. The package needs at
   least two segments (`com.example.flutter_app`); the part before the last
   segment becomes `{org}`.
4. The Configure page previews the expanded command. For package
   `com.example.flutter_app` and name `flutter_app` it is:
   `flutter create --org com.example flutter_app`.
5. **Finish** runs that command hidden in the Save location, then opens the new
   project with `lib/main.dart`. The Android-only fields (Language, Minimum
   SDK) are not shown for a plugin template; Finish is disabled while the
   command runs (`Creating…`).

The wizard refuses a destination that already exists and a name that is not a
valid Dart package name before any process starts.

## Run a Flutter target

1. Pick a device in the toolbar device menu - the same device list Android runs
   use. Its serial fills `{device}`.
2. Pick `Flutter Run` in the run configuration dropdown; the entry shows its
   template, e.g. `Flutter Run  (flutter run -d {device})`.
3. Press **Run**. The command is expanded at run time
   (`flutter run -d emulator-5554`), starts hidden in the project root and
   streams into the Build panel like a Gradle run, so Stop (kills the process
   tree) and Rerun work as usual.

While a plugin run is running, the Build panel shows **Hot Reload** (`r`) and
**Hot Restart** (`R`) buttons that write the key to the process stdin
(`Studio::send_run_input`). They are hidden for non-plugin configurations and
when nothing runs.

Without a selected device the run is refused with `Select a device first.`
**Rebuild** is not available for plugin configurations - use Run.

**Real-device acceptance (recorded 2026-12-23, Redmi 6A API 28
`dea7de7b7d29`).** `tests/flutter_device_acceptance.rs` drives the shipped
fixture through `Studio::run_active`: `flutter run -d dea7de7b7d29` built,
installed and launched the probe app, its output printed the Dart VM service
URI (`http://127.0.0.1:51708/0SnPLrUEK3M=/`), `send_run_input("r")` produced a
confirmed reload (`Reloaded` in the run log), the DevTools tool window started
`dart devtools --no-launch-browser --machine <uri>` and reported
`server.started` on `127.0.0.1:9100`, and `q` ended both the run and the app
process. The test is ignored by default; set `RUSTUDIO_FLUTTER_DEVICE`, and
`RUSTUDIO_FLUTTER_PROJECT` (a Flutter project folder) plus optionally
`RUSTUDIO_FLUTTER_PACKAGE` (default `com.example.probe_app`).

On the Redmi 6A the first install failed with
`INSTALL_FAILED_USER_RESTRICTED: Install canceled by user` until **Developer
options > Install via USB** and **USB debugging (Security settings)** were
enabled on the phone. Hot Restart (`R`) is not recorded on a device yet.

## Editor features

Because the editor commands now ask the plugin server that serves the file,
a `.dart` file gets server completions (Ctrl+Space), hover (F1), go to
definition, format, code actions, rename, signature help and the server
outline. The status bar names the running server (`Dart LSP`). This is proven
with a fake Dart server in `dart_editor_commands_ask_the_plugin_server`; the
real Dart Analysis Server answers the same requests in the opt-in
`tests/dart_flutter_acceptance.rs`.

Syntax colouring (`src/highlight.rs`) handles `.dart` in both the one-shot
and incremental editor paths: keywords and core types (`class`, `final`,
`Future`), annotations (`@override`), line/doc/block comments, strings/chars
and numbers. It is a hand-written highlighter with fixed colours, not a
semantic analyser; triple-quoted strings, string interpolation and semantic
type/function colours are not distinguished. The same keyword table approach
covers the other common plugin languages (Python, TypeScript/JavaScript, Go,
C/C++, C#, PHP, Swift, Lua, Ruby, Shell, SQL, YAML, TOML, JSON, HCL,
Protobuf, GraphQL) with their `#`/`--` comment markers.

## DevTools and the Widget Inspector

The Build panel's **Plugin Tools** button opens the tool windows contributed by
loaded plugins. **Flutter DevTools** runs
`dart devtools --no-launch-browser --machine {vm_service}`: start the app with
`Flutter Run` first so the run output contains the Dart VM service URI
(`http://127.0.0.1:<port>/<token>/`), then pick the tool window. The dialog
shows the command, its state (`running`/`exited`), its output (the DevTools
server URL) and Stop/Close buttons. The Flutter Widget Inspector is inside
DevTools. A required input that is missing is refused with a message; the
command never starts with an empty value.

Proven on the Redmi 6A: the acceptance test opened the tool window with the
VM service URI from the running app, and DevTools answered `server.started` on
`127.0.0.1:9100`. The DevTools page itself (and the Widget Inspector inside
it) was not opened in a browser here.

## Debugging: what works today

The Debug button now starts a Dart/Flutter DAP session when a plugin run
configuration is selected; Android configurations keep the Java/JDWP debugger.
Honest split, backed by `src/studio_debug.rs`, `src/dapdebug.rs`,
`src/dapclient.rs`, `src/gui.rs` and the tests listed below:

Implemented and automated-tested (deterministic fake adapter process):

- **Adapter selection.** `Studio::debug_active` picks the DAP adapter from the
  selected plugin configuration's plugin (`contributes.dap.<language>`); for
  `Flutter Run` that is the plugin's `dart` adapter. The Dart program is the
  active `.dart` file when one is open, otherwise `lib/main.dart`. A Flutter
  configuration without a selected device is refused with `Select a device
  first.`; a plugin configuration with no DAP contribution says so clearly.
- **Session lifecycle.** `initialize` then `launch`; an `initialized` event
  sends `setBreakpoints` for every Dart breakpoint plus `configurationDone`.
  Responses are matched by `request_seq` (with a command fallback); failed
  `initialize`/`launch` ends the session with the adapter message, other
  failed requests show an error and restore the previous running state when
  appropriate. `exited`/`terminated`, an event-channel disconnect and an
  unexpected adapter process exit end or fail the session with a readable
  banner.
- **Breakpoints.** Editor gutter clicks work on `.dart` files before and during
  a session. `setBreakpoints` uses forward-slash paths and sorted lines;
  adapter results mark each breakpoint verified or rejected with the adapter's
  message, and unresolved breakpoints are listed in the Debugger window.
  Java breakpoint behavior is unchanged.
- **Paused state and Debugger window.** `Studio::poll` drains at most 64 DAP
  messages per call from the non-blocking event channel (repaint interval
  120 ms while a DAP session is live). A `stopped` event requests `threads`,
  `stackTrace`, `scopes` and non-expensive `variables`; the top frame opens in
  the editor at the paused line. The Debugger window shows `Paused · Dart DAP`,
  current location, threads, frames, scopes and variables, adapter output and
  unresolved breakpoints.
- **Frame selection and controls.** Selecting a frame requests its scopes and
  variables and navigates to its source location when available. Continue,
  Pause, Step Over, Step Into, Step Out and Stop are enabled according to the
  session state; DAP sessions show Continue/Stop rather than the JDWP
  Resume/Detach labels. `continued` returns the session to Running.
- **Cleanup.** Stop ends a Dart DAP session gracefully: it sends `terminate`
  (the Flutter adapter runs `app.stop` for the launched app and waits for it),
  waits up to 3 s for the response or a `terminated`/`exited` event, then sends
  `disconnect` with `terminateDebuggee: true`, waits up to 1 s for that
  response, and only then kills the adapter process tree and clears pending
  requests and language state. Closing a project or switching projects stops
  a live Dart session as well as any JDWP session. The fake-adapter
  regression test `stop_sends_terminate_and_waits_for_the_adapter_to_stop_the_app`
  proves the order and that the adapter's stop work finishes before the kill;
  adapters that reject `terminate` still fall through to the bounded wait and
  the kill.
- **Tests.** 11 `dapdebug` unit tests and the `studio_debug::tests`
  fake-adapter integration cases cover selection, start, launch failure,
  breakpoint registration and mid-session changes, rejected breakpoints,
  stopped event, opening the paused source, frames, frame variables, continue,
  steps, pause, failed scopes request, graceful stop (terminate, bounded wait,
  disconnect with `terminateDebuggee`, then kill), project switch, unexpected
  exit and the JDWP tests. GUI tests
  `debug_button_runs_a_dart_session_with_gutter_breakpoint_and_debugger_controls`
  and `debug_button_reports_a_plugin_configuration_without_a_debug_adapter`
  drive the gutter, Debug button, Debugger controls and Stop through
  egui_kittest.

Real-adapter tested:

- The real `flutter debug-adapter` (Flutter 3.50.1) answered a DAP `initialize`
  with a 611-byte response (`.coding-progress/PLUGIN-M2-EVIDENCE.md`).
- **Real-device debug session (PASS, 2026-12-24, Redmi 6A Android 9 API 28
  `dea7de7b7d29`).** The ignored test
  `flutter_debug_breakpoint_step_continue_stop_on_a_real_device` in
  `tests/flutter_device_acceptance.rs` passed in 67.87 s
  (`RUSTUDIO_FLUTTER_DEVICE=dea7de7b7d29`, probe app rebuilt with
  `flutter create` under `com.example.probe_app`,
  `RUSTUDIO_FLUTTER_BREAK_LINE=13`). Real `flutter debug-adapter` flow observed:
  `initialize`/`launch`, adapter `initialized` -> `setBreakpoints` for
  `lib/main.dart` line 13 + `configurationDone`, breakpoint resolved
  (`verified: true`), `stopped` (reason `breakpoint`) paused at
  `main.dart:13` in `MyApp.build` with locals `context`, `this` and `title`,
  one Step Over paused again (reason `step`, line 13 column 5), Continue
  returned to Running, and Stop sent `disconnect` and stopped the adapter.
  With that build the probe app process on the device was still present 30 s
  after Stop (the test prints the pid but does not assert it is gone; it had
  to be force-stopped manually). A first run without force-stopping a stale
  app process missed the breakpoint for 600 s; stopping the app first made the
  run pass. **Update 2026-12-26:** Stop now sends `terminate` first and waits
  before `disconnect` (see Cleanup above). This is covered by a fake-adapter
  regression test (`stop_sends_terminate_and_waits_for_the_adapter_to_stop_the_app`,
  plus `shutdown_message_matching_only_accepts_shutdown_messages`). The
  real-device re-run is still pending: no Android device was attached on
  2026-12-26 (`adb devices -l` empty), so the device-side app cleanup is not
  yet externally verified with the new code.

Not verified:

- Hot Restart (`R`) is not yet recorded on a device (Hot Reload is).
- Conditional/exception breakpoints, watch/evaluate expressions, attach and
  multiple simultaneous debug sessions are not in the Debugger window.
- No Compose rendering host, native Flutter Widget Inspector, or plugin
  marketplace.

Until a device is connected, use `flutter run` from a terminal for a real-device
breakpoint session; Rust Studio can edit the project, run the configured target,
run the headless MCP tools, hot reload, and open DevTools from **Plugin Tools**
once a run prints its VM service URI.

## How this compares to Android Studio

The official Flutter and Dart plugins in Android Studio are the reference; the
full matrix is `.coding-progress/DART-FLUTTER-AS-PARITY.md`. Of 19 documented
behaviors, 5 are proven, 8 are partial, 6 are not implemented and 0 are
blocked.

- Proven: analysis on the fly, running on the Redmi 6A, Hot Reload, sending app
  output back to the IDE, and launching DevTools.
- Gap 1: debugging with breakpoints - the Debug button starts the plugin Dart
  adapter, syncs Dart breakpoints with adapter verification, pumps DAP events
  in `Studio::poll` and shows frames/variables with Continue/Pause/Step/Stop.
  This is covered by fake-adapter unit and GUI tests; the real adapter answered
  `initialize`, but a real-device breakpoint session is not recorded (no device
  attached on 2026-12-24).
- Gap 2: hot reload / hot restart - the Build panel buttons (`r`/`R`) exist
  for plugin runs, Hot Reload and DevTools are proven on the Redmi 6A (Hot
  Restart is not yet), and the Widget Inspector page itself was not opened.
- Gap 3: Dart editor intelligence - completion, hover, definition, format,
  code actions, rename, signature help and outline now go to the plugin
  server; proven with a fake server, and the real server answers the same
  requests in the opt-in acceptance test. Editing-only assists such as
  Flutter-specific quick fixes and live templates are still missing.

The Widget Inspector is reached through the DevTools tool window (M3).

## Troubleshooting

- **Plugin missing from the Plugins dialog** - it was skipped before
  registration:
  - `disabled` marker: `%APPDATA%\RustStudio\plugins\dart-flutter\disabled`
    exists. Delete it and click **Reload** in the Plugins dialog (or restart).
  - API mismatch: the host is API 3.5 (`305`). A 3.x manifest loads, a 4.x one
    is skipped silently. Set `api = 305`.
  - Parse error: malformed `plugin.toml` (missing `id` or `api`, a contribution
    without `command`). The dialog lists it as `<manifest path>: <message>`.
  - Also silent: the folder is not a direct subdirectory of the plugins
    directory, has no `plugin.toml`, or its id was already loaded.
- **Dart server does not start** - the studio records
  `could not start language server: ...`, usually because `dart` is not on
  `PATH`.
- **`Select a device first.`** when running `Flutter Run` - connect a device
  (check `adb devices`) or start an emulator, then select it in the device
  menu.
- **Wizard refuses to create** - the destination already exists, or the name
  is not a lowercase Dart package name; both errors are shown on the Configure
  page.
- **Debug on a Flutter configuration fails** - `Select a device first.` means
  no target device is selected. `The <label> configuration cannot be debugged:
  plugin <id> contributes no debug adapter for it.` means the plugin has no
  `[contributes.dap.<language>]` entry. `No dart debug adapter is registered`
  means the Dart & Flutter plugin is not loaded. Keep a `.dart` file open or
  keep `lib/main.dart`; Android configurations still use the Java/JDWP
  debugger.
- **`INSTALL_FAILED_USER_RESTRICTED: Install canceled by user`** - the phone
  refused the debug APK (seen on the Redmi 6A, MIUI). Unlock the phone, turn on
  Developer options > Install via USB (and USB debugging security settings),
  then run again and accept the install prompt on the phone; the install then
  succeeds (verified on the Redmi 6A).

More detail: [`plugins.md`](plugins.md) for the manifest reference, the
registry rules and the security model; `.coding-progress/PLUGIN-M2-EVIDENCE.md`
and `.coding-progress/PLUGIN-M2-WIRING.md` for the recorded evidence and the
M2 integration plan.
