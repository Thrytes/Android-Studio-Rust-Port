# Release checklist

Per-candidate readiness gates for Rust Studio. A version label is a checkpoint,
not evidence: each item is judged only by its required evidence
([`ROADMAP.md`](ROADMAP.md)). Candidate statuses are **met**, **partial** or
**not met**.

Checked boxes below are proven by a recorded run, not by a plan. Unchecked
boxes are open. Every checked item lists the exact command that re-proves it.

Evidence refresh: 2026-12-20 IST, HEAD `6096fa9`, read-only pass, nothing
committed ([`.coding-progress/RELEASE-BUILD-REPORT.md`](.coding-progress/RELEASE-BUILD-REPORT.md),
[`.coding-progress/GATE-REPORT-2.md`](.coding-progress/GATE-REPORT-2.md),
[`COMPATIBILITY.md`](COMPATIBILITY.md)).

> **Re-run caveat.** The tree has moved since that pass (HEAD `7686f33` at this
> refresh) and is dirty in a shared checkout. The recorded numbers describe
> `6096fa9`; re-run a command before trusting it on the current tree.

## Build and test evidence

- [x] **Release build compiles**
  - Evidence: `cargo build --locked --release` PASS,
    `Finished release profile [optimized] target(s) in 4m 24s`, cargo exit 0.
    Warnings only (23 lib + 1 bin), no errors.
  - Re-prove:
    ```powershell
    $env:CARGO_INCREMENTAL='0'
    $env:RUST_MIN_STACK='67108864'
    $env:CARGO_PROFILE_RELEASE_DEBUG='0'
    cargo build --locked --release
    $LASTEXITCODE  # expect 0
    ```
    Note: piping stderr through `2>&1` can make PowerShell report exit 1 even
    when cargo succeeded; read `$LASTEXITCODE`.

- [x] **Release binary smoke-tested**
  - Evidence: `target\release\rstudio.exe --help` exit 0, full CLI usage
    printed, empty stderr; binary 1,072,640 bytes, built 2026-12-20 20:03:31.
    This proves the CLI binary starts and prints usage. The GUI binary was
    compiled but not launched in this pass.
  - Re-prove:
    ```powershell
    .\target\release\rstudio.exe --help
    $LASTEXITCODE  # expect 0
    ```

- [x] **Release-mode library tests**
  - Evidence: `cargo test --locked --release --lib`:
    `11047 passed; 0 failed; 0 ignored`.
  - Re-prove (same environment as the release build):
    ```powershell
    cargo test --locked --release --lib
    ```

- [x] **Full test suite**
  - Evidence: `cargo test --locked --no-fail-fast` exit 0:
    **11175 passed, 0 failed, 6 ignored** across 23 targets. The six ignored
    tests are the documented real-environment checks (Android SDK, JDK, warm
    Gradle cache, authorized device serial).
  - Re-prove:
    ```powershell
    $env:CARGO_INCREMENTAL='0'
    $env:RUST_MIN_STACK='67108864'
    $env:CARGO_PROFILE_TEST_DEBUG='0'
    $env:CARGO_PROFILE_DEV_DEBUG='0'
    cargo test --locked --no-fail-fast
    $LASTEXITCODE  # expect 0
    ```

- [x] **Fast verification gate**
  - Evidence: `scripts/verify.ps1` 8/8 steps passed, exit 0: `check`, `lib`,
    `gui`, `cli`, `workflow_e2e`, `terminal`, `lsp`, `subprocess_output`.
  - Re-prove:
    ```powershell
    powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\verify.ps1
    ```

- [ ] **Full verification gate (`-Full`)**
  - Open: the recorded run used the 8-step gate. `-Full` additionally runs
    `cargo test --locked --workspace --no-fail-fast`; that exact invocation is
    not recorded. (The non-workspace full suite above did pass.)
  - Re-prove:
    ```powershell
    powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\verify.ps1 -Full
    ```

## Packaging and signing

- [ ] **Signed installer / keystore**
  - Open: no signing credentials or certificate exist, and no signing step is
    implemented. Packaging output stays unsigned
    ([`packaging/README.md`](packaging/README.md)).
  - Re-prove: no command can prove signing until a keystore/certificate is
    authorized and a signing step exists. Current state is shown by:
    ```powershell
    .\packaging\portable.ps1 -DryRun
    ```

- [ ] **Windows installer produced and tested on a clean machine**
  - Open: no MSIX/Inno Setup/WiX project is configured; only the portable
    payload exists as an installer candidate.

