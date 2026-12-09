# Day 15 - Five-feature batch (subagent modules + wiring)

Five dependency-free modules were written in parallel by subagents, each owning
exactly one new file, then wired into `studio.rs` / `gui.rs` here.

## Features

1. **Find & Replace** (`src/replace.rs` + find bar) - Ctrl+R opens the replace
   row. `Replace` swaps the active match and moves to the next one; `All`
   replaces every match as a single undo step. Character-offset based, so
   Unicode text is safe.
2. **Line commands** (`src/lineops.rs`) - Ctrl+Alt+S sort, Ctrl+Alt+U remove
   duplicate lines, Ctrl+Alt+W trim trailing whitespace, Ctrl+Alt+E toggle
   line endings (LF <-> CRLF). Applies to the selection, or the whole document
   when there is no selection; one undo step.
3. **Recent Locations** (`src/recent_locations.rs`) - Ctrl+Shift+E lists the
   last 50 visited file:line pairs, newest first, deduped, click to jump.
4. **New File / Delete File** (`src/fileops.rs`) - Alt+Insert creates a path
   relative to the project root (parents included) and opens it; Alt+Delete
   deletes the active file after confirmation. Refuses paths outside the
   project, directories, and dirty buffers.
5. **Status bar file facts** (`src/filefacts.rs`) - the status bar now detects
   the real line separator and indentation (tab vs spaces and width) instead
   of the previous hardcoded "LF / Spaces: 4".

## Verification

- Each module was verified standalone by its author with `rustc --test`.
- After wiring: `cargo build --all-targets` clean, no warnings.
- Full suite: 183 library tests and all integration suites pass (34 GUI tests,
  8 CLI, 8 LSP, 2 session, 1 terminal).
- One GUI assertion was updated on purpose: the gutter test expected the old
  hardcoded "Spaces: 4"; the fixture is 2-space indented and detection now
  reports "Spaces: 2".
