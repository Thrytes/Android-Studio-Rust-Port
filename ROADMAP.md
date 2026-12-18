# Roadmap

Milestones are readiness checkpoints from the product brief, not release dates.
A version label does not establish readiness; the evidence column does.

| Candidate | Evidence required | Current state |
|---|---|---|
| v0.1 | Safe everyday editing, real project sync, build, tests and deployment | Partial: editing, sync, build and deploy paths exist and are tested on fixtures; real Gradle/device acceptance needs the SDK and an authorized device. |
| v0.2 | Shared production services, catalog reconciliation and working subsystem integration | Partial: action registry, edit transactions, debug session, task runner, device operations and the 800-row ledger exist. Many rows are still `partial` or `helper`, and wiring is single-owner. |
| v0.3 | Public-alpha candidate: downloadable Windows build, polished UI, reproducible benchmarks, ten-project compatibility report | Not met: no installer yet, GUI benchmark numbers unmeasured, compatibility tier 0 (fixtures) only. |
| v0.4 | Verified Linux workflows and platform abstractions | Not met: Windows-first; Linux workflows have not been run. |
| v0.5 | Equivalent GUI, CLI and MCP workflows | Partial: CLI subcommands and the read-only MCP server exist; equivalence replay is not complete. |
| v0.6 | Validated language providers and safe semantic edits | Partial: refactorings and Kotlin LSP integration exist; provider comparisons against compiler output are not complete. |
| v0.7 | Real preview, debugging and profiling workflows | Partial: Compose preview compilation is blocked without a Kotlin/Compose host; JDWP and profiler tooling exist but need a device session. |
| v0.8 | Working extension SDK and verified macOS workflows | Not met: the extension SDK and macOS workflows are not started. |
| v0.9 | Compatibility expansion, long-running stability and documented upgrade recovery | Not met: compatibility expansion, stability soak and upgrade recovery are not started. |
| v1.0 | Production acceptance of supported workflows with disclosed limitations | Not met: production acceptance is not established. |

## Near-term queue

Current reality: the module frontier is drained, so no new module row is handed
out. Module rows are claimed atomically in `.coding-progress/claims/<id>.lock`
and claims are never deleted. What remains is shared-file wiring, real-project and
device evidence, and packaging.

1. Work the single-owner rows in [`docs/WIRING-QUEUE.md`](docs/WIRING-QUEUE.md)
   (`src/studio.rs`, `src/gui.rs`); claim a row in `.coding-progress/claims/`
   before editing it.
2. Update `.coding-progress/features.json` honestly: a row is `wired` only when
   a production caller reaches the module and a regression test proves the
   user-visible behavior.
3. Keep the finished automation current: the CLI subcommands and `rstudio mcp`
   ([`docs/mcp.md`](docs/mcp.md)), release docs, and the measured micro-benchmarks
   in [`BENCHMARKS.md`](BENCHMARKS.md).
4. Expand the compatibility lab from tier 0 fixtures to pinned public projects
   once the JDK, Android SDK, network and Gradle cache are available; add device
   deployment and debug rows when a device is authorized.
5. Package the Windows portable archive/installer and keep it labelled unsigned
   until signing credentials are authorized.
6. Continue editor scalability work and the remaining partial rows as their
   owners free up.

The authoritative per-feature state lives in `.coding-progress/features.json`;
`docs/re/parity-ledger.md` summarises the catalog volume it covers.
