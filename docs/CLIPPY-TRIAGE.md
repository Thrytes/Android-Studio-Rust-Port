# Clippy triage

Pre-existing lint debt in the Rust Studio workspace, recorded so it can be
worked down deliberately instead of blocking every pull request.

## Command used

```powershell
$env:CARGO_INCREMENTAL='0'; $env:RUST_MIN_STACK='67108864'; $env:CARGO_PROFILE_DEV_DEBUG='0'
cargo clippy --locked --all-targets
```

Run hidden with stdout and stderr captured to
`%TEMP%\opencode\clippy-current.log`. The command exits `0` (warnings only, no
errors). All diagnostics arrive on stderr; stdout is empty.

## Totals

| Metric | Count |
| --- | --- |
| Raw warning blocks | 708 |
| Distinct lints | 66 |
| Files with at least one warning | 338 |

Previous recorded run: **649 warning blocks / 60 distinct lints**, so this run
is **+59 warnings / +6 lints**. The raw count is every warning block printed
across all targets. Cargo compiles the library, both binaries and the test
targets separately, so the same source warning can be counted more than once;
the per-target summary lines at the end of the log say so explicitly. Treat 708
as the size of the output, not 708 unique source locations.

## Warnings by lint

| Lint | Count |
| --- | ---: |
| `unnecessary_map_or` | 243 |
| `manual_pattern_char_comparison` | 119 |
| `needless_lifetimes` | 36 |
| `dead_code` | 21 |
| `manual_strip` | 18 |
| `unnecessary_sort_by` | 18 |
| `manual_is_multiple_of` | 17 |
| `needless_borrow` | 16 |
| `chunks_exact_to_as_chunks` | 15 |
| `question_mark` | 15 |
| `double_ended_iterator_last` | 12 |
| `type_complexity` | 12 |
| `collapsible_match` | 11 |
| `manual_contains` | 9 |
| `neg_cmp_op_on_partial_ord` | 9 |
| `new_without_default` | 9 |
| `redundant_closure` | 8 |
| `needless_range_loop` | 7 |
| `cloned_ref_to_slice_refs` | 6 |
| `while_let_loop` | 6 |
| `collapsible_if` | 5 |
| `should_implement_trait` | 5 |
| `tabs_in_doc_comments` | 5 |
| `bool_assert_comparison` | 4 |
| `explicit_counter_loop` | 4 |
| `manual_checked_ops` | 4 |
| `manual_flatten` | 4 |
| `manual_repeat_n` | 4 |
| `redundant_guards` | 4 |
| `too_many_arguments` | 4 |
| `chars_next_cmp` | 3 |
| `doc_lazy_continuation` | 3 |
| `int_plus_one` | 3 |
| `trim_split_whitespace` | 3 |
| `while_let_on_iterator` | 3 |
| `byte_char_slices` | 2 |
| `clone_on_copy` | 2 |
| `collapsible_str_replace` | 2 |
| `derivable_impls` | 2 |
| `format_in_format_args` | 2 |
| `io_other_error` | 2 |
| `len_without_is_empty` | 2 |
| `manual_div_ceil` | 2 |
| `needless_return` | 2 |
| `ptr_arg` | 2 |
| `result_large_err` | 2 |
| `useless_vec` | 2 |
| `bool_comparison` | 1 |
| `cmp_owned` | 1 |
| `deprecated` | 1 |
| `empty_line_after_doc_comments` | 1 |
| `explicit_auto_deref` | 1 |
| `filter_next` | 1 |
| `if_same_then_else` | 1 |
| `implicit_saturating_sub` | 1 |
| `items_after_test_module` | 1 |
| `len_zero` | 1 |
| `manual_inspect` | 1 |
| `manual_map` | 1 |
| `manual_range_contains` | 1 |
| `needless_late_init` | 1 |
| `permissions_set_readonly_false` | 1 |
| `unnecessary_cast` | 1 |
| `unused_mut` | 1 |
| `useless_borrows_in_formatting` | 1 |
| `useless_format` | 1 |

## Top 15 files

| File | Warnings |
| --- | ---: |
| `src/studio.rs` | 31 |
| `src/gui.rs` | 28 |
| `src/resrename.rs` | 11 |
| `src/inspections.rs` | 9 |
| `src/adddependency.rs` | 9 |
| `src/benchmarkdata.rs` | 9 |
| `src/selectionhighlight.rs` | 8 |
| `src/uihierarchy.rs` | 8 |
| `src/javatokotlin.rs` | 7 |
| `src/completionrank.rs` | 6 |
| `src/usagescope.rs` | 6 |
| `src/compositebuild.rs` | 6 |
| `src/movestatic.rs` | 6 |
| `src/encapsulate.rs` | 5 |
| `src/jninav.rs` | 5 |

## Triage plan

