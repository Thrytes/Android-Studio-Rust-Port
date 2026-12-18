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
