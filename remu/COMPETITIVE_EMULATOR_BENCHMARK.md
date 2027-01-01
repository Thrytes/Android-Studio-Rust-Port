# Phase 16F competitive emulator benchmark

**Signed off 29 December 2026.** Twelve valid cold launches, three per configuration. Phase 16E competitive figures are unverified and superseded for these comparisons. The earlier report is preserved under `target/p16f/reports_before_signoff/`. These results apply to this host, workload and guest pair. No single efficiency target was met across all metrics.

## Findings

* **Software:** REMU used 68.10% less active CPU and 39.99% less active private commit. Active raw and private working sets fell by 31.58% and 30.04%. Idle CPU was 35.94% higher. Median HWUI throughput fell 33.03% and median jank rose 23.22 percentage points. The same workload ran for the same time but delivered fewer rendered frames. CPU savings cannot establish efficiency at matched visual quality.
* **Accelerated:** REMU used 18.00% less active private commit, 7.18% less active raw working set and 5.46% less active private working set. All missed 30%. Active CPU was 45.84% higher, HWUI throughput 14.10% lower and jank 9.24 percentage points higher. P99 frame time reached 121 ms versus 23 ms. The 7.26% idle CPU saving also missed 30%.
* **Turnaround:** Median cold boot fell by 22.28% and 3.42%, below the primary target with overlapping ranges. Shutdown improved by 51.55% and 67.10%. APK installation took 172 ms longer in software and 140 ms longer accelerated. Both modes used fewer processes, threads and handles, but had worse median frame times at every reported percentile. A 30% or 60% overall advantage is unsupported.

Cells give **median [minimum–maximum]** across runs. Positive change favors REMU. Cost advantage = 100 × (official − REMU) / official. For throughput and callback counts the numerator is reversed. Primary is ≥30%, stretch ≥60%, applied per cost metric. Rendering rows are separate. A zero reference makes a relative difference undefined. For jank prefer percentage points (pp) because the accelerated official reference is only 0.13%. Differences use stored values before display rounding. Three observations describe variability and do not establish statistical significance.

## Software • 1 vCPU

| Metric | REMU | Official | REMU advantage | Result |
|---|---:|---:|---:|---|
| Cold boot (s) | 36.359 [33.750–36.547] | 46.781 [30.781–47.984] | +22.28% | below 30% |
| APK install (s) | 0.266 [0.172–0.422] | 0.094 [0.094–0.140] | -182.98% | worse |
| Graceful exit (s) | 0.515 [0.515–0.516] | 1.063 [0.828–1.844] | +51.55% | primary |
| Idle CPU (% of one core) | 12.43 [10.62–12.85] | 9.14 [8.68–14.02] | -35.94% | worse |
| Idle private commit (MiB) | 2,093.98 [2,093.70–2,094.27] | 3,352.12 [3,347.09–3,380.68] | +37.53% | primary |
| Idle raw WS (MiB) | 2,093.12 [2,086.34–2,097.12] | 2,950.50 [2,949.39–2,954.95] | +29.06% | below 30% |
| Idle private WS (MiB) | 2,083.46 [2,076.68–2,087.46] | 2,869.07 [2,867.97–2,870.99] | +27.38% | below 30% |
| Idle processes | 1 [1–1] | 4 [4–4] | +75.00% | stretch |
| Idle threads | 7 [7–7] | 206 [204–209] | +96.60% | stretch |
| Idle handles | 245 [244–245] | 1599 [1579–1619] | +84.68% | stretch |
| Active CPU (% of one core) | 84.31 [77.63–88.70] | 264.30 [204.41–308.33] | +68.10% | stretch |
| Active private commit (MiB) | 2,094.27 [2,094.21–2,094.36] | 3,489.79 [3,457.81–3,518.58] | +39.99% | primary |
| Active raw WS (MiB) | 2,097.04 [2,095.51–2,098.09] | 3,064.99 [3,043.07–3,070.09] | +31.58% | primary |
| Active private WS (MiB) | 2,087.37 [2,085.84–2,088.42] | 2,983.53 [2,961.60–2,986.12] | +30.04% | primary |
| Active processes | 1 [1–1] | 4 [4–4] | +75.00% | stretch |
| Active threads | 7 [7–7] | 224 [222–229] | +96.88% | stretch |
| Active handles | 242 [242–244] | 1649 [1623–1673] | +85.32% | stretch |
| Peak private commit (MiB) | 2,107.82 [2,102.37–2,107.84] | 3,490.86 [3,464.41–3,518.58] | +39.62% | primary |
| Peak raw WS (MiB) | 2,097.63 [2,095.87–2,098.38] | 3,069.38 [3,053.11–3,075.61] | +31.66% | primary |
| Peak private WS (MiB) | 2,087.96 [2,086.21–2,088.71] | 2,987.91 [2,971.64–2,991.64] | +30.12% | primary |
| HWUI frames | 491 [470–733] | 736 [735–756] | -33.29% | rendering |
| HWUI frames/s estimate | 40.81 [39.01–61.00] | 60.94 [60.94–61.95] | -33.03% | rendering |
| Janky frames | 114 [9–154] | 0 [0–5] | undefined | rendering |
| Jank (%) | 23.22 [1.23–32.77] | 0.00 [0.00–0.68] | undefined (+23.22 pp jank) | rendering |
| P50 (ms) | 21 [11–26] | 19 [5–20] | -10.53% | rendering |
| P90 (ms) | 44 [15–48] | 21 [18–21] | -109.52% | rendering |
| P95 (ms) | 48 [27–53] | 21 [21–23] | -128.57% | rendering |
| P99 (ms) | 53 [40–65] | 23 [22–29] | -130.43% | rendering |
| Callbacks/s | 47.380 [47.310–69.910] | 64.580 [62.180–66.380] | -26.63% | rendering |

