//! Nested Jetpack Navigation graphs.
//!
//! A navigation graph is a tree of destinations, actions and child graphs. The
//! same graph can be edited as a model and written back to XML, so ids are kept
//! without their `@id/` prefix internally and only get the prefix on output.
//! Parsing is deliberately small: it understands the navigation elements this
//! editor creates and ignores everything else (arguments, deep links, ...).

/// One screen in a graph. `kind` is the XML tag: `fragment`, `activity` or
/// `dialog`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Destination {
    pub id: String,
    pub kind: String,
}

/// A navigation edge. `from` is the id of the graph that owns the action.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Action {
    pub from: String,
    pub to: String,
    pub id: String,
}

/// A navigation graph, including its nested graphs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NavGraph {
    pub id: String,
    pub start: String,
    pub destinations: Vec<Destination>,
    pub actions: Vec<Action>,
    pub children: Vec<NavGraph>,
}

/// Strip the Android resource prefix so ids compare regardless of how they were
/// written in XML (`@+id/home`, `@id/home` or `home`).
fn bare_id(value: &str) -> &str {
    let value = value.trim();
    value
        .strip_prefix("@+id/")
        .or_else(|| value.strip_prefix("@id/"))
        .unwrap_or(value)
}

/// Turn a bare id back into the reference form used by navigation XML.
fn id_ref(value: &str) -> String {
    format!("@id/{}", bare_id(value))
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

fn id_attr(attrs: &[(String, String)], name: &str) -> String {
    attr(attrs, name)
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

/// Parse a navigation graph. An empty document (or one without a navigation
/// element) yields an empty graph.
pub fn parse(xml: &str) -> NavGraph {
    let tokens = tokenize(xml);
    let mut index = 0;
    while index < tokens.len() {
        if matches!(&tokens[index], Token::Open { name, .. } if name == "navigation") {
            return parse_graph(&tokens, index).0;
        }
        index += 1;
    }
    NavGraph::default()
}

/// Parse the graph whose start tag is at `start`, returning it and the index
/// after its matching end tag.
fn parse_graph(tokens: &[Token], start: usize) -> (NavGraph, usize) {
    let Token::Open {
        attrs,
        self_closing,
        ..
    } = &tokens[start]
    else {
        return (NavGraph::default(), start + 1);
    };
    let mut graph = NavGraph {
        id: id_attr(attrs, "android:id"),
        start: id_attr(attrs, "app:startDestination"),
        ..NavGraph::default()
    };
    if *self_closing {
        return (graph, start + 1);
    }

    let mut index = start + 1;
    while index < tokens.len() {
        match &tokens[index] {
            Token::Close { name } if name == "navigation" => return (graph, index + 1),
            Token::Open { name, attrs, .. } => match name.as_str() {
                "navigation" => {
                    let (child, next) = parse_graph(tokens, index);
                    graph.children.push(child);
                    index = next;
                    continue;
                }
                "fragment" | "activity" | "dialog" => {
                    graph.destinations.push(Destination {
                        id: id_attr(attrs, "android:id"),
                        kind: name.clone(),
                    });
                }
                "action" => {
                    graph.actions.push(Action {
                        from: graph.id.clone(),
                        to: id_attr(attrs, "app:destination"),
                        id: id_attr(attrs, "android:id"),
                    });
                }
                _ => {}
            },
            Token::Close { .. } => {}
        }
        index += 1;
    }
    (graph, index)
}

fn indent(depth: usize, out: &mut String) {
    for _ in 0..depth {
        out.push_str("    ");
    }
}

fn write_id(out: &mut String, id: &str) {
    if !bare_id(id).is_empty() {
        out.push_str(" android:id=\"");
        out.push_str(&id_ref(id));
        out.push('"');
    }
}

fn write_destination(destination: &Destination, depth: usize, out: &mut String) {
    indent(depth, out);
    out.push('<');
    out.push_str(&destination.kind);
    write_id(out, &destination.id);
    out.push_str(" />\n");
}

fn write_action(action: &Action, depth: usize, out: &mut String) {
    indent(depth, out);
    out.push_str("<action");
    write_id(out, &action.id);
    if !bare_id(&action.to).is_empty() {
        out.push_str(" app:destination=\"");
        out.push_str(&id_ref(&action.to));
        out.push('"');
    }
    out.push_str(" />\n");
}

fn write_graph(graph: &NavGraph, depth: usize, out: &mut String) {
    indent(depth, out);
    out.push_str("<navigation");
    write_id(out, &graph.id);
    if !bare_id(&graph.start).is_empty() {
        out.push_str(" app:startDestination=\"");
        out.push_str(&id_ref(&graph.start));
        out.push('"');
    }
    out.push_str(">\n");

    for destination in &graph.destinations {
        write_destination(destination, depth + 1, out);
    }
    for action in &graph.actions {
        write_action(action, depth + 1, out);
    }
    for child in &graph.children {
        write_graph(child, depth + 1, out);
    }

    indent(depth, out);
    out.push_str("</navigation>\n");
}

/// Write a graph as 4-space indented navigation XML.
pub fn to_xml(graph: &NavGraph) -> String {
    let mut out = String::new();
    write_graph(graph, 0, &mut out);
    out
}

/// Find a destination anywhere below `graph`. The id may include `@id/` or
/// `@+id/`.
pub fn find_destination<'a>(graph: &'a NavGraph, id: &str) -> Option<&'a Destination> {
    let wanted = bare_id(id);
    if let Some(destination) = graph
        .destinations
        .iter()
        .find(|destination| bare_id(&destination.id) == wanted)
    {
        return Some(destination);
    }
    graph
        .children
        .iter()
        .find_map(|child| find_destination(child, id))
}

