# Roadmap

Milestones are readiness checkpoints from the product brief, not release dates.
A version label does not establish readiness; the evidence column does.

## Register snapshot

`.coding-progress/features.json` (800 rows, RS-001..RS-800 in 40 groups of 20)
is the authoritative per-feature state. At this refresh:

| State | Count | Meaning |
|---|---:|---|
| passed | 9 | End-to-end verified: the user-visible behaviour was exercised and a regression test proves it. |
| wired | 387 | The call path exists and a regression test proves the behaviour; not necessarily verified on a real device. |
| partial | 231 | A wired slice with a documented gap. |
| helper | 173 | The module is implemented and unit-tested but nothing in the app calls it yet. |

Passed rows: RS-013, RS-031, RS-039, RS-050, RS-083, RS-151, RS-223, RS-432,
RS-452. The passed-row audit (`.coding-progress/passed-audit.md`) rates these 9
solid and lists 10 further rows as demotion candidates; the register counts only
the 9.

404 rows remain `partial` or `helper`. Groups 14, 24 and 25 are still 20/20
helper; groups 29 and 30 are 20/20 partial.

## Milestones

| Candidate | Evidence required | Current state |
|---|---|---|
| v0.1 | Safe everyday editing, real project sync, build, tests and deployment | Partial: editing, sync, build and deploy paths exist and are tested on fixtures; real Gradle suites 4/4 PASS and device rows are recorded (40 PASS, 0 FAIL, 1 SKIPPED-API28, 9 BLOCKED - `DEVICE-EVIDENCE.md`); a debug session is not recorded. The Redmi 6A (`dea7de7b7d29`, API 28) is disconnected now. |
| v0.2 | Shared production services, catalog reconciliation and working subsystem integration | Partial: action registry, edit transactions, debug session, task runner, device operations and the 800-row ledger exist; 231 rows are `partial` and 173 `helper`. |
| v0.3 | Public-alpha candidate: downloadable Windows build, polished UI, reproducible benchmarks, ten-project compatibility report | Not met: no installer yet, GUI benchmark numbers unmeasured, compatibility tier 0 (fixtures) only. |
| v0.4 | Verified Linux workflows and platform abstractions | Not met: Windows-first; Linux workflows have not been run. |
| v0.5 | Equivalent GUI, CLI and MCP workflows | Partial: CLI subcommands and the read-only MCP server exist; equivalence replay is not complete. |
| v0.6 | Validated language providers and safe semantic edits | Partial: refactorings and Kotlin LSP integration exist; provider comparisons against compiler output are not complete. |
| v0.7 | Real preview, debugging and profiling workflows | Partial: Compose preview compilation is blocked without a Kotlin/Compose host; JDWP and profiler tooling exist, but no device debug session is recorded. The Redmi 6A (`dea7de7b7d29`, API 28) is disconnected now. |
| v0.8 | Working extension SDK and verified macOS workflows | Not met: the extension SDK and macOS workflows are not started. |
| v0.9 | Compatibility expansion, long-running stability and documented upgrade recovery | Not met: compatibility expansion, stability soak and upgrade recovery are not started. |
| v1.0 | Production acceptance of supported workflows with disclosed limitations | Not met: production acceptance is not established. |

## Open buckets

### Wiring backlog

- [`docs/WIRING-QUEUE.md`](docs/WIRING-QUEUE.md): 39 shared-file rows
  (29 `studio.rs`, 10 `gui.rs`) covering 62 unique RS ids. Recorded verdicts
  (WIRING-QUEUE summary, 2026-12-20): 25 already covered, 12 patch applied,
  1 queued, 1 blocked, 0 needs-author.
- `src/studio.rs` and `src/gui.rs` are single-owner files; a worker claims a row
  atomically in `.coding-progress/claims/<id>.lock` before editing. Claims are
  never deleted.
- `features.json` records most of these rows as `wired`, but the queue rule
  still applies: a row moves only when the call path and a regression test are
  both present.

