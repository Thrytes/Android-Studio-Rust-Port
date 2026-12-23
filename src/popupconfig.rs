//! Configure pop-up behavior for navigation actions.
//!
//! A navigation action can pop the back stack back to an earlier destination
//! before it navigates. `PopUpTo` records that destination and whether the
//! destination itself is popped too (inclusive). This module reads, edits,
//! validates and previews the setting in navigation XML.

/// Destination popped to, plus whether that destination is removed as well.
#[derive(Debug, Clone, PartialEq)]
pub struct PopUpTo {
    pub target: String,
    pub inclusive: bool,
}

/// Reads every `<action>` that declares `app:popUpTo`, sorted by action id.
///
/// Actions without a pop-up target are ordinary navigations and are skipped.
pub fn parse(xml: &str) -> Vec<(String, PopUpTo)> {
    let mut entries = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<action") {
        let after_name = &rest[start + "<action".len()..];
        // Reject lookalike tags such as `<actionBar>`; a real action tag ends
        // its name at whitespace, `>` or `/>`.
        if !after_name.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/') {
            rest = after_name;
            continue;
        }
        let Some(end) = after_name.find('>') else {
            break;
        };
        let tag = &rest[start..start + "<action".len() + end + 1];
        rest = &after_name[end + 1..];

        let (Some(id), Some(target)) =
            (attribute(tag, "android:id"), attribute(tag, "app:popUpTo"))
        else {
            continue;
        };
        // The attribute is optional and defaults to keeping the target.
        let inclusive = attribute(tag, "app:popUpToInclusive")
            .map(|value| value.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        entries.push((
            strip_id(&id),
            PopUpTo {
                target: strip_id(&target),
                inclusive,
            },
        ));
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    entries
}

/// Rewrites the pop-up attributes of `action_id`, adding them when absent.
///
/// Returns `None` when no action with that id exists so callers can report a
/// stale selection instead of silently editing nothing.
pub fn apply(xml: &str, action_id: &str, pop: &PopUpTo) -> Option<String> {
    let wanted = strip_id(action_id);
    let mut updated = String::with_capacity(xml.len() + 64);
    let mut found = false;
    // Split inclusively so every untouched line keeps its original ending.
    for line in xml.split_inclusive('\n') {
        if !found && line.contains("<action") {
            if let Some(id) = attribute(line, "android:id") {
                if strip_id(&id) == wanted {
                    updated.push_str(&with_popup_attributes(line, pop));
                    found = true;
                    continue;
                }
            }
        }
        updated.push_str(line);
    }
    if found {
        Some(updated)
    } else {
        None
    }
}

/// Back stack left after popping to `pop.target`.
///
/// Popping stops at the target: exclusive keeps it, inclusive removes it. A
/// target that is not on the stack means nothing is popped.
pub fn back_stack_after(stack: &[String], pop: &PopUpTo) -> Vec<String> {
    let Some(position) = stack.iter().rposition(|entry| entry == &pop.target) else {
        return stack.to_vec();
    };
    // rposition matches the pop direction: the nearest copy from the top wins.
    let keep = if pop.inclusive {
        position
    } else {
        position + 1
    };
    stack[..keep].to_vec()
}

/// Checks that the pop-up target names a destination.
pub fn validate(pop: &PopUpTo) -> Result<(), String> {
    if pop.target.trim().is_empty() {
        Err("popUpTo target must not be empty".to_string())
    } else {
        Ok(())
    }
}

/// One-line label for the pop-up setting, e.g. `popUpTo home (inclusive)`.
pub fn summary(pop: &PopUpTo) -> String {
    if pop.inclusive {
        format!("popUpTo {} (inclusive)", pop.target)
    } else {
        format!("popUpTo {}", pop.target)
    }
}

/// XML attributes for the pop-up setting, ready to place inside `<action>`.
pub fn to_xml(pop: &PopUpTo) -> String {
    format!(
        "app:popUpTo=\"@id/{}\" app:popUpToInclusive=\"{}\"",
        pop.target, pop.inclusive
    )
}

/// Value of a double-quoted XML attribute, if present.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{}=\"", name);
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Drops the `@id/` or `@+id/` reference prefix, leaving the bare id.
fn strip_id(value: &str) -> String {
    value
        .strip_prefix("@+id/")
        .or_else(|| value.strip_prefix("@id/"))
        .unwrap_or(value)
        .to_string()
}

/// Returns `line` with both pop-up attributes set to `pop`'s values.
fn with_popup_attributes(line: &str, pop: &PopUpTo) -> String {
    let line = set_attribute(line, "app:popUpTo", &format!("@id/{}", pop.target));
    set_attribute(
        &line,
        "app:popUpToInclusive",
        if pop.inclusive { "true" } else { "false" },
    )
}

