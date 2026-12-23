# Wiring queue

Verdicts recorded 2026-12-20 against HEAD `6096fa9` after the
proposal-consolidation and gui-rebase commits; HEAD has since moved and
proposal commits landed in between, so re-check a row before acting on it.
Originally generated 2026-12-17 from features.json: 29 `studio.rs` rows, 10
`gui.rs` rows, 62 unique RS ids.

Shared files (`src/studio.rs`, `src/gui.rs`) are single-owner: one worker edits a
file at a time, so every row below waits for that owner.

A row moves to `wired` only when its function actually calls the module and a
regression test proves the user-visible behavior. Never claim a row from a module
test alone: a passing helper test does not prove the function is wired.
`features.json` at this refresh records 54 of the 62 ids as `wired` and 8 as
`partial`; that is the ledger's claim, not a verdict. Rows below only move when
the recorded evidence says so.

The proposal ledger (`.coding-progress/proposals/STATUS.md`, updated
2026-12-20) classifies 37 patches: 17 applies-clean, 18 already applied,
1 partially applied (`A1-A1.036`) and 1 retired as already present
(`A5-039`; the watch-evaluation feature is live - see the `start_debug()` row).
That is patch-level, not one verdict per queue row.

Verdict key: **already covered** (works on HEAD, no patch needed), **patch
applied** (wiring is in the tree), **needs-author** (patch conflicts or is
corrupt and must be regenerated), **blocked** (external dependency), **queued**
(no recorded verdict - still needs an owner).

## studio.rs queue