## Accelerated • 2 vCPUs

| Metric | REMU | Official | REMU advantage | Result |
|---|---:|---:|---:|---|
| Cold boot (s) | 44.594 [22.219–49.453] | 46.172 [39.141–54.875] | +3.42% | below 30% |
| APK install (s) | 0.328 [0.203–0.359] | 0.188 [0.188–0.188] | -74.47% | worse |
| Graceful exit (s) | 0.766 [0.765–1.015] | 2.328 [1.844–2.359] | +67.10% | stretch |
| Idle CPU (% of one core) | 19.41 [14.84–25.27] | 20.93 [16.68–23.30] | +7.26% | below 30% |
| Idle private commit (MiB) | 2,659.50 [2,656.53–2,677.36] | 3,269.21 [3,238.06–3,317.08] | +18.65% | below 30% |
| Idle raw WS (MiB) | 2,552.67 [2,533.91–2,577.75] | 2,758.70 [2,757.07–2,799.10] | +7.47% | below 30% |
| Idle private WS (MiB) | 2,509.48 [2,490.71–2,511.25] | 2,660.12 [2,658.79–2,697.19] | +5.66% | below 30% |
| Idle processes | 1 [1–1] | 4 [4–4] | +75.00% | stretch |
| Idle threads | 63 [63–63] | 158 [157–161] | +60.13% | stretch |
| Idle handles | 779 [777–784] | 1634 [1627–1634] | +52.33% | primary |
| Active CPU (% of one core) | 136.31 [87.12–136.62] | 93.47 [69.03–97.55] | -45.84% | worse |
| Active private commit (MiB) | 2,760.96 [2,755.46–2,775.13] | 3,367.03 [3,346.62–3,416.28] | +18.00% | below 30% |
| Active raw WS (MiB) | 2,608.03 [2,593.95–2,630.77] | 2,809.74 [2,808.49–2,844.85] | +7.18% | below 30% |
| Active private WS (MiB) | 2,563.39 [2,549.89–2,563.97] | 2,711.39 [2,709.86–2,742.86] | +5.46% | below 30% |
| Active processes | 1 [1–1] | 4 [4–4] | +75.00% | stretch |
| Active threads | 71 [71–73] | 158 [157–161] | +55.06% | primary |
| Active handles | 850 [844–850] | 1684 [1677–1691] | +49.52% | primary |
| Peak private commit (MiB) | 2,781.14 [2,766.62–2,786.79] | 3,379.57 [3,349.45–3,438.65] | +17.71% | below 30% |
| Peak raw WS (MiB) | 2,618.80 [2,615.63–2,642.16] | 2,829.12 [2,817.41–2,863.51] | +7.43% | below 30% |
| Peak private WS (MiB) | 2,574.74 [2,571.60–2,574.80] | 2,730.76 [2,718.78–2,761.50] | +5.71% | below 30% |
| HWUI frames | 636 [633–683] | 747 [704–752] | -14.86% | rendering |
| HWUI frames/s estimate | 52.93 [52.54–56.77] | 61.62 [58.14–61.69] | -14.10% | rendering |
| Janky frames | 64 [44–76] | 1 [0–39] | -6300.00% | rendering |
| Jank (%) | 9.37 [6.92–12.01] | 0.13 [0.00–5.54] | -7107.69% (+9.24 pp jank) | rendering |
| P50 (ms) | 23 [19–23] | 19 [5–24] | -21.05% | rendering |
| P90 (ms) | 42 [40–46] | 21 [16–32] | -100.00% | rendering |
| P95 (ms) | 57 [48–57] | 22 [17–34] | -159.09% | rendering |
| P99 (ms) | 121 [69–150] | 23 [19–48] | -426.09% | rendering |
| Callbacks/s | 62.260 [57.420–67.320] | 66.380 [64.410–66.890] | -6.21% | rendering |

