# Changelog

All notable changes are recorded here. The project is pre-1.0, so entries are
grouped by date rather than by release.

## Unreleased

### Added

- Headless CLI subcommands for `rstudio` (`run`, `open`, `sync`, `build`, `test`,
  `inspect`, `dependencies`, `profile`) and a read-only MCP stdio server
  (`rstudio mcp`) serving the same read-only operations.
- A reproducible benchmark harness, with measured micro-benchmarks recorded in
  `BENCHMARKS.md`.
- Project Intelligence: a grouped, searchable project map with collapsible
  sections.
- Change Impact analysis with dependents, modules and probable tests.
- A navigable Type Hierarchy popup on `Ctrl+H`.
- Linked live-template editing: placeholder sessions navigate slots and fill
  mirrors, wired into the editor.
- Replace in Files from a preview with per-line checkboxes.
- Nested composite-build discovery from each build's own settings.
- The sync dependency graph carried through Studio and the CLI.
- Release and community docs (`ARCHITECTURE.md`, `BENCHMARKS.md`,
  `COMPATIBILITY.md`, `ROADMAP.md`, GitHub issue and pull-request templates,
  `CODE_OF_CONDUCT.md`), a CI workflow and portable packaging scripts.

### Changed

- Editor syntax highlighting is incremental: only changed lines are
  re-tokenised.
- Completion ranking uses the actual receiver type.
- Formatting is selection-aware: Java is formatted locally, and Java and Kotlin
  format only the selected range.
- Find Usages falls back to scope-aware local matching when no Kotlin server is
  running.

### Fixed

- `widen_range` no longer scans the whole document, which unblocks fast
  incremental highlighting.

## 2026-12-21

Overnight integration commit `fcdad1d` (feat: land overnight integration work).
Gate: lib 11052 passed, 0 failed; GUI 67 passed, 0 failed.

### Highlighting

- perf(highlight): `push_token` builds `kind:text` once in a preallocated
  buffer; `highlight_full` is 2.00x faster in interleaved runs (tests green).

### GUI

- test(gui): dialog regression tests now pass for call, cellular, compare APK,
  packaged resources and temperature; the macro record/replay chord is
  restored.

### Lint cleanup

- chore(clippy): mechanical lint fixes across non-shared modules -
  priority-lint warning blocks in allowed files go from 428 to 0 (see
  `docs/CLIPPY-TRIAGE.md`).

### Docs

- docs(wiring): final wiring-queue verdicts - 25 already covered, 12 patch
  applied, 1 blocked, 1 queued.
- docs: follow-up markdown audit - broken paths, superseded triage and stale
  current-state claims corrected; historical `docs/re/` snapshots kept labeled
  as such.

## 2026-12-20

Session of gated proposal integration. Each commit was gated before landing
(lib suite 10590 -> 11052 passing; gui suite 58 -> 62 passing; the last full run
recorded 11175 passed, 0 failed, 6 ignored across 23 targets). The two gui
assertions (`problems_tab_reports_no_problems_when_idle`,
`test_results_chooser_reopens_an_exported_run`) were caused by a stacked gui
patch; an earlier bisect note calling them pre-existing/flaky was wrong because
its control copy was not at HEAD.

### Studio shared-file integration

- feat(studio): consolidate pending proposals into `studio.rs` (0f17f0a) - 30
  clean, 84 hand-merged, 61 retired as present, 28 dropped as fully present;
  dedupe removed 97 identical test fns, 68 struct fields and 67 initializer
  entries.
- feat(studio): consolidate proposal round 2 and advance register lanes
  (04b4fe3) - 12 clean, 95 hand-merged, 46 retired, 83 dropped; the missing
  `Studio::port_forwards()` helper was restored.
- feat(studio): consolidate all studio proposals round 3 and close the
  721-800 register range (e1fbf81) - 42 clean, 63 hand-merged, 174 retired,
  62 dropped as symbol collisions; 46 register rows verified already covered.
- feat(studio): consolidate the A4 proposal batch into `studio.rs` (ed39c05) -
  39 clean, 36 hand-merged, 8 retired, 1 dropped; duplicate audit reconciled
  three same-name methods.
- feat(studio): integrate editor, layout, device and git proposal batches
  (d49566c) - 10 A1, 15 A2, 7 A4 and 11 A6 wiring patches.
- feat(studio): integrate the second proposal sweep and downstream lane work
  (4e451ca) - A1/A2/A3/A5 rows, with move-class conflicts reconciled by hand.
- feat(studio): consolidate studio proposals round 4 (d0b20de) - 3 clean, 28
  hunk-pass, 4 hand-merged, 46 retired as present; duplicate audit removed 30
  duplicate test blocks and reconciled macro/density fields.

### GUI shared-file integration

- feat(gui): consolidate gui proposals and finish their studio halves
  (e45ab60) - 18 proposals applied, 28 retired; find preserve-case
  replacement (RS-454) and method separator lines (RS-458) hand-finished.
- feat(gui): consolidate gui proposals round 2 (a8a078c) - 6 exact, 46
  retired by content, 12 by exact reverse; 111 queued for individual rebases.
