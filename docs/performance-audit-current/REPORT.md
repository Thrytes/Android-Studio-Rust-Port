# Rust Studio — Performance Audit Report (2026-12-31)

Team report. Every number below is measured or cited from a dated evidence file;
anything not measured today is marked **not rerun today** and is not presented
as a fresh result. Raw data: `docs/performance-audit-current/results.json`,
`measurements.csv`, harness `measure_perf.py`.

## 1. Executive summary

- **Startup is fast.** Release GUI first visible window: **21.7 ms median**
  (3 cold runs: 42.8 / 21.6 / 21.7 ms), **44.1 ms median** across 3 warm runs,
  **66.1 ms** with the fixture project passed on the command line.
- **Empty IDE memory is small and flat.** Idle private memory **98.99 MB median**
  (3 cold runs), working set **86.62–110.16 MB**, single process, no child
  processes. Idle CPU after 2 s settle: **0.000 %** of total capacity in 5 of 7
  runs (one cold run measured 0.066 % while another agent compiled on the same
  machine).
- **MCP server is fast and cleans up.** Start 8.6 ms, `initialize` 6.5 ms,
  `tools/list` 6.8 ms (87 tools), `shutdown` 2.1 ms with exit code 0 and no
  leftover process. Representative tool calls are 0.2–9.8 ms median, with two
  exceptions below.
- **New bottleneck measured today:** MCP `plugin_catalog` takes
  **3.9–4.9 s per call** (median 4,656.2 ms, n=3). It is the largest latency in
  the MCP surface. Not fixed here because the plugin catalog and MCP plugin
  tool files are being edited concurrently by the plugin agent.
- **Device tools are slower today than the prior audit** (`device_list`
  237.6 ms median vs 40.5 ms on 2026-12-29; `emulator_list` 141.9 ms vs
  96.9 ms). The machine was compiling during the measurement and the adb
  daemon was restarted at the start of the run; treat as upper bounds.
- **Large-project tiers, incremental indexing and the Android Studio comparison
  were not rerun today** (another agent was building in the shared checkout and
  RAM was tight). The dated evidence in `BENCHMARKS.md`,
  `docs/perf-results-2026-12-28/`, `docs/performance-comparison-2026-12-28.md`
  and `docs/performance-audit-2026-12-29/REPORT.md` is cited in sections 5–7.

## 2. Build, binaries, hardware

| Item | Value |
|---|---|
| Git HEAD | `75cd610` (working tree dirty: 198 paths; shared checkout) |
| Newest source at measure time | `src/pluginmanifest.rs` 2026-12-31 18:44, `src/pluginsdk.rs` and `src/mcp/tools_plugin.rs` 18:38, `src/gui.rs` 18:38 (plugin agent, in flight) |
| GUI binary | `target/release/rust-studio.exe`, 28,709,376 B, built 2026-12-30 21:30:56, sha256_16 `43c82f82557f0cb2` |
| CLI/MCP binary | `target/release/rstudio.exe`, 10,249,728 B, built 2026-12-30 22:58:14, sha256_16 `1d735f0f9943936d` |
| REMU binary | `remu/target/release/remu.exe`, 2,201,600 B, built 2026-12-30 22:55:00, sha256_16 `8546898d8b4afc57` |
| Android Studio | `D:\MISC INSTALLS\Android Studio\bin\studio64.exe`, 2026-11-20 (not started today) |
| OS | Windows 11, version 10.0.26300 |
| CPU / RAM | AMD Ryzen 5 5500GT class, 12 logical CPUs, 15.3 GB RAM (93 % memory load at start, compiling) |
| Rust | rustc 1.99.1 (58cf8f9c3 2026-10-13) |
| Disk | D: 233 GB, 60 GB free |
| Devices | `adb devices`: none attached; AVD `Pixel_API` present (not started) |

**Binary/source mismatch:** both release binaries were built on 2026-12-30,
before today's in-flight plugin-agent edits (source files newer than 18:35).
The GUI numbers therefore describe the 2026-12-30 release build; the plugin
files edited today are not in those two binaries. `rstudio.exe` was rebuilt at
22:58 after the 22:55 plugin work; `rust-studio.exe` at 21:30.

