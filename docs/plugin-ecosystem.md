# Language support through the plugin ecosystem

How do you get support for language X in Rust Studio? You write (or install)
a plugin manifest that names a real language server for X. There is no JVM
plugin to port and no code to compile: the host launches the server as a child
process and talks LSP to it over stdio. This page is the practical guide; the
full manifest reference is [`plugins.md`](plugins.md) and
[`plugin-authoring.md`](plugin-authoring.md), and the Dart/Flutter walkthrough
is [`flutter.md`](flutter.md).

## The model in one paragraph

A Rust Studio plugin is a directory containing a `plugin.toml` manifest (plus
optional assets). The manifest declares contributions - a language server
(`[contributes.lsp.<language>]`), a debug adapter
(`[contributes.dap.<language>]`), run configurations, project templates and
filetype mappings - and every contribution is just a command line: a program
and its arguments. The host never loads plugin code into its own process. It
scans `%APPDATA%\RustStudio\plugins\` once at startup, and when you open a file
whose language matches a contribution it starts the declared child process
(LSP server, DAP adapter or CLI tool) and communicates over stdio. IntelliJ /
Android Studio plugins are JVM code written against the IntelliJ Platform API
and do not run here; Rust Studio reuses the language servers those plugins
wrap, not the plugins themselves.

## What "support" means today

Be precise about the layers, because only the first is complete for arbitrary
languages:

- **Manifest + routing + diagnostics (M1, done).** A plugin can declare any
  language id, `.ext` files are routed to its server, `didOpen`/`didChange` are
  sent and diagnostics come back. Real-server-proven for Dart, TypeScript,
  Python, YAML and Bash.
- **Editor commands (wired for plugin languages).** Completion, hover,
  go-to-definition, format, code actions, rename, signature help and document
  symbols ask `Studio::lsp_language_for` for the plugin server that owns the
  file, and the status bar names it (e.g. `Dart LSP`). Kotlin keeps the
  built-in server.
- **Debugging (wired; fake-adapter tested).** `Studio::debug_active` (the
  Debug button) resolves the plugin's `[contributes.dap.<language>]` adapter
  for a plugin run configuration, runs `initialize`/`launch`, syncs Dart
  gutter breakpoints with `setBreakpoints` (verification tracked), pumps DAP
  events in `Studio::poll` with a bounded 64-message budget, opens the paused
  source, shows threads/frames/scopes/variables and routes Continue/Pause/
  Step Over/Into/Out/Stop; Stop, project close and project switch kill the
  adapter. The Java/JDWP debugger is unchanged for Android configurations.
  Automated proof is a fake adapter process in 20 `studio_debug::tests` cases
  plus two GUI tests; the real `flutter debug-adapter` answered `initialize`,
  but no real-device breakpoint session is recorded yet (no device attached on
  2026-12-24). `rstudio mcp` also lists, installs, toggles and runs plugin
  configurations headlessly.
- **Tool windows (M3, done for command-backed windows).** `[contributes.toolwindows.<key>]`
  runs a plugin command hidden from the **Plugin Tools** dialog (Build panel)
  and shows its output; the Dart & Flutter fixture contributes Flutter DevTools.
- **One-click installs (catalog).** The Plugins dialog lists **200 plugins** -
  **74 language servers** and **126 tool-window tools** - grouped by category,
  with explicit setup states (not installed, manifest only, toolchain missing,
  disabled, server present, ready), **Install**, **Set up**, cancel/retry and
  enable/disable/remove actions. Guided setup runs supported distribution
  commands hidden and pumped by `Studio::poll`; it never marks an entry ready
  just because a manifest was written. Only entries with a fresh real-server
  run (13 at present: toml, xml, markdown, graphql, proto, terraform-ls and
  six CLI tools plus previously proven servers) are labelled verified in the
  marketplace; the rest are labelled manifest validated only.
- **VS Code import wizard.** The Welcome/Projects **Import from VS Code**
  tile, Settings → **Import from VS Code...**, the Plugins dialog and the
  Plugin Manager all open the same wizard. It detects or takes a VS Code user
  folder, previews mapped and skipped settings, keybindings, snippets and
  extension-to-catalog matches, then applies the selected subset and persists
  it. VS Code extension packages are never executed; unmatched extensions are
  listed with a reason. It works without an open project, and a missing VS Code
  folder keeps the wizard open for manual folder entry.
- **Per-plugin verification evidence.** `target/acceptance/catalog-inventory.json`
  + `.md` (written by the deterministic `catalog_acceptance` test) list every
  catalog entry with executable, arguments, extensions, install method,
  prerequisites, historical verification and fixture. The opt-in real-tool
  run writes `target/acceptance/catalog-acceptance.json` + `.md` with per-entry
  states (Pass / Partial / Failed / Blocked / Unsupported / Untested) and per
  step results (init, diagnostics, completion, hover, navigation, symbols,
  formatting, shutdown). Deterministic acceptance tests cover all 74 LSP
  fixtures.
- **Built-in syntax colouring (M3, basic).** `src/highlight.rs` colours Dart
  and the common plugin languages (keywords, comments, strings, numbers,
  annotations) in the editor, including the incremental token path; it is a
  hand-written keyword/comment scanner, not a grammar engine. Plugin manifests
  cannot declare grammars yet.
- **Per-plugin settings page (M3).** `[contributes.settings.<key>]` manifest
  tables declare editable settings (label, type - string/bool/number/choice -
  default and `options` for choice). The Plugins dialog renders a page per
  plugin; overrides persist in the workspace settings, and command templates
  can consume the effective value as `{settings.<key>}`.
- **Capability gates (M4).** A plugin that starts a process (run config, tool
  window, DAP adapter) must declare `capabilities = ["spawn"]`; a language
  server wants `project-read`; a project template wants `project-write`. The
  host refuses to launch a contribution whose plugin lacks the right
  capability, with an error naming it. `network` is still not enforced.
- **Commands (M3).** `[contributes.commands.<id>]` entries are listed in the
  Plugin Tools dialog and run into the Build panel, expanding `{project}` and
  `{settings.<key>}` just like run configurations.
- **Plugin grammars (M3).** `[contributes.grammars.<lang>]` tables register a
  keyword list and comment style into the built-in highlighter, so plugins can
  add colouring for languages the host does not know.

So "support for language X" today means: the server starts, files are routed
to it and its diagnostics are shown. The rest of the IDE experience is on the
roadmap.

## Common languages and their servers

None of these servers ship with Rust Studio - install the server yourself
(npm, pip, gem, SDK, distro package) and put it on `PATH` (on Windows
`.bat`/`.cmd` shims are resolved through `PATHEXT`). The manifest only says
which program to run. Args are typical startup args; check `--help` for the
version you install.

| Language (manifest key) | Server program | Typical args |
| --- | --- | --- |
| Dart (`dart`) | `dart` | `language-server --protocol=lsp` |
| Python (`python`) | `pyright-langserver` (or `pylsp`) | `--stdio` (pylsp: none) |
| TypeScript (`typescript`) | `typescript-language-server` | `--stdio` |
| JavaScript (`javascript`) | `typescript-language-server` | `--stdio` |
| Go (`go`) | `gopls` | none |
| Rust (`rust`) | `rust-analyzer` | none |
| C / C++ (`cpp`, `c`) | `clangd` | none |
| Java (`java`) | `jdtls` | none, commonly `-data <workspace-dir>` |
| Kotlin (`kotlin`) | `kotlin-language-server` | none |
| Ruby (`ruby`) | `solargraph` | `stdio` |
| PHP (`php`) | `intelephense` | `--stdio` |
| Swift (`swift`) | `sourcekit-lsp` | none |
| C# (`csharp`) | `omnisharp` (Windows: `OmniSharp.exe`) | `--languageserver` |
| Lua (`lua`) | `lua-language-server` | none |
| YAML (`yaml`) | `yaml-language-server` | `--stdio` |
| JSON (`json`) | `vscode-json-language-server` | `--stdio` |
| Bash / sh (`shellscript`) | `bash-language-server` | `start` |
| HTML (`html`) | `vscode-html-language-server` | `--stdio` |
| CSS (`css`) | `vscode-css-language-server` | `--stdio` |
| SQL (`sql`) | `sqls` | none |
| TOML (`toml`) | `taplo` | `lsp stdio` |
| XML (`xml`) | `lemminx` | none |
| Markdown (`markdown`) | `marksman` | `server` |
| GraphQL (`graphql`) | `graphql-langserver` | `--stdio` |
| Protocol Buffers (`proto`) | `protols` | none |
| Terraform (`terraform`) | `terraform-ls` | `serve` |
| Dockerfile (`dockerfile`) | `docker-langserver` | `--stdio` |

Notes on the ids:

- The language key must match the id the file maps to. Bash/sh maps to
  `shellscript`, not `bash`; JavaScript maps to `javascript`, separate from
  `typescript`.
- C sources map to `c` by default; the shipped `clangd` fixture maps `.c` to
  `cpp` in `[contributes.filetypes]` because clangd serves both under one
  server.
- The registry keeps the first server a plugin claims for a language, so a
  second plugin for the same id is ignored.
- A `[contributes.filetypes]` entry takes precedence for its extension, which
  is how you route an extension the built-in table does not know (or routes
  elsewhere).

## Worked examples

### LSP-only: Lua

```toml
id = "lua-lsp"
name = "Lua"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read"]

