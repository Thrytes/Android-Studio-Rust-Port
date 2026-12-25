# Day 8 — Welcome screen and the startup bypass

## Why Welcome never appeared

`RustStudio.bat` started the window with `--open "%~dp0fixtures\demo-app"` on
every double-click. The window itself never reopened a project on its own, but
the launcher always handed it one, so `studio.project` was `Some` before the
first frame and the editor layout rendered instead of Welcome. The existing GUI
test passed because it constructed `Studio::new` with no project.

A second launcher bug surfaced while verifying through the .bat: the
"already running" check used `find`, and when the batch file runs from a Git
Bash shell, GNU `find` shadows `find.exe`. The check then failed open, the
launcher printed "already running" and sat on `pause`. It now uses `findstr`.

## What changed

- `RustStudio.bat` starts `rust-studio.exe` with **no arguments** by default.
  A folder argument still maps to `--open "<folder>"`.
- `src/startup.rs` (new) parses the window arguments and is unit tested:
  no arguments -> `project: None`; `--open DIR` -> that project; `--help`;
  unknown arguments; a bare folder is accepted.
- `src/bin/rust_studio.rs` uses it and only opens a project that was named.
- The launcher-level regression test reads `RustStudio.bat` and asserts the
  default branch has no fixture and no `--open`, and that the argument branch
  still forwards the folder.

## Welcome screen

`welcome_screen` in `src/gui.rs` is a full-window screen; `draw` returns before
the toolbar, rail, project tree, Build pane and status bar when no project is
open.

- 300 px left sidebar: product mark, "Rust Studio", the crate version
  (`env!("CARGO_PKG_VERSION")`, currently 0.1.0), then Projects (selected,
  blue), Customize, Plugins, Learn Rust Studio, My Courses, and a settings
  gear at the bottom.
- Main area: "Welcome to Rust Studio", the two-line subtitle from the
  screenshot, then New Project / Open / Get from VCS as fixed 120 px tiles in
  one row, then "More Actions v".
- Icons are painted with egui shapes (plus, folder, branch), so the project
  carries no third-party icon licensing.
- **Open** opens the folder picker; cancelling returns to the same screen.
  A chosen folder goes through `request_project`, so dirty tabs still prompt.
- Recent projects are listed under the actions and preserve the existing
  persisted `recent_projects` history.

New Project is enabled as of day 9 (see `day-09-new-project-parity.md`).
The sidebar entries and gear are now live views rather than placeholder
tooltips. `Studio.welcome_page` selects one of `WelcomePage::{Projects,
Customize, Plugins, Learn, Courses}` while no project is open:

- **Customize** edits the editor theme (dark/light), interface zoom, font
  size, tab size, soft wrap, line numbers and the keymap (profiles, filter,
  rebind, reset) with an Apply and save / Open all settings route.
- **Plugins** shows the registry summary, installed plugins and capabilities,
  language servers, stale catalog manifests with one-click Update, and opens
  the full Plugins or Marketplace dialogs.
- **Learn Rust Studio** is an offline quick-start guide with buttons that
  open New Project, Customize, Plugins, Marketplace, Settings and Projects.
- **My Courses** lists four guided checklists whose start buttons route into
  New Project, Customize, Plugins and Learn.
- The bottom gear opens the existing Settings dialog over Welcome; Settings,
  Plugins and Marketplace dialogs are rendered before the no-project early
  return in `draw`.

Get from VCS, Import Project and New Project from Version Control remain
documented placeholders under RS-003. Tickets:

| ID | Action |
| --- | --- |
| RS-002 | New Project wizard — done (day 9) |
| RS-003 | Get from VCS / Import Project — placeholder |
| RS-004 | Customize (themes and keymaps) — done: Welcome page |
| RS-005 | Plugin manager — done: Welcome page + Plugins/Marketplace dialogs |
| RS-006 | Learn Rust Studio content — done: offline quick-start page |
| RS-007 | My Courses — done: built-in guided course cards |
| RS-008 | Settings dialog — done: gear opens Settings over Welcome |

## Close Project

`request_close_project` now routes through the same prompt as any other
destructive action: Save writes every dirty buffer, Discard reverts them and
Cancel keeps the project open. Only after that does `close_project` clear the
editor and show Welcome again. The project stays in `recent_projects`.

## Verification

- `welcome_screen_replaces_the_editor_until_a_project_is_open` checks the
  heading, product name, version, Projects entry, the three tiles, no rail,
  no Build toggle and no editor placeholder. It also checks tile geometry:
  left-to-right order, same row, inside the window, and the heading to the
  right of the 300 px sidebar. The first version of the screen failed exactly
  here: each tile was wrapped in `vertical_centered`, which let the first tile
  expand to the whole row, so only New Project was visible.
- `welcome_sidebar_navigation_switches_between_working_pages`,
  `welcome_customize_page_edits_theme_editor_and_keymap_without_a_project`,
  `welcome_plugins_page_opens_manager_marketplace_and_reloads`,
  `welcome_learn_and_courses_pages_route_into_workflows` and
  `welcome_settings_gear_opens_settings_over_the_welcome_screen` drive every
  Welcome sidebar entry, the gear, the Customize controls (theme toggle, soft
  wrap, shortcut rebind/reset, Settings route), Plugins reload and dialog
  buttons, Learn/Courses routes and the Settings dialog over Welcome.
- `launcher_defaults_to_welcome_and_opens_a_project_only_when_passed_one`.
- `close_project_asks_about_dirty_tabs_and_returns_to_welcome` drives Cancel
  then Discard through the real dialog and checks the file on disk is unchanged.
- `src/startup.rs` unit tests.

## Interactive check

Launched through `RustStudio.bat` with the existing `%APPDATA%\RustStudio`
settings intact. The first window is `docs/re/day-08-welcome-first.png`:
sidebar with Projects selected, all three tiles in one row, More Actions.
The window is still open after capture (the screenshot also caught the desktop
edge and taskbar because it is a screen capture of the window rectangle).

Not automated: clicking Open in a live window, because the native folder picker
is a blocking OS dialog. The routing behind it (`request_project`) is covered
by the dirty-project and close-project tests.
