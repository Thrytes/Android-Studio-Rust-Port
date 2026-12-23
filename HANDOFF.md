# HANDOFF - start here

You are picking up **Rust Studio**, a native Android IDE written in Rust
(egui/eframe) at `D:\PROJECTS\ANDROID STUDIO RUST PORT`. This file is for the
next developer (human or AI). The human guide is `DEVELOPING.md`, the feature
inventory `FEATURES.md`, the per-ID status `docs/re/parity-ledger.md`, and the
session record `SESSION-SUMMARY.md`.

## Current head (2026-12-23)

- `git log -1 --oneline`: `bebdd37 chore: keep the fmt backup directory out of the repo`
- Branch `main`, in sync with `origin/main` (both `bebdd37`).
- Shared checkout: other workers may hold uncommitted edits; check
  `git status -sb`. `.coding-progress/` is local working state, not committed.
  The pre-existing `fixtures/variants-app/.../strings.xml` change is
  intentionally uncommitted.

## What is done

- **Register exhausted.** `features.json` holds 800/800 rows (RS-001..RS-800,
  40 ranges of 20, no gaps or duplicates): 9 passed / 387 wired / 231 partial /
  173 helper. `GAP-REPORT.md` swept every partial and helper row (404).
- **Proposals drained.** `FINAL-TALLY.md` over the 111 gui ids: 17 rebased /
  35 retired / 3 needs-author / 3 applied / 0 dropped / 53 no verdict.
  `FINAL-MISSING.md` re-checked the 56 unresolved ids in `studio.rs`, `gui.rs`
  and `tests/gui.rs`: 47 fully present, 8 partial, 1 truly missing.
- **Performance wins.** `load_project` duplicate work removed, `filewatch`
  per-entry metadata query removed, highlight `push_token` preallocated - see
  `SESSION-SUMMARY.md` and `BENCHMARKS.md`.
- **Clippy clean in non-shared files.** Priority-lint warning blocks in allowed
  files 428 -> 0 (`docs/CLIPPY-TRIAGE.md`).
- **Gates green.** `GATE-REPORT-3.md` (HEAD 7686f33, 2026-12-20):
  `scripts/verify.ps1` 8/8 steps, full workspace 11180 passed / 0 failed /
  6 ignored. Current gates at 060bd95 (`GATE-REPORT-9.md`, 2026-12-23): full
  suite 11237 passed / 0 failed / 6 ignored, lib 11061, GUI 106; clippy 0
  warning blocks (`GATE-REPORT-8.md`). Release build PASS
  (`RELEASE-BUILD-REPORT.md`, 2026-12-21).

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
- **Open proposal ids** - truly missing: `A2-A2.059`; partially present:
  `A1-A1.050`, `A2-A2.051`, `A2-A2.057`, `A2-A2.071`, `A2-A2.094`,
  `A4-A4.054`, `A4-A4.078`, `A4-A4.079`.
- **Shared-file clippy** - `cargo clippy --locked` still reports 230 warning
  blocks (lib 228, bins 2) after the priority pass.
- **Release-mode lib rerun** - 11050 passed, 2 failed, both `StorageFull` on a
  full D: drive; rerun when space is available.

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
