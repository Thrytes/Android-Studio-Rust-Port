# Rust Studio vs Android Studio — Performance Comparison

Date: 2026-12-28
Status: Report updated with single-run active-editing and Android Studio UI measurements. Measured metrics are real; unmeasured items are marked.

## 1. Goal

Compare Rust Studio (native Rust IDE) and Android Studio (Google's IntelliJ-based IDE) on the same machine, the same Android project, the same Gradle task and comparable JDK/cache settings.

## 2. Environment

| Item | Value |
|---|---|
| CPU | AMD Ryzen 5 5500GT, 12 logical processors |
| RAM | 16 GB |
| OS | Windows 11 Pro, version 10.0.26300 |
| Rust toolchain | rustc 1.99.1 (58cf8f9c3 2026-10-13) |
| Android Studio | 2026.2.2, build AI-262.10968.63.2622.16975389, at `D:\MISC INSTALLS\Android Studio` |
| Android Studio JVM | Bundled JBR 25.0.4 |
| Rust Studio binary | `target/release/rust-studio.exe`, release profile, built 2026-12-28, 23,586,304 bytes |
| Project | `fixtures/variants-app` (Android Gradle project, AGP 9.3.1, Gradle 9.5.0, 4 source files plus build output) |
| Gradle cache | Same `~/.gradle` cache for both IDEs |
| Gradle JDK | Android Studio JBR 25 (same JAVA_HOME used for Rust Studio CLI) |
| OS file cache | Warm (not a reboot-cold test) |

## 3. Method

- Sampler: PowerShell script, 500 ms polling.
- Process scope: the IDE root process plus all child processes. Both IDE-only and process-tree values are the same sum over live members. Android Studio's tree includes `studio64.exe`, `fsnotifier.exe`, `conhost.exe` and a Gradle daemon `java.exe`. Rust Studio's tree is one process.
- CPU: sum of `TotalProcessorTime` over the process tree, reported as CPU seconds and as percent of total system capacity (12 logical CPUs).
- Memory: sum of `PrivateMemorySize64`, `WorkingSet64` and `PeakWorkingSet64` over the process tree.
- Startup window time: time from process start until the main window is visible with a non-empty title. Android Studio's splash window is timed separately and is not counted as the main window.
- Settle time: time from process start until tree CPU stays below 1.5% of total capacity for 8 consecutive seconds. Every settle number includes that 8-second quiet window, so Rust Studio's real work ends well before its reported settle time.
- Idle: 3 seconds after settle, then a 30-second CPU average and a final memory sample.
- Repetitions: 3 measured launches each after the initial first-ever Android Studio sync/cache setup.

## 4. Startup, memory and idle CPU

### Rust Studio — 3 runs

| Run | Main window | Settle | Load CPU | Idle CPU (30 s) | Idle private | Idle working set | Peak working set | Processes |
|---|---|---|---|---|---|---|---|---|
| 1 | 1.137 s | 10.586 s | 0.641 s | 0.000% | 96.1 MB | 96.4 MB | 107.6 MB | 1 |
| 2 | 0.699 s | 11.106 s | 0.422 s | 0.000% | 88.8 MB | 90.3 MB | 97.4 MB | 1 |
| 3 | 0.677 s | 12.185 s | 0.562 s | 0.000% | 89.3 MB | 96.9 MB | 103.8 MB | 1 |
| Median | 0.699 s | 11.106 s | 0.562 s | 0.000% | 89.3 MB | 96.4 MB | 103.8 MB | 1 |

### Android Studio — warm launches (after its first sync), 3 runs

| Run | Splash | Main window | Settle | Load CPU | Idle CPU (30 s, avg / max 1 s) | Idle private | Idle working set | Peak working set | Processes |
|---|---|---|---|---|---|---|---|---|---|
| 1 | 9.206 s | 13.910 s | 60.834 s | 135.6 s | 0.636% / 2.981% | 2170.1 MB | 2479.9 MB | 2788.6 MB | 4 |
| 2 | 1.827 s | 5.695 s | 41.043 s | 119.3 s | 0.449% / 5.055% | 2044.2 MB | 2373.0 MB | 2402.3 MB | 4 |
| 3 | 1.829 s | 5.669 s | 41.760 s | 123.8 s | 0.508% / 4.985% | 2085.5 MB | 2410.0 MB | 2482.6 MB | 4 |
| Median | ~1.83 s | 5.695 s | 41.760 s | 123.8 s | ~0.508% | 2085.5 MB | 2410.0 MB | 2482.6 MB | 4 |

Android Studio first-ever run on this project (initial Gradle sync and index):
settle 95.5 s, load CPU 257.9 s, idle CPU 4.421% (indexing still active), private 2733.8 MB, working set 3108.8 MB, peak working set 3216.6 MB.

Android Studio memory breakdown (run 2): `studio64.exe` 1502.1 MB private, Gradle daemon `java.exe` 540.2 MB private, `fsnotifier.exe` 0.6 MB, `conhost.exe` 1.2 MB. The Gradle daemon is about 26% of Android Studio's tree private memory.

### Active-editing memory (single run each)

| IDE | State | Private | Working set | Peak working set | Notes |
|---|---|---|---|---|---|
| Rust Studio | Idle after load (earlier 3 runs) | 88.8–96.1 MB | 90.3–96.9 MB | 97.4–107.6 MB | Project open, no file selected |
| Rust Studio | Editing `MainActivity.java` | 92.4 MB | 108.9 MB | 109.3 MB | ~500 characters typed into the editor; private in idle range, working set +12 MB over the highest idle run |
| Android Studio (`studio64.exe` only) | Before file open | 1367.6 MB | 1675.6 MB | — | IDE had stayed idle for ~45 s after launch |
| Android Studio (`studio64.exe` only) | Editing `MainActivity.java` | 1616.9 MB | 1983.8 MB | — | +249.3 MB private, +308.2 MB working set, +23.9 CPU s; includes first file open and background "Analyzing..." |

Rust Studio stayed responsive right after typing: 10 event-loop round trips had a 0.1 ms typical value and 15 ms first sample. Android Studio's change includes first file open and background analysis, so it is not the cost of the 80 typed characters alone.

### Approximate warm ratios (Rust Studio versus Android Studio)

| Metric | Ratio |
|---|---|
| Main window visible | ~8.1× faster |
| Settle to quiet CPU | ~3.8× faster (Rust number includes the 8 s quiet floor) |
| Idle private memory | ~23.4× lower |
| Idle working set | ~25.0× lower |
| Peak working set | ~23.9× lower |
| Startup CPU consumed | ~220× less |
| Idle CPU average | Rust 0.000%, Android Studio 0.45–0.64% (about 0.5% of all 12 CPUs, with periodic 3–5% spikes) |

## 5. Project loading

| Item | Rust Studio | Android Studio |
|---|---|---|
| Project open in GUI | Project available at launch window (0.7–1.1 s) | Project visible at main window (5.7 s warm) |
| Headless project open | 5.441 ms median (5 runs, fixture) | Not applicable |
| Gradle sync on open | Not run unless requested | First ever 58.549 s; then 18.756 s, 15.788 s, 17.198 s, 8.829 s in later sessions |
| Headless sync / model query | `rstudio sync`: 1.871 s and 1.756 s wall (warm); `rstudio open --json`: 2.056 s | Android Studio Gradle sync warm: 15.788–18.756 s (8.829 s in a later session) |
| Indexing after sync | Not measured | Continues past sync; warm settle 41–61 s |

Note: Rust Studio headless `sync` and `open --json` return the same variant/dependency model from the shared Gradle cache. Rust Studio does not index the project in the background at startup; Android Studio sync includes the IDE model build and is followed by indexing, so these are not identical workloads.

## 6. Build comparison

Task: `:mobile:assembleFreeDebug --offline`. Same Gradle 9.5.0 wrapper, same Gradle cache, same JBR 25 JDK. All tasks up to date after one plain Gradle warm-up build (24 s, first daemon start).

| Client | Run | Wall / IDE-reported time | Gradle daemon build time |
|---|---|---|---|
| Rust Studio CLI | 1 | 2.051 s wall | 0.757 s |
| Rust Studio CLI | 2 | 1.892 s wall | 0.672 s |
| Rust Studio CLI | 3 | 5.117 s wall (fresh daemon start) | 3.768 s |
| Rust Studio CLI | 4 | 1.916 s wall | 0.636 s |
| Rust Studio CLI | 5 | 1.805 s wall | 0.591 s |
| Android Studio Build (Ctrl+F9) | 1 | 2.939 s (IDE log) | 2.500 s |
| Android Studio Build (Ctrl+F9) | 2 | 0.904 s (IDE log) | 0.806 s |

Rust Studio warm runs 1, 2, 4, 5: wall median 1.904 s (range 1.805–2.051 s), Gradle daemon median 0.654 s. Android Studio warm run 2 was 0.904 s IDE-reported / 0.806 s daemon; run 1 was 2.939 s / 2.500 s. Both IDEs drive the same Gradle task and caches; the difference is launcher/UI overhead. Android Studio has only 2 runs; an attempt to add 3 more automated runs was not captured.

## 7. Plugin page

Rust Studio, measured with the headless egui widget harness (widget-tree time, not screen compositor time):

| Case | Runs | Median | p95 | Max |
|---|---|---|---|---|
| Welcome -> Plugins first frame (200-entry catalog, background discovery) | 3 | 0.708 ms | 0.862 ms | 0.862 ms |
| Welcome -> Plugins warm frame | 3 | 0.614 ms | 0.644 ms | 0.644 ms |
| Marketplace first frame | 3 | 1.142 ms | 1.220 ms | 1.220 ms |
| Plugin catalog search (200 entries) | 3 | 0.039 ms | 0.040 ms | 0.040 ms |
| Marketplace search + filter | 3 | 0.032 ms | 0.034 ms | 0.034 ms |
| Old synchronous path removed from GUI thread | 5 | 7,923.720 ms | 8,643.165 ms | 8,643.165 ms |

Android Studio plugin page (single warm run; visual change measured from screen pixels, verified by screenshots):

| Action | Result |
|---|---|
| Settings dialog open (Ctrl+Alt+S, Appearance page) | 529 ms to window visible |
| First open of Plugins page (click Plugins in Settings tree) | 478 ms to first visual change; 5661 ms to fully settled (Marketplace list and details loaded) |
| Repeat open of Settings (Ctrl+Alt+S after closing) | 182 ms to window visible; opens directly on Plugins page with list visible immediately; details panel still showed a loading spinner at ~0.7 s | 

So Android Studio's first Plugins open is about 0.5 s to show and about 5.7 s to finish loading the Marketplace page; a repeat open shows the page immediately in the dialog (0.2 s), but the details panel was still loading. These are single-run numbers.

## 8. Responsiveness

Rust Studio headless measurements (library/widget cost, not display frame time):

| Case | Median |
|---|---|
| Typed character + highlight refresh | 0.0002 ms |
| Tab switch + highlight refresh | 0.0073 ms |
| Large-file open (10 MB) | 10.42 ms |
| Project index build (500 generated files) | 13.1 ms |
| Marketplace search + filter | 0.032 ms |

Android Studio UI responsiveness (single warm run; "UI response" is the time the main window takes to answer a no-op window message, measured after each typed character; it is not display frame time):

| Case | Result |
|---|---|
| Typing 80 characters in `MainActivity.java` | 115 ms total to inject and answer; UI response p50 0.1 ms, p95 0.3 ms, max 11.3 ms; text confirmed in editor screenshot |
| Navigation: Ctrl+Shift+N, type `MainActivity.java`, Enter | 576 ms from Enter to window title showing the opened file |
| Search: Ctrl+Shift+F opens Find in Files | 380 ms to first visual change; 806 ms to settled panel |
| UI stalls while typing | None above 12 ms in 80 samples |

No UI stall was seen while typing. Search panel open is measured; the time from typing a query to showing results was not captured because the search popup lost foreground focus during automation (keys were refused to avoid sending input to another app). Android Studio's own log reported "general responsiveness: ok; EDT responsiveness: ok" during indexing; that is a status flag, not a latency measurement.

## 9. Limitations

- Active-editing memory was measured once per IDE; Android Studio's figure includes first file open plus background analysis, and was measured for `studio64.exe` alone (not the Gradle daemon). Memory and idle CPU in Section 4 are with the project open and the IDE idle.
- The fixture project is very small (4 source files). Absolute Android Studio memory and indexing time will grow with project size; ratios may change.
- OS file caches were warm. A reboot-cold startup was not tested.
- Android Studio's process tree includes its Gradle daemon. Without the daemon, Android Studio idle private memory would be about 1502 MB versus 2085 MB (still about 17× Rust Studio).
- The desktop session had other user applications open (a media window was visible). Those were not included in the IDE process tree sums.
- Rust Studio plugin and editor numbers come from a headless harness; Android Studio has no equivalent instrumentation here.
- Build results: Rust Studio has 4 warm runs and 1 fresh-daemon run; Android Studio has 2 runs. Additional automated Android Studio builds were not captured. Not statistically strong.
- Still unmeasured or weak: Android Studio search query-to-results time, full plugin details settle time on repeat open, and repeated runs for the new UI/active-editing numbers (all single-run). Automation risk: foreground focus changed during the run, so input was guarded and some steps stopped rather than sending keys to another window.
- Android Studio updated the fixture's local `.idea/gradle.xml` JDK macro to `#GRADLE_LOCAL_JAVA_HOME` (ignored by git).

## 10. Summary

On the same machine, project and Gradle cache:

- Rust Studio starts in about 0.7 s to its main window; warm Android Studio takes about 5.7 s.
- Rust Studio settles in about 11 s (8 s of that is the quiet threshold); warm Android Studio settles in about 42 s.
- Rust Studio uses about 89 MB idle private memory and 96 MB working set; warm Android Studio uses about 2086 MB and 2410 MB including its Gradle daemon (about 23–25× more).
- Rust Studio idles at 0.000% CPU; Android Studio averages about 0.5% of all CPUs with periodic 3–5% spikes.
- Rust Studio headless `rstudio sync` takes 1.756–1.871 s; Android Studio warm Gradle sync takes 15.788–18.756 s (one later session 8.829 s).
- Both IDEs run the same Gradle task with similar warm build time: Rust Studio wall median 1.904 s (daemon median 0.654 s) vs Android Studio 0.904–2.939 s IDE-reported.
- Active-editing memory (one run each): Rust Studio 92.4 MB private / 108.9 MB working set; Android Studio `studio64.exe` 1616.9 MB private / 1983.8 MB working set after opening a file and typing 80 characters, with background analysis running.
- Android Studio plugin page (one run): first Plugins open shows in 0.48 s and settles in 5.66 s; repeat Settings open shows the Plugins page in 0.18 s (details panel still loading). Rust Studio headless plugin first frame: 0.708 ms.
- Android Studio typing and navigation are fast on this fixture: 80 typed characters took 115 ms total with max 11.3 ms UI response; Go to File opened the file in 576 ms from Enter; Find in Files panel appeared in 380 ms and settled in 806 ms. Query-to-results time was not captured.
- Android Studio's own log still reports "general responsiveness: ok; EDT responsiveness: ok" status during indexing, but only the single-run measurements above are used here.
