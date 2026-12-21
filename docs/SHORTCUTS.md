# Keyboard shortcuts

Every chord below comes from the code: the hard-coded handlers in
`shortcuts()` (`src/gui.rs:368-1517`, keys consumed with
`input_mut(...consume_key...)`), the toolbar Alt+letter mnemonics
(`src/gui.rs:1532-1598`), and the default keymap in `src/keymap.rs`.
Nothing here is invented. Last audited 2026-12-21
(`.coding-progress/SHORTCUT-AUDIT.md` has the full chord -> handler -> line table).

**Rebindable vs hard-coded.** `src/keymap.rs` defines 15 default actions and
the Settings dialog edits them (`Studio::keymap`, `src/studio.rs:3927-3934`;
rebind/reset/conflicts at `src/studio.rs:24036-24102`; the editor is drawn at
`src/gui.rs:16345-16464`). However, `src/gui.rs` currently handles keys with
fixed `consume_key` chords - no code reads the keymap bindings when
dispatching a shortcut. So every shortcut is effectively **hard-coded**
today; the keymap table is editable but not consulted at dispatch time. The
tables mark keymap-listed chords as *rebindable (stored)*.

## Editing

| Shortcut | Action | Rebindable |
|---|---|---|
| Ctrl+Space | Code completion | hard-coded |
| Alt+Enter | Quick fixes / intentions | hard-coded |
| Ctrl+S | Save | rebindable (stored) |
| Shift+F6 | Rename | hard-coded |
| Ctrl+F6 | Change signature | hard-coded |
| F6 | Move class | hard-coded |
| Ctrl+P | Parameter info | hard-coded |
| Ctrl+Alt+Shift+S | Sort lines | hard-coded |
| Ctrl+Alt+U | Remove duplicate lines | hard-coded |
| Ctrl+Alt+W | Trim whitespace | hard-coded |
| Ctrl+Alt+E | Toggle line endings | hard-coded |
| Ctrl+Alt+R | Reverse lines | hard-coded |
| Ctrl+Shift+U | Toggle case | hard-coded |
| Ctrl+J | Live templates | hard-coded |
| Ctrl+Alt+Shift+C | Convert (units, colours, ...) | hard-coded |
| Ctrl+Alt+Shift+Insert | New scratch file | hard-coded |
| Ctrl+Alt+Shift+P | Expand postfix template | hard-coded |
| Ctrl+Alt+Shift+R | Rearrange code | hard-coded |
| Ctrl+Alt+M | Extract method | hard-coded |
| Ctrl+Alt+N | Inline variable | hard-coded |
| Ctrl+Alt+V | Introduce variable | hard-coded |
| Ctrl+D | Duplicate line | hard-coded |
| Ctrl+Shift+Y | Delete line | hard-coded |
| Ctrl+Shift+J | Join lines | hard-coded |
| Ctrl+/ | Toggle comment | hard-coded |
| Ctrl+L | Select current line | hard-coded |
| Ctrl+Z | Undo (application history, editor focused) | hard-coded |
| Ctrl+Shift+Z or Ctrl+Y | Redo (editor focused) | hard-coded |
| Alt+Shift+Up | Move line up | hard-coded |
| Alt+Shift+Down | Move line down | hard-coded |
| Ctrl+Shift+Up | Move statement up | hard-coded |
| Ctrl+Shift+Down | Move statement down | hard-coded |
| Shift+Enter | Insert line above (editor focused) | hard-coded |
| Insert | Toggle overwrite mode | hard-coded |
| Alt+M | Start / stop macro recording | hard-coded |
| Alt+Shift+M | Replay macro | hard-coded |
| Tab / Shift+Tab | Next / previous live-template slot | hard-coded |
| Esc | Finish live template | hard-coded |

Completion popup while open: Up/Down move the selection, Enter or Tab accepts,
Esc closes it.

## Navigation

