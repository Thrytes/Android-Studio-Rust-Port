# Compatibility laboratory

The lab answers "does Rust Studio work on real Android projects?" with recorded
evidence instead of guesses. `compatibility/run.ps1` reads
`compatibility/manifest.json`, exercises one tier and writes
`compatibility/results.json`. `COMPATIBILITY.md` at the repository root holds
the tier overview; this file documents the harness itself.

A skipped project is never a success: an operation only counts as `pass` when
it actually ran and passed.

## Tiers

- **Tier 0 - deterministic local fixtures** (executable today). Runs the fast
  harness suites once (`cargo test --locked --test workflow_e2e` and
  `cargo test --locked --test gui`), records an Android file inventory for each
  fixture (`.kt`/`.java`/`.xml`, excluding `build`, `.gradle` and `.idea`), and
  runs a hidden Gradle configuration check (`gradlew.bat --quiet projects`)
  when the fixture has a Gradle wrapper and an Android SDK is found.
  Deployment builds or reuses a fixture debug APK and, with exactly one
  connected device, installs it (`adb install -r`), verifies the package,
  launches the launcher activity and verifies it in `dumpsys activity`. It is
  `untested` without a device and `pass` only when install and launch are both
  verified.
- **Tier 1 - pinned real projects** (executable). Runs the ten entries in
  `realProjects` from the manifest. The harness never clones: a missing
  `checkout` records every row as `blocked` with the missing path and pinned
  revision. For a prepared checkout it verifies the pinned revision (`git
  rev-parse HEAD`), JDK, SDK platform, Gradle wrapper and version, then runs
  baseline `gradlew.bat --quiet assembleDebug`, `rustStudioImport` (`rstudio
  open --project <dir> --json`), `sync` (`gradlew.bat --quiet projects` plus
  inventory), `build` (`rstudio build --project <dir> --task assembleDebug`),
  `unitTests` (`gradlew.bat --quiet testDebugUnitTest` when `src/test` or
  `src/androidTest` sources exist), `navigation` (`untested`: no headless
  navigation check is scripted) and `deployment` (the shared deployment
  path). Rows that need `rstudio.exe` are `blocked` when the binary is not
  built. The plan, pins and exact blocked prerequisites are in
  `compatibility/TIER-1-PLAN.md`.
- **Tiers 2 and up** are not implemented; asking for them exits with code 2.
  The tier plan (10, 25, 50, 100, 250+ projects) is in `COMPATIBILITY.md`.

Every child process (cargo, Gradle, adb, test binaries) is started with
`Start-Process -WindowStyle Hidden`; the harness never opens a window.

## Running

```powershell
# Print the plan without executing anything (writes nothing).
powershell -ExecutionPolicy Bypass -File compatibility\run.ps1 --dry-run

# Run tier 0 (the default tier). This rewrites results.json.
powershell -ExecutionPolicy Bypass -File compatibility\run.ps1 --tier 0
```

`--tier N` and `--dry-run` are the documented forms; the parser also accepts
`-Tier N`, `-DryRun` and `--tier=N`. Running without `--dry-run` is not free:
it executes the fast suites and Gradle checks and overwrites
`compatibility/results.json`.

Exit codes as the script actually behaves (verified by running it):

| Code | Meaning |
|---|---|
| `0` | The run completed and no operation or check ended `failed`. Also the exit code of every `--dry-run`. |
| `1` | At least one operation or check ended `failed`. |
| `2` | Usage error (unknown argument, `--tier` without a numeric value) or the requested tier is not implemented (`--tier 2` and above). |

Note that `blocked`, `untested` and `n/a` do **not** make the exit code 1: a
run can exit 0 while whole operations never executed. Read the matrix, not
just the exit code.

## Outcomes

Every project operation and every harness check gets exactly one outcome from
`$script:AllowedOutcomes`:

| Outcome | Meaning |
|---|---|
| `pass` | Ran and passed. |
| `partial` | Ran with usable results but something was incomplete. |
| `failed` | Ran and failed (or a required input was broken). |
| `blocked` | The environment prevented it (no Gradle wrapper, no SDK, no device). |
| `untested` | It could run, but this tier does not run it yet. |
| `n/a` | It does not apply (for example unit tests in a fixture without test sources). |

Only `pass` is a success. A project with `blocked`, `untested` or `n/a`
operations is not a passing project.

## Adding a pinned real project

