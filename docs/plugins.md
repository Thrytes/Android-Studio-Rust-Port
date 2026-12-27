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
> debugger transport. Running the app on a device is proven on a Redmi 6A
> (`tests/flutter_device_acceptance.rs`: run, Hot Reload, DevTools tool
> window, `q` quit). Dart/Flutter interactive debugging from the Debug button
> is wired: plugin DAP adapter selection, gutter breakpoint sync with adapter
> verification, bounded DAP event pump, Debugger pane threads/frames/scopes/
> variables, and Continue/Pause/Step Over/Into/Out/Stop are covered by
> fake-adapter unit and GUI tests; a real-device breakpoint/step/continue/stop
> session on the Redmi 6A passed on 2026-12-24
> (`flutter_debug_breakpoint_step_continue_stop_on_a_real_device`, 67.87 s).
> Opening the Widget Inspector inside DevTools is not done. M3 has started: declarative
> tool windows (`[contributes.toolwindows.<key>]`) run a plugin command and
> show its output in the **Plugin Tools** dialog, and editor commands
> (completion, hover, definition, format, code actions, rename, signature help,
> outline) ask the plugin server that owns the file. A built-in catalog offers
> one-click installs for **200 plugins**: **74 language servers** (26 original
> servers plus Vue, Svelte, Astro, Scala, Elixir, Haskell, Zig, Nix, OCaml,
> F#/C#, Clojure, Assembly, LaTeX, Typst, Prisma, Fortran, Gleam, Vim script,
> Solidity, reStructuredText, CMake, R, Perl, Elm, PureScript, Jsonnet, CUE,
> Robot Framework, Bicep, Luau, VHDL, Verilog/SystemVerilog, Erlang, Groovy, D,
> Ada, Nim, Odin, Dhall, Racket, Cairo, Pascal, Puppet, PowerShell,
> Starlark/Bazel, WGSL, Haxe and Fennel)
> and **126 tool-window tools** (6 original plus Prettier, ESLint, Biome, Oxlint,
> Ruff, mypy, flake8, pylint, Pyright, Bandit, RuboCop, rustfmt, Clippy, tflint,
> terraform fmt, Vale, codespell, typos, EditorConfig Checker, buf, protolint,
> zig fmt, cppcheck, ansible-lint, HTMLHint, PHP_CodeSniffer, PHPStan, scalafmt,
> Deno lint/fmt, tsc, Gitleaks, Trivy config, Hadolint, PMD, djLint, rstcheck,
> doc8, Helm lint, kubeconform, Checkmake, markdownlint-cli2, CSpell, Stylelint,
> markdown-link-check, Spectral, pytest, Vitest, jscpd, depcheck, clang-format,
> mdformat, Vulture, Radon, Yamale, MkDocs, pydocstyle, pycodestyle, pyflakes,
> autoflake, Xenon, interrogate, Sphinx, Robot Framework Runner, Behave,
> StandardJS, XO, Jest, Mocha, html-validate, dprint, svelte-check, vue-tsc,
> npm audit, Madge, SpotBugs, google-java-format, ktfmt, cargo deny/audit/nextest,
> golangci-lint, staticcheck, gofmt, go vet/test, ShellCheck, shfmt, clang-tidy,
> cpplint, CTest, Checkov, kube-linter, yamlfmt, TruffleHog, Semgrep, Alex,
> textlint, Asciidoctor, Mermaid CLI, Graphviz, D2, mdBook, Hugo, ChkTeX, Statix,
> PHP CS Fixer, PHPUnit, RSpec, HLint, Ormolu, clj-kondo, Luacheck, StyLua,
> Solhint, Perl::Critic and xmllint). Catalog metadata
> lives in `src/plugincatalog_data.rs`; `src/plugincatalog.rs` keeps the
> original 32 manifests and merges the data-driven additions.
> Only entries with a fresh real-server run are marked **verified** in the
> marketplace; the other entries are marked **manifest validated only**.
> (The Marketplace card for **Import from VS Code** is now an enabled Welcome
> tile; see `docs/vscode-import.md`.) The 2026-12-27 real-tool acceptance run
> covers 67 entries (44 pass, 21 partial, 2 failed, 58 blocked by missing
> prerequisites, 0 untested) and is recorded in
> `target/acceptance/catalog-acceptance.json` + `.md`; the per-entry catalog
> verification dates above are not back-filled from it.
> M4 (marketplace download) is implemented for explicit package listings;
> the built-in catalog installs manifests only or starts guided setup for
> distribution toolchains. Basic built-in syntax colouring (`src/highlight.rs`)
> covers common plugin languages; plugin-declared grammars are supported
> through `[contributes.grammars.<lang>]` keyword tables. Each section below
> says which milestone a feature belongs to.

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
| `[contributes.commands.<id>]` | command id | `label` (defaults to the id) and `command` template. Listed in the **Plugin Tools** dialog and run into the Build panel. |
| `[contributes.toolwindows.<key>]` | tool window key | `label` (defaults to the key), `command` template and optional `requires` (`device`, `project`, `vm_service`). The **Plugin Tools** dialog in the Build panel starts the command hidden and shows its output (M3). |
| `[contributes.settings.<key>]` | setting key | `label` (defaults to the key), `type` (`string`, `bool`, `number`, `choice`), `default` and `options` (for `choice`). Edited in the Plugins dialog; values persist and expand `{settings.<key>}` in run/tool-window templates. |
| `[contributes.grammars.<lang>]` | language key | `keywords` array and `comment` style (`slash`, `hash`, `dash`). Registered into the built-in highlighter, so the extension/` <lang>` colours keywords, comments, strings and numbers even though the host has no built-in grammar for it. |
| `[contributes.filetypes]` | file extension | Language id. The built-in highlighter (`src/highlight.rs`) has keyword and comment tables for common plugin languages, but plugin manifests cannot declare grammars yet. |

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
(`src/plugincatalog.rs` + `src/plugincatalog_data.rs`): **59 language servers**
and **66 tool-window tools** across Android/JVM, Web, Backend, Systems,
Databases, Documentation/LaTeX, Infrastructure, Scripting, Game/GPU-adjacent
and formatting/linting categories. Each row shows the setup state, not a
single misleading "installed" flag:

- **Not installed** - no manifest in `<plugins>/<id>/`.
- **Manifest installed, server missing** - `plugin.toml` exists but the
  executable is not found by the same resolver the launcher uses
  (`.bat`/`.cmd` shims through `PATHEXT`).
- **Toolchain missing: `<tool>`** - a required distribution tool (npm, pip,
  cargo, go, gem, dotnet, zig, ...) is not on `PATH`; guided setup is not
  offered until it is.
- **Disabled** - a `disabled` marker is present.
- **Server present (not yet initialized)** - manifest and executable exist;
  the marketplace keeps this entry unverified until a real server run is
  recorded.
- **Ready** - manifest and executable exist **and** the entry has recorded
  real-server verification. Install never claims this state by itself.

**Install** writes `<plugins>/<id>/plugin.toml` and reloads the registry at
once. An already installed entry is not overwritten. **Set up** starts guided
installation for supported distribution methods (npm, pip, cargo, go, gem,
dotnet, zig or a documented shell tool) as a hidden child process pumped by
`Studio::poll`, so the IDE stays responsive; **Cancel** stops the job and
**Retry** appears after a failure. Missing toolchains and large external SDKs
(Dart/Flutter, Android, .NET SDK, GHC, R, TeX, ...) fail with visible setup
guidance instead of a false success. A successful guided install only moves the
row to **Server present**; **Ready** requires a recorded real-server check.
Enable/disable and remove work per row without restarting the IDE.

### Import from VS Code

The Settings dialog's portable-settings section and the Plugins dialog have an
**Import from VS Code...** button (`src/vscodeimport.rs` +
`Studio::open_vscode_import`). The wizard:

1. detects the VS Code user folder (or accepts a manually picked folder);
2. parses `settings.json`, `keybindings.json` and `snippets/*.json` with JSONC
   comments and trailing commas;
3. maps supported settings through the existing settings application path
   (`editor.fontSize`, `tabSize`, `wordWrap`, `insertSpaces`, `rulers` and
   friends), shown in a preview with mapped/skipped counts;
4. maps known keybindings to Rust Studio actions in the active keymap profile
   (removals, multi-chord and unknown commands are skipped and listed);
5. converts supported snippets into live templates (`$1`/`$0` → `$SLOTn$`/`$END$`)
   and stores them in the settings file for the Insert Live Template popup;
6. maps known VS Code extension IDs (e.g. `Vue.volar`, `rust-lang.rust-analyzer`)
   to catalog plugins and installs **only their manifests**;
7. lists unsupported settings, keybindings, snippets and extensions with a
   clear reason - VS Code extension packages are never executed as Rust Studio
   plugins.