**Concurrency note:** the plugin agent ran `cargo test --locked --lib plugin`
in the shared `target/` during parts of this audit and edited `src/gui.rs`,
`src/studio.rs` and plugin files between 18:35 and 19:00. To avoid disturbing
it, no cargo command was run in the shared target directory; the audit only
launched the existing release binaries and used a separate target directory
for one build (`target/qa-target`), which compiled the 18:55 source snapshot
in 5m24s (test profile). See `.coding-progress/RELEASE-QA-HANDOFF.md`.

## 3. Method

`docs/performance-audit-current/measure_perf.py` (Python stdlib only):

- **Win32 sampling** via `GetProcessMemoryInfo` and `GetProcessTimes` on the
  process and all descendants (1 process for every GUI run).
- **First visible window:** `EnumWindows` poll every 20 ms from spawn until a
  visible window exists for the PID.
- **Idle sample:** wait 2 s, then sample every 0.5 s for 8 s; CPU % =
  process-tree CPU delta / elapsed / 12 logical CPUs.
- **MCP:** real `rstudio mcp` stdio server driven over newline JSON-RPC with a
  small project in `%TEMP%`; each tool call sampled 3 times; background job test
  uses a stub `gradlew.bat` that sleeps ~19 s.
- **CLI:** `--help`, `inspect --json`, `open --json` on `fixtures/variants-app`,
  3 samples each.
- Output written through temp files, not pipes, because `open --json` starts a
  Gradle daemon that can inherit a stdout pipe handle and keep it open.

Desktop frame/input latency (click/type/paint), large-project GUI frame times on
50k/100k files, and Android Studio were **not measured today**; values in
sections 5–7 are prior dated evidence.

## 4. Fresh measurements (2026-12-31)

### 4.1 GUI startup and idle footprint (release `rust-studio.exe`)

| Run | Window visible (ms) | Idle private (MB) | Idle working set (MB) | Peak working set (MB) | Idle CPU (% total) | Processes |
|---|---:|---:|---:|---:|---:|---:|
| cold 1 | 42.8 | 91.68 | 110.16 | 110.16 | 0.066 | 1 |
| cold 2 | 21.6 | 98.99 | 86.56 | 86.56 | 0.000 | 1 |
| cold 3 | 21.7 | 99.01 | 86.62 | 86.62 | 0.000 | 1 |
| warm 1 | 44.3 | 98.97 | 98.46 | 98.46 | 0.000 | 1 |
| warm 2 | 42.9 | 98.89 | 86.55 | 86.55 | 0.000 | 1 |
| warm 3 | 44.1 | 99.00 | 97.79 | 97.79 | 0.000 | 1 |
| with `fixtures/variants-app` arg | 66.1 | 100.34 | 102.36 | 102.36 | 0.000 | 1 |
| **Cold median (n=3)** | **21.7** | **98.99** | **86.62** | **86.62** | **0.000** | 1 |
| **Warm median (n=3)** | **44.1** | **98.97** | **97.79** | **97.79** | **0.000** | 1 |

All runs exited after the audit closed them (`exited=True`). No child process
was ever present in the tree, so IDE-only and process-tree values are equal.

### 4.2 CLI (`rstudio.exe`, fixture `fixtures/variants-app`)

| Command | Samples (ms) | Median (ms) | Exit |
|---|---|---:|---|
| `--help` | 17.5 / 16.6 / 14.9 | 16.6 | 0 / 0 / 0 |
| `inspect --project ... --json` | 30.9 / 38.7 / 28.6 | 30.9 | 0 / 0 / 0 |
| `open --project ... --json` | 3507.6 / 3583.3 / 3356.7 | 3507.6 | 0 / 0 / 0 |

`open --json` runs the real Gradle wrapper and returned the variant/dependency
model (`agp 9.3.1`). The prior audit (2026-12-29, quiet machine) measured 2.056 s
for the same command; today's 3.5 s ran while two cargo builds were active and
a Gradle daemon was warm. `open` on `fixtures/demo-app` exceeded a 30 s timeout
during the same compile window and was retried separately (see the release QA
report; a 150 s retry result is recorded there).

### 4.3 MCP server (`rstudio.exe mcp`)

Process-level: startup **8.6 ms**, `initialize` **6.5 ms**, `tools/list`
**6.8 ms** (87 tools), memory at end of session **~1–2 MB private**, shutdown
**2.1 ms** with exit code **0**, no descendant process after shutdown, empty
stderr.

