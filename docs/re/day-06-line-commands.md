# Day 6 — Android Studio line commands

Editor shortcuts that match Android Studio's keymap (Windows/Linux):

| Shortcut | Action |
| --- | --- |
| `Ctrl+D` | Duplicate the caret's line below, caret stays on the copy |
| `Ctrl+Y` | Delete the caret's line |
| `Alt+Shift+Up` | Move the line up |
| `Alt+Shift+Down` | Move the line down |
| `Ctrl+/` | Comment/uncomment the line (`//`; `<!-- -->` for XML) |

All operate on the caret's line (1-based), keep the caret's column where the text
allows, clamp it when deleting the last line, and clear any pending
find/goto reveal so the next frame does not jump backwards. Edits go through the
normal `Document` buffer, so they mark the tab dirty, participate in the existing
save/discard prompt, and are undoable only via reload today (no undo stack yet).

## Verification

`cargo test`: 42 library, 6 CLI-binary, 6 CLI-integration and 23 GUI tests pass;
the 2 real-Gradle tests stay ignored. New tests:

- duplicate / delete / move down / toggle-comment sequence on a text file,
  including caret positions and the no-trailing-newline case;
- XML lines use `<!-- ... -->` and toggle back cleanly;
- `Ctrl+D` through the real widget tree duplicates the line and dirties the tab.

Not checked on screen; the shortcuts are exercised through the headless widget
harness. No undo/redo stack, multi-line selection commands, auto-indent or
reformat (`Ctrl+Alt+L`) are implemented yet — those are the next editor-depth
items, along with completion and inspections.

Build the launcher target with `RustStudio.bat`; it rebuilds before opening.
