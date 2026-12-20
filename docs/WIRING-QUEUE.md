# Wiring queue

Verdicts recorded 2026-12-20 against HEAD `6096fa9` after the
proposal-consolidation and gui-rebase commits; HEAD has since moved
(`99e459b` at this read) and proposal commits landed in between, so re-check a
row before acting on it. Originally generated 2026-12-17 from features.json:
29 `studio.rs` rows, 10 `gui.rs` rows, 62 unique RS ids.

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
1 partially applied (`A1-A1.036`) and 1 validated but blocked by drift
(`A5-039`). That is patch-level, not one verdict per queue row.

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
| RS-147 | `select_compose_target()` | Sample data is described. Providers are not executed in a compiled host for each rendered case. | `previewparams.rs` | queued | No recorded verdict. |
| RS-148 | `plan_preview_run()` | The UI displays a proposed run. It does not build, install and launch the preview. | `runpreview.rs` | queued | No recorded verdict. |
| RS-150 | `open_recomposition()` | Counts come from the last run log. No live composable tree is attached. | `recomposition.rs` | queued | No recorded verdict. |
| RS-154, RS-155, RS-156, RS-157, RS-158 | `compose_config()` | Describes night mode. No differently themed rendered output was found. Parses locale configuration. No host resource resolution against the selected locale. Captures a scale parameter. No rendered text layout at the changed scale. Captures size metadata without measuring a compiled preview. The requested background is configuration data without a rendered composable. | `composepreview.rs`, `previewlocale.rs`, `fontscale.rs`, `previewdims.rs`, `previewbackground.rs` | queued | No recorded verdict; the missing piece is the compiled Compose host. |
| RS-161 | `refresh_device_manager()` | SDK discovery and package helpers exist. No complete install, license and disk-space workflow was found. | `sdk.rs` | queued | No recorded verdict. |
| RS-166 | `reserve_remote_device()` | Local reservation state and connection hints were found. No authenticated provider lifecycle was established. | `remotedevice.rs` | blocked | A4.058: needs a hosted remote-device provider account/credential; no provider API client exists. |
| RS-167 | `load_snapshots()` | Parses supplied snapshot output and offers copyable commands for save and restore. | `emulatorsnapshot.rs` | already covered | SUPPORT-RS-167 test applied; production wiring already existed. |
| RS-168 | `load_location_route()` | GPX or KML is parsed. The UI copies replay commands instead of scheduling and checking updates. | `locationroute.rs` | patch applied | SUPPORT-RS-168 wires `start_location_replay` / `step_location_replay` through hidden adb; A4-060 retired (replay functions and controls already live). |
| RS-169 | `next_posture()` | Cycles a local label and prepares a command. No guest response is checked. | `foldableposture.rs` | already covered | A4.061 mark: already covered on HEAD. Needs an emulator for guest proof. |
| RS-173 | `load_system_images()` | The helper filters a provided SDK listing by host ABI. API and ABI selection inside creation remains incomplete. | `avd.rs` | already covered | A4.063 mark; SUPPORT-RS-173 also applied (`create_avd` honours the selected image). Remaining scan/filter limit noted in `SUPPORT-RS-173.md`. |
| RS-195 | `run_active()` | The toolbar reuses current settings. No immutable last-run record was found. | none named in the row | queued | No recorded verdict. |
| RS-201, RS-211, RS-215, RS-218 | `start_debug()` | The handler forwards a port, reads VM identity and removes the forward. It retains no debug loop or source association. Step logic exists in the model. The UI attach path closes the connection before a user can step. Resume and pause require a live session. The current attach path returns after reading VM identity. No running thread selector backed by an active debugger was found. | `debugger_client.rs`, `debugger.rs` | patch applied | SUPPORT-RS-201 adds `poll_debug_event` (the missing debug loop) and is in the debugger batch (5ed36cf). A5-039 (watch evaluation) is still blocked by drift -> needs-author for that part. |
| RS-202 | `toggle_breakpoint_at_line()` | Gutter clicks update a local model. Attach does not bind requests to running classes or listen for later loads. | `debugger.rs` | queued | No recorded verdict. |
| RS-282 | `lsp_did_change()` | Kotlin LSP diagnostics are conditional on a configured server. The standalone inspection engine is disconnected. | `lsp.rs` | queued | Ledger still `partial`; commit bcfa53e merged local and server diagnostics but the disconnect has no recorded verdict. |
| RS-390 | `poll()` | The polling path handles changed open documents. It does not establish project-wide create, remove and rename tracking. | `filewatch.rs` | patch applied | A1-RS390 is recorded as already applied in the A7 status ledger. |
| RS-398 | `scan_todos()` | The comment scan takes the first 2,000 files. Later markers can be missing. | none named in the row | queued | No recorded verdict. |
| RS-444 | `create_new_file()` | Finding code, templates and documentation Custom file templates Standard templates are used by file extension. No custom template editor with prompted fields was found. | `filetemplate.rs` | already covered | SUPPORT-RS-444 test applied; production wiring already existed. |

