# Architecture

Rust Studio is one Rust crate (`rstudio`) with a headless core, an egui GUI and a
CLI that share the same services. The crate is intentionally still a single
package: splitting it into a Cargo workspace is an incremental migration
([`docs/WORKSPACE-SPLIT-PLAN.md`](docs/WORKSPACE-SPLIT-PLAN.md)), and a module
only moves when its boundary is exercised by a production caller.

## Source layout

```
src/
  lib.rs                  module registry - the authoritative module list
  studio.rs               headless application state and behaviour (~41k lines)
  gui.rs                  egui window and widget tree (~27k lines)
  studio_debug.rs         debugger session methods on Studio, split from studio.rs
  device_tools_panel.rs   device tools panel, extracted from gui.rs
  debugger.rs             JDWP session model and command payloads
  startup.rs              CLI routing for the window
  main.rs                 the `rstudio` CLI and read-only MCP stdio server
  winargs.rs              Windows command-line quoting (present, not declared in lib.rs)
  dapclient.rs            DAP adapter child and framed conversation
  <feature>.rs            focused feature modules, flat in src/
  bin/
    rust_studio.rs        the `rust-studio` GUI binary
    fake_adb.rs           test stand-ins for adb, gradle, kotlin-lsp and a shell
    fake_gradle.rs
    fake_lsp.rs
    fake_terminal.rs
benchmarks/
  ide.rs, soak.rs         harness=false performance binaries (`cargo bench`)
tests/
  cli.rs, gui.rs, workflow_e2e.rs, terminal.rs, lsp.rs, ...  fast suites
  real_*.rs               ignored tests that need the Android SDK, JDK and Gradle
fixtures/                 small Android projects for flavour, module and variant cases
compatibility/            compatibility lab (tier 0 fixtures)
packaging/                Windows packaging inputs; output is unsigned
docs/                     handoff, wiring queue, RE notes, ledger summary
```

At this refresh `src/` holds 883 top-level Rust files: `lib.rs`, `main.rs` and
881 module files. `lib.rs` declares 880 of them (879 `pub mod` plus one
`pub(crate) mod`); `winargs.rs` is not declared. All modules are flat files in
`src/`; the only subdirectory is `src/bin/`.

## Hub files and extracted subsystems

| File | Role |
|---|---|
| `src/lib.rs` | Module registry. Every module is declared here; this file is the source of truth for what exists. |
| `src/studio.rs` | Headless application model and the main hub. Single-owner shared file; no egui types. |
| `src/gui.rs` | The only egui window hub and widget tree. Single-owner shared file. |
| `src/studio_debug.rs` | Debugger session methods as `impl Studio`, split out of `studio.rs`; a verbatim move that shares Studio fields through `pub(crate)` access. |
| `src/device_tools_panel.rs` | Device Tools panel (remote devices, snapshots, location routes, foldable postures, system-image filtering), extracted from `gui.rs`; shared colours and row helpers still come from `gui.rs`. |
| `src/debugger.rs` | UI-agnostic JDWP session model and command payload builders; parsers are std-only and treat device bytes as untrusted. |

Extraction follows the same rule as the workspace split: the hub keeps the
behaviour until a boundary is proven, then a focused module takes the code
without changing its owner type.

## Module categories

The grouping below is by name and by the layer table; the complete list is
`src/lib.rs`.

| Subsystem | Representative modules | Role |
|---|---|---|
| Core state / workspace | `studio`, `startup`, `sync`, `project_index`, `projectintel`, `structure`, `workspacesession`, `reopen`, `recent_locations`, `filewatch`, `multiroot`, `compositebuild` | Application model, project discovery and session state |
| Editor / text | `lines`, `lineindex`, `rangeset`, `highlight`, `history`, `selections`, `multicaret`, `bracketmatch`, `textconvert`, `utf8boundary`, `wordwrap` | Buffer, offsets, tokens, undo |
| Language services | `lsp`, `kotlin_lsp`, `inspections`, `completionrank`, `signaturechange`, `extractmethod`, `inlinevar`, `introducevar`, `moveclass`, `renamesites` | LSP plus the refactoring engine |
| Android / Gradle | `adb`, `apk`, `resources`, `sourceroots`, `gradleparser`, `gradleflags`, `gradlejdk`, `manifestmerge`, `manifestinfo`, `sdk`, `processext` | Gradle/SDK bridges and process ownership |
| Device / emulator | `devices`, `emulator`, `avd`, `mirror`, `scrcpy_protocol`, `wireless`, `devicerotate`, `device_input`, `device_stream` | AVD and device control, mirroring, input |
| Debugger / test / profiler | `debugger`, `debugger_client`, `jdwp`, `jdwp_transport`, `debugsession`, `testrunner`, `testreport`, `hprof`, `perfetto`, `tracetimeline`, `flamechart` | Run, debug and measure |
| Git / VCS | `gitparse`, `gitblame`, `gitlog`, `gitgraph`, `hunkstage`, `cherrypick`, `interactiverebase`, `worktree`, `branchlist`, `stashmgmt` | Repository parsing and workflows |
| Layout / Compose preview | `layout_editor`, `layout_preview`, `layout_props`, `composepreview`, `multipreview`, `previewlocale`, `previewtheme`, `widgetpalette` | Design surface, preview discovery and configuration |
| GUI | `gui`, `device_tools_panel`, `themeinspector`, `uihierarchy`, `multiwindow`, `zoomfit` | egui widgets and panels |
| CLI / automation | `main`, `startup`, `generictasks`, `orchestrator`, `repoaudit` | The `rstudio` binary and tooling |

