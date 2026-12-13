# Benchmarks

No GUI benchmark numbers are published yet. The library micro-benchmarks below
are measured; this file records the harness, the measurement rules and what is
still unmeasured.

## Targets (engineering goals, not measurements)

| Metric | Target |
|---|---|
| Cold launch to usable empty workspace | < 2 s |
| Empty IDE private memory | < 150 MB |
| Medium-project IDE private memory | < 500 MB |
| Idle CPU after settling | < 1% of total system capacity |
| Input-to-present latency, p95 | < 10 ms on declared hardware |
| Open a 10 MB source file to first editable viewport | < 500 ms |
| Switch between resident tabs | < 20 ms |
| Warm indexed search, p95 | < 50 ms |
| Typical single editor undo, p95 | < 10 ms |
| Scrolling | 60 FPS sustained, aim 120 |
| Installer, excluding external SDKs | < 150 MB |

## Measured: library hot paths

Command (from the project root):

```powershell
cargo bench --bench ide -- --runs 5
cargo bench --bench ide -- --runs 5 --json   # machine-readable lines
```

The harness is `benchmarks/ide.rs` (`harness = false`, never shipped). It
measures optimized code on:

- AMD Ryzen 5 5500GT, 15 GB RAM, Windows 11 Pro
- rustc 1.99.1 (2026-10-13), `cargo bench` release profile

Results from 2026-12-13, median of 5 runs (milliseconds):

| Bench | Median | p95 |
|---|---|---|
| highlight_full (2000 lines, ~110 KB) | 5.303 | 6.837 |
| highlight_incremental_one_line | 2.873 | 3.108 |
| line_index_lookup_x1000 | 2.500 | 2.928 |
| bracket_match_nested_200 | 0.004 | 0.013 |
| livetemplate_fill_mirror | 0.001 | 0.001 |
| fuzzy_rank_10k | 9.285 | 10.304 |
| json_format_medium | 0.097 | 0.151 |

These are micro-benchmarks of library calls, not end-to-end IDE latency. The
editor-latency and memory targets above remain **unmeasured**: no GUI harness
exists yet, so they are not claimed.

## Rules

- Measure optimized binaries (`cargo build --release`), same hardware, power
  mode, project revision, SDK/JDK and cache state.
- Separate cold and warm runs; report sample count, raw data, median, p95,
  peak memory and error rate.
- Report IDE-only and total process-tree memory separately. Count shared
  services once and document attribution.
- Never claim a speedup by postponing indexing or disabling a competing
  feature.
- Unavailable baselines are recorded as `unmeasured`, not estimated.

