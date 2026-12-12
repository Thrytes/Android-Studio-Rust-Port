//! Navigation action animations: transition resources on `<action>` elements.
//!
//! A navigation graph attaches animations to an action:
//!
//! ```xml
//! <action android:id="@+id/go" app:enterAnim="@anim/slide_in"/>
//! ```
//!
//! This module reads those elements, edits individual slots, validates the
//! references and writes the element back out. The scan walks tags directly
//! instead of pulling in an XML dependency, and it stays tolerant of a
//! half-typed graph file.

/// Animation resources attached to one navigation action.
///
/// `action` is the `android:id` without its `@+id/` prefix. The four slots hold
/// the raw resource reference (`@anim/...` or `@transition/...`) or `None` when
/// the attribute is absent from the element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionAnim {
    pub action: String,
    pub enter: Option<String>,
    pub exit: Option<String>,
    pub pop_enter: Option<String>,
    pub pop_exit: Option<String>,
}

/// Collect every `<action>` element declared by `xml`, sorted by action id.
///
/// The id is returned without its `@+id/` prefix. Elements without an id are
/// skipped because nothing could ever address them again, and a partial
/// attribute set is kept as-is so an editor can round-trip a half-written file.
pub fn parse(xml: &str) -> Vec<ActionAnim> {
    let mut anims = Vec::new();
    let mut rest = xml;

    while let Some(start) = rest.find("<action") {
        let after = &rest[start + "<action".len()..];
        // `<actionBar>` shares the prefix; only whitespace, `/` or `>` can
        // follow the name of a real action element.
        let boundary = matches!(
            after.chars().next(),
            Some(ch) if ch.is_whitespace() || ch == '/' || ch == '>'
        );
        if !boundary {
            rest = after;
            continue;
        }
        let Some(end) = tag_end(after) else { break };
        let body = after[..end - 1].trim_end().trim_end_matches('/');

        let mut anim = ActionAnim {
            action: String::new(),
            enter: None,
            exit: None,
            pop_enter: None,
            pop_exit: None,
        };
        for (name, value) in attributes(body) {
            match name {
                "android:id" => {
                    anim.action = value.strip_prefix("@+id/").unwrap_or(value).to_string()
                }
                "app:enterAnim" => anim.enter = Some(value.to_string()),
                "app:exitAnim" => anim.exit = Some(value.to_string()),
                "app:popEnterAnim" => anim.pop_enter = Some(value.to_string()),
                "app:popExitAnim" => anim.pop_exit = Some(value.to_string()),
                _ => {}
            }
        }
        if !anim.action.is_empty() {
            anims.push(anim);
        }
        rest = &after[end..];
    }

    anims.sort_by(|a, b| a.action.cmp(&b.action));
    anims
}

/// Set (`value` non-empty) or clear (`value` empty) one animation slot.
///
/// `kind` is `enter`, `exit`, `popEnter` or `popExit`. An unknown kind leaves
/// the action unchanged instead of panicking, so a user-provided name is safe
/// to pass through.
pub fn set_anim(anim: &ActionAnim, kind: &str, value: &str) -> ActionAnim {
    let mut out = anim.clone();
    let slot = match kind {
        "enter" => &mut out.enter,
        "exit" => &mut out.exit,
        "popEnter" => &mut out.pop_enter,
        "popExit" => &mut out.pop_exit,
        _ => return out,
    };
    *slot = if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    };
    out
}

/// Render one indented `<action .../>` element.
///
/// Only attributes that are set are emitted, in the order the navigation
/// editor writes them, and the id gets its `@+id/` prefix back.
pub fn to_xml(anim: &ActionAnim) -> String {
    let mut attrs = vec![format!("android:id=\"@+id/{}\"", anim.action)];
    let slots = [
        ("app:enterAnim", &anim.enter),
        ("app:exitAnim", &anim.exit),
        ("app:popEnterAnim", &anim.pop_enter),
        ("app:popExitAnim", &anim.pop_exit),
    ];
    for (name, value) in slots {
        if let Some(value) = value {
            attrs.push(format!("{}=\"{}\"", name, value));
        }
    }
    format!("    <action {}/>", attrs.join(" "))
}

