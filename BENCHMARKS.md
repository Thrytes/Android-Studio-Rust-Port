# Benchmarks

Library micro-benchmarks, headless GUI frame cases and real release-process
measurements below are measured; this file records the harness, the measurement
rules and what is still unmeasured. Android Studio comparison stays unmeasured
(no Android Studio installed on this machine).

All numbers are machine-specific micro-benchmarks - compare revisions, not machines.

## Latest results

One row per bench case: its newest dated run, median/p95 in milliseconds, with
that run's sample count. Each row has exactly one source; earlier runs stay in
the run history below.

| Bench | Median | p95 | Runs | Source |
|---|---|---|---|---|
| highlight_full | 2.552 | 2.765 | 9 | 2026-12-21 95f133d |
| highlight_incremental_one_line | 3.015 | 4.338 | 9 | 2026-12-21 95f133d |
| line_index_lookup_x1000 | 3.059 | 3.378 | 9 | 2026-12-21 95f133d |
| bracket_match_nested_200 | 0.003 | 0.004 | 9 | 2026-12-21 95f133d |
| livetemplate_fill_mirror | 0.001 | 0.002 | 9 | 2026-12-21 95f133d |
| fuzzy_rank_10k | 10.214 | 10.684 | 9 | 2026-12-21 95f133d |
| json_format_medium | 0.107 | 0.177 | 9 | 2026-12-21 95f133d |
| line_index_build_10k | 0.185 | 0.185 | 9 | 2026-12-21 95f133d |
| diff_large | 0.523 | 0.549 | 9 | 2026-12-21 95f133d |
| find_in_files_generated | 0.759 | 0.770 | 9 | 2026-12-21 95f133d |
| json_format_large | 4.600 | 4.925 | 9 | 2026-12-21 95f133d |
| studio_open_fixture | 5.926 | 7.141 | 9 | 2026-12-21 95f133d |
| project_index_fixture | 0.075 | 0.076 | 9 | 2026-12-21 95f133d |
| workspace_restore_fixture | 0.002 | 0.003 | 9 | 2026-12-21 95f133d |
| studio_open_stress | 21.886 | 23.345 | 9 | 2026-12-21 95f133d |
| project_index_stress | 13.091 | 13.605 | 9 | 2026-12-21 95f133d |
| large_file_open_10mb | 11.586 | 15.106 | 9 | 2026-12-21 95f133d |
| large_file_full_highlight_10mb | 356.901 | 365.513 | 9 | 2026-12-21 95f133d |
| tab_switch_fixture | 0.006 | 0.014 | 9 | 2026-12-21 95f133d |
| undo_100_edits | 0.006 | 0.007 | 9 | 2026-12-21 95f133d |
| legacy_sync_catalog_plugin_rows_200 | 7923.720 | 8643.165 | 5 | 2026-12-28 working tree |
| discovery_scan_200_entries | 0.233 | 0.257 | 5 | 2026-12-28 working tree |
| filter_catalog_200_entries | 0.003 | 0.005 | 5 | 2026-12-28 working tree |
| discovery_scan_500_entries | 0.480 | 0.571 | 5 | 2026-12-28 working tree |
| filter_catalog_500_entries | 0.013 | 0.017 | 5 | 2026-12-28 working tree |
| discovery_scan_1000_entries | 0.875 | 0.913 | 5 | 2026-12-28 working tree |
| filter_catalog_1000_entries | 0.014 | 0.022 | 5 | 2026-12-28 working tree |
| welcome_plugins_first_frame | 0.708 | 0.862 | 3 | 2026-12-28 working tree |
| welcome_plugins_warm_frame | 0.614 | 0.644 | 3 | 2026-12-28 working tree |
| marketplace_first_frame | 1.142 | 1.220 | 3 | 2026-12-28 working tree |
| plugin_search_200_entries | 0.039 | 0.040 | 3 | 2026-12-28 working tree |
| marketplace_search_filter | 0.032 | 0.034 | 3 | 2026-12-28 working tree |
| startup_cold_to_window (ms) | 432.826 | 432.826 | 1 | 2026-12-28 working tree |
| startup_warm_to_window (ms) | 20.028 | 20.254 | 2 | 2026-12-28 working tree |
| idle_cpu_percent_total_capacity | 0.000 | 0.000 | 3 | 2026-12-28 working tree |
| idle_private_mb | 94.547 | 94.625 | 3 | 2026-12-28 working tree |
| idle_working_set_mb | 82.004 | 82.047 | 3 | 2026-12-28 working tree |
| peak_working_set_mb | 89.234 | 89.305 | 3 | 2026-12-28 working tree |