/// Does this graph contain a destination or nested graph with `id`?
fn contains_id(graph: &NavGraph, id: &str) -> bool {
    let wanted = bare_id(id);
    if wanted.is_empty() {
        return false;
    }
    if find_destination(graph, id).is_some() {
        return true;
    }
    graph
        .children
        .iter()
        .any(|child| bare_id(&child.id) == wanted || contains_id(child, id))
}

/// Resolve the entry point of a graph. A start destination that names a nested
/// graph is followed into that graph, returning the destination and the graph
/// that owns it.
pub fn entry(graph: &NavGraph) -> Option<(&Destination, &NavGraph)> {
    let start = bare_id(&graph.start);
    if start.is_empty() {
        return None;
    }
    if let Some(child) = graph
        .children
        .iter()
        .find(|child| bare_id(&child.id) == start)
    {
        return entry(child);
    }
    graph
        .destinations
        .iter()
        .find(|destination| bare_id(&destination.id) == start)
        .map(|destination| (destination, graph))
}

fn validate_graph(graph: &NavGraph, root: &NavGraph) -> Result<(), String> {
    // A graph needs a start destination, and it must be reachable inside this
    // graph (a nested graph id also counts as a destination).
    let start = bare_id(&graph.start);
    if start.is_empty() || !contains_id(graph, start) {
        return Err(format!(
            "start destination '{}' not found in graph '{}'",
            graph.start, graph.id
        ));
    }

    // Actions may point outside their own graph, so resolve them from the root.
    for action in &graph.actions {
        let to = bare_id(&action.to);
        if to.is_empty() || !contains_id(root, to) {
            return Err(format!(
                "action '{}' destination '{}' not found",
                action.id, action.to
            ));
        }
    }

    for child in &graph.children {
        validate_graph(child, root)?;
    }
    Ok(())
}

/// Check that every graph has a start destination and every action has a
/// target. Nested graphs are validated recursively.
pub fn validate(graph: &NavGraph) -> Result<(), String> {
    validate_graph(graph, graph)
}

fn find_graph<'a>(graph: &'a NavGraph, id: &str) -> Option<&'a NavGraph> {
    let wanted = bare_id(id);
    for child in &graph.children {
        if bare_id(&child.id) == wanted {
            return Some(child);
        }
        if let Some(found) = find_graph(child, id) {
            return Some(found);
        }
    }
    None
}

/// Path of child indexes to a nested graph, used to re-borrow it mutably.
fn find_graph_path(graph: &NavGraph, id: &str) -> Option<Vec<usize>> {
    let wanted = bare_id(id);
    for (index, child) in graph.children.iter().enumerate() {
        if bare_id(&child.id) == wanted {
            return Some(vec![index]);
        }
        if let Some(mut rest) = find_graph_path(child, id) {
            rest.insert(0, index);
            return Some(rest);
        }
    }
    None
}

