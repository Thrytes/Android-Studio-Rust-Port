//! Interactive Compose preview state: remember what a composable remembers and
//! put it back (catalog item RS-142).
//!
//! The interactive preview lets a developer click through a stateful
//! composable and then reset it to the values it started with. This module is
//! only the foundation: it reads `remember`/`rememberSaveable` declarations out
//! of Kotlin source text, snapshots their initial values, and offers the small
//! operations a preview renderer will call.
//!
//! No renderer exists here and none is implied: nothing compiles Kotlin,
//! evaluates expressions or draws a UI. Parsing is deliberately shallow - it
//! recognises a variable bound to `remember`/`rememberSaveable` whose body is a
//! `mutableStateOf(...)` call. Values that are not simple literals are kept as
//! trimmed source text. A remembered value with no variable name (a bare
//! `rememberSaveable { mutableStateOf(true) }`) is skipped because there is no
//! name to toggle, find or reset it by.
//!
//! [`Composition`] carries those states through interactions: [`apply`]
//! delivers one gesture to a named state, [`recompose`] re-reads the source
//! while keeping values the user changed, and [`reset_composition`] restores a
//! baseline. It is still a state model, not the Compose runtime: nothing here
//! runs a composable, measures it or schedules frames.

/// The call whose argument is the remembered initial value.
const MUTABLE_STATE: &str = "mutableStateOf";

/// One remembered value: the variable a composable reads and its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateSnapshot {
    pub name: String,
    pub value: String,
}

/// A running composition: the remembered states as they currently are, plus
/// how many recompositions have been delivered to it.
///
/// Interactions mutate the values in `states`; every delivered interaction
/// bumps `recompositions` so a preview can show that the composition actually
/// ran again instead of merely storing a new value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Composition {
    pub states: Vec<StateSnapshot>,
    pub recompositions: u32,
}

/// Every remembered state declared in `text`, in source order.
///
/// Recognised shapes are `var name by remember { mutableStateOf(lit) }` and
/// `val name = rememberSaveable { mutableStateOf(lit) }`; `remember` may carry
/// key arguments and the declaration may span lines. The value is the initial
/// literal with string quotes removed. Duplicate names keep the first
/// declaration because the preview can only address one state per name.
pub fn remembered_states(text: &str) -> Vec<StateSnapshot> {
    let mut states: Vec<StateSnapshot> = Vec::new();
    let mut from = 0;

    while let Some(offset) = text[from..].find(MUTABLE_STATE) {
        let start = from + offset;
        let after_name = start + MUTABLE_STATE.len();

        // The call must eventually open: an explicit type argument such as
        // `mutableStateOf<Int>(0)` is simply skipped over to reach `(`.
        let Some(open) = text[after_name..].find('(') else {
            break;
        };
        let args_start = after_name + open + 1;

        let Some((raw, consumed)) = scan_arguments(&text[args_start..]) else {
            // Unbalanced call: resume after it instead of giving up on the
            // rest of the file.
            from = args_start;
            continue;
        };

        if let Some(name) = binding_name(&text[..start]) {
            // First declaration wins: a later one is usually shadowing or a
            // recomposition, not a second state with the same address.
            if !states.iter().any(|state| state.name == name) {
                states.push(StateSnapshot {
                    name,
                    value: literal_value(&raw),
                });
            }
        }
        from = args_start + consumed;
    }

    states
}

/// The state after one interaction: booleans flip, integers count up, and
/// anything else is left alone because this module does not know what the
/// composable intends for it.
pub fn toggle(snapshot: &StateSnapshot) -> StateSnapshot {
    let value = match snapshot.value.as_str() {
        "true" => "false".to_string(),
        "false" => "true".to_string(),
        other => match other.parse::<i128>() {
            Ok(number) => match number.checked_add(1) {
                Some(next) => next.to_string(),
                // Cannot grow past i128::MAX; keep the value instead of
                // wrapping to a negative number the preview never showed.
                None => other.to_string(),
            },
            Err(_) => other.to_string(),
        },
    };
    StateSnapshot {
        name: snapshot.name.clone(),
        value,
    }
}

