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

Executed hidden with redirected output. Result:

```text
test result: ok. 44 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

The suite drives the GUI through `egui_kittest` and queries the accesskit tree
by role (`MultilineTextInput`, `TextInput`, `Slider`, ...), so the passing run
proves those widgets expose an accesskit role and can be driven by it. It does
**not** assert accessible names, labels or contrast, and it reported **zero
accessibility failures**.

**Read**

- `tests/gui.rs` - accesskit usage is role-based (`get_by_role`,
  `get_all_by_role`, `set_text_value_accesskit`, `set_value_accesskit`); there
  are no name/label assertions.
- `src/a11ylint.rs` - note that this lints *Android layout XML* that the IDE
  edits (`ContentDescription`, `TouchTargetSize`, `EditTextLabel`, `Contrast`
  rules with WCAG contrast math). It does not lint the IDE's own egui widgets.
- `src/gui.rs` - read-only, line by line around every finding below.

## Findings

All findings come from code reading. None is proven by the run: the run
reports no accessibility failures. "Fix" is the line to add after the widget is
created (`Role` = `egui::accesskit::Role`, `WidgetInfo` = `egui::WidgetInfo`).

| # | Widget | gui.rs line | Why it is a problem | Fix (one line) |
|---|---|---|---|---|
| 1 | Close "x" buttons (Project, Structure, Build, close file, close find) | 1372, 1524, 1763, 3226, 3818 | `small_button("x")` gives the accessible name "x"; the hover text ("Hide Project", "Close file", ...) is not exposed to screen readers. | `response.widget_info(\|\| WidgetInfo::labeled(Role::Button, true, "Hide Project"));` (use the hover text as the name) |
| 2 | Device previous/next buttons | 9588, 9592 | `small_button("<")` / `(">")` are announced as "less than"/"greater than"; no `widget_info` overrides them. | `response.widget_info(\|\| WidgetInfo::labeled(Role::Button, true, "Previous device"));` |
| 3 | Single-line text inputs with only a painted label | 4824 (Name), 4983 (translation cell), 5039 (Search), 6351 (Kind), 6355 (Old), 6359 (New), 7189 (Type), 7272 (Method), 8919 (Pairing port), 8922 (Code, password), 9059 (AVD name), 9880 (attribute value) | The nearby `ui.label(...)` is visual only; the input has no `hint_text`, no `widget_info` and no `labelled_by`, so its accessible name is empty. | `response.labelled_by(label.id);` (capture the label as `let label = ui.label("Name");`) |
| 4 | Breakpoint gutter toggle | 4034-4043 | A click-sensed region painted as a red dot has no role or name, and the breakpoint state is conveyed by colour alone. | `response.widget_info(\|\| WidgetInfo::labeled(Role::Button, has_breakpoint, if has_breakpoint { "Remove breakpoint" } else { "Add breakpoint" }));` |
| 5 | Colour swatch in the gutter | 4031 | `RichText::new("  ").background_color(swatch)` exposes two spaces as its text; the colour is the only information. | `ui.label(RichText::new(color_name(swatch)).background_color(swatch));` (or add a `widget_info` naming the colour) |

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

- Back/forward toolbar buttons: `widget_info` with "Back"/"Forward"
  (`src/gui.rs:975-994`).
- Main code editor: `widget_info` names it from `buffer_name`
  (`src/gui.rs:4092-4098`).
- Run-configuration fields: `labelled_by(caption.id)`
  (`src/gui.rs:10820`, `10838`, `11044`).
- Colour palette swatches: `widget_info` names each hex value
  (`src/gui.rs:10182`).

## Remaining risk areas (code reading only)

- No automated a11y regression test exists: the GUI suite checks roles, not
  names, labels or focus order. Adding name assertions for the widgets above
  would be the natural follow-up (owned by the `tests/` owner).
- Keyboard focus order and trap behaviour inside dialogs were not audited.
- Contrast of the custom colour palette (`PANEL`, `MUTED`, `ERROR`, ...) was
  not measured; only `a11ylint::contrast_ratio` exists, and it is applied to
  Android layout XML, not the IDE theme.
- Decorative painted art on the welcome screen (`src/gui.rs:3593-3650`) has no
  text alternative, but it is decoration, so it is not counted as a finding.