### Partial and helper rows

- 404 rows (231 `partial` + 173 `helper`). Per `.coding-progress/GAP-REPORT.md`:
  201 partial rows have a proposal, 30 partial rows have none, and 170 helper
  rows have no claim.
- Proposal work is tracked in `.coding-progress/proposals/STATUS.md` (360
  Markdown files: per-row notes, consolidated batch notes and the status
  ledger, plus matching patches). Some patches are
  `needs-author` because they conflict or are corrupt (for example
  `A2-A2.057/059/060/062/063/064` and `A4-A4.052`; the full list is in
  `STATUS.md`).

### Device rows

- `DEVICE-EVIDENCE.md` records 40 device rows PASS, 0 FAIL, 1 SKIPPED-API28
  (RS-164) and 9 BLOCKED (RS-144, RS-148, RS-166, RS-569, RS-598, RS-750,
  RS-751, RS-753, RS-789) on the Redmi 6A (API 28, `dea7de7b7d29`, disconnected
  now) and an emulator. The blocked rows need Compose fixtures, a hosted
  remote-device account, Wear devices, a companion device, a foreground-service
  fixture or host audio capture; a debug session is not recorded.
- RS-166 (remote device, A4.058) stays blocked: it needs a hosted
  remote-device provider account/credential, and no provider API client exists.
- Real Gradle acceptance passed 4/4 suites on 2026-12-21 with the Android SDK,
  JDK 21 and a warm Gradle cache (`.coding-progress/REAL-TOOLCHAIN-REPORT.md`).

### Compose host

- The Kotlin/Compose host is absent, so the compiled Compose preview cannot
  render. Discovery, planning, configuration and resource resolution are
  implemented; rendering is reported blocked, not simulated.

### Packaging

- `packaging/` output is unsigned, and there is no Windows installer yet.
  A4.096 (signing-scheme toggles) has no signing dialog host.
- Keep the output labelled unsigned until signing credentials are authorized.

### Lint and verification debt

- `cargo fmt --check` and `clippy -D warnings` fail on pre-existing files; see
  `.coding-progress/blockers.md`.
- Latest recorded gate (`.coding-progress/GATE-REPORT-2.md`, HEAD `6096fa9`):
  `scripts/verify.ps1` 8/8 passed; full suite 11175 passed, 0 failed, 6 ignored
  across 23 targets. Re-run the gate before trusting it on the current tree.

## Next steps

1. Work the single-owner rows in `docs/WIRING-QUEUE.md`; claim a row before
   editing it.
2. Update `.coding-progress/features.json` honestly: a row is `wired` only when
   a production caller reaches the module and a regression test proves the
   user-visible behaviour.
3. Finish the per-id gui proposal rebase: 105 of 111 ids were still unprocessed
   when the last session ended (`HANDOFF.md`; next index in
   `%TEMP%\gui111-index.txt`).
4. Expand the compatibility lab from tier 0 fixtures to pinned public projects
   once the JDK, Android SDK, network and Gradle cache are available.
5. Package the Windows portable archive/installer and keep it labelled unsigned
   until signing is authorized.
6. Device deployment rows are recorded (`DEVICE-EVIDENCE.md`); reconnect the
   Redmi 6A (`dea7de7b7d29`, API 28, disconnected now) to close the 9 blocked
   rows and record a debug session.
7. Continue editor scalability work and the remaining partial rows as their
   owners free up.

## Where the state lives

- `.coding-progress/features.json` - authoritative per-feature state.
- `docs/re/parity-ledger.md` - catalog-volume summary.
- `docs/WIRING-QUEUE.md` - shared-file wiring rows and verdicts.
- `.coding-progress/proposals/STATUS.md` - per-patch verdicts and rebase passes.
- `HANDOFF.md` - current head, workflow and blockers.
- `BENCHMARKS.md` - measured performance numbers.
