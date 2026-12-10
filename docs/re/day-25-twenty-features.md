# Day 25 - Twenty small features (4 waves of 5)

Twenty dependency-free modules from parallel subagents, wired into the app in
four waves.

| # | Feature | Module | Wired into |
|---|---|---|---|
| 1 | Fuzzy Go to File ranking | `fuzzy.rs` | Go to File candidates |
| 2 | Indent conversion (tabs/spaces) | `spaces.rs` | Convert dialog line actions |
| 3 | Hard wrap / unwrap at 80 | `wordwrap.rs` | Convert dialog line actions |
| 4 | Column alignment | `tabsalign.rs` | Convert dialog (Align assignments) |
| 5 | Hex viewer for binary files | `hexdump.rs` | Opening a binary file |
| 6 | Human byte sizes | `byteunit.rs` | APK analyzer, device files, shares, history |
| 7 | Pluralization | `pluralize.rs` | Find in Files, git, TODO labels |
| 8 | Duration formatting | `durationfmt.rs` | Running build elapsed time |
| 9 | Semantic versions | `semver.rs` | utility (version checks) |
| 10 | Maven coordinates | `artifactcoords.rs` | Dependency list labels |
| 11 | Gradle dependency tree | `dependencytree.rs` | Dependencies window |
| 12 | Structured build errors | `builderror.rs` | Problems tab |
| 13 | Structured logcat + tag filter | `logcatfilter.rs` | Logcat view |
| 14 | URL parsing | `urlparse.rs` | utility (HTTP panel) |
| 15 | Unified diff parsing | `patchparser.rs` | Git panel Diff |
| 16 | .gitignore rules | `ignore.rs` | TODO scan |
| 17 | `File.kt:12` navigation queries | `gotoquery.rs` | Go to File |
| 18 | File icon model | `fileicons.rs` | Project tree badges |
| 19 | Git log parsing | `gitlog.rs` | Git panel log |
| 20 | Branch list parsing | `branchlist.rs` | Git panel branches |

## Verification

- Build clean, zero warnings.
- Full suite green: library tests (all modules included) plus 34 GUI,
  8 CLI, 8 LSP, 2 session, 1 terminal.
- Bugs caught by integration tests along the way: UTF-16 files mistaken for
  binary by the hex view (BOM now wins), and save actions mutating a buffer
  whose save was refused (now gated on a conflict pre-check).

## Honest gaps

- `urlparse` and `semver` are delivered and tested but not yet driving UI
  (the HTTP request runner is not built).
- The 20 features are small by design; the big debugger and layout-editor
  tracks remain partial (`docs/re/day-24-big-features.md`).
