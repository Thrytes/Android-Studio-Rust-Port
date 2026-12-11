# HANDOFF - for the next AI agent

You are picking up **Rust Studio**, a native Android IDE written in Rust
(egui/eframe) at `D:\PROJECTS\ANDROID STUDIO RUST PORT`. This file is written for
an AI agent continuing the work; the human guide is `DEVELOPING.md` and the
feature inventory is `FEATURES.md`.

## Get the repo

```powershell
git clone https://github.com/Thrytes/Android-Studio-Rust-Port.git
cd Android-Studio-Rust-Port
git status -sb          # expect clean, main in sync with origin/main
cargo build
cargo test
```

Windows 10/11, Rust 1.99+ (edition 2021). Optional for device features:
Android SDK (`%LOCALAPPDATA%\Android\Sdk` or `ANDROID_HOME`), `kotlin-lsp`
(`RUSTUDIO_KOTLIN_LSP`), `scrcpy` (`RUSTUDIO_SCRCPY`).

## Current state (verify it, do not trust this snapshot)

- 2023 library tests and 34 GUI tests green at the time of writing, plus
  CLI/LSP/session/terminal suites.
- `cargo build --all-targets` is clean and warning-free.
- The 400-item port catalog (`Rust-Studio-400-Feature-Port-Catalog.md`) is
  being worked through in ID order: `docs/re/parity-ledger.md` records the
  honest status of every ID, and FEATURES.md has the done/partial subset.
- Child processes must never flash a console window: always call
  `crate::processext::hide_window(&mut command)` before spawning on Windows.
- Latest engineering notes: `docs/re/day-20` through `day-24`.

Run these first:

```powershell
git log --oneline -5
cargo test --lib
cargo test
```

## Architecture in one screen

- `src/gui.rs` - every widget and dialog (egui). Big file, own it alone.
- `src/studio.rs` - all state and behaviour, deliberately free of egui types
  so it is headless-testable. **Keep it that way.**
- `src/lib.rs` - the single module list. Every new module goes here.
- `src/main.rs` - the `rstudio run` CLI: build -> resolve APK -> deploy.
- `src/bin/` - the GUI binary plus test doubles (`fake_adb`, `fake_gradle`,
  `fake_lsp`, `fake_terminal`).
- Feature modules at `src/` root - one self-contained file per feature
  (`lsp`, `regexlite`, `sdk`, `avd`, `emulator`, `devices`, `mirror`,
  `video_decode`, `jdwp`, `debugger`, `xmlattr`, `layout_editor`, ...).
- `tests/` - integration tests; `fixtures/` - Android fixture apps.

## How this repository is worked on

1. One feature = one new standalone module.
2. Modules are **dependency-free** (std only, no `crate::` references) so they
   verify alone:
   `rustc --edition 2021 --test src\myfeature.rs -o $env:TEMP\myfeature_tests.exe; & $env:TEMP\myfeature_tests.exe`
3. One integration owner wires the module into `lib.rs`, `studio.rs` and
   `gui.rs` and runs the full suite. Shared files have exactly one editor at a
   time - that is what makes parallel subagent work conflict-free.
4. Every batch ends with `cargo build --all-targets` clean and `cargo test`
   green, plus a note in `docs/re/`.

## Conventions that have saved real bugs here

- Character offsets (`char`), never byte offsets, for editor positions.
- `studio.rs` has no egui types.
- Subprocess output is not UTF-8: use `lines.rs`, never `String::from_utf8`.
- Never trust a build step: check exit status and stop the chain.
- A failed save must leave the buffer untouched (save actions run only when
  the write can proceed).
- GUI tests that assert exact bytes disable cosmetic save actions in the
  harness - do not weaken them, set the preference explicitly.
- PowerShell reports git/cargo stderr as red `NativeCommandError` even on
  success: trust `$LASTEXITCODE` and `git status -sb`.
- `cargo` can transiently fail with "crate X required to be available in rlib
  format" - rerun once before investigating.
- Watch file paths when editing outside the workspace root; a typo'd path is
  the most common wasted round trip.

## Where the work stands (honest)

**Solid:** 20 small IDE features, Device Manager + emulator lifecycle + AVD
wizard, Rust Connect backend (scrcpy external mirror, embedded pipeline,
input mapping, capture, APK sharing), Kotlin LSP integration, find/replace,
bookmarks, terminal, local history + diff, encoding-aware documents.

**Big features, partial parity:**

1. **Java debugger** - JDWP stack complete and tested (codec, client, TCP
   transport, value formatting, session model), gutter breakpoints, and a
   Debug action that attaches to the running app and reads the VM identity.
   Missing: the event loop (breakpoint delivery, call stack, locals,
   Step Over / Resume / Stop), a debuggable fixture app, and a live run on
   Pixel_10a. Start in `src/debugger.rs` + `src/debugger_client.rs`, then
   wire into `studio.rs`.
2. **Layout editor** - Code/Split/Design modes, component tree, clickable
   preview, attribute panel with source-range edits and undo. Missing:
   drag-and-drop, layoutlib-accurate rendering, themes/styles.

**Also pending:** live embedded mirror acceptance run, screen-recording UI,
pointer injection into the embedded view, QR physical scan (needs Android
11+; the test phone is Android 9), split editor panes, project-wide replace,
HTTP client execution.

## Git workflow

```powershell
git fetch origin
git rebase origin/main
# work, test
git add -A
git commit -m "Describe the slice"
git push origin main
```

Keep history linear. Never commit `target/`, `.freebuff/`, fixture build
output, or secrets.

## Read order before touching code

1. `AGENTS.md` (repo rules)
2. `FEATURES.md` (what exists)
3. `DEVELOPING.md` (how to build and test)
4. The last two files in `docs/re/`
