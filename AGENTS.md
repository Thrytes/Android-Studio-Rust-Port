# AGENTS.md - agent handoff

Instructions for an AI agent (or a human) continuing work on this repository without
the original session. Everything below was observed on the machine where the project
was developed, not guessed.

## What this project is

Rust Studio: a native Android IDE written in Rust. GUI is `egui`/`eframe`; the
Android integration drives the project's own `gradlew.bat` and the SDK's `adb.exe`.
Windows-first, edition 2021, crate name `rstudio`.

## Current state (when this file was written)

- Date: 2026-12-07
- Default branch: `main`
- Remote: `https://github.com/Thrytes/Android-Studio-Rust-Port.git`
- Working history is linear; `main` tracks `origin/main`.
- Windows 10/11, PowerShell, `git` 2.x, `rustc`/`cargo` 1.99.1.
- No CI. Verification is local: `cargo build` + `cargo test`.

Check the real state instead of trusting this snapshot:

```powershell
git status -sb
git log --oneline -5
git remote -v
cargo --version
rustc --version
```

## Build, run, test

```powershell
cargo build
cargo build --release
cargo run --bin rust-studio
cargo run --bin rstudio -- run --project <DIR> --task :app:assembleFreeDebug
cargo test
```

Real-Gradle tests are ignored by default (need Android SDK, JDK, warm Gradle cache):

```powershell
cargo test --test real_build      -- --ignored --nocapture
cargo test --test real_sync       -- --ignored --nocapture
cargo test --test real_variants   -- --ignored --nocapture
cargo test --test real_new_project -- --ignored --nocapture
cargo test --test gui_real_run    -- --ignored --nocapture
```

`RustStudio.bat` builds release and launches the GUI; it refuses to start if
`rust-studio.exe` is already running.

## Push procedure

```powershell
cd "D:\PROJECTS\ANDROID STUDIO RUST PORT"
git fetch origin
git rebase origin/main        # keep history linear
# edit, build, test
git add -A
git commit -m "Describe the slice"
git push origin main
```

PowerShell quirk: `git` writes progress to stderr, and PowerShell surfaces that as a
red `NativeCommandError` even when the push succeeds. Judge the result by
`$LASTEXITCODE` / `git status -sb` / `git ls-remote origin main`, not by the red text.

```powershell
git push origin main
if ($LASTEXITCODE -ne 0) { throw "push failed" }
git status -sb
```

Authentication is machine-local through Git Credential Manager and/or the GitHub CLI.
Never put a token in a file or commit. Before pushing:

```powershell
gh auth status
```

`gh` may hold several accounts; the active one must have write access to the
`Thrytes/Android-Studio-Rust-Port` repository. If a push is rejected, fix auth
(`gh auth switch`, `gh auth login`) rather than rewriting the remote.

## Do not commit

- `target/` (multi-GB Rust build output)
- `.freebuff/` (local tool state, includes `project-id`)
- Fixture build output: `build/`, `.gradle/`, `.idea/`, `local.properties`, `*.apk`, `*.aab`
- Anything containing credentials or machine-specific paths

`.gitignore` covers the above. If `git status` suddenly lists thousands of files,
stop and fix the ignore rules before committing.

## Architecture map

- `src/gui.rs` - the egui window and widget tree.
- `src/studio.rs` - state/behaviour behind the window, no egui types; headless-testable.
- `src/startup.rs` - CLI routing for the window (`--open`, `--sync`, `--new-project`, demo helpers).
- `src/sync.rs` - Gradle-wrapper project discovery.
- `src/resources.rs` - variant-aware resource resolution.
- `src/structure.rs` - line-oriented outline for the Structure tool window.
- `src/findinfiles.rs` - worker-thread project search using open buffers.
- `src/history.rs` - per-document undo/redo storing changed regions.
- `src/lines.rs` - line reading that survives invalid UTF-8.
- `src/build.rs` - runs the project's Gradle wrapper and streams output.
- `src/apk.rs` - resolves APK + application ID from AGP `output-metadata.json`.
- `src/adb.rs` - checked wrapper over `adb.exe` (devices, install, launch, logcat).
- `src/main.rs` - `rstudio run` CLI: build -> identify output -> deploy, stop on first failure.
- `src/bin/rust_studio.rs` - native window entry point.
- `src/bin/fake_adb.rs`, `src/bin/fake_gradle.rs` - test stand-ins.
- `tests/` - fast integration tests plus ignored real-Gradle proofs.
- `fixtures/` - `demo-app` (two flavors), `modules-app`, `variants-app`.
- `docs/re/` - day-by-day engineering notes and screenshots; read these for design rationale.

## Conventions

- Keep the layering: `studio.rs` must stay free of egui types so headless tests can drive it.
- Windows subprocesses: `.bat` files cannot be executed directly by Rust; run them through `cmd.exe` (see `src/build.rs`).
- Output from build tools/logcat is not guaranteed UTF-8; use `src/lines.rs` rather than `String::from_utf8`.
- Never trust a build step implicitly: check exit status and stop the chain on failure.
- Tests that need a real SDK/Gradle stay `#[ignore]`d and are documented in their module header.
- Commit messages: imperative summary of the slice, e.g. "Add project creation, synced Android view, variant navigation, and Find in Files."

## Handoff checklist

1. `git status -sb` - clean tree, `main` in sync or ahead of `origin/main`.
2. `cargo build` - compiles.
3. `cargo test` - fast suite passes.
4. Update `docs/re/` with a short note if the change is non-trivial.
5. Commit, push, then confirm `git ls-remote origin main` matches `git rev-parse HEAD`.