/// Replaces an attribute value, or inserts the attribute before the tag close.
fn set_attribute(tag: &str, name: &str, value: &str) -> String {
    let needle = format!("{}=\"", name);
    if let Some(start) = tag.find(&needle) {
        let value_start = start + needle.len();
        if let Some(end) = tag[value_start..].find('"') {
            let mut out = String::with_capacity(tag.len() + value.len());
            out.push_str(&tag[..value_start]);
            out.push_str(value);
            out.push_str(&tag[value_start + end..]);
            return out;
        }
    }
    // Insert inside the element, just before its closing `/>` or `>`.
    let close = tag
        .find("/>")
        .or_else(|| tag.find('>'))
        .unwrap_or(tag.len());
    let mut out = String::with_capacity(tag.len() + name.len() + value.len() + 4);
    out.push_str(tag[..close].trim_end());
    out.push(' ');
    out.push_str(&format!("{}=\"{}\"", name, value));
    out.push_str(&tag[close..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAV: &str = "<navigation>\n    <action android:id=\"@+id/go\" app:popUpTo=\"@id/home\" app:popUpToInclusive=\"true\"/>\n</navigation>";

    fn stack(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    fn pop(target: &str, inclusive: bool) -> PopUpTo {
        PopUpTo {
            target: target.to_string(),
            inclusive,
        }
    }

    #[test]
    fn parse_one_action() {
        let parsed = parse(NAV);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].0, "go");
        assert_eq!(parsed[0].1.target, "home");
        assert!(parsed[0].1.inclusive);
    }

    #[test]
    fn parse_two_sorted_by_action() {
        let xml = "<navigation>\n    <action android:id=\"@+id/zeta\" app:popUpTo=\"@id/root\"/>\n    <action android:id=\"@+id/alpha\" app:popUpTo=\"@id/home\" app:popUpToInclusive=\"false\"/>\n</navigation>";
        let parsed = parse(xml);
        let ids: Vec<&str> = parsed.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, vec!["alpha", "zeta"]);
        assert_eq!(parsed[0].1.target, "home");
        assert!(!parsed[0].1.inclusive);
    }

    #[test]
    fn parse_skips_action_without_pop_up_to() {
        let xml = "<navigation>\n    <action android:id=\"@+id/plain\" app:destination=\"@id/next\"/>\n    <action android:id=\"@+id/go\" app:popUpTo=\"@id/home\"/>\n</navigation>";
        let parsed = parse(xml);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].0, "go");
    }

    #[test]
    fn apply_sets_attributes() {
        let updated = apply(NAV, "go", &pop("details", false)).unwrap();
        assert!(updated.contains("app:popUpTo=\"@id/details\""));
        assert!(updated.contains("app:popUpToInclusive=\"false\""));
        assert!(!updated.contains("@id/home"));
        // Everything outside the action line stays untouched.
        assert!(updated.contains("<navigation>"));
    }

    #[test]
    fn apply_adds_attributes_when_absent() {
        let xml = "<navigation>\n    <action android:id=\"@+id/go\"/>\n</navigation>";
        let updated = apply(xml, "go", &pop("home", true)).unwrap();
        assert!(updated.contains(
            "<action android:id=\"@+id/go\" app:popUpTo=\"@id/home\" app:popUpToInclusive=\"true\"/>"
        ));
    }

    #[test]
    fn apply_missing_action_is_none() {
        assert_eq!(apply(NAV, "missing", &pop("home", false)), None);
    }

    #[test]
    fn back_stack_exclusive_keeps_target() {
        let pop = pop("details", false);
        assert_eq!(
            back_stack_after(&stack(&["home", "details", "player"]), &pop),
            stack(&["home", "details"])
        );
    }

    #[test]
    fn back_stack_inclusive_removes_target() {
        let pop = pop("details", true);
        assert_eq!(
            back_stack_after(&stack(&["home", "details", "player"]), &pop),
            stack(&["home"])
        );
    }

    #[test]
    fn back_stack_absent_target_unchanged() {
        let original = stack(&["home", "details"]);
        assert_eq!(
            back_stack_after(&original, &pop("settings", true)),
            original
        );
    }

    #[test]
    fn validate_empty_target_is_err() {
        assert!(validate(&pop("", false)).is_err());
        assert!(validate(&pop("home", true)).is_ok());
    }

    #[test]
    fn summary_both_forms() {
        assert_eq!(summary(&pop("home", false)), "popUpTo home");
        assert_eq!(summary(&pop("home", true)), "popUpTo home (inclusive)");
    }

    #[test]
    fn to_xml_attributes() {
        assert_eq!(
            to_xml(&pop("home", true)),
            "app:popUpTo=\"@id/home\" app:popUpToInclusive=\"true\""
        );
    }

    #[test]
    fn empty_xml() {
        assert!(parse("").is_empty());
        assert_eq!(apply("", "go", &pop("home", false)), None);
    }
}