[contributes.lsp.lua]
command = "lua-language-server"
args = []

[contributes.filetypes]
lua = "lua"
```

Install to `%APPDATA%\RustStudio\plugins\lua-lsp\plugin.toml`, make sure
`lua-language-server` is on `PATH` and restart. `.lua` is already in the
built-in extension table, so the `filetypes` entry is optional here.

### LSP + DAP: Python

One plugin can contribute both an LSP server and a debug adapter for the same
language id:

```toml
id = "python-lsp"
name = "Python"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read"]

[contributes.lsp.python]
command = "pyright-langserver"
args = ["--stdio"]

# DAP for the same language id. Requires debugpy in the Python environment:
#   pip install debugpy
[contributes.dap.python]
command = "python"
args = ["-m", "debugpy.adapter"]

[contributes.run.python]
label = "Python File"
command = "python {project}/main.py"

[contributes.filetypes]
py = "python"
```

`pyright-langserver` comes from `pip install pyright` (or the npm package);
`debugpy` is a separate install. The adapter is resolved generically from
`contributes.dap.python` - no Dart-specific code is involved - but the DAP UI
limits described above still apply.

### LSP + run configuration: C/C++

The shipped fixture `fixtures/plugins/clangd/plugin.toml` is the run-config
family in one manifest:

```toml
id = "clangd"
name = "C/C++"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read"]