| Tool call | Samples (ms) | Median (ms) | OK |
|---|---|---:|---:|
| `workspace_open` | 12.5 / 0.8 / 0.9 | 0.9 | 3/3 |
| `workspace_status` | 0.6 / 0.6 / 0.6 | 0.6 | 3/3 |
| `read_source` | 13.1 / 0.9 / 1.4 | 1.4 | 3/3 |
| `document_symbols` | 2.3 / 1.0 / 0.8 | 1.0 | 3/3 |
| `find_symbol` | 29.7 / 1.3 / 3.1 | 3.1 | 3/3 |
| `workspace_symbols` | 1.3 / 1.3 / 1.2 | 1.3 | 3/3 |
| `find_in_files` | 24.6 / 3.9 / 2.5 | 3.9 | 3/3 |
| `search_files` | 2.3 / 0.3 / 0.2 | 0.3 | 3/3 |
| `get_diagnostics` | 23.9 / 8.5 / 9.8 | 9.8 | 3/3 |
| `format_document` (JSON) | 3.3 / 10.5 / 1.5 | 3.3 | 3/3 |
| `editor_open_document` | 3.2 / 0.7 / 1.9 | 1.9 | 3/3 |
| `job_list` | 0.3 / 0.2 / 0.2 | 0.2 | 3/3 |
| `list_plugins` | 8.3 / 1.4 / 1.1 | 1.4 | 3/3 |
| `get_capabilities` | 2.4 / 2.4 / 3.2 | 2.4 | 3/3 |
| `device_list` | 583.4 / 237.6 / 232.5 | 237.6 | 3/3 |
| `emulator_list` | 167.4 / 141.9 / 131.0 | 141.9 | 3/3 |
| **`plugin_catalog`** | **4656.2 / 4882.1 / 3906.0** | **4656.2** | 3/3 |

Background job responsiveness (stub 19 s Gradle task): start **9.9 ms**,
`job_get_status` during job **0.2 ms**, `ping` during job **0.1 ms**,
`job_cancel` **0.2 ms**, final state **`cancelled` with `done: true`** in
**0.3 ms**.

## 5. Prior measured evidence (not rerun today)

These are the latest recorded measurements for areas that were not rerun today.
Files are committed/dirty in this checkout.

### 5.1 Large Android-like projects (2026-12-28, pre-phase-2 integration)

Source: `BENCHMARKS.md`, `docs/perf-results-2026-12-28/`. Fixtures 1,000 /
9,858 / 49,224 / 98,433 files; median ms except MB; 3 runs for 1k/10k (upper
bounds, overlapped a cargo build), 1 run for 50k/100k.

| Case | 1k | 10k | 50k | 100k |
|---|---:|---:|---:|---:|
| File snapshot (`filewatch::snapshot`, GUI poll path) | 118.0 | 1,315.0 | 4,659.8 | 8,496.3 |
| Project open (`Studio::new + load_project`) | 163.5 | 1,547.1 | 3,948.8 | 7,936.7 |
| Symbol index build (`ProjectIndex::build`) | 10.83 | 99.22 | 338.58 | 1,105.32 |
| Symbol search (`query("Screen1")`) | 1.04 | 13.53 | 48.53 | 146.90 |
| Incremental single-file update | 0.011 | 0.202 | 4.232 | 15.939 |
| Full rebuild ÷ incremental update | 985× | 491× | 80× | 69× |
| Unchanged incremental resync (metadata walk) | 120.2 | 1,064.5 | 4,365.6 | 8,197.1 |
| Global text search, no-match full scan | 352.8 | 3,876.6 | 13,874.1 | 27,520.2 |
| Close + reopen in GUI model | 180.1 | 1,321.4 | 4,332.2 | 8,094.1 |
| Private memory after load | 23.3 MB | 59.6 MB | 202.7 MB | 376.8 MB |

**Status of the integration fixes (code confirmed present today):** the
2026-12-28 phase-2 integration report marks these done and the code is in
`src/studio.rs` today: background project-watch worker (`project_watch_rx`
consumed at `src/studio.rs:10522`, `snapshot_cancellable`), background
`IncrementalIndex` pass, `close_project` clearing `search_index` and
`symbol_index` (`src/studio.rs:11805–11830`), full project walk
(`walk_indexable_files` at `src/studio.rs:14446`, beyond the 20k node tree cap).
**The large tiers above were measured before those fixes** and were **not
rerun today**; the post-integration open/reopen and idle memory numbers are
still unmeasured.

### 5.2 Plugin and micro-benchmarks (2026-12-21 / 2026-12-28)