/// Deliver one interaction to the state called `name`.
///
/// `action` is `"toggle"` (booleans flip, integers count up) or `"increment"`
/// (integers count up). An unknown name or action changes nothing: no state was
/// read, so no recomposition is counted. A delivered interaction returns a new
/// composition with one more recomposition, leaving the input untouched.
pub fn apply(composition: &Composition, name: &str, action: &str) -> Composition {
    let mut next = composition.clone();
    let Some(state) = next.states.iter_mut().find(|state| state.name == name) else {
        return next;
    };

    let delivered = match action {
        "toggle" => {
            let updated = toggle(state);
            *state = updated;
            true
        }
        "increment" => {
            let updated = increment(state);
            *state = updated;
            true
        }
        _ => false,
    };

    if delivered {
        next.recompositions = next.recompositions.saturating_add(1);
    }
    next
}

/// Deliver a value-setting interaction (typing, a slider move) to `name`.
///
/// Unlike [`apply`], the value is written as given, so any state type can be
/// driven, not only booleans and integers. A recomposition is counted only
/// when the value actually changes: Compose invalidates on an equal write no
/// more than it does here, and an unknown name delivers nothing.
pub fn set_value(composition: &Composition, name: &str, value: &str) -> Composition {
    let mut next = composition.clone();
    let Some(state) = next.states.iter_mut().find(|state| state.name == name) else {
        return next;
    };
    if state.value == value {
        return next;
    }
    state.value = value.to_string();
    next.recompositions = next.recompositions.saturating_add(1);
    next
}

/// One interaction delivered to a running composition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gesture {
    /// A click: booleans flip, integers count up.
    Click(String),
    /// Typing or a slider move: the state takes the given value.
    Set { name: String, value: String },
}

/// Deliver `gesture` to `composition`.
///
/// The general form of [`apply`] and [`set_value`]: a click is `"toggle"` and
/// a set writes the value. Returns the next composition without mutating the
/// input.
pub fn dispatch(composition: &Composition, gesture: &Gesture) -> Composition {
    match gesture {
        Gesture::Click(name) => apply(composition, name, "toggle"),
        Gesture::Set { name, value } => set_value(composition, name, value),
    }
}

/// Re-read the remembered states from `text`, as after an edit.
///
/// The source text is authoritative for which states exist and in what order:
/// a declaration that disappeared is dropped and a new one starts at its
/// initial value. A state that already exists keeps its current value, because
/// the user may have changed it and the preview must not discard that on every
/// keystroke. One recomposition is counted for the re-read.
pub fn recompose(composition: &Composition, text: &str) -> Composition {
    let states = remembered_states(text)
        .into_iter()
        .map(|fresh| {
            composition
                .states
                .iter()
                .find(|current| current.name == fresh.name)
                .cloned()
                .unwrap_or(fresh)
        })
        .collect();

    Composition {
        states,
        recompositions: composition.recompositions.saturating_add(1),
    }
}

/// Restore a composition to `initial`, the baseline captured before the user
/// interacted.
///
/// The existing recomposition count is kept and one more is counted for the
/// reset, so the preview can tell a reset apart from a fresh composition.
///
/// This is a separate name because [`reset`] already restores a bare state
/// list, and Rust has no function overloading. [`Composition::reset`] offers
/// the same operation with the composition as the receiver.
pub fn reset_composition(composition: &Composition, initial: &[StateSnapshot]) -> Composition {
    Composition {
        states: initial.to_vec(),
        recompositions: composition.recompositions.saturating_add(1),
    }
}

impl Composition {
    /// Restore this composition to `initial`; see [`reset_composition`].
    pub fn reset(&self, initial: &[StateSnapshot]) -> Composition {
        reset_composition(self, initial)
    }

    /// One line describing this composition; see [`summary`].
    pub fn summary(&self) -> String {
        summary(self)
    }
}

/// A fresh copy of the initial states, in their original order.
///
/// The copy matters: the result is handed back to the preview and mutated as
/// the user interacts, while `initial` stays the pristine reset baseline.
pub fn reset(initial: &[StateSnapshot]) -> Vec<StateSnapshot> {
    initial.to_vec()
}

/// Increment an integer state, leaving booleans and text alone.
fn increment(snapshot: &StateSnapshot) -> StateSnapshot {
    let value = match snapshot.value.parse::<i128>() {
        Ok(number) => match number.checked_add(1) {
            Some(next) => next.to_string(),
            None => snapshot.value.clone(),
        },
        Err(_) => snapshot.value.clone(),
    };
    StateSnapshot {
        name: snapshot.name.clone(),
        value,
    }
}

