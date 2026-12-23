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
is no code to compile. There is no install UI yet (planned for M4), so copy it
by hand:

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
when nothing runs, and no device run is proven end to end yet.

Without a selected device the run is refused with `Select a device first.`
**Rebuild** is not available for plugin configurations - use Run. A real
`flutter run` on a device is not recorded in the evidence yet: no device was
attached when M2 was probed.

## Editor features

Because the editor commands now ask the plugin server that serves the file,
a `.dart` file gets server completions (Ctrl+Space), hover (F1), go to
definition, format, code actions, rename, signature help and the server
outline. The status bar names the running server (`Dart LSP`). This is proven
with a fake Dart server in `dart_editor_commands_ask_the_plugin_server`; the
real Dart Analysis Server answers the same requests in the opt-in
`tests/dart_flutter_acceptance.rs`.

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

Not yet proven against an on-device app: the Redmi 6A refused the debug APK
install (`INSTALL_FAILED_USER_RESTRICTED`, a MIUI USB-install setting), so no
VM service URI was produced by a real `flutter run` on this machine.

## Debugging: what works today

Honest split, backed by `src/studio_debug.rs`, `src/dartdebug.rs`,
`src/dapclient.rs` and `.coding-progress/PLUGIN-M2-EVIDENCE.md`:

Works:

- Adapter resolution from `contributes.dap.dart`: the registry resolves
  `flutter debug-adapter`.
- `start_dart_debug` starts the adapter as a real DAP child when no JDWP
  client is attached. The child lives in Studio's `dap_client` field, and
  `stop_debug_session` tears it down.
- `initialize` and `launch` framing are unit-tested.
- A real Flutter 3.50.1 debug adapter answered `initialize` - an ignored test,
  run with `RUST_STUDIO_REAL_FLUTTER=1`.
- `dap_next_event` reads one framed adapter message from the event reader with
  a bounded 250 ms wait, so an idle adapter reports a timeout instead of
  parking the caller; a session without an event reader falls back to the
  blocking read-one on the adapter's stdout.

Does not work yet:

- No breakpoint UI.
- No stack or variables UI.
- No DAP event pump loop in the UI.
- Hot reload/restart is unproven end to end: the Build panel has **Hot
  Reload** (`r`) and **Hot Restart** (`R`) buttons for a running plugin run,
  but the Redmi 6A refused the APK install, so no on-device run was observed.
  DevTools is available from **Plugin Tools** once a run prints its VM service
  URI.

Until then, use `flutter run` from a terminal for a real Flutter debug session;
Rust Studio can still edit the project and run the configured target.

## How this compares to Android Studio

The official Flutter and Dart plugins in Android Studio are the reference; the
full matrix is `.coding-progress/DART-FLUTTER-AS-PARITY.md`. Of 19 documented
behaviors, 1 is proven, 9 are partial, 8 are not implemented and 1 is blocked.

- Proven: analysis on the fly - the real Dart Analysis Server reports and clears
  `.dart` problems.
- Gap 1: debugging with breakpoints - no Dart session UI; Debug still starts JDWP.
- Gap 2: hot reload / hot restart - the Build panel buttons (`r`/`R`) exist for
  plugin runs, and DevTools opens from **Plugin Tools**, but a device run is
  unproven (the Redmi 6A refused the APK install with a MIUI user-restriction
  error).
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
- **Run/Debug looks Android-only** - the Debug button is JDWP; only the Java
  debugger is attached today.
- **`INSTALL_FAILED_USER_RESTRICTED: Install canceled by user`** - the phone
  refused the debug APK (seen on the Redmi 6A, MIUI). Unlock the phone, turn on
  Developer options > Install via USB (and USB debugging security settings),
  then run again and accept the install prompt on the phone.

More detail: [`plugins.md`](plugins.md) for the manifest reference, the
registry rules and the security model; `.coding-progress/PLUGIN-M2-EVIDENCE.md`
and `.coding-progress/PLUGIN-M2-WIRING.md` for the recorded evidence and the
M2 integration plan.