Source: `BENCHMARKS.md` (release profile, AMD Ryzen 5 5500GT class, rustc 1.99.1).

| Case | Median | Notes |
|---|---:|---|
| `legacy_sync_catalog_plugin_rows_200` (removed GUI-thread work) | 7,923.720 ms | old synchronous PATH scan for 200 entries |
| Welcome → Plugins first frame (background discovery) | 0.708 ms | n=3 |
| Marketplace first frame | 1.142 ms | n=3 |
| Catalog search / marketplace filter (200 entries) | 0.039 / 0.032 ms | n=3 |
| Editor input (one typed char + highlight refresh) | 0.0002 ms | n=3 |
| `highlight_full` (2000 lines) | 2.552 ms | 2026-12-21, n=9 |
| `highlight_incremental_one_line` | 3.015 ms | 2026-12-21, n=9 |
| `find_in_files_generated` (50 files, 5k lines) | 0.759 ms | 2026-12-21, n=9 |
| `fuzzy_rank_10k` | 10.214 ms | 2026-12-21, n=9 |
| `large_file_open_10mb` | 11.586 ms | target < 500 ms |
| `large_file_full_highlight_10mb` | 356.901 ms | separate cost, not the open target |
| `tab_switch_fixture` | 0.006 ms | target < 20 ms |
| `undo_100_edits` (whole run) | 0.006 ms | per undo 0.00006 ms |

### 5.3 Android Studio comparison (2026-12-28 settled; 2026-12-29 startup)

**Not rerun today.** Same machine and project (`fixtures/variants-app`) from
`docs/performance-comparison-2026-12-28.md` (3 runs each, warm) and
`docs/performance-audit-2026-12-29/REPORT.md` (1 fresh run).

| Metric | Rust Studio | Android Studio | Sample basis |
|---|---:|---:|---|
| Main window visible | 0.699 s median | 5.695 s median | 3-run settled, 2026-12-28 |
| Settle to quiet CPU | 11.106 s (includes 8 s quiet floor) | 41.760 s median | 3-run settled |
| Idle private memory | 89.3 MB | 2,085.5 MB (includes Gradle daemon; 1,502 MB IDE only) | 3-run settled |
| Idle working set | 96.4 MB | 2,410.0 MB | 3-run settled |
| Peak working set | 103.8 MB | 2,482.6 MB | 3-run settled |
| Idle CPU (% total capacity) | 0.000 % | ~0.508 % (spikes 3–5 %) | 30 s sample |
| Startup CPU consumed | 0.562 s | 123.8 s | per launch |
| Process tree | 1 process | 4 processes (studio64, fsnotifier, conhost, Gradle daemon) | 3-run settled |
| Single fresh run (indexing) | 51.9 ms window, 98.97 MB private, 91.57 MB WS (3 runs) | 9,155.4 ms window, 1,394 MB private, 1,687 MB WS tree | 1 run, not settled |
| Headless `rstudio sync` / `open --json` | 1.756–1.871 s / 2.056 s | warm Gradle sync 15.788–18.756 s (one 8.829 s) | prior |
| Active-editing memory (1 run each) | 92.4 MB private / 108.9 MB WS | 1,616.9 MB private / 1,983.8 MB WS (`studio64.exe` only, includes analysis) | prior |
| Warm Gradle build `:mobile:assembleFreeDebug --offline` | wall median 1.904 s (daemon 0.654 s) | 0.904–2.939 s IDE-reported (2 runs) | prior |
| Type 80 chars in `MainActivity.java` | n/a (headless typing 0.0002 ms/char) | 115 ms total, UI response max 11.3 ms | prior, 1 run |

Limits stated in those reports still apply: small fixture (4 source files),
warm OS caches, Android Studio's process tree includes its Gradle daemon,
single-run active-editing numbers, and no settled re-measurement today.
**Do not claim a 3–4× overall advantage without fresh equivalent runs** — the
settled 2026-12-28 data shows much larger gaps for memory and startup, while
Gradle build wall time is similar because both drive the same Gradle task.

### 5.4 Native language plugins and REMU (prior dated evidence)

