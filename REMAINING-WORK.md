# Remaining work - 2026-12-21

Sources: `features.json`, `.coding-progress/GAP-REPORT.md`, `FINAL-TALLY-2.md`,
`FINAL-MISSING.md`, `PENDING-CONTENT.md`, `DEVICE-EVIDENCE.md`, `DOC-TODOS.md`,
`RELEASE-CHECKLIST.md`, `docs/CLIPPY-TRIAGE.md`, `GATE-REPORT-8.md`.
Numbers are the latest recorded; re-read the source before acting.

## Register (800 catalog rows)

| state | rows | meaning |
|---|---:|---|
| passed | 9 | end-to-end verified with a named regression |
| wired | 394 | production call path + regression test |
| partial | 228 | module done, wiring/proposal pending or applied-but-not-recorded |
| helper | 169 | module implemented and tested, no caller yet |

- The register is **fully claimed** (800/800): no row is unwritten, all modules exist.
- Gap report snapshot (`.coding-progress/GAP-REPORT.md`): of 404 stuck rows,
  201 partial already had a ready proposal, 30 partial had no proposal,
  170 helper had no claim at scan time, 2 helper had claim+proposal.
- Many rows were verified working by hand but stay below "passed" because the
  end-to-end proof is missing - that is the honest reason, not unwritten code.

## Proposal backlog

- `FINAL-TALLY-2.md`: 357 patch proposals - most now carry a
  retired/already-present verdict; STATUS.md holds the latest verdict per id.
- `FINAL-MISSING.md` re-check: 47 fully present, 8 partial
  (A1-050, A2-051, A2-071, A4-054 were later confirmed present in adapted form;
  A2-057, A2-094, A4-078, A4-079 landed), 1 truly missing (A2-059, since
  implemented live: Ctrl+T transpose).
- `PENDING-CONTENT.md`: 264 retire candidates, 24 partial, 7 absent (snapshot).
- Needs a final cross-check pass: ids whose verdict lines disagree.

## Blocked without hardware or host (cannot be done on this machine)

- 18 device rows in `DEVICE-EVIDENCE.md` plus 1 skipped for API 28: need a
  connected device (Redmi 6A is currently disconnected), some need newer
  Android, Wear/TV form factors or an emulator profile.
- Compose preview rendering: needs an external Kotlin/Compose host.
- Signed installer / published release: needs keystore and credentials.
- Linux/macOS: untested (CI is windows-latest).

## Quality debt still open

- rustfmt: 473 distinct files still fail `cargo fmt --check` (all pre-existing,
  in shared files and files not touched).
- Flaky GUI test observed once: `appinfo_button_opens_the_application_info_dialog`
  (passed isolated and in three full reruns).
- `DOC-TODOS.md` lists 10 owner-less doc items (some now resolved).

## Verified state (do not redo)

- `verify.ps1` 8/8; full workspace suite green (lib 11,061, GUI 106 at last run).
- clippy: 0 warning blocks.
- release build PASS (0 warnings, `--help` exit 0, release lib 11,061/0).
- real toolchain 4/4 suites PASS (SDK + JDK 21 + Gradle wrapper, device attached).
- portable package verified: `D:\BACKUPS\RUST-STUDIO-PORTABLE\rust-studio-0.1.0-portable.zip`.
- Performance: 10 MB highlight 651 -> 357 ms, project index 55.8 -> 13.1 ms,
  project open ~1.7x, file watch ~1.6x (BENCHMARKS.md).

## Next actions (in order)

1. Finish the per-id proposal cross-check and land any remaining applicable studio/gui dialogs in guarded groups.
2. Re-run the full gate and commit the green tree.
3. Reconnect a device to move the remaining device rows (API 28 limits some).
4. Keep the blocked list in the release notes.
