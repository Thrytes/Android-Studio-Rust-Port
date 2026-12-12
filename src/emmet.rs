//! Emmet abbreviation expansion for the layout editor.
//!
//! Layout files are edited as trees, so the editor only needs the small markup
//! subset of Emmet that its snippet field offers: `>` descends, `+` adds a
//! sibling, `*N` repeats an element together with its subtree, `.name` and
//! `#name` become attributes and `{text}` becomes a text node. Keeping the
//! parser here means an expansion can be previewed without a JS runtime.

const INDENT: &str = "    ";
const DEFAULT_TAG: &str = "div";

/// One parsed abbreviation item before repeats are expanded.
struct Node {
    tag: String,
    id: Option<String>,
    classes: Vec<String>,
    text: Option<String>,
    repeat: usize,
    children: Vec<Node>,
}

/// Flatten an abbreviation into `(depth, tag)` rows in document order.
pub fn elements(abbreviation: &str) -> Vec<(usize, String)> {
    let mut rows = Vec::new();
    for node in &parse(abbreviation) {
        push_elements(node, 0, &mut rows);
    }
    rows
}

fn push_elements(node: &Node, depth: usize, rows: &mut Vec<(usize, String)>) {
    // A repeat duplicates the whole subtree, so children are walked once per
    // copy; that keeps the rows in document order.
    for _ in 0..node.repeat {
        rows.push((depth, node.tag.clone()));
        for child in &node.children {
            push_elements(child, depth + 1, rows);
        }
    }
}

/// Expand an abbreviation into four-space indented XML.
///
/// Unbalanced separators are reported instead of producing half a document
/// that the editor would happily insert into a layout file.
pub fn expand(abbreviation: &str) -> Result<String, String> {
    if let Some(pos) = error_pos(abbreviation) {
        return Err(format!("unbalanced abbreviation at position {pos}"));
    }
    let mut lines = Vec::new();
    for node in &parse(abbreviation) {
        push_expanded(node, 0, &mut lines);
    }
    Ok(lines.join("\n"))
}

fn push_expanded(node: &Node, depth: usize, lines: &mut Vec<String>) {
    let indent = INDENT.repeat(depth);
    let attributes = attributes(node);
    for _ in 0..node.repeat {
        // No content means XML can use the shorter self-closing form.
        if node.children.is_empty() && node.text.is_none() {
            lines.push(format!("{indent}<{}{attributes} />", node.tag));
            continue;
        }
        lines.push(format!("{indent}<{}{attributes}>", node.tag));
        if let Some(text) = &node.text {
            if !text.is_empty() {
                lines.push(format!("{}{text}", INDENT.repeat(depth + 1)));
            }
        }
        for child in &node.children {
            push_expanded(child, depth + 1, lines);
        }
        lines.push(format!("{indent}</{}>", node.tag));
    }
}

/// Render `id` before `class`, the order Android tooling expects to read them.
fn attributes(node: &Node) -> String {
    let mut out = String::new();
    if let Some(id) = &node.id {
        out.push_str(&format!(" id=\"{id}\""));
    }
    if !node.classes.is_empty() {
        out.push_str(&format!(" class=\"{}\"", node.classes.join(" ")));
    }
    out
}

/// Class names from `.name` modifiers, in source order.
pub fn classes(tag: &str) -> Vec<String> {
    modifiers(tag, '.')
}

/// Id names from `#name` modifiers, in source order.
pub fn ids(tag: &str) -> Vec<String> {
    modifiers(tag, '#')
}

/// Collect `marker`-prefixed names from a single tag spec.
///
/// Scanning stops at the first structural separator so `div.foo>span.bar`
/// describes only the `div`; the API is per tag, not per abbreviation.
fn modifiers(tag: &str, marker: char) -> Vec<String> {
    let mut found = Vec::new();
    let mut chars = tag.chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, '>' | '+' | '*' | '{') {
            break;
        }
        if c != marker {
            continue;
        }
        let mut name = String::new();
        while let Some(&next) = chars.peek() {
            if is_name_char(next) {
                name.push(next);
                chars.next();
            } else {
                break;
            }
        }
        if !name.is_empty() {
            found.push(name);
        }
    }
    found
}

/// The element name of a tag spec; a bare `.foo` or `#bar` is a `div`.
pub fn tag_name(tag: &str) -> String {
    let name: String = tag.chars().take_while(|&c| is_name_char(c)).collect();
    if name.is_empty() {
        DEFAULT_TAG.to_string()
    } else {
        name
    }
}