- Native LSP `initialize` (2026-12-29, one run each): Kotlin **39.1 ms**,
  Java **36.0 ms**, C++ **51.8 ms**, `rstudio-files` release **80.7 ms**
  (debug 235.6 ms). The 74 generated manifests share one bundle; its current
  `dist/rstudio-lang-lsp.exe` is 2,167,296 B, sha256 `7dd50ecf99500e3a…`
  (2026-12-30 21:06), newer than the hash quoted in `docs/mcp.md` (2,140,160 B,
  `ef15f5b09132bff5…`). Check the embedded manifest checksum before release
  (the `native_languages` test passed on 2026-12-30 binaries).
- Established server comparison (kotlin-language-server, jdtls, clangd, JSON/YAML
  servers) was not possible: none installed or on PATH. Native servers are
  lexical/structural, not compiler-semantic.
- Native plugin idle/active memory per server was not measured.
- REMU Cuttlefish (2026-12-30, 3 runs, `remu/CUTTLEFISH-SETUP-REPORT.md`): boot
  to `sys.boot_completed=1` median **32.651 s**, APK install 0.358 s, app launch
  3,138 ms, graceful shutdown 0.452 s, idle CPU 13.475 % of one core, idle
  private commit 2,095.25 MiB. Current `remu.exe` (built 22:55, 2,201,600 B) is
  newer than the binary in that report (2,110,976 B); **not rerun today**.
- Official emulator `Pixel_API` comparison: **unavailable** (2026-12-29 ADB
  `unauthorized`; no device attached today).

## 6. Confirmed bottlenecks fixed (with evidence)

| Bottleneck | Evidence | Fix |
|---|---|---|
| GUI-thread synchronous plugin catalog resolution: 200 entries = **7,923.7 ms** median | `BENCHMARKS.md` 2026-12-28 (`legacy_sync_catalog_plugin_rows_200`) vs background first frame **0.708 ms** (≈11,000× faster for first paint) | Background plugin discovery, cached PATH/executable resolver, cached metadata, virtualized cards |
| Symbol index rebuild on every edit (`retain` + full sort over all entries) | `ProjectIndex::update` now binary-searches the path range and splices; update 0.011–15.9 ms vs fresh full build 10.8–1,105 ms at 1k–100k (**69×–985× faster**), identical results in 12 unit tests | `src/project_index.rs` |
| `ProjectIndex::query` per-entry lowercase allocations | Removed; ASCII fast path with Unicode fallback, ranking unchanged | `src/project_index.rs` |
| GUI-thread `filewatch::snapshot` every 2 s (4.7 s at 50k, 8.5 s at 100k) | Integration phase 2 item 1 marked DONE; worker code confirmed at `src/studio.rs:10522` | `filewatch::snapshot_cancellable` + background worker + generation checks |
| Project close retained `search_index` / `symbol_index` | Phase 2 item 3 marked DONE; clearing code confirmed at `src/studio.rs:11805–11830` | `Studio::close_project` |
| Indexing capped at 20k tree nodes / 5k symbols | Phase 2 item 5 DONE; `walk_indexable_files` confirmed at `src/studio.rs:14446`, test `search_index_covers_eligible_files_beyond_the_tree_cap` (20,050 files) | `src/studio.rs` |

The last four items still lack a **fresh** 10k/50k/100k measurement on the
integrated build; treat their performance effect as expected from code and
unit tests, not as a re-measured number.

## 7. Remaining bottlenecks (ranked by measured impact)

1. **MCP `plugin_catalog`: 3.9–4.9 s per call** (measured today, n=3). This is
   the slowest MCP operation measured. Likely the per-entry readiness/availability
   resolution for the ~200-entry catalog on every call (same class of work the
   GUI moved to a cached background snapshot). Not fixed: `src/mcp/tools_plugin.rs`,
   `src/plugincatalog*.rs` and `src/pluginregistry.rs` are actively edited by
   the plugin agent. Proposed: cache readiness per catalog version, or return
   the static catalog immediately and resolve readiness in a follow-up call.
2. **Incremental resync still walks all file metadata each pass** (prior:
   8.2 s at 100k files). Needs a directory watcher or background metadata walker.
3. **Global Find in Files is single-threaded and disk-bound** (prior: 27.5 s
   no-match scan at 100k). Needs a bounded worker pool + cancellation and a
   text cache.
4. **Symbol search scans all entries** (prior: 146.9 ms at 100k; target <50 ms).
   Needs an inverted name index.
5. **MCP `device_list` 237.6 ms / `emulator_list` 141.9 ms** (today, under
   compile load; prior 40.5 / 96.9 ms). Cache SDK/adb/AVD discovery where safe.
