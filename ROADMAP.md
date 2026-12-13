# Roadmap

Milestones are readiness checkpoints from the product brief, not release dates.
A version label does not establish readiness; the evidence column does.

| Candidate | Evidence required | Current state |
|---|---|---|
| v0.1 | Safe everyday editing, real project sync, build, tests and deployment | Partial: editing, sync, build and deploy paths exist and are tested on fixtures; real Gradle/device acceptance needs the SDK and an authorized device. |
| v0.2 | Shared production services, catalog reconciliation and working subsystem integration | In progress: action registry, edit transactions, debug session, task runner, device operations and the 800-row ledger exist. Many rows are still `partial` or `helper`. |
| v0.3 | Public-alpha candidate: downloadable Windows build, polished UI, reproducible benchmarks, ten-project compatibility report | Not met: no installer yet, benchmark numbers unmeasured, compatibility tier 0 (fixtures) only. |
| v0.4 | Verified Linux workflows and platform abstractions | Not started: Windows-first; Linux paths are untested. |
| v0.5 | Equivalent GUI, CLI and MCP workflows | In progress: CLI subcommands and a read-only MCP server exist; equivalence replay is not complete. |
| v0.6 | Validated language providers and safe semantic edits | Partial: refactorings and Kotlin LSP integration exist; provider comparisons against compiler output are not complete. |
| v0.7 | Real preview, debugging and profiling workflows | Partial: Compose preview compilation is blocked without a Kotlin/Compose host; JDWP and profiler tooling exist but need a device session. |
| v0.8 | Working extension SDK and verified macOS workflows | Not started. |
| v0.9 | Compatibility expansion, long-running stability and documented upgrade recovery | Not started. |
| v1.0 | Production acceptance of supported workflows with disclosed limitations | Not started. |

## Near-term queue

1. Wire remaining helper modules into production callers and update the ledger
   honestly (`wired` only when a user path reaches them).
2. Finish the editor scalability work (incremental highlighting, large files).
3. Build the benchmark harness and record the first numbers on declared
   hardware.
4. Expand the compatibility lab from fixtures to pinned public projects.
5. Package a Windows installer/portable archive and a CI pipeline.

The authoritative per-feature state lives in `.coding-progress/features.json`;
`docs/re/parity-ledger.md` summarises the catalog volume it covers.