- **Mechanical fixes** (low risk, batch with `cargo clippy --fix` and review the
  diff): most of the high-volume style lints, starting with
  `unnecessary_map_or` (243), `manual_pattern_char_comparison` (119),
  `needless_lifetimes` (36), `manual_strip` (18), `unnecessary_sort_by` (18),
  `manual_is_multiple_of` (17), `needless_borrow` (16),
  `chunks_exact_to_as_chunks` (15), `question_mark` (15),
  `double_ended_iterator_last` (12), `collapsible_match` (11),
  `manual_contains` (9), `redundant_closure` (8), `needless_range_loop` (7),
  `cloned_ref_to_slice_refs` (6) and `while_let_loop` (6). Also batch the
  test-only assertion cleanups such as `bool_assert_comparison` (4) and
  `useless_vec` (2). Do one lint per commit and keep the full test suite green;
  split `unnecessary_map_or` and `manual_pattern_char_comparison` by directory.
- **Needs review before changing** (design notes): `dead_code` (21 - 20 unused
  dialog functions in `src/gui.rs` plus `mcp_call` in `src/main.rs`),
  `type_complexity` (12), `new_without_default` (9),
  `neg_cmp_op_on_partial_ord` (9), `should_implement_trait` (5),
  `too_many_arguments` (4), `result_large_err` (2),
  `len_without_is_empty` (2), `permissions_set_readonly_false` (1 -
  `set_readonly(false)` makes files world-writable on Unix), `deprecated` (1 -
  `egui::Id::new`) and `items_after_test_module` (1 - move items before the
  test module). These touch public shapes, platform permissions or semantics,
  so a fix may need an API decision rather than a mechanical rewrite.
- **Test code only**: the path-based heuristic finds 3 warnings under `tests/`
  (one each in `gui.rs`, `gui_real_run.rs` and `workflow_e2e.rs`); in-file
  `#[cfg(test)]` warnings add more and are not separately counted here. Fixing
  them does not change shipped behaviour but keeps the suite honest; do them
  with the mechanical batch.
- **Hot spots**: start with `src/studio.rs` (31) and `src/gui.rs` (28), then
  `src/resrename.rs` (11), `src/inspections.rs` (9), `src/adddependency.rs` (9)
  and `src/benchmarkdata.rs` (9). `src/gui.rs` carries many `dead_code` warnings
  from unused dialog functions; that is a design decision, not a style fix.

## New files this session

Most of these warnings are pre-existing debt; new files were not separately
measured. Git history was not consulted (the task forbids git), so no file is
claimed to be warning-free on the strength of being new.

## Recount after writing this file

Re-ran the exact command after writing this file (no source changes). Cargo
replayed cached diagnostics in 4.77s: exit `0`, 707 warning blocks reprinted,
same 66 distinct lints and 338 files. The per-target summaries still match the
first full run: `rstudio` (lib) 674 warnings, (lib test) 701 warnings with 673
duplicates, 1 warning each for the `soak` bench, the `rust-studio` binary, the
`rstudio` binary, and the `workflow_e2e`, `gui_real_run` and `gui` tests; the
`rust-studio` test target reports 1 duplicate. The one-block difference is a
cached-replay artifact (one `int_plus_one` block was not reprinted), not a
source change; the first full run's **708** raw blocks remain the recorded
total.

## Mechanical lint pass (priority lints, allowed files)

Scope: `src/*.rs` excluding `studio.rs`, `gui.rs`, `lib.rs` and `main.rs`.
Priority lints: `unnecessary_map_or`, `manual_pattern_char_comparison`,
`needless_lifetimes`, `manual_strip`, `unnecessary_sort_by`. Each group of
about 10 files was followed by `cargo test --locked --lib` (11052 passed, 0
failed).

| Metric | Before | After | Delta |
| --- | ---: | ---: | ---: |
| Priority-lint warning blocks in allowed files | 428 | 0 | -428 |
| All-target warning blocks (whole workspace) | 708 | 263 | -445 |
| Distinct lints (whole workspace) | 66 | 63 | -3 |
| Files with at least one warning | 338 | 150 | -188 |

| Priority lint (allowed files) | Before | After |
| --- | ---: | ---: |
| `unnecessary_map_or` | 241 | 0 |
| `manual_pattern_char_comparison` | 119 | 0 |
| `needless_lifetimes` | 36 | 0 |
| `manual_strip` | 18 | 0 |
| `unnecessary_sort_by` | 14 | 0 |

`cargo clippy --locked` (default targets) after the pass: 230 warning blocks
(`rstudio` lib 228, `rust-studio` bin 1, `rstudio` bin 1).

42 allowed files changed. The shared files `src/studio.rs`, `src/gui.rs`,
`src/lib.rs` and `src/main.rs` were not edited.

## Mechanical lint pass (remaining non-priority, allowed files)

Fresh hidden `cargo clippy --locked --all-targets` run after the priority pass.
Machine-applicable suggestions were applied only in `src/*.rs`, excluding
`studio.rs`, `gui.rs`, `lib.rs` and `main.rs`; design lints were left alone.

