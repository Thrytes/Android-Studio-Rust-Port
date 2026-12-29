## Phase 13R–14 verification

**Conditional engineering candidate.** Older blanket readiness verdicts are superseded. q14r gates passed in both variants. Final mobile workflows, exclusions, failed attempts and shutdown checks are recorded in DEVELOPER_PLATFORM_FINAL_REPORT.md. The dual workload preceded the targeted recording correction. NotificationShade ANRs, TSC fallback, jank, incomplete profiling and large-APK variance prevent an unconditional release claim.

---

# REMU v1.0 Engine Release Readiness (Updated Phase 11A–12A)

**Date:** 27 December 2026
**Verdict:** **READY for Rust Studio integration & standalone beta** (engine-only distribution; guest images supplied separately).

## Final Automated Gates

- `cargo fmt --all -- --check`: **PASS**
- `cargo clippy --workspace --all-targets --offline -- -D warnings` (default & `--features gfxstream`): **PASS**
- `cargo test --workspace --locked --offline`: **629 passed, 0 failed, 10 ignored** (default & `--features gfxstream`)
  - 9 ignored = rustdoc examples; 1 ignored = live Windows Media Foundation webcam test.
- Default `target/release/remu.exe` & `target/qual13/sw.exe`: `2,027,520` B (`5BC27D168EA00832BF0E976FAC52224598B60750AAB2D82F8A597A8273EFE8E0`)
- Accelerated `target/qual13/gfx.exe`: `2,381,824` B (`112DC0B5B063003BEA0264DA0F7CB805D7B7AC4FBBA6C9AB3A48BA6C3A3E7999`)
- Portable engine-only ZIP `dist/remu-sw-qual12.zip`: `1,012,708` B (`7F34602780C83BE93DD1D6576DAF93BF38C925F9AFE9D6612A1898C6E09B0BB0`), verified running from a clean temp directory with spaces & Unicode (`REMU Clean Test Café`).

## Live Qualification Highlights

- **Dual accelerated 11.45-min run (`dual1a`/`dual1b`):** **18/18 cycles each, 72/72 exact pixel checks, zero issues, clean synced shutdowns (`134 ms` / `191 ms`)**.
- **Abnormal crash recovery (`crash_recovery.py`):** **`CRASH_RECOVERY_PASS`** — hard-killing `crash_a` released OS lock immediately, left `crash_b` alive, and restarted `crash_a` in `18.16s` with `SURVIVED_CRASH` marker & encrypted userdata intact.
- **Live software balloon (`balloon_live.py`):** **`BALLOON_LIVE_PASS`** — `1536 MiB`, 1 VP, `--balloon-auto`: `16→64→0 MiB`, **`reclaimed_bytes=0`, `reclaimed_spans=0`, `skipped_dma=0`**, synced `211 ms`.
- **Settled idle CPU (`idle_matrix.py`):** `sw1` **`12.91%/core` (`0.54%` host)**, `sw2` **`23.43%/core` (`0.98%` host)**, `gfx1` **`12.13%/core` (`0.51%` host)**, `gfx2` **`23.10%/core` (`0.96%` host)** — confirms prior `76–101%/core` in `dual1` was post-boot init activity.
- **Standalone extracted-ZIP Android boot (`standalone_zip_boot.py`):** **`STANDALONE_ZIP_BOOT_PASS`** — booted twice from `D:\REMU Standalone Test Café` (`24.77s` / `22.66s`), persisted `ZIP_PERSIST_OK`, clean shutdowns `rc=0`.
- **Effective runtime config API (`status --json`):** Now exposes both saved `instance.cfg` fields and live `effective` runtime settings (`null` when stopped).
- **Accelerated ballooning:** Intentionally blocked (`accelerated ballooning requires durable GPU pins`) pending full durable pinning of native `gfxstream` FFI paths.

## Remaining Deferrals (Non-blocking for v1.0 Integration)

- Live Android Quick Boot / full VM snapshots (`REMUSNP1` header format complete; `gfxstream` blocked).
- ARM64 binary translation (`INSTALL_FAILED_NO_MATCHING_ABIS` returned cleanly).
- Live Windows Media Foundation host webcam injection.
- Sparse CoW overlays for writable per-instance disks.
- Occasional early PIT calibration fallback to `refined-jiffies` under heavy concurrent VM load.

