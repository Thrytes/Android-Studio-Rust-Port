# REMU — Final Engine Qualification Report (`p20`)

Date: 2026-12-29
Workspace: `D:\codes\rust-studio\rust-emulator`
Host: Windows 11 (`10.0.26300.0`), AMD Ryzen AI 9 HX 370 (24 logical CPUs), `31,864.9 MiB` RAM, Power Scheme `Turbo` (AC connected).
Clean-host readiness: **`cpu_pct=4.8%`**, **`free_ram_mib=18,189.3 MiB`**, `MemCompression=358.3 MiB`, `vodka.exe` not running (`clean: true`, `warnings: []`).
GPUs: **AMD Radeon(TM) 890M Graphics** (`32.0.13062.3005`, `Vulkan 1.3.302`) + **NVIDIA GeForce RTX 5070 Ti Laptop GPU** (`32.0.16.2147`, `Vulkan 1.4.357`).

## 1. Release & Integration Readiness Decision
**READY FOR STANDALONE RELEASE (`p20`) AND RUST STUDIO INTEGRATION.**
- All defaults preserved: `1 vCPU`, `2048 MiB`, `software-2d`, original kernel, accelerated ballooning disabled.
- Previous verified fallback preserved untouched: `target/p18/{sw,gfx}.exe`, `dist/remu-{sw,gfx}-p18.zip`.

## 2. Clean-Host 3-Repetition Competitive Benchmark (`target/p20/clean_bench/summary.json`)
Guest-image disclosure: REMU ran **Android 17 (API 37, no swap)**; Official Android Emulator `37.2.13.0` ran **Android 14 (API 34, `1.48 GiB` swap)**. `n=3` for REMU; `n=2` valid runs for Official.

### Software (`1 vCPU / 2048 MiB / 720x1600`)

| Metric | **REMU `p20` (n=3)** | **Official (n=2)** | Phase 16F REMU | **`p20` vs Official** |
|---|---:|---:|---:|---|
| Cold boot (s) | **`29.03 [23.66–35.22]`** | `47.25 [45.14–49.36]` | `36.36` | **−38.6% (primary)** |
| Graceful shutdown (s) | **`0.515 [0.515–0.516]`** | `1.328 [0.828–1.828]` | `0.515` | **−61.2% (stretch)** |
| Idle CPU (% core) | `8.79 [8.54–10.98]` | `8.14 [5.77–10.50]` | `12.43` | +8.0% (~tied; **−29.3% vs 16F**) |
| Active CPU (% core) | **`79.35 [78.47–81.97]`** | `288.31 [283.87–292.76]` | `84.31` | **−72.5% (stretch)** |
| Active private commit (MiB) | **`2,095.03`** | `3,489.61` | `2,094.27` | **−40.0% (primary)** |
| Active raw WS (MiB) | **`2,095.56`** | `3,061.13` | `2,097.04` | **−31.5% (primary)** |
| Active threads | **`7`** | `222.5` | `7` | **−96.9% (stretch)** |
| HWUI frames (~12 s) | **`734 [479–740]` (`~61 FPS`)** | `675 [675–675]` (`~56 FPS`) | `491` (`40.8 FPS`) | **+8.7% more frames** |
| HWUI Jank (%) | **`1.22% [1.09–26.93%]`** | `10.67% [10.52–10.81%]` | `23.22%` | **8.7× lower; meets `<5%`!** |
| P95 latency (ms) | **`30 [28–46]`** | `31 [31–31]` | `48` | **−3.2% faster** |
| APK install (s) | `0.203 [0.172–0.328]` | `0.117 [0.093–0.140]` | `0.266` | +73.5% slower (**−23.7% vs 16F**) |

### Accelerated (`2 vCPUs / 2048 MiB / 720x1600`, NVIDIA RTX 5070 Ti)

