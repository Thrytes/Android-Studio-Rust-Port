# Action audit - palette, registry and shortcut handler

Date: 2026-12-17; refreshed 2026-12-20 at HEAD `7686f33`. Read-only audit; no
source file was edited. The shared checkout can carry uncommitted worker
edits, so the line numbers below are the HEAD ones.

## Method

Three sources were cross-checked:

1. **The registry type** - `src/actionregistry.rs` (`Registry`, `Action`,
   `shortcut_conflicts`, `by_shortcut`). No call site outside
   `src/actionregistry.rs` constructs `Registry`, so the palette does not use
   it.
2. **The effective registry** - `commandpalette::actions()`
   (`src/commandpalette.rs:35-103`), the action list the palette actually shows,
   with ids, titles, categories and default shortcuts.
3. **The handlers** - `run_palette_action` (`src/gui.rs:20379-20486`), the match
   arm per palette id, and the `consume_key` chords in `shortcuts()`
   (`src/gui.rs:323-1363`).

The cross-check parsed all three with PowerShell: registry ids/shortcuts from
`commandpalette.rs`, match-arm ids and their first `studio.<method>(` from
`gui.rs`, and every `consume_key(...)` chord mapped to the `studio` method it
guards. Shortcut rows were compared after normalizing modifiers and key names
(`COMMAND` = Ctrl on Windows).

Run as part of the audit (hidden windows). Counts below are the current source
counts; re-run both after the shared checkout compiles again:

```text
cargo test --locked --lib actionregistry  -> 13 tests in the module (9 at the audit)
cargo test --locked --lib repoaudit      -> 19 tests in the module (unchanged)
```

`repoaudit` has the helpers for this audit (`actions_without_handlers`,
`handlers_without_entry`, `duplicate_shortcuts`) but no runnable entry point
over the live tree, so their tests were run and the same checks were applied to
the real data by the script above. `repoaudit::duplicate_shortcuts` on the
registry bindings reproduces the Ctrl+O duplicate reported below.

## Counts

| Measure | Count |
|---|---|
| Actions in `commandpalette::actions()` | 65 |
| Handler arms in `run_palette_action` | 65 |
| Registered actions with no handler | 0 |
| Handlers not registered | 0 |
| Shortcut mismatches | 7 |
| Duplicate registered shortcuts | 1 (Ctrl+O) |
| Instantiations of `actionregistry::Registry` outside its own module | 0 |

## Registered actions with no handler in gui.rs

None - every one of the 65 registry ids has a match arm.

| id | registry shortcut | actual chord | handler line |
|---|---|---|---|
| - | - | - | - |

## Palette handlers that are not registered

None - every match arm id comes from `commandpalette::actions()`.

| id | registry shortcut | actual chord | handler line |
|---|---|---|---|
| - | - | - | - |

## Shortcut mismatches (registered chord vs consumed chord)

| id | registry shortcut | actual chord in gui.rs | handler line | fix |
|---|---|---|---|---|
| open-file | Ctrl+O | Ctrl+Shift+N (Ctrl+O runs `generate-overrides` at gui.rs:526) | 20381 | Change the registry row to `Ctrl+Shift+N`, or drop one of the two Ctrl+O bindings. |
| debug | Shift+F9 | none - `Shift+F9` is never consumed | 20398 | Add a `consume_key(SHIFT, F9)` arm calling `start_debug()`, or set the shortcut to `None`. |
| terminal | Alt+F12 | none - `Alt+F12` is never consumed | 20387 | Add an `Alt+F12` arm that shows the Terminal tab, or set the shortcut to `None`. |
| local-history | none | Ctrl+Alt+H (gui.rs:807) | 20410 | Set the registry shortcut to `Ctrl+Alt+H`. |
| markdown-preview | none | Ctrl+Shift+M (gui.rs:704) | 20411 | Set the registry shortcut to `Ctrl+Shift+M`. |
| apk-analyzer | none | Ctrl+Alt+A (gui.rs:538) | 20412 | Set the registry shortcut to `Ctrl+Alt+A`. |
| run | Shift+F10 | Shift+F10 (gui.rs:1011) and Ctrl+F9 (gui.rs:1016) | 20393 | Keep one chord: drop the Ctrl+F9 alias or document it. |

## Duplicate registered shortcuts

| chord | actions |
|---|---|
| Ctrl+O | open-file, generate-overrides |

`actionregistry::Registry::shortcut_conflicts` (or
`repoaudit::duplicate_shortcuts`) reports this pair. The handler resolves
Ctrl+O to `generate-overrides`; `open-file` actually opens from Ctrl+Shift+N.

## Structural finding

The registry type and the palette are parallel implementations:
`actionregistry::Action` (id, label, category, shortcut, enabled) is never
constructed outside its own module, while `commandpalette::Action` (id, title,
category, shortcut) feeds the palette. Fix: build one
`actionregistry::Registry` from `commandpalette::actions()` and let the
palette, keymap and handler all dispatch by the same id, so a mismatch like
Ctrl+O cannot drift between them.

## Verification

Every id in the tables above was grepped back: 8 unique ids appear, and all 8
are found both in `commandpalette::actions()` and as a match arm in
`run_palette_action` (0 unverified). The seven mismatch rows were re-checked
against the HEAD source (`open_goto_file` 418/20381,
`open_generate_overrides` 526/20432, `open_local_history` 807/20410,
`open_markdown_preview` 704/20411, `load_apk` 538/20417, `run_active`
1011/1016/20394) and the two unconsumed chords were confirmed absent from
`consume_key` calls (`Shift+F9`, `Alt+F12`). No `Registry` is constructed
outside `src/actionregistry.rs`.