Each item can be selected or deselected before **Apply selected**. Applying
persists through the existing settings/keymap/settings-file functions; portable
settings import remains a separate command.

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
4. **Debug** on a plugin run configuration starts the adapter contributed by
   that plugin (`[contributes.dap.<language>]`). `Studio::debug_active` selects
   the adapter (for Flutter the `dart` adapter), uses the active `.dart` file or
   `lib/main.dart` as the program, and enforces `requires = ["device"]`. The
   session runs `initialize`/`launch`; `initialized` sends `setBreakpoints` for
   every Dart breakpoint plus `configurationDone`; `stopped` requests
   `threads`/`stackTrace`/`scopes`/`variables`; `continued`/`output`/`exited`/
   `terminated` update the session. Gutter breakpoints sync before and during a
   session and adapter verification is tracked (unresolved breakpoints show the
   adapter message). The Debugger window opens the paused source, lists threads,
   frames, scopes and variables, loads variables and navigates when another
   frame is selected, and offers Continue/Pause/Step Over/Step Into/Step Out/
   Stop; Stop, project close and project switch send `disconnect`, kill the
   adapter and clear state. Android configurations keep the Java/JDWP path.
   Automated proof: `src/dapdebug.rs` unit tests, 20 `studio_debug::tests`
   fake-adapter cases and the GUI tests
   `debug_button_runs_a_dart_session_with_gutter_breakpoint_and_debugger_controls`
   and `debug_button_reports_a_plugin_configuration_without_a_debug_adapter`.
   Real-device proof (2026-12-24, Redmi 6A API 28 `dea7de7b7d29`): the ignored
   test `flutter_debug_breakpoint_step_continue_stop_on_a_real_device` passed
   in 67.87 s with the real `flutter debug-adapter` - breakpoint hit at
   `main.dart:13` (`MyApp.build`), locals `context`/`this`/`title`, Step Over
   paused again, Continue resumed, Stop ended the adapter. The app process was
   still present 30 s after Stop and was force-stopped manually (the test
   prints the pid but does not assert it is gone).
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
   Dart syntax highlighting (basic keywords, comments, strings, numbers and
   annotations in `src/highlight.rs`) is implemented, and the Plugins dialog
   edits per-plugin settings (`[contributes.settings.<key>]` tables with a
   label, type - string/bool/number/choice - default and `options` for
   choice). Overrides persist in the workspace settings and are exposed to
   run and tool-window templates as `{settings.<key>}` placeholders, and
   `[contributes.grammars.<lang>]` keyword/comment tables are registered into
   the built-in highlighter. Plugin commands (`[contributes.commands.<id>]`)
   are listed in the Plugin Tools dialog and run into the Build panel, and
   Stop sends `q` to a running plugin command (e.g. Flutter) before killing
   it, so the app shuts down cleanly.
7. Headless control: `rstudio mcp` exposes `list_plugins`, `plugin_catalog`,
   `search_plugins`, `install_plugin`, `set_plugin_enabled` and `run_plugin`,
   plus `write_source` and `run_command`, so an agent can install, inspect,
   edit and run plugin configurations without the GUI. See [`mcp.md`](mcp.md).
8. Marketplace: the Plugins dialog opens the **Marketplace** search page
   (catalog + external `RUSTUDIO_MARKETPLACE` JSON listing) with one-click
   install and download of remote manifests through `curl.exe`. See
   [`marketplace.md`](marketplace.md).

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

Running the app on a device is evidenced by `tests/flutter_device_acceptance.rs`
(Redmi 6A, 2026-12-23). The interactive Dart/Flutter debug workflow is evidenced
by fake-adapter unit and GUI tests; stopping at a breakpoint on a real device is
not evidenced yet (no device attached on 2026-12-24).

Other plugin language servers were re-checked on 2026-12-24 through the same
plugin LSP path (ignored real-server acceptance tests, all passed): Dart 3.14
(`tests/dart_flutter_acceptance.rs`), Pyright 1.1.414
(`tests/python_acceptance.rs`), TypeScript 6.1.0 / tsc 5.9.3
(`tests/typescript_acceptance.rs`), YAML 2.0.0 (`tests/yaml_acceptance.rs`) and
Bash 5.8.1 (`tests/bash_acceptance.rs`).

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

## Plugin compatibility with Android Studio

Rust Studio is a Rust rewrite of the Android Studio *workflow*, not a JVM
plugin host. An Android Studio plugin is a JAR built on the IntelliJ Platform
API; it does not load here. What works is a process-based replacement: a
manifest that launches the same language server, debug adapter or CLI tool
the Android Studio plugin wraps. Popular Android Studio plugins and their
Rust Studio substitutes (install the tool, then install the catalog entry):

| Android Studio plugin | Rust Studio substitute | Kind |
| --- | --- | --- |
| Flutter / Dart | `dart-flutter` (Dart Analysis Server, Flutter debug adapter, DevTools) | LSP + DAP + tool window |
| Kotlin | `kotlin-lsp` (kotlin-language-server) | LSP |
| Kotlin formatter (ktlint) | `ktlint` | tool window |
| detekt | `detekt` | tool window |
| CheckStyle-IDEA | `checkstyle` | tool window |
| Android XML / XML plugin | `xml-lsp` (LemMinX) | LSP |
| Protocol Buffers | `protobuf-lsp` (protols) | LSP |
| GraphQL | `graphql-lsp` (graphql-langserver) | LSP |
| PlantUML integration | `plantuml` | tool window |
| Markdown | `markdown-lsp` (marksman) | LSP |
| Docker | `dockerfile-lsp` (docker-langserver) | LSP |
| Terraform / HCL | `terraform-lsp` (terraform-ls) | LSP |
| SQL / SQLFluff | `sql-lsp` (sqls), `sqlfluff` | LSP, tool window |
| YAML lint | `yamllint` | tool window |

These are equivalents, not ports: the Android Studio plugin's own code and UI
are not loaded, and plugins that only change the IDE UI (themes, keymaps,
Rainbow Brackets, IdeaVim, GsonFormat, Translation) have no substitute here.
The catalog entries are **manifest-ready** unless the [Availability section
of `plugin-ecosystem.md`](plugin-ecosystem.md#availability-today) lists them
as real-server-proven.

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