- feat(gui): revalidate and reapply the safe gui patch subset (4e504eb) - 15
  kept, 12 rejected, 6 applied, 9 reverted as a stacked interaction.
- feat(gui): apply rebased dialogs - overwrite mode, nine-patch, theme
  inheritance, data binding and view binding (925bb1d).
- feat(gui): apply rebased A6 git dialogs (6278b15) - compare dirs, sync
  scroll, next changed file, historical file, copy contents.
- feat(gui): apply rebased git and gradle-home dialogs (6096fa9) - A6-069..073
  re-applied; A4-086 now passes both named GUI tests alone.
- feat(gui): apply ten rebased gui dialogs in validated groups (7ad6283) - 10
  kept (A2-064/087/088/089/090/092/093/102, A4-052/153), 2 reverted: A2-095 no
  longer applied and A2-101 had an unnamed ComboBox that broke the
  accessibility audit.
- feat(gui): keep A2-101 with an accessible name, confirm A2-095 already live
  (82e2811) - layout-attribute ComboBox named for accesskit (role ComboBox);
  A2-095 reverse-applied as already present.
- feat(gui): land gui consolidations, shortcut fixes, studio perf win and docs
  audits (f09bbf0) - CONSOLIDATED-gui-3 (30 hunks + 9 already present), header
  guard reimplemented, build-panel stretch fixed; Ctrl+R no longer swallows
  every Ctrl+Alt(+Shift)+R chord (Copy Reference -> Ctrl+Alt+Shift+Y, Override
  Members -> Ctrl+Alt+Shift+G, Open File keeps Ctrl+O) with three new GUI
  regression tests; `load_project` duplicate work removed (fixture open 19.26 ->
  10.59 ms median, stress 140.02 -> 42.23 ms; shared-machine caveat recorded).
- feat(gui): wire A2-099 shortcut and retire the header guard (c3f34fb) - the
  nine-patch seam dialog shortcut is applied live; GUARD-header-row was already
  landed earlier with A4-088/090, so the guard is retired with an empty diff.

### Debugger

- feat(debugger): consolidate debugger subsystem proposals (cbedbec) - 3
  hand-merged (watchpoint commands, single-test debug plan, network response
  override), 10 retired; debug gate 183 passed.

### Performance and accessibility

- feat: second perf win, watchpoint test and a11y-named analyzer input
  (cc75ac4) - `filewatch::walk` uses `DirEntry::file_type` instead of
  `is_dir` + metadata (stress open 32.0 -> 20.3 ms, 1.58x; fixture 1.25x
  directional; filewatch tests 8 passed); A4-150 kept with `labelled_by` on the
  APK Analyzer input and A6-079 kept at its correct `git_view` anchor; A5-041
  watchpoint GUI test merged and `density_inspect_open` added.

### Wiring and module frontier

- feat(wiring): advance parity catalog, shared wiring and debugger integration
  (4bee350) - 140 module files with unit tests; validated support patches for
  RS-69/70/79/95/122/140/141/144/145/167/168/173/444 plus coverage gutter
  RS-224; A5-042 applied to the debugger.
- feat(wiring): wire studio and gui panels for device, debugger and git rows
  (5ed36cf) - 23 A5 wiring patches, support patches RS-142 and RS-323, the
  SUPPORT-RS-201 debugger batch, 11 A6 git patches and the CPU Profile /
  Method Trace / Heap Dump palette windows.

### Docs and repository

- style: normalize studio.rs line endings to LF (7686f33) - the last
  integration stored the file with CRLF; the repository convention (LF in the
  blob) is restored, content unchanged.
- docs: refresh changelog, handoff and wiring queue for the session (2ac9614) -
  WIRING-QUEUE gains a verdict column and HANDOFF records the 11175-passed full
  gate and retracts the wrong flaky bisect note; 31 leftover gui.rs lines from a
  partially reversed patch batch carried (GUI suite 58/0 green at this state).
- docs: audit and refresh every root and docs markdown against the tree
  (99e459b) - README, AGENTS, ARCHITECTURE, ROADMAP, BENCHMARKS,
  RELEASE-CHECKLIST, THIRD_PARTY_NOTICES, mcp, FIRST-CONTRIBUTION, SHORTCUTS and
  the accessibility/action/clippy audits corrected to the real source,
  dependency list and test counts.

### Fixes

- fix(location): reconcile location replay APIs and repair UTF-8 mojibake in
  tests (b54d54e) - one paced `poll()` on the `step()` core, `start()` with
  device/emulator validation and `stop()`; 12 test literals repaired against
  their committed originals.

## 2026-12-13

### Compose preview

- Preview group selector filters the Compose Preview list by declared group.
- Recomposition counters are attributed to a source-derived composable tree
  and shown in tree order with coverage.
- `@PreviewLightDark` expands into light and night targets; a night target
  resolves `values-night` themes and shows the resolved background.
- Preview string references resolve against project resources for the
  annotation locale.
- Font-scale text wrapping is estimated and shown in the preview configuration.

### Tooling

- Added a disconnected-module audit: declared modules with no textual caller
  are reported as a review signal.

### Repository

- Added `LICENSE-MIT`, `LICENSE-APACHE`, `CONTRIBUTING.md` and `SECURITY.md`.
