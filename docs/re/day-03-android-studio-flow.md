# Day 3 — Android Studio flow: Welcome, navigation, Structure, Find, Problems

Goal: keep closing the gap between Rust Studio and Android Studio in the places
a developer touches every minute, without changing the tested Gradle/ADB backend.

## Launcher

`RustStudio.bat` in the project root is the always-current entry point:

- kills nothing; if `rust-studio.exe` is already running it asks you to close it
  (a running window locks the binary and the link step would fail),
- runs `cargo build --release` so the window is never stale,
- starts `target\release\rust-studio.exe --open fixtures\demo-app`, or the folder
  given as the first argument: `RustStudio.bat "D:\path\to\project"`,
- closes the console after launching; only build failures pause.

## New flow, matching Android Studio

**Welcome screen.** With no project open the centre is now the Android Studio
start screen shape: product name, a one-line subtitle, `Open Project…`, and a
Recent projects list backed by `%APPDATA%\RustStudio\workspace.json`
(`recent_projects`, most recent first, missing folders dropped). `Close Project`
returns here instead of leaving an empty editor.

**Back / Forward.** The toolbar starts with `<` and `>` history arrows before the
project menu, disabled when there is no destination, with tooltips and
`Ctrl+Alt+Left` / `Ctrl+Alt+Right`. Opening files and jumping to a line (Structure,
Find, Problems, build errors) records one destination per file+line; history is
per project and capped at 100 entries. Moving back reopens a closed file without
adding a new entry.

**Editor breadcrumbs.** A slim strip under the tabs shows
`app > src > main > java > dev.rstudio.fixture > MainActivity.java`, with the file
name brighter than its parents, instead of breadcrumbs living only in the status
bar.

**Structure tool window.** `S` in the rail / `Alt+7` docks a symbol outline under
Project with a draggable splitter: Java/Kotlin types, methods, fields, Kotlin
`fun`/`val`, and nested XML tags, each jumping to its line. Outline parsing is
content-keyed, so it updates as the buffer changes.

**Find in file.** `Ctrl+F` opens the bar under the breadcrumbs: query field,
match-case toggle, `1/2` / `No matches`, Prev/Next, Enter / `Shift+Enter`,
`F3` / `Shift+F3`, `Esc` to close. Matches are character offsets, so multi-byte
text lands the caret exactly.

**Go to File.** `Ctrl+Shift+N` (also the project menu) opens a searchable list of
project-relative paths, ranked name-match first; Enter opens the first hit.

**Problems tab.** The Build tool window now has `Build` and `Problems (n)` tabs;
Problems lists unique compile errors with clickable `file:line` links and the
message, and says `No problems` when clean.

**Smaller familiar touches.** The status bar adds `UTF-8`, `Spaces: 4`, `LF` and
the language tag on the right; middle-clicking a tab closes it; `Ctrl+W` closes
the active tab through the same dirty-buffer prompt as the `x`.

## Verification

`cargo test` — 27 library, 14 CLI-binary, 6 CLI integration and 19 GUI tests pass;
the 2 real-Gradle tests remain ignored by default. New coverage:

- find matching (case, offsets, wrap, no-match), Go to File ranking, outline cache
  refresh, history back/forward with line restore, `close_project` reset;
- Welcome screen replaces the editor placeholder and offers `Open Project…`;
- toolbar Back/Forward walk between two files;
- Structure opens from the rail, lists `onCreate()`, jumps to line 4, `Alt+7` hides;
- `Ctrl+F` opens, counts `1/2`, Next moves to column 12 and wraps, `Esc` closes;
- `Ctrl+Shift+N` filters to a project-relative path and opens that file;
- Problems tab switches and reports `No problems`.

No window was opened during this pass (at the user's request). The only visual
evidence for the dock is the earlier `06-structure-tool-window.png`; Welcome,
breadcrumbs, history arrows and the new status fields are covered by the headless
widget tests but were not inspected on screen.

## Still intentionally narrower than Android Studio

No Logcat/device manager (no device attached), no Gradle sync UI, no refactoring,
completion, inspections, plugins or version control. One project at a time and the
tested assemble/install/launch path remain the backend contract.
