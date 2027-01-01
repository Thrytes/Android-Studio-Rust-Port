## Phase 16F | 29 December 2026

Measured on a 31.12 GiB host with 2048 MiB guests. No low-end physical machine was tested here. Software lowered active private working set by 30.04%, accelerated by 5.46%. Guest APIs, swap, background work and renderers differed. Keep profiles unchanged.

[Competitive benchmark and reproduction](COMPETITIVE_EMULATOR_BENCHMARK.md) supersedes the unverified Phase 16E competitive figures. Software saved 68.10% active CPU and 39.99% active private commit, with 35.94% higher idle CPU. Accelerated active CPU rose 45.84% and private commit fell 18.00%. Median HWUI rates fell 33.03% and 14.10%, respectively. Both modes had higher jank. The 30% primary and 60% stretch targets were met only on selected metrics.

---

# REMU Low-End Hardware Report (Phase 16)

## Recommended Resource Profiles

| Profile | Host RAM | vCPUs | Guest RAM | Display | Renderer | Notes |
|---|---|---:|---:|---|---|---|
| **Ultra-light (experimental)** | 4 GB | 1 | 1536 MiB | `576×1280` | `software-2d` | `1024 MiB` remains **unreliable** for Android 17 Settings/apps; not recommended. |
| **Lightweight (`low_576`)** | 8 GB | 1 | `1536 MiB` | `576×1280` | `software-2d` | Verified **`1567.5 MiB` priv / `1572.5 MiB` WS**, **`7` threads**, **`51.8 FPS`**! |
| **Standard (default)** | 8–16 GB | 1 | `2048 MiB` | `720×1600` | `software-2d` | Default configuration; **`12.91%/core` settled idle**, **`7` threads**. |
| **Performance** | 16 GB+ | 2 | `2048–4096 MiB` | `720×1600` | `gfxstream` | Recommended GPU sweet spot (`51.2 FPS`, `tsc`). Avoid 4 vCPUs for UI-heavy workloads (`31.5 FPS` due to MMIO quiescence). |

## Verified Live Display Resolution Comparison (`1536 MiB`, `1 vCPU`, `software-2d`, `target/p15f/sw.exe`)

Measured with `hwui.apk` (`12s` foreground `ValueAnimator`, `target/p16`):

| Display | Boot | Clocksource | `Choreographer` FPS | `transfer_bytes` | `transfer_ms/frame` | `flush_ms/frame` | `present_ms/frame` | Private / WS MiB | Threads |
|---|---:|---|---|---:|---:|---:|---:|---:|---:|
| **`576×1280`** | **`45.88s`** | `refined-jiffies` | **`51.8 FPS`** (`780`) | **`1.85 GB`** (`626` xf) | **`0.280 ms`** | **`0.875 ms`** | **`0.230 ms`** | **`1567.5 / 1572.5`** | **`7`** |
| **`720×1600`** | `52.41s` | `tsc` | **`55.8 FPS`** (`960`) | **`3.67 GB`** (`796` xf) | `0.615 ms` | `1.159 ms` | `0.306 ms` | `1580.6 / 1585.2` | **`7`** |

Dropping resolution from `720×1600` to `576×1280` cuts **`transfer_ms/frame` by `54.5%`**, **`flush_ms/frame` by `24.5%`**, and **`present_ms/frame` by `24.8%`** while preserving `7` host threads and full Android 17 functionality.

## Phase 16B Adaptive Profile Recommendation & 2-Thread Constrained Test

- **Implemented in `crates/remu-core/src/host.rs` & `crates/remu-cli/src/api.rs`:** `detect_host_memory()` (`GlobalMemoryStatusEx`), `recommend_profile()` (never auto-selects 4 vCPUs; sets `low_ram_warning` below 6 GiB total / 2.5 GiB available), exposed in `remu capabilities`.
- **Portable read-only probe:** `scripts/qualify-host.ps1` (zero Windows setting changes).
- **Simulated 2-thread laptop test (`ProcessorAffinity = 3`, `1536 MiB`, `576×1280`, `software-2d`, `target/p16b/sw.exe`):**
  - **`CONSTRAINED_2THREAD_PASS`**: **`boot=21.2s`**, **`['Enforcing', 'encrypted']`**, **`priv=1567.9 MiB` / `ws=1572.6 MiB`**, **`th=8`**, **`450 frames / 41.9 FPS`**, 512 KiB push/pull SHA OK, `rc=0`.
  - *(Note: CPU affinity simulates thread count only, not older IPC/cache speeds.)*
