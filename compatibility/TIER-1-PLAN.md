# Tier 1 — ten pinned public Android projects

Tier 1 measures Rust Studio against real Android projects instead of the local
fixtures. This file records the plan, the pinned manifest entries, the exact
missing prerequisites and what the harness runs once a checkout exists.

No tier-1 project has been executed in this checkout. Every row below is
**blocked** on a missing prepared checkout, so no pass is claimed.

## Pinned projects

The pins are stored in `compatibility/manifest.json` (`realProjects`). Revisions
were checked to exist as tags in the upstream repositories. Toolchain
requirements are **candidate estimates** from upstream documentation and
release notes; confirm `jdk`, `compileSdk`/`androidSdk` and the Gradle wrapper
version from the checkout (`gradle.properties`, `build.gradle[.kts]`,
`gradle/wrapper/gradle-wrapper.properties`) and update the manifest before the
first real run. The harness blocks a row when the pinned JDK, SDK platform or
Gradle version does not match the manifest, so a wrong estimate fails safely
and visibly.

| Project | Revision | JDK (candidate) | SDK platform (candidate) | Checkout expected at | State |
|---|---|---|---|---|---|
| TeamNewPipe/NewPipe | `v0.28.1` | 17 | android-35 | `compatibility/checkouts/newpipe` | blocked — checkout missing |
| AntennaPod/AntennaPod | `3.9.0` | 17 | android-36 | `compatibility/checkouts/antennapod` | blocked — checkout missing |
| ankidroid/Anki-Android | `v2.19.3` | 17 | android-35 | `compatibility/checkouts/ankidroid` | blocked — checkout missing |
| bitwarden/android | `v2025.3.0` | 17 | android-35 | `compatibility/checkouts/bitwarden-android` | blocked — checkout missing |
| termux/termux-app | `v0.118.3` | 17 | android-35 | `compatibility/checkouts/termux-app` | blocked — checkout missing |
| Kunzisoft/KeePassDX | `4.6.3` | 17 | android-35 | `compatibility/checkouts/keepassdx` | blocked — checkout missing |
| gsantner/markor | `v2026.10.0` | 17 | android-35 | `compatibility/checkouts/markor` | blocked — checkout missing |
| FossifyOrg/Calendar | `1.12.2` | 17 | android-35 | `compatibility/checkouts/fossify-calendar` | blocked — checkout missing |
| android/nowinandroid | `0.1.1` | 17 | android-35 | `compatibility/checkouts/nowinandroid` | blocked — checkout missing |
| android/compose-samples | `v2024.05.00` | 17 | android-35 | `compatibility/checkouts/compose-samples` | blocked — checkout missing |

Recorded environment on 2026-12-26 (from the working machine):

- `ANDROID_HOME=C:\Users\ADMIN\AppData\Local\Android\Sdk`
- `JAVA_HOME=C:\Program Files\Eclipse Adoptium\jdk-17.0.20.101-hotspot` (JDK 17)
- `adb devices -l`: no device attached
- No checkout directory under `compatibility/checkouts/` exists
- Network clone of the ten upstream repositories was not available in this
  session (and the harness never clones by design)

## Prerequisites to unblock a row

For each project:

1. Clone the public repository into `compatibility/checkouts/<name>` and check
   out the pinned tag (the harness checks `git rev-parse HEAD` against the
   pinned revision). Use a throwaway clone with no personal credentials.
2. Confirm and, when needed, correct `requirements` in the manifest from the
   checkout files:
   - JDK: `org.gradle.java.home` in `gradle.properties`, Java toolchain blocks,
     AGP version (AGP 8.x needs JDK 17; newer AGP needs JDK 21).
   - SDK platform: `compileSdk` in `build.gradle[.kts]` or the version catalog.
   - Gradle: `distributionUrl` in `gradle/wrapper/gradle-wrapper.properties`.
3. Install the required JDK and Android SDK platform (and build-tools) or set
   `JAVA_HOME`/`ANDROID_HOME` to a toolchain that has them.
4. Warm the Gradle cache or allow network access for dependency downloads.
5. Build `rstudio.exe` (`cargo build --locked --release --bin rstudio`) so the
   import and build rows run instead of being blocked.
6. Attach one authorized device or emulator for the deployment row.

## What the harness runs per project

`compatibility/run.ps1 --tier 1` reads the manifest and, per project:

| Row | Command / check | Outcome rules |
|---|---|---|
| checkout | directory exists; `git rev-parse HEAD` equals pinned revision | all rows `blocked` with the missing path/revision when absent or mismatched |
| toolchain | JDK major >= required, SDK `platforms/<androidSdk>` exists, `gradlew.bat` exists, wrapper version matches a pinned Gradle requirement | Gradle rows `blocked` with the exact missing requirement |
| baseline build | hidden `gradlew.bat --quiet assembleDebug` in the checkout | `pass` only when exit 0 and a debug APK exists under `build/outputs/apk`; failures are labelled upstream project failures |
| Rust Studio import | hidden `rstudio open --project <checkout> --json` | `pass` on exit 0; `blocked` when `rstudio.exe` is not built |
| sync | hidden `gradlew.bat --quiet projects` plus Android file inventory | `pass` on exit 0 with a non-empty inventory |
| build | hidden `rstudio build --project <checkout> --task assembleDebug` | `pass` on exit 0; independent of the baseline wrapper row |
| unit tests | hidden `gradlew.bat --quiet testDebugUnitTest` when `src/test`/`src/androidTest` sources exist | `n/a` without test sources; upstream test failures stay separate from Rust Studio |
| navigation | none scripted | `untested` — needs an interactive GUI check, recorded manually |
| deployment | the shared `Invoke-FixtureDeployment` path (build/reuse debug APK, `adb install -r`, package verify, `am start -W`, `dumpsys activity`, uninstall on pass) | `untested` without exactly one device; pass only with install and launch verified |
| performance | `details.timings` (`baselineBuildMs`, `syncMs`, `unitTestsMs`, `rustStudioImportMs`, `rustStudioBuildMs`) and per-row `durationMs` | recorded, not graded |

Every operation carries one of `pass | partial | failed | blocked | untested |
n/a`. A blocked or untested row is never a pass. Upstream failures are
explicitly labelled as upstream in the row reason so they are not confused
with Rust Studio regressions.

## Running

```powershell
# No writes; prints checkout presence, revision state and planned operations.
powershell -ExecutionPolicy Bypass -File compatibility\run.ps1 --tier 1 --dry-run

# Runs tier 1 and rewrites compatibility/results.json.
powershell -ExecutionPolicy Bypass -File compatibility\run.ps1 --tier 1
```

Note: running without `--dry-run` overwrites `compatibility/results.json` with
the tier-1 result, replacing the tier-0 snapshot. Keep a copy of the tier-0
snapshot if both are needed.

## Current tier-1 result

Executed on 2026-12-26 via `run.ps1 --tier 1`; see the `tier-1` block in the
latest results and the handoff `.coding-progress/HANDOFF-RESUME-2026-12-26.md`.
All 10 projects are recorded with `baselineBuild`, `rustStudioImport`, `sync`,
`build`, `unitTests`, `navigation` and `deployment` blocked or untested for the
missing checkout; no row passed.

## Known gaps in the harness

- Navigation is not scripted; it needs a GUI or a future headless navigation
  command.
- Public-project checkouts and network access are external prerequisites; this
  repository does not vendor them.
- The harness does not run Compose preview rendering or debugging sessions;
  those remain separate milestones.
