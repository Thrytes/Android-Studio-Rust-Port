# Rust Studio performance audit - 2026-12-29

## Executive summary

- **Build:** commit `75cd610` plus uncommitted working tree. Current source newest mtime: `src/mcp/tools_plugin.rs` at 21:26:28. Raw results: `results.json`, `measurements.csv` in this folder.
- **Binaries measured:** `target/release/rust-studio.exe` (26,644,480 bytes, 21:23:04, sha256 `6e1306f56b687a58...`), `target/release/rstudio.exe` (6,561,792 bytes, 21:38:33, `b730c893b6ce47fb...`), `remu/target/release/remu.exe` (2,110,976 bytes, 21:06:48, `3b5cff5fb196f1da...`). Android Studio: `D:\MISC INSTALLS\Android Studio\bin\studio64.exe`, 2026-11-20.
- **Timestamp match:** `rstudio.exe` (headless/MCP) is newer than the newest source file. `rust-studio.exe` (GUI) and `remu.exe` are older than the newest source by 3 minutes and 20 minutes. The 21:26 source change is in MCP, not GUI. Small mismatch remains; rerun after a final release build.
- **Hardware/OS:** Windows 11 (10.0.26300), AMD64 Family 25 Model 80, 12 logical CPUs, 15.3 GB RAM. Memory load at audit start 70%.
- **Android Studio:** installed and measured once. No established language servers (`kotlin-language-server`, `jdtls`, `clangd`, Gradle CLI, JSON/YAML language servers) are installed or on PATH, so full plugin vs established-server comparison is incomplete.

### Major findings (measured today unless marked prior)

1. **GUI startup is fast to first visible window:** median **51.9 ms** (3 cold runs, 4th run with project 51.2 ms). This is first visible window, not "first usable editor".
2. **GUI idle footprint is small:** median **98.97 MB private**, **91.57 MB working set** (3 cold runs). Single process, no children, idle CPU **0.0% of total capacity** (6 s samples).
3. **MCP is fast and clean:** process start to initialized response **5.9 ms**; `initialize` **3.4 ms**; `tools/list` **4.4 ms** returns **87 tools**. Shutdown **1.5 ms**, exit 0, no child process left. Private memory **1.03 MB**, working set **6.18 MB**. Stub background Gradle job: start **9.5 ms**, status during job **0.2 ms**, ping during job **0.1 ms**, cancel **0.1 ms**, final state `cancelled` after **0.3 ms**.
4. **Native LSP initialize is quick:** Kotlin **39.1 ms**, Java **36.0 ms**, C++ **51.8 ms**, file bundle release **80.7 ms** (debug **235.6 ms**).
5. **Android Studio quick run is much heavier but not settled:** main window **9,155.4 ms**, tree private **1,396.0 MB**, working set **1,686.8 MB**, CPU **39.78% of total capacity** (477% of one core) during the 8 s sample while still indexing. This is one fresh run and is not a fair idle comparison.
6. **Emulator readiness failed on this host in this audit:** the official Android 17 emulator (`Pixel_API`, build `CE2A.260420.051.A2`) booted to `emulator-5554` but ADB reported `unauthorized`; discovery, boot-complete, install, launch and logcat timings are unavailable. REMU `start --headless --timeout 45` booted the Cuttlefish guest (virtio-GPU active at 720x1600) but exited `timeout after 45003 ms` with code 1 before reporting boot completion.

### Release blockers

- **Official emulator unusable over ADB:** device status is `unauthorized`; this blocks device install/launch/logcat verification. Needs ADB key reset or AVD data wipe.
- **REMU Cuttlefish boot exceeds the 45 s headless timeout on this run** (exit 1). Prior signed-off benchmark reached cold boot in **44.594 s** median on accelerated 2-vCPU (3 runs). The default timeout is too tight for reproducible verification.
- **Not verified:** full Android Studio settled comparison, established language-server comparison, GUI interaction latency, real Gradle/device/debugging workflows.

### Confidence and limits

- GUI: 3 cold runs, median reported; 5–6 s idle window. Usable-editor time and typing latency were not measured.
- MCP: 1 process, each tool call sampled 3 times, median reported; small samples, no p95 claim.
- Android Studio: **1 sample**, not settled; use prior 2026-12-28 3-run settled results only as clearly labelled reference.
- Emulator: today's fresh runs are partial; resource numbers for the emulator graph come from the signed-off `remu/COMPETITIVE_EMULATOR_BENCHMARK.md` (3 runs per configuration, same host family).
- The first audit attempt (`results_first_attempt_invalid.json`) had null process memory because the Win32 structure was malformed; it is not used.

## Feature and test status

Commands were run from the project root unless a directory is shown. "Not run" is not a pass.

