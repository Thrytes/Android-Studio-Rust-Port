# Day 26 - Twenty more small features + Test Runner / Database Inspector foundations

## Twenty small features (4 waves of 5)

| # | Feature | Module | Wired into |
|---|---|---|---|
| 1 | Mini TOML parser | `tomlmini.rs` | Structure outline for `.toml` |
| 2 | CSV tables | `csvtable.rs` | Preview tab |
| 3 | JSON pointer | `jsonpointer.rs` | JSON Path dialog (Ctrl+Alt+Shift+J) |
| 4 | Shell quoting | `shquote.rs` | device shell commands |
| 5 | Color conversion + WCAG contrast | `colorconv.rs` | Color picker (Ctrl+Alt+Shift+K) |
| 6 | CRC32 | `crc32.rs` | hex view header |
| 7 | MIME types | `mime.rs` | status bar |
| 8 | Natural sort | `sortnatural.rs` | AVD names |
| 9 | UTF-8 boundary helpers | `utf8boundary.rs` | TODO + bookmark labels |
| 10 | Search filter syntax | `searchquery.rs` | Find in Files (`file:`, `case:`) |
| 11 | Markdown lint | `markdownlint.rs` | utility |
| 12 | Manifest summary | `manifestinfo.rs` | Preview tab |
| 13 | Resource folder/name rules | `resname.rs` | New File validation |
| 14 | Style inheritance | `styleparser.rs` | Preview tab for styles.xml |
| 15 | Gradle settings parser | `gradleparser.rs` | Preview tab for build.gradle |
| 16 | ProGuard rules | `proguardparse.rs` | Preview tab for proguard files |
| 17 | Line index | `lineindex.rs` | Find in Files navigation |
| 18 | .env files | `dotenv.rs` | Preview tab |
| 19 | String templates | `stringtemplate.rs` | custom Gradle tasks |
| 20 | Command palette | `commandpalette.rs` | Find Action (Ctrl+Shift+A) |

## Test Runner foundations

| Module | Tests |
|---|---|
| `testreport.rs` - JUnit XML parsing, identities, failed list, stale-report check | 6 |
| `testscope.rs` - test identities, scope labels, Gradle `--tests` args, rerun args | 14 |
| `instrumentation.rs` - instrumented target, `am instrument` args, result parsing, disconnect detection | 10 |

## Database Inspector foundations

| Module | Tests |
|---|---|
| `dbsnapshot.rs` - db/-wal/-shm snapshot plan, safe snapshot dirs, read-only SQL classification | 16 |
| `dbmodel.rs` - database/table/query models, pagination, NULL cells, output cap | 12 |

## Verification

- `cargo build --all-targets`: clean.
- `cargo test`: 1076 library tests, 34 GUI, 8 CLI, 8 LSP, 2 session, 1 terminal,
  and the doctest - all green.
- Bugs caught during integration: a doctest that only fails under `cargo test`
  (standalone `rustc --test` never runs doctests), and an ambiguous empty-slice
  assertion in `dbmodel`'s tests.

## Honest gaps

The Test Runner and Database Inspector have their parsing/model layers and
tests, but the GUI tool windows and the live Gradle/device execution are not
wired yet. Read-only SQLite access (rusqlite) and the Notes fixture app are the
next step. The debugger event loop and layout editor depth remain from
`docs/re/day-24-big-features.md`.
