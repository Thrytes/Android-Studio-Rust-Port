# Day 27 - Twenty more small features (4 waves of 5)

Another twenty dependency-free modules from parallel subagents, integrated in
waves.

| # | Feature | Module | Wired into |
|---|---|---|---|
| 1 | Range sets | `rangeset.rs` | utility (diagnostics/hunks) |
| 2 | HTML entities | `htmlentities.rs` | Markdown preview text |
| 3 | POSIX command splitting | `shellsplit.rs` | utility (terminal input) |
| 4 | Windows argv splitting | `winargs.rs` | utility (subprocess args) |
| 5 | Version ranges | `versionrange.rs` | utility (dependency checks) |
| 6 | IP addresses / host:port | `ipaddr.rs` | pairing dialog accepts `host:port` |
| 7 | Base64url | `base64url.rs` | utility (tokens) |
| 8 | UUID formatting | `uuidfmt.rs` | utility |
| 9 | Levenshtein suggestions | `levenshtein.rs` | Go to File "did you mean" |
| 10 | Word diff | `diffwords.rs` | utility (diff viewer) |
| 11 | ASCII tables | `tablefmt.rs` | utility |
| 12 | Canonical JSON | `jsoncanon.rs` | Convert dialog |
| 13 | XML minify | `xmlmin.rs` | Convert dialog |
| 14 | SQL formatter | `sqlformat.rs` | Convert dialog |
| 15 | Stack traces | `stacktrace.rs` | Test Results failure links |
| 16 | Markdown outline | `mdoutline.rs` | Structure window for `.md` |
| 17 | CODEOWNERS | `codeowners.rs` | owners next to git-changed files |
| 18 | Android keycodes | `keycodes.rs` | Running Devices key buttons |
| 19 | dp/px density | `density.rs` | layout preview size line |
| 20 | API levels | `apilevels.rs` | AVD wizard image labels |

## Also advanced

- **Test Runner**: Test Results tab loading JUnit XML with stale-report
  protection, clickable failure frames, `test_results_directory()`.
- Four big-feature modules from the previous batch (`testreport`, `testscope`,
  `instrumentation`, `dbsnapshot`) were declared in `lib.rs` - they had been
  written but their tests were silently not running.

## Verification

- `cargo build --all-targets`: clean.
- `cargo test`: 1275 library tests plus all integration suites and the doctest.

## Still open

- Two big features from the latest ticket: **System Trace profiler** and
  **Compose Preview** - neither has its checkpoint proven yet.
- The workflow-parity ticket (open -> navigate -> rename -> test -> run).
- Debugger event loop, Database Inspector GUI, embedded mirror acceptance run.
