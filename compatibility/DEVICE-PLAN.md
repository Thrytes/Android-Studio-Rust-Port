# Device plan for compatibility tiers 1-5

Date: 2026-12-21

Tiers 1-5 share one per-project check set; the tier only changes the project
count (10, 25, 50, 100, 250+). Today `compatibility/run.ps1` executes tier 0
only: `--tier 1` and above exit `2`, and `realProjects` in
`compatibility/manifest.json` is empty. So no tier 1-5 check can pass yet,
device or not.

## Device

| Field | Value |
| --- | --- |
| adb serial | `dea7de7b7d29` (Redmi 6A, Xiaomi) |
| Android / API | Android 9 / **API 28** |
| ABIs | `armeabi-v7a,armeabi` - 32-bit only |
| Screen | 720x1440 @ 320 dpi |
| Connection | USB, single physical device |

The harness resolves adb from the Android SDK
(`...\Android\Sdk\platform-tools\adb.exe`). The scrcpy-bundled adb shares the
same adb server, but keep one adb version on PATH to avoid server restarts.

## Classes

- `device` - provable on the Redmi 6A as it is (an APK or test fixture may
  still be needed).
- `fixture` - needs a project fixture/checkout added; the device does not
  block it (host-side check).
- `newer API` - API 28 is too old; skipped, never passed.
- `other device/profile` - one 32-bit API 28 phone cannot prove it.

## Check matrix (same for tiers 1-5)

| Check | Class | What proves it |
| --- | --- | --- |
| Revision pinning | `fixture` | Prepared checkout at a pinned commit/tag. |
| Environment (JDK/SDK/Gradle) | `fixture` | Host probe; already available here. |
| Baseline build with project wrapper | `fixture` | One project with `gradlew.bat`. |
| Import | `fixture` | Harness opens the project. |
| Sync | `fixture` | Gradle sync completes. |
| Indexing completeness | `fixture` | Index covers a real project's sources. |
| Navigation | `fixture` | Go-to-definition / find usages on real code. |
| Semantic edits | `fixture` | Rename / refactor on real code. |
| Unit tests (JVM) | `fixture` | Fixture with `src/test` sources. |
| Build | `fixture` | Gradle assemble of a fixture. |
| Artifact lookup | `fixture` | Locate the produced APK. |
| Deployment (install + launch) | `device` | Build a fixture APK and `adb install`/`am start` on `dea7de7b7d29`. MIUI currently refuses adb installs (`INSTALL_FAILED_USER_RESTRICTED`) until "Install via USB" is enabled in Developer options. |
| Debugging (JDWP attach, breakpoints) | `device` | Debug APK + attach; Java debugging works on API 28. |
| Logcat capture | `device` | `adb logcat` read from the phone. |
| Performance (basic cpu/mem/heap) | `device` | `dumpsys` / heap dump on API 28. |
| Stability (reconnect, long run) | `device` | USB reconnect and a sustained session. |
| Screenshot / screen record | `device` | `screencap` / `screenrecord` on API 28. |
| Input injection | `device` | `adb shell input` events on the phone. |
| Mirroring (scrcpy) | `device` | Already hardware-verified with scrcpy 5.0.1. |
| Wireless pairing / QR | `newer API` | Needs Android 11 (API 30); the Redmi is Android 9. |
| Newer-API runtime behavior | `newer API` | Scoped storage (29+), dynamic color (31+), notification permission / per-app language / predictive back (33+). |
| Multi-device, bounded concurrency | `other device/profile` | A second device or emulator. |
| 64-bit / arm64 install | `other device/profile` | This phone is 32-bit only. |
| Other form factors (tablet, foldable, density, rotation) | `other device/profile` | Different screen profile. |
| Emulator lifecycle rows | `other device/profile` | Emulator profile (an AVD exists, none attached). |

Counts: `fixture` 11, `device` 8, `newer API` 2, `other device/profile` 4
(25 checks).

## API 28 rule

API 28 means newer-API checks are **skipped, never passed**. `results.json`
has no `skipped` outcome, so record them as `untested` (or `n/a`) with the
reason `requires API <N>, device is API 28`. A missing feature must never be
counted as success.

## What to run next

1. Add one pinned project to `realProjects` with a prepared checkout, then
   extend `run.ps1` to execute tier 1 (it currently exits `2`).
2. Build a fixture APK (`gradlew.bat assembleDebug`) and add an install/launch
   row. Deployment is `untested` today even with the device; it becomes a real
   `pass` only once the harness installs and launches on `dea7de7b7d29`.
   The current blocker is MIUI: enable Developer options -> "Install via USB"
   (the harness already records the refusal as `failed`, never `pass`).
3. Checks that can pass on this device first: deployment, launch, logcat,
   screenshot, input, mirroring, debugger attach, basic performance/stability.
4. Keep wireless pairing and newer-API behavior `untested` until an
   Android 11+/13+ device or emulator is available.
5. Use the existing x86_64 AVD (or a second phone) for arm64, tablet,
   multi-device and emulator rows.