[contributes.lsp.cpp]
command = "clangd"
args = []

[contributes.run.cmake]
label = "CMake Build"
command = "cmake --build {project}"

[contributes.filetypes]
cpp = "cpp"
cc = "cpp"
hpp = "cpp"
hh = "cpp"
# clangd uses the "cpp" language id for C sources too, so `.c` maps to "cpp".
c = "cpp"
```

`{project}` (like `{device}`) is a command-template placeholder substituted by
the IDE at run time; the run entry appears in the run picker. Run
configurations are executed, not language-aware - the same pattern works for
`go run`, `cargo run`, `node` and so on.

## Availability today

Whether a language actually works depends on whether its server is installed
on the machine, not on the manifest. The probe recorded in
[`.coding-progress/LSP-SERVER-AVAILABILITY.md`](../.coding-progress/LSP-SERVER-AVAILABILITY.md)
(2026-12-23) found:

- **Dart** - installed (Dart 3.14.0 / Flutter 3.50.1), real-server-proven.
- **TypeScript** - `typescript-language-server` 6.1.0 exists only under a
  scratch npm prefix (`C:\Users\ADMIN\AppData\Local\Temp\opencode\ts-lsp`),
  not on `PATH`; real-server-proven when invoked by explicit path.
- **Python** - `pyright` 1.1.414 under the scratch npm prefix
  (`C:\Users\ADMIN\AppData\Local\Temp\opencode\pyright-lsp`), not on `PATH`;
  real-server-proven.
- **YAML** - `yaml-language-server` 1.22.0 under the scratch npm prefix
  (`C:\Users\ADMIN\AppData\Local\Temp\opencode\yaml-lsp`), not on `PATH`;
  real-server-proven.
- **Bash** - `bash-language-server` 5.8.1 under the scratch npm prefix
  (`C:\Users\ADMIN\AppData\Local\Temp\opencode\bash-lsp`), not on `PATH`;
  real-server-proven.
- **Every probed server is missing or broken** - `gopls`/`go`, `clangd`,
  `rust-analyzer` (rustup shim without the component), `debugpy`,
  `kotlin-language-server` and `kotlin-lsp` were not found; JDK 21 and
  Python 3.15 are present but no Java language server is. Servers the
  probe did not cover (e.g. `solargraph`, `intelephense`, `sourcekit-lsp`,
  `lua-language-server`) are simply unprobed - treat them as not proven, not
  as known-missing.

So today Dart, TypeScript, Python, YAML and Bash are **real-server-proven** on
this machine (the last four through scratch npm prefixes, not `PATH`). The other languages are
**manifest-ready**: the schema accepts them and the host will route files and
launch the process, but nobody has started their real server against this
host here. The `fixtures/plugins/` manifests (`dart-flutter`, `python-lsp`,
`typescript-lsp`, `gopls`, `clangd`, `rust-analyzer`) are development fixtures
of exactly that status - a manifest is not an installed server.

## The IntelliJ boundary

IntelliJ/Android Studio plugins do not run in Rust Studio: they are JVM code
against the IntelliJ Platform API, while a Rust Studio plugin is a process
plus `plugin.toml`. Rust Studio instead wraps the same servers and CLI tools
those plugins use: the catalog has tool-window entries for ktlint, detekt,
Checkstyle, PlantUML, SQLFluff and yamllint, and language-server entries for
TOML, XML, Markdown, GraphQL, Protocol Buffers, Terraform and Dockerfile.
See [`plugins.md`](plugins.md#plugin-compatibility-with-android-studio) for
the full compatibility table and the security model. The
`legacy_intellij_id` label only records which Android Studio plugin an entry
replaces; nothing from that plugin is loaded or run.

## See also

- [`plugins.md`](plugins.md) - the plugin system as a whole: registry,
  manifest reference, security model, what is not supported.
- [`plugin-authoring.md`](plugin-authoring.md) - the manifest schema in
  detail, install location, supported language ids, troubleshooting.
- [`flutter.md`](flutter.md) - the Dart/Flutter walkthrough with real
  toolchain evidence.
- [`.coding-progress/LSP-SERVER-AVAILABILITY.md`](../.coding-progress/LSP-SERVER-AVAILABILITY.md) -
  what is installed on this machine today.
