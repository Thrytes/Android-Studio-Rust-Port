//! Motion click triggers (RS-794).
//!
//! A MotionScene can advance a transition when a named view is clicked:
//! `<OnClick android:id="@id/button" app:clickAction="@id/transition1"/>`.
//! This module parses those bindings, renders the XML and the device command
//! that exercises one, and checks whether a click actually changed the
//! transition.
//!
//! Everything is std only and free of crate references, so this file can be
//! compiled and tested on its own as a crate root.

/// Read every `<OnClick>` binding, as `(view, transition)`, sorted.
///
/// Ids are reduced to their bare names (`@id/button` and `@+id/button` both
/// become `button`) so they can be compared with the values returned by
/// [`binding`]. A tag missing either id is skipped: one incomplete trigger
/// should not hide the rest of the scene.
pub fn parse(text: &str) -> Vec<(String, String)> {
    let mut bindings: Vec<(String, String)> = on_click_tags(text)
        .into_iter()
        .filter_map(parse_tag)
        .collect();
    // MotionScene order is authoring order; id order makes diffs stable.
    bindings.sort();
    bindings
}

/// One `<OnClick>` element as a `(view, transition)` pair.
fn parse_tag(tag: &str) -> Option<(String, String)> {
    let view = resource_id(attribute(tag, "id")?);
    let action = resource_id(attribute(tag, "clickAction")?);
    // An empty id cannot name a view or a transition.
    if view.is_empty() || action.is_empty() {
        return None;
    }
    Some((view, action))
}

/// Render the one-line `<OnClick>` binding for a view and transition.
///
/// Ids may be passed bare or with an `@id/` prefix; both produce the same
/// attribute text.
pub fn binding(view: &str, action: &str) -> String {
    format!(
        "<OnClick android:id=\"@+id/{}\" app:clickAction=\"@id/{}\"/>",
        resource_id(view),
        resource_id(action)
    )
}

/// Device command that clicks `view` through the motion runtime.
pub fn command(view: &str) -> String {
    format!("motion click {}", resource_id(view))
}

/// The transition bound to `view`, if the scene has a click trigger for it.
///
/// The view may be given bare or with an `@id/` prefix; the returned action is
/// the bare transition name.
pub fn action_for<'a>(bindings: &'a [(String, String)], view: &str) -> Option<&'a str> {
    let view = resource_id(view);
    bindings
        .iter()
        .find(|(bound, _)| *bound == view)
        .map(|(_, action)| action.as_str())
}

/// Check that a click on `view` advanced `before` to the bound transition.
///
/// Returns the reached transition. An unbound view, an unchanged transition
/// and a click that landed on a different transition are separate errors, so
/// the inspector can say which part of the trigger failed.
pub fn verify(
    bindings: &[(String, String)],
    view: &str,
    before: &str,
    after: &str,
) -> Result<String, String> {
    let bound = action_for(bindings, view).ok_or_else(|| format!("{view} has no click trigger"))?;
    if !advances(before, after) {
        return Err(format!("click on {view} did not change the transition"));
    }
    let reached = resource_id(after);
    if reached != bound {
        return Err(format!("click on {view} ran {reached}, not {bound}"));
    }
    Ok(bound.to_string())
}

/// Whether clicking moved the scene from one transition to another.
///
/// The comparison uses bare resource ids, so `@id/next` and `next` are the
/// same transition rather than a change.
pub fn advances(before: &str, after: &str) -> bool {
    resource_id(before) != resource_id(after)
}

/// One-line binding list such as `2 click trigger(s): button -> transition1`.
pub fn summary(bindings: &[(String, String)]) -> String {
    let entries: Vec<String> = bindings
        .iter()
        .map(|(view, action)| format!("{view} -> {action}"))
        .collect();
    let mut text = format!("{} click trigger(s):", bindings.len());
    if !entries.is_empty() {
        text.push(' ');
        text.push_str(&entries.join(", "));
    }
    text
}

