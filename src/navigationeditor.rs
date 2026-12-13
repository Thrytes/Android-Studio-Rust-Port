//! Navigation editor support: parse and validate `res/navigation/*.xml`.
//!
//! The Navigation editor in Android Studio shows a graph of destinations
//! (`fragment`, `dialog`, `activity`, nested `navigation` graphs) connected by
//! `action` elements, with `argument` and `deepLink` children. This module is
//! the data layer for that view: a tolerant XML reader that builds a
//! [`NavGraph`], a reachability walk over its actions, and a [`validate`] pass
//! that reports the structural mistakes the editor should underline.
//!
//! Ids are stored without their `@+id/` / `@id/` resource prefix, so an
//! `app:destination="@id/detail"` reference compares equal to the
//! `android:id="@+id/detail"` declaration. Attribute matching is by local
//! name: any namespace prefix (`android:`, `app:`, or a custom one), any
//! attribute order and both quote styles are accepted, and `>` inside a
//! quoted value does not end the tag.
//!
//! Self-contained on purpose: std only, no crate references and no external
//! crates, so this module compiles and verifies on its own.

use std::collections::VecDeque;

/// One destination in a navigation graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    /// Destination id, without the `@+id/` / `@id/` prefix.
    pub id: String,
    /// The element name: `fragment`, `dialog`, `activity` or `navigation`
    /// (a nested graph).
    pub kind: String,
    /// `android:label`, when present (may be a `@string/...` reference).
    pub label: Option<String>,
    /// Whether this destination is the start of its graph (the root graph or
    /// a nested one).
    pub start: bool,
}

/// One `action` edge between destinations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    /// Action id (`""` when the action has no `android:id`).
    pub id: String,
    /// Id of the enclosing destination (or graph, for a global action).
    pub from: String,
    /// `app:destination`, without the resource prefix.
    pub to: String,
}

/// One `argument` element, from a destination, an action or the graph root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Argument {
    /// `android:name`.
    pub name: String,
    /// `app:argType` (`string` when absent).
    pub kind: String,
    /// `android:defaultValue`, when present.
    pub default: Option<String>,
}

/// A parsed navigation graph. Nested graphs are flattened into
/// `destinations` (kind `navigation`), and every argument and deep link of the
/// file is collected here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NavGraph {
    /// `android:id` of the root `<navigation>`, without the resource prefix.
    pub id: Option<String>,
    /// `app:startDestination` of the root graph, without the resource prefix.
    pub start_destination: Option<String>,
    /// Every destination, in document order.
    pub destinations: Vec<Destination>,
    /// Every action, in document order.
    pub actions: Vec<Action>,
    /// Every argument, in document order.
    pub arguments: Vec<Argument>,
    /// Every `deepLink app:uri` value, in document order.
    pub deep_links: Vec<String>,
}

/// Parse a navigation graph XML document.
///
/// Attribute order, quote style and namespace prefixes do not matter, and
/// comments, declarations and unknown elements are skipped. Destinations
/// without an id and actions without a destination are ignored.
///
/// The only hard error is a document with no top-level `<navigation>` element
/// (which includes empty input).
pub fn parse(xml: &str) -> Result<NavGraph, String> {
    let tags = scan(xml);
    let mut graph = NavGraph::default();
    let mut stack: Vec<Open> = Vec::new();
    let mut saw_root = false;

    for tag in &tags {
        let local = local_name(&tag.name).to_string();
        if tag.closing {
            // Pop the matching element and anything left open inside it.
            if let Some(position) = stack.iter().rposition(|open| open.name == local) {
                stack.truncate(position);
            }
            continue;
        }

        let id = tag.attr("id").map(normalize_id);
        let start_ref = tag.attr("startDestination").map(normalize_id);

        if !saw_root && local == "navigation" && stack.is_empty() {
            saw_root = true;
            graph.id = id.clone();
            graph.start_destination = start_ref.clone();
        } else {
            match local.as_str() {
                "fragment" | "dialog" | "activity" | "navigation" => {
                    if let Some(destination_id) = &id {
                        let start = stack.last().and_then(|open| open.start.as_deref())
                            == Some(destination_id.as_str());
                        graph.destinations.push(Destination {
                            id: destination_id.clone(),
                            kind: local.clone(),
                            label: tag.attr("label").map(str::to_string),
                            start,
                        });
                    }
                }
                "action" => {
                    if let Some(to) = tag.attr("destination") {
                        let from = stack
                            .iter()
                            .rev()
                            .find_map(|open| open.id.clone())
                            .unwrap_or_default();
                        graph.actions.push(Action {
                            id: id.clone().unwrap_or_default(),
                            from,
                            to: normalize_id(to),
                        });
                    }
                }
                "argument" => {
                    if let Some(name) = tag.attr("name") {
                        graph.arguments.push(Argument {
                            name: name.to_string(),
                            kind: tag.attr("argType").unwrap_or("string").to_string(),
                            default: tag.attr("defaultValue").map(str::to_string),
                        });
                    }
                }
                "deepLink" => {
                    if let Some(uri) = tag.attr("uri") {
                        graph.deep_links.push(uri.to_string());
                    }
                }
                _ => {}
            }
        }

        if !tag.self_closing {
            stack.push(Open {
                name: local,
                id,
                start: start_ref,
            });
        }
    }

    if !saw_root {
        return Err("no <navigation> root".to_string());
    }
    Ok(graph)
}