- [x] **Portable archive produced and verified**
  - Evidence (2026-12-23): `.\packaging\portable.ps1` PASS. Archive
    `D:\BACKUPS\RUST-STUDIO-PORTABLE\rust-studio-0.1.0-portable.zip`,
    **8,027,461 bytes (7.66 MB)**, SHA256
    `03cf00486b46af7de9d4f3e6db75772126b49b6b0164fb0370db8e4d8a20d771`
    (matches the `.sha256` sidecar), **6 whitelisted entries** (no extras),
    extracted `rstudio.exe --help` exit **0**. Release build behind it:
    `Finished release profile [optimized] target(s) in 2m 47s`.
  - The candidate is still **unsigned**; the signing and installer items above
    stay open.
  - Re-prove:
    ```powershell
    .\packaging\portable.ps1
    .\packaging\verify.ps1 -Archive D:\BACKUPS\RUST-STUDIO-PORTABLE\rust-studio-0.1.0-portable.zip
    ```

- [ ] **Published release**
  - Open: no GitHub release, feed or download page exists.

## Compatibility

- [x] **Tier 0 fixture harness runs**
  - Evidence: [`COMPATIBILITY.md`](COMPATIBILITY.md) records tier 0 as executed
    by `compatibility/run.ps1` (fast suites + per-fixture inventory) over
    `fixtures/demo-app`, `modules-app`, `variants-app`.
  - Re-prove:
    ```powershell
    powershell -ExecutionPolicy Bypass -File compatibility\run.ps1 --tier 0
    ```

- [ ] **Tier 1: 10 pinned public Android projects**
  - Open: not started. `compatibility/manifest.json` has `"realProjects": []`;
    `--tier 1` and above exit with "not implemented".

- [ ] **Tiers 2-5 (25 / 50 / 100 / 250+ projects)**
  - Open: not started.

- [x] **Real Gradle build and sync on a real project**
  - Evidence: the 2026-12-21 real-toolchain run
    ([`.coding-progress/REAL-TOOLCHAIN-REPORT.md`](.coding-progress/REAL-TOOLCHAIN-REPORT.md)):
    `real_build` 1/1 PASS (2963.07 s), `real_sync` 2/2 PASS (52.89 s),
    `real_variants` 1/1 PASS (9.86 s) and `real_new_project` 1/1 PASS (39.91 s,
    deployed to `dea7de7b7d29`); 0 failures. `realProjects` is still empty (no
    pinned public project - see tier 1). The Redmi 6A (`dea7de7b7d29`, API 28)
    is disconnected now.
  - Re-prove:
    ```powershell
    cargo test --test real_build -- --ignored --nocapture
    cargo test --test real_sync -- --ignored --nocapture
    cargo test --test real_variants -- --ignored --nocapture
    cargo test --test real_new_project -- --ignored --nocapture
    ```

## Devices, Compose and platforms

- [ ] **Device/emulator rows** (deployment, debugging, logcat, profiling, ...)
  - Open: the recorded device run
    ([`DEVICE-EVIDENCE.md`](.coding-progress/DEVICE-EVIDENCE.md)) has 40 PASS,
    0 FAIL, 1 SKIPPED-API28 (RS-164, needs Android 11+) and 9 BLOCKED: RS-144,
    RS-148, RS-166, RS-569, RS-598, RS-750, RS-751, RS-753, RS-789 (missing
    Compose fixtures, hosted-device account, Wear devices, companion device,
    foreground-service fixture or host audio capture). The Redmi 6A
    (`dea7de7b7d29`, API 28) dropped off USB and is disconnected. Next:
    reconnect a device and close the blocked rows that only need hardware.

- [ ] **Compose preview rendering**
  - Open: needs an external Kotlin/Compose compiler and runtime host. Without
    it the preview features report a blocked state instead of rendering
    ([`COMPATIBILITY.md`](COMPATIBILITY.md)). Discovery, planning,
    configuration and resource resolution are implemented.

- [ ] **Linux workflows**
  - Open: untested. CI ([`.github/workflows/ci.yml`](.github/workflows/ci.yml))
    runs on `windows-latest` only.
  - Re-prove: check out on Linux and run the gate
    (`cargo test --locked --no-fail-fast`); no Linux run is recorded.

- [ ] **macOS workflows**
  - Open: untested, same as Linux.

## Quality gates

- [ ] **Formatting clean** (`cargo fmt --all -- --check`)
  - Open: fails on pre-existing files
    ([`.coding-progress/blockers.md`](.coding-progress/blockers.md)). The CI
    lint job is advisory (`continue-on-error: true`).
  - Re-prove:
    ```powershell
    cargo fmt --all -- --check
    ```

- [ ] **Clippy clean** (`cargo clippy --locked --workspace --all-targets`)
  - Open: clippy fails on pre-existing files; CI runs it advisory without
    `-D warnings`.
  - Re-prove:
    ```powershell
    cargo clippy --locked --workspace --all-targets
    ```

