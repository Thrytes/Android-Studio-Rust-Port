# HANDOFF - start here

You are picking up **Rust Studio**, a native Android IDE written in Rust
(egui/eframe) at `D:\PROJECTS\ANDROID STUDIO RUST PORT`. This file is for the
next developer (human or AI). The human guide is `DEVELOPING.md`, the feature
inventory is `FEATURES.md`, and the per-ID port status is
`docs/re/parity-ledger.md`.

## Current head

- `git log -1 --oneline`: `6096fa9 feat: apply rebased git and gradle-home gui dialogs`
- Branch `main`, 16 commits ahead of `origin/main`.
- Working tree: one modified file, `fixtures/variants-app/products/client/src/main/res/values/strings.xml`
  (intentionally left uncommitted by the gate runs). `.coding-progress/`
  (progress, claims, blockers, proposals) is local working state and is not
  committed. Check with `git status -sb`.

## Active workflow

- Parallel workers, one file each; `src/studio.rs` and `src/gui.rs` are
  single-owner shared files, so wiring waits for that owner.
- Queue rows are claimed atomically under `.coding-progress/claims/<id>.lock`
  (`New-Item -ItemType File -ErrorAction Stop`). Never delete a claim.
- After claiming, **read the module first**. If the row's acceptance check is
  already satisfied, write `already covered` into the claim and move on.
- Module files stay std-only where possible and verify alone with
  `rustc --test src\<module>.rs`. Shared-file wiring is tracked in
  `docs/WIRING-QUEUE.md`.

## Where the work stands

- Module frontier drained: every catalog row has its standalone module; the
  remaining work is wiring into `studio.rs`/`gui.rs`.
- Wiring queue: `docs/WIRING-QUEUE.md` now carries recorded verdicts. Of 39
  rows (29 `studio.rs`, 10 `gui.rs`): 10 already covered (one partial row),
  12 patch applied, 1 needs-author, 1 blocked, 15 queued. `features.json`
  records most as
  `wired`, but the queue's rule still applies - a row needs a regression test
  proving the user-visible behavior.
- Proposal integration: the consolidation commits (see `CHANGELOG.md`,
  2026-12-20) applied the studio, gui, A4 and debugger batches. The per-id gui
  rebase is not finished: 105 of 111 ids were still unprocessed when that
  session ended (next index in `%TEMP%\gui111-index.txt`).
- Latest gate (`GATE-REPORT-2.md`, at `6096fa9`): `scripts/verify.ps1` 8/8
  passed; full suite 11175 passed, 0 failed, 6 ignored across 23 targets.
  An earlier bisect note calling the two gui failures pre-existing/flaky was
  wrong (its control copy was not at HEAD): they were caused by a stacked gui
  patch suffix, which was reversed and revalidated per patch (15 kept, 12
  rejected); the tree is green since. Re-run the gate before trusting that on
  the current tree.
- Benchmark harness: `benchmarks/ide.rs`, run with `cargo bench --bench ide`.
  Numbers live in `BENCHMARKS.md` - do not quote them here.
- CLI and read-only MCP server: `rstudio` with
  open/sync/build/test/inspect/dependencies/profile/mcp subcommands.
- Compatibility lab (`compatibility/`, `COMPATIBILITY.md`), packaging
  (`packaging/`) and docs (`ARCHITECTURE.md`, `ROADMAP.md`, `BENCHMARKS.md`,
  `CHANGELOG.md`, `docs/re/`).

## Restart commands

```powershell
cargo test --locked --lib
cargo test --locked --test gui
cargo test --locked --test cli
cargo test --locked --test workflow_e2e
cargo bench --bench ide -- --runs 5
```

## Known limitations and blockers

- **Device rows**: 38 A4 rows (device/emulator tools, sensors, camera, network
  shaping, test broadcast, permissions, backups...) need an authorized Android
  device or emulator; several also need a specific AVD profile (foldable,
  automotive, TV, Wear).
- **Remote device**: A4.058 (RS-166) stays blocked - it needs a hosted
  remote-device provider account/credential, and no provider API client exists.
- **Compose host**: the Kotlin/Compose host is absent, so the compiled Compose
  preview cannot render. Discovery, planning, configuration and resource
  resolution are implemented.
- **Signing**: packaging output is unsigned; A4.096 (signing scheme toggles)
  has no signing dialog host yet.
- **Real Gradle acceptance**: needs the Android SDK, JDK and a warm Gradle
  cache (also for creating or wiping real AVDs).
- **Patch backlog**: needs-author patches still conflict or are corrupt
  (`A2-A2.057/059/060/062/063/064`, `A4-A4.052`, and others listed in
  `.coding-progress/proposals/STATUS.md`); regenerate at apply time because
  shared files keep moving.
- `cargo fmt --check` / `clippy -D warnings` fail on pre-existing files; see
  `.coding-progress/blockers.md`.

## Where to look next

1. `AGENTS.md` (repo rules)
2. `docs/WIRING-QUEUE.md` (what is waiting on shared files)
3. `.coding-progress/proposals/STATUS.md` (per-patch verdicts and rebase passes)
4. `docs/re/parity-ledger.md` (honest per-ID state)
5. `BENCHMARKS.md` (measured performance)
