# Release checklist

Per-candidate readiness gates for Rust Studio. A version label is a checkpoint,
not evidence: each row is judged only by its required evidence
([`ROADMAP.md`](ROADMAP.md)). Statuses are **met**, **partial** or **not met**.

**No candidate is met today.** Every row is partial or not met, so no row below
claims a release. The same statuses are mirrored in the [`ROADMAP.md`](ROADMAP.md)
milestone table. Evidence links point at the repository state, not at a future
plan.

| Candidate | Required evidence | Status | Evidence in repo | Exact next action |
| --- | --- | --- | --- | --- |
| v0.1 | Safe everyday editing, real project sync, build, tests and deployment | **partial** | [`ROADMAP.md`](ROADMAP.md) records partial: edit/sync/build/deploy paths exist and are tested on fixtures. [`COMPATIBILITY.md`](COMPATIBILITY.md) has only tier 0 (deterministic fixtures) executed; real Gradle and device rows are blocked or untested. | Run the declared core workflow (open, edit, sync, test, build, install, launch) on one real Android project with a JDK, Android SDK and an authorized device; record every outcome in `compatibility/results.json` and update `COMPATIBILITY.md`. |
| v0.2 | Shared production services, catalog reconciliation and working subsystem integration | **partial** | [`ARCHITECTURE.md`](ARCHITECTURE.md) documents the shared action registry, edit transactions, debug session, task runner and device operations. [`docs/WIRING-QUEUE.md`](docs/WIRING-QUEUE.md) still lists rows waiting for `studio.rs`/`gui.rs` owners, and `.coding-progress/features.json` still has `partial`/`helper` rows. | Reconcile the 800-row ledger: wire one queued row at a time, mark it `wired` only when a production caller and a regression test prove the user path, then update the ledger and `docs/WIRING-QUEUE.md`. |
| v0.3 | Public-alpha candidate: downloadable Windows build, polished UI, reproducible benchmarks and a ten-project compatibility report | **not met** | [`packaging/README.md`](packaging/README.md): unsigned portable candidate, no installer toolchain, no published release. [`BENCHMARKS.md`](BENCHMARKS.md): micro-benchmarks measured, GUI latency/memory unmeasured. [`COMPATIBILITY.md`](COMPATIBILITY.md): tier 1 (10 pinned projects) not started, zero real projects in the manifest. | Produce and verify a Windows installer/portable archive with checksums, record GUI benchmark numbers on declared hardware, and pin ten real projects in `compatibility/manifest.json` before running the report. |
| v0.4 | Verified Linux workflows and platform abstractions | **not met** | [`COMPATIBILITY.md`](COMPATIBILITY.md) known limitations: Windows-first, Linux and macOS untested. [`ROADMAP.md`](ROADMAP.md): not started. | Extract the remaining platform-specific launch, path and discovery assumptions, then run the core workflow on Linux and record the environment and results. |
| v0.5 | Equivalent GUI, CLI and MCP workflows | **partial** | [`README.md`](README.md) documents the CLI subcommands and `rstudio mcp`; [`docs/mcp.md`](docs/mcp.md) documents the MCP tools. [`ROADMAP.md`](ROADMAP.md): equivalence replay is not complete. | Build an equivalence replay: invoke the same action through GUI, CLI and MCP, compare results, and record the mismatches before fixing them. |
| v0.6 | Validated language providers and safe semantic edits | **partial** | [`ROADMAP.md`](ROADMAP.md): refactorings and Kotlin LSP integration exist; provider comparisons against compiler output are incomplete. | Compare each provider's output with the Kotlin/Java compiler on a fixture, then finish the semantic-edit conflict and rollback proofs. |
| v0.7 | Real preview, debugging and profiling workflows | **partial** | [`ROADMAP.md`](ROADMAP.md): Compose preview compilation is blocked without a Kotlin/Compose host; JDWP and profiler tooling need a device session. [`COMPATIBILITY.md`](COMPATIBILITY.md) lists the same blockers. | Obtain a Kotlin/Compose host and an authorized device/emulator, then run one preview render, one JDWP step/breakpoint session and one profiler capture end to end. |
| v0.8 | Working extension SDK and verified macOS workflows | **not met** | [`ROADMAP.md`](ROADMAP.md): not started. | Define the extension SDK surface and its first sample, then run the core workflow on macOS and record the result. |
| v0.9 | Compatibility expansion, long-running stability and documented upgrade recovery | **not met** | [`ROADMAP.md`](ROADMAP.md): not started. [`COMPATIBILITY.md`](COMPATIBILITY.md) still stops at tier 0. | Expand the compatibility tiers, run a long-duration soak with recovery, and document upgrade/rollback of user data and settings. |
| v1.0 | Production acceptance of the supported workflows with unresolved limitations disclosed | **not met** | [`ROADMAP.md`](ROADMAP.md): not started. Every earlier gate is still partial or not met. | Close the v0.1-v0.9 gates above, then assemble the production acceptance report with the supported workflow matrix and every disclosed limitation. |

## What is blocked

- **Compose host.** Compiled Compose preview rendering needs an external
  Kotlin/Compose compiler and runtime; the preview features report a blocked
  state instead of drawing frames ([`COMPATIBILITY.md`](COMPATIBILITY.md),
  `.coding-progress/blockers.md`).
- **SDK and device.** Real Gradle builds, deployment and debugging need a JDK,
  Android SDK and an authorized device or emulator; they are not available in
  this environment (`.coding-progress/blockers.md`).
- **Signing.** There are no signing credentials and no signing step; packaging
  produces an unsigned candidate ([`packaging/README.md`](packaging/README.md)).
- **Linux and macOS.** Only Windows workflows have been run
  ([`COMPATIBILITY.md`](COMPATIBILITY.md)).

## Public-alpha recommendation

**Public alpha is NOT recommended yet.**

The public-alpha gate requires all of the following. Current state:

| Criterion | State | Why |
| --- | --- | --- |
| Clean-machine Windows installation | **not met** | No installer is produced or tested; only portable packaging scripts exist ([`packaging/README.md`](packaging/README.md)). |
| Ten distinct real projects pass the declared core workflow | **not met** | Compatibility tier 1 is not started and the manifest has no pinned real projects ([`COMPATIBILITY.md`](COMPATIBILITY.md)). |
| At least one genuine device/emulator deployment and debug session | **not met** | Blocked on an authorized device or emulator (`.coding-progress/blockers.md`). |
| Usable Java and Kotlin editing | **partial** | Editing and Kotlin LSP integration exist; provider comparisons against compiler output are incomplete ([`ROADMAP.md`](ROADMAP.md)). |
| Basic XML and Compose support | **partial** | XML editing exists; Compose preview compilation needs an external host ([`COMPATIBILITY.md`](COMPATIBILITY.md)). |
| Reproducible performance results | **partial** | Library micro-benchmarks are recorded; GUI latency and memory targets remain unmeasured ([`BENCHMARKS.md`](BENCHMARKS.md)). |
| Zero known critical data-loss defects | **unproven** | No completed audit or real-project crash-recovery evidence is recorded; only fixture tests exist. |

At least the installation, ten-project, device and data-loss criteria are
unmet or unproven, so the alpha is not recommended until they are demonstrated
with recorded evidence. This checklist does not authorize publishing.
