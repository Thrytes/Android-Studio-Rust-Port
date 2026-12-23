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

## Keyboard accessibility audit (Day 3, 2026-12-21)

Scope: all **197** `egui::Window` call sites in `src/gui.rs` (one per
dialog/window function), checked for Tab order, Escape dismissal, Enter as the
default action and focused-widget visibility. Proposal with the per-dialog list:
`.coding-progress/proposals/KBD-focus.md` and `KBD-focus.patch`.

| Aspect | Before | After | Remaining gap |
|---|---|---|---|
| Escape dismisses the dialog | 36 / 197 | **195 / 197** | `git_view` and `debugger_window` are session windows, not dialog flags |
| Initial focus requested | 12 / 197 | **16 / 197** | 181 dialogs still leave focus on the editor/opener |
| Enter default action | 16 / 197 | 16 / 197 | 181 dialogs rely on tabbing to a button |
| Focus trap / modal layer | none | none | Tab and Shift+Tab can leave a dialog |
| Focus outline | fill change only | 2 px accent stroke plus fill | - |

Findings and fixes:

- **Escape** was the clear mechanical gap: the central Escape block in
  `shortcuts` covered only 31 flags, while 69 windows already have a close
  button and most have Cancel/Close. The block now dismisses the remaining
  `studio.*_open` flags and the non-bool states (Merge Editor, Fetch Remotes,
  Ignore Rules, Revert Lines, Hex View, Unsaved changes, Close Other Tabs,
  File changed on disk). Escape still clears every open dialog flag at once,
  not only the topmost.
- **Initial focus**: `Filter Lines`, `JSON Path`, `Project Intelligence` and
  `Device Shell` now focus their primary field on the first visible frame via a
  new `dialog_first_frame` helper. Enter in the first two is now reachable.
- **Tab order**: `src/gui.rs` has no `.tab_index`, focus lock, modal layer or
  `Order` override; egui uses widget creation order, which matches reading
  order. No focus trap exists, so Tab can move to background widgets.
- **Focused-widget visibility**: egui styles focus as the `active` widget
  state. The dark theme now sets `visuals.widgets.active.bg_stroke` to a 2 px
  accent stroke, so focus is not conveyed by fill alone.

Verification in the isolated copy (2026-12-21): `cargo check --locked` ok;
`cargo test --locked --test gui` **73 passed**, 0 failed;
`cargo test --locked --lib` **11056 passed**, 0 failed. A temporary GUI test
confirmed Escape dismissal for nine previously uncovered dialogs, then was
removed. These totals are the copy snapshot's; the live tree has since gained
tests (the handed-in expectation was 69 / 11055).

## Gate 10 appdata a11y failure (2026-12-23)

Scope: `gui::appdata_button_opens_the_application_data_dialog` failed in gate 10
(full `cargo test --locked --no-fail-fast` at HEAD `f1d371f`): kittest reported
two `MultilineTextInput` widgets without an accessible name inside the
"Application Data" window (the Preferences before/after editors), but the test
passed when run alone.

**Root cause: a stale test binary built from a half-updated tree, not an order
dependency and not a `labelled_by` limitation.** The shared working tree was
being edited by another owner while the gate ran. At gate start `tests/gui.rs`
already contained the new dialog regression tests, including
`appdata_button_opens_the_application_data_dialog`, but `src/gui.rs` had not yet
received the `.labelled_by(...)` calls for the two multiline editors. That edit
landed during the gate run (`src/gui.rs` appeared as modified mid-run) and was
later committed as `08f14f2` ("...and the appdata a11y fix"). Cargo had already
compiled the GUI test binary, so the gate exercised post-fix tests against
pre-fix widget code. The failure listed exactly the two multiline widgets - the
only two appdata fields that lacked a name before `08f14f2`; every single-line
field already had one. After the fix the same test passes in the full suite.

**Why there is no order dependency and no column-scope problem:**

- Each test builds its own `egui_kittest::Harness` with a fresh egui `Context`
  (`tests/gui.rs`, `harness_for` / `harness` / `wide_harness`), so no egui
  memory or widget id state can leak between tests.
- `labelled_by` stores the target's `accesskit::NodeId`; NodeIds are unique
  across the whole tree, so a label inside a `ui.columns` child Ui is no
  different from a label in the same Ui. egui's `flatten_labelled_by`
  (`context.rs`) only rewrites chains, and accesskit_consumer resolves the
  relation by tree id lookup at query time (`NodeRef::write_label`).
- Empirically: the appdata test passed in 10/10 isolated reruns and the full
  GUI suite passed in 4 consecutive runs.

**Fix:** none beyond the already-committed `labelled_by(a11y_label_148/149.id)`
in `appdata_dialog`. `src/gui.rs` was not touched by this pass; its SHA-256 was
checked before and after (`EB7FED02...F07205`, unchanged).

| Gate | Command | Result |
|---|---|---|
| GUI suite (repro) | `cargo test --locked --test gui` | 110 passed, 0 failed |
| Failing test isolated | `cargo test --locked --test gui appdata_button_opens_the_application_data_dialog` | 1 passed, 10/10 runs |
| GUI suite (repeat) | `cargo test --locked --test gui` x3 | 110 passed, 0 failed each |
| library suite | `cargo test --locked --lib` | 11061 passed, 0 failed |

Lesson for gates: a gate run in the shared tree certifies the exact working-tree
snapshot cargo compiled, not HEAD. Gate 10's single failure was already fixed
by the time the run finished.
