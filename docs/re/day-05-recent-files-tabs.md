# Day 5 — Recent Files and tab management

## Recent Files (`Ctrl+E`)

Android Studio's recent-files switcher: opened from the project menu
(`Recent Files…`) or `Ctrl+E`, with a filter field, Up/Down selection and Enter or
click to reopen. Entries are newest-first, capped at 10, per project, and include
the project-relative path next to the name. Nothing is shown if no file has been
opened yet; `Esc` closes it.

The model keeps the list in `Studio::recent_files` and filters by file name or full
path in `recent_file_candidates`, so it is testable without the window.

## Tab context menu

Right-clicking an editor tab now offers:

- **Close** — same path as the `x` and `Ctrl+W`, including the save/discard prompt
  for a modified buffer;
- **Close Others** — keeps the clicked tab active;
- **Close All** — empties the tab strip.

Close Others / Close All refuse and show an error banner when any affected buffer
has unsaved changes, instead of silently discarding edits or prompting for an
unknown sequence of files. Middle-click still closes a single tab.

## Verification

`cargo test`: 40 library, 6 CLI-binary, 6 CLI-integration and 22 GUI tests pass;
the 2 real-Gradle tests stay ignored. New tests:

- recent files are newest-first, filter case-insensitively, and Close All clears
  the tab strip;
- Close Others keeps exactly one tab and refuses while another buffer is dirty;
- `Ctrl+E` opens the popup, filters to `a.txt` and Enter brings it back.

Not done: the popup and context menu were not inspected on screen (no window was
opened); coverage is the headless widget/model tests above.

## Remaining Android Studio gaps

Emulator/AVD management, Gradle sync/progress UI, logcat tag/package filters,
completion and refactoring, inspections, terminal, plugins, VCS.