fn graph_at_mut<'a>(graph: &'a mut NavGraph, path: &[usize]) -> &'a mut NavGraph {
    match path.split_first() {
        Some((&index, rest)) => graph_at_mut(&mut graph.children[index], rest),
        None => graph,
    }
}

/// Move a destination from `parent` into the nested graph named by `child_id`.
///
/// The destination keeps its id. If the target graph has no entry destination
/// yet, the moved destination becomes its start. If the parent's start was the
/// moved destination, the parent now starts at the child graph so the tree stays
/// valid.
pub fn move_into(parent: &NavGraph, child_id: &str, destination: &str) -> Result<NavGraph, String> {
    let wanted = bare_id(destination);
    if bare_id(child_id).is_empty() {
        return Err("nested graph id is empty".to_string());
    }
    if wanted.is_empty() {
        return Err("destination id is empty".to_string());
    }

    let path = find_graph_path(parent, child_id)
        .ok_or_else(|| format!("nested graph '{}' not found", child_id))?;
    let index = parent
        .destinations
        .iter()
        .position(|candidate| bare_id(&candidate.id) == wanted)
        .ok_or_else(|| {
            format!(
                "destination '{}' not found in graph '{}'",
                destination, parent.id
            )
        })?;

    let child_bare = bare_id(
        &find_graph(parent, child_id)
            .expect("path came from this graph")
            .id,
    )
    .to_string();
    let mut moved = parent.clone();
    let destination = moved.destinations.remove(index);
    let destination_id = destination.id.clone();
    {
        let child = graph_at_mut(&mut moved, &path);
        if bare_id(&child.start).is_empty() {
            child.start = destination_id.clone();
        }
        if let Some(existing) = child
            .destinations
            .iter_mut()
            .find(|candidate| bare_id(&candidate.id) == bare_id(&destination_id))
        {
            *existing = destination;
        } else {
            child.destinations.push(destination);
        }
    }
    if bare_id(&moved.start) == wanted {
        moved.start = child_bare;
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLAT: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<navigation xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:app="http://schemas.android.com/apk/res-auto"
    android:id="@+id/nav"
    app:startDestination="@id/home">
    <fragment android:id="@+id/home" android:name="HomeFragment" />
    <activity android:id="@+id/settings" />
    <dialog android:id="@+id/help" />
</navigation>"#;

    const NESTED: &str = r#"<navigation android:id="@+id/nav" app:startDestination="@id/account">
    <navigation android:id="@+id/account" app:startDestination="@id/profile">
        <fragment android:id="@+id/profile" />
        <navigation android:id="@+id/security" app:startDestination="@id/password">
            <dialog android:id="@+id/password" />
        </navigation>
    </navigation>
    <fragment android:id="@+id/home" />
</navigation>"#;

    const WITH_ACTIONS: &str = r#"<navigation android:id="@+id/nav" app:startDestination="@id/home">
    <fragment android:id="@+id/home" />
    <action android:id="@+id/go" app:destination="@id/detail" />
    <navigation android:id="@+id/settings" app:startDestination="@id/settingsHome">
        <fragment android:id="@+id/settingsHome" />
        <action android:id="@+id/back" app:destination="@id/home" />
    </navigation>
    <fragment android:id="@+id/detail" />
</navigation>"#;

    #[test]
    fn parses_flat_graph() {
        let graph = parse(FLAT);
        assert_eq!(graph.id, "nav");
        assert_eq!(graph.start, "home");
        assert!(graph.children.is_empty());
        assert!(graph.actions.is_empty());
        assert_eq!(
            graph.destinations,
            vec![
                Destination {
                    id: "home".to_string(),
                    kind: "fragment".to_string(),
                },
                Destination {
                    id: "settings".to_string(),
                    kind: "activity".to_string(),
                },
                Destination {
                    id: "help".to_string(),
                    kind: "dialog".to_string(),
                },
            ]
        );
    }

    #[test]
    fn parses_nested_graphs() {
        let graph = parse(NESTED);
        assert_eq!(graph.children.len(), 1);
        let account = &graph.children[0];
        assert_eq!(account.id, "account");
        assert_eq!(account.start, "profile");
        assert_eq!(account.children.len(), 1);
        assert_eq!(account.children[0].id, "security");
        assert_eq!(account.children[0].start, "password");
        assert_eq!(account.children[0].destinations[0].kind, "dialog");
    }

    #[test]
    fn actions_attach_to_enclosing_graph() {
        let graph = parse(WITH_ACTIONS);
        assert_eq!(graph.actions.len(), 1);
        assert_eq!(
            graph.actions[0],
            Action {
                from: "nav".to_string(),
                to: "detail".to_string(),
                id: "go".to_string(),
            }
        );
        let settings = &graph.children[0];
        assert_eq!(settings.actions.len(), 1);
        assert_eq!(settings.actions[0].from, "settings");
        assert_eq!(settings.actions[0].to, "home");
        assert_eq!(settings.actions[0].id, "back");
    }

    #[test]
    fn to_xml_round_trips_and_uses_four_spaces() {
        let graph = parse(WITH_ACTIONS);
        let xml = to_xml(&graph);
        assert_eq!(parse(&xml), graph);
        assert!(xml.contains("\n    <fragment android:id=\"@id/home\" />"));
        assert!(xml.contains("\n    <navigation android:id=\"@id/settings\""));
        assert!(xml.contains("\n        <fragment android:id=\"@id/settingsHome\" />"));
        assert!(!xml.contains("@+id/"));
    }

    #[test]
    fn finds_destination_with_and_without_prefix() {
        let graph = parse(NESTED);
        assert_eq!(find_destination(&graph, "password").unwrap().id, "password");
        assert_eq!(
            find_destination(&graph, "@id/password").unwrap().id,
            "password"
        );
        assert_eq!(
            find_destination(&graph, "@+id/password").unwrap().id,
            "password"
        );
        assert!(find_destination(&graph, "missing").is_none());
    }

    #[test]
    fn entry_follows_nested_start() {
        let graph = parse(NESTED);
        let (destination, owner) = entry(&graph).unwrap();
        assert_eq!(destination.id, "profile");
        assert_eq!(owner.id, "account");
    }

    #[test]
    fn validates_ok() {
        let graph = parse(WITH_ACTIONS);
        assert_eq!(validate(&graph), Ok(()));
    }

    #[test]
    fn validates_missing_start() {
        let mut graph = parse(FLAT);
        graph.start = "missing".to_string();
        assert!(validate(&graph).is_err());

        graph.start.clear();
        assert!(validate(&graph).is_err());
    }

    #[test]
    fn validates_action_pointing_nowhere() {
        let mut graph = parse(FLAT);
        graph.actions.push(Action {
            from: graph.id.clone(),
            to: "missing".to_string(),
            id: "go".to_string(),
        });
        assert!(validate(&graph).is_err());
    }

    #[test]
    fn moves_destination_into_child() {
        let parent = parse(
            r#"<navigation android:id="@+id/nav" app:startDestination="@id/home">
                <fragment android:id="@+id/home" />
                <fragment android:id="@+id/detail" />
                <navigation android:id="@+id/settings" app:startDestination="@id/settingsHome">
                    <fragment android:id="@+id/settingsHome" />
                </navigation>
            </navigation>"#,
        );
        let moved = move_into(&parent, "settings", "detail").unwrap();
        assert!(moved
            .destinations
            .iter()
            .all(|destination| destination.id != "detail"));
        let settings = moved
            .children
            .iter()
            .find(|child| child.id == "settings")
            .unwrap();
        assert!(settings
            .destinations
            .iter()
            .any(|destination| destination.id == "detail"));
        assert_eq!(settings.start, "settingsHome");
        assert_eq!(validate(&moved), Ok(()));
    }

    #[test]
    fn move_into_missing_ids_is_err() {
        let parent = parse(NESTED);
        assert!(move_into(&parent, "missing", "home").is_err());
        assert!(move_into(&parent, "account", "missing").is_err());
    }

    #[test]
    fn empty_xml_is_default_graph() {
        assert_eq!(parse(""), NavGraph::default());
        assert_eq!(parse("  <!-- no graph -->  "), NavGraph::default());
    }
}
