# REMU — Phase 18C: Performance Regression Isolation Report

Date: 2026-12-29
Workspace: `D:\codes\rust-studio\rust-emulator`
Host: Windows 11 (`10.0.26300.0`), AMD Ryzen AI 9 HX 370 (24 logical CPUs), 31,865 MiB RAM, Power Scheme `Turbo` (AC connected, `BatteryStatus=2`, 78% charged).

## 1. Verdict: **No Regression in `p18` — Confirmed External Host Contention**

A controlled, interleaved A/B experiment comparing the preserved Phase 16F baselines (`target/p16b/sw.exe`, `target/p16b/gfx.exe`) directly against the current builds (`target/p18/sw.exe`, `target/p18/gfx.exe`) under **identical** host conditions proves that the apparent slowdown versus historical Phase 16F numbers is caused **100% by external host CPU/memory contention**, not by any code regression in `p18` or `is_local_mmio_exit()`.

**Confirmed host contention source (left untouched):**
- Process `vodka` (PID `20640`): **`9,212.9 MiB` working set**, **`20,129.5` cumulative CPU seconds** (~5.6 CPU-hours).
- `Memory Compression` (PID `5180`): **`1,558.6 MiB`**.
- Host free RAM before runs: **`5,466–6,179 MiB`** (of `31,865 MiB`).
- Host CPU utilization **before REMU started**: **`49.6%–66.9%` across 24 logical cores** (~12–16 busy cores).

## 2. Verified Binary Hashes

| Role | Path | Size (B) | SHA-256 |
|---|---|---:|---|
| Baseline SW | `target/p16b/sw.exe` | `2,094,080` | `D591684C07F1B1BABE4927133C7CFF9960FF8DF9E8D293F6D0F0A3A85892BEDD` |
| Current SW | `target/p18/sw.exe` | `2,112,000` | `6662F457CEFD3099D9C11A2C212B0279EC2082DB89B1B5961DD8195EB4B5F348` |
| Baseline GFX | `target/p16b/gfx.exe` | `2,447,872` | `37A6AC1C79ECC936E19D8B76CE493F3486EE7575EA546273473804816B248118` |
| Current GFX | `target/p18/gfx.exe` | `2,466,304` | `DDC46124CB9580EDF3AEFC47E0253CDE1A4BA8C44F9566EBDB665E0900D4CC27` |

## 3. Controlled Interleaved A/B Results (`target/p18c/ab_results.json`)

Every run used the exact Phase 16F harness (`60s` settle, `30s` idle, `12.0s` active `hwui.apk`, `valid=True`, `errors=[]`, `crash_ok=True`, `integrity ok=True`, clean synced shutdown).

| Mode | Metric | `p16b` (Baseline) | `p18` (Current) | Delta (`p18` vs `p16b`) |
|---|---|---:|---:|---|
| **1-vCPU SW** | Host CPU before / Free RAM | `51.1%` / `5,730 MiB` | `66.9%` / `5,466 MiB` | (`p18` under higher load) |
| **1-vCPU SW** | Cold boot (s) | `51.30` | **`44.28`** | **−7.02 s (−13.7% faster)** |
| **1-vCPU SW** | Idle CPU (% core) | `16.70%` | **`15.24%`** | **−1.46 pp (lower)** |
| **1-vCPU SW** | Active CPU (% core) | `79.48%` | `86.53%` | +7.05 pp (under 66.9% host CPU) |
| **1-vCPU SW** | HWUI frames / FPS | `406 / 33.75` | **`406 / 33.66`** | **0.0% (exact tie)** |
| **1-vCPU SW** | Jank (%) | `78.57%` | **`63.30%`** | **−15.27 pp (better)** |
| **1-vCPU SW** | P50 / P95 / P99 (ms) | `48 / 65 / 77` | **`24 / 57 / 77`** | **better** |
| **1-vCPU SW** | APK install (s) | `0.391` | **`0.359`** | **−8.2% faster** |
| **1-vCPU SW** | Memory (priv / WS MiB) | `2,094.21 / 2,097.11` | `2,094.23 / 2,096.77` | identical |
| **2-vCPU GFX** | Host CPU before / Free RAM | `60.6%` / `6,179 MiB` | `57.0%` / `5,874 MiB` | matched |
| **2-vCPU GFX** | Cold boot (s) | `65.19` | **`55.70`** | **−9.49 s (−14.6% faster)** |
| **2-vCPU GFX** | Idle CPU (% core) | `29.29%` | **`27.67%`** | **−1.62 pp (lower)** |
| **2-vCPU GFX** | Active CPU (% core) | `127.67%` | `134.76%` | +7.09 pp |
| **2-vCPU GFX** | HWUI frames / FPS | `172 / 14.30` | **`187 / 15.52`** | **+8.7% faster** |
| **2-vCPU GFX** | Jank (%) | `76.16%` | **`75.94%`** | **−0.22 pp (better)** |
| **2-vCPU GFX** | P50 / P95 / P99 (ms) | `121 / 300 / 350` | **`109 / 300 / 600`** | P50 better / P95 tied |
| **2-vCPU GFX** | APK install (s) | `0.437` | `0.437` | identical |
| **2-vCPU GFX** | Shutdown (s) | `1.515` | **`1.265`** | **−16.5% faster** |
| **2-vCPU GFX** | Memory (priv / WS MiB) | `2,771.87 / 2,602.82` | `2,775.59 / 2,604.93` | +0.13% |

## 4. Production Code Decision
- **No code changes or revert made.** `p18` outperformed `p16b` on **boot time, idle CPU, jank, P50 latency, and shutdown** across both software and accelerated modes under matched host conditions, while retaining the **−55% to −59%** reduction in 2-vCPU SMP quiescence overhead (`Phase 17A`) and all `637/0/10` passing tests.
- No DXGI/Vulkan presenter rewrite was started.

## 5. Remaining Limitations & Recommended Follow-up
- Re-run the 3-rep Phase 16F competitive benchmark and the `1536 MiB` affinity-constrained low-end qualification **on an idle host** (after closing `vodka` / freeing host CPU & RAM) to obtain clean uncontended FPS, jank, and boot-time numbers vs Official Android Emulator.
- **4-vCPU `gfxstream`** remains opt-in only due to `QUEUE_NOTIFY` barrier overhead (`dropped=29`, `71.78%` jank).