| Shortcut | Action | Rebindable |
|---|---|---|
| Ctrl+Alt+Left | Navigate back | hard-coded |
| Ctrl+Alt+Right | Navigate forward | hard-coded |
| Ctrl+B | Go to declaration | hard-coded |
| Ctrl+Alt+B | Go to implementation | hard-coded |
| Alt+B | Go to binding view | hard-coded |
| Ctrl+F12 | File structure | hard-coded |
| Ctrl+E | Recent files | hard-coded |
| Ctrl+Shift+E | Recent locations | hard-coded |
| Ctrl+G | Go to line | rebindable (stored) |
| Ctrl+N | Go to class | rebindable (stored) |
| Ctrl+Alt+Shift+N | Go to symbol | rebindable (stored) |
| Ctrl+Shift+N | Go to file | rebindable (stored) |
| Ctrl+H | Type hierarchy | hard-coded |
| Ctrl+Alt+C | Call hierarchy | hard-coded |
| Ctrl+Shift+Backspace | Go to last edit | hard-coded |
| Ctrl+W / Ctrl+Shift+W | Extend / shrink selection | hard-coded |
| Ctrl+F4 | Close tab | hard-coded |
| Ctrl+Shift+T | Reopen closed tab | rebindable (stored) |
| Ctrl+M | Jump to matching bracket | hard-coded |
| Ctrl+0 … Ctrl+9 | Go to numbered bookmark | hard-coded |
| Ctrl+Shift+0 … Ctrl+Shift+9 | Toggle numbered bookmark | hard-coded |
| F11 | Toggle bookmark | hard-coded |
| Shift+F11 | Bookmarks list | hard-coded |
| Alt+1 | Toggle Project tool window | hard-coded |
| Alt+7 | Toggle Structure tool window | hard-coded |
| F1 | Quick documentation | hard-coded |
| Ctrl+Shift+I | Quick definition | hard-coded |
| Alt+F7 | Find usages | hard-coded |

## Search

| Shortcut | Action | Rebindable |
|---|---|---|
| Ctrl+F | Find | rebindable (stored) |
| Ctrl+Shift+F | Find in files | rebindable (stored) |
| Ctrl+R | Replace | rebindable (stored) |
| F3 / Shift+F3 | Find next / previous | hard-coded |
| Ctrl+Shift+A | Search Everywhere / command palette | hard-coded |
| Ctrl+Shift+V | Clipboard history | hard-coded |
| Ctrl+Shift+C | Copy `file:line:column` reference | hard-coded |
| Ctrl+Alt+Shift+Y | Copy Reference (qualified symbol) | hard-coded |
| Esc | Close find, replace or find-in-files | |

## Build / Run

| Shortcut | Action | Rebindable |
|---|---|---|
| Shift+F10 | Run | rebindable (stored) |
| Ctrl+F9 | Run active configuration | hard-coded |
| Ctrl+Shift+F9 | Rebuild | hard-coded |
| Ctrl+F2 | Cancel the active run | hard-coded |
| Ctrl+Alt+A | APK analyzer (pick a package) | hard-coded |
| Ctrl+Alt+F11 | Coverage (pick a JaCoCo report) | hard-coded |

## Debug

No debug shortcuts are handled in `src/gui.rs`. The keymap table lists
`debug` = Shift+F9, and the command palette shows the same chord
(`src/commandpalette.rs:46`), but no `consume_key` handles Shift+F9, so that
binding has no handler.

## Git

| Shortcut | Action | Rebindable |
|---|---|---|
| Ctrl+Alt+Shift+B | Annotate with blame | hard-coded |
| Ctrl+Alt+H | Local History | hard-coded |

## Windows / Tools