6. **Post-integration large-project open/reopen and close memory not measured**
   on the integrated `studio.rs`; rerun the 10k/50k/100k tiers.
7. **Real-window frame/input latency on large projects** is still unmeasured;
   only headless library and process memory numbers exist.
8. **Android Studio same-day comparison** not rerun; prior settled numbers are
   from 2026-12-28.
9. **Native language-server idle/active memory** per plugin and **REMU with the
   current binary** not measured today.

## 8. Graphs (measured values only)

### GUI first visible window (ms; cold n=3, warm n=3, project n=1)

```mermaid
xychart-beta
  title "GUI first visible window (median ms)"
  x-axis ["cold (n=3)", "warm (n=3)", "with project (n=1)"]
  y-axis "ms" 0 --> 70
  bar [21.7, 44.1, 66.1]
```

### Idle memory (MB; cold n=3 median)

```mermaid
xychart-beta
  title "Idle memory (MB, cold median n=3)"
  x-axis ["private", "working set", "peak working set"]
  y-axis "MB" 0 --> 120
  bar [98.99, 86.62, 86.62]
```

### MCP tool latency (median ms, n=3, log-like scale not available in chart; slowest shown separately)

```mermaid
xychart-beta
  title "MCP tool latency (median ms, n=3)"
  x-axis ["search_files","job_list","status","document_symbols","list_plugins","read_source","workspace_symbols","editor_open","get_capabilities","find_symbol","format_document","find_in_files","get_diagnostics","emulator_list","device_list","plugin_catalog"]
  y-axis "ms" 0 --> 5000
  bar [0.3,0.2,0.6,1.0,1.4,1.4,1.3,1.9,2.4,3.1,3.3,3.9,9.8,141.9,237.6,4656.2]
```

### Large Android-like project (prior 2026-12-28; median ms, n=3 for 1k/10k, n=1 for 50k/100k)

```mermaid
xychart-beta
  title "Project open and incremental update (ms, prior)"
  x-axis ["open 1k","open 10k","open 50k","open 100k","update 1k","update 10k","update 50k","update 100k"]
  y-axis "ms" 0 --> 8000
  bar [163.5,1547.1,3948.8,7936.7,0.011,0.202,4.232,15.939]
```

### Rust Studio vs Android Studio (prior settled 2026-12-28, n=3 each)

```mermaid
xychart-beta
  title "Idle private memory (MB, n=3)"
  x-axis ["Rust Studio","Android Studio (with daemon)","Android Studio (IDE only)"]
  y-axis "MB" 0 --> 2200
  bar [89.3, 2085.5, 1502.1]
```

```mermaid
xychart-beta
  title "Main window visible (s, n=3)"
  x-axis ["Rust Studio","Android Studio"]
  y-axis "s" 0 --> 6
  bar [0.699, 5.695]
```

### REMU Cuttlefish boot and app lifecycle (prior 2026-12-30, n=3 median, s)

```mermaid
xychart-beta
  title "REMU Cuttlefish lifecycle (median s, n=3)"
  x-axis ["cold boot","APK install","shutdown"]
  y-axis "s" 0 --> 33
  bar [32.651, 0.358, 0.452]
```

## 9. Reproduction commands

```powershell
cd "D:\PROJECTS\ANDROID STUDIO RUST PORT"
# Fresh audit run (uses the release binaries; no cargo, no target lock):
python docs\performance-audit-current\measure_perf.py all

# Prior large-project tiers (writes JSON/Markdown under docs/perf-results):
cargo bench --locked --offline --bench ide -- --generate-fixtures --large-sizes 1000,10000,50000,100000
cargo bench --locked --offline --bench ide -- --large --large-sizes 1000 --runs 3 large_

# Micro benchmarks:
cargo bench --bench ide -- --runs 5
```

## 10. Files changed by this audit

Added:
- `docs/performance-audit-current/REPORT.md` (this report)
- `docs/performance-audit-current/measure_perf.py` (harness)
- `docs/performance-audit-current/results.json`, `measurements.csv`, `cli_mcp_run.log`, `gui_run.log` (raw)

Updated:
- `BENCHMARKS.md` (2026-12-31 section added; prior rows unchanged)

Shared files owned by other agents (`src/studio.rs`, `src/gui.rs`, `src/lib.rs`,
`src/main.rs`, `Cargo.toml`, plugin files, `remu/`, `native-toolchains/`) were
**not edited** by this audit. No commit or push was made.
