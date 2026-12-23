# Plugins

Rust Studio plugins add whole toolchains - Dart/Flutter first, then clangd,
Kotlin LSP, Python, JS - without linking foreign code into the IDE. Android
and Compose support stays built-in; everything else is a plugin.

> **Status.** M1 is **implemented**: `plugin.toml` manifests
> (`pluginmanifest`), the folder registry (`pluginregistry`), per-language
> LSP routing in the studio (`pluginlsp`) and the Plugins dialog. The parser
> also reads `contributes.commands` (`label`, `command`), but no host code
> consumes the parsed commands yet. M2
> (Flutter run/debug) is **in progress**: plugin run configurations join the
> run picker with `{device}` expansion, the `Flutter App` template is in the
> New Project wizard, and the Dart DAP launch request is written through the
> debugger transport. Running the app on a device, a breakpoint UI for DAP
> sessions and the Widget Inspector are not done. M3 has started: declarative
> tool windows (`[contributes.toolwindows.<key>]`) run a plugin command and
> show its output in the **Plugin Tools** dialog, and editor commands
> (completion, hover, definition, format, code actions, rename, signature help,
> outline) ask the plugin server that owns the file. A built-in catalog offers
> one-click installs for 19 major languages. Grammar highlighting and a
> per-plugin settings page are still planned; M4 (capability enforcement,
> marketplace download) is **planned**. Each section below says which
> milestone a feature belongs to.

## What a plugin is

A plugin is a directory containing a `plugin.toml` manifest and optional
assets (grammar files, templates, icons). The host reads the manifest and
registers the contributions it can act on.

The host never loads plugin code into its own process. Every plugin action is
performed by a **child process** the host launches - a language server, a
debug adapter or a CLI tool. The manifest only describes processes and files;
no Rust code needs to understand a plugin's language.

**Any language, not just Dart.** A plugin declares
`[contributes.lsp.<language>]`, `[contributes.dap.<language>]`, run
configurations, templates, named commands and filetypes for any language id;
the host launches whatever process the manifest names. `fixtures/plugins/` has development
fixtures for `dart-flutter`, `python-lsp`, `typescript-lsp`, `gopls`, `clangd`
and `rust-analyzer` - Dart/Flutter is one example in this document, not the
definition. Binary IntelliJ/JetBrains plugins that require the JVM IntelliJ
Platform API are not supported: the model is process-based (LSP/DAP/CLI) plus
`plugin.toml`.

## Manifest reference

Top-level keys:

