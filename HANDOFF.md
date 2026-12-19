# HANDOFF - start here

You are picking up **Rust Studio**, a native Android IDE written in Rust
(egui/eframe) at `D:\PROJECTS\ANDROID STUDIO RUST PORT`. This file is written for
the next developer (human or AI). The human guide is `DEVELOPING.md`, the
feature inventory is `FEATURES.md` and the per-ID status of the port catalog is
`docs/re/parity-ledger.md`.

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

## Where the work stands

- Two port catalogs, 800 numbered targets in total:
  - `Rust-Studio-400-Feature-Port-Catalog.md` (RS-001..RS-400)
  - `Rust-Studio-Feature-Port-Catalog-401-800.md` (RS-401..RS-800)
- Status of volume 1 is tracked ID by ID in `docs/re/parity-ledger.md`
  (`implemented`, `partial`, `todo`). Volume 2 status is not in that file yet.
- At the last handoff: about 123 IDs implemented, 38 partial in volume 1, and
  roughly 100 further modules delivered for volume 2 - most of the first 500
  IDs are covered, the rest is open.
- 4000+ library tests and 34 GUI tests green at the last run.
- Latest engineering notes: `docs/re/day-20` through `day-24`.

Run these first to see the true state:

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
- Feature modules at `src/` root - one self-contained file per feature.
- `tests/` - integration tests; `fixtures/` - Android fixture apps.

## How this repository is worked on

1. Pick the next `todo` ID from the catalog (in ID order) and read its row.
2. One feature = one new standalone module `src/<feature>.rs`.
3. Modules are **dependency-free** (std only, no `crate::` references) so they
   verify alone:
   `rustc --edition 2021 --test src\myfeature.rs -o $env:TEMP\myfeature_tests.exe; & $env:TEMP\myfeature_tests.exe`
4. One integration owner wires the module into `lib.rs`, `studio.rs` and
   `gui.rs` and runs the full suite. Shared files have exactly one editor at a
   time - that is what makes parallel work conflict-free.
5. Update the matching row in `docs/re/parity-ledger.md` with the honest status
   (`implemented` only when it works end to end; `partial` when a foundation is
   in place; never `verified` without a real acceptance run).
6. Commit and push small, compilable slices.

## Hard rules

- Keep `studio.rs` free of egui types; use char offsets, never byte offsets.
- Never fake verification: a button existing is not a passing acceptance check.
- Every child process on Windows must go through
  `crate::processext::hide_window(&mut command)` - no console windows may flash.
- Never commit `target/`, fixture build output, `.freebuff/` or secrets
  (`.env.local`, `api_keys.json`, `*.keystore`).
- Do not launch the emulator or Gradle builds without asking; the machine also
  runs other work.

## Known blockers (need a real device/emulator)

- Live emulator, debugger and trace verification needs `Pixel_10a` started.
- The embedded mirror acceptance run needs a GUI session against the phone.
- QR pairing needs an Android 11+ phone (the Redmi 6A is Android 9).

## Where to look next

1. `AGENTS.md` (repo rules)
2. `FEATURES.md` (what exists)
3. `DEVELOPING.md` (how to build and test)
4. `docs/re/parity-ledger.md` (the honest per-ID state)
5. The last two files in `docs/re/`

## Persistent run handoff (2026-12-19)

- Branch `ssggi/parity-run-dec2026`: 137 new std-only feature modules registered in `lib.rs`, each verified standalone with rustc.
- Fresh-eyes bug hunt: 11 real bugs fixed with regression tests (jarsignature DER underflow, settingssearch initials, reflog timestamp overflow, plus 8 UI/state bugs in `gui.rs`/`studio.rs`).
- Suite: 10,045 library tests + 36 GUI tests green (`cargo test -j 1`).
- Device build proof on the Infinix X689 still pending: server restarts repeatedly cancelled the Gradle runs. The SDK is at `G:\Andriod SDK`.
- Nothing merged to `main`; compare this branch with `origin/main` before choosing the final.