| Area | Evidence today | Status |
|---|---|---|
| Core IDE / editor / indexing | Not rerun in this 30-min window; existing `BENCHMARKS.md` (2026-12-21, 9 samples) and `docs/perf-results-2026-12-28` remain prior evidence | Not run today |
| Plugin install and routing | `target/debug/deps/plugins-aee2990cb24f2579.exe --test-threads=1` -> 12 passed, 0 failed, 0 ignored | Passed |
| Native file-language bundle | From `native-toolchains/file-plugins`: `behavior` 5 passed; `render` 1 passed; `target/client.exe` exit 0. Earlier today: `cargo test --locked` 39+5+1 passed, `tests/wire.py` passed | Passed |
| MCP end-to-end | `target/debug/deps/mcp-d1d06c4e7915809b.exe --test-threads=1` -> 9 passed, 0 failed | Passed |
| MCP CLI surface | `target/debug/deps/cli-35d2f70f13826c34.exe mcp --test-threads=1` -> 2 passed, 17 filtered | Passed |
| Native Kotlin/Java/C++ LSP | `initialize` handshake only: Kotlin 39.1 ms, Java 36.0 ms, C++ 51.8 ms | Partial (startup only) |
| Gradle native server | Probe found no `*lsp*.exe` under `native-toolchains/gradle`; Gradle integration via MCP tests only | Not verified natively |
| Debugging | Automated fake-JDWP tests in MCP suite passed; real JDWP not run | Partial |
| Emulator / device integration | `remu capabilities` (run from `remu/`): `whpx:true`, `missing:[]`. `remu start --headless --timeout 45`: exit 1 timeout. Official `Pixel_API`: ADB `unauthorized`; MCP `device_list` 40.5 ms, `emulator_list` 96.9 ms | Failed readiness / partial |

Files added/changed by this audit: only `docs/performance-audit-2026-12-29/` (report, raw results, harness). No product code changed, no commit, no push.

Run notes: the file-plugin `behavior` binary was first launched from the project root and failed `fixture_languages` because it resolves fixtures relative to its crate directory; rerun from `native-toolchains/file-plugins` passed 5/5. This was a test invocation error, not a product failure. The first `behavior` shell pipeline also masked the exit code; the corrected run used `PIPESTATUS`.

## Android Studio comparison

Same machine and project (`fixtures/variants-app`); Rust Studio measured with `measure.py` using release binaries. Android Studio is a single fresh launch with the fixture path argument, sampled 2–10 s after its main window appeared; it was still indexing. Treat CPU and memory as an active startup sample, not idle.

| Metric | Rust Studio | Android Studio | Difference | Samples |
|---|---:|---:|---:|---:|
| First visible window / main window (ms) | 51.9 (visible window) | 9,155.4 | Rust 176x smaller | Rust 3, AS 1 |
| Private memory (MB) | 98.97 | 1,394.02 | Rust 14.1x smaller | Rust 3, AS 1 (not settled) |
| Working set (MB) | 91.57 | 1,675.50 (tree 1,686.76) | Rust 18.4x smaller (tree) | Rust 3, AS 1 (not settled) |
| Peak working set (MB) | 95.75 median of per-run peaks | 1,675.50 | Rust 17.5x smaller | Rust 3, AS 1 |
| Idle CPU (% total capacity) | 0.000 | 39.777 (startup/index) | Not comparable; AS not settled | Rust 3, AS 1 |
| Process tree | 1 process | 3 processes (studio64, conhost, fsnotifier) | Rust has no child tree | Rust 3, AS 1 |

Reference settled runs from `docs/performance-comparison-2026-12-28.md` (not rerun today, same host/project): Rust Studio main window median **0.699 s**, idle private **89.3 MB**, idle CPU **0.000%** (3 runs); Android Studio warm main window median **5.695 s**, settle **41.76 s**, idle private **2,085.5 MB**, idle CPU **~0.508%** of total capacity (3 runs). These are the better steady-state numbers, but they are from the previous day's build.

Not measured today for either IDE: time to first usable editor, typing responsiveness, file/symbol/global search in GUI, tab switching, cached reopen, Gradle sync/build wall time, peak process-tree memory during a build, first-open plugin marketplace. Prior harness values exist in `BENCHMARKS.md` (Rust micro/headless cases); no fresh Android Studio equivalent was collected inside the deadline.

## Graphs

All values are measured. Captions state units and sample counts. Small samples: 3 for Rust GUI cold runs; 1 for AS and LSP initialize; 3 for MCP tool calls; prior emulator values 3 per configuration.

### Startup time (first window, ms; Rust n=3 median, AS n=1)

```mermaid
xychart-beta
  title "First visible window (ms)"
  x-axis ["Rust Studio", "Android Studio"]
  y-axis "ms" 0 --> 10000
  bar [51.9, 9155.4]
```

Prior settled comparison, main window (ms; both n=3): Rust 699, AS 5695. Not the same day or build; shown for context only.