## gui.rs queue

| RS id | Function | Gap | Module | Verdict | Evidence |
| --- | --- | --- | --- | --- | --- |
| RS-165 | `embedded_view()` | The embedded view paints frames without routing pointer gestures to the device. External scrcpy is available separately. | `mirror.rs` | queued | No recorded verdict. |
| RS-175, RS-176, RS-177, RS-179, RS-180, RS-183, RS-186, RS-187, RS-191, RS-192, RS-193 | `device_tools_dialog()` | The UI prepares a wipe command and warning. No confirmed execution or post-wipe check was found. A rename plan is displayed. Persistent AVD changes were not established. The rotation button prepares a command. No orientation change is sent and checked. Start and stop commands are generated. No full recording, pull and playback workflow was found. Battery state is modeled locally. Apply and restoration on the guest were not established. Generates installation commands with a placeholder APK. No per-device execution or results were found. The panel summarizes default tasks. No selected task gates actual deployment. Selects splits from supplied metadata and prepares an install command. No installation outcome is tracked. Generates an activity command for copying. The chosen component is not executed in this dialog. The URI is validated and a command is generated. The handling activity is not checked. The panel builds an install plan. An install-only execution path was not established. | `avdwipe.rs`, `avdrename.rs`, `devicerotate.rs`, `sessionrecord.rs`, `batterycontrol.rs`, `multidevice.rs`, `prelaunch.rs`, `splitinstall.rs`, `launchactivity.rs`, `deeplink.rs`, `deployonly.rs` | already covered (partial row) | A4 lane: RS-175 (wipe AVD), RS-179 (record session) and RS-192 (deep link) already covered. RS-176/177/180/183/186/187/191/193 queued. |
| RS-184, RS-188 | `logcat_view()` | Logcat streams into a capped buffer but rows lack source links. Regular repaint requests in StudioApp are limited to build and sync activity. Text, tag and level filters exist. Reusable compound process and package queries are incomplete. | `adb.rs`, `logcatfilter.rs` | needs-author | A4-052 was truncated; a gui-only patch was hand-merged in a copy but is not applied (no `logcat_processes` in live `gui.rs`). RS-184 has no recorded verdict. |
| RS-224 | `coverage_dialog()` | The UI summarizes imported JaCoCo data. No revision-bound source line painting was established. | `coverage.rs` | patch applied | SUPPORT-RS-224 binds the loaded JaCoCo report to document revisions (4bee350 / 5ed36cf). |
| RS-229, RS-237 | `test_results_view()` | Load Reports scans the current build directory. It has no chooser for an exported run. A failure frame can be opened. Passing and skipped methods lack general declaration links. | `testreport.rs` | queued | No recorded verdict. The exported-run chooser test is one of the two pre-existing/flaky gui failures. |
| RS-304 | `git_view()` | Basic log rows are present. No full filter and selected-revision inspection workflow was found. | `gitlog.rs` | queued | The A6 git batch landed around it (5ed36cf) but no per-row verdict is recorded. |
| RS-323, RS-333 | `apk_analyzer_dialog()` | ZIP entries and uncompressed sizes are shown. Component-level attribution is incomplete. Lists uncompressed sizes only. The separate sizecolumns helper is not connected. | `apkentries.rs` | patch applied / already covered | RS-323: SUPPORT-RS-323 connects `sizecolumns` (5ed36cf). RS-333: A4-097 retired as already present. |
| RS-386 | `markdown_preview_dialog()` | The preview renders headings and code as blocks. Local link handling was not established. | `markdown.rs` | queued | No recorded verdict. |
| RS-392, RS-771 | `shortcuts()` | The command copies a file, line and column. The qualified symbol helper is separate. Accessibility, settings and Windows integration Increase interface text scale Global zoom also changes the editor. The requested independent workbench scaling is missing. | `pathactions.rs` | queued | A1-A1.079 (RS-392) has no recorded verdict in the rebase passes. |
| RS-534 | `design_panel()` | Android resources, images and XML Convert dp and px for a density The preview shows calculated dimensions. It does not expose arbitrary value and density input. | `density.rs` | queued | No recorded verdict. |

## Summary

| Verdict | Rows |
| --- | ---: |
| already covered | 10 |
| patch applied | 12 |
| needs-author | 1 |
| blocked | 1 |
| queued | 15 |
| **Total** | **39** |

Rows merge several RS ids by function, so the RS-id count is larger than the row
count. The already-covered count includes one partial row
(`device_tools_dialog`: RS-175/179/192 covered, remaining ids queued) and the
patch-applied count includes two mixed rows (`rebuild_active`,
`apk_analyzer_dialog`).
