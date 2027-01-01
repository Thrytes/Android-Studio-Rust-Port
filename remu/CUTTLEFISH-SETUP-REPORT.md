# REMU Cuttlefish setup and verification report

Date: 2026-12-30  
Project: `D:\PROJECTS\ANDROID STUDIO RUST PORT`  
Scope: reuse existing Cuttlefish guest artifacts, verify boot/ADB/app lifecycle through REMU and Rust Studio MCP, measure performance, and compare with previous benchmarks. No emulator source, Dart/Flutter, shared host or native plugin source was changed; no commit or push.

## 1. Result

**PASS: a Cuttlefish Android guest boots in REMU, becomes usable through Rust Studio's MCP device tools, and installs and launches the sample Android app.**

- `remu/target/release/remu.exe start --headless --control-stdin --adb-port 15555 --timeout 150` booted to `sys.boot_completed=1` in **32.651 s median** (3/3 valid runs; range 32.593–32.704 s).
- Guest: Android **17 / API 37**, build `CP4A.261205.010` / **17174557**, fingerprint `generic/aosp_cf_x86_64_only_phone/vsoc_x86_64_only:17/CP4A.261205.010/17174557:userdebug/test-keys`, kernel `6.12.123`, ABI `x86_64`.
- `SELinux Enforcing`, `ro.adb.secure=1`, `ro.crypto.state=encrypted` (`file`), display **720x1600 @ 320 dpi**, authenticated ADB over `127.0.0.1:15555`.
- Fixture APK `dev.rstudio.fixture.free` (`dev.rstudio.fixture.free/dev.rstudio.fixture.MainActivity`) installs, launches, renders changed screenshots, emits logcat, force-stops, and REMU exits cleanly (`result SUCCESS`, `cleanup released`, `shutdown synced`, `rc=0`).
- MCP verification (`rstudio mcp` v0.2.0): all device/app/logcat checks passed; see section 5.

## 2. Guest image version and source

- Version: Cuttlefish Android **17 (API 37)**, build **17174557**, package `aosp_cf_x86_64_only_phone`, release identifier `CP4A.261205.010`, `userdebug`/test-keys.
- Source: **existing local artifacts** in the project; no download was performed.
  - `remu/guest/android/images/cuttlefish-17174557/aosp_cf_x86_64_only_phone-img-17174557.zip` (1.3 GB archive)
  - extracted work images under `remu/guest/android/images/cuttlefish-17174557/work/`
  - kernel `remu/guest/android/artifacts/bzImage`
- No published manifest or checksum file was found under `remu/guest/android/` (searched manifest/sha/checksum names); therefore published checksums were **not verified**. The local files are pre-existing and were reused as-is. `remu/README.md` references a missing `work/boot-cutf.ps1`; the supported `remu start` command was used instead (see section 7).

## 3. Installation location and required files

Guest images remain outside tracked source image directories, in `remu/guest/android/`:

| Required file | Location | Size |
|---|---|---:|
| Kernel | `remu/guest/android/artifacts/bzImage` | 15,815,680 B (~16 MB) |
| ADB ramdisk | `remu/guest/android/images/cuttlefish-17174557/work/ramdisk-adb.cpio` | ~40 MB |
| Super image | `.../cuttlefish-17174557/work/super_gpt.img` | ~8.1 GB |
| Aux GPT | `.../cuttlefish-17174557/work/aux_gpt.img` | ~81 MB |
| Metadata | `.../cuttlefish-17174557/work/metadata.img` | ~64 MB |
| Userdata | `.../cuttlefish-17174557/work/userdata.img` | ~2.0 GB |

Additional work files present but not all required by the headless command: `ramdisk-cutf.cpio` (~40 MB), `init_boot.cpio`/`.lz4` (~6.2/3.2 MB), `vendor_boot.cpio`/`.lz4` (~45/20 MB). Running the guest updates `userdata.img`, `metadata.img` and `aux_gpt.img` in place; existing user data was preserved and the fixture app remains installed in the guest userdata. No virtual devices were deleted or recreated.

## 4. Exact launch instructions

From the `remu/` directory (relative guest paths require this working directory):