| Metric | **REMU `p20` (n=3)** | **Official (n=2)** | Phase 16F REMU | **`p20` vs Official** |
|---|---:|---:|---:|---|
| Cold boot (s) | **`22.23 [20.92–42.14]`** | `53.16 [53.11–53.22]` | `44.59` | **−58.2% (near-stretch)** |
| Graceful shutdown (s) | **`0.766 [0.750–1.016]`** | `2.212 [2.094–2.329]` | `0.766` | **−65.4% (stretch)** |
| Idle CPU (% core) | `23.93 [15.45–28.79]` | `17.03 [16.93–17.13]` | `19.41` | +40.5% higher |
| Active CPU (% core) | `121.16 [85.17–122.60]` | `78.97 [62.45–95.48]` | `136.31` | +53.4% higher (**−11.1% vs 16F**) |
| Active private commit (MiB) | **`2,791.67`** | `3,357.70` | `2,760.96` | **−16.9% lower** |
| Active raw WS (MiB) | **`2,632.83`** | `2,812.68` | `2,608.03` | **−6.4% lower** |
| Active threads | **`71`** | `157.5` | `71` | **−54.9% (primary)** |
| HWUI frames (~12 s) | **`710 [701–738]` (`~59.1 FPS`)** | `723 [696–750]` (`~60.2 FPS`) | `636` (`52.9 FPS`) | **98.2% of Official (+11.6% vs 16F)** |
| HWUI Jank (%) | **`5.07% [0.68–6.28%]`** | `3.37% [0.13–6.61%]` | `9.37%` | **−45.9% lower vs 16F** |
| P95 latency (ms) | `44 [32–46]` | `25.5 [17–34]` | `57` | +72.5% higher (**−22.8% vs 16F**) |
| APK install (s) | `0.282 [0.188–0.312]` | `0.195 [0.187–0.203]` | `0.328` | +44.6% slower (**−14.0% vs 16F**) |

## 3. Clean-Host Live Qualification Matrix (`target/p20/final_live_qual.json`)

| Check | Result | Key Metrics |
|---|---|---|
| Clean Unicode/space-path `dist/remu-sw-p20.zip` | **PASS** | `35.77 s`, `SELinux Enforcing`, `720x1600`, `encrypted`, `shutdown synced (337 ms)`, `reason=software-default`, `rc=0` |
| Clean Unicode/space-path `dist/remu-gfx-p20.zip` (RTX 5070 Ti) | **PASS** | `42.27 s`, `SELinux Enforcing`, `720x1600`, `encrypted`, `gpu caps backend=gfxstream`, `shutdown synced (1479 ms)`, `rc=0` |
| APK Matrix (on `p20_gfx_zip`) | **PASS** | `java_small` `4.523 s`, `native_v1` `1.396 s`, `native_v2` `1.062 s`, `flutter_71mb` fresh **`2.362 s`**, update **`1.982 s`**, `arm64-only` rejected (`exit=2`) |
| Low-end `1 vCPU / 1536 MiB / 576x1280` (affinity `[0, 1]`) | **PASS** | **`25.01 s`**, `SELinux Enforcing`, `576x1280`, `encrypted`, `shutdown synced (134 ms)`, `rc=0` |
| AMD Radeon 890M (`2 vCPU / 2048 MiB`, dynamic registry ICD) | **PASS** | **`40.02 s`**, `SELinux Enforcing`, `720x1600`, `encrypted`, `Vulkan 1.3.302`, `shutdown synced (340 ms)`, `rc=0` |

## 4. Final Quality Gates & Artifacts

| Gate | Result |
|---|---|
| `cargo fmt --all -- --check` | **PASS** |
| `cargo clippy --workspace --all-targets [--features gfxstream] --locked --offline -- -D warnings` | **PASS** |
| `cargo test --workspace --locked --offline` | **`639 passed, 0 failed, 10 ignored`** |
| `cargo test --workspace --features gfxstream --locked --offline` | **`639 passed, 0 failed, 10 ignored`** |