Add one entry to the `realProjects` array in `compatibility/manifest.json`.
The schema is declared by `realProjectSchema` in that file; a concrete entry
looks like:

```json
{
  "name": "some-app",
  "url": "https://github.com/example/some-app",
  "revision": "<pinned commit hash or tag>",
  "requirements": {
    "jdk": "17",
    "androidSdk": "android-35",
    "gradle": "wrapper",
    "device": true
  },
  "checkout": "D:\\checkouts\\some-app"
}
```

Fields: `name` (unique), `url` (public repository), `revision` (pinned commit
or tag - never a moving branch), `requirements` (`jdk`, `androidSdk`,
`gradle` = `wrapper` or a pinned version, `device` when deployment/debugging
rows need one), and the optional `checkout` (a prepared local checkout).

Requirements and trust rules:

- **Disk:** a disposable checkout per project, plus Gradle caches and build
  outputs; tier sizes go up to 250+ projects.
- **Network:** dependency downloads, or a pre-populated Gradle/Android cache.
- **Toolchain:** a JDK, the Android SDK and a warm Gradle cache; an authorized
  device/emulator for deployment and debugging rows.
- **Trust:** use public projects and throwaway checkouts with no personal
  credentials. The harness never clones or checks out anything itself - you
  prepare `checkout`.
- Never hand-write a result: results come from a run.

## Reading results.json

`compatibility/run.ps1` writes `compatibility/results.json` (there is no
separate generated file; the project x operation matrix is inside it):

- `generatedAt`, `tier`, `tierName` - when and which tier produced the run.
- `environment` - OS, PowerShell, Android SDK, `JAVA_HOME`, adb path and
  attached devices, cargo path.
- `checks[]` - the shared tier-0 suites (`workflow_e2e`, `gui`) with command,
  outcome, reason, exit code, duration, parsed test summary and output tail.
- `projects[]` - one entry per manifest project (`name`, `kind`, `path`) with
  `operations`: tier 0 uses `importSync`, `unitTests`, `build`, `deployment`;
  tier 1 uses `baselineBuild`, `rustStudioImport`, `sync`, `build`,
  `unitTests`, `navigation`, `deployment` and adds `revision` and `details`
  (`checkout`, `checkoutRevision`, `pinnedCommit`, `gradleWrapperVersion`,
  `toolchain`, `inventory`, `timings`). Each operation has `outcome`, `reason`
  and optional `details` (inventory counts, Gradle command/exit code/stdout
  tail; deployment adds adb path, device serial, API level,
  APK/package/launcher activity and one `steps[]` entry per
  install/verify/launch/cleanup command with its status and output tail).
- `summary` - counts per outcome for operations and checks.

## Checked-in results (tier-0 snapshot)

Current state (2026-12-21, exit code 1): harness checks passed -
`workflow_e2e` 12 tests and `gui` 69 tests - but all 3 fixture deployments
failed at `adb install -r` with `INSTALL_FAILED_USER_RESTRICTED: Install
canceled by user` (MIUI blocks USB installs until "Install via USB" is enabled
in Developer options). Import/sync passed for all 3 fixtures, unit tests are
`n/a` and build is `untested`. The device is API 28, so newer-API checks are
skipped, never passed, when real tiers run.

From the checked-in `compatibility/results.json` (tier 0, generated
`2026-12-21T14:04:20Z`; rerun the lab rather than reading these counts as
current):

- The fixture tier ran over `demo-app`, `modules-app` and `variants-app`.
- Checks: `workflow_e2e` passed (12 tests) and `gui` passed (69 tests).
- Operations: `pass` 3 (`importSync` per fixture), `failed` 3 (deployment),
  `untested` 3 (build), `n/a` 3 (unit tests), no `blocked` and no `partial`.
- Deployment: each project built or reused a debug APK, then
  `adb install -r` was refused by the device; the adb output is kept in
  `details.steps`. A pass requires both install and launch verification, and
  API-gated steps are recorded as `skipped-for-api`, never `pass`.
  The app is uninstalled after a pass and left installed after a failure.
- Tier 1 now has ten pinned public projects in the manifest, but no
  checkout exists on this machine and the harness never clones. A tier-1 run
  on 2026-12-26 recorded all rows blocked on the missing checkouts (see
  `TIER-1-PLAN.md`); no public project has been executed. Deployment is
  `untested` without a device and `pass`/`failed` with one.
