# Accessibility audit - IDE GUI

Date: 2026-12-17. Scope: the egui GUI in `src/gui.rs` as exercised by
`tests/gui.rs`. Audit only: no application or test code was changed.
Resolution below: 2026-12-18, all findings fixed in `src/gui.rs` and covered by
two egui_kittest tests (`audited_widgets_expose_accessible_names`,
`audited_form_inputs_expose_accessible_names`).

## Method

**Run**

```powershell
cargo test --locked --test gui
```

Executed hidden with redirected output. Result at the audit (44 tests); the
suite now has 58 tests and the last recorded gate run had 58 passed:

```text
test result: ok. 58 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

The suite drives the GUI through `egui_kittest` and queries the accesskit tree
by role (`MultilineTextInput`, `TextInput`, `Slider`, ...), so the passing run
proves those widgets expose an accesskit role and can be driven by it. Apart
from the two a11y regression tests below, it does not assert accessible names,
labels or contrast. It reported **zero** accessibility failures.

**Read**

- `tests/gui.rs` - accesskit usage is mostly role-based (`get_by_role`,
  `get_all_by_role`, `set_text_value_accesskit`, `set_value_accesskit`); the
  two a11y regression tests additionally assert names for the widgets listed in
  the Resolution table.
- `src/a11ylint.rs` - note that this lints *Android layout XML* that the IDE
  edits (`ContentDescription`, `TouchTargetSize`, `EditTextLabel`, `Contrast`
  rules with WCAG contrast math). It does not lint the IDE's own egui widgets.
- `src/gui.rs` - read-only, line by line around every finding below.

## Findings

All findings come from code reading. None is proven by the run: the run
reports no accessibility failures. "Fix" is the line to add after the widget is
created (`Role` = `egui::accesskit::Role`, `WidgetInfo` = `egui::WidgetInfo`).
Line numbers are omitted because `src/gui.rs` has moved since the audit; the
widget names are the stable identifiers.

| # | Widget | Why it is a problem | Fix (one line) |
|---|---|---|---|
| 1 | Close "x" buttons (Project, Structure, Build, close file, close find) | `small_button("x")` gives the accessible name "x"; the hover text ("Hide Project", "Close file", ...) is not exposed to screen readers. | `response.widget_info(\|\| WidgetInfo::labeled(Role::Button, true, "Hide Project"));` (use the hover text as the name) |
| 2 | Device previous/next buttons | `small_button("<")` / `(">")` are announced as "less than"/"greater than"; no `widget_info` overrides them. | `response.widget_info(\|\| WidgetInfo::labeled(Role::Button, true, "Previous device"));` |
| 3 | Single-line text inputs with only a painted label | Name, translation cell, Search, Kind, Old, New, Type, Method, Pairing port, Code (password), AVD name, attribute value: the nearby `ui.label(...)` is visual only; the input has no `hint_text`, no `widget_info` and no `labelled_by`, so its accessible name is empty. | `response.labelled_by(label.id);` (capture the label as `let label = ui.label("Name");`) |
| 4 | Breakpoint gutter toggle | A click-sensed region painted as a red dot has no role or name, and the breakpoint state is conveyed by colour alone. | `response.widget_info(\|\| WidgetInfo::labeled(Role::Button, has_breakpoint, if has_breakpoint { "Remove breakpoint" } else { "Add breakpoint" }));` |
| 5 | Colour swatch in the gutter | `RichText::new("  ").background_color(swatch)` exposes two spaces as its text; the colour is the only information. | `ui.label(RichText::new(color_name(swatch)).background_color(swatch));` (or add a `widget_info` naming the colour) |

## Resolution (2026-12-18)

Every finding is fixed in `src/gui.rs`. The two widget tests query the named
widgets by label, so a regression loses its accessible name and fails.

| # | Status | Test coverage |
|---|---|---|
| 1 | FIXED - `named_close_button` names each "x" after its action: Hide Project, Hide Structure, Hide Build panel, Close file, Close find | all five asserted |
| 2 | FIXED - Previous device / Next device | both asserted |
| 3 | FIXED for all 12 inputs via `labelled_by` (plus explicit `widget_info` where `labelled_by` alone did not stick) | Name, Search, Kind, Old, New, Type, Method and AVD name asserted; the translation cell was named in RS-117; the design-panel attribute value uses `labelled_by` but is not asserted. Pairing port and pairing code are named in code but NOT assertable: the harness still reports the port `TextInput` as unnamed (an inner node, not the response node), so the Wi-Fi dialog is not opened in the test. |
| 4 | FIXED - "Breakpoint on line N: set/not set" | asserted (toggled on line 1) |
| 5 | FIXED - swatch is announced as `Color #RRGGBB` | asserted (`Color #336699`) |

