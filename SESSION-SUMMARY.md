# Session summary - 2026-12-20/21

Compiled 2026-12-21 from the working tree. Every number below is copied from
the named source; where two sources disagree, both are kept with their dates.

## Register

- `features.json`: 800/800 rows present (RS-001..RS-800, no gaps or duplicates
  per `progress.md`), all 40 ranges holding 20 rows: **9 passed / 387 wired /
  231 partial / 173 helper** (`FINAL-TALLY.md` cross-check matches exactly).
- `GAP-REPORT.md` (2026-12-20) swept every partial and helper row against
  claims and proposals: 404 rows - 201 partial with a ready proposal, 30
  partial without, 170 helper without a claim, 1 helper with a claim only, 2
  with both.

## Integration

- Consolidated batches landed in the shared files: studio rounds 1-4
  (0f17f0a, 04b4fe3, e1fbf81, ed39c05, d0b20de), debugger (cbedbec), gui
  rounds (e45ab60, a8a078c, 4e504eb) and the rebased dialog sets (925bb1d,
  6278b15, 6096fa9, 7ad6283, 82e2811, f09bbf0, c3f34fb) - see `CHANGELOG.md`,
  2026-12-20.
- Proposal backlog, `FINAL-TALLY.md` (2026-12-21, the 111 gui proposal ids in
  `gui111.txt`): 17 rebased, 35 retired, 3 needs-author, 3 applied, 0 dropped,
  53 no verdict.
- `FINAL-MISSING.md` (2026-12-21) re-checked the 56 no-verdict/needs-author
  ids against `studio.rs` / `gui.rs` / `tests/gui.rs`: 47 fully present, 8
  partially present, 1 truly missing (A2-A2.059), 0 unchecked.
- Commits: 27 in the two-day window (25 on 2026-12-20, 2 on 2026-12-21), 21
  with a recorded gate line in the message (`git log`, as of `e283979`).

## Performance

Proposal measurements run interleaved on a shared machine; the `BENCHMARKS.md`
rows are separate runs, so both sets are shown.

- `load_project` duplicate work removed (`PERF-load-project.md`, 2026-12-20):
  `studio_open_fixture` 12.994 -> 7.500 ms (1.73x), `studio_open_stress`
  57.854 -> 38.987 ms (1.48x); ranges overlap, 3 runs per side.
  `BENCHMARKS.md`: `studio_open_fixture` 10.589 ms (2026-12-20, 9 runs), 6.954
  ms (2026-12-21 at fcdad1d, 9 runs).
- `filewatch::walk` uses `DirEntry::file_type` (`PERF-load-project-2.md`,
  2026-12-20): fixture 7.561 -> 6.032 ms (1.25x, directional), stress
  32.016 -> 20.253 ms (1.58x, clean).
- Highlight `push_token` preallocates `kind:text` (`PERF-highlight.md`,
  2026-12-20): `highlight_full` 9.909 -> 4.953 ms (2.00x). `BENCHMARKS.md`:
  8.799 ms (2026-12-20, 5 runs), 4.637 ms (2026-12-21 at fcdad1d, 9 runs); the
  proposal also cites the 2026-12-13 baseline 5.303 ms.

## Quality

- Clippy, non-shared modules (`docs/CLIPPY-TRIAGE.md`): priority-lint warning
  blocks 428 -> 0 in allowed files; all-target warning blocks 708 -> 491;
  files with a warning 338 -> 150; `cargo clippy --locked` afterwards: 230
  warning blocks.
- Clippy/rustfmt final cleanup (`docs/CLIPPY-TRIAGE.md`): allowed-file warnings
  0; workspace warning blocks 47 -> 36; rustfmt debt 695 -> 473 distinct files
  (remaining debt is pre-existing in untouched files).
- Accessibility (`docs/ACCESSIBILITY-AUDIT.md`, 2026-12-18): all 5 findings
  fixed in `gui.rs`, covered by widget tests where the harness can assert them;
  later the A2-101 ComboBox got an accessible name (82e2811) and the A4-150 APK
  Analyzer input `labelled_by` (cc75ac4).
- Real bugs:
  - `BUGFIX-6` logcat repaint, `BUGFIX-9` unbounded Gradle output,
    `BUGFIX-11` deleted-file undo, `BUGFIX-15` crash recovery - patches
    verified in a working copy; no `STATUS.md` verdict and not in the live
    tree.
  - `A4-A4.147` apksig: `parse` now accepts a run where at least one signing
    scheme verified (before: every printed scheme had to be true).
  - `A2-RS781` / `CONSOLIDATED-a2-studio` motionscene: `scene` re-quotes
    unquoted attribute values.
  - `A2-A2.100` extractstring: `escape` writes `\'` and `\\`, `unescape`
    reverses them (14 module tests).

## Verification

- Last full gate, `GATE-REPORT-3.md` (2026-12-20, HEAD 7686f33):
  `scripts/verify.ps1` 8/8 steps; full workspace **11180 passed, 0 failed, 6
  ignored** across 23 result groups.
- Earlier full gate at 6096fa9 (`HANDOFF.md` / `GATE-REPORT-2.md`): **11175
  passed, 0 failed, 6 ignored**. Both dated 2026-12-20; different HEADs, and
  11180 is the later run.
- Current suite gates at fcdad1d: lib **11052 passed**, GUI **67 passed**, 0
  failed.
- Release build (`RELEASE-BUILD-REPORT.md`, 2026-12-21, HEAD fcdad1d):
  `cargo build --locked --release` **PASS**, 134 s wall (cargo "2m 14s");
  `rstudio.exe --help` exit 0, binary 1,070,592 bytes. Release-mode lib tests
  **FAILED**: 11050 passed, 2 failed - both `StorageFull` because D: had 0
  bytes free, not assertion failures; rerun when disk space is available.

## Blocked

- Device/emulator rows: deployment, debugging, logcat, profiling and live
  mirror acceptance (`COMPATIBILITY.md` "Not verified", `FEATURES.md` Blocked).
  A physical device is attached as of 2026-12-21 (Redmi 6A, API 28); no
  acceptance run is recorded, and emulator/AVD-specific rows still need a guest.
- Compose preview rendering: needs the external Kotlin/Compose host
  (`.coding-progress/blockers.md`).
- Signed packaging: unsigned candidate only, no signing credentials
  (`packaging/README.md`).
- Linux and macOS: untested (`COMPATIBILITY.md`).
