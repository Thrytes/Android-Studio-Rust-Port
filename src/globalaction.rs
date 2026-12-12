//! Global navigation actions.
//!
//! An action declared directly on a navigation graph is *global*: every
//! destination can use it. An action declared inside a destination (or a
//! nested graph) belongs to that owner and is only usable there. This module
//! models both, promotes a local action to global, lists what a destination can
//! reach, and writes an action back to XML. Ids stay bare internally and only
//! regain their `@id/` prefix on output, matching the rest of the nav tooling.

/// One navigation action.
///
/// `owner` is the id of the destination or nested graph that declares the
/// action; `None` means it sits on the graph itself, so it is global.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Action {
    pub id: String,
    pub destination: String,
    pub owner: Option<String>,
}

/// Strip the Android resource prefix so ids compare regardless of how they
/// were written in XML (`@+id/home`, `@id/home` or `home`).
fn bare_id(value: &str) -> &str {
    let value = value.trim();
    value
        .strip_prefix("@+id/")
        .or_else(|| value.strip_prefix("@id/"))
        .unwrap_or(value)
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// Read an id-valued attribute, accepting the namespaced name or just its
/// local name so hand-written XML without the `android:` prefix still parses.
fn id_attr(attrs: &[(String, String)], name: &str) -> String {
    let local = name.rsplit(':').next().unwrap_or(name);
    attr(attrs, name)
        .or_else(|| attr(attrs, local))
        .map(|value| bare_id(value).to_string())
        .unwrap_or_default()
}

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Open {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    Close {
        name: String,
    },
}

/// Find `needle` at or after `start` and return the offset just past it.
fn skip_past(bytes: &[u8], start: usize, needle: &[u8]) -> usize {
    let mut index = start;
    while index + needle.len() <= bytes.len() {
        if &bytes[index..index + needle.len()] == needle {
            return index + needle.len();
        }
        index += 1;
    }
    bytes.len()
}

/// Split XML into start/end tags. Text, comments, declarations and CDATA are
/// skipped; quoted attribute values may contain `>` without ending the tag.
fn tokenize(xml: &str) -> Vec<Token> {
    let bytes = xml.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        if xml[index..].starts_with("<!--") {
            index = skip_past(bytes, index + 4, b"-->");
            continue;
        }
        if xml[index..].starts_with("<![CDATA[") {
            index = skip_past(bytes, index + 9, b"]]>");
            continue;
        }
        if xml[index..].starts_with("<?") {
            index = skip_past(bytes, index + 2, b"?>");
            continue;
        }
        if xml[index..].starts_with("<!") {
            index = skip_past(bytes, index + 2, b">");
            continue;
        }
        if xml[index..].starts_with("</") {
            let mut cursor = index + 2;
            while cursor < bytes.len()
                && !bytes[cursor].is_ascii_whitespace()
                && bytes[cursor] != b'>'
            {
                cursor += 1;
            }
            let name = xml[index + 2..cursor].to_string();
            while cursor < bytes.len() && bytes[cursor] != b'>' {
                cursor += 1;
            }
            if cursor < bytes.len() {
                cursor += 1;
            }
            tokens.push(Token::Close { name });
            index = cursor;
            continue;
        }

        let mut cursor = index + 1;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let name_start = cursor;
        while cursor < bytes.len()
            && !bytes[cursor].is_ascii_whitespace()
            && !matches!(bytes[cursor], b'>' | b'/')
        {
            cursor += 1;
        }
        let name = xml[name_start..cursor].to_string();
        let mut attrs = Vec::new();
        let mut self_closing = false;
        loop {
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor >= bytes.len() {
                break;
            }
            if bytes[cursor] == b'>' {
                cursor += 1;
                break;
            }
            if bytes[cursor] == b'/' {
                self_closing = true;
                cursor += 1;
                if cursor < bytes.len() && bytes[cursor] == b'>' {
                    cursor += 1;
                }
                break;
            }

            let key_start = cursor;
            while cursor < bytes.len()
                && !bytes[cursor].is_ascii_whitespace()
                && !matches!(bytes[cursor], b'=' | b'>' | b'/')
            {
                cursor += 1;
            }
            let key = xml[key_start..cursor].to_string();
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            let mut value = String::new();
            if cursor < bytes.len() && bytes[cursor] == b'=' {
                cursor += 1;
                while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                if cursor < bytes.len() && matches!(bytes[cursor], b'"' | b'\'') {
                    let quote = bytes[cursor];
                    cursor += 1;
                    let value_start = cursor;
                    while cursor < bytes.len() && bytes[cursor] != quote {
                        cursor += 1;
                    }
                    value = xml[value_start..cursor].to_string();
                    if cursor < bytes.len() {
                        cursor += 1;
                    }
                } else {
                    let value_start = cursor;
                    while cursor < bytes.len()
                        && !bytes[cursor].is_ascii_whitespace()
                        && !matches!(bytes[cursor], b'>' | b'/')
                    {
                        cursor += 1;
                    }
                    value = xml[value_start..cursor].to_string();
                }
            }
            if !key.is_empty() {
                attrs.push((key, value));
            }
        }
        tokens.push(Token::Open {
            name,
            attrs,
            self_closing,
        });
        index = cursor;
    }
    tokens
}

