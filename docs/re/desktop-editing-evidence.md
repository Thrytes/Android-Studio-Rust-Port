# Desktop editing experience — evidence (Windows first)

Date: 2026-12-26. Scope: the egui/eframe editor (`src/gui.rs`, `src/studio.rs`)
and its headless tests. This file separates **automated evidence in this
repository** from **manual OS-level verification that was not performed**.

No OS-level accessibility tree, IME or multi-monitor test was run on
2026-12-26. The GUI test suite uses `egui_kittest` / AccessKit nodes in a
headless harness (`tests/gui.rs`), which exercises the app's widget tree, not
Narrator/NVDA or the Windows text-services stack.

## Capability matrix

| Capability | Automated evidence in the repo | Evidence run on 2026-12-26 | Manual OS verification still needed |
|---|---|---|---|
| Unicode text editing and saving | `studio::tests::non_ascii_selection_replacement_undoes_in_one_step` replaces an emoji inside `héllo 🌍 café` and proves one-step undo; character-offset helpers are tested in `bracketmatch::tests::unicode_before_bracket_keeps_character_offsets`, `joinlines::tests::join_at_caret_is_a_character_index`, `wholewords::tests::unicode_neighbours_use_character_offsets`, `transpose::tests::unicode_offsets_are_characters`, `caret::tests`, `findinfiles::tests::columns_are_character_offsets_after_unicode_prefixes`, `focusrestore::tests::unicode_offsets_are_characters`; `tests/gui.rs` types `// héllo wörld needleUnsaved` through AccessKit (`set_text_value_accesskit`) in the unsaved-find test | `tests/gui.rs` ran in full on 2026-12-26 (211 passed; one unrelated env failure re-run clean); the `non_ascii_selection...` library test was not in the focused lib filter run | Save/reopen a file with CJK, combining marks and ZWJ emoji; check caret motion and selection with the Windows IME |
| Caret and selection correctness | `tests/gui.rs::editor_exposes_the_caret_line_to_screen_readers` restores a selection on line 2 and reads the editor description (`line 2`, line text, `selected characters`); `escape_returns_focus_to_the_editor_selection`; `back_returns_to_the_caret_remembered_for_that_tab`; `ctrl_d_duplicates_the_caret_line`; `occurrence_counter_highlights_only_the_caret_symbol`; `studio::tests::non_ascii_selection_replacement_undoes_in_one_step` | These `tests/gui.rs` cases ran on 2026-12-26 in the full GUI run (211 passed; see Notes) | Drag-select across wrapped lines and emoji; Shift+Arrow, Ctrl+Arrow word motion, Home/End |
| Keyboard navigation | `tests/gui.rs` covers Ctrl+O, Ctrl+E, Ctrl+F, Ctrl+F12, Ctrl+Z in find, Escape focus restore, `go_to_line_shortcut_moves_the_caret`, find-in-files Enter, dialog finish/close via AccessKit; `src/gui.rs::trap_focus_in_top_window` keeps Tab/Shift+Tab inside the top dialog once Tab is pressed; focus visuals use the active widget stroke (`apply_theme_mode`) | These `tests/gui.rs` cases ran on 2026-12-26 in the full GUI run (211 passed; see Notes) | Full Tab/Shift+Tab walk of every dialog and tool window; Alt-key mnemonics; focus after closing dialogs |
| Windows IME composition | No custom IME code exists in the repository. The editor is egui's `TextEdit`; egui-winit forwards OS IME events (preedit, commit, cancel) for the focused text widget. No test or harness can simulate the Windows text-services composition window | Not verified | Compose with Microsoft Pinyin / Japanese IME in the editor and in dialog fields; confirm candidate window position, preedit underline, commit and cancel, and that shortcuts do not fire during composition |
| High-DPI and UI scaling | eframe/winit apply the monitor scale factor (`pixels_per_point`); workbench zoom shortcuts Ctrl+= / Ctrl+- and Ctrl+Alt+0 scale egui zoom in `src/gui.rs` (0.5x–2.0x via `zoomfit::step`, with editor font divided back out); `zoomfit::tests` covers fit, limits and percentages; `dpidadapt::tests` cover logical-pixel caret alignment for device screenshots | `zoomfit`/`dpidadapt` unit tests and GUI zoom behaviour were not re-run in this session's focused runs | 125%/150%/200% Windows scaling, multi-monitor move between different DPIs, restart at saved scale |
| Accessibility exposure | `Cargo.toml` enables eframe `accesskit`; `src/accessibleeditor.rs` builds the spoken line/caret/selection/diagnostic description (`describe`, `announce`, `summary`); `tests/gui.rs::editor_exposes_the_caret_line_to_screen_readers` asserts the editor's AccessKit role is `MultilineTextInput` and its description contains the caret line, line text and selection; `audited_widgets_expose_accessible_names` and `audited_form_inputs_expose_accessible_names` assert labels for panel close buttons, breakpoints, colour swatches, device arrows and audited form inputs; explicit `accesskit::Role` widget info is attached to key controls in `src/gui.rs` | These `tests/gui.rs` cases ran on 2026-12-26 in the full GUI run (211 passed; see Notes) | Narrator: reading order, live announcements on build/debug state changes (a11y announcements exist in `a11ybackground.rs`), focus ring visibility, high-contrast mode |
| Large-file responsiveness | `highlight::tests::editing_near_the_top_of_a_large_file_only_rebuilds_that_line` proves the incremental token cache rebuilds one line; the build log is virtualized to visible rows; the activity spinner is capped at 30 Hz (`busy_spinner`) instead of repainting every frame; background `poll` caps DAP work (64 events per poll) and file probing is incremental | The full `highlight::tests` module ran on 2026-12-26 as part of the focused lib run (212 passed across the selected modules) | Open a multi-MB source file, type in the middle and scroll; measure frame time and memory |
| Idle CPU / frame time | No full-UI frame-time or idle-CPU measurement exists in the repo; existing microbenchmarks are not UI measurements | Not measured | Profile with Windows Performance Recorder / Task Manager while idle and while a run streams |