| Metric | Before | After | Delta |
| --- | ---: | ---: | ---: |
| Warning blocks in allowed files | 215 | 0 | -215 |
| All-target warning blocks (whole workspace) | 263 | 47 | -216 |
| Distinct lints (whole workspace) | 63 | 29 | -34 |
| Files with at least one warning | 150 | 8 | -142 |

The remaining 47 blocks are outside the allowed module set: 41 in the shared
files (`studio.rs` 30, `gui.rs` 10, `main.rs` 1) and 6 in test/bench targets.
Each group of about 10 files was followed by `cargo test --locked --lib`
(11052 passed, 0 failed). 39 allowed files changed in this pass.

## Test and bench lint pass

Hidden `cargo clippy --locked --all-targets` before and after the fixes:

| Metric | Before | After | Delta |
| --- | ---: | ---: | ---: |
| Warning blocks in test/bench targets | 6 | 0 | -6 |
| All-target warning blocks (whole workspace) | 47 | 41 | -6 |
| Distinct lints (whole workspace) | 29 | 25 | -4 |
| Files with at least one warning | 8 | 3 | -5 |

The six fixed blocks were `unnecessary_cast` at
`src/bin/rust_studio.rs:40`, `manual_contains` at `tests/gui.rs:845`,
`type_complexity` at `tests/gui.rs:2590`, `len_zero` at
`tests/gui_real_run.rs:142`, `cloned_ref_to_slice_refs` at
`tests/workflow_e2e.rs:504`, and `manual_is_multiple_of` at
`benchmarks/soak.rs:191`.

All 41 remaining blocks are in the shared owner-locked files:
`studio.rs` 30, `gui.rs` 10, `main.rs` 1.

Proof: `cargo test --locked --test gui` (67 passed), `cargo test --locked --lib`
(11052 passed, 0 failed), `cargo test --locked --test gui_real_run` (1 ignored),
`cargo test --locked --test workflow_e2e` (12 passed), plus a successful
`cargo test --locked --bench soak --no-run` and
`cargo check --locked --bin rust-studio`.

## Mechanical lint pass (default targets, allowed files)

Independent follow-up on the same allowed module set, measured with
`cargo clippy --locked` (default targets, JSON diagnostics) before and after:
machine-applicable suggestions plus hand fixes for `filter_next`,
`question_mark`, `collapsible_match`, `while_let_loop`, `manual_is_multiple_of`,
`chunks_exact_to_as_chunks`, `double_ended_iterator_last`, `needless_borrow`,
`manual_contains`, `new_without_default`, `neg_cmp_op_on_partial_ord`,
`manual_checked_ops`, `derivable_impls`, `len_without_is_empty`,
`type_complexity` (type aliases) and similar mechanical lints.

| Metric | Before | After | Delta |
| --- | ---: | ---: | ---: |
| Warning blocks in allowed files | 194 | 0 | -194 |
| Files with at least one warning (allowed) | 132 | 0 | -132 |
| All-target warning blocks (whole workspace) | 230 | 36 | -194 |

`cargo test --locked --lib`: 11052 passed, 0 failed, both before and after.
The shared files `studio.rs`, `gui.rs`, `lib.rs` and `main.rs` were not edited;
the remaining 36 blocks are all outside the allowed module set.

## Final cleanup numbers

| Metric | Value |
| --- | ---: |
| Clippy warning blocks in allowed files | 0 |
| Workspace warning blocks (test-target pass) | 47 -> 36 |
| rustfmt debt (distinct files failing `cargo fmt --check`) | 695 -> 473 |

The newest whole-workspace figure is **36** warning blocks (`cargo clippy
--locked`, default targets); the earlier all-target pass recorded 47. The
remaining rustfmt debt is pre-existing in untouched files - shared files and
modules outside the allowed set - while every changed non-shared module now
passes `rustfmt --edition 2021 --check`.

## Shared-file lint pass

The owner-locked shared files were cleaned in small groups.
`cargo test --locked --lib` ran after each group, and
`cargo test --locked --test gui` ran for `gui.rs` changes.

| Metric | Before | After | Delta |
| --- | ---: | ---: | ---: |
| All-target warning blocks | 41 | 0 | -41 |
| `studio.rs` | 30 | 0 | -30 |
| `gui.rs` | 10 | 0 | -10 |
| `main.rs` | 1 | 0 | -1 |

All three remaining blocks were resolved. `collapsible_match` was removed by
restructuring the match into an exhaustive `if let Some(loaded)` with a nested
`if`/`else if`. `items_after_test_module` was removed by moving the two
trailing dialog functions before the test module, leaving the test module at
the end of `gui.rs`. `too_many_arguments` is a deliberate flat public API; it
keeps an explicit `#[allow(clippy::too_many_arguments)]` with a doc reason.

Final `cargo clippy --locked --all-targets`: **0 warning blocks**.

Suites: `cargo test --locked --lib` 11061 passed, 0 failed;
`cargo test --locked --test gui` 102 passed, 0 failed;
`cargo test --locked --bin rstudio` 10 passed, 0 failed.

Files changed: `src/studio.rs`, `src/gui.rs`, `src/main.rs`.