/// Every animation resource referenced by the action, deduplicated and sorted.
///
/// Two slots may point at the same resource (for example the same transition
/// used for enter and pop-enter); callers usually want each resource once.
pub fn transition_set(anim: &ActionAnim) -> Vec<String> {
    let mut out = Vec::new();
    for value in [&anim.enter, &anim.exit, &anim.pop_enter, &anim.pop_exit] {
        if let Some(value) = value {
            out.push(value.clone());
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Check that the action animates at least one transition.
///
/// Every set value must be an `@anim/` or `@transition/` reference; anything
/// else (a drawable, a raw color, a typo) would fail at build time, so it is
/// rejected here with the offending action named.
pub fn validate(anim: &ActionAnim) -> Result<(), String> {
    let mut any = false;
    for value in [&anim.enter, &anim.exit, &anim.pop_enter, &anim.pop_exit] {
        if let Some(value) = value {
            any = true;
            if !value.starts_with("@anim/") && !value.starts_with("@transition/") {
                return Err(format!(
                    "action '{}': '{}' is not an @anim/ or @transition/ resource",
                    anim.action, value
                ));
            }
        }
    }
    if any {
        Ok(())
    } else {
        Err(format!("action '{}': no animation set", anim.action))
    }
}

/// One-line overview, e.g. `2 action(s), 5 animation(s)`.
///
/// Animations are counted per action after deduplication, mirroring
/// [`transition_set`], so the number reflects distinct resources actually
/// referenced.
pub fn summary(anims: &[ActionAnim]) -> String {
    let animations: usize = anims.iter().map(|anim| transition_set(anim).len()).sum();
    format!("{} action(s), {} animation(s)", anims.len(), animations)
}

/// Index just past the `>` that closes the tag, ignoring `>` inside quotes.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (index, ch) in text.char_indices() {
        match quote {
            Some(open) => {
                if ch == open {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '>' => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

/// Split a tag body into `name="value"` pairs.
///
/// Attribute order and quote style do not matter, and an unquoted value is
/// tolerated because the editor may be showing a half-typed graph.
fn attributes(body: &str) -> Vec<(&str, &str)> {
    let mut attrs = Vec::new();
    let mut rest = body;
    while let Some(eq) = rest.find('=') {
        let name = rest[..eq]
            .trim_end()
            .rsplit(|ch: char| ch.is_whitespace())
            .next()
            .unwrap_or("");
        let after = rest[eq + 1..].trim_start();
        let Some(quote) = after.chars().next() else { break };
        if quote == '"' || quote == '\'' {
            let inner = &after[1..];
            if let Some(end) = inner.find(quote) {
                attrs.push((name, &inner[..end]));
                rest = &inner[end + 1..];
                continue;
            }
        }
        let end = after
            .find(|ch: char| ch.is_whitespace())
            .unwrap_or(after.len());
        attrs.push((name, &after[..end]));
        rest = &after[end..];
    }
    attrs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_one_action() {
        let xml = r#"<navigation>
            <action android:id="@+id/go" app:enterAnim="@anim/slide_in" app:exitAnim="@anim/slide_out" app:popEnterAnim="@anim/pop_in" app:popExitAnim="@anim/pop_out"/>
        </navigation>"#;
        let anims = parse(xml);
        assert_eq!(anims.len(), 1);
        let anim = &anims[0];
        assert_eq!(anim.action, "go");
        assert_eq!(anim.enter.as_deref(), Some("@anim/slide_in"));
        assert_eq!(anim.exit.as_deref(), Some("@anim/slide_out"));
        assert_eq!(anim.pop_enter.as_deref(), Some("@anim/pop_in"));
        assert_eq!(anim.pop_exit.as_deref(), Some("@anim/pop_out"));
    }

    #[test]
    fn parse_two_actions_sorted_by_id() {
        let xml = r#"<navigation>
            <action android:id="@+id/zed" app:enterAnim="@anim/z_in"/>
            <action android:id="@+id/alpha" app:enterAnim="@anim/a_in"/>
        </navigation>"#;
        let anims = parse(xml);
        let ids: Vec<&str> = anims.iter().map(|anim| anim.action.as_str()).collect();
        assert_eq!(ids, ["alpha", "zed"]);
    }

    #[test]
    fn parse_keeps_partial_attributes() {
        let xml = r#"<action android:id="@+id/only_exit" app:exitAnim="@anim/out"/>"#;
        let anims = parse(xml);
        assert_eq!(anims.len(), 1);
        assert_eq!(anims[0].enter, None);
        assert_eq!(anims[0].exit.as_deref(), Some("@anim/out"));
        assert_eq!(anims[0].pop_enter, None);
        assert_eq!(anims[0].pop_exit, None);
    }

    #[test]
    fn set_and_clear_animation() {
        let base = ActionAnim {
            action: "go".into(),
            enter: None,
            exit: None,
            pop_enter: None,
            pop_exit: None,
        };
        let set = set_anim(&base, "enter", "@anim/in");
        assert_eq!(set.enter.as_deref(), Some("@anim/in"));
        let cleared = set_anim(&set, "enter", "");
        assert_eq!(cleared.enter, None);
        // set_anim returns a copy; the input must stay untouched.
        assert_eq!(base.enter, None);
    }

    #[test]
    fn to_xml_writes_only_set_attributes() {
        let anim = ActionAnim {
            action: "go".into(),
            enter: Some("@anim/in".into()),
            exit: None,
            pop_enter: None,
            pop_exit: Some("@anim/pop_out".into()),
        };
        assert_eq!(
            to_xml(&anim),
            "    <action android:id=\"@+id/go\" app:enterAnim=\"@anim/in\" app:popExitAnim=\"@anim/pop_out\"/>"
        );
    }

    #[test]
    fn transition_set_is_deduped_and_sorted() {
        let anim = ActionAnim {
            action: "go".into(),
            enter: Some("@anim/b".into()),
            exit: Some("@anim/a".into()),
            pop_enter: Some("@anim/b".into()),
            pop_exit: None,
        };
        assert_eq!(transition_set(&anim), ["@anim/a", "@anim/b"]);
    }

    #[test]
    fn validate_accepts_anim_and_transition() {
        let anim = ActionAnim {
            action: "go".into(),
            enter: Some("@anim/in".into()),
            exit: None,
            pop_enter: Some("@transition/fade".into()),
            pop_exit: None,
        };
        assert_eq!(validate(&anim), Ok(()));
    }

    #[test]
    fn validate_rejects_no_animation() {
        let anim = ActionAnim {
            action: "go".into(),
            enter: None,
            exit: None,
            pop_enter: None,
            pop_exit: None,
        };
        assert!(validate(&anim).is_err());
    }

    #[test]
    fn validate_rejects_bad_prefix() {
        let anim = ActionAnim {
            action: "go".into(),
            enter: Some("@drawable/in".into()),
            exit: None,
            pop_enter: None,
            pop_exit: None,
        };
        assert!(validate(&anim).is_err());
    }

    #[test]
    fn summary_counts_actions_and_animations() {
        let anims = vec![
            ActionAnim {
                action: "a".into(),
                enter: Some("@anim/in".into()),
                exit: Some("@anim/out".into()),
                pop_enter: Some("@anim/pop".into()),
                pop_exit: None,
            },
            ActionAnim {
                action: "b".into(),
                enter: Some("@anim/in2".into()),
                exit: Some("@anim/out2".into()),
                pop_enter: None,
                pop_exit: None,
            },
        ];
        assert_eq!(summary(&anims), "2 action(s), 5 animation(s)");
    }

    #[test]
    fn parse_empty_xml_returns_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("<navigation/>").is_empty());
    }
}
