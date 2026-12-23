# Remaining work - final state (2026-12-23)

Sources: `LEDGER-FINAL.md`, `INTEGRATION-CERTIFICATE.md`, `DEVICE-EVIDENCE.md`,
`GATE-REPORT-9.md`, `REAL-TOOLCHAIN-REPORT.md`, `RELEASE-BUILD-REPORT.md`,
`BENCHMARKS.md`, `DOC-TODOS.md`, `STATUS-FINAL.md`.
Statuses: **DONE** (with evidence), **OPEN** (with the exact next step),
**BLOCKED** (with the one reason).

## Register (800 catalog rows) - 1 done / 1 open / 0 blocked

| state | rows | meaning |
|---|---:|---|
| passed | 9 | end-to-end verified with a named regression |
| wired | 394 | production call path + regression test |
| partial | 228 | wired slice with a documented gap |
| helper | 169 | module implemented and tested, no caller yet |

Totals from `LEDGER-FINAL.md` (2026-12-23, live `features.json`).

- **DONE** - register fully claimed, 800/800 rows, RS-001..RS-800
  (`LEDGER-FINAL.md`).
- **OPEN** - 397 rows are not proven end to end (228 partial + 169 helper);
  next step: close each documented acceptance gap or add the end-to-end test
  (`LEDGER-FINAL.md`).
- was: `GAP-REPORT.md` scanned 404 stuck rows (201 partial with a ready
  proposal, 30 without, 170 helper without a claim, 2 helper with
  claim+proposal); superseded by the live totals above.

## Proposal backlog - 2 done / 2 open / 0 blocked

- **DONE** - verdict recount 2026-12-23: **365** proposals - rebased 17 /
  retired 91 / needs-author 3 / applied 2 / dropped 0 / no verdict 252
  (`INTEGRATION-CERTIFICATE.md`).
- **DONE** - content check of the 56 open gui ids: 52 present / 4 present in
  adapted form / **0 truly missing** (`INTEGRATION-CERTIFICATE.md`).
- **OPEN** - 252 proposals have no verdict line; next step: classify each
  against `STATUS.md` content, then retire, rebase or land it.
- **OPEN** - 4 ids exist only as adapted live code, not exact patch text
  (A1-A1.050, A2-A2.051, A2-A2.071, A4-A4.054); next step: decide
  keep-adapted vs rebase the exact patch (`INTEGRATION-CERTIFICATE.md`).
- was: `FINAL-TALLY-2.md` 357 proposals; `FINAL-MISSING.md` 47 present /
  8 partial / 1 truly missing; `PENDING-CONTENT.md` 264 / 24 / 7 snapshot.

## Blocked without hardware or host - 0 done / 0 open / 5 blocked

- **BLOCKED** - device rows: 9 BLOCKED + 1 SKIPPED-API28, alongside 40 PASS /
  0 FAIL (`DEVICE-EVIDENCE.md`). Reasons: Compose-only fixture (RS-144, 148,
  789), no hosted-device provider (166), no host audio capture (569), no
  foreground-service fixture (598), no companion device (750), no Wear
  image/device (751, 753); RS-164 needs API 30+ (phone is API 28). The Redmi
  6A `dea7de7b7d29` is disconnected - next step: reconnect and run the rows.
- **BLOCKED** - Compose preview rendering: needs an external Kotlin/Compose
  host (`STATUS-FINAL.md`).
- **BLOCKED** - signed installer / published release: no keystore or
  credentials (`STATUS-FINAL.md`).
- **BLOCKED** - Linux/macOS: untested, CI is windows-latest only
  (`STATUS-FINAL.md`).
- **BLOCKED** - compatibility tiers 1-5: no pinned real project executed yet
  (`STATUS-FINAL.md`).

## Quality debt - 1 done / 2 open / 0 blocked

- **DONE** - rustfmt: `cargo fmt --check` now passes, **0 debt** (was 473
  distinct files; the `CLIPPY-TRIAGE.md` figure is stale).
- **OPEN** - flaky GUI test `appinfo_button_opens_the_application_info_dialog`
  was seen failing once, then passed isolated and in three full reruns; next
  step: watch the next full gate, fix if it recurs.
- **OPEN** - `DOC-TODOS.md`: 10 owner-less doc items are now 2 resolved /
  3 open / 5 blocked (re-checked 2026-12-23); next steps are in its table
  (RS-195 action, real-project path, `EVIDENCE-INDEX` regeneration).

## Verified state (done - do not redo) - 6 done / 0 open / 0 blocked

- **DONE** - full workspace gate: **11237 passed / 0 failed / 6 ignored**,
  exit 0; lib 11061, GUI 106 (`GATE-REPORT-9.md`, HEAD 060bd95).
- **DONE** - clippy `--all-targets`: 0 warning blocks (`CLIPPY-TRIAGE.md`).
- **DONE** - release build PASS, 0 warnings, `--help` exit 0, release lib
  11061/0; portable zip 7,870,519 B with matching SHA256
  (`RELEASE-BUILD-REPORT.md`).
- **DONE** - real toolchain: 4/4 suites PASS (`REAL-TOOLCHAIN-REPORT.md`).
- **DONE** - compatibility tier 0: exit 0, operations pass 6 / failed 0 /
  blocked 0 / untested 3 / n/a 3, checks pass 2 (`DEVICE-EVIDENCE.md`).
- **DONE** - performance, latest medians (`BENCHMARKS.md`, 2026-12-21
  95f133d): `highlight_full` 2.552 ms, `studio_open_fixture` 5.926 ms,
  `studio_open_stress` 21.886 ms, `project_index_stress` 13.091 ms,
  `large_file_open_10mb` 11.586 ms, `large_file_full_highlight_10mb`
  356.901 ms. was: 10 MB highlight 651 -> 357 ms, project index 55.8 ->
  13.1 ms, project open ~1.7x, file watch ~1.6x.

## Next actions - 1 done / 2 open / 1 blocked

1. **DONE (cross-check) / OPEN (landing)** - the per-id cross-check is
   `INTEGRATION-CERTIFICATE.md`; 252 verdict-less proposals and 4 adapted ids
   remain to classify.
2. **OPEN** - re-run the full gate at the current HEAD (`f1d371f`; gate 9 ran
   at `060bd95`) and commit the green tree (`STATUS-FINAL.md`).
3. **BLOCKED** - reconnect a device to move the remaining device rows
   (API 28 limits some): the Redmi 6A is disconnected (`DEVICE-EVIDENCE.md`).
4. **DONE** - the blocked list is carried in the release notes
   (`RELEASE-NOTES-0.1.0.md`, device rows + Compose host section).
