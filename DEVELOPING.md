# Developing Rust Studio

A native Android IDE written in Rust (egui/eframe). This guide is for
contributors working on their own machine. The crate layout, layers and shared
services are documented in [`ARCHITECTURE.md`](ARCHITECTURE.md).

## Prerequisites

- Windows 10/11 (the Gradle/ADB bridges are written against `gradlew.bat` and
  `adb.exe`; the GUI crates are cross-platform but other platforms are untested)
- Rust toolchain 1.99+ (edition 2021)
- For device features only: Android SDK with platform-tools, emulator,
  cmdline-tools (`ANDROID_HOME` / `ANDROID_SDK_ROOT`, or the default
  `%LOCALAPPDATA%\Android\Sdk`), a JDK for Gradle builds
- Optional: `kotlin-lsp` for language intelligence
  (`RUSTUDIO_KOTLIN_LSP`), `scrcpy` for mirroring (`RUSTUDIO_SCRCPY`)

## Build, run, test

```powershell
cargo build
cargo build --release
cargo run --bin rust-studio
cargo run --bin rstudio -- run --project <DIR> --task :app:assembleDebug --device <SERIAL>
cargo test
```

Focused verification of the shared workflows (run these before sending a
change that touches them):

```powershell
cargo check --locked
cargo test --locked --lib
cargo test --locked --test cli
cargo test --locked --test workflow_e2e
```

Micro-benchmarks (harness in `benchmarks/ide.rs`, never shipped):

```powershell
cargo bench --bench ide -- --runs 5
cargo bench --bench ide -- --runs 5 --json   # machine-readable lines
```

Real-Gradle tests are `#[ignore]`d by default (they need the SDK, a JDK and a
warm Gradle cache):

```powershell
cargo test --test real_build -- --ignored --nocapture
cargo test --test real_sync -- --ignored --nocapture
cargo test --test real_variants -- --ignored --nocapture
cargo test --test real_new_project -- --ignored --nocapture
cargo test --test gui_real_run -- --ignored --nocapture
```

Lab and packaging entry points:

```powershell
powershell -ExecutionPolicy Bypass -File compatibility\run.ps1
powershell -ExecutionPolicy Bypass -File compatibility\run.ps1 --dry-run
powershell -ExecutionPolicy Bypass -File packaging\portable.ps1 -DryRun
```

`compatibility\run.ps1` runs the Tier 0 fixture lab and writes
`compatibility\results.json`; `--dry-run` prints the plan without executing
anything. `packaging\portable.ps1 -DryRun` prints the portable archive plan
without building, staging or writing; without `-DryRun` it builds both ship
binaries, stages a fixed whitelist and writes the zip plus its SHA256 checksum.

## Architecture

See [`ARCHITECTURE.md`](ARCHITECTURE.md) for the crate layout, layers, shared
services, process rules and what is intentionally not here. The one rule every
contributor needs: `src/studio.rs` stays free of egui types so the core can be
tested headlessly; UI code belongs in `src/gui.rs`.

## How features are built here

The established loop (also how this repo was built with AI agents):

1. One catalog row = one feature module: a flat file at `src/<feature>.rs`,
   owned by one worker.
2. Modules are written **dependency-free** (std only, no `crate::` references)
   so they can be verified alone:
   `rustc --edition 2021 --test src\myfeature.rs -o $env:TEMP\myfeature_tests.exe`,
   then run the executable.
3. Every module carries its own `#[cfg(test)] mod tests`; the tests are
   std-only so they pass both standalone and inside the lib suite.
4. `pub mod <name>;` in `src/lib.rs` registers the module - `lib.rs` is the
   single list of modules.
5. Shared files (`src/studio.rs`, `src/gui.rs`, `src/lib.rs`) have exactly one
   owner at a time; a worker that owns only a feature module never edits them.
   That is what keeps parallel work conflict-free.
6. One integration owner wires the module into `studio.rs`/`gui.rs` and runs
   the full suite.
7. Every batch ends with `cargo build --all-targets` clean and `cargo test`
   green, plus a note in `docs/re/`.

## Conventions

- `studio.rs` stays free of egui types; the GUI renders state and calls model
  methods.
- Native processes are spawned hidden on Windows: application code uses
  `processext::hide_window`, and scripts or agent runs use
  `Start-Process -WindowStyle Hidden` so no console window flashes.
- Character offsets, not byte offsets, for editor positions (UTF-8 safe).
- Subprocess output is not guaranteed UTF-8: use `lines.rs`, never
  `String::from_utf8`.
- Never trust a build step implicitly: check exit status and stop the chain.
- Prefer no new dependencies; if one is truly required (e.g. `qrcode`,
  `openh264`), record why in the day note.
- Tests that need hardware stay `#[ignore]`d or behind fakes, and say so.
- Commit messages: imperative summary of the slice.

## Adding a feature - checklist

1. Pick one catalog row, read its acceptance check, and read `AGENTS.md`,
   `FEATURES.md` and the latest `docs/re/` notes.
2. Write the module with `#[cfg(test)] mod tests`; verify standalone.
3. `pub mod <name>;` in `src/lib.rs`.
4. Wire into `studio.rs` (state + methods) and `gui.rs` (widgets/dialogs).
5. Add an integration-level test where it matters (model test in
   `studio.rs` tests, GUI test in `tests/gui.rs`).
6. Run `cargo test` and the focused suites; `cargo build --release`.
7. `docs/re/day-XX-<topic>.md` with what landed, test counts, and honest gaps.

## Git workflow

```powershell
git fetch origin
git rebase origin/main
git add -A
git commit -m "Describe the slice"
git push origin main
```

History stays linear (one commit per working session). Auth is machine-local
(Git Credential Manager / `gh`). PowerShell shows git's stderr as red
`NativeCommandError` even on success - trust `$LASTEXITCODE` and `git status -sb`.

Never commit `target/`, `.freebuff/`, fixture build output (`build/`, `.gradle/`,
`.idea/`, `local.properties`, APKs) or secrets.

## Where to start

- Editor/UI work: `src/gui.rs` + `src/studio.rs` (the `Editor` section).
- Android build/device work: `src/sync.rs`, `src/build.rs`, `src/adb.rs`,
  `src/devices.rs`, `src/emulator.rs`.
- Language intelligence: `src/lsp.rs`, `src/kotlin_lsp.rs`.
- Big-feature tracks: JDWP debugger (`src/jdwp.rs`, `src/debugger*.rs`),
  layout editor (`src/layout_preview.rs`, `src/xmlattr.rs`,
  `src/layout_editor.rs`, `src/layout_props.rs`).

`FEATURES.md` tracks what exists; `docs/re/` tracks why.