/// Destination ids reachable from the graph start through actions, in
/// destination document order.
///
/// A nested graph's start destination is itself an entry point, so every
/// destination marked `start` seeds the walk. Global actions (declared on the
/// graph, with no source destination) are followed from anywhere, matching
/// their runtime meaning.
pub fn reachable(graph: &NavGraph) -> Vec<String> {
    let mut queue: VecDeque<String> = VecDeque::new();
    let mut seen: Vec<String> = Vec::new();

    for dest in &graph.destinations {
        let is_start =
            dest.start || graph.start_destination.as_deref() == Some(dest.id.as_str());
        if is_start && !seen.contains(&dest.id) {
            seen.push(dest.id.clone());
            queue.push_back(dest.id.clone());
        }
    }

    while let Some(current) = queue.pop_front() {
        for action in &graph.actions {
            if action.from != current && !is_global(graph, action) {
                continue;
            }
            let exists = graph.destinations.iter().any(|dest| dest.id == action.to);
            if exists && !seen.contains(&action.to) {
                seen.push(action.to.clone());
                queue.push_back(action.to.clone());
            }
        }
    }

    let mut out = Vec::new();
    for dest in &graph.destinations {
        if seen.contains(&dest.id) && !out.contains(&dest.id) {
            out.push(dest.id.clone());
        }
    }
    out
}

/// Structural problems a navigation editor should report: a missing or
/// dangling start destination, duplicate destination/action ids, action
/// endpoints that do not exist, malformed deep links, and destinations that
/// cannot be reached from the start through actions.
///
/// Returns an empty vector for a healthy graph.
pub fn validate(graph: &NavGraph) -> Vec<String> {
    let mut problems = Vec::new();
    let destination_ids: Vec<&str> = graph
        .destinations
        .iter()
        .map(|dest| dest.id.as_str())
        .collect();
    let known_id = |id: &str| {
        destination_ids.contains(&id) || graph.id.as_deref() == Some(id)
    };

    match graph.start_destination.as_deref() {
        Some(start) if !destination_ids.contains(&start) => {
            problems.push(format!("start destination not found: {start}"));
        }
        None => problems.push("no start destination".to_string()),
        _ => {}
    }

    let mut seen_destinations: Vec<&str> = Vec::new();
    for dest in &graph.destinations {
        if dest.id.is_empty() {
            continue;
        }
        if seen_destinations.contains(&dest.id.as_str()) {
            problems.push(format!("duplicate destination id: {}", dest.id));
        } else {
            seen_destinations.push(&dest.id);
        }
    }

    let mut seen_actions: Vec<&str> = Vec::new();
    for action in &graph.actions {
        if action.id.is_empty() {
            continue;
        }
        if seen_actions.contains(&action.id.as_str()) {
            problems.push(format!("duplicate action id: {}", action.id));
        } else {
            seen_actions.push(&action.id);
        }
    }

    for action in &graph.actions {
        let name = if action.id.is_empty() {
            "action".to_string()
        } else {
            format!("action {}", action.id)
        };
        if !action.from.is_empty() && !known_id(&action.from) {
            problems.push(format!(
                "{name}: source destination not found: {}",
                action.from
            ));
        }
        if action.to.is_empty() {
            problems.push(format!("{name}: target destination is empty"));
        } else if !known_id(&action.to) {
            problems.push(format!(
                "{name}: target destination not found: {}",
                action.to
            ));
        }
    }

    for uri in &graph.deep_links {
        if let Err(reason) = check_deep_link(uri) {
            problems.push(format!("deep link {uri}: {reason}"));
        }
    }

    let has_start = graph.destinations.iter().any(|dest| {
        dest.start || graph.start_destination.as_deref() == Some(dest.id.as_str())
    });
    if has_start {
        let reachable_ids = reachable(graph);
        let mut reported: Vec<&str> = Vec::new();
        for dest in &graph.destinations {
            if !reachable_ids.contains(&dest.id) && !reported.contains(&dest.id.as_str()) {
                reported.push(&dest.id);
                problems.push(format!("unreachable destination: {}", dest.id));
            }
        }
    }

    problems
}