| RS id | Function | Gap | Module | Verdict | Evidence |
| --- | --- | --- | --- | --- | --- |
| RS-69 | `apply_inline_var()` | The local val rewrite covers a limited set of initializers. Verify shadowing and side effects. | `inlinevar.rs` | already covered | Production `safe_to_inline` call already at `src/studio.rs:8195`; SUPPORT-RS-69 regression test applied (4bee350 / 5ed36cf). |
| RS-70 | `apply_introduce_var()` | Validate expression scope and order of evaluation in branches and repeated calls. | `introducevar.rs` | already covered | Production `introduce` call already present; SUPPORT-RS-70 regression test applied (4bee350 / 5ed36cf). |
| RS-79 | `apply_surround()` | The wrapper uses a template. Exception types are not derived from the selected calls. | `surround.rs` | already covered | Production `surround::apply` call already present; SUPPORT-RS-79 regression test applied (4bee350 / 5ed36cf). |
| RS-95, RS-518 | `rebuild_active()` | Rebuild calls the deployment path with a rerun flag. Standalone workspace rebuild needs separation from launch. Gradle configuration and dependency maintenance Rerun tasks ignoring up-to-date state Rebuild can request reruns for assemble. The ordinary Gradle task path rejects other tasks. | `build.rs`, `gradleflags.rs` | patch applied / already covered | RS-95: SUPPORT-RS-95 test applied (standalone rebuild path already separate from deploy). RS-518: A4-084 retired - the rerun-proof dialog is already live. |
| RS-122 | `insert_widget()` | Widget insertion writes XML. Dragging, moving and persisting canvas positions remain unproven. | `layout_editor.rs` | patch applied | SUPPORT-RS-122 wires `Studio::move_layout_element` to `layout_editor::move_and_persist` (4bee350). Remaining limit: gui drag gesture. |
| RS-125 | `select_layout_element()` | The inspector selection changes properties. Full synchronization with XML caret and canvas selection is missing. | `layout_editor.rs` | patch applied | SUPPORT-RS-125 adds caret -> tree/preview sync (`layout_selection_follows_the_code_caret` in HEAD). |
| RS-129 | `add_guideline()` | Guideline insertion exists. No equivalent barrier editor or live constraint solver was established. | `guidelines.rs` | already covered | Production rewire already on HEAD; SUPPORT-RS-129 refreshed patch is test-only (CRLF regression). Barrier/solver limit remains. |
| RS-140 | `open_render_failures()` | The dialog reads the last run log. A preview inflation engine and its own error stream are missing. | `renderfailure.rs` | patch applied | SUPPORT-RS-140 wires `inflate_simulate` into the dialog with a class inventory. |
| RS-141, RS-146 | `open_compose_preview()` | Discovery parses Kotlin annotations. There is no host pipeline compiling and drawing the composable. Expands annotations discovered in the same file. Verify definitions imported from other files. | `composepreview.rs`, `multipreview.rs` | patch applied | SUPPORT-RS-141 applied; same-file multi-preview expansion test is in HEAD. Compose host still absent. |
| RS-142 | `toggle_compose_state()` | Toggles parsed state entries. There is no running composition receiving gestures. | `composeinteract.rs` | patch applied | SUPPORT-RS-142 adds the typed-value gesture; `compose_preview_delivers_typed_state_values` in `tests/gui.rs` (5ed36cf). |
| RS-144 | `live_edit_patches()` | Computes source differences. No device patch application was found. | `liveedit.rs` | already covered | SUPPORT-RS-144 is test-only: `apply_live_edit` already runs the stored plan. Real-device application still unproven. |
| RS-145 | `run_ui_check()` | Analyzes source text without a rendered Compose tree. | `uicheck.rs` | patch applied | SUPPORT-RS-145 passes the selected preview's surface, font scale and resolved strings into `uicheck::check_preview`. Rendered-tree limit remains. |
| RS-147 | `select_compose_target()` | Sample data is described; providers would be executed by the compiled Compose host, which is absent. | `previewparams.rs` | already covered | `select_compose_target` calls `previewparams::cases` / `case_label` (`src/studio.rs`). Remaining limit: no compiled host to execute providers per rendered case. |
| RS-148 | `plan_preview_run()` | The UI displays a proposed run. Building, installing and launching it needs a device. | `runpreview.rs` | already covered | `plan_preview_run` calls `runpreview::activity_name` and `runpreview::plan` (`src/studio.rs`). Remaining limit: the actual launch needs an authorized device. |
| RS-150 | `open_recomposition()` | Counters come from the last run log and are attributed to the open composable source; no live composition tree is attached. | `recomposition.rs` | already covered | `open_recomposition` calls `recomposition::parse`, `source_tree`, `attribute`, `ordered`, `source_rows`, `summary` and `coverage` (`src/studio.rs`). Remaining limit: a running composition is still needed for live counts. |
| RS-154, RS-155, RS-156, RS-157, RS-158 | `compose_config()` | Night mode, locale, font scale, dimensions and background are resolved as configuration; nothing renders a differently themed composable. | `composepreview.rs`, `previewlocale.rs`, `fontscale.rs`, `previewdims.rs`, `previewbackground.rs` | already covered | `compose_config` / `select_compose_target` call `previewdims::of`, `previewlocale::locale_of` / `resolve_for_preview` / `text_direction`, `fontscale::of` and `previewbackground` helpers (`src/studio.rs`). Remaining limit: rendered output at those settings needs the compiled Compose host. |
| RS-161 | `refresh_device_manager()` | SDK discovery, license acceptance and disk-space checks are combined into one install plan. | `sdk.rs` | already covered | `refresh_device_manager` calls `sdk::discover` and builds `sdk::plan_install` (license + disk headroom); `run_sdk_install` refuses while the plan has blockers (`src/studio.rs`, `src/sdk.rs`). |
| RS-166 | `reserve_remote_device()` | Local reservation state and connection hints were found. No authenticated provider lifecycle was established. | `remotedevice.rs` | blocked | A4.058: needs a hosted remote-device provider account/credential; no provider API client exists. |
| RS-167 | `load_snapshots()` | Parses supplied snapshot output and offers copyable commands for save and restore. | `emulatorsnapshot.rs` | already covered | SUPPORT-RS-167 test applied; production wiring already existed. |
| RS-168 | `load_location_route()` | GPX or KML is parsed. The UI copies replay commands instead of scheduling and checking updates. | `locationroute.rs` | patch applied | SUPPORT-RS-168 wires `start_location_replay` / `step_location_replay` through hidden adb; A4-060 retired (replay functions and controls already live). |
| RS-169 | `next_posture()` | Cycles a local label and prepares a command. No guest response is checked. | `foldableposture.rs` | already covered | A4.061 mark: already covered on HEAD. Needs an emulator for guest proof. |
| RS-173 | `load_system_images()` | The helper filters a provided SDK listing by host ABI. API and ABI selection inside creation remains incomplete. | `avd.rs` | already covered | A4.063 mark; SUPPORT-RS-173 also applied (`create_avd` honours the selected image). Remaining scan/filter limit noted in `SUPPORT-RS-173.md`. |
| RS-195 | `run_active()` | The toolbar reuses current settings. The immutable last-run record exists and `rerun_last` repeats it; the gui handler is live but nothing dispatches it. | `commandpalette.rs` | queued | `last_run` + `rerun_last` are implemented and unit-tested (`rerun_repeats_the_recorded_task_and_module`, `rerun_without_a_record_is_refused`, `rerun_refuses_a_record_from_another_project`). The `"rerun-last"` arm now calls `studio.rerun_last()` at `src/gui.rs:23194`, but `src/commandpalette.rs` has no `rerun-last` action (the patch's first hunk is still missing), so the row stays unreachable. Next: apply the remaining `src/commandpalette.rs` hunk from `SUPPORT-RS-195-2.patch` (or add the action), then rerun `cargo test --locked --test gui`. |
| RS-201, RS-211, RS-215, RS-218 | `start_debug()` | The handler forwards a port, reads VM identity and removes the forward. It retains no debug loop or source association. Step logic exists in the model. The UI attach path closes the connection before a user can step. Resume and pause require a live session. The current attach path returns after reading VM identity. No running thread selector backed by an active debugger was found. | `debugger_client.rs`, `debugger.rs` | patch applied | SUPPORT-RS-201 adds `poll_debug_event` (the missing debug loop) and is in the debugger batch (5ed36cf). A5-039 is retired: watch evaluation is already live (`watch_evaluates_a_supported_expression_against_the_suspended_frame` at `tests/gui.rs:2593`; `debug_evaluate_local` called at `src/gui.rs:21039`). |
| RS-202 | `toggle_breakpoint_at_line()` | Gutter clicks update the model; ClassPrepare events bind breakpoints to running classes. | `debugger.rs` | already covered | `toggle_breakpoint_at_line` calls `debug.toggle_breakpoint` (`src/studio.rs`), and `studio_debug` handles ClassPrepare via `debugger::bind_class` (`src/studio_debug.rs`). |
| RS-282 | `lsp_did_change()` | Local diagnostics are computed with or without a Kotlin server; server diagnostics stay conditional. | `lsp.rs` | already covered | `lsp_did_change` always fills `local_diagnostics` via `lsp::local_diagnostics` and merges them in `lsp_diagnostics` (`src/studio.rs`); the server `did_change` is sent only when a client exists. |
| RS-390 | `poll()` | The polling path handles changed open documents. It does not establish project-wide create, remove and rename tracking. | `filewatch.rs` | patch applied | A1-RS390 is recorded as already applied in the A7 status ledger. |
| RS-398 | `scan_todos()` | Bounded scan: 500 todos / 200,000 visited files, with `.gitignore` filtering; markers beyond the caps can still be missing. | none named in the row | already covered | `scan_todos` no longer stops at 2,000 files (`src/studio.rs`); the remaining caps are explicit and counted. |
| RS-444 | `create_new_file()` | Finding code, templates and documentation Custom file templates Standard templates are used by file extension. No custom template editor with prompted fields was found. | `filetemplate.rs` | already covered | SUPPORT-RS-444 test applied; production wiring already existed. |

## gui.rs queue

| RS id | Function | Gap | Module | Verdict | Evidence |
| --- | --- | --- | --- | --- | --- |
| RS-165 | `embedded_view()` | Pointer drags and key presses are routed to the device; the embedded pipeline still needs a live device session. | `mirror.rs` | already covered | `embedded_view` forwards drag phases through `forward_mirror_input` and focused keys through `device_key_named` (`src/gui.rs`), which reach `mirror` commands in `src/studio.rs`. Remaining limit: a running mirror session. |
| RS-175, RS-176, RS-177, RS-179, RS-180, RS-183, RS-186, RS-187, RS-191, RS-192, RS-193 | `device_tools_dialog()` | The UI prepares a wipe command and warning. No confirmed execution or post-wipe check was found. A rename plan is displayed. Persistent AVD changes were not established. The rotation button prepares a command. No orientation change is sent and checked. Start and stop commands are generated. No full recording, pull and playback workflow was found. Battery state is modeled locally. Apply and restoration on the guest were not established. Generates installation commands with a placeholder APK. No per-device execution or results were found. The panel summarizes default tasks. No selected task gates actual deployment. Selects splits from supplied metadata and prepares an install command. No installation outcome is tracked. Generates an activity command for copying. The chosen component is not executed in this dialog. The URI is validated and a command is generated. The handling activity is not checked. The panel builds an install plan. An install-only execution path was not established. | `avdwipe.rs`, `avdrename.rs`, `devicerotate.rs`, `sessionrecord.rs`, `batterycontrol.rs`, `multidevice.rs`, `prelaunch.rs`, `splitinstall.rs`, `launchactivity.rs`, `deeplink.rs`, `deployonly.rs` | already covered (partial row) | A4 lane: RS-175 (wipe AVD), RS-179 (record session) and RS-192 (deep link) already covered. RS-176/177/180/183/186/187/191/193 queued. |
| RS-184, RS-188 | `logcat_view()` | Process/package table is wired; text, tag and level filters exist. | `adb.rs`, `logcatfilter.rs` | already covered | `studio.logcat_processes` is populated (`src/studio.rs`) and used by `logcat_view` filtering (`src/gui.rs`); rows resolve source links via `adb::previous_source`. The earlier needs-author reason ("no logcat_processes in live gui.rs") no longer holds. |
| RS-224 | `coverage_dialog()` | The UI summarizes imported JaCoCo data. No revision-bound source line painting was established. | `coverage.rs` | patch applied | SUPPORT-RS-224 binds the loaded JaCoCo report to document revisions (4bee350 / 5ed36cf). |
| RS-229, RS-237 | `test_results_view()` | Exported-run chooser/reopen are wired, and every status resolves a declaration link that jumps to source. | `testreport.rs` | already covered | `testreport::reports_in` / `reopen` back the "Exported runs" chooser, and `testreport::declaration(case, &source_files)` runs for every case (passed, failed, skipped), with the clicked `file:line` passed to `studio.open_file_by_name` (`src/gui.rs:22660` at this read). |
| RS-304 | `git_view()` | Log rows, filtering and selected-revision diff are wired. | `gitlog.rs` | already covered | `git_view` builds `gitlog::CommitEntry` / `Filter`, calls `gitlog::filter` and shows the `base..selected` diff (`src/gui.rs`). |
| RS-323, RS-333 | `apk_analyzer_dialog()` | ZIP entries and uncompressed sizes are shown. Component-level attribution is incomplete. Lists uncompressed sizes only. The separate sizecolumns helper is not connected. | `apkentries.rs` | patch applied / already covered | RS-323: SUPPORT-RS-323 connects `sizecolumns` (5ed36cf). RS-333: A4-097 retired as already present. |
| RS-386 | `markdown_preview_dialog()` | Local link targets in preview blocks are clickable and open the target file. | `markdown.rs` | already covered | The dialog collects `markdown::links` and resolves each with `markdown::local_path`, then calls `studio.open_at_line` for a clicked local target (`src/gui.rs:17671`, `17700` at this read). `mdlink` remains a separate symbol-link helper. |
| RS-392, RS-771 | `shortcuts()` | File/line/column and qualified-symbol copy are wired; workbench zoom scales the UI while the editor font is compensated. | `pathactions.rs` | already covered | `pathactions::file_reference` / `explorer_command` / `qualified_symbol` are called (`src/gui.rs`). Workbench zoom is `ctx.set_zoom_factor(zoomfit::step(...))` with `editor_font_points` dividing the zoom back out of the editor font (`src/gui.rs:1140-1151`, `8075-8091` at this read). `textscale` itself still has zero callers: that is an unused helper module, not the RS-771 user path. |
| RS-534 | `design_panel()` | Editable Value and Density inputs convert dp/px in the design panel. | `density.rs` | already covered | `design_panel` has Value/Density text fields and calls `density_line` -> `density::describe` (`src/gui.rs`). |

## Summary

| Verdict | Rows |
| --- | ---: |
| already covered | 25 |
| patch applied | 12 |
| needs-author | 0 |
| blocked | 1 |
| queued | 1 |
| **Total** | **39** |

Rows merge several RS ids by function, so the RS-id count is larger than the row
count. The already-covered count includes one partial row
(`device_tools_dialog`: RS-175/179/192 covered, remaining ids queued) and the
patch-applied count includes two mixed rows (`rebuild_active`,
`apk_analyzer_dialog`). Several covered rows are still end-to-end unproven on the
Compose host or a device; a Redmi 6A was attached on 2026-12-21 but is
disconnected again as of 2026-12-23 (`adb devices` empty), and no acceptance
run is recorded, so their Evidence column says so.

The one queued row is RS-195: `last_run` / `rerun_last` exist and are
unit-tested, and the `"rerun-last"` gui handler is wired at `src/gui.rs:23194`,
but no palette action dispatches it yet (`src/commandpalette.rs` lacks the
`rerun-last` entry from `SUPPORT-RS-195-2.patch`). Once the action lands, rerun
the gui suite. `textscale` has no caller, but the
RS-771 workbench-scaling behaviour is implemented through `zoomfit` +
`editor_font_points`.

## Final tally (2026-12-21)

Gui proposal ledger (2026-12-21): 111 proposals - 17 rebased, 35 retired, 3 needs-author, 3 applied, 0 dropped, 53 without any verdict.

Source: `.coding-progress/proposals/STATUS.md`, latest explicit verdict per id
(`kept` counted as applied; A5-041 promoted to applied by a later merged-and-passing
record). Full per-state lists: `.coding-progress/FINAL-TALLY.md`.

| State | Count |
| --- | ---: |
| rebased | 17 |
| retired | 35 |
| needs-author | 3 |
| applied | 3 |
| dropped | 0 |
| no verdict | 53 |
| **Total** | **111** |