```powershell
cd "D:\PROJECTS\ANDROID STUDIO RUST PORT\remu"
.\target\release\remu.exe start --headless --control-stdin --adb-port 15555 --timeout 150
```

In another shell:

```powershell
$adb = "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe"
& $adb connect 127.0.0.1:15555
& $adb -s 127.0.0.1:15555 shell getprop sys.boot_completed      # expect 1
& $adb -s 127.0.0.1:15555 shell getprop ro.build.version.release # expect 17
& $adb -s 127.0.0.1:15555 shell wm size                          # Physical size: 720x1600
& $adb -s 127.0.0.1:15555 install -r ..\fixtures\demo-app\app\build\outputs\apk\free\debug\app-free-debug.apk
& $adb -s 127.0.0.1:15555 shell am start -W -n dev.rstudio.fixture.free/dev.rstudio.fixture.MainActivity
& $adb -s 127.0.0.1:15555 shell am force-stop dev.rstudio.fixture.free
& $adb -s 127.0.0.1:15555 logcat -d -t 20
```

Clean shutdown: with `--control-stdin`, send a byte/newline and close stdin (the verification script writes `b"\n"` then closes stdin). In an interactive terminal, use the script below rather than killing the process; cooperative shutdown prints `shutdown synced (... ms)`, `result SUCCESS`, `cleanup released`, and exits 0. Use `--timeout` of at least 120–150 s; a prior 45 s headless run timed out before boot completion.

Reproduction scripts (new, standalone):

```powershell
python remu\scripts\verify-cuttlefish.py --runs 3 --settle 60 --out remu\CUTTLEFISH-BENCH.json
python remu\scripts\verify-mcp-device.py
```

## 5. Boot verification results

Three valid benchmark runs (headless, software-2d, 1 vCPU, 2048 MiB, 60 s settle, 10 s idle sample), saved in `remu/CUTTLEFISH-BENCH.json`:

| Check | Run 1 | Run 2 | Run 3 | Result |
|---|---:|---:|---:|---|
| Cold boot to `sys.boot_completed=1` (s) | 32.651 | 32.704 | 32.593 | PASS, median 32.651 |
| Device properties | Android 17 / API 37, build 17174557 | same | same | PASS |
| Security | Enforcing, secure ADB, encrypted | same | same | PASS |
| Display | 720x1600 @ 320 dpi | same | same | PASS |
| Logcat before launch (bytes) | 2640 | >0 | >0 | PASS |
| Screenshot before (B) | 7904 | 13240 | 7904 | PASS, valid 720x1600 PNG |
| APK install `adb install -r` (s) | 0.358 | 0.341 | 0.413 | PASS, `Success`, median 0.358 |
| App launch `am start -W` WaitTime (ms) | 3146 | 3138 | 3105 | PASS, median 3138; UI wall median 3.232 s |
| App PID after launch | 2968 | present | present | PASS |
| Logcat after launch (bytes) | 68432; 31 package lines | >0 | >0 | PASS |
| Screenshot after (B) | 766370 | 766716 | 768380 | PASS, display changed in all 3 |
| App force-stop (`pidof` empty) | true | true | true | PASS |
| Shutdown requested → process exit (s) | 0.518 | 0.405 | 0.452 | PASS, median 0.452 |
| REMU summary markers | `result SUCCESS`, synced, cleanup released, rc 0 | same | same | PASS |

Screenshots are saved as `remu/target-cuttlefish-shot-{0,1}-{before,after}.png` (720x1600). The first single-run validation's screenshots were overwritten when the two-run batch reused the same filenames; the saved pairs correspond to the batch runs, while measurements for all three runs remain in `remu/CUTTLEFISH-BENCH.json`. Log files: `remu/cuttlefish-run-*.log`, `remu/cuttlefish-run-*-logcat.txt`.

## 6. Rust Studio and MCP integration results

`target/release/rstudio.exe mcp` (server `rstudio` 0.2.0) was driven over newline JSON-RPC against live REMU on port 15555. Full structured result: `remu/CUTTLEFISH-MCP-VERIFY.json`; script: `remu/scripts/verify-mcp-device.py`; REMU log: `remu/cuttlefish-mcp-remu.log`.

