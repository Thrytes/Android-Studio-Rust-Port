# Day 8 — Per-tab edit history, caret memory and truth-telling dirty state

## What the editor did before

The multiline `TextEdit` had egui's built-in undo stack, which is keyed to the
widget and unaware of line commands, save state or tabs. Line commands
(`Ctrl+D`, delete line, move line, `Ctrl+/`) mutated `Document::text` directly
and could not be undone at all. Tab switches reset the status-bar cursor to
1:1 and Back/Forward jumped to line 1 of the destination.

## Design

`src/history.rs` is a diff-based undo stack per `Document`:

- an entry is `{ start, removed, inserted, caret before, caret after }`, so
  memory grows with the edit, not with the file;
- consecutive typed characters coalesce inside a 700 ms typing run; saving
  ends the run, which is what makes "save A, type B, undo" land on A;
- insertions and backspaces coalesce only when they are contiguous; commands
  never coalesce;
- history is bounded to 200 steps and 4 MiB of removed/inserted text per
  buffer; undo and redo bytes count against the same budget;
- undo applies the inverse region and returns the recorded caret; redo replays
  it; either resets the coalescing window.

`Document` keeps a mirror of the text as of the last recorded edit. When the
widget changes the buffer, one diff is taken against the mirror and stored.
This copies the buffer once per changed frame to compute the diff, but never
stores a whole-file snapshot per keystroke; only the changed region is kept.

Dirty state was already `text != saved_text`, and that is now exactly right:
undoing to the saved bytes is clean, redoing away from them is dirty, undoing
past the saved version is dirty.

Application commands build one entry each through `record_command`, so
duplicate line, delete line, move line and toggle comment undo in one step.

### Keyboard

`Ctrl+Z` undo, `Ctrl+Y` redo, `Ctrl+Shift+Z` redo, wired only while the editor
owns focus. `Ctrl+D` still duplicates a line; **Delete Line moved from Ctrl+Y
to Ctrl+Shift+Y**, because `Ctrl+Y` is Redo here (as the ticket requires).

The shortcuts consume the keys before the `TextEdit` draws, and the widget's
own undoer is cleared after each application undo, so the two histories never
compete. When Find, Go to File or File Structure has focus, the editor does not
own focus and the keys are left to the field.

### Caret, selection and scroll

- `Document` stores caret and anchor as character offsets; the editor writes
  them back every frame and restores them on tab switch.
- `Studio::restore_editor` carries a caret/selection pair to the editor after a
  tab switch, Back/Forward or undo.
- The editor `ScrollArea` now has a per-file id, so each tab keeps its own
  scroll offset while switching.
- History entries store character offsets, not line numbers. Leaving a tab
  updates that tab's history entry, so Back returns to where the caret was.
- An explicit jump (build error, File Structure, Find) still wins over the
  remembered caret and lands on the requested line even if that tab was
  scrolled elsewhere.

## Regression tests added

- `history::tests::{typing_and_backspace_round_trip,
  a_typing_burst_is_one_step, non_ascii_edits_never_split_a_character,
  new_edit_after_undo_clears_redo, history_is_bounded}`.
- `studio::tests::non_ascii_selection_replacement_undoes_in_one_step` replaces a
  whole emoji selection, undoes and checks the caret selection is restored.
- `studio::tests::each_line_command_is_a_single_undo_step`.
- `studio::tests::closing_a_project_is_prompted_when_a_tab_is_dirty`.
- GUI (`tests/gui.rs`):
  - `undo_in_one_tab_leaves_the_saved_file_clean_and_the_other_dirty` — the
    ticket's two-file workflow with a Java file and an XML file;
  - `redo_after_undo_marks_the_saved_buffer_dirty_again`;
  - `ctrl_z_in_the_find_field_does_not_undo_the_file`;
  - `back_returns_to_the_caret_remembered_for_that_tab`.

## Results

`cargo test --workspace --locked --offline`:

- 58 library tests (including 5 history and 3 new studio tests) pass;
- 29 GUI widget tests pass;
- CLI binary/integration tests pass;
- 2 real-Gradle tests remain ignored (they need an SDK and Gradle cache).

`cargo check --all-targets` is clean and `cargo build --release` succeeds.

## Interactive vs automated

Automated: everything above runs the real widget tree headlessly through
egui_kittest — real clicks on tabs and dialogs, real accesskit text edits, real
key events for save and undo.

Interactive: none of this sprint's editor path was clicked through in the live
window; the live launch was only used for the Welcome screenshot. Long-file
typing was not measured interactively.

## Known limits

- The mirror copy is O(file) per changed frame; the 4 MiB history budget and
  diff-only entries keep retained memory bounded, but a multi-megabyte file
  still pays a transient copy per edit.
- Selection restore is covered at the model level; there is no automated
  drag-selection test.
- Multi-cursor editing, auto-indent and completion remain unimplemented.