### Idle memory (private MB; Rust n=3 median, AS n=1 startup sample)

```mermaid
xychart-beta
  title "Private memory (MB)"
  x-axis ["Rust Studio", "Android Studio (startup)"]
  y-axis "MB" 0 --> 1500
  bar [98.97, 1394.02]
```

### Active process-tree memory (working set MB, today's single AS sample vs Rust n=3 median)

```mermaid
xychart-beta
  title "Working set (MB)"
  x-axis ["Rust Studio tree", "Android Studio tree (startup)"]
  y-axis "MB" 0 --> 1800
  bar [91.57, 1686.76]
```

### CPU usage (% of total capacity; Rust n=3, AS n=1 startup sample)

```mermaid
xychart-beta
  title "CPU during sample (% total capacity)"
  x-axis ["Rust Studio idle", "Android Studio startup/index"]
  y-axis "% total" 0 --> 45
  bar [0.0, 39.78]
```

### Project opening / settle (ms; different workloads, labelled)

Rust `open --project fixtures/variants-app --json` prior median: 5.441 ms (5 runs, `docs/performance-comparison-2026-12-28.md`); Rust benchmark `studio_open_fixture`: 5.926 ms (2026-12-21, 9 samples); Android Studio settle prior median: 41,760 ms (3 runs). Rust does not index the project in the background at open; AS settle includes Gradle sync and indexing. This is not an equal workload.

```mermaid
xychart-beta
  title "Open / settle (ms; different workloads)"
  x-axis ["Rust headless open", "Rust Studio open fixture", "AS settle (prior)"]
  y-axis "ms" 0 --> 45000
  bar [5.441, 5.926, 41760]
```

### Search latency (Rust MCP, median of 3 calls, ms)

```mermaid
xychart-beta
  title "MCP search latency (ms, n=3)"
  x-axis ["find_symbol", "find_in_files", "search_files", "document_symbols", "workspace_symbols"]
  y-axis "ms" 0 --> 3
  bar [1.3, 2.3, 0.2, 0.6, 1.0]
```

### Plugin startup and memory

LSP `initialize` response (ms, one run each):

```mermaid
xychart-beta
  title "Native LSP initialize (ms, n=1)"
  x-axis ["Kotlin", "Java", "C++", "file-plugins release", "file-plugins debug"]
  y-axis "ms" 0 --> 250
  bar [39.1, 36.0, 51.8, 80.7, 235.6]
```

Plugin `--version` process runs were ~8–10 ms each. Idle/active server memory for the native LSPs was **not measured**. Feature coverage from capabilities: Kotlin, Java, C++ expose `codeLensProvider`, `completionProvider`, `definitionProvider`, `documentSymbolProvider`, `hoverProvider`, `referencesProvider`, `textDocumentSync`; file bundle exposes the same except `documentFormattingProvider` instead of `codeLensProvider`.

Established server comparison is unavailable: no `kotlin-language-server`, `jdtls`, `clangd`, JSON or YAML language servers on PATH. Native services are lexical, document-local implementations and implement a smaller feature set; no parity claim.

### Emulator resource usage

Today's emulator readiness run did not produce usable resource data (ADB unauthorized; REMU 45 s timeout). Signed-off prior benchmark (`remu/COMPETITIVE_EMULATOR_BENCHMARK.md`, 3 runs per configuration, software 1-vCPU and accelerated 2-vCPU):

```mermaid
xychart-beta
  title "Emulator idle CPU (% of one core, prior n=3)"
  x-axis ["REMU software", "Official software", "REMU accelerated", "Official accelerated"]
  y-axis "% one core" 0 --> 25
  bar [12.43, 9.14, 19.41, 20.93]
```

```mermaid
xychart-beta
  title "Emulator idle private commit (MiB, prior n=3)"
  x-axis ["REMU software", "Official software", "REMU accelerated", "Official accelerated"]
  y-axis "MiB" 0 --> 3600
  bar [2093.98, 3352.12, 2659.50, 3269.21]
```

Prior benchmark cold boot medians: software REMU 36.359 s vs official 46.781 s; accelerated REMU 44.594 s vs official 46.172 s. APK install medians: software REMU 0.266 s vs official 0.094 s; accelerated REMU 0.328 s vs official 0.188 s. Today's query: official AVD Android 17 build `CE2A.260420.051.A2`, `Pixel_API`, x86_64 google_apis_playstore image; REMU reports WHPX usable and all Cuttlefish artifacts present when run from `remu/`.

### MCP latency (median of 3 calls, ms; n=3)

```mermaid
xychart-beta
  title "MCP tool latency (ms, median n=3)"
  x-axis ["workspace_open","read_source","doc_symbols","find_symbol","find_in_files","search_files","diagnostics","format_json","device_list","emulator_list"]
  y-axis "ms" 0 --> 105
  bar [0.6, 0.6, 0.6, 1.3, 2.3, 0.2, 6.0, 2.9, 40.5, 96.9]
```