- [ ] **GUI latency and memory benchmarks**
  - Open: [`BENCHMARKS.md`](BENCHMARKS.md) records micro-benchmarks, but GUI
    latency and memory targets are unmeasured.
  - Re-prove what exists:
    ```powershell
    cargo bench --bench ide -- --runs 5
    ```
    This runs the IDE benchmark; it does not by itself establish the memory
    targets.

- [ ] **Zero known critical data-loss defects**
  - Open/unproven: no completed audit or real-project crash-recovery evidence
    is recorded; only fixture tests exist.

## Candidate readiness

No candidate is met. Every box is unchecked, with the current status.

- [ ] **v0.1** - Safe everyday editing, real project sync, build, tests and
  deployment - **partial**. Edit/sync/build/deploy paths exist and are tested on
  fixtures; real Gradle suites 4/4 PASS and device rows are recorded
  (40 PASS, 0 FAIL, 1 SKIPPED-API28, 9 BLOCKED -
  [`.coding-progress/DEVICE-EVIDENCE.md`](.coding-progress/DEVICE-EVIDENCE.md)).
  A debug session is not recorded. The Redmi 6A (`dea7de7b7d29`, API 28) is
  disconnected now.
- [ ] **v0.2** - Shared production services, catalog reconciliation and working
  subsystem integration - **partial**. 800-row ledger reconciled in part: 231
  rows `partial`, 173 `helper`, 39 shared-file rows still queued in
  [`docs/WIRING-QUEUE.md`](docs/WIRING-QUEUE.md).
- [ ] **v0.3** - Public-alpha candidate: downloadable Windows build, polished
  UI, reproducible benchmarks, ten-project compatibility report - **not met**.
  Unsigned portable candidate only, no installer, GUI benchmarks unmeasured,
  compatibility tier 1 not started.
- [ ] **v0.4** - Verified Linux workflows and platform abstractions -
  **not met**. Windows-first; Linux and macOS untested.
- [ ] **v0.5** - Equivalent GUI, CLI and MCP workflows - **partial**. CLI and
  MCP surfaces documented; equivalence replay incomplete.
- [ ] **v0.6** - Validated language providers and safe semantic edits -
  **partial**. Refactorings and Kotlin LSP integration exist; compiler-output
  comparisons incomplete.
- [ ] **v0.7** - Real preview, debugging and profiling workflows - **partial**.
  Compose rendering blocked without a host; the JDWP/profiler device session is
  not recorded. The Redmi 6A (`dea7de7b7d29`, API 28) is disconnected now.
- [ ] **v0.8** - Working extension SDK and verified macOS workflows -
  **partial**. Process-based plugins exist: M1 (manifest, registry, LSP
  routing, Plugins dialog) is done and M2 is in progress (run configurations,
  `Flutter App` template, DAP launch framing, Hot Reload/Hot Restart buttons,
  plugin filetypes routing); the Widget Inspector/DevTools is not started and
  binary IntelliJ plugins are out of scope. macOS workflows are untested.
- [ ] **v0.9** - Compatibility expansion, long-running stability and documented
  upgrade recovery - **not met**. Not started; compatibility stops at tier 0.
- [ ] **v1.0** - Production acceptance with unresolved limitations disclosed -
  **not met**. Every earlier gate is partial or not met.

## Public-alpha recommendation

**Public alpha is NOT recommended yet.** All criteria below must hold first.

- [ ] Clean-machine Windows installation - **not met**: no installer produced
  or tested.
- [ ] Ten distinct real projects pass the declared core workflow - **not met**:
  tier 1 not started, no pinned projects.
- [ ] At least one genuine device/emulator deployment and debug session -
  **partial**: deployment is recorded (RS-181 install+launch, the `gui_real_run`
  deploy phase, compatibility tier 0 deployments -
  [`.coding-progress/DEVICE-EVIDENCE.md`](.coding-progress/DEVICE-EVIDENCE.md)),
  but a debug session is not recorded. The Redmi 6A (`dea7de7b7d29`, API 28) is
  disconnected now.
- [ ] Usable Java and Kotlin editing - **partial**: editing and Kotlin LSP exist;
  provider comparisons against compiler output incomplete.
- [ ] Basic XML and Compose support - **partial**: XML editing exists; Compose
  preview needs an external host.
- [ ] Reproducible performance results - **partial**: micro-benchmarks recorded;
  GUI latency and memory unmeasured.
- [ ] Zero known critical data-loss defects - **unproven**: no completed audit
  or real-project crash-recovery evidence.

This checklist does not authorize publishing.