| MCP tool / check | Actual result |
|---|---|
| Boot for MCP run | `sys.boot_completed=1` in 31.496 s |
| `device_list` (`details: true`) | 1 device: `127.0.0.1:15555`, state **online**, model `Cuttlefish x86 64 phone 64 bit only`, Android 17 / API 37, 136.3 ms |
| `device_get_info` | booted `true`, Android 17 / API 37, `x86_64`, manufacturer Google, 135.9 ms |
| `emulator_list` | SDK emulator found; 2 AVDs listed (`Pixel_10a`, `Pixel_API`, neither running), 122.2 ms |
| `app_install` | installed `dev.rstudio.fixture.free` from fixture APK, 9,172.7 ms (MCP path; direct `adb install` in benchmark was 0.358 s) |
| `app_launch` | launched `dev.rstudio.fixture.free/dev.rstudio.fixture.MainActivity`, PID 2043, 404.9 ms |
| `logcat_start` / `logcat_read` / `logcat_stop` | logcat session `logcat1`; 38 lines read, `next_cursor=40`, 2.5 ms read, stop 15.2 ms |
| `app_stop` | stopped package, PID gone after stop, 554.1 ms |
| MCP process memory while device connected | before calls: WS 4.55 MiB / private 0.79 MiB; after calls: WS 6.19 MiB / private 1.66 MiB; peak WS 9.95 MiB |
| Clean REMU shutdown | `shutdown synced`, `cleanup released`, `rc=0` |

Interpretation and limits:

- Device discovery/name/status, explicit `serial` selection as deployment target, APK install, launch, stop, logcat and MCP device operations all worked over MCP.
- **`kind` is reported as `physical` for `127.0.0.1:15555`** even though it is the REMU emulator. The host code classifies by `serial.starts_with("emulator-")`; this is a display/classification defect, not a functional blocker. Proposed fix for the host owner: classify loopback REMU serials (`127.0.0.1:<port>`) as emulator in `src/mcp/tools_device.rs` / `src/devices.rs`.
- **GUI deployment-target selection was not exercised**; only headless MCP explicit-serial selection was verified. GUI IDE memory with the emulator connected is therefore **not measured**; the table reports headless MCP process memory only.
- MCP `app_install` took 9.17 s versus 0.358 s for direct `adb install -r` in the benchmark. The cause was not investigated; candidate: different install invocation/streaming or first-run overhead in `crate::adb::install`. Not a failure; record for follow-up.

## 7. Performance benchmark and comparison with previous benchmarks

### Current host and methodology

- Host: Windows 11 `10.0.26300`, **AMD Ryzen 5 5500GT (6 cores / 12 logical CPUs)**, 15.3 GiB RAM, Python 3.15.0rc1. This is a **different, smaller host** than the prior signed-off benchmarks (Ryzen AI 9 HX 370, 24 logical CPUs, ~31 GiB RAM).
- Current binary: `remu/target/release/remu.exe`, 2,110,976 B, SHA-256 `3b5cff5fb196f1dafdef5d9d52c3d817460d79517b5669205dc77c09d63ab393` (matches the 2026-12-29 host audit binary; differs from the `p20` artifact hash `940D6E...` and size 2,114,560 B). `gfxstream_compiled:false`; software-2d path only was measured.
- Method: 3 valid sequential cold boots; `--headless --control-stdin --adb-port 15555/15556 --timeout 150`; 1 vCPU / 2048 MiB / 720x1600 software-2d; wait for `sys.boot_completed=1`; 60 s settle; 10 s process CPU/memory sample (Win32 `GetProcessMemoryInfo`); `adb install -r`; `am start -W`; 2 s wait; force-stop; cooperative stdin shutdown. Emulator process only (no child process tree; ADB server and test driver excluded).
- Prior benchmark definitions differ slightly: prior `p20`/Phase 16F reports used 60 s settle + 30 s idle and 3 runs on the Ryzen AI 9 HX 370 host; current idle window is 10 s and the host is weaker. Comparisons below are **cross-host/build** and not a controlled same-host regression.

