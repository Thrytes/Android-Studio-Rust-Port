# Plugin support: how Rust Studio does it and what can be done

Date: 2026-12-23. Scope: how Rust Studio handles plugins compared with Android
Studio, what this means for the plugins people actually install, and the M3
slices that landed with this note. Every claim about the tree is from a read or
a run on this machine.

## How Rust Studio handles a plugin

A Rust Studio plugin is a folder with a `plugin.toml` manifest. The host never
loads plugin code into its process: every contribution is a child process the
host starts hidden and talks to over stdio.

| Step | Code | What it does |
| --- | --- | --- |
| Parse | `src/pluginmanifest.rs` | Reads the `plugin.toml` subset (strings, ints, string arrays, tables). Unknown keys and tables are skipped so a newer manifest still loads. `id` and `api` are required; each contribution needs `command`. |
| Load | `src/pluginregistry.rs` | Scans `<home>\RustStudio\plugins\<dir>\plugin.toml`, skips `disabled` markers, other API major lines and duplicate ids, and keeps the first server per language. `reload_from_dir` rescans in place. |
| Resolve | `src/pluginrun.rs`, `src/pluginlsp.rs` | Turns contributions into run configs, templates, tool windows and launchable commands (`{placeholder}` expansion, `PATHEXT`/`.bat` resolution through `cmd.exe`). |
| Use | `src/studio.rs`, `src/studio_debug.rs`, `src/gui.rs` | Routes `.ext` files to the plugin server (LSP), starts debug adapters (DAP), joins run configs to the run picker, offers templates in the wizard, and runs tool windows. |

Contribution tables today: `lsp`, `dap`, `run`, `templates`, `commands`
(parsed only), `toolwindows` (new, M3) and `filetypes`.

## What Android Studio plugins are, and what can be carried over

Android Studio plugins are JVM code compiled against the IntelliJ Platform API.
They draw UI, hook the PSI, and call IntelliJ services in process. Rust Studio
is not that platform, so binary JetBrains plugins cannot load. What can be
carried over is the process behind the plugin:

| Android Studio plugin style | Rust Studio equivalent | Status |
| --- | --- | --- |
| Language plugin that wraps a language server (Dart, Python/pyright, TypeScript, YAML, Go/gopls, clangd, ...) | `[contributes.lsp.<lang>]` + `[contributes.filetypes]` | Works: diagnostics, completion, hover, definition, format, code actions, rename, signature help and outline. Proven with a fake server for a Dart document; real servers proven for Dart, TypeScript, Python and YAML. |
| Flutter/Dart plugin debug adapter | `[contributes.dap.<lang>]` | Handshake and teardown work; no breakpoint/stack/variables UI and no event loop in the UI yet. |
| Run configurations contributed by a plugin | `[contributes.run.<key>]` | Works: joins the run picker, expands `{device}`, streams to the Build panel. Hot reload/restart buttons write to the running child's stdin. |
| Project templates | `[contributes.templates.<key>]` | Works: Flutter App card in the wizard runs `flutter create`. |
| Tool windows (DevTools, widget inspector, log viewers) | `[contributes.toolwindows.<key>]` | M3 slice landed: the Build panel's **Plugin Tools** dialog lists the windows, runs the command hidden and shows output. `{vm_service}` is filled from the active run's Dart VM service line. |
| Binary Kotlin/JVM plugin logic (Flutter Property Editor, live templates, inspection rules) | None | Out of scope by design; needs host code or an external process with its own protocol. |
| Marketplace install/update | Built-in catalog: 19 ready manifests with an **Install** button and a server-on-PATH status in the Plugins dialog | One-click manifest install landed; no Marketplace download or update check yet (M4). |

## What landed in this session

0. **Built-in plugin catalog.** `src/plugincatalog.rs` holds complete manifests
   for Dart & Flutter, Python, TypeScript & JavaScript, Go, Rust, C/C++,
   Java, Kotlin, Ruby, PHP, Swift, C#, Lua, YAML, JSON, HTML, CSS, Shell
   (Bash) and SQL, each with the server binary and an install hint. The
   Plugins dialog lists them with an **Install** button and `<server> on PATH`
   or `<server> missing - <hint>`; `Studio::install_catalog_plugin` writes
   `<plugins>/<id>/plugin.toml` and reloads the registry in place.

1. **M3 declarative tool windows.** `[contributes.toolwindows.<key>]` parses
   (`label`, `command`, `requires`), the registry keeps them, `Studio` runs one
   at a time through the existing hidden `Run` plumbing (`open_tool_window`,
   `stop_tool_window`, `close_tool_window`), and the Build panel's **Plugin
   Tools** button opens a dialog with the list, state, output and Stop/Close.
   Placeholders: `{project}`, `{device}`, `{vm_service}`. A missing required
   input is refused with a message. The Dart & Flutter fixture contributes
   `Flutter DevTools` (`dart devtools --no-launch-browser --machine {vm_service}`),
   which serves the DevTools UI including the Flutter Widget Inspector.
2. **Dart/Flutter editor intelligence wired.** The Kotlin-only guards in go to
   definition, hover, find usages, format, completion, code actions, rename,
   signature help and document symbols were replaced by one check:
   `Studio::lsp_language_for` asks the plugin server that owns the file, and
   only while the running client serves that language. The status bar names
   the server (`Dart LSP`, ...). Kotlin keeps the built-in server.
3. **Tests.** Manifest parse/round-trip + missing-command error; registry
   reload; tool window collection; `vm_service` log parsing; two studio tests
   with fake commands (including a fake `flutter run` that prints the VM
   service line); a GUI test that clicks **Plugin Tools**, starts a fake tool
   window, checks its output and closes it; a fake-server test that checks
   hover, completion, document symbols, definition and the status line for a
   Dart file.

## Real device acceptance (Redmi 6A, API 28, `dea7de7b7d29`)

- `adb devices` lists the phone; Flutter 3.50.1 / Dart 3.14.0 are installed.
- A probe project was created with `flutter create --org com.example
  --project-name probe_app probe_app` under the temp folder.
- The first install failed with `INSTALL_FAILED_USER_RESTRICTED: Install
  canceled by user`. After **Developer options > Install via USB** and **USB
  debugging (Security settings)** were enabled on the phone, `adb install -r`
  returned `Success`.
- `tests/flutter_device_acceptance.rs` (ignored, env-gated) then passed in
  43.17 s through `Studio::run_active`: `flutter run -d dea7de7b7d29` built,
  installed and launched the app, the run log gave the VM service URI
  `http://127.0.0.1:51708/0SnPLrUEK3M=/`, `send_run_input("r")` produced a
  confirmed `Reloaded`, the `Flutter DevTools` tool window ran
  `dart devtools --no-launch-browser --machine <uri>` and reported
  `server.started` on `127.0.0.1:9100`, and `q` ended both `flutter run` and
  the app process.
- Not yet observed: Hot Restart (`R`) on the device, the DevTools page in a
  browser, and a Dart debug session with breakpoints on the device.

## What can be done next

1. Extend the device acceptance to Hot Restart and the Dart debug adapter
   (breakpoint round trip) on the Redmi 6A.
2. Offer one-click server install / server setup commands per catalog entry
   when the binary is missing (still no plugin code in the IDE process).
2. DAP UI for plugin adapters: event pump in `Studio::poll`, breakpoint sync
   (`setBreakpoints`), Debugger window stack frames/variables for the DAP path.
3. Consume `[contributes.commands]` in the command palette.
4. Per-plugin settings page and Dart grammar highlighting (rest of M3).
5. Install UI, capability enforcement and marketplace prep (M4).