/// Human-readable value changes between two snapshots, one line per name.
///
/// Only names present in both snapshots are compared: a state that appeared
/// or disappeared is not a value change, and the preview resets wholesale when
/// the remembered set changes. Lines are sorted by name so the panel order is
/// stable regardless of declaration order.
pub fn diff(before: &[StateSnapshot], after: &[StateSnapshot]) -> Vec<String> {
    let mut changes: Vec<(String, String)> = Vec::new();

    for old in before {
        let Some(new) = after.iter().find(|state| state.name == old.name) else {
            continue;
        };
        if old.value != new.value {
            changes.push((
                old.name.clone(),
                format!("{}: {} -> {}", old.name, old.value, new.value),
            ));
        }
    }

    changes.sort_by(|left, right| left.0.cmp(&right.0));
    changes.into_iter().map(|(_, line)| line).collect()
}

/// The state called `name`, if the composable remembers one.
pub fn find<'a>(states: &'a [StateSnapshot], name: &str) -> Option<&'a StateSnapshot> {
    states.iter().find(|state| state.name == name)
}

/// Inputs accepted by [`summary`].
///
/// Rust has no function overloading and this module already exposed
/// `summary(&[StateSnapshot])`, so the composition form shares the name
/// through this trait.
pub trait SummarySource {
    /// Render the one-line summary.
    fn render_summary(&self) -> String;
}

impl SummarySource for [StateSnapshot] {
    fn render_summary(&self) -> String {
        if self.is_empty() {
            return "0 remembered states".to_string();
        }
        let names: Vec<&str> = self.iter().map(|state| state.name.as_str()).collect();
        format!("{} remembered states: {}", self.len(), names.join(", "))
    }
}

impl SummarySource for Vec<StateSnapshot> {
    fn render_summary(&self) -> String {
        self.as_slice().render_summary()
    }
}

impl<const N: usize> SummarySource for [StateSnapshot; N] {
    fn render_summary(&self) -> String {
        self.as_slice().render_summary()
    }
}

impl SummarySource for Composition {
    fn render_summary(&self) -> String {
        format!(
            "{} state(s), {} recomposition(s)",
            self.states.len(),
            self.recompositions
        )
    }
}

/// One line describing the remembered states or a running composition.
///
/// `summary(&states)` keeps declaration order, matching the state panel;
/// `summary(&composition)` reports the live state count and recompositions,
/// as in `3 state(s), 2 recomposition(s)`.
pub fn summary<T: SummarySource + ?Sized>(input: &T) -> String {
    input.render_summary()
}

/// Consume a call's arguments starting just after its `(`, returning the raw
/// argument text and the bytes consumed through the closing `)`.
///
/// Parentheses nest and quoted literals are skipped, so
/// `mutableStateOf(listOf(1, 2))` yields `listOf(1, 2)` instead of stopping at
/// the inner `)`.
fn scan_arguments(text: &str) -> Option<(String, usize)> {
    let mut depth = 1usize;
    let mut chars = text.char_indices();

    while let Some((index, ch)) = chars.next() {
        match ch {
            '"' | '\'' => skip_quoted(&mut chars, ch)?,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((text[..index].to_string(), index + 1));
                }
            }
            _ => {}
        }
    }
    None
}

/// Advance past a quoted literal whose opening quote was just consumed.
fn skip_quoted(chars: &mut std::str::CharIndices<'_>, quote: char) -> Option<()> {
    while let Some((_, ch)) = chars.next() {
        match ch {
            // The escaped character may be the closing quote, so consume it.
            '\\' => {
                chars.next();
            }
            ch if ch == quote => return Some(()),
            _ => {}
        }
    }
    None
}

/// The variable a `remember`/`rememberSaveable` call is bound to, if any.
///
/// Read backwards from the call: `{`, the remember keyword (optionally with
/// key arguments), then `by` or `=`, then the name. Requiring the whole chain
/// keeps unrelated statements above the call from being mistaken for its
/// binding.
fn binding_name(prefix: &str) -> Option<String> {
    let rest = prefix.trim_end().strip_suffix('{')?.trim_end();
    let rest = strip_remember(rest)?.trim_end();
    let rest = strip_binding_operator(rest)?;

    // A declared type (`val text: MutableState<String> =`) sits between the
    // name and the operator; only the identifier before the last `:` matters.
    let rest = match rest.rfind(':') {
        Some(colon) => &rest[..colon],
        None => rest,
    };

    trailing_identifier(rest).map(str::to_string)
}

