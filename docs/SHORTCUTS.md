# Keyboard shortcuts

Every chord below comes from the code: the hard-coded handler in
`shortcuts()` (`src/gui.rs`, keys consumed with `input_mut(...consume_key...)`)
and the default keymap in `src/keymap.rs`. Nothing here is invented.

**Rebindable vs hard-coded.** `src/keymap.rs` defines 15 default actions and
the Settings dialog edits them (`Studio::keymap`, `src/studio.rs:11344-11364`;
the editor is drawn at `src/gui.rs:8312`). However, `src/gui.rs` currently
handles keys with fixed `consume_key` chords - no code reads the keymap
bindings when dispatching a shortcut. So every shortcut is effectively
**hard-coded** today; the keymap table is editable but not consulted at
dispatch time. The tables mark keymap-listed chords as *rebindable (stored)*.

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
| Ctrl+Shift+U | Toggle case | hard-coded |
| Ctrl+J | Live templates | hard-coded |
| Ctrl+Alt+Shift+C | Convert (units, colours, ...) | hard-coded |
| Ctrl+Alt+Shift+Insert | New scratch file | hard-coded |
| Ctrl+Alt+M | Extract method | hard-coded |
| Ctrl+Alt+N | Inline variable | hard-coded |
| Ctrl+Alt+V | Introduce variable | hard-coded |
| Ctrl+D | Duplicate line | hard-coded |
| Ctrl+Shift+Y | Delete line | hard-coded |
| Ctrl+/ | Toggle comment | hard-coded |
| Ctrl+Z | Undo (application history, editor focused) | hard-coded |
| Ctrl+Shift+Z or Ctrl+Y | Redo (editor focused) | hard-coded |
| Alt+Shift+Up | Move line up | hard-coded |
| Alt+Shift+Down | Move line down | hard-coded |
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
| Ctrl+F12 | File structure | hard-coded |
| Ctrl+E | Recent files | hard-coded |
| Ctrl+Shift+E | Recent locations | hard-coded |
| Ctrl+G | Go to line | rebindable (stored) |
| Ctrl+N | Go to class | rebindable (stored) |
| Ctrl+Alt+Shift+N | Go to symbol | rebindable (stored) |
| Ctrl+Shift+N | Go to file | rebindable (stored) |
| Ctrl+H | Type hierarchy | hard-coded |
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
| Esc | Close find, replace or find-in-files |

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
`debug` = Shift+F9, but no `consume_key` handles Shift+F9, so that binding has
no handler.

## Git

| Shortcut | Action | Rebindable |
|---|---|---|
| Ctrl+Alt+Shift+B | Annotate with blame | hard-coded |
| Ctrl+Alt+H | Local History |

## Windows / Tools

| Shortcut | Action | Rebindable |
|---|---|---|
| Ctrl+Alt+S | Settings | rebindable (stored) |
| Ctrl+Alt+T | Surround with | hard-coded |
| Ctrl+Alt+O | Optimize imports | rebindable (stored) |
| Ctrl+O | Generate overrides | hard-coded |
| Ctrl+I | Implement members | hard-coded |
| Ctrl+Shift+M | Markdown preview | hard-coded |
| Alt+Insert | New file | hard-coded |
| Alt+Delete | Safe delete | hard-coded |
| Ctrl+Alt+Shift+E | Emoji picker | hard-coded |
| Ctrl+Alt+Shift+L | Line filter | hard-coded |
| Ctrl+Alt+Shift+M | Export Markdown HTML | hard-coded |
| Ctrl+Alt+Shift+J | JSON path tool | hard-coded |
| Ctrl+Alt+Shift+K | Colour picker | hard-coded |
| Ctrl+Plus or Ctrl+Equals | Zoom in | hard-coded |
| Ctrl+Minus | Zoom out | hard-coded |
| Ctrl+Alt+0 | Reset zoom | hard-coded |
| Ctrl+Alt+P | Project intelligence | hard-coded |
| Ctrl+Alt+I | Change impact | hard-coded |
| Ctrl+Alt+Shift+X | Reveal active file in Explorer | hard-coded |
| Esc | Close open dialogs and popups |

## Conflicts

Ran `cargo test --locked --lib keymap` (hidden): `test result: ok. 25 passed;
0 failed`. That includes `default_keymap_has_unique_chords` and
`keymap_rebinding_reports_conflicts_and_resets`, so the default keymap has no
duplicate chords and `Keymap::conflicts` / `keymapprofile::conflicts` work.

Two semantic mismatches remain between the keymap table and the handler:
`debug` is stored as Shift+F9 with no handler, and `terminal` is stored as
Alt+F12 with no handler. All other keymap defaults are also consumed directly
by fixed chords in `src/gui.rs`.

## Rebind

Settings (Ctrl+Alt+S) -> Keymap: pick an action, type the new chord and apply
(`Studio::keymap_rebind`), or reset one action / the whole keymap. The
built-in defaults live in `DEFAULT_BINDINGS` in `src/keymap.rs`; profiles are
parsed by `src/keymapprofile.rs`.