Extra unnamed widgets found while opening the audited dialogs were also fixed:
the SVG artwork editor, the AVD wizard's API/ABI/system-image/profile combos
and RAM/cores sliders, and the Change Signature index slider.

## Day 2 sweep (2026-12-21)

Scope: every interactive widget inside a dialog/window in `src/gui.rs` that
still had no accessible name. Widget counts are sourced from
`.coding-progress/proposals/A11Y-names.md`; the change is `A11Y-names.patch`
(196 gui.rs hunks, applied whole - 0 skipped).

| Gate | Command | Result |
|---|---|---|
| compile | `cargo check --locked` | ok |
| GUI suite | `cargo test --locked --test gui` | 69 passed, 0 failed |
| a11y tests | `cargo test --locked --test gui -- audited_widgets_expose_accessible_names audited_form_inputs_expose_accessible_names` | 2 passed, 0 failed |
| library suite | `cargo test --locked --lib` | 11055 passed, 0 failed |

Both a11y tests are integration tests in `tests/gui.rs`; the `--lib` variants
match no test (`running 0 tests`, 11055 filtered out). Re-checked 2026-12-21:
`--test gui` 69 passed; the a11y pair alone 2 passed (67 filtered out).

**226 widgets named across 98 dialog/window functions:**

| Kind | Count | Name source |
|---|---|---|
| TextEdit / Slider | 210 | `.labelled_by(caption.id)`; an unbound caption is captured as `let a11y_label_N = ui.label(...)` |
| ComboBox | 11 | `widget_info` with `Role::ComboBox` and the caption as name (7 further combos already had one; duplicates removed) |
| Icon-only Button | 4 | "Previous pending change", "Next pending change", "Move up", "Move down" |
| Checkbox (`without_text`) | 1 | `WidgetInfo::selected(Role::CheckBox, ..., "Stage line: {line}")` in Stage Lines |

**Remaining unnamed (deliberate):**

- Multiline output/listing panes with no caption at all (read-only dumps such as
  `git_view`'s commit message, `signing_config_text`,
  `dependency_scope_script`). Naming them needs a new visible caption - a UI
  change beyond a minimal name.
- Widgets whose caption sits in a conditional branch that may not render with
  them (13 sites rejected by the guard), and before/after pairs sharing one
  caption (`mic_before_text` / `mic_after_text`, ...).
- `ui.selectable_label(...)` rows: already named by their text.
- Buttons with dynamic but meaningful text (`ui.button(key)`,
  `ui.button(label)`, `format!(...)`): already named.

## Priority order

1. **Finding 3 - unnamed form inputs (12 sites).** A screen-reader user cannot
   tell what a field edits, including the password field. This blocks data
   entry, not just orientation.
2. **Findings 1-2 - terse button names (7 sites).** Navigation and closing
   panels are still reachable, but "x" and "<" are meaningless out of context.
3. **Findings 4-5 - colour-only gutter state (2 sites).** Breakpoints and
   swatches carry state only through colour; the clickable dot is also unnamed.

## Patterns that are already correct

Use these as the template rather than inventing a new one:

- Back/forward toolbar buttons: `widget_info` with "Back"/"Forward".
- Main code editor: `widget_info` names it from `buffer_name`.
- Run-configuration fields: `labelled_by(caption.id)`.
- Colour palette swatches: `widget_info` names each hex value.

## Remaining risk areas (code reading only)

- The two a11y regression tests cover only the widgets listed in the
  Resolution table; keyboard focus order, focus traps and contrast were not
  audited.
- Keyboard focus order and trap behaviour inside dialogs were not audited.
- Contrast of the custom colour palette (`PANEL`, `MUTED`, `ERROR`, ...) was
  not measured; only `a11ylint::contrast_ratio` exists, and it is applied to
  Android layout XML, not the IDE theme.
- Decorative painted art on the welcome screen has no text alternative, but it
  is decoration, so it is not counted as a finding.
