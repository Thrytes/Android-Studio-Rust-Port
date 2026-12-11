//! Navigation of Android styles and themes in `values/styles.xml`.
//!
//! A style is `<style name="X" parent="Y">` with nested `<item name="a">b</item>`
//! entries. Android also infers a parent from a dotted name
//! (`Theme.AppCompat.Light` inherits `Theme.AppCompat`) unless the element names
//! one explicitly. Parsing is deliberately tolerant: unknown tags are skipped,
//! single and double quotes are accepted, and malformed input never panics.

/// One `<style>` element and the items declared directly inside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Style {
    pub name: String,
    pub parent: Option<String>,
    pub items: Vec<(String, String)>,
}

/// Inheritance depth cap. Real theme hierarchies are shallow; a malformed file
/// with a cycle must not keep `resolve_chain` looping forever.
const MAX_CHAIN: usize = 32;

/// A tag as read from the document, before any element-specific handling.
struct Tag {
    name: String,
    closing: bool,
    self_closing: bool,
    attrs: Vec<(String, String)>,
}

/// Parse every `<style>` in `xml`, in document order.
///
/// `parent` holds the effective parent: the explicit `parent` attribute when
/// present, otherwise the dotted-name prefix. Items keep their document order
/// and their text is trimmed.
pub fn parse_styles(xml: &str) -> Vec<Style> {
    let chars: Vec<char> = xml.chars().collect();
    let mut styles = Vec::new();
    let mut open = Vec::new();
    let mut pending: Option<(usize, String, String)> = None;
    let mut pos = 0;

    while pos < chars.len() {
        let Some(offset) = chars[pos..].iter().position(|&ch| ch == '<') else {
            // Trailing text still belongs to an item left open at EOF.
            if let Some((_, _, value)) = pending.as_mut() {
                value.extend(chars[pos..].iter().copied());
            }
            break;
        };
        let start = pos + offset;
        if let Some((_, _, value)) = pending.as_mut() {
            value.extend(chars[pos..start].iter().copied());
        }

        if has_at(&chars, start, "<!--") {
            pos = find_sub(&chars, start + 4, "-->").map_or(chars.len(), |end| end + 3);
            continue;
        }
        if has_at(&chars, start, "<![CDATA[") {
            // CDATA is text, not markup: hand it to the item being read.
            let content_start = start + "<![CDATA[".len();
            match find_sub(&chars, content_start, "]]>") {
                Some(end) => {
                    if let Some((_, _, value)) = pending.as_mut() {
                        value.extend(chars[content_start..end].iter().copied());
                    }
                    pos = end + 3;
                }
                None => {
                    if let Some((_, _, value)) = pending.as_mut() {
                        value.extend(chars[content_start..].iter().copied());
                    }
                    pos = chars.len();
                }
            }
            continue;
        }
        if has_at(&chars, start, "<?") {
            pos = find_sub(&chars, start + 2, "?>").map_or(chars.len(), |end| end + 2);
            continue;
        }
        if has_at(&chars, start, "<!") {
            // DOCTYPE and other declarations: skip to their closing '>'.
            pos = find_char(&chars, start, '>').map_or(chars.len(), |end| end + 1);
            continue;
        }

        let Some((tag, end)) = parse_tag(&chars, start) else {
            // Not a tag we understand; treat '<' as text and keep scanning.
            pos = start + 1;
            continue;
        };
        apply_tag(&mut styles, &mut open, &mut pending, tag);
        pos = end;
    }

    // An item whose closing tag is missing still carries useful text.
    finish_item(&mut styles, &mut pending);
    styles
}

/// The named style followed by its ancestors, nearest first.
///
/// Stops when a name repeats (a cycle) or after [`MAX_CHAIN`] entries, so a
/// broken parent chain can never hang navigation.
pub fn resolve_chain<'a>(styles: &'a [Style], name: &str) -> Vec<&'a Style> {
    let mut chain = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    let mut current = name;

    for _ in 0..MAX_CHAIN {
        if seen.contains(&current) {
            break;
        }
        let Some(style) = styles.iter().find(|style| style.name == current) else {
            break;
        };
        seen.push(current);
        chain.push(style);
        match style.parent.as_deref() {
            Some(parent) if !parent.is_empty() => current = parent,
            _ => break,
        }
    }

    chain
}

/// Items visible on `name`, with nearer styles overriding farther ones.
///
/// The chain is walked child first, so a key keeps the position where it was
/// first seen and the value from the closest style that defines it.
pub fn resolved_items(styles: &[Style], name: &str) -> Vec<(String, String)> {
    let mut items: Vec<(String, String)> = Vec::new();
    for style in resolve_chain(styles, name) {
        for (key, value) in &style.items {
            if !items.iter().any(|(seen, _)| seen == key) {
                items.push((key.clone(), value.clone()));
            }
        }
    }
    items
}