Re-measured 2026-12-21 at HEAD 95f133d8d9bbc1f56b581ad56f75a9c71ef84056 on a
shared machine (other workers running; CPU load 26% / 100% / 21% at the start of
the three invocations, and the shared build directory was locked by other
workers, forcing recompiles of 5m04 and 7m19 between invocations). HEAD moved
from b434405 to 95f133d while the runs were in flight and another worker edited
src/gui.rs mid-run, so the three invocations did not all measure identical code.
Median is the median of the three invocation medians, p95 likewise; 9 samples
per case. The working tree also carried unrelated uncommitted edits. Treat
deltas against earlier runs with care.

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

Plugin operations measured 2026-12-23 (HEAD f6bee08), median of 3 runs
(milliseconds), same hardware and release profile. Command:
`cargo bench --bench ide -- plugins --runs 3`.

Shared machine - other workers were compiling in the same checkout, so the
numbers are upper bounds:

| Bench | Median | p95 |
|---|---|---|
| plugins_manifest_parse (dart-flutter + python-lsp manifests) | 0.016 | 0.018 |
| plugins_registry_load_dir (Registry::load_dir over two fixture plugins) | 0.524 | 0.994 |
| plugins_run_config_expand_x100 ({device}/{project} expansion, 100x) | 0.030 | 0.030 |
| plugins_route_file_x1000 (1000 routing lookups over the fixture registry) | 0.202 | 0.203 |

`plugins_registry_load_dir` ranged 0.401-0.524 ms across invocations (shared
machine); a direct rerun of `plugins_route_file_x1000` measured 0.372 ms.
These are criterion-style medians from a 3-sample run, not a gate - no
baseline is recorded.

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

## Plugin surface and process measurements (2026-12-28)

Harness: `benchmarks/ide.rs` + `benchmarks/procmetrics.rs` (Win32 process
sampling). Machine: AMD Ryzen 5 5500GT class (AMD64 Family 25 Model 80
Stepping 0), 12 logical CPUs, 15 GB RAM, Windows 11 Pro (`Windows_NT`),
rustc 1.99.1 (58cf8f9c3 2026-10-13), bench/release profile (default release
optimization, no LTO/codegen-unit changes). Project fixture
`fixtures/variants-app`: 10 indexed source files, 4,681 bytes. Catalog: 200
entries. PATH length: 2,484 characters.

Commands:

```powershell
cargo bench --locked --offline --bench ide -- --runs 5 --json
cargo bench --locked --offline --bench ide -- --runs 3 --gui --idle-seconds 60 `
  --export-json tmp/bench_gui.json --export-markdown tmp/bench_gui.md
