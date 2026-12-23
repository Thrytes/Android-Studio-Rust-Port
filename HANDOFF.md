# HANDOFF - start here

You are picking up **Rust Studio**, a native Android IDE written in Rust
(egui/eframe) at `D:\PROJECTS\ANDROID STUDIO RUST PORT`. This file is for the
next developer (human or AI). The human guide is `DEVELOPING.md`, the feature
inventory `FEATURES.md`, the per-ID status `docs/re/parity-ledger.md`, and the
session record `SESSION-SUMMARY.md`.

## Current head (2026-12-23)

- `git log -1 --oneline`: `588dba0 feat(lsp): map more extensions to language ids`
- Branch `main`, 2 commits ahead of `origin/main` (`447440d`).
- Shared checkout: other workers may hold uncommitted edits; check
  `git status -sb`. `.coding-progress/` is local working state, not committed.
  The pre-existing `fixtures/variants-app/.../strings.xml` change is
  intentionally uncommitted.

## What is done

- **Register exhausted.** `features.json` holds 800/800 rows (RS-001..RS-800,
  40 ranges of 20, no gaps or duplicates): 9 passed / 394 wired / 228 partial /
  169 helper (`LEDGER-FINAL.md`, 2026-12-23). `GAP-REPORT.md` swept the then-current partial and helper rows (404).
- **Proposals recounted.** `INTEGRATION-CERTIFICATE.md` (2026-12-23) over all
  365 proposal patches: 17 rebased / 91 retired / 3 needs-author / 2 applied /
  0 dropped / 252 no verdict. Its content check of the 56 open gui ids: 52
  fully present, 4 present in adapted form, 0 truly missing.
- **Performance wins.** `load_project` duplicate work removed, `filewatch`
  per-entry metadata query removed, highlight `push_token` preallocated - see
  `SESSION-SUMMARY.md` and `BENCHMARKS.md`.
- **Clippy clean in non-shared files.** Priority-lint warning blocks in allowed
  files 428 -> 0 (`docs/CLIPPY-TRIAGE.md`).
- **Gates green.** `GATE-REPORT-3.md` (HEAD 7686f33, 2026-12-20):
  `scripts/verify.ps1` 8/8 steps, full workspace 11180 passed / 0 failed /
  6 ignored. Latest full gate (`GATE-REPORT-14.md`, HEAD 447440d): full suite
  11415 passed / 0 failed / 7 ignored, lib 11176, GUI 169; current suite after
  later worker changes: lib 11194, GUI 173. Clippy 0 warning blocks
  (`docs/CLIPPY-TRIAGE.md`). Release build PASS (`RELEASE-BUILD-REPORT.md`).

## What is left

- **Device/emulator rows** - `DEVICE-EVIDENCE.md` records 40 rows PASS, 0
  FAIL, 1 SKIPPED-API28 and 9 BLOCKED; a debug session is not recorded. The
  Redmi 6A (`dea7de7b7d29`, API 28) is disconnected now. A4.058 (RS-166) needs
  a hosted remote-device provider. Real Gradle acceptance passed 4/4 suites
  (`REAL-TOOLCHAIN-REPORT.md`).
- **Compose host** - the compiled Compose preview cannot render without the
  external Kotlin/Compose host.
- **Signing** - the packaging output is unsigned, no signing credentials exist,
  and A4.096 signing-scheme toggles have no dialog host.
- **Open proposal ids** - 0 truly missing; 4 present only in adapted form:
  `A1-A1.050`, `A2-A2.051`, `A2-A2.071`, `A4-A4.054`; 252 proposals still have
  no verdict (`INTEGRATION-CERTIFICATE.md`).
- **Plugin M2** - in progress: plugin filetypes routing is wired
  (`Registry.filetypes` + `pluginlsp::language_matches_with_filetypes`, used by
  `Studio::plugin_lsp_for` / `lsp_did_open`), `lsp::language_id` maps many
  extensions plus `Dockerfile` by file name, and the Build panel has Hot Reload
  (`r`) / Hot Restart (`R`) buttons for running plugin configs. The Widget
  Inspector/DevTools is not started; binary IntelliJ plugins are out of scope.
  Hot reload is not proven on a device (none attached).
- **Shared-file clippy** - done: `cargo clippy --locked --all-targets` reports
  0 warning blocks (`docs/CLIPPY-TRIAGE.md`; the 230 default-target figure was an intermediate pass).
- **Release-mode lib rerun** - done: 11061 passed / 0 failed on rerun; the first
  run had 2 `StorageFull` failures on a full D: drive, not assertions
  (`RELEASE-BUILD-REPORT.md`).

## Commands to re-prove

```powershell
# Repo state
git status -sb

# Fast gate: 8 suites, hidden child windows
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify.ps1

# Full workspace suite
cargo test --locked --no-fail-fast

# The two current suite gates
cargo test --locked --lib
cargo test --locked --test gui

# Release build
cargo build --locked --release

# Benchmarks (numbers go to BENCHMARKS.md, never hand-edited)
cargo bench --bench ide -- --runs 5

# Ledger totals
$rows = Get-Content '.coding-progress/features.json' -Raw | ConvertFrom-Json
$rows | Group-Object state | Sort-Object Name | ForEach-Object { "$($_.Name) $($_.Count)" }
```

## Where to look next

1. `AGENTS.md` - repo rules.
2. `SESSION-SUMMARY.md` - the 2026-12-20/21 record.
3. `docs/WIRING-QUEUE.md` - per-row wiring verdicts.
4. `.coding-progress/FINAL-TALLY.md` and `FINAL-MISSING.md` - proposal drain.
5. `docs/re/parity-ledger.md` - honest per-ID state.
