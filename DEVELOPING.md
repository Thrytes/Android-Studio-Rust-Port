# Developing Rust Studio

A native Android IDE written in Rust (egui/eframe). This guide is for
contributors working on their own machine.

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

Real-Gradle tests are `#[ignore]`d by default (they need the SDK, a JDK and a
warm Gradle cache):

```powershell
cargo test --test real_build -- --ignored --nocapture
cargo test --test real_sync -- --ignored --nocapture
cargo test --test real_variants -- --ignored --nocapture
cargo test --test real_new_project -- --ignored --nocapture
cargo test --test gui_real_run -- --ignored --nocapture
```

## Architecture

- `src/gui.rs` - the egui widget tree and every dialog.
- `src/studio.rs` - all state and behaviour behind the window, free of egui
  types so it can be tested headlessly. **Keep it that way.**
- `src/main.rs` - the `rstudio run` CLI (build -> resolve APK -> deploy).
- `src/bin/` - the GUI binary plus test doubles (`fake_adb`, `fake_gradle`,
  `fake_lsp`, `fake_terminal`).
- Feature modules are flat files at `src/` root: `sync`, `resources`, `lsp`,
  `findinfiles`, `history`, `diff`, `replace`, `regexlite`, `sdk`, `avd`,
  `emulator`, `devices`, `mirror`, `video_decode`, `jdwp`, `xmlattr`, ...
  `src/lib.rs` is the single list of modules.
- `tests/` - integration tests (GUI through `egui_kittest`, CLI, LSP, session,
  terminal).
- `fixtures/` - Android fixture apps (two flavours, multi-module, variants).
- `docs/re/` - day-by-day engineering notes with rationale. Read these before
  redoing design work.

## How features are built here

The established loop (also how this repo was built with AI agents):

1. One feature = one new self-contained module owned by one worker.
2. Modules are written **dependency-free** (std only, no `crate::` references)
   so they can be verified alone:
   `rustc --edition 2021 --test src\myfeature.rs -o $env:TEMP\myfeature_tests.exe; & $env:TEMP\myfeature_tests.exe`
3. A single integration owner adds the module to `src/lib.rs`, wires it into
   `studio.rs`/`gui.rs`, and runs the full suite.
4. Shared files (`studio.rs`, `gui.rs`, `lib.rs`, `Cargo.toml`) have exactly one
   editor at a time - that is what keeps parallel work conflict-free.
5. Every batch ends with `cargo build --all-targets` clean and `cargo test`
   green, plus a note in `docs/re/`.

## Conventions

- `studio.rs` stays free of egui types; the GUI renders state and calls model
  methods.
- Character offsets, not byte offsets, for editor positions (UTF-8 safe).
- Subprocess output is not guaranteed UTF-8: use `lines.rs`, never
  `String::from_utf8`.
- Never trust a build step implicitly: check exit status and stop the chain.
- Prefer no new dependencies; if one is truly required (e.g. `qrcode`,
  `openh264`), record why in the day note.
- Tests that need hardware stay `#[ignore]`d or behind fakes, and say so.
- Commit messages: imperative summary of the slice.

## Adding a feature - checklist

1. Read `AGENTS.md`, `FEATURES.md` and the latest `docs/re/` notes.
2. Write the module with `#[cfg(test)] mod tests`; verify standalone.
3. `pub mod <name>;` in `src/lib.rs`.
4. Wire into `studio.rs` (state + methods) and `gui.rs` (widgets/dialogs).
5. Add an integration-level test where it matters (model test in
   `studio.rs` tests, GUI test in `tests/gui.rs`).
6. `cargo test`; `cargo build --release`.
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