```

Background plugin discovery change: Welcome -> Plugins and the Marketplace now
paint one immutable snapshot immediately (static placeholder, then the worker
result), use a cached PATH/executable resolver with deduplicated lookups,
cached installed metadata and verification fingerprints, and virtualized card
lists with cached filter results. No synchronous per-catalog `resolve` /
`server_available` runs on the GUI thread.

Measured on the working tree (median / p95 / max in milliseconds unless noted):

| Case | Runs | Median | p95 | Max |
|---|---|---|---|---|
| Welcome -> Plugins first frame (200 entries, background discovery) | 3 | 0.708 | 0.862 | 0.862 |
| Welcome -> Plugins warm frame (cached snapshot/filter) | 3 | 0.614 | 0.644 | 0.644 |
| Marketplace first frame (listing parsed once, background discovery) | 3 | 1.142 | 1.220 | 1.220 |
| Plugin catalog search (200 entries, cached filter) | 3 | 0.039 | 0.040 | 0.040 |
| Marketplace search + filter (per query) | 3 | 0.032 | 0.034 | 0.034 |
| Discovery pass, 200 / 500 / 1000 synthetic entries | 5 | 0.233 / 0.480 / 0.875 | 0.257 / 0.571 / 0.913 | 0.257 / 0.571 / 0.913 |
| Catalog filter, 200 / 500 / 1000 synthetic entries | 5 | 0.003 / 0.013 / 0.014 | 0.005 / 0.017 / 0.022 | 0.005 / 0.017 / 0.022 |
| Editor input (one typed char + highlight refresh, fixture file) | 3 | 0.0002 | 0.0005 | 0.0005 |
| Legacy synchronous `catalog_plugin_rows()` (old GUI-thread work, 200 entries) | 5 | 7923.720 | 8643.165 | 8643.165 |

Release process (`target/release/rust-studio.exe`, rebuilt 2026-12-28 from the
working tree):

| Metric | Runs | Median | p95 | Max | Method |
|---|---|---|---|---|---|
| Cold startup to visible window | 1 | 432.826 ms | 432.826 ms | 432.826 ms | spawn -> visible window + WaitForInputIdle |
| Warm startup to visible window | 2 | 20.028 ms | 20.254 ms | 20.254 ms | same, later launches |
| Idle CPU after 3 s settle, 60 s idle | 3 | 0.000 % | 0.000 % | 0.000 % | tree CPU delta / elapsed / 12 logical CPUs |
| Idle private memory | 3 | 94.547 MB | 94.625 MB | 94.625 MB | GetProcessMemoryInfo private bytes |
| Idle working set | 3 | 82.004 MB | 82.047 MB | 82.047 MB | GetProcessMemoryInfo |
| Peak working set | 3 | 89.234 MB | 89.305 MB | 89.305 MB | GetProcessMemoryInfo |

Process-tree and IDE-only values are reported separately by the harness; for
this empty idle window the process tree contained only the IDE process (no
child tools were running), so tree equals IDE-only. The harness samples the
root process and any descendants and sums each field over live members.

Limitations:

- The earlier first-open baseline binary was not preserved. The removed work is
  still measurable through `Studio::catalog_plugin_rows()` (the synchronous
  per-catalog PATH scan), recorded by the `legacy_sync_catalog_plugin_rows_200`
  bench row: 7,923.720 ms median (p95 8,643.165 ms, 5 runs) versus 0.708 ms
  median first frame with background discovery. That is the synchronous pass
  removed from the GUI thread, not a full old-binary startup measurement.
- The 3-run `--gui` invocation overlapped another cargo build on the shared
  machine, so treat its micro rows as upper bounds; the 5-run default suite
  above was measured before that overlap.
- Android Studio is not installed here, so no comparative ratio is claimed.
- Startup and idle figures are from a warm Windows session with OS file caches
  warm; cold boot / cold disk cache was not tested.

## Large Android-like projects and incremental indexing (2026-12-28)

Harness: `benchmarks/ide.rs` with the new generator
`benchmarks/largefixtures.rs`. Fixtures are deterministic and written under
`target/bench-fixtures/android-<n>` (ignored build output, never tracked).
They mix Kotlin, Java, XML resources, Gradle scripts, C++, Dart, six modules,
nested packages and generated `build/`/`.gradle/` files. Actual file counts:
1,000 / 9,858 / 49,224 / 98,433 for the requested 1k / 10k / 50k / 100k
tiers.

Machine: AMD Ryzen 5 5500GT class, 12 logical CPUs, 15 GB RAM, Windows 11
Pro, rustc 1.99.1 (58cf8f9c3 2026-10-13), bench/release profile. Commit
`85bed21` plus the working-tree changes of 2026-12-28 (other workers had
uncommitted edits in `src/studio.rs` and `src/gui.rs`).

Commands (run from the project root):

```powershell
cargo bench --locked --offline --bench ide -- --generate-fixtures --large-sizes 1000,10000,50000,100000
cargo bench --locked --offline --bench ide -- --large --large-sizes 1000 --runs 3 large_ --export-json docs/perf-results-2026-12-28/bench_large_1000.json
cargo bench --locked --offline --bench ide -- --large --large-sizes 10000 --runs 3 large_ --export-json docs/perf-results-2026-12-28/bench_large_10000.json
cargo bench --locked --offline --bench ide -- --large --large-sizes 50000 --runs 1 large_ --export-json docs/perf-results-2026-12-28/bench_large_50000.json
cargo bench --locked --offline --bench ide -- --large --large-sizes 100000 --runs 1 large_ --export-json docs/perf-results-2026-12-28/bench_large_100000.json
```

Use `--fixture-root target/bench-fixtures/android-<n>` per size when each
fixture must be generated in its own directory. Machine-readable results and
Markdown exports are saved in `docs/perf-results-2026-12-28/`.

Measured results (median in milliseconds, except MB rows; samples per row:
3 for 1k/10k, 1 for 50k/100k; 50k/100k use a single no-warm-up run):

| Case | 1,000 files | 10,000 files | 50,000 files | 100,000 files |
|---|---|---|---|---|
| File snapshot (`filewatch::snapshot`, GUI poll path) | 118.0 | 1,315.0 | 4,659.8 | 8,496.3 |
| Tree scan (`studio::scan_tree`, capped 20k rows) | 40.5 | 100.0 | 58.4 | 49.9 |
| Project open (`Studio::new + load_project`) | 163.5 | 1,547.1 | 3,948.8 | 7,936.7 |
| Symbol index build (`ProjectIndex::build`) | 10.83 | 99.22 | 338.58 | 1,105.32 |
| Symbol search (`query("Screen1")`) | 1.04 | 13.53 | 48.53 | 146.90 |
| Incremental single-file update (`update`) | 0.011 | 0.202 | 4.232 | 15.939 |
| Update versus full rebuild | 985x faster | 491x faster | 80x faster | 69x faster |
| Unchanged incremental resync (metadata walk) | 120.2 | 1,064.5 | 4,365.6 | 8,197.1 |
| Global text search, no-match full scan | 352.8 | 3,876.6 | 13,874.1 | 27,520.2 |
| Close project + reopen in GUI model | 180.1 | 1,321.4 | 4,332.2 | 8,094.1 |
| Private memory after loading sources + index | 23.3 MB | 59.6 MB | 202.7 MB | 376.8 MB |
| Working set after loading sources + index | 29.6 MB | 44.4 MB | 195.8 MB | 354.4 MB |

What changed in `src/project_index.rs`:

- `ProjectIndex::update`/`remove` now find the contiguous path range with a
  binary search and splice/drain only that file's entries. Before, every edit
  ran `retain` over all entries and re-sorted the whole project. The old
  update cost was not measured as a separate baseline, so no old/new speedup
  ratio is claimed; the table compares the new update with a measured fresh
  full build at the same scale.
- `ProjectIndex::query` uses case-insensitive ASCII matching without
  per-entry lowercase allocations and falls back to Unicode lowercase for
  non-ASCII text; ranking and ordering are unchanged.
- New `IncrementalIndex` keeps a per-file fingerprint (length + modification
  time), reads and rescans only created/modified files, removes deleted files,
  reports counts, accepts a cancellation callback that stops a stale pass
  early, and saves/loads its entries and fingerprints as JSON.
- Unit tests (12 pass in `cargo test --lib project_index`) check incremental
  results against a fresh full build after create/update/delete/rename,
  external edits, save/reload, and cancellation, plus Unicode query behavior.

Measured bottlenecks exposed by these tiers:

- `Studio::poll` calls the uncapped `filewatch::snapshot` on the GUI thread
  every 2 s; at 100k files that is an 8.5 s stall each time. `Studio::load_project`
  pays it on open, which dominates the open and close/reopen rows. Moving this
  walk to a bounded background worker is requested in
  `.coding-progress/performance-integration-request.md` (shared `src/studio.rs`).
- `scan_tree` is capped at 20,000 nodes, so its time flattens and the Studio
  tree cannot represent projects past that cap. Indexing needs its own
  uncapped walk (in the same integration request).
- Global text search is single-threaded and disk-bound: 27.5 s for a no-match
  scan of 100k files.
- Symbol search scans all entries per query (146.9 ms at 100k); an inverted
  name index is the next step if interactive search on 100k files must stay
  under the 50 ms target.
- `large_private_after_close_mb_*` rows in the raw JSON are not a clean
  close-retention measurement: the harness still held its source copies and
  index until after that sample. Code inspection found `Studio::close_project`
  leaves `search_index`/`symbol_index` allocated; the fix is in the shared-file
  integration request and is not marked verified.

Limitations:

- 1k and 10k samples ran while `cargo test --lib` was compiling on the same
  shared machine; treat those medians as upper bounds. For context, the same
  1k tier during that overlap measured `large_file_full_highlight_10mb` at
  491 ms, while the 100k run alone measured 327 ms. 50k/100k ran without a
  competing cargo build.
- 50k/100k have one sample each (no warm-up), so p95/max equal the single
  sample in the raw JSON.
- Fixture file counts are slightly below the named scale because module-level
  Gradle files collide on the same path in the generator.
- Large-project numbers are headless library and process memory samples, not
  desktop frame times. Real-window frame/input latency on large projects was
  not measured here; Android Studio comparison remains the separate
  `docs/performance-comparison-2026-12-28.md` report (single runs, small
  fixture).

## 2026-12-31 performance checks (release binaries, 2026-12-30 build)

Harness: `docs/performance-audit-current/measure_perf.py` (Win32 process
sampling, stdlib only). Full report and raw data:
`docs/performance-audit-current/REPORT.md`, `results.json`, `measurements.csv`.
Machine: Windows 11 10.0.26300, 12 logical CPUs (AMD Ryzen 5 5500GT class),
15.3 GB RAM, rustc 1.99.1. Binaries: `target/release/rust-studio.exe`
(28,709,376 B, 2026-12-30 21:30:56, sha256_16 `43c82f82557f0cb2`),
`target/release/rstudio.exe` (10,249,728 B, 2026-12-30 22:58:14, sha256_16
`1d735f0f9943936d`). Both predate in-flight edits made 2026-12-31 18:35-18:52 by
the plugin agent; the plugin agent was also compiling in the shared target
directory during parts of the run, so timings are upper bounds. No cargo
command used the shared target directory.

| Case | Runs | Median | Samples |
|---|---:|---:|---|
| GUI first visible window, cold | 3 | 21.7 ms | 42.8 / 21.6 / 21.7 |
| GUI first visible window, warm | 3 | 44.1 ms | 44.3 / 42.9 / 44.1 |
| GUI first visible window, with `fixtures/variants-app` arg | 1 | 66.1 ms | 66.1 |
| GUI idle private memory, cold | 3 | 98.99 MB | 91.68 / 98.99 / 99.01 |
| GUI idle working set, cold | 3 | 86.62 MB | 110.16 / 86.56 / 86.62 |
| GUI idle CPU after 2 s settle (8 s sample) | 3 | 0.000 % of total capacity | 0.066 / 0.000 / 0.000 |
| Process tree | 7 (all runs) | 1 process | no children |
| CLI `--help` | 3 | 16.6 ms | 17.5 / 16.6 / 14.9 |
| CLI `inspect --project fixtures/variants-app --json` | 3 | 30.9 ms | 30.9 / 38.7 / 28.6 |
| CLI `open --project fixtures/variants-app --json` | 3 | 3,507.6 ms | 3,507.6 / 3,583.3 / 3,356.7 (real Gradle wrapper; compile load) |
| MCP process start | 1 | 8.6 ms | - |
| MCP `initialize` / `tools/list` | 1 / 1 | 6.5 ms / 6.8 ms | 87 tools |
| MCP `shutdown` | 1 | 2.1 ms | exit 0, no leftover process |
| MCP tool calls (16 fast tools) | 3 each | 0.2-9.8 ms | see report table |
| MCP `emulator_list` | 3 | 141.9 ms | 167.4 / 141.9 / 131.0 |
| MCP `device_list` | 3 | 237.6 ms | 583.4 / 237.6 / 232.5 |
| MCP `plugin_catalog` | 3 | **4,656.2 ms** | 4,656.2 / 4,882.1 / 3,906.0 |
| MCP background job start / status / ping / cancel / final | 1 | 9.9 / 0.2 / 0.1 / 0.2 / 0.3 ms | stub 19 s Gradle task; final `cancelled` with `done: true` |

Measured bottleneck exposed today: MCP `plugin_catalog` (about 200 entries)
takes 3.9-4.9 s per call, versus 1.4 ms for `list_plugins`. It is not fixed in
this pass because the plugin catalog and MCP plugin tool files were being
edited concurrently by the plugin agent. The GUI-thread version of catalog
resolution was already removed earlier (`legacy_sync_catalog_plugin_rows_200`
7,923.7 ms -> 0.708 ms first frame).

Not rerun today (prior dated evidence stays in the sections above): large
1k/10k/50k/100k project tiers, micro-benchmark suite, Android Studio
comparison, native LSP memory, REMU. The large-tier numbers predate the
2026-12-28 phase-2 `studio.rs` integration (background project watch,
`IncrementalIndex`, close cleanup, full project walk), so post-integration
large-project open/reopen and idle memory are still unmeasured.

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

