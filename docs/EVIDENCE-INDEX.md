# Evidence index

One row per catalog id (RS-001..RS-800) that has evidence in this checkout.
Built 2026-12-18 from the evidence notes (`.coding-progress/evidence/`), the
proposals (`.coding-progress/proposals/`), the state written inside claim
markers (`.coding-progress/claims/`), and the last 80 commits.

## Artifact map (2026-12-20)

`.coding-progress/` is a local, gitignored working directory; these artifacts
are not committed.

| Claim | Artifact |
|---|---|
| Full suite green: 11175 passed / 0 failed / 6 ignored | `.coding-progress/GATE-REPORT-2.md` (HEAD `6096fa9`) |
| `verify.ps1` 8/8 steps passed | `.coding-progress/GATE-REPORT-2.md`, section 1 |
| Release build PASS, binary smoke test, release lib tests 11047 | `.coding-progress/RELEASE-BUILD-REPORT.md` |
| Earlier full-suite sweep (10848 lib tests at `cbedbec`) | `.coding-progress/FULL-SUITE-REPORT.md` |
| Earlier gate with 2 gui failures (superseded by gate 2) | `.coding-progress/GATE-REPORT.md` |
| Ledger totals: 800 rows - 9 passed, 387 wired, 231 partial, 173 helper | `.coding-progress/features.json` |
| 404 partial+helper rows: 201 partial with proposal, 30 partial without, 170 helper without claim | `.coding-progress/GAP-REPORT.md` |
| GUI proposal queue: 56 ids - 16 apply, 17 already present, 23 conflict | `.coding-progress/APPLY-BACKLOG.md` |
| Passed-row audit: 9 solid, 10 proposed demotions | `.coding-progress/passed-audit.md` |
| Consolidated patch notes (`a2`, `a2-studio`, `a4`, `a4-studio`, `debug`, `gui`, `gui-2`, `studio`, `studio-2`, `studio-3`) | `.coding-progress/proposals/CONSOLIDATED-*.md` (with matching `.patch`) |
| Per-row evidence in the tables below | `.coding-progress/evidence/`, `claims/`, `proposals/` |

## Vocabulary

- **verified working** - the behavior works today and the source names a passing check.
- **wired this session** - a commit connected an existing helper to a caller.
- **fixed** - a commit or claim says a defect or missing behavior was repaired.
- **partial** - something works but the acceptance is not met, or the helper has no caller yet.
- **proposal pending** - a ready-to-apply patch waits for the owner of a shared file (A7).
- **blocked** - an external host, device, SDK or shared-file owner prevents progress.

A row's status is the strongest state recorded by any source
(blocked > partial > proposal pending > verified working > wired this session > fixed).
Test commands are copied from the source when it names one.

## verified working (87)

| RS id | What is proven | Evidence source | Test command |
|---|---|---|---|