### Plugin system

Plugins add toolchains without linking foreign code: every contribution is a process description, and the host only spawns child processes.

| Module | Role |
|---|---|
| `pluginlifecycle` | Manifest/extension model: `HOST_PLUGIN_API` (305), the enabled/disabled listing and the pure install, disable, update and discover decisions. |
| `pluginmanifest` | `plugin.toml` shape and a std-only reader/writer for the manifest subset (tables, arrays, comments; unknown keys ignored). |
| `pluginregistry` | Scans the installed folders, keeps enabled plugins on the host's API line and resolves contributions - language servers, DAP adapters, run configurations, templates, filetypes - first plugin wins per language. |
| `pluginrun` | Run configurations and project templates as host values; `{placeholder}` expansion (`{device}`, `{org}`, `{name}`). Pure, never spawns. |
| `plugininstall` | On-disk management under `<home>/RustStudio/plugins/<id>`: list installed, toggle the `disabled` marker, copy or replace a plugin. |
| `pluginlsp` | Turns a `ServerSpec` into a command line and a `Command`, starts the `LspClient` for it, and matches paths to servers (`language_matches_with_filetypes` consults the plugin's filetype table before the built-in language table). |
| `dartdebug`, `dapclient` | Dart/Flutter DAP: `dartdebug` is the pure adapter spec, launch request/frame and header parsing; `dapclient` owns the adapter child and the framed DAP conversation. |

Studio holds one `Registry` in its `plugin_registry` field (`src/studio.rs`), loaded from `%APPDATA%\RustStudio\plugins` at startup by `load_default_plugins`. Opening a file asks `plugin_lsp_for`: each server is tested with `pluginlsp::language_matches_with_filetypes`, so a plugin-declared `[contributes.filetypes]` extension decides first and the built-in `lsp::language_id` table decides otherwise. Kotlin keeps the built-in client; every other file goes to the first plugin server that claims it (by filetype table or built-in language id), and `lsp_serving` records which language the running client serves so a language switch restarts it. Plugin run entries join the run picker, templates feed the new-project wizard, `start_dart_debug` builds the Dart launch frame, and the Build panel sends `r`/`R` to a running plugin process (`Studio::send_run_input`). User-facing details are in [`docs/plugins.md`](docs/plugins.md).

## Layers

| Layer | Where | Rule |
|---|---|---|
| Core state | `src/studio.rs` | Headless: no egui types, tested by the lib suite. |
| Feature services | `src/<feature>.rs` | Pure functions over text, paths or parsed data; std-only tests. |
| GUI | `src/gui.rs`, `src/device_tools_panel.rs` | Draws state and sends user intent to core methods. |
| Debug session | `src/debugger.rs`, `src/debugger_client.rs`, `src/studio_debug.rs`, `src/jdwp*.rs` | JDWP lifecycle, model and forwarding cleanup. |
| Process bridges | `src/sync.rs`, `build.rs`, `adb.rs`, `lsp.rs`, `processext.rs` | Spawn external tools hidden on Windows; all child processes are owned. |
| CLI / automation | `src/main.rs` | Same library services as the GUI, machine-readable output. |

## Cargo targets

`Cargo.toml` defines one library (`rstudio`), six binaries (`rstudio`,
`rust-studio`, `fake-adb`, `fake-gradle`, `fake-lsp`, `fake-terminal`) and two
benches (`ide`, `soak`, both `harness = false`). Dependencies are `egui`/`eframe`
0.38, `serde_json`, `rfd`, `qrcode` and `openh264`; `egui_kittest` is the dev
dependency.

## Working state: ledger, claims, proposals

`.coding-progress/` is local, gitignored working state. It holds
`features.json` (the authoritative 800-row ledger), `claims/<id>.lock`
(atomic row claims, never deleted), `proposals/` (per-row notes and patches
plus `STATUS.md` with per-patch verdicts), `evidence/`, `blockers.md` and the
gate reports. Committed summaries live in `docs/`: `WIRING-QUEUE.md`,
`docs/re/parity-ledger.md`, `EVIDENCE-INDEX.md` and `LEDGER-SUMMARY.md`.

A ledger state is a claim, not a verdict: a row is `wired` only when a
production caller reaches the module and a regression test proves the
user-visible behaviour. Module tests alone never close a wiring row.

## Process rules

- Native children are spawned with `processext::hide_window` so no console
  window flashes on Windows; `.bat` files run through `cmd.exe`.
- Blocking reads run on reader threads; the UI thread only drains channels.
- Build/logcat output is not guaranteed UTF-8; use `src/lines.rs`.
- A failed build never reaches deployment: build -> resolve artifact -> install
  -> launch.
- Tests use the stub binaries in `src/bin/` and never need a device; tests that
  do need one are `#[ignore]`d and say so.

## What is intentionally not here

- A multi-crate workspace: the documented boundary is the module layer above;
  crates get extracted only when migration tests prove compatibility.
- A bundled Kotlin/Compose compiler host: Compose preview rendering needs an
  external host and is reported as blocked, not simulated.
- Embedded SDK/JDK/Gradle: Rust Studio drives the developer's existing
  toolchain.
- A VS Code importer: `src/vscodeimport.rs` maps three VS Code settings keys
  (`editor.fontSize`, `editor.tabSize`, `editor.formatOnSave`) as a library
  function with 10 tests in `tests/vscode_import.rs`; no UI calls it
  ([`docs/vscode-import.md`](docs/vscode-import.md)).
