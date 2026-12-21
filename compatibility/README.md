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
  Deployment is `blocked` without a connected device.
- **Real-project tiers (1 and up)** are planned: the manifest describes pinned
  public projects, but `run.ps1` does not execute them yet. Asking for any tier
  other than 0 exits with code 2. The tier plan (10, 25, 50, 100, 250+
  projects) is in `COMPATIBILITY.md`.

Every child process (cargo, Gradle, test binaries) is started with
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
| `2` | Usage error (unknown argument, `--tier` without a numeric value) or the requested tier is not implemented (`--tier 1` and above in this scaffold). |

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
  `operations`: `importSync`, `unitTests`, `build`, `deployment`. Each
  operation has `outcome`, `reason` and optional `details` (inventory counts,
  Gradle command/exit code/stdout tail, adb path and device list).
- `summary` - counts per outcome for operations and checks.

## Checked-in results (tier-0 snapshot)

From the checked-in `compatibility/results.json` (tier 0, generated
`2026-12-17T15:47:02Z`; the suites have grown since - the GUI suite is now 67
tests - so rerun the lab rather than reading these counts as current):

- The fixture tier ran over `demo-app`, `modules-app` and `variants-app`.
- Checks: `workflow_e2e` passed (12 tests) and `gui` passed (44 tests).
- Operations: `pass` 3 (`importSync` per fixture), `blocked` 3 (deployment -
  no connected device), `untested` 3 (build), `n/a` 3 (unit tests), no
  `partial` and no `failed`.
- Real tiers are not implemented: `realProjects` is empty and `--tier 1` (or
  higher) exits 2. Deployment stays blocked without a device.
