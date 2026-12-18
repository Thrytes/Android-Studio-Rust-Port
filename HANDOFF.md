# HANDOFF - start here

You are picking up **Rust Studio**, a native Android IDE written in Rust
(egui/eframe) at `D:\PROJECTS\ANDROID STUDIO RUST PORT`. This file is for the
next developer (human or AI). The human guide is `DEVELOPING.md`, the feature
inventory is `FEATURES.md`, and the per-ID port status is
`docs/re/parity-ledger.md`.

## Current head

- `git log -1 --oneline`: `5aaddd5 Persist named run configurations from the edit dialog (RS-185)`
- The working tree has local, uncommitted changes (for example `BENCHMARKS.md`,
  `CHANGELOG.md`). `.coding-progress/` (progress, claims, blockers) is local
  working state only and is not committed. Check with `git status -sb`.

## Active workflow

- 10 parallel workers, one file each; `src/studio.rs` and `src/gui.rs` are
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
- Wiring queues: `docs/WIRING-QUEUE.md` - 32 `studio.rs` rows and 11 `gui.rs`
  rows (rows merged by function).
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

- Kotlin/Compose host absent: the compiled Compose preview cannot render.
  Discovery, planning, configuration and resource resolution are implemented.
- Real device/emulator acceptance needs an authorized device; real Gradle
  acceptance needs the Android SDK, JDK and a warm Gradle cache.
- Packaging output is unsigned.
- `cargo fmt --check` / `clippy -D warnings` fail on pre-existing files; see
  `.coding-progress/blockers.md`.

## Where to look next

1. `AGENTS.md` (repo rules)
2. `docs/WIRING-QUEUE.md` (what is waiting on shared files)
3. `docs/re/parity-ledger.md` (honest per-ID state)
4. `BENCHMARKS.md` (measured performance)