/// Whether an action is declared on the graph itself and is therefore valid
/// from any destination.
fn is_global(graph: &NavGraph, action: &Action) -> bool {
    action.from.is_empty() || graph.id.as_deref() == Some(action.from.as_str())
}

/// Scheme/host sanity for a deep-link URI. `@string/...` references are
/// accepted unchecked: the resource system resolves them, not this parser.
fn check_deep_link(uri: &str) -> Result<(), String> {
    let uri = uri.trim();
    if uri.is_empty() {
        return Err("empty URI".to_string());
    }
    if uri.starts_with('@') {
        return Ok(());
    }
    let Some((scheme, rest)) = uri.split_once("://") else {
        return Err("missing scheme://host".to_string());
    };
    if scheme.is_empty() {
        return Err("empty scheme".to_string());
    }
    match scheme.chars().next() {
        Some(first) if first.is_ascii_alphabetic() => {}
        _ => return Err("scheme must start with a letter".to_string()),
    }
    if !scheme
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
    {
        return Err(format!("invalid scheme: {scheme}"));
    }
    let host = rest
        .split(|ch: char| ch == '/' || ch == '?' || ch == '#')
        .next()
        .unwrap_or("");
    if host.is_empty() {
        return Err("missing host".to_string());
    }
    if uri.chars().any(char::is_whitespace) {
        return Err("whitespace in URI".to_string());
    }
    Ok(())
}

/// One element left open while walking the document.
#[derive(Debug, Clone)]
struct Open {
    /// Local element name.
    name: String,
    /// `android:id`, normalized, when present.
    id: Option<String>,
    /// `app:startDestination` for graph elements.
    start: Option<String>,
}

/// One attribute inside a start tag, with its entity-decoded value.
#[derive(Debug, Clone)]
struct Attr {
    name: String,
    value: String,
}

/// One tag found by [`scan`].
#[derive(Debug, Clone)]
struct Tag {
    name: String,
    attrs: Vec<Attr>,
    closing: bool,
    self_closing: bool,
}

impl Tag {
    /// Attribute value by local name (`app:destination` matches `destination`).
    fn attr(&self, local: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|attr| local_name(&attr.name) == local)
            .map(|attr| attr.value.as_str())
    }
}

/// The part of a name after its namespace prefix (`android:id` -> `id`).
fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Drop the `@+id/` / `@id/` resource prefix so declarations and references
/// compare equal. Anything else is kept as written.
fn normalize_id(value: &str) -> String {
    let value = value.trim();
    if let Some(rest) = value.strip_prefix("@+id/") {
        return rest.to_string();
    }
    if let Some(rest) = value.strip_prefix("@id/") {
        return rest.to_string();
    }
    value.to_string()
}