| Shortcut | Action | Rebindable |
|---|---|---|
| Ctrl+Alt+S | Settings | rebindable (stored) |
| Ctrl+Alt+T | Surround with | hard-coded |
| Ctrl+Alt+O | Optimize imports | rebindable (stored) |
| Ctrl+O | Open File | hard-coded |
| Ctrl+Alt+Shift+G | Override Members | hard-coded |
| Ctrl+I | Implement members | hard-coded |
| Ctrl+Shift+M | Markdown preview | hard-coded |
| Alt+Insert | New file | hard-coded |
| Alt+Delete | Safe delete | hard-coded |
| Alt+O | Resource overlay provenance | hard-coded |
| Alt+G | Create style from selected view attributes | hard-coded |
| Alt+H | Theme inheritance explorer | hard-coded |
| Alt+S | Resource shrinker report | hard-coded |
| Alt+N | Nine-patch editor | hard-coded |
| Alt+A | Animated vector timeline | hard-coded |
| Alt+Shift+P | Nine-patch seam lint | hard-coded |
| Ctrl+Alt+Shift+E | Emoji picker | hard-coded |
| Ctrl+Alt+Shift+L | Line filter | hard-coded |
| Ctrl+Alt+Shift+M | Export Markdown HTML | hard-coded |
| Ctrl+Alt+Shift+J | JSON path tool | hard-coded |
| Ctrl+Alt+Shift+K | Colour picker | hard-coded |
| Ctrl+Alt+Shift+V | Layout validation grid | hard-coded |
| Ctrl+Alt+Shift+Q | ConstraintLayout anchor editor | hard-coded |
| Ctrl+Alt+Shift+T | Open related test / production class | hard-coded |
| Ctrl+Alt+Shift+Z | Distraction-free mode | hard-coded |
| Ctrl+Alt+Shift+X | Reveal active file in Explorer | hard-coded |
| Ctrl+Plus or Ctrl+Equals | Zoom in | hard-coded |
| Ctrl+Minus | Zoom out | hard-coded |
| Ctrl+Alt+0 | Reset zoom | hard-coded |
| Ctrl+Alt+P | Project intelligence | hard-coded |
| Ctrl+Alt+I | Change impact | hard-coded |
| Esc | Close open dialogs and popups | |

## Alt+letter toolbar mnemonics

`alt_mnemonic` (`src/gui.rs:21290`) reads Alt+letter in the toolbar
(`src/gui.rs:1548-1614`): Alt+F opens a project, Alt+G go to file, Alt+N new
module, Alt+R recent files, Alt+D refresh devices, Alt+S sync project,
Alt+B toggle build, Alt+U run active. The reader does not consume the key, and
`shortcuts()` runs first, so Alt+G, Alt+N, Alt+S and Alt+B never fire
(see Known conflicts).

## Known conflicts

`shortcuts()` runs first in every frame (`src/gui.rs:158`, before the toolbar
at 167 and every dialog). `consume_key` uses egui's `matches_logically`: the
handler's Ctrl/Command, Alt and Shift must be held, but **extra Alt/Shift on
the key press is ignored**. A less-specific chord registered earlier therefore
also consumes a more-specific one, and the first registration wins.

### Chords changed (2026-12-21)

| Action | Old | New | Why |
|---|---|---|---|
| Copy Reference | Ctrl+Alt+Shift+R | Ctrl+Alt+Shift+Y | Ctrl+R (Replace) consumed the old chord first; nothing shadows Y now (the redo block is registered later) |
| Override Members | Ctrl+O | Ctrl+Alt+Shift+G | Ctrl+O is Open File (`src/gui.rs:634`); handler and palette label now agree (`src/commandpalette.rs:64`) |

Open File keeps Ctrl+O. There is no Copy Reference entry in the command
palette, so its chord is only listed in this doc and in the handler comment
(`src/gui.rs:767-768`).

Also on 2026-12-21: the superseded Ctrl+Alt+Shift+R macro-record and
Ctrl+Alt+M macro-replay handlers were removed (the macro flow is Alt+M /
Alt+Shift+M, `src/gui.rs:808-825`), Rearrange Code's handler moved above
Ctrl+R (`src/gui.rs:440-452`), and Reverse lines moved above Ctrl+R
(`src/gui.rs:554-563`), so Ctrl+Alt+Shift+R and Ctrl+Alt+R now reach them.

### Remaining conflicts

The first column is the handler that wins; every chord in its row is consumed
by it and the listed action never runs.

