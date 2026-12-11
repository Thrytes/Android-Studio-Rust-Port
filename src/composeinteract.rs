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
//! evaluates expressions or recomposes a UI. Parsing is deliberately shallow -
//! it recognises a variable bound to `remember`/`rememberSaveable` whose body
//! is a `mutableStateOf(...)` call. Values that are not simple literals are
//! kept as trimmed source text. A remembered value with no variable name (a
//! bare `rememberSaveable { mutableStateOf(true) }`) is skipped because there
//! is no name to toggle, find or reset it by.

/// The call whose argument is the remembered initial value.
const MUTABLE_STATE: &str = "mutableStateOf";

/// One remembered value: the variable a composable reads and its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateSnapshot {
    pub name: String,
    pub value: String,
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

/// A fresh copy of the initial states, in their original order.
///
/// The copy matters: the result is handed back to the preview and mutated as
/// the user interacts, while `initial` stays the pristine reset baseline.
pub fn reset(initial: &[StateSnapshot]) -> Vec<StateSnapshot> {
    initial.to_vec()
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

/// One line describing the remembered states, in declaration order.
///
/// Source order (rather than sorted) matches the state panel and makes a
/// before/after reset easy to read.
pub fn summary(states: &[StateSnapshot]) -> String {
    if states.is_empty() {
        return "0 remembered states".to_string();
    }
    let names: Vec<&str> = states.iter().map(|state| state.name.as_str()).collect();
    format!("{} remembered states: {}", states.len(), names.join(", "))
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
                .map_or(true, |ch| !is_identifier_char(ch));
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
            .map_or(true, |ch| !is_identifier_char(ch))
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

        assert_eq!(summary(&states), "3 remembered states: count, text, enabled");
        assert_eq!(summary(&[]), "0 remembered states");
    }
}