| Artifact | Size (B) | SHA-256 |
|---|---:|---|
| `target/p20/sw.exe` (`target/release/remu.exe`) | `2,114,560` | `940D6E96066AC155474DB31F896C4F9A1C9C431210D706350624362BD6FBB09E` |
| `target/p20/gfx.exe` | `2,469,888` | `7ECB8C3B1F8E14956E6C891547BBE01A37F27FEE312EB6701A90FB0093D12550` |
| `dist/remu-sw-p20.zip` | `1,058,223` | `0D0A59996249274F88C375E63AB11AAE96ADF1503DE6598F283C936750BF39A5` |
| `dist/remu-gfx-p20.zip` | `1,207,193` | `C33AC772BC7D7CDE9AA99C04467F0330E6CC603AE959A47DB191B0236E84B4A4` |

## 5. Remaining Limitations & Deferred Items
- **Native child-HWND presentation (`PresentationMode::NativeWindow`):** Exported interfaces (`gfxstream_backend_setup_window`, `stream_renderer_flush`) confirmed in pinned DLL; live Win32 child-HWND swap remains deferred so `p20` ships the battle-tested `Framebuffer` path.
- **4-vCPU `gfxstream`:** Remains opt-in only (`QUEUE_NOTIFY` barriers).
- **Accelerated ballooning:** Intentionally disabled (fail-closed guard retained).
- **External hardware/OS unverified:** Windows 10 x64, Intel integrated GPUs, physical low-end laptops.
- **Out of scope:** ARM64 binary translation, full live snapshots, outer Rust Studio GUI integration.

---

## 6. Phase 20B — Final Evidence Closure (`n=3` ALL VALID, 12/12)

### Why Official Runs Originally Showed `n=2`
- Both `official_sw_r3` and `official_gfx_r3` completed workload checks but were marked `valid=False` solely due to `non-zero root exit rc=1073741845` (Windows QEMU `0x40000015` exit code on shutdown, same as Phase 16F).
- Re-ran **only** the missing official repetitions (preserving original invalid JSONs untouched):
  - `official_sw_r3_a1`: **`valid=True`**, `reasons=[]`, `rc=0`.
  - `official_gfx_r3_a1`: `valid=False` (`rc=1073741845`).
  - `official_gfx_r3_a2`: **`valid=True`**, `reasons=[]`, `rc=0`.

### Final `n=3` vs `n=3` Competitive Summary (`target/p20/clean_bench/summary_n3.json`)

#### Software (`1 vCPU / 2048 MiB / 720x1600`, `n=3` ALL VALID)

| Metric | **REMU `p20` (n=3)** | **Official (n=3)** | Diff |
|---|---:|---:|---:|
| Cold boot (s) | `29.03 [23.66–35.22]` | `45.14 [37.89–49.36]` | **−35.7%** |
| APK install (s) | `0.20 [0.17–0.33]` | `0.14 [0.09–0.16]` | +45.0% |
| Graceful shutdown (s) | `0.52 [0.52–0.52]` | `1.59 [0.83–1.83]` | **−67.7%** |
| Idle CPU (% core) | `8.79 [8.54–10.98]` | `10.50 [5.77–11.69]` | **−16.3%** |
| Active CPU (% core) | **`79.35 [78.47–81.97]`** | `283.87 [269.63–292.76]` | **−72.0%** |
| CPU ms / rendered frame | **`13.01 [12.77–20.62]`** | `50.86 [48.74–52.45]` | **−74.4%** |
| Active priv commit (MiB) | `2,095.03 [2,094.80–2,095.46]` | `3,475.33 [3,473.64–3,503.88]` | **−39.7%** |
| Active raw WS (MiB) | `2,095.56 [2,095.07–2,097.22]` | `3,058.25 [3,052.30–3,064.00]` | **−31.5%** |
| Active priv WS (MiB) | `2,085.82 [2,085.34–2,087.48]` | `2,976.42 [2,970.30–2,980.06]` | **−29.9%** |
| Active threads | `7.00 [7.00–7.00]` | `223.00 [222.00–224.00]` | **−96.9%** |
| HWUI frames (~12 s) | `734.00 [479.00–740.00]` | `675.00 [669.00–675.00]` | **+8.7%** |
| Jank (%) | **`1.22 [1.09–26.93]`** | `10.81 [10.52–11.66]` | **−88.7%** |
| P50 / P90 / P95 / P99 (ms) | `25 / 28 / 30 / 42` | `23 / 29 / 31 / 34` | P90/P95 faster |

