# Compatibility

Compatibility is reported in explicit tiers. A skipped project is not a
success.

## Current state

| Tier | Scope | State |
|---|---|---|
| 0 | Deterministic local fixtures (`fixtures/demo-app`, `modules-app`, `variants-app`) | Executed by `compatibility/run.ps1` (fast suites + per-fixture inventory). |
| 1 | 10 pinned public Android projects | Harness executable (`run.ps1 --tier 1`); ten pins in the manifest. Not executed: every project is blocked on a missing prepared checkout (see `compatibility/TIER-1-PLAN.md`). |
| 2 | 25 projects | Not started. |
| 3 | 50 projects | Not started. |
| 4 | 100 projects | Not started. |
| 5 | 250+ projects | Not started. |

## Verified surface (2026-12-21)

Latest gates on Windows at HEAD `fcdad1d` (shared checkout):

- Library suite `cargo test --locked --lib`: **11061 passed, 0 failed**.
- GUI suite `cargo test --locked --test gui`: **102 passed, 0 failed**.
- Release build `cargo build --locked --release`: **PASS**.

The last full-workspace run (2026-12-20, HEAD `6096fa9`) recorded **11175
passed, 0 failed, 6 ignored**, and `scripts/verify.ps1` passed **8/8** steps
there (`check`, `lib`, `gui`, `cli`, `workflow_e2e`, `terminal`, `lsp`,
`subprocess_output`).

These are build and test results for this checkout, not a real-project
compatibility tier. The six ignored tests are the documented real-environment
checks (Android SDK, JDK, warm Gradle cache, authorized device serial).

## Not verified

- A device debug/profiling session: device and emulator rows are recorded in
  [`DEVICE-EVIDENCE.md`](.coding-progress/DEVICE-EVIDENCE.md) (40 PASS, 0 FAIL,
  1 SKIPPED-API28, 9 BLOCKED), but a debug session is not.
- Compose preview rendering (needs an external Kotlin/Compose host).
- Signed packaging (the packaging output is an unsigned candidate; no signing
  credentials exist).
- Linux and macOS.
- Compatibility tiers 1-5: no pinned real project has been executed.

## What gets recorded per project

Revision, environment (JDK/SDK/Gradle), baseline build result with the
project's own wrapper, import, sync, indexing completeness, navigation,
semantic edits, unit tests, build, artifact lookup, deployment, debugging,
performance and stability. Every applicable operation gets one of: `pass`,
`partial`, `failed`, `blocked`, `untested`, `n/a`. Upstream build failures are
kept separate from IDE regressions.

## Requirements for a real-project run

- A JDK, Android SDK and warm Gradle cache.
- Network access for dependencies (or a pre-populated cache).
- An authorized device/emulator for deployment and debugging rows.
- Disposable checkouts with no personal credentials.

## Reproducing the fixture tier

The compatibility laboratory harness lives in `compatibility/`:

```powershell
# Print the plan without executing anything.
powershell -ExecutionPolicy Bypass -File compatibility\run.ps1 --dry-run

# Run tier 0 (deterministic fixtures); child windows stay hidden.
powershell -ExecutionPolicy Bypass -File compatibility\run.ps1 --tier 0
```

`--tier` defaults to `0`. `compatibility/manifest.json` lists the fixtures
(`fixtures/demo-app`, `modules-app`, `variants-app`) and the pinned real
projects (currently none). Every real run writes
`compatibility/results.json`.

Tier 0 executes the fast harness suites once:

```powershell
cargo test --locked --test workflow_e2e
cargo test --locked --test gui
```

`cargo test --locked --lib` is deliberately not part of the harness: it is too
large to run for every fixture. Per fixture, the harness records the Android
file inventory (`.kt`/`.java`/`.xml` counts, excluding generated `build`,
`.gradle` and `.idea` directories) as the import-level check. Import/sync runs a
hidden Gradle configuration check (`gradlew.bat --quiet projects`) only when a
Gradle wrapper and an Android SDK are present; otherwise it is `blocked` with
the reason. Unit tests are `n/a` while a fixture has no Android test sources,
build is `untested` in the fast tier, and deployment is `blocked` without a
device.

Real-Gradle proofs are `#[ignore]`d by default; all four passed on 2026-12-21
([`.coding-progress/REAL-TOOLCHAIN-REPORT.md`](.coding-progress/REAL-TOOLCHAIN-REPORT.md)):

```powershell
cargo test --test real_build -- --ignored --nocapture
cargo test --test real_sync -- --ignored --nocapture
cargo test --test real_variants -- --ignored --nocapture
```

## Adding a pinned real project

Add one entry to the `realProjects` array in `compatibility/manifest.json`:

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

Rules:

- Pin `revision` to a commit or tag. Never point the harness at a moving
  branch.
- Fill in `requirements` with what the project needs (JDK, SDK platform,
  Gradle, device) before it can be judged.
- `checkout` is optional and points at a checkout you prepared yourself. The
  harness never clones or checks out a repository.
- Never add a result by hand. Results come from a run.

Tier 1 (`run.ps1 --tier 1`) executes this list: it verifies the pinned
revision, JDK, SDK platform and Gradle wrapper, then runs the baseline wrapper
build, `rstudio open`, Gradle configuration/inventory, `rstudio build`, unit
tests when test sources exist, and deployment. Navigation stays `untested`
(no headless navigation check is scripted). Missing checkouts are `blocked`
with the expected path and revision; the harness never clones. Tiers 2 and
above exit with "not implemented". See `compatibility/TIER-1-PLAN.md` for the
ten pins, candidate toolchain requirements and exact unblock steps.

## How results are recorded

`compatibility/results.json` is written by `compatibility/run.ps1`:

- `checks`: the shared tier-0 suites (`workflow_e2e`, `gui`) with command,
  outcome, exit code, duration and the parsed test summary.
- `projects`: one entry per manifest project, each with one entry per operation
  (`importSync`, `unitTests`, `build`, `deployment` in tier 0;
  `baselineBuild`, `rustStudioImport`, `sync`, `build`, `unitTests`,
  `navigation`, `deployment` in tier 1) plus a `details` object for measured
  evidence (inventory counts, Gradle command and exit code, device list, and
  for tier 1 the verified revision, toolchain, Gradle wrapper version and
  timings).
- `summary`: counts per outcome for operations and checks.

Every operation uses exactly one outcome: `pass`, `partial`, `failed`,
`blocked`, `untested` or `n/a`. A project is never marked `pass` for an
operation that did not execute. `blocked` means the environment prevented the
operation (no SDK, no device); `untested` means it could run but the harness
does not run it yet; `n/a` means it does not apply. A blocked project is not a
success. The script exits `1` when any check or operation is `failed`.

## Known limitations

- Windows-first: Linux and macOS workflows are untested.
- Compose preview rendering needs an external Kotlin/Compose host; without it
  the preview features report a blocked state instead of rendering.
- Debugging and profiling need a running device session; device rows are
  recorded in [`DEVICE-EVIDENCE.md`](.coding-progress/DEVICE-EVIDENCE.md) but a
  debug session is not.