/// Repeat count of the first multiplied item, or 1 when none is marked.
pub fn repeat(abbreviation: &str) -> usize {
    fn find(nodes: &[Node]) -> Option<usize> {
        for node in nodes {
            if node.repeat > 1 {
                return Some(node.repeat);
            }
            if let Some(found) = find(&node.children) {
                return Some(found);
            }
        }
        None
    }
    find(&parse(abbreviation)).unwrap_or(1)
}

/// Position of the first separator or `{` that has nothing to complete it.
///
/// The check is deliberately shallow: it only catches the mistakes the inline
/// snippet field produces while an abbreviation is half typed, such as a
/// trailing `>` or an unclosed text node.
pub fn error_pos(abbreviation: &str) -> Option<usize> {
    let chars: Vec<char> = abbreviation.chars().collect();
    let mut expect_operand = true;
    let mut last_separator = None;
    let mut index = 0;

    while index < chars.len() {
        match chars[index] {
            '>' | '+' => {
                if expect_operand {
                    return Some(index);
                }
                expect_operand = true;
                last_separator = Some(index);
                index += 1;
            }
            '{' => {
                // `?` would report "balanced" on a miss, so handle it inline.
                match chars[index + 1..].iter().position(|&c| c == '}') {
                    Some(offset) => {
                        index += offset + 2;
                        expect_operand = false;
                    }
                    None => return Some(index),
                }
            }
            '}' => return Some(index),
            // Spaces only separate tokens in the outer grammar; text content
            // is consumed above, inside its braces.
            ' ' | '\t' | '\r' | '\n' => index += 1,
            _ => {
                while index < chars.len() && !matches!(chars[index], '>' | '+' | '{' | '}') {
                    index += 1;
                }
                expect_operand = false;
            }
        }
    }

    // A separator with no operand after it is the trailing `>`/`+` case.
    if expect_operand {
        last_separator
    } else {
        None
    }
}

/// One-line description used by the completion popup.
pub fn summary(abbreviation: &str) -> String {
    let rows = elements(abbreviation);
    let max_depth = rows.iter().map(|(depth, _)| *depth).max().unwrap_or(0);
    format!("{} element(s), max depth {}", rows.len(), max_depth)
}

fn parse(abbreviation: &str) -> Vec<Node> {
    let chars: Vec<char> = abbreviation.trim().chars().collect();
    let mut pos = 0;
    if chars.is_empty() {
        return Vec::new();
    }
    parse_expr(&chars, &mut pos)
}

/// `+` is the loosest operator: `a>b+c` means `a` contains both `b` and `c`.
fn parse_expr(chars: &[char], pos: &mut usize) -> Vec<Node> {
    let mut nodes = Vec::new();
    if *pos >= chars.len() {
        return nodes;
    }
    nodes.push(parse_term(chars, pos));
    while chars.get(*pos) == Some(&'+') {
        *pos += 1;
        if *pos >= chars.len() {
            break;
        }
        nodes.push(parse_term(chars, pos));
    }
    nodes
}

/// `>` binds tighter than `+`, so a term owns everything it introduces.
fn parse_term(chars: &[char], pos: &mut usize) -> Node {
    let mut node = parse_item(chars, pos);
    while chars.get(*pos) == Some(&'>') {
        *pos += 1;
        if *pos >= chars.len() {
            break;
        }
        node.children = parse_expr(chars, pos);
    }
    node
}

fn parse_item(chars: &[char], pos: &mut usize) -> Node {
    let mut tag = String::new();
    while let Some(&c) = chars.get(*pos) {
        if is_name_char(c) {
            tag.push(c);
            *pos += 1;
        } else {
            break;
        }
    }

    let mut id = None;
    let mut classes = Vec::new();
    loop {
        match chars.get(*pos) {
            Some(&'.') => {
                *pos += 1;
                let name = parse_name(chars, pos);
                if !name.is_empty() {
                    classes.push(name);
                }
            }
            Some(&'#') => {
                *pos += 1;
                let name = parse_name(chars, pos);
                if !name.is_empty() {
                    id = Some(name);
                }
            }
            _ => break,
        }
    }

    let mut text = None;
    let mut repeat = 1;
    // Text and multiplication may follow each other in either order.
    loop {
        match chars.get(*pos) {
            Some(&'{') => {
                *pos += 1;
                let mut body = String::new();
                while let Some(&c) = chars.get(*pos) {
                    *pos += 1;
                    if c == '}' {
                        break;
                    }
                    body.push(c);
                }
                text = Some(body);
            }
            Some(&'*') => {
                *pos += 1;
                let mut count = 0usize;
                let mut digits = false;
                while let Some(c) = chars.get(*pos) {
                    let Some(digit) = c.to_digit(10) else { break };
                    digits = true;
                    count = count.saturating_mul(10).saturating_add(digit as usize);
                    *pos += 1;
                }
                // A bare `*` has no count to honour, so it stays one copy.
                if digits {
                    repeat = count.max(1);
                }
            }
            _ => break,
        }
    }

    Node {
        tag: if tag.is_empty() {
            DEFAULT_TAG.to_string()
        } else {
            tag
        },
        id,
        classes,
        text,
        repeat,
        children: Vec::new(),
    }
}