### Current measurements (n=3, all valid)

| Metric | Current median | Range / notes |
|---|---:|---|
| Cold boot (s) | **32.651** | 32.593–32.704 |
| Device readiness (`sys.boot_completed=1`) | **32.651 s** | same as cold boot; ADB reached directly |
| APK install (`adb install -r`, s) | **0.358** | 0.341–0.413 |
| App launch (`am start -W` WaitTime, ms) | **3,138** | 3,105–3,146; wall median 3.232 s |
| Graceful shutdown (stdin request → exit, s) | **0.452** | 0.405–0.518 |
| Idle CPU (% of one core) | **13.475%** | 12.325–14.953%; 1.123% of 12-logical host capacity |
| Idle raw working set (MiB) | **2,056.62** | median of 10 s samples |
| Idle private commit (MiB) | **2,095.25** | peak median 2,095.25 |
| Warm boot / snapshot resume | **not supported / not measured** | no snapshot workflow |

### Comparison with previous REMU benchmarks

| Metric | Current (new Cuttlefish run, n=3) | Prior `p20` software (n=3) | Phase 16F software (n=3) | Current vs `p20` | Current vs 16F |
|---|---:|---:|---:|---:|---:|
| Cold boot (s) | 32.651 | 29.03 [23.66–35.22] | 36.359 [33.750–36.547] | +3.621 s, **+12.5% slower** | −3.708 s, **−10.2% faster** |
| APK install (s) | 0.358 | 0.203 [0.172–0.328] | 0.266 [0.172–0.422] | +0.155 s, **+76.4% slower** | +0.092 s, **+34.6% slower** |
| Graceful shutdown (s) | 0.452 | 0.515 [0.515–0.516] | 0.515 [0.515–0.516] | −0.063 s, **−12.2% faster** | **−12.2% faster** |
| Idle CPU (% one core) | 13.475 | 8.79 [8.54–10.98] | 12.43 [10.62–12.85] | +4.685 pp, **+53.3% higher** | +1.045 pp, **+8.4% higher** |
| Idle private commit (MiB) | 2,095.25 | 2,095.03 active private | 2,093.98 idle private | +0.22 MiB (+0.01%) | +1.27 MiB (+0.06%) |
| Raw working set (MiB) | 2,056.62 | 2,095.56 active raw WS | 2,093.12 idle raw WS | −38.94 MiB (−1.9%) | −36.50 MiB (−1.7%) |
| Active CPU / HWUI / jank | **not measured in this run** | 79.35% / 734 frames / 1.22% | 84.31% / 491 frames / 23.22% | unavailable here | unavailable here |

Notes:

- The prior **2026-12-29 audit on this same 12-logical-CPU/15.3 GiB host** reported REMU `start --headless --timeout 45` failed with `timeout after 45003 ms` (exit 1) and official `Pixel_API` ADB `unauthorized`. Today the guest boots in ~32.7 s with a 150 s timeout and direct authenticated ADB: the 45 s timeout was too tight for that run, not a permanent boot failure. This is a clear improvement in readiness evidence on the same host class; the prior audit had no successful REMU boot measurement.
- Current cold boot is slightly slower than `p20` and faster than Phase 16F; because host, build hash and timing harness differ (and `p20` range overlaps), do not attribute the difference to one emulator change. APK install is slower than both prior reports; shutdown is slightly faster; memory is effectively unchanged. Idle CPU is higher than both, measured over a shorter 10 s window on a 12-logical host; treat as indicative, not a controlled regression result.
- No current active rendering/HWUI/jank measurement was collected (the current script verifies display change, app launch and logcat; it does not run the old 12 s HWUI probe). Those cells are unavailable, not zero.

### Official Android emulator context

- **No fresh official-emulator measurement was possible/ready in this run.** The 2026-12-29 audit already recorded the local `Pixel_API` AVD as `unauthorized` over ADB; current `emulator_list` shows `Pixel_API` and `Pixel_10a` present but not running. Official comparison is therefore **unavailable** and not claimed.
- Context only from `remu/FINAL_ENGINE_QUALIFICATION_REPORT.md` (`p20`, software, prior host, official Android 14 API 34 image with swap vs REMU Android 17 API 37): official cold boot 45.14 s [37.89–49.36], APK install 0.14 s [0.09–0.16], shutdown 1.59 s [0.83–1.83], idle CPU 10.50% [5.77–11.69], active private commit 3,475.33 MiB. These are prior cross-host/guest-version figures, not today's measurements.