#### Accelerated (`2 vCPUs / 2048 MiB / 720x1600`, `n=3` ALL VALID)

| Metric | **REMU `p20` (n=3)** | **Official (n=3)** | Diff |
|---|---:|---:|---:|
| Cold boot (s) | **`22.23 [20.92–42.14]`** | `53.22 [53.11–55.86]` | **−58.2%** |
| APK install (s) | `0.28 [0.19–0.31]` | `0.20 [0.19–0.20]` | +38.9% |
| Graceful shutdown (s) | **`0.77 [0.75–1.02]`** | `2.09 [1.59–2.33]` | **−63.4%** |
| Idle CPU (% core) | `23.93 [15.45–28.79]` | `16.93 [12.77–17.13]` | +41.4% |
| Active CPU (% core) | **`121.16 [85.17–122.60]`** | `62.45 [58.53–95.48]` | **+94.0%** |
| CPU ms / rendered frame | **`20.77 [13.87–20.80]`** | `10.87 [10.04–15.40]` | **+91.2%** |
| Active priv commit (MiB) | `2,791.67 [2,768.38–2,809.39]` | `3,353.07 [3,345.74–3,369.66]` | **−16.7%** |
| Active raw WS (MiB) | `2,632.83 [2,616.90–2,645.11]` | `2,812.46 [2,802.04–2,812.90]` | **−6.4%** |
| Active priv WS (MiB) | `2,592.87 [2,576.98–2,605.12]` | `2,713.90 [2,703.32–2,714.21]` | **−4.5%** |
| Active threads | **`71.00 [71.00–71.00]`** | `157.00 [157.00–158.00]` | **−54.8%** |
| HWUI frames (~12 s) | `710.00 [701.00–738.00]` | `705.00 [696.00–750.00]` | **+0.7%** |
| Jank (%) | **`5.07 [0.68–6.28]`** | `5.53 [0.13–6.61]` | **−8.3%** |
| P50 / P90 / P95 / P99 (ms) | `26 / 38 / 44 / 57` | `23 / 32 / 34 / 44` | +13%–30% |

### Simultaneous Multi-Instance + 256 KiB Storage + Deferred-Fence Check (`target/p20/multi_inst/result.json`)
- **`mi_sw` (`1 vCPU`, `software-2d`, port `15590`):** `boot_s=47.12`, 2 MiB `dd bs=262144` + `sync` + `sha256sum` **`OK`**, `SurfaceFlinger` PID `668 → 668` (`sf_stable=true`), `SELinux Enforcing`, `shutdown synced (242 ms)`, `rc=0`.
- **`mi_gfx` (`2 vCPUs`, `gfxstream`, port `15592`):** `boot_s=47.31`, 2 MiB `dd bs=262144` + `sync` + `sha256sum` **`OK`**, `SurfaceFlinger` PID `708 → 708` (`sf_stable=true`), `SELinux Enforcing`, `shutdown synced (215 ms)`, `rc=0`.

### Presentation Status Confirmation
- **`PresentationMode::NativeWindow`** remains **experimental / deferred** (not a verified production feature). `p20` ships the verified `PresentationMode::Framebuffer` path.
- All `p20` and preserved `p18` SHA-256 hashes verified identical (`target/release/remu.exe == target/p20/sw.exe`).
