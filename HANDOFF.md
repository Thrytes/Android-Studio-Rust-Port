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

- ~723 library tests, 34 GUI tests, plus CLI/LSP/session/terminal suites, all
  green at the time of writing.
- `cargo build --release` is clean.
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

## Day 25 update (2026-12-12) - BUGS.md triaged, FEATURES.md backlog implemented

Suite at handoff: **959 library tests** plus all integration suites green
(cli 8, gui 34, lsp 8, subprocess 2, terminal 1; real-SDK tests stay ignored).
Run everything with `cargo test -j 1` - parallel linking of the many test
binaries has OOMed rustc on the dev machine.

BUGS.md: all 15 entries re-checked. Fixed 1, 2, 6, 11, 15; the others were
already handled by the code (the report came from a stale scan).

New modules (each std-only and registered in `lib.rs`): `recovery` (crash
snapshots), `keymap` (rebindable shortcuts), `sqlitefile` (read-only SQLite
parser), `profilerdata` (dumpsys parsers), `foldregions`, `commandpalette`,
`logcatfilter`, `netstats`, `stacktrace`, `manifesteditor`, `depsanalyzer`,
`applinks`.

Wired into the UI: code folding, project-wide replace with preview, rename
file (F2), build output filter + spinner, keymap editor dialog, smart indent,
bookmark gutter markers, editor settings (format on save, line numbers,
current-line highlight), Rust highlighting, template selector (Empty / Basic /
Compose Activity), encoding switch dialog, terminal command palette, logcat
tag/PID filter and level colours, global Find Action, Database Inspector,
Profiler (CPU / Memory / Frames / Network), and the Debug tool window with
expression evaluation and watches.

Honest gaps left: split editor, test-runner integration, screenshot
comparison, layout inspector, resource/theme managers, Database Inspector
SQL/ER/row editing, profiler time-series graphs/energy/method traces, a
persistent JDWP connection for live evaluate/watch traffic, and the AI-assist
items (need a configured model API). The `manifesteditor`, `applinks`,
`stacktrace` and `depsanalyzer` modules are tested but their tool windows are
not wired yet. Details: `docs/re/day-25-bug-triage-and-feature-batch.md`.

## Day 26 update (2026-12-13) - persistent-mode feature run

Suite at handoff: **1323 library tests** plus all integration suites green
(cli 8, gui 37, lsp 8, subprocess 2, terminal 1) via `cargo test -j 1`.

The installed Android Studio on `G:\Android Studio` (AI-262) was inventoried
into `docs/re/feature-gap-editor.md`, `feature-gap-build-debug.md` and
`feature-gap-tools-ui.md`: 780 compared features (180 implemented, 154
partial, 446 missing at the time of the scan).

Implemented in this run (all registered in `lib.rs`): inspections engine and
Problems integration, structural search dialog, Tests tab, navigation editor,
theme inspector, UI hierarchy inspector, resource manager + index, git log
graph, Gradle structure model, lint report import, Compose preview model,
benchmark/screenshot/method-trace/HPROF/ANR/version-catalog/run-configuration
parsers, manifest merger report parser, and more. The Debug tool window now
has expression evaluation, watches and a memory/status section.

Bug sweep: every module compiled into the crate together; two unregistered
modules (`hprof`, `runconfigurations`) were caught and fixed, and the four
riskiest parsers were fuzzed - one real bug (method-trace newline-like thread
ids) was found and fixed.

Note: `lib.rs` has an appended, unsorted block of modules from these batches -
sort it into the main list at the next cleanup pass. Nothing has been
committed to `main`; this work was pushed as the branch
`backlog-implementation` because upstream `main` moved 32+ commits in
parallel.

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