## What the harness measured

Windows 11 build 26300, Ryzen AI 9 HX 370, 12 physical and 24 logical CPUs, 31.12 GiB host RAM, NVIDIA GeForce RTX 5070 Ti Laptop GPU. Both sides ran headless with audio disabled, requested 2048 MiB, 720×1600 at 320 dpi, identical `target/p15f/hwui/hwui.apk` and a serial-verified ADB connection. Disposable REMU instances and isolated official AVD homes ran sequentially. Cold boot measures launch to the first observed `sys.boot_completed=1`. No guest snapshot resume. No host cache flush. Setup, device checks and wake/unlock occurred before sampling, with a 60 s settle from boot completion, then 30 s idle. Timed `adb install -r` excludes VM boot. The probe had to reach the foreground awake and unlocked with ≥30 animation callbacks before the active sample.

* REMU `target/p16b/sw.exe` and `gfx.exe` used Cuttlefish Android 17 API 37 build 17174557 without guest swap. Software used software-2d with guest ANGLE/SwiftShader. Gfxstream used ANGLE/Vulkan on NVIDIA. All six reported synced shutdown.
* Official SDK Emulator 37.2.13.0 build 16740729 used the local AOSP Android 14 API 34 image build 11228894 with about 1481 MiB guest swap. Both `-memory 2048` and `-qemu -m 2048` were specified. Its GLES translator reported Google SwiftShader for `swiftshader_indirect` and NVIDIA for `host`. This is a different Android version, kernel, service mix and graphics stack. Background work was included. No Play Store image or personal AVD was used. No causal attribution to the virtualization engine alone is possible.
* Windows process-tree samples at nominal 250 ms intervals included the REMU process or the official launcher, QEMU, netsimd and crashpad. The shared ADB server and test driver are outside the trees. CPU is accumulated tree CPU seconds divided by elapsed seconds × 100, so one busy logical CPU is 100%. Per-run memory and object counts are sample medians. Peak rows use sampled maxima and can miss transients. Private commit measures committed private virtual memory. Raw working set sums resident pages and can double-count shared pages. Windows EX2 private working set excludes shared pages. Neither gives exact deduplicated physical RAM or total GPU/driver memory.
* The active interval targeted 12 seconds. HWUI rates divide the post-reset `dumpsys gfxinfo` frame count by measured active wall time. Reset preceded layer discovery and the query followed sampling, so counts can extend beyond the CPU window and estimates can exceed 60/s. Choreographer callbacks span additional probe work. Neither measure is displayed FPS. REMU exposed no usable SurfaceFlinger latency rows in all six cases. Official guests returned 127 rows each. Presentation parity cannot be established.
* All accepted runs maintained foreground, increased callbacks, rendered positive frames, changed screenshot content, passed the app crash/ANR check and matched local, guest and pulled SHA-256 for 524288 bytes. Shutdown is wall time from cooperative request until root and tracked descendants exited. It differs from guest sync time. No accepted run used forced termination.

## Per-run audit

