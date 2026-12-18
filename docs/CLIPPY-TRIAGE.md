# Clippy triage

Pre-existing lint debt in the Rust Studio workspace, recorded so it can be
worked down deliberately instead of blocking every pull request.

## Command used

```powershell
cargo clippy --locked --workspace --all-targets
```

Run hidden with stdout and stderr captured. The command exits `0` (warnings
only, no errors). All diagnostics arrive on stderr; stdout is empty.

## Totals

| Metric | Count |
| --- | --- |
| Raw warning blocks | 649 |
| Distinct lints | 60 |
| Files with at least one warning | 324 |

The raw count is every warning block printed across all targets. Cargo
compiles the library, both binaries and the test targets separately, so the
same source warning can be counted more than once; the per-target summary
lines at the end of the log say so explicitly. Treat 649 as the size of the
output, not 649 unique source locations.

## Warnings by lint

| Lint | Count |
| --- | ---: |
| `unnecessary_map_or` | 228 |
| `manual_pattern_char_comparison` | 118 |
| `needless_lifetimes` | 35 |
| `unnecessary_sort_by` | 17 |
| `manual_strip` | 17 |
| `manual_is_multiple_of` | 16 |
| `question_mark` | 15 |
| `chunks_exact_to_as_chunks` | 14 |
| `needless_borrow` | 14 |
| `double_ended_iterator_last` | 13 |
| `collapsible_match` | 11 |
| `neg_cmp_op_on_partial_ord` | 9 |
| `manual_contains` | 9 |
| `type_complexity` | 9 |
| `new_without_default` | 8 |
| `needless_range_loop` | 7 |
| `while_let_loop` | 6 |
| `collapsible_if` | 5 |
| `tabs_in_doc_comments` | 5 |
| `redundant_closure` | 5 |
| `should_implement_trait` | 4 |
| `manual_repeat_n` | 4 |
| `manual_checked_ops` | 4 |
| `explicit_counter_loop` | 4 |
| `manual_flatten` | 4 |
| `cloned_ref_to_slice_refs` | 4 |
| `redundant_guards` | 4 |
| `int_plus_one` | 3 |
| `trim_split_whitespace` | 3 |
| `chars_next_cmp` | 3 |
| `too_many_arguments` | 3 |
| `doc_lazy_continuation` | 3 |
| `while_let_on_iterator` | 3 |
| `ptr_arg` | 2 |
| `clone_on_copy` | 2 |
| `result_large_err` | 2 |
| `collapsible_str_replace` | 2 |
| `manual_div_ceil` | 2 |
| `byte_char_slices` | 2 |
| `io_other_error` | 2 |
| `format_in_format_args` | 2 |
| `useless_vec` | 2 |
| `dead_code` | 2 |
| `derivable_impls` | 2 |
| `needless_return` | 2 |
| `len_without_is_empty` | 2 |
| `useless_format` | 1 |
| `if_same_then_else` | 1 |
| `manual_range_contains` | 1 |
| `bool_assert_comparison` | 1 |
| `needless_late_init` | 1 |
| `explicit_auto_deref` | 1 |
| `bool_comparison` | 1 |
| `filter_next` | 1 |
| `manual_map` | 1 |
| `cmp_owned` | 1 |
| `implicit_saturating_sub` | 1 |
| `useless_borrows_in_formatting` | 1 |
| `len_zero` | 1 |
| `unnecessary_cast` | 1 |

## Top 15 files

| File | Warnings |
| --- | ---: |
| `src/studio.rs` | 18 |
| `src/resrename.rs` | 11 |
| `src/benchmarkdata.rs` | 10 |
| `src/adddependency.rs` | 9 |
| `src/inspections.rs` | 9 |
| `src/selectionhighlight.rs` | 8 |
| `src/uihierarchy.rs` | 8 |
| `src/javatokotlin.rs` | 7 |
| `src/completionrank.rs` | 6 |
| `src/compositebuild.rs` | 6 |
| `src/movestatic.rs` | 6 |
| `src/usagescope.rs` | 6 |
| `src/implementmembers.rs` | 5 |
| `src/apicompat.rs` | 5 |
| `src/composeanim.rs` | 5 |

## Triage plan

- **Mechanical fixes** (low risk, batch with `cargo clippy --fix` and review the
  diff): `needless_return` (2 in this run), `unused_mut` (0 in this run),
  `redundant_clone` (0 in this run), plus most of `manual_strip` (17),
  `needless_borrow` (14), `redundant_closure` (5), `manual_contains` (9) and
  `unnecessary_map_or` (228). Do one lint per commit and keep the full test
  suite green; `unnecessary_map_or` is large enough to split by directory.
- **Needs review before changing**: `too_many_arguments` (3),
  `type_complexity` (9), `result_large_err` (2), `neg_cmp_op_on_partial_ord`
  (9), `should_implement_trait` (4), `new_without_default` (8) and
  `len_without_is_empty` (2). These touch public shapes or semantics, so a fix
  may need an API decision rather than a mechanical rewrite.
- **Test code only**: about 21 warnings by the heuristic "path under
  `tests/`, a `fake_*` binary, or a line after the last `#[cfg(test)]` in the
  file". Fixing them does not change shipped behaviour but keeps the suite
  honest; do them with the mechanical batch.
- **Hot spots**: start with `src/studio.rs` (18) and `src/resrename.rs` (11),
  then `src/benchmarkdata.rs` (10). Several files edited this session also carry
  warnings (`adddependency.rs` 9, `compositebuild.rs` 6, `composeanim.rs` 5);
  those were pre-existing lint patterns in the surrounding code, not new
  source files.

## New files this session

Most of these warnings are pre-existing debt; new files were not separately
measured. Git history was not consulted (the task forbids git), so no file is
claimed to be warning-free on the strength of being new.

## Recount after writing this file

Re-ran the exact command after writing this file (no source changes): exit
`0`, **649 warning blocks**, same 60 distinct lints - stable. Per-target
summary lines: `rstudio` (lib) 621 warnings, (lib test) 640 warnings with 620
duplicates, `rstudio` bin 3 warnings, and 1 warning each for the remaining test
and duplicate targets.
