# Session summary - 2026-12-20/21

Compiled 2026-12-21 from the working tree. Every number below is copied from
the named source; where two sources disagree, both are kept with their dates.

## Register

- `features.json`: 800/800 rows present (RS-001..RS-800, no gaps or duplicates
  per `progress.md`), all 40 ranges holding 20 rows: **9 passed / 394 wired /
  228 partial / 169 helper** (`LEDGER-FINAL.md`, 2026-12-23; `LEDGER-CONTRADICTIONS.md` records the
  2026-12-21 re-verification upgrade from 387 wired / 231 partial. `FINAL-TALLY.md`
  cross-check matched the pre-upgrade totals exactly).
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

## Plugins (2026-12-23)

- M1 is done: six plugin modules in `src\` - `pluginmanifest`, `pluginregistry`,
  `pluginrun`, `plugininstall`, `pluginlsp`, `pluginlifecycle` - plus
  `dartdebug`; `dapclient` (the M2 DAP work) owns the adapter child and the
  framed DAP conversation (`PLUGIN-M1-EVIDENCE.md`).
- Real Dart diagnostics acceptance passed:
  `real_dart_analysis_server_starts_for_a_dart_file` - 1 passed on Dart 3.14,
  with `Undefined name` for a bad file and no errors for a clean one
  (`PLUGIN-M1-EVIDENCE.md`, section 6).
- M2 is in progress, not done: run configurations with `{device}` expansion,
  the `Flutter App` wizard template and the DAP launch framing are in, and the
  Build panel now has Hot Reload (`r`) / Hot Restart (`R`) buttons for running
  plugin configurations; running on a device is not proven (no device
  attached), the breakpoint UI is outstanding and the Widget Inspector/DevTools
  is not started (`PLUGIN-M2-EVIDENCE.md`, `PLUGIN-M2-WIRING.md`,
  `PLUGIN-M2-REMAINING.md`). Binary IntelliJ plugins are out of scope.
- LSP routing: plugin `[contributes.filetypes]` entries now decide through
  `Registry.filetypes` and `pluginlsp::language_matches_with_filetypes`
  (`Studio::plugin_lsp_for` / `lsp_did_open`), and `lsp::language_id` maps many
  extensions (python, ts/tsx, js/jsx/mjs/cjs, json/jsonc, yaml/yml, html/htm,
  css, md/markdown, rs, cpp/cc/cxx/hpp/hh, c, sh, toml, go, rb, php, swift, cs,
  lua, sql, vue, svelte, scss, less) plus `Dockerfile` by file name (commit
  588dba0).
- VS Code: no importer is in the product; `src\vscodeimport.rs` maps 3 VS Code
  settings keys as a library function, covered by 10 tests in
  `tests\vscode_import.rs`, with no UI entry (`docs\vscode-import.md`).
- Flutter toolchain proven on this machine: Flutter 3.50.1 (Dart 3.14.0),
  `flutter create` (131 files), `flutter build apk --debug` (150.79 MB APK,
  299.4 s) and a 611-byte DAP `initialize` answer from `flutter debug-adapter`
  (`PLUGIN-M2-EVIDENCE.md`).

## Performance

Latest `BENCHMARKS.md` table (2026-12-21, HEAD d49dbd9, 9 samples, median
milliseconds): `highlight_full` **3.851** (p95 3.962), `studio_open_fixture`
**5.871**, `studio_open_stress` **25.229**, `large_file_full_highlight_10mb`
**415.989**; `large_file_open_10mb` 21.488. The machine was shared (CPU load
13% / 27% / 17% across the three invocations) with unrelated edits in the
tree, so treat deltas with care.

Earlier `BENCHMARKS.md` runs: `highlight_full` 8.799 (2026-12-20, 5 runs),
4.637 (2026-12-21 at fcdad1d, 9 runs), baseline 5.303 (2026-12-13);
`studio_open_fixture` 10.589 (2026-12-20, 9 runs), 6.954 (2026-12-21 at
fcdad1d, 9 runs).

Proposal measurements (2026-12-20, interleaved, 3 runs per side):
`load_project` fixture 12.994 -> 7.500 ms, stress 57.854 -> 38.987;
`filewatch::walk` fixture 7.561 -> 6.032, stress 32.016 -> 20.253;
`highlight_full` 9.909 -> 4.953.

## Quality

- Clippy final (`docs/CLIPPY-TRIAGE.md`): `cargo clippy --locked --all-targets`
  -> **0 warning blocks**. Passes went 708 -> 263 -> 47 -> 41 -> 0 all-target
  blocks; allowed-file warnings 428 -> 0; shared files 41 -> 0 (`studio.rs`
  30, `gui.rs` 10, `main.rs` 1).
- Suites (2026-12-21 run): lib **11061 passed**, gui **102 passed**; `rstudio`
  bin **10 passed** from the clippy pass, 0 failed.
- rustfmt debt: 695 -> 473 distinct files; the rest is pre-existing in
  untouched files.
- Accessibility (`docs/ACCESSIBILITY-AUDIT.md`, 2026-12-18): all 5 findings
  fixed in `gui.rs`; later A2-101 got an accessible ComboBox name (82e2811)
  and A4-150 an APK Analyzer `labelled_by` (cc75ac4).
- Real bugs landed: `A4-A4.147` apksig, `A2-RS781` motionscene quoting,
  `A2-A2.100` extractstring escape/unescape (14 module tests).
- `BUGFIX-6/9/11/15` (logcat repaint, Gradle output bound, deleted-file undo,
  crash recovery) were verified as working-copy patches but had no `STATUS.md`
  verdict and were not in the live tree at the recorded sources.

## Verification

- Real toolchain (`REAL-TOOLCHAIN-REPORT.md`, 2026-12-21): **4/4 tests PASS**
  (3 real-environment suites + the `real_new_project` continuation) -
  `real_build` 1/1 (2963.07 s), `real_sync` 2/2 (52.89 s), `real_variants` 1/1
  (9.86 s) and the `real_new_project` continuation 1/1 (39.91 s, deployed to
  `dea7de7b7d29`); 0 failures.
- Device integration (`DEVICE-EVIDENCE.md`): `gui_real_run::
  edit_save_and_run_through_the_window` **PASS** - 1 passed, 0 failed, 45.47 s;
  compatibility tier 0 exit 0, operations pass 6 / failed 0 / blocked 0 /
  untested 3 / n/a 3, checks pass 2.
- Full gates (newest first): `GATE-REPORT-14.md` (HEAD 447440d): PASS, **11415
  passed, 0 failed, 7 ignored** - lib **11176**, GUI **169**. `GATE-REPORT-8.md` (HEAD d49dbd9, dirty tree with
  CONSOLIDATED-studio-7 applied): full workspace exit 0, 0 failed, 6 ignored,
  clippy 0 warning blocks (lib 11061, gui 89 at that run). `GATE-REPORT-3.md`
  (2026-12-20, HEAD 7686f33): `verify.ps1` 8/8 steps; workspace **11180 passed,
  0 failed, 6 ignored** across 23 groups. Earlier gate at 6096fa9: **11175
  passed, 0 failed, 6 ignored**.
- Release build (`RELEASE-BUILD-REPORT.md`, 2026-12-21, HEAD fcdad1d):
  `cargo build --locked --release` PASS; `rstudio.exe --help` exit 0, binary
  1,070,592 bytes. Release-mode lib tests: 11050 passed, 2 failed (`StorageFull`
  when D: was full, not assertions).

## Device evidence

- Redmi 6A (`dea7de7b7d29`), Android 9 / API 28, MIUI V11: **40 row PASS**, 0
  FAIL, 1 SKIPPED-API28 (wireless pairing) and 9 BLOCKED, plus the
  `gui_real_run` integration PASS. Blocked rows are emulator/AVD/Wear,
  Compose-only, multi-device or missing test dependencies. The phone is
  disconnected now (dropped off USB mid-pass); cleanup is pending when it
  reconnects.
- Install consent: first adb installs failed with
  `INSTALL_FAILED_USER_RESTRICTED`. Enabling Developer options -> "Install via
  USB" and tapping the on-device "Install via USB?" dialog (Install / Deny,
  10 s countdown) made every tested `adb install` flag combination succeed.
  Consent does not survive uninstall.

## Blocked

- 9 device rows: emulator/AVD-only, Wear, Compose-only, multi-device or
  missing test dependencies (`DEVICE-EVIDENCE.md`).
- Compose preview rendering: needs the external Kotlin/Compose host
  (`.coding-progress/blockers.md`).
- Signed packaging: unsigned candidate only, no signing credentials
  (`packaging/README.md`).
- Linux and macOS: untested (`COMPATIBILITY.md`).