/// Dispatch one parsed tag to the style/item state machine.
fn apply_tag(
    styles: &mut Vec<Style>,
    open: &mut Vec<usize>,
    pending: &mut Option<(usize, String, String)>,
    tag: Tag,
) {
    match (tag.name.as_str(), tag.closing) {
        ("style", false) => {
            let name = attr(&tag.attrs, "name").unwrap_or("").trim().to_string();
            if name.is_empty() {
                return;
            }
            let parent = effective_parent(&name, &tag.attrs);
            styles.push(Style {
                name,
                parent,
                items: Vec::new(),
            });
            if !tag.self_closing {
                open.push(styles.len() - 1);
            }
        }
        ("style", true) => {
            finish_item(styles, pending);
            open.pop();
        }
        ("item", false) => {
            let Some(&index) = open.last() else {
                return;
            };
            let name = attr(&tag.attrs, "name").unwrap_or("").trim().to_string();
            if tag.self_closing {
                if let Some(style) = styles.get_mut(index) {
                    style.items.push((name, String::new()));
                }
            } else {
                // Close an unterminated previous item before starting another.
                finish_item(styles, pending);
                *pending = Some((index, name, String::new()));
            }
        }
        ("item", true) => finish_item(styles, pending),
        _ => {}
    }
}

/// Store the item currently being read, if any.
fn finish_item(styles: &mut [Style], pending: &mut Option<(usize, String, String)>) {
    let Some((index, name, value)) = pending.take() else {
        return;
    };
    if let Some(style) = styles.get_mut(index) {
        style.items.push((name, value.trim().to_string()));
    }
}

/// Explicit parent wins; a dotted name supplies one only when none is named.
///
/// An explicitly empty `parent=""` also suppresses the dotted-name parent:
/// Android uses it to cut inheritance on purpose.
fn effective_parent(name: &str, attrs: &[(String, String)]) -> Option<String> {
    match attr(attrs, "parent") {
        Some(parent) => {
            let parent = parent.trim();
            if parent.is_empty() {
                None
            } else {
                Some(parent.to_string())
            }
        }
        None => implicit_parent(name),
    }
}

/// `Theme.AppCompat.Light` -> `Theme.AppCompat`.
fn implicit_parent(name: &str) -> Option<String> {
    let dot = name.rfind('.')?;
    if dot == 0 {
        None
    } else {
        Some(name[..dot].to_string())
    }
}

/// First attribute with `name`.
fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// Parse a start or end tag beginning at `start` (the '<').
///
/// Returns the tag and the index just past its '>'. An unterminated tag is
/// returned as-is with the end of input as its end, so scanning terminates.
fn parse_tag(chars: &[char], start: usize) -> Option<(Tag, usize)> {
    let mut index = start + 1;
    let closing = chars.get(index) == Some(&'/');
    if closing {
        index += 1;
    }

    let name_start = index;
    while let Some(&ch) = chars.get(index) {
        if ch.is_whitespace() || ch == '>' || ch == '/' {
            break;
        }
        index += 1;
    }
    let name: String = chars[name_start..index].iter().collect();
    if name.is_empty() {
        return None;
    }

    let mut attrs = Vec::new();
    let mut self_closing = false;
    loop {
        while chars.get(index).map_or(false, |ch| ch.is_whitespace()) {
            index += 1;
        }
        match chars.get(index) {
            None => break,
            Some('>') => {
                index += 1;
                break;
            }
            Some('/') => {
                self_closing = true;
                index += 1;
            }
            Some(_) => {
                let key_start = index;
                while let Some(&ch) = chars.get(index) {
                    if ch.is_whitespace() || ch == '=' || ch == '>' || ch == '/' {
                        break;
                    }
                    index += 1;
                }
                let key: String = chars[key_start..index].iter().collect();
                while chars.get(index).map_or(false, |ch| ch.is_whitespace()) {
                    index += 1;
                }
                if chars.get(index) == Some(&'=') {
                    index += 1;
                    while chars.get(index).map_or(false, |ch| ch.is_whitespace()) {
                        index += 1;
                    }
                    let value = read_attr_value(chars, &mut index);
                    attrs.push((key, value));
                } else if !key.is_empty() {
                    // Boolean attribute such as `focusable`.
                    attrs.push((key, String::new()));
                }
            }
        }
    }

    Some((
        Tag {
            name,
            closing,
            self_closing,
            attrs,
        },
        index,
    ))
}