/// Owner of an action declared inside the current element stack.
///
/// The outermost `<navigation>` is the graph itself, so its direct children are
/// global. Anything deeper contributes its id: a fragment, a nested graph, or
/// any custom destination element.
fn owner_of(stack: &[(String, String)]) -> Option<String> {
    for (index, (_, id)) in stack.iter().enumerate().rev() {
        if id.is_empty() {
            continue;
        }
        if index == 0 && stack[0].0 == "navigation" {
            return None;
        }
        return Some(id.clone());
    }
    None
}

/// Parse every `<action>` in a navigation document.
///
/// Actions without an id are skipped: they cannot be addressed, promoted or
/// reached. The result is sorted by id so the same graph always produces the
/// same order.
pub fn parse(xml: &str) -> Vec<Action> {
    let mut actions = Vec::new();
    let mut stack: Vec<(String, String)> = Vec::new();

    for token in tokenize(xml) {
        match token {
            Token::Open {
                name,
                attrs,
                self_closing,
            } => {
                if name == "action" {
                    let id = id_attr(&attrs, "android:id");
                    if !id.is_empty() {
                        actions.push(Action {
                            id,
                            destination: id_attr(&attrs, "app:destination"),
                            owner: owner_of(&stack),
                        });
                    }
                } else if !self_closing {
                    stack.push((name, id_attr(&attrs, "android:id")));
                }
            }
            Token::Close { name } => {
                // Malformed XML must not panic: only pop when a matching open
                // tag is actually on the stack.
                if let Some(index) = stack.iter().rposition(|(tag, _)| tag == &name) {
                    stack.truncate(index);
                }
            }
        }
    }

    actions.sort_by(|a, b| a.id.cmp(&b.id));
    actions
}

/// Actions declared on the graph, in their current order.
pub fn globals(actions: &[Action]) -> Vec<&Action> {
    actions
        .iter()
        .filter(|action| action.owner.is_none())
        .collect()
}

/// Promote `id` to a global action.
///
/// Every action with that id gets `owner = None`; the input is left untouched
/// and an unknown id simply returns an unchanged copy.
pub fn make_global(actions: &[Action], id: &str) -> Vec<Action> {
    let wanted = bare_id(id);
    actions
        .iter()
        .cloned()
        .map(|mut action| {
            if bare_id(&action.id) == wanted {
                action.owner = None;
            }
            action
        })
        .collect()
}

/// Actions usable from `from`: its local actions plus every global one.
///
/// `from` may be written with or without the `@id/` prefix. The result is
/// sorted by id so a menu built from it is stable.
pub fn reachable_from<'a>(actions: &'a [Action], from: &str) -> Vec<&'a Action> {
    let from = bare_id(from);
    let mut reachable: Vec<&Action> = actions
        .iter()
        .filter(|action| match action.owner.as_deref() {
            None => true,
            Some(owner) => bare_id(owner) == from,
        })
        .collect();
    reachable.sort_by(|a, b| a.id.cmp(&b.id));
    reachable
}

