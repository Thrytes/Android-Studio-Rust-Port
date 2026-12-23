//! Compose semantics inspection: read the semantics tree a running app reports
//! and answer "what is this composable and what can I do with it" (catalog item
//! RS-789).
//!
//! The inspector selects a composable on a device and shows the node's content
//! description and the actions it exposes. This module is the pure text half:
//! it parses a semantics dump such as
//!
//! ```text
//! Node #3 at (0,0): Text "Hello" Actions=[Click, LongClick]
//!   ContentDescription="Say hi"
//! ```
//!
//! into nodes and offers the small lookups the inspector panel calls. Nothing
//! here talks to a device or to Compose: the dump is the only input, and the
//! node identity (`#3 at (0,0)`) is deliberately dropped because the public
//! model only needs what the developer can see or act on.

/// One composable in the semantics tree, reduced to what the inspector shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub role: String,
    pub text: Option<String>,
    pub content_description: Option<String>,
    pub actions: Vec<String>,
}

/// Every node in a semantics dump, in the order the device reported them.
///
/// A line starting with `Node ` opens a record; a bare `ContentDescription=`
/// line is indented detail that belongs to the node above it, matching the
/// shape a semantics dump prints. Unrecognised lines are ignored so a dump can
/// carry headers or separators without breaking the parse.
pub fn parse(text: &str) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        if line.starts_with("Node ") {
            // Everything before the colon is identity the model does not keep.
            if let Some((_, rest)) = line.split_once(": ") {
                nodes.push(parse_node(rest));
            }
            continue;
        }

        // A property line without a node above it has nothing to attach to.
        if let Some(description) = property_value(line, "ContentDescription=") {
            if let Some(node) = nodes.last_mut() {
                node.content_description = Some(description);
            }
        }
    }

    nodes
}

/// The node described by the text after `Node #n at (x,y): `.
fn parse_node(rest: &str) -> Node {
    let mut parts = rest.trim().splitn(2, char::is_whitespace);
    let role = parts.next().unwrap_or_default().to_string();
    let body = parts.next().unwrap_or_default().trim_start();

    // Text and content description are both quoted, so the action and
    // description fields are cut away before looking for the text literal.
    let text = quoted(strip_properties(body));
    let content_description = property_value(body, "ContentDescription=");

    Node {
        role,
        text,
        content_description,
        actions: parse_actions(body),
    }
}

/// The action names in an `Actions=[Click, LongClick]` fragment, sorted.
///
/// Sorting gives the inspector a stable order regardless of the order the
/// device enumerated the actions in. A missing or unterminated list is simply
/// empty rather than an error: an old dump may not report actions at all.
pub fn parse_actions(text: &str) -> Vec<String> {
    let Some(start) = text.find("Actions=[") else {
        return Vec::new();
    };
    let rest = &text[start + "Actions=[".len()..];
    let Some(end) = rest.find(']') else {
        return Vec::new();
    };

    let mut actions: Vec<String> = rest[..end]
        .split(',')
        .map(str::trim)
        .filter(|action| !action.is_empty())
        .map(str::to_string)
        .collect();
    actions.sort();
    actions
}

/// The node with the given content description.
///
/// Exact matches are tried first, over the whole list, because a substring hit
/// earlier in the tree must not shadow the node the developer actually named.
/// Only then does the first substring match win.
pub fn find_by_description<'a>(nodes: &'a [Node], description: &str) -> Option<&'a Node> {
    if let Some(node) = nodes
        .iter()
        .find(|node| node.content_description.as_deref() == Some(description))
    {
        return Some(node);
    }

    nodes.iter().find(|node| {
        node.content_description
            .as_deref()
            .is_some_and(|found| found.contains(description))
    })
}

/// The actions a node exposes, as borrowed names for the action list UI.
pub fn actions(node: &Node) -> Vec<&str> {
    node.actions.iter().map(String::as_str).collect()
}

/// What to show as the node's name: its text, else its content description,
/// else just the role so a bare `Image` node is still labelled something.
pub fn label(node: &Node) -> String {
    if let Some(text) = &node.text {
        return text.clone();
    }
    if let Some(description) = &node.content_description {
        return description.clone();
    }
    node.role.clone()
}

/// Inspector rows for one node: name, content description and actions.
///
/// The rows are `name = ...`, `description = ...` and `actions = ...`, with
/// `<none>` for an absent description or action list so every row is present.
pub fn detail(node: &Node) -> Vec<String> {
    let mut rows = vec![format!("name = {}", label(node))];
    rows.push(format!(
        "description = {}",
        node.content_description.as_deref().unwrap_or("<none>")
    ));
    rows.push(if node.actions.is_empty() {
        "actions = <none>".to_string()
    } else {
        format!("actions = {}", node.actions.join(", "))
    });
    rows
}