## Notes on limits

- **2026-12-26 GUI run:** `cargo test --locked --offline --test gui` reported
  211 passed, 1 failed. The failure was
  `hot_reload_and_hot_restart_buttons_write_to_a_running_plugin_run`:
  `read-stdin.bat` was not found because this shell sets
  `NoDefaultCurrentDirectoryInExePath=1` (cmd.exe does not search the working
  directory). Re-running that single test with the variable unset passed
  (1 passed, 0 failed). No assertion was changed.
- **2026-12-26 lib run:** focused filters over `highlight::tests`,
  `studio_debug::tests`, `livetemplates::tests`, `lsp::tests` and the Dart
  editor plugin test gave 212 passed, 0 failed; `--test lsp` gave 15 passed,
  `--test plugins` 12 passed, `--test remu` 11 passed.

- **Character offsets, not grapheme clusters.** The editor and its helper
  modules index text by `char` (Unicode scalar value). A combining mark or a
  multi-codepoint emoji sequence can therefore be split by caret motion or
  selection. Single-codepoint emoji are covered by the unit tests above.
- **Headless ≠ platform.** `egui_kittest` drives the widget tree without a
  window, IME or OS accessibility bridge. Passing it does not prove Narrator
  speech or IME behaviour.
- **Zoom is workbench zoom.** Ctrl++ / Ctrl+- / Ctrl+Alt+0 scale the egui
  context; they are separate from the monitor DPI and from the layout-preview
  zoom (`zoomfit::fit`, device preview).

## Windows manual verification checklist

1. Narrator on: focus the editor, select a line and confirm the caret line,
   text and selection are announced; open a dialog and confirm labels.
2. Microsoft Pinyin and Japanese IME: type into the editor and into a dialog
   field; verify preedit, commit, cancel and shortcut suppression.
3. Display settings 125% and 150% (and a mixed-DPI second monitor): confirm
   text, icons and the caret are not clipped, and that Ctrl+= / Ctrl+- /
   Ctrl+Alt+0 keep the editor font size stable.
4. Open a 5 MB Kotlin file: type, scroll, undo/redo; note input latency.
5. Idle for 30 s with no background job: confirm the process does not redraw
   continuously and CPU stays near zero; repeat while a build streams.
