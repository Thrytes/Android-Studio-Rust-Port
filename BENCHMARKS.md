# Benchmarks

No GUI benchmark numbers are published yet. The library micro-benchmarks below
are measured; this file records the harness, the measurement rules and what is
still unmeasured.

All numbers are machine-specific micro-benchmarks - compare revisions, not machines - and GUI/startup memory metrics marked unmeasured stay unmeasured.

## Latest results

One row per bench case: its newest dated run, median/p95 in milliseconds, with
that run's sample count. Each row has exactly one source; earlier runs stay in
the run history below.

| Bench | Median | p95 | Runs | Source |
|---|---|---|---|---|
| highlight_full | 3.851 | 3.962 | 9 | 2026-12-21 d49dbd9 |
| highlight_incremental_one_line | 4.416 | 4.597 | 9 | 2026-12-21 d49dbd9 |
| line_index_lookup_x1000 | 2.558 | 2.796 | 9 | 2026-12-21 d49dbd9 |
| bracket_match_nested_200 | 0.003 | 0.004 | 9 | 2026-12-21 d49dbd9 |
| livetemplate_fill_mirror | 0.002 | 0.002 | 9 | 2026-12-21 d49dbd9 |
| fuzzy_rank_10k | 10.251 | 10.383 | 9 | 2026-12-21 d49dbd9 |
| json_format_medium | 0.116 | 0.146 | 9 | 2026-12-21 d49dbd9 |
| line_index_build_10k | 0.266 | 0.282 | 9 | 2026-12-21 d49dbd9 |
| diff_large | 0.813 | 0.905 | 9 | 2026-12-21 d49dbd9 |
| find_in_files_generated | 0.807 | 0.887 | 9 | 2026-12-21 d49dbd9 |
| json_format_large | 5.204 | 5.790 | 9 | 2026-12-21 d49dbd9 |
| studio_open_fixture | 5.871 | 5.874 | 9 | 2026-12-21 d49dbd9 |
| project_index_fixture | 0.072 | 0.088 | 9 | 2026-12-21 d49dbd9 |
| workspace_restore_fixture | 0.001 | 0.002 | 9 | 2026-12-21 d49dbd9 |
| studio_open_stress | 25.229 | 28.970 | 9 | 2026-12-21 d49dbd9 |
| project_index_stress | 55.775 | 72.349 | 9 | 2026-12-21 d49dbd9 |
| large_file_open_10mb | 21.488 | 39.447 | 9 | 2026-12-21 d49dbd9 |
| large_file_full_highlight_10mb | 415.989 | 445.192 | 9 | 2026-12-21 d49dbd9 |
| tab_switch_fixture | 0.005 | 0.011 | 9 | 2026-12-21 d49dbd9 |
| undo_100_edits | 0.005 | 0.006 | 9 | 2026-12-21 d49dbd9 |

Re-measured 2026-12-21 at HEAD d49dbd96315b9881fc39860881c328f27a303791 on a
shared machine (other workers running; CPU load 13% / 27% / 17% at the start of
the three invocations). Median is the median of the three invocation medians,
p95 likewise; 9 samples per case. The working tree also carried unrelated
uncommitted edits. Treat deltas against earlier runs with care.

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

## Run history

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

Micro-benchmarks added 2026-12-16, median of 3 runs (milliseconds), same
hardware and release profile as above:

| Bench | Median | p95 |
|---|---|---|
| line_index_build_10k (10k-line index + 1000 lookups) | 0.254 | 0.276 |
| diff_large (5k lines vs 5k lines, 10 changed) | 0.846 | 0.907 |
| find_in_files_generated (50 files, 5k lines searched) | 1.268 | 1.395 |
| json_format_large (~500 KB document) | 7.033 | 7.273 |

Startup-oriented cases added 2026-12-16 (headless, no window), median of 3
runs (milliseconds), same hardware and release profile:

| Bench | Median | p95 |
|---|---|---|
| studio_open_fixture (Studio::new + load_project on fixtures/variants-app, session restore off) | 2.328 | 6.319 |
| project_index_fixture (ProjectIndex::build over the fixture's source files) | 0.084 | 0.088 |
| workspace_restore_fixture (parse + restore of a seeded saved session) | 0.003 | 0.003 |

Generated stress tier added 2026-12-16 (500 Kotlin files of ~40 lines plus
Gradle files in a temp project, removed after the samples), median of 3 runs
(milliseconds), same hardware and release profile:

| Bench | Median | p95 |
|---|---|---|
| studio_open_stress (Studio::new + load_project on the generated project) | 3.698 | 6.041 |
| project_index_stress (ProjectIndex::build over 502 generated files) | 68.173 | 73.783 |

Large-file tier added 2026-12-16 (one 10,000,052-byte Kotlin file, 185,861
lines, removed after the samples), median of 3 runs (milliseconds), same
hardware and release profile:

| Bench | Median | p95 |
|---|---|---|
| large_file_open_10mb (Document::open + first 200 lines tokenised) | 13.715 | 19.749 |
| large_file_full_highlight_10mb (full-file tokenisation, separate cost) | 774.669 | 901.885 |

Against the brief's target of opening a 10 MB source file to the first editable
viewport in under 500 ms, `large_file_open_10mb` passes at a 13.715 ms median
(19.749 ms p95); the full-file tokenisation cost is reported separately and is
not part of that target.

Interactive cases added 2026-12-16, median of 5 runs (milliseconds), same
hardware and release profile. `undo_100_edits` measures the whole 100-undo
run, so its per-undo cost is that median divided by 100:

| Bench | Median | p95 |
|---|---|---|
| tab_switch_fixture (switch between two open tabs + refresh_highlight) | 0.013 | 0.034 |
| undo_100_edits (100 recorded edits undone in a loop) | 0.004 | 0.011 |

Both meet the brief's targets: the tab switch (0.013 ms) is far below 20 ms,
and the per-undo cost (0.004 ms / 100 = 0.00004 ms) is far below 10 ms.

These are micro-benchmarks of library calls, not end-to-end IDE latency. The
editor-latency and memory targets above remain **unmeasured**: no GUI harness
exists yet, so they are not claimed.

## Payload size

Measured 2026-12-16 with `Get-Item .Length` (1 MB = 1,048,576 bytes):

| Artifact | Bytes | Size |
|---|---|---|
| rust-studio-0.1.0-portable.zip | 5,829,020 | 5.6 MB |
| rust-studio.exe | 14,238,208 | 13.6 MB |
| rstudio.exe | 1,091,584 | 1.0 MB |
| release binaries total | 15,329,792 | 14.6 MB |

Target: installer under 150 MB excluding external SDKs - **pass** for both the
portable archive (5.6 MB) and the release binary payload (14.6 MB). The
measurement excludes the Android SDK, JDK and Gradle cache, which come from the
developer's toolchain rather than from Rust Studio.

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