/// Render one action as a 4-space indented `<action .../>` line.
///
/// The owner is not an attribute: it is implied by where the element is
/// declared, so it is not emitted. The destination regains its `@id/`
/// reference form while the id keeps the `@+id/` definition form used in
/// navigation XML.
pub fn to_xml(action: &Action) -> String {
    let mut attrs = Vec::new();
    let id = bare_id(&action.id);
    if !id.is_empty() {
        attrs.push(format!("android:id=\"@+id/{}\"", id));
    }
    let destination = bare_id(&action.destination);
    if !destination.is_empty() {
        attrs.push(format!("app:destination=\"@id/{}\"", destination));
    }

    if attrs.is_empty() {
        "    <action/>".to_string()
    } else {
        format!("    <action {}/>", attrs.join(" "))
    }
}

/// One-line overview such as `3 action(s): 1 global, 2 local`.
pub fn summary(actions: &[Action]) -> String {
    let global = actions
        .iter()
        .filter(|action| action.owner.is_none())
        .count();
    let local = actions.len() - global;
    format!(
        "{} action(s): {} global, {} local",
        actions.len(),
        global,
        local
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAPH: &str = r#"<navigation xmlns:android="http://schemas.android.com/apk/res/android"
        xmlns:app="http://schemas.android.com/apk/res-auto" android:id="@+id/nav">
        <fragment android:id="@+id/home">
            <action android:id="@+id/go_detail" app:destination="@id/detail"/>
        </fragment>
        <fragment android:id="@+id/detail"/>
        <action android:id="@+id/open_settings" app:destination="@id/settings"/>
    </navigation>"#;

    #[test]
    fn parses_global_and_local_actions() {
        let actions = parse(GRAPH);
        let global = actions
            .iter()
            .find(|action| action.id == "open_settings")
            .expect("global action should parse");
        assert_eq!(global.owner, None);

        let local = actions
            .iter()
            .find(|action| action.id == "go_detail")
            .expect("local action should parse");
        assert_eq!(local.owner.as_deref(), Some("home"));
    }

    #[test]
    fn parses_two_destinations() {
        let actions = parse(GRAPH);
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0].id, "go_detail");
        assert_eq!(actions[0].destination, "detail");
        assert_eq!(actions[1].id, "open_settings");
        assert_eq!(actions[1].destination, "settings");
    }

    #[test]
    fn makes_an_action_global() {
        let actions = parse(GRAPH);
        let updated = make_global(&actions, "go_detail");
        let promoted = updated
            .iter()
            .find(|action| action.id == "go_detail")
            .expect("promoted action should remain");
        assert_eq!(promoted.owner, None);
        assert_eq!(updated.len(), actions.len());
        // The original slice is not mutated.
        assert_eq!(actions[0].owner.as_deref(), Some("home"));
    }

    #[test]
    fn making_a_missing_action_global_changes_nothing() {
        let actions = parse(GRAPH);
        assert_eq!(make_global(&actions, "missing"), actions);
    }

    #[test]
    fn reachable_actions_include_every_global() {
        let actions = parse(GRAPH);
        let from_home: Vec<&str> = reachable_from(&actions, "home")
            .iter()
            .map(|action| action.id.as_str())
            .collect();
        assert_eq!(from_home, vec!["go_detail", "open_settings"]);

        let from_detail: Vec<&str> = reachable_from(&actions, "@id/detail")
            .iter()
            .map(|action| action.id.as_str())
            .collect();
        assert_eq!(from_detail, vec!["open_settings"]);
    }

    #[test]
    fn writes_an_action_element() {
        let action = Action {
            id: "go".to_string(),
            destination: "detail".to_string(),
            owner: Some("home".to_string()),
        };
        assert_eq!(
            to_xml(&action),
            "    <action android:id=\"@+id/go\" app:destination=\"@id/detail\"/>"
        );

        // The owner is structural, so a round trip comes back global.
        let parsed = parse(&to_xml(&action));
        assert_eq!(
            parsed,
            vec![Action {
                id: "go".to_string(),
                destination: "detail".to_string(),
                owner: None,
            }]
        );
    }

    #[test]
    fn summarizes_global_and_local_counts() {
        let actions = parse(GRAPH);
        assert_eq!(summary(&actions), "2 action(s): 1 global, 1 local");
    }

    #[test]
    fn empty_input_yields_empty_results() {
        assert!(parse("").is_empty());
        assert!(globals(&[]).is_empty());
        assert!(reachable_from(&[], "home").is_empty());
        assert_eq!(summary(&[]), "0 action(s): 0 global, 0 local");
    }
}