/// One line for the inspector header: `5 node(s): 2 with actions`.
///
/// "With actions" counts nodes whose action list is non-empty, since an empty
/// list means the node cannot be interacted with.
pub fn summary(nodes: &[Node]) -> String {
    let with_actions = nodes.iter().filter(|node| !node.actions.is_empty()).count();
    format!("{} node(s): {} with actions", nodes.len(), with_actions)
}

/// The first quoted literal in `text`.
///
/// Escaped quotes and backslashes are unescaped; other escapes are kept as
/// written because they are display text, not control characters this module
/// needs to interpret.
fn quoted(text: &str) -> Option<String> {
    let start = text.find('"')?;
    let mut out = String::new();
    let mut chars = text[start + 1..].chars();

    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(out),
            '\\' => match chars.next() {
                Some(escaped @ ('"' | '\\')) => out.push(escaped),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            },
            _ => out.push(ch),
        }
    }

    // An opening quote with no closing quote is not a usable value.
    None
}

/// The quoted value after `key`, if the key appears.
fn property_value(text: &str, key: &str) -> Option<String> {
    let rest = text.find(key).map(|index| &text[index + key.len()..])?;
    quoted(rest)
}

/// `body` with the property fields removed, leaving only role and text.
fn strip_properties(body: &str) -> &str {
    let mut end = body.len();
    for marker in ["Actions=", "ContentDescription="] {
        if let Some(index) = body.find(marker) {
            end = end.min(index);
        }
    }
    &body[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = r#"Node #3 at (0,0): Text "Hello" Actions=[Click, LongClick]
  ContentDescription="Say hi"
Node #4 at (0,48): Button "Save" Actions=[Click]
"#;

    fn node(role: &str, text: Option<&str>, description: Option<&str>) -> Node {
        Node {
            role: role.to_string(),
            text: text.map(str::to_string),
            content_description: description.map(str::to_string),
            actions: Vec::new(),
        }
    }

    #[test]
    fn parses_two_nodes() {
        let nodes = parse(DUMP);

        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].role, "Text");
        assert_eq!(nodes[0].text.as_deref(), Some("Hello"));
        assert_eq!(nodes[0].actions, vec!["Click", "LongClick"]);
        assert_eq!(nodes[1].role, "Button");
        assert_eq!(nodes[1].text.as_deref(), Some("Save"));
        assert_eq!(nodes[1].actions, vec!["Click"]);
    }

    #[test]
    fn parses_actions_sorted() {
        assert_eq!(
            parse_actions("Actions=[LongClick, Click]"),
            vec!["Click", "LongClick"]
        );
        assert_eq!(parse_actions("Actions=[]"), Vec::<String>::new());
        assert!(parse_actions("no action list here").is_empty());
    }

    #[test]
    fn parses_content_description() {
        let nodes = parse(DUMP);
        assert_eq!(nodes[0].content_description.as_deref(), Some("Say hi"));
        assert_eq!(nodes[1].content_description, None);

        // Inline form on the node line itself.
        let inline = parse(r#"Node #1 at (0,0): Image ContentDescription="Logo" Actions=[]"#);
        assert_eq!(inline[0].content_description.as_deref(), Some("Logo"));
        assert_eq!(inline[0].text, None);
    }

    #[test]
    fn finds_description_exact_substring_and_missing() {
        let nodes = vec![
            node("Text", None, Some("Save all")),
            node("Button", None, Some("Save")),
        ];

        // Exact beats the earlier substring candidate.
        assert_eq!(
            find_by_description(&nodes, "Save").map(label),
            Some("Save".to_string())
        );
        // No exact match, so the first substring match wins.
        assert_eq!(
            find_by_description(&nodes, "all").map(label),
            Some("Save all".to_string())
        );
        assert!(find_by_description(&nodes, "Delete").is_none());
    }

    #[test]
    fn labels_text_then_description_then_role() {
        assert_eq!(
            label(&node("Text", Some("Hello"), Some("Greeting"))),
            "Hello"
        );
        assert_eq!(label(&node("Image", None, Some("Logo"))), "Logo");
        assert_eq!(label(&node("Button", None, None)), "Button");
    }

    #[test]
    fn detail_rows_name_description_and_actions() {
        let nodes = parse(DUMP);
        assert_eq!(
            detail(&nodes[0]),
            vec![
                "name = Hello".to_string(),
                "description = Say hi".to_string(),
                "actions = Click, LongClick".to_string(),
            ]
        );
        assert_eq!(
            detail(&node("Image", None, None))[1..],
            [
                "description = <none>".to_string(),
                "actions = <none>".to_string(),
            ]
        );
    }

    #[test]
    fn summarizes_node_and_action_counts() {
        let mut nodes = parse(DUMP);
        nodes.push(node("Image", None, None));

        assert_eq!(summary(&nodes), "3 node(s): 2 with actions");
        assert_eq!(summary(&[]), "0 node(s): 0 with actions");
    }

    #[test]
    fn parses_empty_text() {
        assert!(parse("").is_empty());
        assert!(parse("  \n\n  ").is_empty());
    }
}
