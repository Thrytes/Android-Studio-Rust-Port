# Compatibility

Compatibility is reported in explicit tiers. A skipped project is not a
success.

## Current state

| Tier | Scope | State |
|---|---|---|
| 0 | Deterministic local fixtures (`fixtures/demo-app`, `modules-app`, `variants-app`) | Exercised by the fast suites and `tests/workflow_e2e.rs`. |
| 1 | 10 pinned public Android projects | Not started. |
| 2 | 25 projects | Not started. |
| 3 | 50 projects | Not started. |
| 4 | 100 projects | Not started. |
| 5 | 250+ projects | Not started. |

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

```powershell
cargo test --locked --test workflow_e2e
cargo test --locked --test gui
cargo test --locked --lib
```

Real-Gradle proofs are `#[ignore]`d until the SDK is available:

```powershell
cargo test --test real_build -- --ignored --nocapture
cargo test --test real_sync -- --ignored --nocapture
cargo test --test real_variants -- --ignored --nocapture
```

## Known limitations

- Windows-first: Linux and macOS workflows are untested.
- Compose preview rendering needs an external Kotlin/Compose host; without it
  the preview features report a blocked state instead of rendering.
- Debugging, profiling and device rows need a running device session.