| Tag | MemTotal MiB | Swap MiB | Boot s | Idle CPU % | Active CPU % | HWUI frames | Changed pixels % | SF rows | Shutdown s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| remu_sw_r1 | 1974.35 | 0.0 | 36.359 | 12.851 | 88.703 | 491 | 4.677 | 0 | 0.515 |
| remu_sw_r2 | 1974.35 | 0.0 | 36.547 | 10.619 | 77.631 | 733 | 4.586 | 0 | 0.515 |
| remu_sw_r3 | 1974.35 | 0.0 | 33.75 | 12.429 | 84.305 | 470 | 4.722 | 0 | 0.516 |
| official_sw_r1 | 1974.36 | 1480.77 | 46.781 | 8.684 | 264.298 | 736 | 0.872 | 127 | 1.844 |
| official_sw_r2 | 1974.36 | 1480.77 | 30.781 | 9.143 | 204.413 | 735 | 4.74 | 127 | 1.063 |
| official_sw_r3 | 1974.36 | 1480.77 | 47.984 | 14.019 | 308.326 | 756 | 4.716 | 127 | 0.828 |
| remu_gfx_r1 | 1973.99 | 0.0 | 49.453 | 19.406 | 136.315 | 633 | 4.731 | 0 | 0.765 |
| remu_gfx_r2 | 1973.99 | 0.0 | 22.219 | 14.836 | 87.123 | 636 | 4.757 | 0 | 0.766 |
| remu_gfx_r3 | 1973.99 | 0.0 | 44.594 | 25.273 | 136.615 | 683 | 3.434 | 0 | 1.015 |
| official_gfx_r1_current | 1974.15 | 1480.61 | 46.172 | 16.684 | 69.034 | 704 | 4.738 | 127 | 2.328 |
| official_gfx_r2 | 1974.15 | 1480.61 | 39.141 | 23.301 | 93.471 | 752 | 4.734 | 127 | 2.359 |
| official_gfx_r3_a1 | 1974.15 | 1480.61 | 54.875 | 20.925 | 97.551 | 747 | 4.73 | 127 | 1.844 |

## Selection, cleanup and reproduction

`target/p16f/runs/<tag>.json` and its sibling directory contain raw metrics, commands, host and harness logs, gfxinfo and screenshots. `selection16f.json` lists the accepted tags and both exclusions. The existing REMU r1 results passed the unchanged validator and artifact checks. Earlier `official_gfx_r1` lacked ADB serial verification (requested and actual fields absent), so `official_gfx_r1_current` replaced it. `official_gfx_r3` returned nonzero root exit 1073741845 despite an acknowledged shutdown, zero surviving descendants and successful temporary-home removal. The cause is undetermined. `official_gfx_r3_a1` passed. Both excluded records remain intact under runs. The earlier results16f.json is historical.

All benchmark temporary homes were removed. Final checks found no running benchmark process, attached benchmark serial or listener on 15558, 15560 or 5554–5557. No ADB server shutdown or personal AVD cleanup. Default `target/release/remu.exe` retained SHA-256 `D591684C07F1B1BABE4927133C7CFF9960FF8DF9E8D293F6D0F0A3A85892BEDD`. The 636 passed / 0 failed / 10 ignored baseline was carried forward. No production changes, rebuilds or repeated workspace tests.

Run from the workspace root in PowerShell using the existing local SDK, images, pinned binaries, Python, psutil and Pillow. The measurement and analyzer scripts are unchanged. The driver pins inputs in `target/p16f/frozen16f.json`, skips accepted repetitions, gives retries new names and invokes analyze16f.main on byte-identical copies of only accepted JSONs. Running the analyzer directly against the unfiltered runs folder would count the obsolete probe. Recompute without launching VMs using the second block.

```powershell
python -u target/p16f/finish16f.py
```

```powershell
python -c "import sys; sys.path.insert(0,'target/p16f'); import analyze16f as a; a.RUNS=a.RUNS.parent/'accepted16f'; a.main()"
python target/p16f/verify16f.py
python target/p16f/tables16f.py
```

For independent additional raw runs use a fresh evidence workspace and unique tags, e.g. `python target/p16f/fresh_compare.py official_sw --rep 1 --tag official_sw_recheck1`. Preserve the signed-off selection. The local `analysis16f.json` holds per-run and aggregate data. `verify16f.py` checks all selections, hashes, PNG digests, CPU deltas, working-set and commit samples, counts, raw frame totals, medians, extrema and comparison arithmetic. `official_sw_validation.log` and `matrix16f.log` record execution. All relative evidence names above are under `target/p16f/`.