MCP startup 5.9 ms, initialize 3.4 ms, tools/list 4.4 ms, shutdown 1.5 ms.

## MCP audit detail

- Real stdio client launched `target/release/rstudio.exe mcp`; protocol `2025-06-18`; 87 tools.
- Verified in this audit script: initialize, tools/list, workspace_open (3 samples 5.9/0.6/0.5 ms), workspace_status 0.4 ms, read_source 0.6 ms, document_symbols 0.6 ms, find_symbol 1.3 ms, workspace_symbols 1.0 ms, find_in_files 2.3 ms, search_files 0.2 ms, get_diagnostics 6.0 ms, format_document JSON 2.9 ms, editor_open_document 0.6 ms, job_list 0.2 ms, list_plugins 1.2 ms, get_capabilities 3.2 ms.
- Device operations: `device_list` 40.5 ms, `emulator_list` 96.9 ms; returned without a connected device. Install/launch/logcat/emulator start/stop were not executed because the emulator is not ready over ADB.
- Gradle tasks: stub `gradlew.bat slowtask` started as job `job1` in 9.5 ms; status and ping stayed responsive during the job; cancel took 0.1 ms; final status `cancelled` with `done: true`.
- Editing/write tools, live-session mode, plugin install, real/fake JDWP are covered by the 9 passing MCP tests, not all repeated by this audit script.
- Cleanup: shutdown 1.5 ms, exit code 0, no descendants after shutdown; stderr empty.

## Pure performance smoke test

| Step | Result today |
|---|---|
| 1. Launch IDE | Passed (first visible window 51.2–52.3 ms) |
| 2. Open project | Passed with fixture arg; window 51.2 ms, idle private 100.67 MB; usable editor not verified |
| 3. Open source file | Headless/MCP editor_open_document worked (0.6 ms); GUI file open not exercised |
| 4. Edit and save | Covered by automated MCP tests; not exercised in this GUI smoke test |
| 5. Search files | MCP search_files 0.2 ms; GUI search panel not measured |
| 6. Open plugin marketplace | Headless list_plugins 1.2 ms; GUI marketplace not opened in this audit |
| 7. Start background build | MCP stub Gradle job started in 9.5 ms and cancelled cleanly; real Gradle build not run |
| 8. Inspect connected device | `device_list` worked; no ready device present (official emulator ADB unauthorized) |
| 9. Query MCP | Passed (87 tools, full script above) |
| 10. Close project / shutdown | MCP workspace_close + shutdown 1.5 ms, no leftover process; GUI close not measured |

Desktop responsiveness (click/type/paint latency) was **not measured**; values above are headless/GUI process and MCP timings only.

## Recommendations (ranked by confirmed impact)

1. **Remove the large-project file-watch stall first.** Prior measured bottleneck: `Studio::poll` runs an uncapped `filewatch::snapshot` on the GUI thread every 2 s: **4,659.8 ms at 50k files** and **8,496.3 ms at 100k files**, and project open pays it synchronously (`docs/perf-results-2026-12-28`). Move the snapshot off the UI thread and cache/incrementally update it. This is the largest confirmed UI-freeze risk.
2. **Fix emulator readiness gates.** Reset/authorize ADB keys for `Pixel_API` (or wipe AVD data) so official emulator workflows can run, and raise or tune the REMU Cuttlefish default headless timeout above 45 s (prior boot median 44.6 s is too close). Then collect real install, launch, logcat and stop timings.
3. **Speed up device discovery paths and keep measurement artifacts current.** MCP `device_list` (40.5 ms) and `emulator_list` (96.9 ms) dominate MCP latency; cache SDK/adb/AVD discovery where safe. Rebuild `rust-studio.exe` after the latest source change, add a scheduled settled Android Studio run and a plugin comparison run when established language servers are installed.

## Raw files

- `docs/performance-audit-2026-12-29/results.json` - full raw harness output (GUI, env, MCP, native LSP, REMU probe, emulator, AS).
- `docs/performance-audit-2026-12-29/measurements.csv` - flattened measurements with samples and notes.
- `docs/performance-audit-2026-12-29/measure.py` - harness used (fixed process-memory struct, release paths, timeouts).
- `docs/performance-audit-2026-12-29/emulator.log` - official emulator launch log (`device unauthorized` evidence).
- `docs/performance-audit-2026-12-29/results_first_attempt_invalid.json` - discarded first attempt (null metrics); not used.
- Prior evidence cited: `BENCHMARKS.md`, `docs/perf-results-2026-12-28/`, `docs/performance-comparison-2026-12-28.md`, `remu/COMPETITIVE_EMULATOR_BENCHMARK.md`.
