# Changelog

All notable changes are recorded here. The project is pre-1.0, so entries are
grouped by date rather than by release.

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