| Key | Required | Meaning |
| --- | --- | --- |
| `id` | yes | Unique plugin id, e.g. `dart-flutter`. |
| `name` | no | Display name, e.g. `Dart & Flutter`; defaults to `id`. |
| `version` | no | Plugin version, e.g. `0.1.0`; defaults to empty. |
| `api` | yes | Manifest API version the plugin was built against. Current: `305` (host API 3.5, packed as major*100+minor). |
| `capabilities` | no | What the plugin may do: `spawn`, `project-read`, `project-write`, `network`. Parsed and kept; enforcement is M4. See [Security model](#security-model). |

The manifest API is versioned (`api = 305`). The number packs a major and a
minor as `<major> * 100 + <minor>`, so `305` is API 3.5; `HOST_PLUGIN_API` in
`src/pluginlifecycle.rs` is the host's own version. The folder registry
(`src/pluginregistry.rs`) accepts a plugin when its API is on the host's major
line (`api / 100 == HOST_PLUGIN_API / 100`): a 3.0 plugin loads on a 3.5 host,
a 4.0 plugin does not. The separate extension-listing model
(`src/pluginlifecycle.rs`) uses the same packing and only accepts extensions
on the same major line, so a host update can drop old entry points without
breaking older plugins silently.

### Contribution tables

| Table | Key is | Contribution |
| --- | --- | --- |
| `[contributes.lsp.<language>]` | language id | Language server command + args. Files are matched to the language by extension (`lsp::language_id`). |
| `[contributes.dap.<language>]` | language id | Debug adapter command + args. |
| `[contributes.run.<id>]` | run config id | `label`, `command` template, `requires` (e.g. `device`). |
| `[contributes.templates.<id>]` | template id | `label`, `command` template for the project wizard. |
| `[contributes.commands.<id>]` | command id | `label` (defaults to the id) and `command` template. Parsed only - no host consumer yet. |
| `[contributes.toolwindows.<key>]` | tool window key | `label` (defaults to the key), `command` template and optional `requires` (`device`, `project`, `vm_service`). The **Plugin Tools** dialog in the Build panel starts the command hidden and shows its output (M3). |
| `[contributes.filetypes]` | file extension | Language id (grammar mapping is planned for M3). |

Command templates support `{name}` substitution - `{device}`, `{project}`, `{org}`,
`{name}`, and for tool windows `{vm_service}` (the Dart VM service URI printed by
the active run) - filled in by the IDE from the device list, the open project or
wizard fields. A `requires` entry that is missing is an error: the command is
not started with an empty value.

`contributes.commands` tables are parsed and kept on the manifest: `command` is
required (a table without it is a parse error naming
`contributes.commands.<id>`), `label` falls back to the table key, repeated
tables for one id merge, and `to_text` writes them back. Nothing offers or runs
these commands yet - there is no command-palette consumer, so a declared
command is inert.

The registry keeps the first server a plugin claims for a language: a later
plugin cannot silently replace one that already works.

### Example

The Dart & Flutter fixture at `fixtures/plugins/dart-flutter/plugin.toml`:

```toml
id = "dart-flutter"
name = "Dart & Flutter"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read"]

[contributes.lsp.dart]
command = "dart"
args = ["language-server", "--protocol=lsp"]

[contributes.dap.dart]
command = "flutter"
args = ["debug-adapter"]

[contributes.run.flutter]
label = "Flutter Run"
command = "flutter run -d {device}"
requires = ["device"]

[contributes.templates.flutter_app]
label = "Flutter App"
command = "flutter create --org {org} {name}"

[contributes.toolwindows.devtools]
label = "Flutter DevTools"
command = "dart devtools --no-launch-browser --machine {vm_service}"
requires = ["vm_service"]

[contributes.filetypes]
dart = "dart"
```

`dart language-server` is the Dart Analysis Server - the first real server
behind this path.

The schema is not Dart-specific: `fixtures/plugins/python-lsp/plugin.toml` declares `id = "python-lsp"`, `name = "Python"`, `version = "0.1.0"`, `api = 305` and `capabilities = ["spawn", "project-read"]`, with `[contributes.lsp.python]` (`pyright-langserver --stdio`), `[contributes.run.python]` (`Python File`, `python {project}/main.py`) and `[contributes.filetypes] python = "python"`. A plugin is just a manifest - the same schema covers Dart/Flutter, Python or any language, because the host only reads the tables and arrays and launches the processes they describe.

No fixture declares `contributes.commands` yet. A plugin adds one table per
command - `[contributes.commands.restart]` with `label = "Restart Server"` and
`command = "dart restart"` - and the parser keeps it, but no host code lists or
runs it yet.

## Where plugins live

Plugins are installed under `<home>\RustStudio\plugins\` - on Windows the
home data directory is `%APPDATA%\RustStudio`, so the full path is
`%APPDATA%\RustStudio\plugins\<plugin-id>\plugin.toml`. One directory per
plugin; the directory name does not have to match `id`, but keeping them the
same makes the install tree readable.

The registry scans this folder at startup (`studio.load_default_plugins()`
in `src/bin/rust_studio.rs`). The Plugins dialog's **Reload** button rescans it
without restarting (`Studio::reload_plugins()` -> `Registry::reload_from_dir`):
host adapters survive, a `disabled` folder stays skipped, and a bad path or
manifest error is reported in the banner (a bad path keeps the old registry).

### Enable and disable

The state is a `disabled` marker file next to `plugin.toml`:

- marker present -> plugin is off: `Registry::load_dir` skips the folder, so
  its contributions are not registered and no process is ever launched;
- marker absent -> plugin is on and loaded at startup.

A skipped folder is silent: nothing about it appears in the Plugins dialog.
Disabling never deletes the plugin directory, so removing the marker and
reloading (or restarting) is all it takes to flip it back on.
`src/plugininstall.rs` can list installed folders, toggle this marker and copy
a plugin in; the built-in catalog's **Install** button uses the manifest copy
path described under [Built-in catalog](#built-in-catalog-one-click-install). The separate extension
listing kept in `workspace.json` also carries an explicit `enabled` /
`disabled` flag per line, which `pluginlifecycle::to_text` writes and `parse`
reads back.

### Plugins dialog

The Build panel's **Plugin Registry** button opens the Plugins window. It
shows the registry summary (`N plugin(s), N server(s), N error(s)`), every
loaded plugin id, every resolved language server (`language -> command args`)
and every load error. Plugins skipped for a `disabled` marker or an API
mismatch are not listed. **Reload** rescans the folder in place; a reload
error is shown in the dialog banner.

### Built-in catalog (one-click install)

Below the loaded plugins the dialog lists the built-in catalog
(`src/plugincatalog.rs`): Dart & Flutter, Python, TypeScript & JavaScript,
Go, Rust, C/C++, Java, Kotlin, Ruby, PHP, Swift, C#, Lua, YAML, JSON, HTML,
CSS, Shell (Bash) and SQL. Each row shows either **installed** or an **Install**
button plus a server status:

- `<server> on PATH` - the language server executable is found by the same
  resolver the launcher uses (`.bat`/`.cmd` shims through `PATHEXT`).
- `<server> missing - <install hint>` - the manifest can still be installed;
  the hint names the package to install (e.g. `npm install -g pyright`).

**Install** writes `<plugins>/<id>/plugin.toml` and reloads the registry at
once, so the plugin's servers, run configurations, templates and tool windows
are live without a restart. An already installed entry is not overwritten - a
manually installed plugin with the same id keeps winning. The catalog is
offline: it installs manifests only, never downloads or runs server binaries.

## Dart/Flutter walkthrough

Dart/Flutter is one example - every step below works the same for any other
manifest in `fixtures/plugins/`.

Install the fixture to `%APPDATA%\RustStudio\plugins\dart-flutter\`, make sure
no `disabled` marker is next to `plugin.toml`, and put `dart` and `flutter` on
`PATH`. Reload the Plugins dialog (or restart Rust Studio) so the registry
picks the plugin up.

What the plugin contributes:

- **Dart language server** - `dart language-server --protocol=lsp` for
  language `dart`. This is the Dart Analysis Server, the first real server
  behind the plugin path.
- **Dart debug adapter** - `flutter debug-adapter` for language `dart`.
- **Flutter run configuration** - label `Flutter Run`, command
  `flutter run -d {device}`, requires a connected device.
- **Flutter project template** - label `Flutter App`, command
  `flutter create --org {org} {name}`.
- **File type** - `.dart` files are Dart.

What the IDE does with it:

1. On startup `rust_studio` calls `studio.load_default_plugins()`, which reads
   `%APPDATA%\RustStudio\plugins` into `plugin_registry` (M1, done).
2. Opening a `.dart` file starts the plugin's LSP server through the existing
   `LspClient` and sends `didOpen`/`didChange` to it; diagnostics come back
   from the Dart Analysis Server (M1, done). One client is shared: opening a
   file that needs a different server restarts it, and edits are only sent
   while the running server owns    the file's language. Editor commands (completion, hover,
   go-to-definition, format, code actions, rename, signature help, document
   symbols) ask the client when it is serving the file's language, so a plugin
   language gets them from its own server, and the status bar names that server
   (e.g. `Dart LSP`). Kotlin keeps the built-in server.
3. The run configuration appears in the run picker; `{device}` is filled from
   the device selected in the device menu (the same adb/emulator list). A
   `requires = ["device"]` entry refuses to run with `Select a device first.`,
   and Run streams the command into the Build panel. `tests/flutter_device_acceptance.rs`
   records `flutter run -d dea7de7b7d29` on the Redmi 6A building, installing
   and launching the probe app and printing its Dart VM service URI.
   Runs started this way get piped stdin: `Studio::send_run_input(line)`
   writes one line (the newline is appended) to the running child - the
   plumbing `flutter run` needs for `r` (hot reload), `R` (hot restart) and
   `q` (quit). A unit test echoes a line back from the child. The Build panel
   has Hot Reload (`r`) and Hot Restart (`R`) buttons while a plugin run is
   running; the device acceptance confirms Hot Reload, the DevTools tool window
   and `q` quitting the run and the app process. Hot Restart is not recorded on
   a device yet. Stop (Ctrl+F2) still cancels the process instead of sending
   `q`.
4. The Dart debug launch is built by `dartdebug::launch_request` /
   `launch_frame` and written through the existing debugger transport
   (`start_dart_debug`) (M2, in progress - the frame is unit-tested, but no UI
   path calls it yet: without an attached JDWP client `start_dart_debug` starts
   the adapter as a real DAP child kept in Studio's `dap_client` field
   (`stop_debug_session` tears it down), there is no DAP event pump or
   breakpoint UI, and the Debug button still only attaches JDWP).
5. The wizard offers `Flutter App`, runs `flutter create` as a hidden
   background child (`TemplateJob`), and opens the new project with
   `lib/main.dart` (M2, in progress - wired and covered by a GUI test; the
   created app still needs a device to run).
6. A tool window starts from the Build panel's **Plugin Tools** button: the
   `Flutter DevTools` entry runs `dart devtools --no-launch-browser --machine
   {vm_service}` once `flutter run` has printed the Dart VM service URI, and
   shows the DevTools server output (including its URL) in the dialog. This is
   the M3 declarative tool-window path; the Flutter Widget Inspector lives
   inside DevTools. Proven on the Redmi 6A: the tool window expanded the VM
   service URI of a running app and DevTools answered `server.started` on
   `127.0.0.1:9100`; the DevTools page itself was not opened in a browser.
   Dart grammar highlighting and a per-plugin settings page are still planned.

### Flutter toolchain evidence (M2)

Recorded on 2026-12-23 on this machine with Flutter 3.50.1 (stable, Dart
3.14.0, DevTools 2.61.0) - full output in
`.coding-progress/PLUGIN-M2-EVIDENCE.md`:

- `flutter create --org com.example --project-name probe_app probe_app`
  wrote 131 files with a working `pubspec.yaml`, `lib/main.dart`,
  `android/` and the expected `applicationId` (`com.example.probe_app`).
- `flutter build apk --debug` built
  `build\app\outputs\flutter-apk\app-debug.apk` (150.79 MB) in 299.4 s with
  the real Android SDK/Gradle - no device needed.
- `flutter debug-adapter` exists and answered a DAP `initialize` request
  (`clientID "rstudio"`, `adapterID "dart"`) with a 611-byte response that
  advertises exception breakpoint filters, conditional breakpoints and
  ANSI/clipboard styling - the adapter the plugin declares is real.

`adb devices` listed no device, so running on a device and stopping at a
breakpoint are not evidenced yet.

No Rust code in the IDE understands Dart - it only starts processes and reads
their output.

On Windows `dart` and `flutter` are usually `.bat` shims. `pluginlsp::command`
resolves the name on `PATH` with `PATHEXT` and runs a `.bat`/`.cmd` file as
`cmd.exe /c <shim> <args>`, so the server starts the same way it would in a
shell.

An ignored Windows test starts the real server when `dart` is on `PATH`:
`cargo test --locked --lib real_dart_analysis_server -- --ignored`.

## Troubleshooting

A plugin that does not appear in the Plugins dialog was skipped before it was
registered. Check, in this order:

- **`disabled` marker** - `%APPDATA%\RustStudio\plugins\<id>\disabled` exists.
  The registry skips the folder silently. Delete the marker and press Reload
  (or restart).
- **API major mismatch** - the manifest `api` is not on the host's major line
  (host: `305`, API 3.5). A 3.x manifest loads, a 4.x one does not - also
  silently. Set `api = 305` (or another 3.x value) in `plugin.toml`.
- **Parse error** - `plugin.toml` is malformed or incomplete: missing `id` or
  `api`, a contribution without `command`, a value the reader cannot parse.
  The Plugins dialog lists it as `<manifest path>: <message>` and the scan
  continues with the other folders.

Other silent skips: the folder is not a direct subdirectory of the plugins
directory, it has no `plugin.toml`, its id was already loaded (the first
folder in sorted order wins) or another plugin already claimed the same
language (the first plugin wins).

If the plugin loads but its server does not start, the studio records the
`LspClient` error (`could not start language server: ...`), usually because
the executable is not on `PATH`.

## What is NOT supported

- **Android Studio / IntelliJ / JetBrains plugins do not run here.** Binary
  IntelliJ-platform plugins are JVM code compiled against the IntelliJ
  Platform API; Rust Studio is not that platform and has no JVM plugin host.
  The plugin model is process-based (LSP/DAP/CLI) plus `plugin.toml`. We reuse
  the *language servers and DAP adapters those plugins wrap*, not the plugins
  themselves.
- **VS Code extensions** - a different API surface; not supported in v1.
- **In-process plugin code** - there is no dylib ABI; the process boundary is
  the only execution model.
- **Marketplace UI** - a local install directory comes first.

### `legacy_intellij_id` - a compatibility label only

A plugin manifest may carry a `legacy_intellij_id` (e.g. the id of the
IntelliJ/Android Studio plugin it replaces). This is **labeling only**: it is
used to show "replaces the IntelliJ plugin X" in the UI and to help people map
their old toolchain to the new one. Nothing is loaded, downloaded or executed
from the IntelliJ plugin.

## Security model

- **Process-based only.** Plugins never run inside the IDE process; the host
  starts child executables described by the manifest.
- **Capabilities are declared; enforcement is M4 (planned).** The manifest
  lists what the plugin needs:
  - `spawn` - which executables may be launched;
  - `project-read` / `project-write` - which project paths may be touched;
  - `network` - whether children may use the network.
  Until enforcement lands, install only plugins you trust.
- **Disabled marker.** A plugin with a `disabled` marker next to its
  `plugin.toml` is skipped before registration, so nothing from it is ever
  launched.
- **Hidden child processes.** Every plugin child gets the same hidden-window
  treatment as adb and gradle - no console windows pop up during normal use.
