# Benchmarks

Two `harness = false` bench executables, registered in `Cargo.toml` and never
shipped:

- `ide.rs` - micro-benchmarks of hot library and headless-startup paths.
- `soak.rs` - a long-running stability cycle that samples process memory.

## How to run

From the project root:

```powershell
cargo bench --bench ide -- --runs 5
cargo bench --bench ide -- --runs 5 --json

cargo bench --bench soak -- --seconds 120
cargo bench --bench soak -- --seconds 120 --json
```

`--runs` defaults to 5 and `--seconds` defaults to 60. `--json` prints one JSON
object per line (per case for `ide`, per memory sample plus a summary for
`soak`). Cargo also passes `--bench`/`--test`; the harnesses ignore them.

## What each case measures

One line per case, in the order the tables report them.

**Highlighting**

- `highlight_full` - tokenise a 2000-line (~110 KB) Kotlin source in one pass.
- `highlight_incremental_one_line` - edit one line and re-tokenise
  incrementally from the cached token list.

**Editor primitives**

- `bracket_match_nested_200` - find the matching bracket in 200 nested
  parentheses.
- `livetemplate_fill_mirror` - fill one live-template slot and mirror the value
  into its repeated placeholder.

**Indexing**

- `line_index_lookup_x1000` - 1000 offset to line/column lookups in a
  prebuilt `LineIndex`.
- `line_index_build_10k` - build a `LineIndex` over 10k lines, then 1000
  lookups against it.

**Diff/search**

- `diff_large` - `diff::diff_lines` over two 5k-line texts with 10 changed
  lines.
- `find_in_files_generated` - the pure project search
  (`findinfiles::occurrences`) over 50 generated in-memory files.
- `fuzzy_rank_10k` - rank 10k candidate paths for a fuzzy file query.

**Formatting**

- `json_format_medium` - format a small pretty-printed JSON document.
- `json_format_large` - format a ~500 KB JSON document.

**Startup/workspace**

- `studio_open_fixture` - `Studio::new` + `load_project` on
  `fixtures/variants-app`, with `restore_session` off.
- `project_index_fixture` - `ProjectIndex::build` over the fixture's source
  files.
- `workspace_restore_fixture` - parse a seeded saved session and restore it
  against a disk list where every third tab is missing.

**Stress**

- `studio_open_stress` - `Studio::new` + `load_project` on a generated project
  of 500 Kotlin files (~40 lines each) plus Gradle files.
- `project_index_stress` - `ProjectIndex::build` over those 502 generated
  files.

**Large file**

- `large_file_open_10mb` - `Document::open` of a 10,000,052-byte Kotlin file
  plus the first 200 lines tokenised (first-viewport step).
- `large_file_full_highlight_10mb` - full-file tokenisation of the same text,
  kept separate from the open cost.

**Interactive**

- `tab_switch_fixture` - switch between two neighbouring open tabs and run
  `Studio::refresh_highlight` on the active buffer.
- `undo_100_edits` - 100 recorded command edits undone in a loop; the row is
  the whole run, so per-undo cost is the median divided by 100.

**Soak (`soak.rs`)**

- One cycle: open the fixture, edit as one undoable command, refresh
  highlighting, rebuild the project index, undo, switch tabs and refresh,
  drop the Studio. Working set is sampled every 10 cycles and the summary
  reports cycles, errors and first/last/peak memory.

## Measurement discipline

- Always measure the release profile (`cargo bench`), on the same machine,
  power mode and cache state; compare revisions, not machines.
- Separate cold and warm runs. `ide.rs` warms each case once before sampling;
  startup cases build a fresh `Studio`/document per sample so open cost is
  included.
- Report median and p95 together with the sample count. **Never mix sample
  sizes in one table** - a 3-run and a 5-run median are different numbers.
- A model-level micro-benchmark never proves a GUI target. GUI/startup memory
  metrics marked `unmeasured` in `BENCHMARKS.md` stay unmeasured until a GUI
  harness measures them.
- Never claim a speedup by postponing indexing or disabling a competing
  feature.

## How to add a case

1. Add it in `benchmarks/ide.rs` using the existing `Row` and `measure(name,
   runs, closure)` helpers. When setup must stay out of the timed region, use
   `measure_with_setup(name, runs, setup, closure)` (see `undo_100_edits`).
2. Keep setup (building inputs, opening files, preparing a document) outside
   the timed closure.
3. Name it descriptively: subject plus scale, e.g. `diff_large`,
   `line_index_build_10k`.
4. `std::hint::black_box` the result so the optimiser cannot drop the work.
5. Run it and append the **actual printed** median/p95 to `BENCHMARKS.md` -
   never hand-edit numbers.

## Where the history lives

- [`../BENCHMARKS.md`](../BENCHMARKS.md) - latest-results summary, every dated
  run table (3-run and 5-run tables kept separate) and the payload sizes.
- This directory - `ide.rs` and `soak.rs`, the harnesses that produced them.