/// Remove a trailing `remember` or `rememberSaveable`, with or without keys.
fn strip_remember(text: &str) -> Option<&str> {
    let text = text.trim_end();
    if let Some(before) = strip_remember_keyword(text) {
        return Some(before);
    }
    // `remember(key) { ... }`: the keys are an ordinary argument list.
    strip_call_arguments(text).and_then(|before| strip_remember_keyword(before.trim_end()))
}

/// Remove just the keyword, rejecting identifiers that merely end in it.
fn strip_remember_keyword(text: &str) -> Option<&str> {
    for keyword in ["rememberSaveable", "remember"] {
        if let Some(before) = text.strip_suffix(keyword) {
            let boundary = before
                .chars()
                .last()
                .is_none_or(|ch| !is_identifier_char(ch));
            if boundary {
                return Some(before);
            }
        }
    }
    None
}

/// Remove a trailing `(...)` argument list, returning the text before it.
fn strip_call_arguments(text: &str) -> Option<&str> {
    if !text.ends_with(')') {
        return None;
    }
    let mut depth = 0usize;
    for (index, ch) in text.char_indices().rev() {
        match ch {
            ')' => depth += 1,
            '(' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[..index]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Remove the `by` or `=` that binds a declaration to the remember call.
fn strip_binding_operator(text: &str) -> Option<&str> {
    let text = text.trim_end();
    if let Some(before) = text.strip_suffix("by") {
        // `hobby` also ends in "by"; only a standalone `by` is an operator.
        if before
            .chars()
            .last()
            .is_none_or(|ch| !is_identifier_char(ch))
        {
            return Some(before);
        }
    }
    text.strip_suffix('=')
}

/// The identifier at the end of `text`, if it ends with one.
fn trailing_identifier(text: &str) -> Option<&str> {
    let trimmed = text.trim_end();
    let start = trimmed
        .char_indices()
        .rev()
        .find(|(_, ch)| !is_identifier_char(*ch))
        .map_or(0, |(index, ch)| index + ch.len_utf8());
    let name = &trimmed[start..];
    // Kotlin identifiers cannot start with a digit, so `42` is not a name.
    match name.chars().next() {
        Some(first) if first.is_alphabetic() || first == '_' => Some(name),
        _ => None,
    }
}

/// Whether `ch` can appear in a Kotlin identifier.
fn is_identifier_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// A `mutableStateOf` argument reduced to the initial value it shows.
///
/// Quoted literals lose their quotes; everything else stays trimmed source
/// text, so `0`, `true` and `listOf(1, 2)` remain readable.
fn literal_value(raw: &str) -> String {
    let trimmed = raw.trim();
    let mut chars = trimmed.chars();
    match (chars.next(), chars.next_back()) {
        (Some(first @ ('"' | '\'')), Some(last)) if first == last && trimmed.len() >= 2 => {
            unescape(&trimmed[1..trimmed.len() - 1], first)
        }
        _ => trimmed.to_string(),
    }
}

/// Resolve the escapes that would otherwise hide a literal's closing quote.
///
/// Other escapes (`\n`, `\t`, ...) are left as written: they are display text
/// in the preview, not control characters the state model needs to interpret.
fn unescape(body: &str, quote: char) -> String {
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some(escaped) if escaped == quote || escaped == '\\' => out.push(escaped),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(name: &str, value: &str) -> StateSnapshot {
        StateSnapshot {
            name: name.to_string(),
            value: value.to_string(),
        }
    }

    #[test]
    fn parses_int_string_and_bool_literals() {
        let states = remembered_states(
            r#"
            var count by remember { mutableStateOf(0) }
            val text = remember { mutableStateOf("hi") }
            val enabled = rememberSaveable { mutableStateOf(true) }
            "#,
        );

        assert_eq!(
            states,
            vec![
                snapshot("count", "0"),
                snapshot("text", "hi"),
                snapshot("enabled", "true"),
            ]
        );
    }

    #[test]
    fn parses_remember_saveable_with_by() {
        let states = remembered_states("val enabled by rememberSaveable { mutableStateOf(false) }");
        assert_eq!(states, vec![snapshot("enabled", "false")]);
    }

    #[test]
    fn keeps_first_duplicate_name() {
        let states = remembered_states(
            "var count by remember { mutableStateOf(0) }\nvar count by remember { mutableStateOf(9) }",
        );
        assert_eq!(states, vec![snapshot("count", "0")]);
    }

    #[test]
    fn toggles_booleans_and_integers() {
        assert_eq!(
            toggle(&snapshot("enabled", "true")),
            snapshot("enabled", "false")
        );
        assert_eq!(
            toggle(&snapshot("enabled", "false")),
            snapshot("enabled", "true")
        );
        assert_eq!(toggle(&snapshot("count", "0")), snapshot("count", "1"));
        assert_eq!(toggle(&snapshot("count", "-2")), snapshot("count", "-1"));
    }

    #[test]
    fn toggle_leaves_unknown_values_unchanged() {
        let text = snapshot("text", "hi");
        assert_eq!(toggle(&text), text);
        assert_eq!(toggle(&snapshot("ratio", "1.5")), snapshot("ratio", "1.5"));
    }

    #[test]
    fn reset_returns_an_independent_copy() {
        let initial = vec![snapshot("count", "0"), snapshot("text", "hi")];
        let mut restored = reset(&initial);

        assert_eq!(restored, initial);
        restored[0].value.push('!');
        assert_eq!(initial[0].value, "0", "reset must not alias the baseline");
    }

    #[test]
    fn diff_reports_changed_names_in_name_order() {
        let before = vec![snapshot("text", "hi"), snapshot("count", "0")];
        let after = vec![snapshot("text", "bye"), snapshot("count", "1")];

        assert_eq!(
            diff(&before, &after),
            vec!["count: 0 -> 1", "text: hi -> bye"]
        );
    }

    #[test]
    fn diff_is_empty_when_nothing_changed() {
        let states = vec![snapshot("count", "0"), snapshot("text", "hi")];
        assert!(diff(&states, &reset(&states)).is_empty());
    }

    #[test]
    fn finds_state_by_name() {
        let states = vec![snapshot("count", "0"), snapshot("text", "hi")];

        assert_eq!(
            find(&states, "text").map(|state| state.value.as_str()),
            Some("hi")
        );
        assert!(find(&states, "missing").is_none());
    }

    #[test]
    fn summary_preserves_declaration_order() {
        let states = vec![
            snapshot("count", "0"),
            snapshot("text", "hi"),
            snapshot("enabled", "true"),
        ];

        assert_eq!(
            summary(&states),
            "3 remembered states: count, text, enabled"
        );
        assert_eq!(summary(&[]), "0 remembered states");
    }

    fn composition(states: Vec<StateSnapshot>, recompositions: u32) -> Composition {
        Composition {
            states,
            recompositions,
        }
    }

    #[test]
    fn apply_toggles_named_state_and_counts_recomposition() {
        let running = composition(vec![snapshot("enabled", "true"), snapshot("count", "0")], 0);

        let toggled = apply(&running, "enabled", "toggle");
        assert_eq!(
            toggled.states,
            vec![snapshot("enabled", "false"), snapshot("count", "0")]
        );
        assert_eq!(toggled.recompositions, 1);

        let counted = apply(&toggled, "count", "toggle");
        assert_eq!(counted.states[1], snapshot("count", "1"));
        assert_eq!(counted.recompositions, 2);

        assert_eq!(running.recompositions, 0, "apply must not mutate its input");
    }

    #[test]
    fn apply_increments_integer_state() {
        let running = composition(vec![snapshot("count", "41"), snapshot("text", "hi")], 7);

        let next = apply(&running, "count", "increment");
        assert_eq!(next.states[0], snapshot("count", "42"));
        assert_eq!(next.states[1], snapshot("text", "hi"));
        assert_eq!(next.recompositions, 8);

        let text = apply(&next, "text", "increment");
        assert_eq!(text.states[1], snapshot("text", "hi"));
        assert_eq!(text.recompositions, 9, "a delivered action recomposes");
    }

    #[test]
    fn apply_ignores_missing_state_and_unknown_action() {
        let running = composition(vec![snapshot("count", "0")], 3);

        let missing = apply(&running, "missing", "toggle");
        assert_eq!(missing, running, "no state was read, so no recomposition");

        let unknown = apply(&running, "count", "explode");
        assert_eq!(unknown, running, "unknown actions change nothing");
    }

    #[test]
    fn recompose_keeps_modified_values_and_adopts_new_states() {
        let running = composition(vec![snapshot("count", "4"), snapshot("text", "typed")], 2);
        let text = r#"
            var count by remember { mutableStateOf(0) }
            val enabled = rememberSaveable { mutableStateOf(true) }
            val text = remember { mutableStateOf("initial") }
        "#;

        let next = recompose(&running, text);
        assert_eq!(
            next.states,
            vec![
                snapshot("count", "4"),
                snapshot("enabled", "true"),
                snapshot("text", "typed"),
            ]
        );
        assert_eq!(next.recompositions, 3);
        assert_eq!(
            running.recompositions, 2,
            "recompose must not mutate its input"
        );
    }

    #[test]
    fn recompose_drops_states_no_longer_declared() {
        let running = composition(vec![snapshot("gone", "9"), snapshot("kept", "2")], 0);

        let next = recompose(&running, "val kept = remember { mutableStateOf(0) }");
        assert_eq!(next.states, vec![snapshot("kept", "2")]);
        assert_eq!(next.recompositions, 1);
    }

    #[test]
    fn reset_composition_restores_baseline_and_counts() {
        let running = composition(vec![snapshot("count", "9")], 3);
        let initial = vec![snapshot("count", "0"), snapshot("text", "hi")];

        let restored = reset_composition(&running, &initial);
        assert_eq!(restored.states, initial);
        assert_eq!(restored.recompositions, 4);
        assert_eq!(running.states, vec![snapshot("count", "9")]);

        let via_method = running.reset(&[snapshot("count", "0")]);
        assert_eq!(via_method.states, vec![snapshot("count", "0")]);
        assert_eq!(via_method.recompositions, 4);
    }

    #[test]
    fn composition_summary_reports_state_and_recomposition_counts() {
        let running = composition(
            vec![
                snapshot("count", "1"),
                snapshot("text", "hi"),
                snapshot("enabled", "false"),
            ],
            2,
        );

        assert_eq!(summary(&running), "3 state(s), 2 recomposition(s)");
        assert_eq!(running.summary(), "3 state(s), 2 recomposition(s)");
        assert_eq!(
            summary(&composition(Vec::new(), 0)),
            "0 state(s), 0 recomposition(s)"
        );
    }

    #[test]
    fn set_value_drives_any_state_type_once_per_change() {
        let running = composition(vec![snapshot("label", "hi"), snapshot("count", "0")], 1);

        let typed = set_value(&running, "label", "typed");
        assert_eq!(typed.states[0], snapshot("label", "typed"));
        assert_eq!(typed.recompositions, 2);

        // Writing the same value again is not an invalidation.
        let same = set_value(&typed, "label", "typed");
        assert_eq!(same, typed);

        let counted = set_value(&running, "count", "7");
        assert_eq!(counted.states[1], snapshot("count", "7"));
        assert_eq!(counted.recompositions, 2);

        // Unknown names deliver nothing.
        assert_eq!(set_value(&running, "missing", "x"), running);
    }

    #[test]
    fn gestures_run_then_reset_restores_the_preview() {
        let text = r#"
            var enabled by remember { mutableStateOf(true) }
            var count by remember { mutableStateOf(0) }
            val label = remember { mutableStateOf("hi") }
        "#;
        let initial = remembered_states(text);
        let mut running = composition(reset(&initial), 0);

        running = dispatch(&running, &Gesture::Click("enabled".to_string()));
        running = dispatch(
            &running,
            &Gesture::Set {
                name: "label".to_string(),
                value: "typed".to_string(),
            },
        );
        running = dispatch(&running, &Gesture::Click("count".to_string()));
        assert_eq!(
            running.states,
            vec![
                snapshot("enabled", "false"),
                snapshot("count", "1"),
                snapshot("label", "typed"),
            ]
        );
        assert_eq!(running.recompositions, 3);

        let restored = reset_composition(&running, &initial);
        assert_eq!(restored.states, initial);
        assert_eq!(restored.recompositions, 4);
        // The baseline stayed pristine, so a second reset is stable.
        assert_eq!(reset_composition(&restored, &initial).states, initial);
    }
}