/// Every `<OnClick ...>` start tag in the text.
///
/// Tags are found by name and sliced up to the matching `>`, so attributes may
/// span lines and a `>` inside a quoted value does not end the tag early.
fn on_click_tags(text: &str) -> Vec<&str> {
    const OPEN: &str = "<OnClick";
    let mut tags = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(OPEN) {
        let after = &rest[start..];
        let name_end = OPEN.len();
        let boundary = matches!(
            after[name_end..].chars().next(),
            Some(c) if c.is_whitespace() || c == '>' || c == '/'
        );
        if !boundary {
            // A longer element name such as `<OnClickListener>` is not ours.
            rest = &after[name_end..];
            continue;
        }
        let Some(end) = tag_end(after) else {
            break;
        };
        tags.push(&after[..end]);
        rest = &after[end..];
    }
    tags
}

/// Offset just after the closing `>`, ignoring `>` inside quoted values.
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (index, c) in tag.char_indices() {
        match quote {
            Some(open) => {
                if c == open {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                '>' => return Some(index + c.len_utf8()),
                _ => {}
            },
        }
    }
    None
}

/// Value of an attribute by local name, ignoring its namespace prefix.
///
/// `android:id` and `id` both match `id`, but a longer attribute such as
/// `transitionId` does not because the character before the name is not a
/// boundary.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = tag;
    loop {
        let index = rest.find(name)?;
        let before = &rest[..index];
        let after = &rest[index + name.len()..];
        let boundary =
            before.is_empty() || before.ends_with(|c: char| c.is_whitespace() || c == ':');
        let after = after.trim_start();
        if boundary && after.starts_with('=') {
            let value = after[1..].trim_start();
            let quote = value.chars().next()?;
            if quote == '"' || quote == '\'' {
                let body = &value[1..];
                if let Some(end) = body.find(quote) {
                    return Some(&body[..end]);
                }
            }
        }
        rest = after;
    }
}

/// `@+id/foo` / `@id/foo` -> `foo`; a bare name is kept.
fn resource_id(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix("@+id/")
        .or_else(|| trimmed.strip_prefix("@id/"))
        .unwrap_or(trimmed)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_two_bindings_sorted() {
        let text = concat!(
            "<OnClick android:id=\"@id/button\" app:clickAction=\"@id/transition1\"/>\n",
            "<OnClick android:id=\"@id/card\" app:clickAction=\"@id/transition2\"/>",
        );
        assert_eq!(
            parse(text),
            vec![
                ("button".to_string(), "transition1".to_string()),
                ("card".to_string(), "transition2".to_string()),
            ]
        );
    }

    #[test]
    fn parse_single_binding() {
        let text = "<OnClick android:id=\"@id/button\" app:clickAction=\"@id/transition1\"/>";
        assert_eq!(
            parse(text),
            vec![("button".to_string(), "transition1".to_string())]
        );
    }

    #[test]
    fn binding_is_one_line_xml() {
        assert_eq!(
            binding("button", "transition1"),
            "<OnClick android:id=\"@+id/button\" app:clickAction=\"@id/transition1\"/>"
        );
    }

    #[test]
    fn command_clicks_the_named_view() {
        assert_eq!(command("button"), "motion click button");
    }

    #[test]
    fn advances_when_transition_changes() {
        assert!(advances("transition1", "transition2"));
    }

    #[test]
    fn does_not_advance_for_the_same_transition() {
        assert!(!advances("transition1", "transition1"));
        assert!(!advances("@id/transition1", "transition1"));
    }

    #[test]
    fn verify_follows_the_bound_transition() {
        let bindings = vec![("button".to_string(), "transition1".to_string())];
        assert_eq!(action_for(&bindings, "@id/button"), Some("transition1"));
        assert_eq!(action_for(&bindings, "card"), None);
        assert_eq!(
            verify(&bindings, "button", "start", "transition1"),
            Ok("transition1".to_string())
        );
        assert_eq!(
            verify(&bindings, "missing", "start", "transition1").unwrap_err(),
            "missing has no click trigger"
        );
        assert_eq!(
            verify(&bindings, "button", "transition1", "transition1").unwrap_err(),
            "click on button did not change the transition"
        );
        assert_eq!(
            verify(&bindings, "button", "start", "transition2").unwrap_err(),
            "click on button ran transition2, not transition1"
        );
    }

    #[test]
    fn summary_lists_bindings() {
        let bindings = vec![
            ("button".to_string(), "transition1".to_string()),
            ("card".to_string(), "transition2".to_string()),
        ];
        assert_eq!(
            summary(&bindings),
            "2 click trigger(s): button -> transition1, card -> transition2"
        );
    }

    #[test]
    fn empty_text_has_no_bindings() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 click trigger(s):");
    }
}