/// Read one attribute value, quoted with `"`/`'` or bare.
fn read_attr_value(chars: &[char], index: &mut usize) -> String {
    match chars.get(*index) {
        Some(&quote) if quote == '"' || quote == '\'' => {
            *index += 1;
            let value_start = *index;
            while let Some(&ch) = chars.get(*index) {
                if ch == quote {
                    break;
                }
                *index += 1;
            }
            let value: String = chars[value_start..*index].iter().collect();
            if chars.get(*index).is_some() {
                *index += 1; // closing quote
            }
            value
        }
        Some(_) => {
            let value_start = *index;
            while let Some(&ch) = chars.get(*index) {
                if ch.is_whitespace() || ch == '>' || ch == '/' {
                    break;
                }
                *index += 1;
            }
            chars[value_start..*index].iter().collect()
        }
        None => String::new(),
    }
}

/// True when `text` occurs in `chars` at `at`.
fn has_at(chars: &[char], at: usize, text: &str) -> bool {
    text.chars()
        .enumerate()
        .all(|(offset, ch)| chars.get(at + offset) == Some(&ch))
}

/// Index of the first occurrence of `needle` at or after `from`.
fn find_sub(chars: &[char], from: usize, needle: &str) -> Option<usize> {
    if from > chars.len() {
        return None;
    }
    (from..chars.len()).find(|&index| has_at(chars, index, needle))
}

/// Index of the first `needle` character at or after `from`.
fn find_char(chars: &[char], from: usize, needle: char) -> Option<usize> {
    if from >= chars.len() {
        return None;
    }
    (from..chars.len()).find(|&index| chars.get(index) == Some(&needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_two_styles_with_parent_and_items() {
        let styles = parse_styles(
            r#"
            <resources>
                <style name="Base">
                    <item name="android:textSize">14sp</item>
                </style>
                <style name="Child" parent="Base">
                    <item name="android:textSize">16sp</item>
                </style>
            </resources>
            "#,
        );
        assert_eq!(styles.len(), 2);
        assert_eq!(styles[0].name, "Base");
        assert_eq!(styles[0].parent, None);
        assert_eq!(
            styles[0].items,
            vec![("android:textSize".to_string(), "14sp".to_string())]
        );
        assert_eq!(styles[1].name, "Child");
        assert_eq!(styles[1].parent.as_deref(), Some("Base"));
        assert_eq!(
            styles[1].items,
            vec![("android:textSize".to_string(), "16sp".to_string())]
        );
    }

    #[test]
    fn dotted_name_gives_implicit_parent() {
        let styles = parse_styles(
            r#"<style name="Theme.AppCompat.Light"><item name="a">b</item></style>"#,
        );
        assert_eq!(styles.len(), 1);
        assert_eq!(styles[0].parent.as_deref(), Some("Theme.AppCompat"));
    }

    #[test]
    fn explicit_parent_wins_over_dotted_name() {
        let styles = parse_styles(
            r#"<style name="Theme.AppCompat.Light" parent="Base"><item name="a">b</item></style>"#,
        );
        assert_eq!(styles[0].parent.as_deref(), Some("Base"));
    }

    #[test]
    fn cycle_a_to_b_to_a_stops() {
        let styles = parse_styles(
            r#"
            <style name="A" parent="B" />
            <style name="B" parent="A" />
            "#,
        );
        let chain = resolve_chain(&styles, "A");
        let names: Vec<&str> = chain.iter().map(|style| style.name.as_str()).collect();
        assert_eq!(names, vec!["A", "B"]);
    }

    #[test]
    fn resolved_items_override_parents() {
        let styles = parse_styles(
            r#"
            <style name="Base">
                <item name="one">base1</item>
                <item name="two">base2</item>
            </style>
            <style name="Child" parent="Base">
                <item name="two">child2</item>
                <item name="three">child3</item>
            </style>
            "#,
        );
        assert_eq!(
            resolved_items(&styles, "Child"),
            vec![
                ("two".to_string(), "child2".to_string()),
                ("three".to_string(), "child3".to_string()),
                ("one".to_string(), "base1".to_string()),
            ]
        );
    }

    #[test]
    fn missing_style_resolves_empty() {
        let styles = parse_styles(r#"<style name="A" />"#);
        assert!(resolve_chain(&styles, "Missing").is_empty());
        assert!(resolved_items(&styles, "Missing").is_empty());
    }

    #[test]
    fn single_quotes_and_whitespace_are_tolerated() {
        let styles = parse_styles(
            "<style   name = 'Standalone' >\n  <item name = 'android:color' > #fff </item>\n</style>",
        );
        assert_eq!(styles.len(), 1);
        assert_eq!(styles[0].name, "Standalone");
        assert_eq!(
            styles[0].items,
            vec![("android:color".to_string(), "#fff".to_string())]
        );
    }
}