/// Decode the five predefined XML entities.
fn unescape(value: &str) -> String {
    if !value.contains('&') {
        return value.to_string();
    }
    const ENTITIES: [(&str, char); 5] = [
        ("&amp;", '&'),
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&quot;", '"'),
        ("&apos;", '\''),
    ];
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(position) = rest.find('&') {
        out.push_str(&rest[..position]);
        let tail = &rest[position..];
        match ENTITIES.iter().find(|(name, _)| tail.starts_with(name)) {
            Some((name, decoded)) => {
                out.push(*decoded);
                rest = &tail[name.len()..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Every tag in document order.
///
/// Comments, CDATA, declarations, processing instructions and closing tags are
/// reported (closing tags with `closing` set); quoted attribute values may
/// contain `>` or `/` without ending the tag. Byte offsets are safe to slice
/// on because every delimiter tested is ASCII.
fn scan(xml: &str) -> Vec<Tag> {
    let bytes = xml.as_bytes();
    let mut tags = Vec::new();
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }

        let rest = &xml[index..];
        if rest.starts_with("<!--") {
            index = match rest.find("-->") {
                Some(offset) => index + offset + 3,
                None => bytes.len(),
            };
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            index = match rest.find("]]>") {
                Some(offset) => index + offset + 3,
                None => bytes.len(),
            };
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            index = match rest.find('>') {
                Some(offset) => index + offset + 1,
                None => bytes.len(),
            };
            continue;
        }
        if rest.starts_with("</") {
            match rest.find('>') {
                Some(offset) => {
                    tags.push(Tag {
                        name: rest[2..offset].trim().to_string(),
                        attrs: Vec::new(),
                        closing: true,
                        self_closing: false,
                    });
                    index += offset + 1;
                }
                None => index = bytes.len(),
            }
            continue;
        }

        // A start tag: read the element name, then attributes up to `>`.
        let mut cursor = index + 1;
        while cursor < bytes.len()
            && !bytes[cursor].is_ascii_whitespace()
            && !matches!(bytes[cursor], b'>' | b'/')
        {
            cursor += 1;
        }
        let name = xml[index + 1..cursor].to_string();
        if name.is_empty() {
            index += 1;
            continue;
        }

        let mut attrs = Vec::new();
        let mut self_closing = false;
        loop {
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor >= bytes.len() {
                break;
            }
            match bytes[cursor] {
                b'>' => {
                    cursor += 1;
                    break;
                }
                b'/' => {
                    self_closing = true;
                    cursor += 1;
                    continue;
                }
                _ => {}
            }

            let name_start = cursor;
            while cursor < bytes.len()
                && !bytes[cursor].is_ascii_whitespace()
                && !matches!(bytes[cursor], b'=' | b'>' | b'/')
            {
                cursor += 1;
            }
            let attr_name = xml[name_start..cursor].to_string();
            if attr_name.is_empty() {
                cursor += 1;
                continue;
            }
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
                        && bytes[cursor] != b'>'
                    {
                        cursor += 1;
                    }
                    value = xml[value_start..cursor].to_string();
                }
            }
            attrs.push(Attr {
                name: attr_name,
                value: unescape(&value),
            });
        }

        tags.push(Tag {
            name,
            attrs,
            closing: false,
            self_closing,
        });
        index = cursor;
    }

    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    const REALISTIC: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<navigation xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:app="http://schemas.android.com/apk/res-auto"
    xmlns:tools="http://schemas.android.com/tools"
    android:id="@+id/nav_graph"
    app:startDestination="@id/homeFragment">

    <fragment
        android:id="@+id/homeFragment"
        android:name="com.example.HomeFragment"
        android:label="Home"
        tools:layout="@layout/fragment_home">
        <action
            android:id="@+id/action_home_to_detail"
            app:destination="@id/detailFragment"
            app:enterAnim="@anim/slide_in" />
        <action
            android:id="@+id/action_home_to_settings"
            app:destination="@id/settingsFragment" />
        <argument
            android:name="userId"
            app:argType="string"
            android:defaultValue="guest" />
        <deepLink app:uri="https://example.com/home" />
    </fragment>

    <fragment
        android:id="@+id/detailFragment"
        android:name="com.example.DetailFragment"
        android:label="Detail">
        <action
            android:id="@+id/action_detail_to_confirm"
            app:destination="@id/confirmDialog" />
        <argument
            android:name="itemId"
            app:argType="long" />
    </fragment>

    <dialog
        android:id="@+id/confirmDialog"
        android:name="com.example.ConfirmDialog"
        android:label="Confirm" />

    <fragment
        android:id="@+id/settingsFragment"
        android:name="com.example.SettingsFragment" />
</navigation>
"#;

    #[test]
    fn parses_a_realistic_graph() {
        let graph = parse(REALISTIC).unwrap();
        assert_eq!(graph.id.as_deref(), Some("nav_graph"));
        assert_eq!(graph.start_destination.as_deref(), Some("homeFragment"));

        let ids: Vec<&str> = graph
            .destinations
            .iter()
            .map(|dest| dest.id.as_str())
            .collect();
        assert_eq!(
            ids,
            vec![
                "homeFragment",
                "detailFragment",
                "confirmDialog",
                "settingsFragment"
            ]
        );
        let kinds: Vec<&str> = graph
            .destinations
            .iter()
            .map(|dest| dest.kind.as_str())
            .collect();
        assert_eq!(kinds, vec!["fragment", "fragment", "dialog", "fragment"]);
        assert_eq!(graph.destinations[0].label.as_deref(), Some("Home"));
        assert_eq!(graph.destinations[2].label.as_deref(), Some("Confirm"));
        assert!(graph.destinations[0].start);
        assert!(!graph.destinations[1].start);

        assert_eq!(graph.actions.len(), 3);
        assert_eq!(graph.actions[0].id, "action_home_to_detail");
        assert_eq!(graph.actions[0].from, "homeFragment");
        assert_eq!(graph.actions[0].to, "detailFragment");
        assert_eq!(graph.actions[2].from, "detailFragment");
        assert_eq!(graph.actions[2].to, "confirmDialog");

        assert_eq!(graph.arguments.len(), 2);
        assert_eq!(graph.arguments[0].name, "userId");
        assert_eq!(graph.arguments[0].kind, "string");
        assert_eq!(graph.arguments[0].default.as_deref(), Some("guest"));
        assert_eq!(graph.arguments[1].name, "itemId");
        assert_eq!(graph.arguments[1].default, None);

        assert_eq!(graph.deep_links, vec!["https://example.com/home"]);
    }

    #[test]
    fn a_clean_graph_validates() {
        let graph = parse(REALISTIC).unwrap();
        assert_eq!(validate(&graph), Vec::<String>::new());
    }

    #[test]
    fn tolerates_attribute_order_quotes_and_namespace_prefixes() {
        let xml = r#"<?xml version='1.0' encoding='utf-8'?>
<nav:navigation xmlns:nav="http://schemas.android.com/apk/res/android"
    xmlns:x="http://schemas.android.com/apk/res-auto"
    x:startDestination='@id/target'
    nav:id='@+id/root'>
  <nav:fragment nav:label='A > B' nav:id='@id/target' />
</nav:navigation>"#;
        let graph = parse(xml).unwrap();
        assert_eq!(graph.id.as_deref(), Some("root"));
        assert_eq!(graph.start_destination.as_deref(), Some("target"));
        assert_eq!(graph.destinations.len(), 1);
        assert_eq!(graph.destinations[0].label.as_deref(), Some("A > B"));
        assert!(graph.destinations[0].start);
    }

    #[test]
    fn destination_kinds_follow_the_element_name() {
        let xml = r#"<navigation>
        <fragment android:id="@+id/f" />
        <dialog android:id="@+id/d" />
        <activity android:id="@+id/a" />
        <include app:graph="@navigation/other" />
    </navigation>"#;
        let graph = parse(xml).unwrap();
        let kinds: Vec<&str> = graph
            .destinations
            .iter()
            .map(|dest| dest.kind.as_str())
            .collect();
        assert_eq!(kinds, vec!["fragment", "dialog", "activity"]);
    }

    #[test]
    fn nested_graphs_are_destinations_and_mark_their_start() {
        let xml = r#"<navigation android:id="@+id/root" app:startDestination="@id/home">
        <fragment android:id="@+id/home">
            <action android:id="@+id/enter_flow" app:destination="@id/flow" />
        </fragment>
        <navigation android:id="@+id/flow" app:startDestination="@id/stepOne">
            <fragment android:id="@+id/stepOne" />
            <fragment android:id="@+id/stepTwo" />
        </navigation>
    </navigation>"#;
        let graph = parse(xml).unwrap();
        let flow = graph.destinations.iter().find(|d| d.id == "flow").unwrap();
        assert_eq!(flow.kind, "navigation");
        let home = graph.destinations.iter().find(|d| d.id == "home").unwrap();
        assert!(home.start);
        let step_one = graph
            .destinations
            .iter()
            .find(|d| d.id == "stepOne")
            .unwrap();
        assert!(step_one.start);
        let step_two = graph
            .destinations
            .iter()
            .find(|d| d.id == "stepTwo")
            .unwrap();
        assert!(!step_two.start);
        assert_eq!(graph.actions[0].from, "home");
        assert_eq!(graph.actions[0].to, "flow");
    }

    #[test]
    fn a_global_action_belongs_to_the_graph() {
        let xml = r#"<navigation android:id="@+id/g" app:startDestination="@id/a">
        <fragment android:id="@+id/a" />
        <fragment android:id="@+id/b" />
        <action android:id="@+id/everywhere_to_b" app:destination="@id/b" />
    </navigation>"#;
        let graph = parse(xml).unwrap();
        assert_eq!(graph.actions[0].from, "g");
        // The global action makes b reachable from the start.
        assert_eq!(reachable(&graph), vec!["a", "b"]);
        assert!(validate(&graph).is_empty());
    }

    #[test]
    fn arguments_keep_type_and_default() {
        let xml = r#"<navigation>
        <fragment android:id="@+id/a">
            <argument android:name="count" app:argType="integer" android:defaultValue="3" />
            <argument android:name="title" />
        </fragment>
    </navigation>"#;
        let graph = parse(xml).unwrap();
        assert_eq!(graph.arguments.len(), 2);
        assert_eq!(graph.arguments[0].kind, "integer");
        assert_eq!(graph.arguments[0].default.as_deref(), Some("3"));
        // Without app:argType the Android default type is string.
        assert_eq!(graph.arguments[1].kind, "string");
        assert_eq!(graph.arguments[1].default, None);
    }

    #[test]
    fn deep_link_values_are_entity_decoded() {
        let xml = r#"<navigation>
        <fragment android:id="@+id/a">
            <deepLink app:uri="https://example.com/search?q=a&amp;b=c" />
        </fragment>
    </navigation>"#;
        let graph = parse(xml).unwrap();
        assert_eq!(graph.deep_links, vec!["https://example.com/search?q=a&b=c"]);
    }

    #[test]
    fn empty_input_is_an_error() {
        assert!(parse("").is_err());
        assert!(parse("   \n\t ").is_err());
        assert!(parse("<?xml version=\"1.0\"?>").is_err());
        assert!(parse("<!-- just a comment -->").is_err());
    }

    #[test]
    fn a_non_navigation_root_is_an_error() {
        let xml = "<LinearLayout xmlns:android=\"http://schemas.android.com/apk/res/android\" />";
        let error = parse(xml).unwrap_err();
        assert!(error.contains("navigation"));
    }

    #[test]
    fn a_self_closing_root_is_an_empty_graph() {
        let xml = "<navigation xmlns:app=\"http://schemas.android.com/apk/res-auto\" app:startDestination=\"@id/a\" />";
        let graph = parse(xml).unwrap();
        assert_eq!(graph.start_destination.as_deref(), Some("a"));
        assert!(graph.destinations.is_empty());
        assert!(graph.actions.is_empty());
        assert_eq!(
            graph,
            NavGraph {
                start_destination: Some("a".to_string()),
                ..NavGraph::default()
            }
        );
    }

    #[test]
    fn destinations_without_ids_are_skipped() {
        let xml = r#"<navigation>
        <fragment android:name="com.example.NoId" />
        <fragment android:id="@+id/real" />
    </navigation>"#;
        let graph = parse(xml).unwrap();
        assert_eq!(graph.destinations.len(), 1);
        assert_eq!(graph.destinations[0].id, "real");
    }

    #[test]
    fn validate_reports_a_missing_start_destination() {
        let no_start =
            parse("<navigation><fragment android:id=\"@+id/a\" /></navigation>").unwrap();
        assert_eq!(validate(&no_start), vec!["no start destination"]);

        let broken = parse(
            "<navigation app:startDestination=\"@id/ghost\"><fragment android:id=\"@+id/a\" /></navigation>",
        )
        .unwrap();
        let problems = validate(&broken);
        assert!(problems
            .iter()
            .any(|problem| problem.contains("start destination not found: ghost")));
    }

    #[test]
    fn validate_reports_duplicate_ids() {
        let xml = r#"<navigation android:id="@+id/g" app:startDestination="@id/a">
        <fragment android:id="@+id/a">
            <action android:id="@+id/same" app:destination="@id/a" />
            <action android:id="@+id/same" app:destination="@id/a" />
        </fragment>
        <fragment android:id="@+id/a" />
    </navigation>"#;
        let problems = validate(&parse(xml).unwrap());
        assert!(problems.contains(&"duplicate destination id: a".to_string()));
        assert!(problems.contains(&"duplicate action id: same".to_string()));
    }

    #[test]
    fn validate_reports_unknown_action_endpoints() {
        let graph = NavGraph {
            start_destination: Some("a".to_string()),
            destinations: vec![Destination {
                id: "a".to_string(),
                kind: "fragment".to_string(),
                label: None,
                start: true,
            }],
            actions: vec![
                Action {
                    id: "to_ghost".to_string(),
                    from: "a".to_string(),
                    to: "ghost".to_string(),
                },
                Action {
                    id: "from_ghost".to_string(),
                    from: "ghost".to_string(),
                    to: "a".to_string(),
                },
            ],
            ..NavGraph::default()
        };
        let problems = validate(&graph);
        assert!(problems
            .iter()
            .any(|problem| problem.contains("to_ghost")
                && problem.contains("target destination not found: ghost")));
        assert!(problems
            .iter()
            .any(|problem| problem.contains("from_ghost")
                && problem.contains("source destination not found: ghost")));
    }

    #[test]
    fn validate_reports_unreachable_destinations() {
        let xml = r#"<navigation app:startDestination="@id/a">
        <fragment android:id="@+id/a">
            <action android:id="@+id/a_to_b" app:destination="@id/b" />
        </fragment>
        <fragment android:id="@+id/b" />
        <fragment android:id="@+id/orphan" />
    </navigation>"#;
        let graph = parse(xml).unwrap();
        assert_eq!(reachable(&graph), vec!["a", "b"]);
        let problems = validate(&graph);
        assert_eq!(problems, vec!["unreachable destination: orphan"]);
    }

    #[test]
    fn deep_links_need_a_scheme_and_host() {
        fn problems(uri: &str) -> Vec<String> {
            let graph = NavGraph {
                start_destination: Some("a".to_string()),
                destinations: vec![Destination {
                    id: "a".to_string(),
                    kind: "fragment".to_string(),
                    label: None,
                    start: true,
                }],
                deep_links: vec![uri.to_string()],
                ..NavGraph::default()
            };
            validate(&graph)
        }

        assert!(problems("https://example.com/detail/{id}").is_empty());
        assert!(problems("myapp://detail").is_empty());
        // Resource references are resolved by aapt, not here.
        assert!(problems("@string/deep_link").is_empty());
        assert!(!problems("detail/{id}").is_empty());
        assert!(!problems("https://").is_empty());
        assert!(!problems("://example.com").is_empty());
        assert!(!problems("1bad://host").is_empty());
        assert!(!problems("https://exa mple.com").is_empty());
    }

    #[test]
    fn reachable_follows_actions_and_survives_cycles() {
        let xml = r#"<navigation app:startDestination="@id/a">
        <fragment android:id="@+id/a">
            <action app:destination="@id/b" />
        </fragment>
        <fragment android:id="@+id/b">
            <action app:destination="@id/a" />
            <action app:destination="@id/missing" />
        </fragment>
        <fragment android:id="@+id/c" />
    </navigation>"#;
        let graph = parse(xml).unwrap();
        assert_eq!(reachable(&graph), vec!["a", "b"]);
    }
}