See [FEATURE_VERIFICATION_MATRIX.md](FEATURE_VERIFICATION_MATRIX.md), [KNOWN_ISSUES.md](KNOWN_ISSUES.md), [FINAL_BENCHMARK_REPORT.md](FINAL_BENCHMARK_REPORT.md), [RELEASE_ARTIFACT_MANIFEST.md](RELEASE_ARTIFACT_MANIFEST.md), and [RUST_STUDIO_INTEGRATION.md](RUST_STUDIO_INTEGRATION.md).


## Phase 18D Standalone Beta Checkpoint (2026-12-29)

- **Decision:** **READY FOR STANDALONE BETA** (clean-host competitive benchmark deferred until `vodka.exe` is idle).
- **Verified baseline:** `637 passed, 0 failed, 10 ignored` (default & `--features gfxstream`), `cargo fmt`, strict `clippy -D warnings`, `dist/remu-sw-p18.zip` (`1,057,453 B`), `dist/remu-gfx-p18.zip` (`1,205,655 B`) — both live-booted from clean Unicode/space paths.
- **Low-end `1 vCPU / 1536 MiB / 576x1280 / software-2d`:** Functional pass (`46.3 s` boot, `SELinux Enforcing`, `encrypted`, APK install `7.303 s`, input tap, PNG screenshot, persistence marker, `shutdown synced (115 ms)`).
- **Dual GPU verified:** NVIDIA RTX 5070 Ti (`Vulkan 1.4.357`) and AMD Radeon 890M (`Vulkan 1.3.302`) via dynamic registry ICD discovery + `software-2d` fallback.
- **Deferred clean-host benchmark command:** `.\scripts\run-clean-host-benchmark.ps1 -All -Resume` (smoke-tested with `-CheckOnly`).
- **Details:** See `FINAL_OPTIMIZATION_AND_QUALIFICATION_REPORT.md` and `PERFORMANCE_REGRESSION_REPORT.md`.


## Phase 20 Final Release Qualification (`p20`, 2026-12-29)
- **Decision:** **READY FOR STANDALONE RELEASE (`p20`) AND RUST STUDIO INTEGRATION.**
- **Gates:** `fmt`, strict `clippy -D warnings` (both configs), **`639 passed, 0 failed, 10 ignored`** (both default & `--features gfxstream`).
- **Clean-host 3-rep competitive benchmark (`cpu=4.8%`, `free=18,189 MiB`):**
  - SW: **`29.03 s`** boot (**−38.6%**), **`79.35%`** active CPU (**−72.5%**), **`2,095.03 MiB`** priv commit (**−40.0%**), **`7`** threads (**−96.9%**), **`~61 FPS` / `1.22%` jank / `30 ms` P95**, **`0.515 s`** shutdown (**−61.2%**).
  - GFX: **`22.23 s`** boot (**−58.2%**), **`~59.1 FPS` / `5.07%` jank / `44 ms` P95**, **`71`** threads (**−54.9%**), **`0.766 s`** shutdown (**−65.4%**).
- **Artifacts:** `target/p20/{sw,gfx}.exe`, `dist/remu-{sw,gfx}-p20.zip` (both live-booted from clean Unicode/space paths; `p18` preserved as fallback; `target/release/remu.exe` restored to default software `p20`).
- **Full report:** `FINAL_ENGINE_QUALIFICATION_REPORT.md`.


## Phase 20B Evidence Closure (2026-12-29)
- **All 12/12 benchmark runs now valid (`n=3` per config):** `official_sw_r3_a1` and `official_gfx_r3_a2` completed (`summary_n3.json`); original `r3` failures (`rc=1073741845`) preserved.
- **Included `active_cpu` & `cpu_ms_per_frame`:** SW `79.35%` (**−72.0%**) / `13.01 ms/frame` (**−74.4%**); GFX `121.16%` (**+94.0%**) / `20.77 ms/frame` (**+91.2%**).
- **Simultaneous `p20` multi-instance (`mi_sw` + `mi_gfx`) + 256 KiB storage SHA-256 + `SurfaceFlinger` stability:** **PASS** (`rc=0`, `sf_stable=true`, `blk_sha_match=OK`).
- **`NativeWindow` presentation:** Explicitly **deferred** (not a verified production feature).
- All `p20` and `p18` SHA-256 hashes verified bit-for-bit.
