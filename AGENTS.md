# AGENTS.md - agent handoff

Instructions for an AI agent (or human) continuing this repository without the
original session; everything below was observed on the development machine.

## What this project is

Rust Studio: a native Android IDE in Rust (GUI `egui`/`eframe`); Android integration
drives the project's `gradlew.bat` and the SDK's `adb.exe`. Windows-first, edition
2021, crate `rstudio`.

## Current state

- Date: 2026-12-20. Head at this refresh: `7686f33 style: normalize studio.rs line endings to LF` - the hash moves constantly in a shared checkout, so recheck with `git log --oneline -1`.
- Branch `main`, remote `https://github.com/Thrytes/Android-Studio-Rust-Port.git`; history is mostly linear but not strictly (one merge commit exists). Windows 10/11, PowerShell, `git` 2.x, `rustc`/`cargo` 1.99.1.
- CI workflow at `.github/workflows/ci.yml`; local verification is still the documented path.
- `.coding-progress/` (progress, claims, blockers) is local working state, not committed.

Check the real state instead of trusting this snapshot:

```powershell
git status -sb
git log --oneline -5
```

## Parallel-worker protocol

- One worker owns one file. `src/studio.rs`, `src/gui.rs` and `src/lib.rs` are
  single-owner shared files, so wiring waits for that owner.
- Claim a queue row atomically before editing:
  `New-Item -ItemType File -Path ".coding-progress\claims\<id>.lock" -ErrorAction Stop`.
  If it exists, move to the next row. Never delete a claim. Claim exactly one row
  per turn; never batch rows.
- After claiming, read the module first. If the row's acceptance check is already
  satisfied, write `already covered` into the claim and move on.
- The wiring queue is `docs/WIRING-QUEUE.md`.

## Honest status rules

- A row is `wired` only when the call path exists and a regression test proves the
  user-visible behaviour. Module tests alone never close a wiring row.
- Never weaken or delete assertions to make a check pass, and never claim a status
  from an aggregate test count.

## Verification

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\verify.ps1   # 8-step fast gate
cargo test --locked --lib
cargo test --locked --test gui
cargo test --locked --test cli
cargo test --locked --test workflow_e2e
cargo bench --bench ide -- --runs 5
```

`scripts\verify.ps1 -Full` adds the workspace suite. The lib suite is green at
the last recorded gate; do not pin its count here - it drifts as rows land.

Real-Gradle tests stay `#[ignore]`d (need Android SDK, JDK, warm Gradle cache, and a device for the deploy paths).

`RustStudio.bat` builds release and launches the GUI; it refuses to start if
`rust-studio.exe` is already running.

## Known blockers

- Kotlin/Compose host absent: the compiled Compose preview cannot render.
- Real device/emulator acceptance is recorded in
  `.coding-progress/DEVICE-EVIDENCE.md` (40 PASS, 0 FAIL, 1 SKIPPED-API28, 9
  BLOCKED; the Redmi 6A, API 28, `dea7de7b7d29`, is disconnected now); a debug
  session is not recorded. Real Gradle acceptance passed 4/4 suites. Packaging
  output is unsigned.
- `cargo fmt --check` / `clippy -D warnings` fail on pre-existing files; see
  `.coding-progress/blockers.md`.

## Push procedure

```powershell
cd "D:\PROJECTS\ANDROID STUDIO RUST PORT"
git fetch origin
git rebase origin/main        # replay your work onto latest main
git add -A
git commit -m "Describe the slice"
git push origin main
if ($LASTEXITCODE -ne 0) { throw "push failed" }
```

PowerShell surfaces `git` stderr as a red `NativeCommandError` even on success; judge by
`$LASTEXITCODE` / `git status -sb` / `git ls-remote origin main`.

Auth is machine-local (Git Credential Manager / GitHub CLI) - never a token in a file.
`gh auth status` must show an account with write access to `Thrytes/Android-Studio-Rust-Port`;
fix auth (`gh auth switch`, `gh auth login`) rather than rewriting the remote.

## Do not commit

- `target/` (multi-GB build output)
- `.freebuff/` (local tool state, includes `project-id`)
- Fixture build output: `build/`, `.gradle/`, `.idea/`, `local.properties`, `*.apk`, `*.aab`
- Anything with credentials or machine-specific paths

`.gitignore` covers these. If `git status` lists thousands of files, fix ignore rules first.

## Architecture map

- `src/lib.rs` - headless core. It declares 871 top-level modules at this refresh (recount: `Select-String -Path src\lib.rs -Pattern '^pub mod |^mod '`); the count moves as modules land.
- `src/gui.rs` - egui window and widget tree.
- `src/studio.rs` - state/behaviour behind the window, no egui types; headless-testable.
- `src/startup.rs` - CLI routing for the window.
- `src/main.rs` - headless `rstudio` CLI and read-only MCP stdio server (`rstudio mcp`).
- `src/sync.rs`, `src/resources.rs`, `src/findinfiles.rs`, `src/structure.rs` - discovery, resources, search, outline.
- `src/history.rs`, `src/lines.rs`, `src/build.rs`, `src/apk.rs`, `src/adb.rs` - history, lines, build, artifacts, adb.
- `src/processext.rs` - process helpers, including `hide_window` for native children.
- `src/remu.rs` - managed REMU virtual-device subprocess (`remu start --control-stdin --adb-port 15555`); REMU source lives in `remu/`.
- `src/bin/rust_studio.rs` - native window entry; `src/bin/fake_*.rs` - test stand-ins.
- `tests/`, `fixtures/`, `docs/re/` - integration tests, sample apps, engineering notes.

## Conventions

- Keep the layering: `studio.rs` stays free of egui types so headless tests can drive it.
- `.bat` files cannot be executed directly by Rust; run them through `cmd.exe` (see `src/build.rs`).
- Every native process on Windows runs hidden: `processext::hide_window` in code, `Start-Process -WindowStyle Hidden` in scripts. Never spawn a visible window.
- Build/logcat output is not guaranteed UTF-8; use `src/lines.rs`, not `String::from_utf8`.
- Never trust a build step implicitly: check exit status and stop the chain on failure.
- Tests needing a real SDK/Gradle stay `#[ignore]`d and documented in their module header; commit messages are an imperative summary of the slice.

## Handoff checklist

1. `git status -sb` - know which files are yours; `.coding-progress/` stays local.
2. Run the verification commands above for the area you touched.
3. Update `docs/re/` if non-trivial, then commit, push, and confirm `git ls-remote origin main` matches `git rev-parse HEAD`.