| Winner | Also consumes | Dead actions |
|---|---|---|
| Save `Ctrl+S` `src/gui.rs:516` | Ctrl+Alt+S, Ctrl+Alt+Shift+S | Settings (`:563`), Sort lines (`:555`) |
| Parameter info `Ctrl+P` `src/gui.rs:501` | Ctrl+Alt+P, Ctrl+Alt+Shift+P | Project intelligence (`:968`), Expand postfix template (`:659`) |
| Go to implementation `Ctrl+Alt+B` `src/gui.rs:715` | Ctrl+Alt+Shift+B | Annotate with blame (`:728`) |
| Record macro `Alt+M` `src/gui.rs:791` | Alt+Shift+M | Replay macro (`:802`) |
| Implement members `Ctrl+I` `src/gui.rs:632` | Ctrl+Shift+I, Ctrl+Alt+I | Quick definition (`:907`), Change impact (`:977`) |
| Live templates `Ctrl+J` `src/gui.rs:686` | Ctrl+Shift+J, Ctrl+Alt+Shift+J | Join lines (`:989`), JSON path tool (`:1265`) |
| Introduce variable `Ctrl+Alt+V` `src/gui.rs:824` | Ctrl+Alt+Shift+V | Layout validation (`:1011`) |
| Extend selection `Ctrl+W` `src/gui.rs:1106` | Ctrl+Shift+W | Shrink selection (`:1109`) |
| Find next `F3` `src/gui.rs:1141` | Shift+F3 | Find previous (`:1144`) |
| Run active `Ctrl+F9` `src/gui.rs:1152` | Ctrl+Shift+F9 | Rebuild (`:1157`) |
| Toggle bookmark `F11` `src/gui.rs:1170` | Shift+F11 | Bookmarks list (`:1173`) |
| Recent locations `Ctrl+Shift+E` `src/gui.rs:544` | Ctrl+Alt+Shift+E | Emoji picker (`:1225`) |
| Reformat code `Ctrl+Alt+L` `src/gui.rs:922` | Ctrl+Alt+Shift+L | Line filter (`:1239`) |
| Extract method `Ctrl+Alt+M` `src/gui.rs:782` | Ctrl+Alt+Shift+M | Export Markdown HTML (`:1253`) |
| Surround with `Ctrl+Alt+T` `src/gui.rs:604` | Ctrl+Alt+Shift+T | Open related test / production class (`:1359`) |

Ctrl+R no longer shadows anything: Ctrl+Alt+R goes to Reverse lines
(`:554-563`) and Ctrl+Alt+Shift+R to Rearrange Code (`:440-452`), both
registered before it. Ctrl+Alt+Shift+G (Override Members, `:639-648`) has no
earlier consumer. Ctrl+Alt+Shift+Y (Copy Reference, `:769-784`) is not
shadowed either; see conditional chains for the Y ordering.

Line numbers are as of the 2026-12-21 pass; the file is edited concurrently,
so re-grep before relying on an exact line.

Duplicate registrations (same action twice, second dead): Alt+B
`src/gui.rs:871`, `:877` and `:883`; Insert `src/gui.rs:1308`, `:1331` and
`:1390`.

Conditional chains - the first consumer only wins while its guard is active:

- Completion popup open: Enter `src/gui.rs:399`, Tab `:400`, Esc `:404` and
  Down/Up `:393`/`:396` are consumed before Shift+Enter (`:481`), Alt+Enter
  (`:487`), Shift+Tab (`:415`), Tab (`:417`), live-template Esc (`:420`),
  Alt+Shift+Up/Down (`:1053`/`:1062`) and the dialog lists.
- Editor focused: Ctrl+Shift+Z redo `src/gui.rs:1052` consumes
  Ctrl+Alt+Shift+Z distraction-free mode (`:1436`). Y has no such shadow:
  Ctrl+Shift+Y delete line (`:1013`) and Ctrl+Alt+Shift+Y Copy Reference
  (`:769`) are registered before the redo block (`:1049`), so they win and
  Ctrl+Y redo (`:1054`) never sees those chords.
- New-project wizard open: Esc `src/gui.rs:386` cancels it and returns from
  `shortcuts()`, so no other chord runs that frame.

Alt+letter mnemonics: Alt+G `src/gui.rs:734`, Alt+B `:871`, Alt+S `:1047` and
Alt+N `:1286` are consumed before the toolbar reader
(`src/gui.rs:1532-1598`), so the mnemonics for go-to-file, build, sync and new
module are dead. Alt+F, Alt+R, Alt+D and Alt+U still work.

The keymap table itself is conflict-free: `cargo test --locked --lib keymap`
passes 30 tests, including `default_keymap_has_unique_chords` and
`keymap_rebinding_reports_conflicts_and_resets`. The conflicts above are
between fixed dispatcher chords and their labels, which the keymap tests do
not see.

## Rebind

Settings -> Keymap (Ctrl+Alt+S is currently consumed by Save, see Known
conflicts; the menu opens Settings): pick an action, type the new chord and
apply (`Studio::keymap_rebind`), or reset one action / the whole keymap. The
built-in defaults live in `DEFAULT_BINDINGS` in `src/keymap.rs`; profiles are
parsed by `src/keymapprofile.rs`.