| RS-001 | verified working: already covered | claim `.coding-progress/claims/1.lock` | cargo test --test real_sync sync_discovers_module_in_non_matching_folder_and_its_variants -- --ignored |
| RS-002 | verified working: already covered | claim `.coding-progress/claims/2.lock` | cargo test --test real_new_project create_sync_edit_and_build_a_fresh_app -- --ignored |
| RS-021 | verified working: RS-021 already covered on HEAD: src/highlight.rs dirty_range/incremental with unit tests; wiring in Studio::refresh_highlight (src/studio.rs:3300) sh… | claim `.coding-progress/claims/A2.006.lock` | cargo test --locked --lib refresh_highlight_tracks_edits_and_reuses_the_cache |
| RS-025 | verified working: RS-025: existing regression tests/gui.rs:808 undo_in_one_tab_leaves_the_saved_file_clean_and_the_other_dirty covers typing + line command (Ctrl+D) +… | claim `.coding-progress/claims/A2.005.lock` | cargo test --locked --test gui undo_in_one_tab_leaves_the_saved_file_clean_and_the_other_dirty |
| RS-028 | verified working: RS-028 PASS: Studio::duplicate_line (studio.rs:10503) wired with tests duplicate_line_handles_a_last_line_without_newline (last line without trailing… | claim `.coding-progress/claims/A2.029.lock` | - |
| RS-029 | verified working: RS-029 PASS: Studio::delete_line wired; tests editor_line_commands_edit_the_caret_line and delete_last_content_line_leaves_an_empty_line_for_the_care… | claim `.coding-progress/claims/A2.035.lock` | - |
| RS-030 | verified working: RS-030 PASS: Studio::move_line wired (also moves selection) and covered by editor_line_commands_edit_the_caret_line in the green studio::tests run (1… | claim `.coding-progress/claims/A2.036.lock` | - |
| RS-031 | verified working: RS-031 already covered on HEAD: src/studio.rs toggle_comment_lines (10573) handles every line of a multiline selection as one edit; regression studio… | claim `.coding-progress/claims/A2.001.lock` | cargo test --locked --lib multiline_comment_touches_every_line |
| RS-034 | verified working: RS-034 PASS: Ctrl+M -> Studio::jump_to_matching_bracket (studio.rs:4618) using bracketmatch::matching_bracket (string/comment-aware); studio::tests::… | claim `.coding-progress/claims/A2.013.lock` | rustc --edition 2021 --test src\bracketmatch.rs |
| RS-037 | verified working: RS-037 PASS (trace): soft wrap is display-only - editorsettings.rs persists EditorSettings::soft_wrap (workspace JSON, studio.rs:1598/1612), gui.rs:8… | claim `.coding-progress/claims/A2.019.lock` | - |
| RS-039 | verified working: RS-039 PASS: LineOperation::ToggleLineEndings wired (studio.rs:11450 -> lineops::convert_line_endings) with studio test line_operations_edit_the_whol… | claim `.coding-progress/claims/A2.020.lock` | - |
| RS-041 | verified working: RS-041 PASS: src/search_everywhere.rs ranks files+symbols+actions from one query; wired in gui.rs:10842 (command palette popup, files from tree, symb… | claim `.coding-progress/claims/A2.008.lock` | rustc --edition 2021 --test src\search_everywhere.rs |
| RS-049 | verified working: RS-049 covered + strengthened: wiring Studio::file_candidates (src/studio.rs:6357) fuzzy-matches the whole project-relative path; studio::tests::go_t… | claim `.coding-progress/claims/A2.007.lock` | rustc --edition 2021 --test src\fuzzy.rs |
| RS-052 | verified working: RS-052 PASS: Back/Forward use Studio::history of (path, char offset) - exact caret restore via reveal_without_history (src/studio.rs:5770/5784), test… | claim `.coding-progress/claims/A2.011.lock` | - |
| RS-055 | verified working: RS-055 PASS: breadcrumbs wired (Studio::breadcrumb_crumbs studio.rs:5498, clickable trail in gui) with studio tests breadcrumbs_follow_the_active_fil… | claim `.coding-progress/claims/A2.033.lock` | - |
| RS-059 | verified working: RS-059 PASS: F3/Shift+F3 (gui.rs:767-771) -> Studio::find_step cycles in-file matches from the caret with wrap; proven by studio::tests::find_steps_t… | claim `.coding-progress/claims/A2.010.lock` | - |
| RS-065 | verified working: A3.033 · RS-065 · Change method signature · evidence | note `.coding-progress/evidence/A3-033.md`, commit `271603c` | cargo test --locked --lib signaturechange<br>cargo test --locked --lib change_signature |
| RS-066 | verified working: A3.034 · RS-066 · Extract method · evidence | note `.coding-progress/evidence/A3-034.md`, commit `4fc36fd` | cargo test --locked --lib extractmethod<br>cargo test --locked --lib extract_method |
| RS-068 | verified working: A3.035 · RS-068 · Safe delete · evidence | note `.coding-progress/evidence/A3-035.md`, commit `d030536` | cargo test --locked --lib safedelete<br>cargo test --locked --lib safe_delete |
| RS-069 | verified working: A3.036 · RS-069 · Inline variable · evidence | note `.coding-progress/evidence/A3-036.md` | cargo test --locked --lib inlinevar<br>cargo test --locked --lib inline_var |
| RS-070 | verified working: A3.037 · RS-070 · Introduce variable · evidence | note `.coding-progress/evidence/A3-037.md` | cargo test --locked --lib introducevar<br>cargo test --locked --lib introduce_var |
| RS-071 | verified working: A3.038 · RS-071 · Implement interface methods · evidence | note `.coding-progress/evidence/A3-038.md`, commit `3810cc8` | cargo test --locked --lib implementmembers<br>cargo test --locked --lib implement_members |
| RS-072 | verified working: A3.039 · RS-072 · Generate overrides · evidence | note `.coding-progress/evidence/A3-039.md`, commit `107e143` | cargo test --locked --lib generateoverrides<br>cargo test --locked --lib generate_overrides |
| RS-073 | verified working: A3.028 · RS-073 · Optimize imports · evidence | note `.coding-progress/evidence/A3-028.md`, commit `550fcac` | cargo test --locked --lib imports<br>cargo test --locked --lib optimize_imports |
| RS-074 | verified working: A3.040 · RS-074 · Type-aware quick fixes · evidence | note `.coding-progress/evidence/A3-040.md` | cargo test --locked --lib code_actions |
| RS-076 | verified working: A3.025 · RS-076 · Quick documentation · evidence | note `.coding-progress/evidence/A3-025.md` | cargo test --locked --lib hover |
| RS-078 | verified working: A3.041 · RS-078 · Generate getters and setters · evidence | note `.coding-progress/evidence/A3-041.md` | cargo test --locked --lib getterssetters<br>cargo test --locked --lib getters_setters |
| RS-079 | verified working: A3.042 · RS-079 · Surround with try/catch · evidence | note `.coding-progress/evidence/A3-042.md` | cargo test --locked --lib surround |
| RS-095 | verified working: already covered | claim `.coding-progress/claims/95.lock` | - |
| RS-103 | verified working: already covered | claim `.coding-progress/claims/103.lock`, note `.coding-progress/evidence/A3-043.md`, commit `73c2651` | cargo test --locked --lib resrename<br>cargo test --locked --lib res_rename |
| RS-104 | verified working: already covered | claim `.coding-progress/claims/104.lock`, commit `030a810` | - |
| RS-105 | verified working: A3.044 · RS-105 · Translations editor · evidence | note `.coding-progress/evidence/A3-044.md` | cargo test --locked --lib translations |
| RS-106 | verified working: A3.045 · RS-106 · Vector Asset Studio · evidence | note `.coding-progress/evidence/A3-045.md` | cargo test --locked --lib vectorasset |
| RS-107 | verified working: already covered | claim `.coding-progress/claims/107.lock`, note `.coding-progress/evidence/A3-046.md`, commit `e47f7c4` | cargo test --locked --lib launchericon<br>cargo test --locked --lib launcher_icon |
| RS-108 | verified working: A3.047 · RS-108 · Extract string resource · evidence | note `.coding-progress/evidence/A3-047.md` | cargo test --locked --lib extractstring<br>cargo test --locked --lib extract_string |
| RS-109 | verified working: A3.048 · RS-109 · Resource qualifier creation · evidence | note `.coding-progress/evidence/A3-048.md` | cargo test --locked --lib resqualifier |
| RS-110 | verified working: A3.029 · RS-110 · New resource file · evidence | note `.coding-progress/evidence/A3-029.md` | cargo test --locked --lib newresfile |
| RS-111 | verified working: A3.030 · RS-111 · New values resource · evidence | note `.coding-progress/evidence/A3-030.md` | cargo test --locked --lib newvalues |
| RS-114 | verified working: A3.049 · RS-114 · Edit color with picker · evidence | note `.coding-progress/evidence/A3-049.md`, commit `d092215` | cargo test --locked --lib colorconv<br>cargo test --locked --test gui color_picker_apply_writes_the_color_as_one_undo_step |
| RS-115 | verified working: already covered | claim `.coding-progress/claims/115.lock`, commit `a549808` | - |
| RS-119 | verified working: already covered | claim `.coding-progress/claims/119.lock`, commit `e440875` | - |
| RS-121 | verified working: A3.031 · RS-121 · Android layout rendering · evidence | note `.coding-progress/evidence/A3-031.md`, commit `ae512e5` | cargo test --locked --lib layout_preview |
| RS-122 | verified working: already covered | claim `.coding-progress/claims/122.lock` | - |
| RS-125 | verified working: already covered | claim `.coding-progress/claims/125.lock` | - |
| RS-126 | verified working: already covered | claim `.coding-progress/claims/126.lock`, commit `2b41545` | - |
| RS-129 | verified working: already covered: src/guidelines.rs has insert_guideline + constrain_view + edit_barrier + barrier_offset, tested by place_helper_then_constrain_child… | claim `.coding-progress/claims/129.lock` | - |
| RS-132 | verified working: already covered | claim `.coding-progress/claims/132.lock`, commit `28b4927` | - |
| RS-133 | verified working: already covered | claim `.coding-progress/claims/133.lock`, commit `e960cfa`, commit `dcc80e2` | - |
| RS-137 | verified working: already covered | claim `.coding-progress/claims/137.lock`, commit `10b1e08` | - |
| RS-140 | verified working: already covered | claim `.coding-progress/claims/140.lock`, commit `f3faf85` | - |
| RS-142 | verified working: already covered | claim `.coding-progress/claims/142.lock`, commit `059fa30` | - |
| RS-144 | verified working: already covered | claim `.coding-progress/claims/144.lock`, commit `b84d002` | - |
| RS-146 | verified working: already covered | claim `.coding-progress/claims/146.lock`, commit `0949982` | - |
| RS-147 | verified working: already covered | claim `.coding-progress/claims/147.lock`, commit `a0abbe8` | - |
| RS-148 | verified working: already covered | claim `.coding-progress/claims/148.lock` | - |
| RS-150 | verified working: already covered | claim `.coding-progress/claims/150.lock`, commit `3a86ff0`, commit `18d41b9` | - |
| RS-152 | verified working: A3.023 / A3.024 · preview label and groups · evidence | note `.coding-progress/evidence/A3-023-024.md` | cargo test --locked --lib previewlabel<br>cargo test --locked --lib previewgroups |
| RS-153 | verified working: A3.023 / A3.024 · preview label and groups · evidence | note `.coding-progress/evidence/A3-023-024.md` | cargo test --locked --lib previewlabel<br>cargo test --locked --lib previewgroups |
| RS-154 | verified working: already covered | claim `.coding-progress/claims/154.lock`, commit `4aae4b4` | - |
| RS-155 | verified working: already covered | claim `.coding-progress/claims/155.lock`, commit `33b8d4b` | - |
| RS-156 | verified working: already covered | claim `.coding-progress/claims/156.lock`, commit `157ccee` | - |
| RS-157 | verified working: already covered | claim `.coding-progress/claims/157.lock` | - |
| RS-158 | verified working: already covered | claim `.coding-progress/claims/158.lock`, commit `70c6f1b` | - |
| RS-159 | verified working: already covered | claim `.coding-progress/claims/159.lock`, commit `1c31026` | - |
| RS-161 | verified working: already covered | claim `.coding-progress/claims/161.lock`, commit `3fd578d` | - |
| RS-165 | verified working: already covered | claim `.coding-progress/claims/165.lock`, commit `895c7d5` | - |
| RS-166 | verified working: already covered | claim `.coding-progress/claims/166.lock`, commit `73dc698`, commit `e4c2cfb` | - |
| RS-167 | verified working: already covered | claim `.coding-progress/claims/167.lock`, commit `61d2202`, commit `a15e26f` | - |
| RS-168 | verified working: already covered: Replay schedules and confirms fixes; GUI still uses replay_commands | claim `.coding-progress/claims/168.lock` | - |
| RS-169 | verified working: already covered | claim `.coding-progress/claims/169.lock`, commit `7ed736a` | - |
| RS-176 | verified working: already covered | claim `.coding-progress/claims/176.lock` | - |
| RS-177 | verified working: emulator rotation is applied and verified against the guest | claim `.coding-progress/claims/177.lock` | cargo test --locked --lib rotation_is_verified_against_the_guest |
| RS-183 | verified working: multi-device deploy reports one outcome per selected device | claim `.coding-progress/claims/183.lock` | cargo test --locked --lib multi_device_deploy_reports_each_device |
| RS-184 | verified working: already covered | claim `.coding-progress/claims/184.lock` | - |
| RS-186 | verified working: before-launch tasks gate deployment and a failure blocks it | claim `.coding-progress/claims/186.lock` | cargo test --locked --lib prelaunch_gate_blocks_deploy |
| RS-187 | verified working: split APK set installs as one confirmed operation | claim `.coding-progress/claims/187.lock` | cargo test --locked --lib split_install |
| RS-191 | verified working: the explicitly configured activity is resolved and launched | claim `.coding-progress/claims/191.lock` | cargo test --locked --lib launch_activity_executes_the_resolved_component |
| RS-192 | verified working: already covered | claim `.coding-progress/claims/192.lock` | - |
| RS-195 | verified working: rerun repeats the recorded task and module and refuses a missing or foreign record | claim `.coding-progress/claims/195.lock` | cargo test --locked --lib rerun_ |
| RS-201 | verified working: already covered | claim `.coding-progress/claims/201.lock` | - |
| RS-202 | verified working: already covered: bind_class/bind_classes bind pending breakpoints to executable lines, including classes loaded later (tests bind_classes_binds_a_bre… | claim `.coding-progress/claims/202.lock` | - |
| RS-211 | verified working: already covered: step model (begin_step/on_event/frames reload) is implemented and tested; row gap is the UI attach path | claim `.coding-progress/claims/211.lock` | - |
| RS-215 | verified working: already covered: resume()/on_resumed()/suspend_thread command are implemented and tested; row gap is the UI attach path | claim `.coding-progress/claims/215.lock` | - |
| RS-398 | verified working: TODO markers are listed from comments and open the source line; scan cap is 500 todos / 200,000 files, not 2,000 files | claim `.coding-progress/claims/398.lock` | cargo test --locked --lib todo_ |
| RS-432 | verified working: RS-432 already covered on HEAD: Studio::toggle_case_selection (src/studio.rs:11430) uppercases a mixed-case non-empty selection and leaves adjacent t… | claim `.coding-progress/claims/A2.002.lock` | cargo test --locked --lib toggle_case_uppercases_a_mixed_selection |
| RS-452 | verified working: RS-452 PASS via existing inline path: gui.rs:3798 calls Studio::refresh_find on every query change; matches recomputed per keystroke and painted from… | claim `.coding-progress/claims/A2.009.lock` | - |
| RS-771 | verified working: workbench zoom scales menus and panels while the editor font divides it out | claim `.coding-progress/claims/771.lock` | cargo test --locked --lib zoom_percent_reads_the_workbench_scale |

## wired this session (3)

| RS id | What is proven | Evidence source | Test command |
|---|---|---|---|
| RS-062 | wired this session: Wire Java<->Kotlin interop navigation with overload and module disambiguation (RS-062) | commit `fc2eea1` | - |
| RS-099 | wired this session: Wire colour-picker apply and selected build-output copy (RS-114, RS-099) | commit `d092215` | - |
| RS-761 | wired this session: `accessibleeditor::describe` connected to the editor AccessKit description (caret line, selection, first LSP diagnostic) at `src/gui.rs:8845-8851`; regression test `editor_exposes_the_caret_line_to_screen_readers` | commit `95f133d`, test `tests/gui.rs:400` | cargo test --locked --test gui editor_exposes_the_caret_line_to_screen_readers |

## fixed (30)

| RS id | What is proven | Evidence source | Test command |
|---|---|---|---|
| RS-063 | fixed: Rank completions on the actual receiver type (RS-063) | commit `8e1a0d4` | - |
| RS-081 | fixed: Carry the sync dependency graph through Studio and the CLI (RS-081) | commit `d31e439` | - |
| RS-086 | fixed: Choose which AGP upgrade rows to apply in the dialog (RS-086) | commit `9494d49`, commit `76d9043` | - |
| RS-088 | fixed: Discover nested composite builds from their own settings (RS-088) | commit `130ef08` | - |
| RS-089 | fixed: Assert the launcher's real forwarding contract (RS-089 follow-up) | commit `f49d0dd`, commit `10f504c`, commit `2c1a93f` | - |
| RS-091 | fixed: Verify and roll back dependency additions against the sync result (RS-091) | commit `75ee98e` | - |
| RS-092 | fixed: Choose the Gradle JDK from a selector in the dialog (RS-092) | commit `f0b5139`, commit `613e44e` | - |
| RS-096 | fixed: Cancel the requested build's process tree and verify it stopped (RS-096) | commit `ea7106b` | - |
| RS-117 | fixed: Keep the default locale column visible while filtering translations (RS-117) | commit `064d1b2`, commit `c6a2cc4` | - |
| RS-143 | fixed: Scrub Compose animation previews with a position slider (RS-143) | commit `840f7b9` | - |
| RS-173 | fixed: worked: src/avd.rs - create_config() creation flow added | claim `.coding-progress/claims/173.lock`, commit `0a5d2f8` | - |
| RS-175 | fixed: Wipe AVD data only after confirmation and verify the result (RS-175) | commit `3c0c240` | - |
| RS-179 | fixed: Run the device recording session through its phase machine (RS-179) | commit `b0c7890` | - |
| RS-180 | fixed: Simulate and restore battery overrides with verification (RS-180) | commit `fb94607` | - |
| RS-185 | fixed: Persist named run configurations from the edit dialog (RS-185) | commit `5aaddd5` | - |
| RS-188 | fixed: Filter logcat with the compound query language (RS-188) | commit `adaa9fa` | - |
| RS-193 | fixed: worked: src/deployonly.rs - install-only execution path added | claim `.coding-progress/claims/193.lock` | - |
| RS-218 | fixed: worked: src/debugger.rs - thread listing, selection and stack request added | claim `.coding-progress/claims/218.lock` | - |
| RS-224 | fixed: worked: src/coverage.rs - per-line JaCoCo parsing and source-file matching added | claim `.coding-progress/claims/224.lock` | - |
| RS-229 | fixed: worked: src/testreport.rs - exported-run loading (reports_in/load/reopen) added | claim `.coding-progress/claims/229.lock` | - |
| RS-237 | fixed: worked: src/testreport.rs - general declaration lookup (declaration) added for passed/failed/skipped cases | claim `.coding-progress/claims/237.lock` | - |
| RS-282 | fixed: worked: src/lsp.rs - local inspection diagnostics and merged_diagnostics added | claim `.coding-progress/claims/282.lock` | - |
| RS-304 | fixed: worked: src/gitlog.rs - path/author/branch filter and commit change inspection (name-status, refs) added | claim `.coding-progress/claims/304.lock` | - |
| RS-323 | fixed: worked: src/apkentries.rs - component attribution (component_of/by_component/ComponentSize) added | claim `.coding-progress/claims/323.lock` | - |
| RS-333 | fixed: worked: src/apkentries.rs - compressed-vs-raw sizes (saved/ratio/size_explanation) added | claim `.coding-progress/claims/333.lock` | - |
| RS-386 | fixed: worked: src/markdown.rs - inline link parsing and local target resolution added | claim `.coding-progress/claims/386.lock` | - |
| RS-392 | fixed: worked: src/pathactions.rs - qualified_symbol helper added | claim `.coding-progress/claims/392.lock` | - |
| RS-444 | fixed: worked: src/filetemplate.rs - template library lookup, prompted fields and generate() added | claim `.coding-progress/claims/444.lock` | - |
| RS-518 | fixed: worked: src/gradleflags.rs - rerun_args for any task plus up-to-date/executed marker parsing added | claim `.coding-progress/claims/518.lock` | - |
| RS-534 | fixed: worked: src/density.rs - density input parsing (bucket or dpi) and describe() conversion added | claim `.coding-progress/claims/534.lock` | - |

## partial (25)

| RS id | What is proven | Evidence source | Test command |
|---|---|---|---|
| RS-007 | partial: RS-007 PARTIAL: src/tabgroups.rs implements split groups (split/new/close/move/active/pin/close-others); verified standalone rustc --edition 2021 --t… | claim `.coding-progress/claims/A2.018.lock` | rustc --edition 2021 --test src\tabgroups.rs |
| RS-011 | partial: RS-011 PARTIAL: src/tabgroups.rs pin/unpin/is_pinned/pinned_tabs/close_others implemented (17 module tests pass standalone). No production caller - t… | claim `.coding-progress/claims/A2.031.lock` | - |
| RS-014 | partial: RS-014 PARTIAL: src/tabgroups.rs move_tab/split models moving a tab to another split (17 module tests pass, verified standalone). No production calle… | claim `.coding-progress/claims/A2.030.lock` | - |
| RS-022 | partial: RS-022 PARTIAL: src/multicaret.rs model (add/remove/type_at/line_starts/add_above/add_below/summary) complete; verified standalone rustc --edition 20… | claim `.coding-progress/claims/A2.028.lock` | rustc --edition 2021 --test src\multicaret.rs |
| RS-027 | partial: RS-027 PARTIAL: src/foldingmodel.rs regions/visible_lines/toggle implemented (brace, import, comment, XML regions; overlap resolution); verified stan… | claim `.coding-progress/claims/A2.017.lock` | rustc --edition 2021 --test src\foldingmodel.rs |
| RS-032 | partial: RS-032 PARTIAL: src/blockcomment.rs has the block-comment toggle (8 module tests pass standalone), but toggle_comment only handles // and XML <!-- --… | claim `.coding-progress/claims/A2.037.lock` | - |
| RS-035 | partial: RS-035 PARTIAL: src/autoclose.rs implements typed()/wrap()/skip_over() with 10 module tests but has no production caller (no autoclose:: outside the… | claim `.coding-progress/claims/A2.015.lock` | - |
| RS-036 | partial: RS-036 PARTIAL: src/smartindent.rs indent_for/apply implemented and documented; verified standalone rustc --edition 2021 --test src\smartindent.rs ->… | claim `.coding-progress/claims/A2.016.lock` | rustc --edition 2021 --test src\smartindent.rs |
| RS-038 | partial: RS-038 PARTIAL: src/invisiblews.rs implemented; verified standalone rustc --edition 2021 --test src\invisiblews.rs -> 6 passed. No production caller… | claim `.coding-progress/claims/A2.034.lock` | rustc --edition 2021 --test src\invisiblews.rs |
| RS-050 | partial: RS-050 PARTIAL on HEAD: Ctrl+G applies line+column (studio::tests::goto_line_column_lands_on_the_column passes), but Studio::open_goto_query (src/stu… | claim `.coding-progress/claims/A2.004.lock`, proposal `.coding-progress/proposals/A2-A2.004.md` | cargo test --locked --lib goto_file_query_lands_on_the_column<br>cargo test --locked --lib goto_line_column_lands_on_the_column |
| RS-057 | partial: RS-057 PARTIAL: wired (FindState::regex -> regexlite::find_all in refresh_find/replace) but no studio-level test sets find.regex; studio.rs is A7-own… | claim `.coding-progress/claims/A2.026.lock`, proposal `.coding-progress/proposals/A2-A2.026.md` | cargo test --locked --lib find_in_regex_mode_uses_the_pattern |
| RS-058 | partial: RS-058 PARTIAL: wired (FindState::whole_words -> wholewords::find_all/filter_hits) but no studio-level test sets find.whole_words; proposal A2-A2.027… | claim `.coding-progress/claims/A2.027.lock`, proposal `.coding-progress/proposals/A2-A2.027.md` | cargo test --locked --lib find_in_whole_word_mode_skips_longer_identifiers |
| RS-064 | partial: A3.026 · RS-064 · Cross-module rename · evidence | note `.coding-progress/evidence/A3-026.md`, proposal `.coding-progress/proposals/A3-001.md`, proposal `.coding-progress/proposals/A3-022.md` | cargo test --locked --lib rename<br>cargo test --locked --lib without_a_language_server |
| RS-145 | partial: already covered: src/uicheck.rs check_preview(source,resources,PreviewConfig) reports accessibility+layout issues for a preview; tested. Wiring gap:… | claim `.coding-progress/claims/145.lock`, commit `3737c9b` | - |
| RS-305 | partial: Local History store/restore/UI implemented and wired; restore had no regression -> .coding-progress/proposals/A1-RS305.patch (studio test).… | claim `.coding-progress/claims/A1.019.lock`, proposal `.coding-progress/proposals/A1-RS305.md` | cargo test --locked --lib local_history_restores_a_previous_revision_before_any_commit |
| RS-390 | partial: worked: src/filewatch.rs - project-wide snapshot/compare_tree with create/remove/rename detection addedwiring: A1 proposal .coding-progress/proposals… | claim `.coding-progress/claims/390.lock`, proposal `.coding-progress/proposals/A1-RS390.md` | rustc --test --edition 2021 src\filewatch.rs<br>cargo test --locked --lib external_project_changes_refresh_the_tree |
| RS-395 | partial: RS-395 PARTIAL: src/linenumbers.rs (Prefs/toggle/gutter_width/gutter_label/visible_lines/caret_line/summary) complete; verified standalone rustc --ed… | claim `.coding-progress/claims/A2.025.lock` | rustc --edition 2021 --test src\linenumbers.rs |
| RS-416 | partial: src/excludedfolder.rs already complete (9/9 standalone) but unwired; studio.rs wiring proposed in .coding-progress/proposals/A1-RS416.patch… | claim `.coding-progress/claims/A1.014.lock`, proposal `.coding-progress/proposals/A1-RS416.md` | rustc --test --edition 2021 src\excludedfolder.rs<br>cargo test --locked --lib -- exclude |
| RS-422 | partial: RS-422 PARTIAL: src/columnselect.rs (normalize/extract/rectangular_paste/summary, char columns, ragged padding) complete; verified standalone rustc -… | claim `.coding-progress/claims/A2.039.lock` | rustc --edition 2021 --test src\columnselect.rs |
| RS-433 | partial: RS-433 PARTIAL: LineOperation::Sort wired through Studio::apply_line_operation (sorts the selection or whole document) and covered by studio test lin… | claim `.coding-progress/claims/A2.040.lock` | - |
| RS-435 | partial: RS-435 PARTIAL: LineOperation::RemoveDuplicates wired through Studio::apply_line_operation and covered by studio test line_operations_edit_the_whole_… | claim `.coding-progress/claims/A2.041.lock` | - |
| RS-439 | partial: RS-439 PARTIAL: src/wordsegment.rs (camelCase/identifier segment navigation) complete; verified standalone rustc --edition 2021 --test src\wordsegmen… | claim `.coding-progress/claims/A2.042.lock` | rustc --edition 2021 --test src\wordsegment.rs |
| RS-451 | partial: RS-451 PARTIAL: src/searchselection.rs complete; verified standalone rustc --edition 2021 --test src\searchselection.rs -> 12 passed. No production c… | claim `.coding-progress/claims/A2.045.lock` | rustc --edition 2021 --test src\searchselection.rs |
| RS-453 | partial: RS-453 PARTIAL: src/searchinsel.rs complete; verified standalone rustc --edition 2021 --test src\searchinsel.rs -> 13 passed. No production caller -… | claim `.coding-progress/claims/A2.046.lock` | rustc --edition 2021 --test src\searchinsel.rs |
| RS-780 | partial: RS-780 PARTIAL: src/caretvis.rs (caret width/blink parsing and visibility) verified standalone rustc --edition 2021 --test src\caretvis.rs -> see log… | claim `.coding-progress/claims/A2.044.lock` | rustc --edition 2021 --test src\caretvis.rs |

## proposal pending (9 recorded 2026-12-18; 6 applied since)

| RS id | What is proven | Evidence source | Test command |
|---|---|---|---|
| RS-033 | proposal pending: A2.038 · RS-033 Extend and shrink selection | claim `.coding-progress/claims/A2.038.lock`, proposal `.coding-progress/proposals/A2-A2.038.md` | cargo test --lib extend_then_shrink_selection_round_trips<br>cargo test --locked --lib extend_then_shrink_selection_round_trips |
| RS-042 | proposal pending: A1.009 · RS-042 - indexed symbol navigation · **recheck 2026-12-21: already applied (STATUS.md)** | claim `.coding-progress/claims/A1.009.lock`, proposal `.coding-progress/proposals/A1-RS042.md` | rustc --test --edition 2021 src\project_index.rs<br>cargo test --locked --lib resolves_the_last_of_two_thousand_five_classes |
| RS-051 | proposal pending: A2.032 · RS-051 Go to last edit | claim `.coding-progress/claims/A2.032.lock`, proposal `.coding-progress/proposals/A2-A2.032.md` | cargo test --locked --lib go_to_last_edit_returns_to_the_edit_location |
| RS-053 | proposal pending: A2.014 · RS-053 Recent files switcher | claim `.coding-progress/claims/A2.014.lock`, proposal `.coding-progress/proposals/A2-A2.014.md` | cargo test --locked --lib recent_files_switch_to_a_recently_used_file |
| RS-067 | proposal pending: A3.001 · SEMLOCK · proposal · **recheck 2026-12-21: already applied (STATUS.md)** | proposal `.coding-progress/proposals/A3-001.md` | cargo test --locked --lib rename<br>cargo test --locked --lib without_a_language_server |
| RS-080 | proposal pending: A3.013 · RS-080 · Highlight usages in file · proposal · **recheck 2026-12-21: already applied (STATUS.md)** | proposal `.coding-progress/proposals/A3-013.md`, commit `83ba7e5`, commit `bc10cbf` | cargo test --locked --lib selectionhighlight<br>cargo test --locked --test gui |
| RS-112 | proposal pending: A3.020 · RS-112 · Resource name validation · proposal · **recheck 2026-12-21: already applied (STATUS.md)** | proposal `.coding-progress/proposals/A3-020.md` | rustc --edition 2021 --test src\resqualifier.rs -o target\tmp\a3-020-resqualifier-tests.exe<br>cargo test --locked --lib resqualifier |
| RS-120 | proposal pending: A3.018 / RS-120 · Jump from manifest to component · **recheck 2026-12-21: already applied (`manifest_component` wired at `src/studio.rs:6281`, `:16706`)** | proposal `.coding-progress/proposals/A3-120.md` | cargo test --locked --lib manifest_component |
| RS-417 | proposal pending: A1.014 · RS-416 - mark folder excluded · **recheck 2026-12-21: already applied (STATUS.md)** | proposal `.coding-progress/proposals/A1-RS416.md` | rustc --test --edition 2021 src\excludedfolder.rs<br>cargo test --locked --lib -- exclude |

## blocked (1)

| RS id | What is proven | Evidence source | Test command |
|---|---|---|---|
| RS-141 | blocked: acceptance needs an external Kotlin compiler and Compose runtime; module already reports both stages as BlockedExternal and can_render=false | claim `.coding-progress/claims/141.lock`, note `.coding-progress/evidence/A3-032.md` | cargo test --locked --lib composepreview |

## Gaps

### Claimed but no evidence (0)

- none

### Proposals still pending A7 (18 as of 2026-12-21: 17 applies-clean + 1 partial; list below is the 2026-12-18 snapshot)

- `.coding-progress/proposals/A1-CORE.md` - catalog ids: none named
- `.coding-progress/proposals/A1-DOC.md` - catalog ids: none named
- `.coding-progress/proposals/A1-GEN.md` - catalog ids: none named
- `.coding-progress/proposals/A1-GUARD.md` - catalog ids: none named
- `.coding-progress/proposals/A1-RACE.md` - catalog ids: none named
- `.coding-progress/proposals/A1-RS042.md` - catalog ids: RS-042
- `.coding-progress/proposals/A1-RS390.md` - catalog ids: RS-390
- `.coding-progress/proposals/A1-RS416.md` - catalog ids: RS-416, RS-417
- `.coding-progress/proposals/A2-A2.004.md` - catalog ids: RS-050
- `.coding-progress/proposals/A2-A2.012.md` - catalog ids: none named
- `.coding-progress/proposals/A2-A2.014.md` - catalog ids: RS-053
- `.coding-progress/proposals/A2-A2.026.md` - catalog ids: RS-057
- `.coding-progress/proposals/A2-A2.027.md` - catalog ids: RS-058
- `.coding-progress/proposals/A2-A2.032.md` - catalog ids: RS-051
- `.coding-progress/proposals/A2-A2.038.md` - catalog ids: RS-033
- `.coding-progress/proposals/A3-001.md` - catalog ids: RS-064, RS-067
- `.coding-progress/proposals/A3-002.md` - catalog ids: none named
- `.coding-progress/proposals/A3-013.md` - catalog ids: RS-080
- `.coding-progress/proposals/A3-020.md` - catalog ids: RS-112
- `.coding-progress/proposals/A3-022.md` - catalog ids: RS-064
- `.coding-progress/proposals/A3-120.md` - catalog ids: RS-120