## 8. Remaining issues and proposed fixes

1. **REMU `README.md` references missing `work/boot-cutf.ps1`.** Exact reproduction: `remu/README.md:106` instructs `powershell -File guest\android\images\cuttlefish-17174557\work\boot-cutf.ps1 ...`, but that file is absent in the work directory. Workaround proven here: use `remu.exe start --headless --control-stdin --adb-port 15555 --timeout 150`. Proposed emulator-owner fix: restore the script or update README to the supported `remu start` command. No emulator-owned files were edited.
2. **MCP device kind is wrong for REMU loopback serials.** `device_list`/`device_get_info` return `kind: "physical"` for `127.0.0.1:15555`; host detection only checks `serial.starts_with("emulator-")`. Proposed fix in `src/mcp/tools_device.rs`/`src/devices.rs`: classify `127.0.0.1:<port>` (or known REMU serials) as `emulator`, without changing real physical-device behavior. Not edited here (shared host file).
3. **MCP `app_install` latency (9.17 s) vs direct `adb install -r` (0.36 s).** Both succeeded. Proposed follow-up: inspect `crate::adb::install` invocation/streaming and first-run overhead; not a release blocker.
4. **45 s timeout is too short on this host** for reliable headless verification (prior audit timeout at 45 s; current boot ~32.7 s but process/ADB polling adds time). Use ≥120–150 s for scripts; consider documenting minimum timeout in REMU docs/owner code.
5. **Guest boot log emits `dlkm_loader` SIGABRT** (`Fatal signal 6`, `Check failed: m.LoadListedModules(false) modules from vendor dlkm weren't loaded correctly`) during early boot. It does not prevent `sys.boot_completed=1`, SELinux Enforcing, app install/launch or clean shutdown. Record for guest-image/emulator owner; no image files were changed.
6. **Published checksums unavailable:** no manifest/checksum file found for the local Cuttlefish archive/artifacts; checksum verification against an authorized distribution source remains undone. Images were reused, not downloaded.
7. **Official Android emulator comparison unavailable** (prior `Pixel_API` ADB unauthorized; AVDs not started today).
8. **Not measured:** warm boot/snapshot, active HWUI/jank/CPU, accelerated gfxstream (`gfxstream_compiled:false`), GUI IDE memory with emulator connected, GUI deployment-target selection. Only headless MCP memory was measured.
9. **`kind`/AVD naming:** REMU device has no `avd` name (`avd: null`), and MCP `emulator_list` only lists SDK AVDs; REMU is not listed as an AVD, only via ADB `device_list`. Acceptable for current explicit-serial workflow; document if UI expects an AVD row.

## 9. Reproduction commands

```powershell
# 1. Three-run boot/app benchmark (writes remu/CUTTLEFISH-BENCH.json)
python remu\scripts\verify-cuttlefish.py --runs 3 --settle 60 --out remu\CUTTLEFISH-BENCH.json

# 2. Headless MCP device/app/logcat verification (writes remu/CUTTLEFISH-MCP-VERIFY.json)
python remu\scripts\verify-mcp-device.py

# 3. Manual launch (from remu/)
cd remu
.\target\release\remu.exe start --headless --control-stdin --adb-port 15555 --timeout 150
# then in another shell:
$adb = "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe"
& $adb connect 127.0.0.1:15555
& $adb -s 127.0.0.1:15555 shell getprop sys.boot_completed
```

Evidence files: `remu/CUTTLEFISH-BENCH.json`, `remu/CUTTLEFISH-MCP-VERIFY.json`, `remu/cuttlefish-run-*.log`, `remu/cuttlefish-run-*-logcat.txt`, `remu/cuttlefish-mcp-remu.log`, `remu/target-cuttlefish-shot-*.png`.
