![Rust Studio logo](assets/branding/rust-studio-256.png)

# Rust Studio

A native Android IDE written in Rust, with a GUI built on [`egui`](https://github.com/emilk/egui) / [`eframe`](https://github.com/emilk/eframe). The window is laid out like Android Studio: toolbar with the device selector, tool-window rail, Project pane, tabbed editor, Structure tool window, Build output with a Logcat tab, and a status bar.

Windows-first. The Gradle and ADB bridges drive `gradlew.bat` and `adb.exe`; the fast suite exercises them with stub wrappers and `fake-adb`, and the real-Gradle tests are `#[ignore]`d by default - on this machine all four pass ([`.coding-progress/REAL-TOOLCHAIN-REPORT.md`](.coding-progress/REAL-TOOLCHAIN-REPORT.md)) ([`COMPATIBILITY.md`](COMPATIBILITY.md)).

![Rust Studio editing a project](docs/re/02-rust-studio-editing.png)

## Resource Usage vs Android Studio

Measured on the same machine (Ryzen 5 5500GT, 16 GB RAM, Windows 11), same project (`fixtures/variants-app`, warm cache), and same Gradle/JDK setup (Android Studio 2026.2.2 vs Rust Studio release binary). Full methodology, runs, and limitations: [`docs/performance-comparison-2026-12-28.md`](docs/performance-comparison-2026-12-28.md) and [`BENCHMARKS.md`](BENCHMARKS.md).

| Metric (warm median) | Rust Studio | Android Studio (with Gradle daemon) | Difference |
|---|---:|---:|---|
| Main window visible | **0.70 s** | 5.70 s | **~8.1× faster** |
| Settle to quiet CPU (incl. 8 s floor) | **11.1 s** | 41.8 s | **~3.8× faster** |
| Idle private memory | **89.3 MB** | 2,085.5 MB | **~23.4× lower** |
| Idle working set | **96.4 MB** | 2,410.0 MB | **~25.0× lower** |
| Peak working set | **103.8 MB** | 2,482.6 MB | **~23.9× lower** |
| Active editing memory (single run, `MainActivity.java`) | **92.4 MB private** / 108.9 MB WS | 1,616.9 MB private / 1,983.8 MB WS (`studio64.exe` only) | **~17.5× lower private** |
| Startup CPU consumed | **0.56 s** | 123.8 s | **~220× less** |
| Idle CPU (30 s avg, 12 logical CPUs) | **0.000%** | ~0.51% (3–5% spikes) | Near-zero idle |
| Processes | **1** | 4 | Single native binary |
| Warm build (`:mobile:assembleFreeDebug --offline`) | 1.90 s wall (0.65 s daemon) | 0.90–2.94 s IDE-reported | Comparable (same Gradle) |

*Note: Android Studio's idle tree includes its Gradle daemon (~540 MB private). Without the daemon, `studio64.exe` alone uses ~1,502 MB idle private (~17× Rust Studio). Rust Studio runs no background indexing on startup; see the full report for scope and limitations.*

## Features

The list below describes capabilities. Current per-area status lives in
[`FEATURES.md`](FEATURES.md) and [`COMPATIBILITY.md`](COMPATIBILITY.md), not here.

- **Welcome / open / new project** - no-argument launch opens Welcome; the New Project wizard generates an empty-activity Android app (layout, manifest, Gradle wrapper).
- **Code editor** - tabs, recent files, syntax highlighting, per-document undo/redo, line commands, scroll-aware gutter, and incremental highlighting that re-tokenises only the changed lines (widened when a multi-line construct changed).
- **Live templates with linked editing** - `Ctrl+J` expansion keeps `$NAME$` slots as markers; slot navigation visits each editable slot once and mirrored placeholders follow the first occurrence.
- **Completion and formatting** - receiver-aware completion ranking, and selection-aware Java/Kotlin formatting that splices only the selected lines and leaves the surrounding text byte-identical.
- **Project sync through the project's own Gradle wrapper** - module discovery, build variants, composite builds declared with `includeBuild` in `settings.gradle(.kts)`, the declared module dependency graph, local resource resolution that follows the active variant, and the Android view tree with jump-to-declaration.
- **Structure tool window** - line-oriented file outline, no compiler front end required.
- **Find in Files** - project-wide text search on a worker thread, using open editor buffers instead of stale disk contents; Replace in Files previews each file with per-line checkboxes before applying.
- **Find Usages** - when no Kotlin server runs, a scope-aware fallback keeps only references that belong to the declaration.
- **Navigation** - Type Hierarchy (`Ctrl+H`), Project Intelligence (a grouped, searchable map of modules, activities and resources), and Change Impact (what a symbol change can reach, with file/line evidence and probable tests).
- **Build and run** - `rstudio run` builds one variant with the project wrapper, resolves the APK and application ID from AGP's `output-metadata.json`, then installs and launches it through ADB. Any failed step stops the chain.
- **Devices and logcat** - device listing and log streaming through the SDK's `adb.exe`.
- **Debugger panel** - JDWP over a TCP transport forwarded with `adb forward tcp:<port> jdwp:<pid>`: breakpoints, threads, stack frames, locals, step and resume. Live stepping and thread inspection need a recorded debug session on a device; no debug session is recorded yet ([`FEATURES.md`](FEATURES.md)).
- **Performance modes** - Lite, Balanced and Performance set one resource policy for background work, worker count, cache memory and how eagerly previews and language services are built.
- **Workspace time travel** - bounded local checkpoints of changed files, with preview, selective restore that refuses externally changed files, and undo around a successful restore.
- **Extension SDK host** - extension manifests, explicit permissions, API-version checks and a lifecycle that contains a plugin crash instead of taking the host down.
- **Plugins** - process-based toolchains described by a `plugin.toml` manifest: the host launches language servers, debug adapters and CLI tools as child processes and never loads plugin code into its own process. Any language id can be declared: `[contributes.filetypes]` routes an extension to the plugin's server ahead of the built-in language-id table (which covers many extensions: Kotlin, Java, Dart, Python, TypeScript, Go, Rust, C/C++, JSON, YAML and more), the Plugins dialog reloads the plugin folder without a restart and offers a built-in catalog with one-click manifest installs for 32 plugins (language servers plus lint/format tools). Android Studio/IntelliJ JVM plugin binaries do not run here: the catalog wraps the same language servers and CLI tools those plugins use. Dart language support is working (M1 done); the Flutter run path is proven on a real device (Redmi 6A, API 28): `flutter run -d {device}` builds, installs and launches the app, Hot Reload (`r`) is confirmed in the run log, the Flutter DevTools tool window starts from the run's VM service URI, and `q` stops the run and the app. Hot Restart (`R`) is covered by a GUI test but not yet recorded on a device; Dart/Flutter interactive debugging from the Debug button (plugin Dart DAP adapter, gutter breakpoint sync with verification, frames/variables, Continue/Pause/Step and Stop) is wired, covered by fake-adapter unit and GUI tests, and a real-device breakpoint/step/continue/stop session on the Redmi 6A passed on 2026-12-24 (67.87 s; the app process still needed a manual force-stop after Stop); opening the Widget Inspector inside DevTools is still outstanding ([`docs/plugins.md`](docs/plugins.md) is the plugin reference, [`docs/flutter.md`](docs/flutter.md) the Dart/Flutter guide).
- **Benchmarks** - reproducible harnesses in `benchmarks/` (`cargo bench --bench ide`, plus the soak harness); recorded numbers are in [`BENCHMARKS.md`](BENCHMARKS.md).
- **UTF-8-safe output** - build tools and logcat print localized text in the console code page; output reading survives undecodable bytes.

## Screenshots

Screenshots are captured from a real GUI session; fresh captures are not available while no window may be shown, so these are the recorded images in `docs/re/`.

![Welcome screen](docs/re/day-08-welcome-first.png)

*Welcome screen - start a new project or open an existing project.*

![New Project wizard](docs/re/day-09-wizard-template.png)

*New Project wizard - the Empty Views Activity template.*

![Find in Files](docs/re/day-11-find-in-files.png)

*Find in Files across a variant-aware project.*

![Structure tool window](docs/re/06-structure-tool-window.png)

*Structure tool window docked under the Project pane (no file selected).*

![Failed build](docs/re/03-rust-studio-failed-build.png)

*A failed build stops before deployment; the Build output names the error.*

![ProDebug build without a device](docs/re/05-pro-build-no-device.png)

*The ProDebug APK is built; in this earlier run deploy stopped because no
device was attached. Later runs deployed successfully
([`DEVICE-EVIDENCE.md`](.coding-progress/DEVICE-EVIDENCE.md)).*

## Documentation

- [`ARCHITECTURE.md`](ARCHITECTURE.md) - architecture overview.
- [`ROADMAP.md`](ROADMAP.md) - roadmap.
- [`BENCHMARKS.md`](BENCHMARKS.md) - benchmark harness and recorded numbers.
- [`COMPATIBILITY.md`](COMPATIBILITY.md) - compatibility notes.
- [`CONTRIBUTING.md`](CONTRIBUTING.md) - contributing guide.
- [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md) - code of conduct.
- [`SECURITY.md`](SECURITY.md) - security policy.
- [`CHANGELOG.md`](CHANGELOG.md) - changelog.
- [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) - dependency inventory and licenses.
- [`docs/WIRING-QUEUE.md`](docs/WIRING-QUEUE.md) - outstanding wiring work per feature.
- [`docs/mcp.md`](docs/mcp.md) - MCP server transport and tool reference.
- [`docs/PERFORMANCE-MODES.md`](docs/PERFORMANCE-MODES.md) - the Lite / Balanced / Performance resource modes.
- [`docs/vscode-import.md`](docs/vscode-import.md) - VS Code settings mapping (a library function only - there is no VS Code importer in the product) and the portable settings import.

## Requirements

- Windows 10/11 (the CLI integration is written against `gradlew.bat` / `adb.exe`; the GUI crates are cross-platform but other platforms are untested).
- Rust toolchain - developed with `rustc`/`cargo` 1.99.1, edition 2021.
- For real Android builds/tests only: a JDK, Android SDK (`ANDROID_HOME` or `LOCALAPPDATA`), and a warm Gradle cache.

## Build

```powershell
cargo build            # debug
cargo build --release  # release
```

Or run `RustStudio.bat` (Windows): builds release, refuses to start if the window is already running, then launches the GUI. Pass a project folder to open it directly: `RustStudio.bat "D:\path\to\project"`.

## Run

GUI:

```powershell
cargo run --bin rust-studio
cargo run --bin rust-studio -- --open "D:\path\to\project" --sync
```

CLI build-and-launch:

```powershell
cargo run --bin rstudio -- run --project "D:\path\to\project" --task :app:assembleFreeDebug [--device SERIAL] [--adb PATH] [--module-dir DIR]
```

Subcommands (the `rstudio` CLI shares the library services with the GUI):

| Command | What it does |
|---|---|
| `rstudio run --project <DIR> --task <TASK> [--module-dir <DIR>] [--device <SERIAL>] [--adb <PATH>]` | Build one variant, resolve the APK and application ID, then install and launch on a device. |
| `rstudio open --project <DIR> [--json]` | Open a project and print its synced Gradle model. |
| `rstudio sync --project <DIR> [--json]` | Sync the project and print modules, variants and dependencies. |
| `rstudio build --project <DIR> (--variant <NAME> \| --task <TASK>) [--offline] [--rerun]` | Run one wrapper build task without deploying. |
| `rstudio test --project <DIR> (--variant <NAME> \| --task <TASK>) [--offline]` | Run one test task without deploying. |
| `rstudio inspect --project <DIR> [--problems] [--json]` | Run the source inspections over the project. |
| `rstudio dependencies --project <DIR> [--graph] [--module <PATH>]` | Print the parsed Gradle dependency tree, or the declared module graph with `--graph`. |
| `rstudio profile --project <DIR> --memory [--file <HPROF>]` | Summarise a heap dump. |
| `rstudio mcp` | Serve Rust Studio inspection and direct control tools over MCP stdio (no GUI). |

`rstudio mcp` speaks MCP over stdio and exposes project inspection tools plus direct control tools: `write_source`, `run_command`, and plugin tools (`list_plugins`, `plugin_catalog`, `install_plugin`, `set_plugin_enabled`, `run_plugin`), so an agent can edit files, execute commands and run plugin configurations without the GUI or mouse. See [`docs/mcp.md`](docs/mcp.md).

`--help` on either binary prints the full option list.

## Tests

Fast suite (stub Gradle wrapper and `fake-adb`, headless GUI via `egui_kittest`, subprocess UTF-8 handling):

```powershell
cargo test
```

Real-Gradle tests are `#[ignore]`d by default because they need the Android SDK, a JDK and a warm Gradle cache. Run them explicitly:

```powershell
cargo test --test real_build    -- --ignored --nocapture
cargo test --test real_sync     -- --ignored --nocapture
cargo test --test real_variants -- --ignored --nocapture
cargo test --test real_new_project -- --ignored --nocapture
cargo test --test gui_real_run  -- --ignored --nocapture
```

## Repository layout

| Path | Contents |
|---|---|
| `src/gui.rs` | The egui window and widget tree. |
| `src/studio.rs` | State and behaviour behind the window, free of egui types so it can be tested headlessly. |
| `src/sync.rs` | Gradle-wrapper project discovery. |
| `src/resources.rs` | Variant-aware local Android resource resolution. |
| `src/main.rs` | The `rstudio` headless CLI: `run`/deploy plus `open`, `sync`, `build`, `test`, `inspect`, `dependencies`, `profile` and the MCP stdio server. |
| `src/bin/rust_studio.rs` | The native window binary (`rust-studio`). |
| `src/bin/fake_adb.rs`, `src/bin/fake_gradle.rs`, `src/bin/fake_lsp.rs`, `src/bin/fake_terminal.rs` | Test stand-ins for ADB, a build tool, the Kotlin language server and a terminal. |
| `tests/` | Integration tests: fast CLI/GUI/subprocess tests and ignored real-Gradle proofs. |
| `fixtures/demo-app` | Two-flavor Android fixture app (Free/Pro) with distinct application IDs and labels. |
| `fixtures/modules-app`, `fixtures/variants-app` | Multi-module and variant-resolution fixtures. |
| `benchmarks/` | Benchmark harnesses (`cargo bench --bench ide`, soak) and their README. |
| `docs/re/` | Day-by-day reverse-engineering and implementation notes with screenshots. |
| `FEATURES.md` | Everything ported so far, by area, with status. |
| `DEVELOPING.md` | Contributor guide: setup, architecture, conventions, workflow. |

## REMU (Standalone Beta Android Emulator)

[`rust-emulator/`](rust-emulator/) contains the source code for **REMU** (`v0.1.0-beta.1`), an independently developed, lightweight Windows/WHPX Android emulator written in Rust with its own Cargo workspace (`rust-emulator/Cargo.toml` and `rust-emulator/Cargo.lock`).

REMU is currently available as a **standalone beta engine** and is **not yet integrated into the Rust Studio GUI**.

- Overview: [`rust-emulator/README.md`](rust-emulator/README.md)
- Team setup & dependency download guide: [`rust-emulator/TEAM_SETUP.md`](rust-emulator/TEAM_SETUP.md)
- Dependency manifest: [`rust-emulator/DEPENDENCY_MANIFEST.md`](rust-emulator/DEPENDENCY_MANIFEST.md)
- Future IDE integration contract: [`rust-emulator/RUST_STUDIO_INTEGRATION.md`](rust-emulator/RUST_STUDIO_INTEGRATION.md)

## Repository and pushing

- Remote: `https://github.com/Thrytes/Android-Studio-Rust-Port.git`
- Default branch: `main`, tracking `origin/main`
- History: one commit per working session; messages describe the slice that landed. One merge commit exists, so it is not strictly linear.

```powershell
git fetch origin
git rebase origin/main
git add -A
git commit -m "Describe the change"
git push origin main
```

Authentication is machine-local (Git Credential Manager / GitHub CLI). Do not commit tokens. Check access with `gh auth status` before pushing; the repo lives under the `Thrytes` account.

Never commit `target/`, `.freebuff/`, or fixture build output (`build/`, `.gradle/`, `.idea/`, APKs) - `.gitignore` covers these.

## Agent handoff

If you are an AI agent picking this repo up, read [`AGENTS.md`](AGENTS.md) first. It records the current state, exact commands, conventions, and the push procedure.

## License

MIT OR Apache-2.0, as declared in `Cargo.toml`. The full texts are in
[`LICENSE-MIT`](LICENSE-MIT) and [`LICENSE-APACHE`](LICENSE-APACHE).