fn parse_name(chars: &[char], pos: &mut usize) -> String {
    let mut name = String::new();
    while let Some(&c) = chars.get(*pos) {
        if is_name_char(c) {
            name.push(c);
            *pos += 1;
        } else {
            break;
        }
    }
    name
}

/// Characters allowed in tag, class and id names in markup abbreviations.
fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '$')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_nested() {
        assert_eq!(
            elements("div>ul>li*2"),
            vec![
                (0, "div".to_string()),
                (1, "ul".to_string()),
                (2, "li".to_string()),
                (2, "li".to_string()),
            ]
        );
    }

    #[test]
    fn elements_sibling_plus() {
        assert_eq!(
            elements("div>ul+ol"),
            vec![
                (0, "div".to_string()),
                (1, "ul".to_string()),
                (1, "ol".to_string()),
            ]
        );
        // `+` at the root stays at depth zero.
        assert_eq!(
            elements("div+span"),
            vec![(0, "div".to_string()), (0, "span".to_string())]
        );
    }

    #[test]
    fn elements_repeat() {
        assert_eq!(
            elements("li*3"),
            vec![
                (0, "li".to_string()),
                (0, "li".to_string()),
                (0, "li".to_string()),
            ]
        );
        // Repeating a parent repeats its subtree too.
        assert_eq!(
            elements("div*2>span"),
            vec![
                (0, "div".to_string()),
                (1, "span".to_string()),
                (0, "div".to_string()),
                (1, "span".to_string()),
            ]
        );
    }

    #[test]
    fn classes_and_ids() {
        assert_eq!(
            classes("div.foo.bar#id"),
            vec!["foo".to_string(), "bar".to_string()]
        );
        assert_eq!(ids("div.foo.bar#id"), vec!["id".to_string()]);
        assert!(classes("div").is_empty());
        assert!(ids("div").is_empty());
    }

    #[test]
    fn tag_name_default() {
        assert_eq!(tag_name("div.foo#bar"), "div");
        assert_eq!(tag_name(".foo"), "div");
        assert_eq!(tag_name("#bar"), "div");
        assert_eq!(tag_name("li*3"), "li");
    }

    #[test]
    fn expand_nested() {
        assert_eq!(
            expand("div>ul>li*2").unwrap(),
            "<div>\n    <ul>\n        <li />\n        <li />\n    </ul>\n</div>"
        );
    }

    #[test]
    fn expand_self_closing_with_attributes() {
        assert_eq!(
            expand("div.foo#bar").unwrap(),
            "<div id=\"bar\" class=\"foo\" />"
        );
        assert_eq!(
            expand("span.badge.primary").unwrap(),
            "<span class=\"badge primary\" />"
        );
    }

    #[test]
    fn expand_text_node() {
        assert_eq!(expand("p{Hello}").unwrap(), "<p>\n    Hello\n</p>");
    }

    #[test]
    fn error_trailing_greater() {
        assert_eq!(error_pos("div>"), Some(3));
        assert_eq!(error_pos("div+"), Some(3));
        assert_eq!(error_pos("p{unclosed"), Some(1));
    }

    #[test]
    fn error_none() {
        assert_eq!(error_pos("div>ul+li"), None);
        assert_eq!(error_pos("div.foo#bar"), None);
        assert_eq!(error_pos("p{text}"), None);
        assert_eq!(error_pos(""), None);
    }

    #[test]
    fn repeat_default() {
        assert_eq!(repeat("div"), 1);
        assert_eq!(repeat("li*3"), 3);
        assert_eq!(repeat("div>li*2"), 2);
    }

    #[test]
    fn summary_counts_elements_and_depth() {
        assert_eq!(summary("div>ul>li*2"), "4 element(s), max depth 2");
        assert_eq!(summary("div"), "1 element(s), max depth 0");
    }

    #[test]
    fn empty_abbreviation() {
        assert!(elements("").is_empty());
        assert_eq!(expand("").unwrap(), "");
        assert_eq!(summary(""), "0 element(s), max depth 0");
        assert_eq!(repeat(""), 1);
        assert_eq!(tag_name(""), "div");
    }
}
