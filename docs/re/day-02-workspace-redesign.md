# Day 2 — Workspace redesign to match Android Studio

Goal: put Rust Studio next to Android Studio on Windows, open the same
`MainActivity.java`, and recognise immediately how to browse the project, edit,
pick a build variant, run, and read a failure. Native Rust/egui app, tested
Gradle/ADB workflow unchanged.

## Reference

Android Studio `2026.2.2` (installed at `D:\MISC INSTALLS\Android Studio`), the
demo fixture open, `MainActivity.java` in the editor, Project tool window shown,
Build collapsed, window 1366 × 816, 100 % scaling:
`docs/re/01-android-studio-reference.png`.

Elements used as the target: compact top toolbar with the project menu on the
left, then the run configuration, then the green Run; a narrow tool-window rail;
a resizable Project pane; a tab strip with a clearly marked active tab; a
right-aligned line-number gutter; breadcrumbs plus `Ln / Col` in a slim status
bar; Build collapsed until something runs.

### The three most visible differences before this change

1. **Actions were in the wrong places.** The run configuration lived in a
   permanent right-hand sidebar, while the toolbar had no project menu and no
   configuration dropdown — the two things an Android Studio user reaches for
   first were absent or on the wrong side.
2. **The editor was a plain text box.** One untabbed document at a time, no line
   numbers, no syntax colouring, so the central surface did not read as a code
   editor and files could not be switched without losing the previous buffer.
3. **Build was always on screen and the tree was noisy.** The fixed Build pane
   took vertical space even when idle, and every intermediate package directory
   (`dev`, `rstudio`, `fixture`) was its own row, pushing the editor down and
   widening the pane.

## What changed

**Toolbar** (`src/gui.rs`): project menu (`demo-app v` → Open Project…,
Close Project, full path on hover), run-configuration dropdown directly beside a
green Run button with its triangle painted (the bundled font has no `▶`), Save,
and a right-aligned Build toggle. The custom Gradle task moved into a working
**Run Configurations** dialog with live task validation; the dropdown no longer
holds a permanent sidebar. Only controls that do something are rendered.

**Tool windows**: 42 px rail with Project (`P`) and Build (`B`) buttons and
tooltips; Project is a resizable pane (width remembered), closable from its own
header, and toggled by `Alt+1`. Build starts collapsed, opens when a run starts
or fails, and can be hidden while the build keeps running.

**Editor**: real tabs with an active-tab outline and a `*` dirty marker, each
buffer kept independently; `Ctrl+S` saves the active buffer; closing a dirty tab
or switching project offers Save / Discard / Cancel. Line-number gutter is laid
out in the same scroll area as the text, so it cannot drift (verified on a
125-line file scrolled to line 81). Lightweight Java/XML colouring in
`src/highlight.rs`. Status bar shows breadcrumbs, `Ln / Col`, language and a
`Modified` flag.

**Project tree**: generated directories skipped, Java/Kotlin package chains
compacted into one row (`dev.rstudio.fixture`), file-type badges, opened files
highlighted, selection follows the active tab.

**Session restore**: open tabs, active tab and tool-window sizes persist in
`%APPDATA%\RustStudio\workspace.json`; a restart lands on the same file.

**Failure workflow**: build log lines that name `file:line` are links; clicking
one opens the file and moves the caret to that line. A failed build also shows
the first located errors under the Build header, and a successful APK with no
device reports `Build OK, no device` instead of a generic failure.

## Evidence

| Screenshot | What it shows |
| --- | --- |
| `01-android-studio-reference.png` | Android Studio, same window size, Project shown, Build collapsed |
| `02-rust-studio-editing.png` | Rust Studio, three tabs, `MainActivity.java` active, Build collapsed |
| `03-rust-studio-failed-build.png` | Real Gradle failure: `MainActivity.java:18` link, source visible, `Ln 18` after the click |
| `04-gutter-while-scrolled.png` | 125-line file scrolled to line 81; gutter rows stay aligned |
| `05-pro-build-no-device.png` | Pro Debug selected, `app-pro-debug.apk` built, then `no authorized device` |

## Verification

Automated (`cargo test`, all passing):

- 16 library unit tests (tree, compaction, tabs, dirty-close, project switch,
  task validation, log bounds, error-location parsing, breadcrumbs).
- 14 CLI tests, 6 integration tests (unchanged backend, real wrapper runs).
- 13 headless GUI tests driving the real widget tree: layout chrome, variant
  dropdown + configuration dialog, tree filtering, edit/save via widgets,
  independent tab buffers, dirty-tab Save/Discard/Cancel, project-switch prompt,
  gutter, Build toggle, `Ctrl+S`, `Alt+1`, refused tasks.
- 1 real-Gradle GUI test (ignored by default) run explicitly: edits
  `strings.xml` through the editor, runs Free Debug, switches to Pro Debug
  through the toolbar and runs it, then breaks the copy and asserts the failed
  build never reaches ADB and the previous APK survives.

Exercised in the running window (1366 × 816 and 1000 × 700):

- Opened the fixture, three files in tabs, active tab highlighted.
- Typed into the editor with the real keyboard, saved with `Ctrl+S` (file on
  disk updated, dirty marker and `Modified` cleared).
- Dragged the Project divider, restarted, pane reopened at the dragged width.
- `Alt+1` hid and restored Project; scrolled a long file and checked the gutter.
- `Shift+F10` (with the window focused) built and ran Free Debug: APK
  `app-free-debug.apk` (39 155 bytes), header `Build OK, no device`.
- Selected Pro Debug from the dropdown and pressed Run: real Gradle built
  `app-pro-debug.apk` (38 971 bytes) and the run stopped at deployment with
  `no authorized device attached`.
- Clicked the `MainActivity.java:18` link in a failed build; the caret moved to
  line 18 and the status bar showed `Ln 18, Col 1`.

Real Gradle, no emulator: both variants were built for real; no APK was
installed and nothing launched, because no device was attached. That boundary
is reported, not bypassed.

## Deliberately different from Android Studio

- No device selector, AVD manager, Version Control, Logcat or Gradle-sync UI;
  the app supports one project and the tested assemble/install/launch path.
- No code completion, refactoring, inspections or plugins.
- Tree disclosure uses `>` / `v` and rail buttons use `P` / `B` letters because
  the bundled font has no icon glyphs; tooltips carry the meaning.
- One dark theme only.

## Known gaps

- Build-pane height is persisted through the same mechanism as the project
  width, but only the width was re-verified by dragging in the live window.
- Injecting keystrokes into a window that Windows has not yet focused silently
  loses them; `Shift+F10` only worked once the window was focused first (a real
  user pressing the key in a focused window is unaffected).
- The pre-redesign Rust Studio UI was replaced before any capture existed, so
  the "before" reference here is Android Studio rather than the old window.
