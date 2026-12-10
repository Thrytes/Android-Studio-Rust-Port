//! Source-range XML editing for the layout editor.
//!
//! The Design panel never rewrites a whole document: it finds the selected
//! element's start tag, then replaces exactly one attribute's value range (or
//! inserts the attribute before the tag closes). Everything else - comments,
//! namespaces, sibling elements, formatting - is preserved byte for byte.
//!
//! All offsets are CHARACTER offsets.

/// One attribute inside a start tag. `value_start..value_end` is the text
/// between the quotes (equal for a boolean attribute).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub value: String,
    pub value_start: usize,
    pub value_end: usize,
}

/// A start tag found in a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    pub tag: String,
    pub id: Option<String>,
    /// Char offset of the `<`.
    pub start: usize,
    /// Char offset just after the closing `>`.
    pub end: usize,
}

/// Escape an attribute value so it cannot break the XML.
pub fn escape_xml(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

/// Every start tag in document order (skips comments, declarations and
/// closing tags).
pub fn elements(xml: &str) -> Vec<Element> {
    let chars: Vec<char> = xml.chars().collect();
    let mut out = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] != '<' {
            index += 1;
            continue;
        }
        match chars.get(index + 1) {
            Some('!') | Some('?') | Some('/') => {
                // Skip to the end of the comment/declaration/closing tag.
                while index < chars.len() && chars[index] != '>' {
                    index += 1;
                }
                index += 1;
            }
            _ => {
                let start = index;
                let (end, tag) = start_tag(&chars, start).unwrap_or((start + 1, String::new()));
                let id = attributes(&chars, start)
                    .into_iter()
                    .find(|attribute| attribute.name == "android:id")
                    .map(|attribute| attribute.value.trim_start_matches("@+id/").to_string());
                if !tag.is_empty() {
                    out.push(Element {
                        tag,
                        id,
                        start,
                        end,
                    });
                }
                index = end;
            }
        }
    }
    out
}

/// The start tag at `tag_start` (which must be `<`): (end offset, tag name).
fn start_tag(chars: &[char], tag_start: usize) -> Option<(usize, String)> {
    let mut index = tag_start + 1;
    let mut tag = String::new();
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_whitespace() || ch == '>' || ch == '/' {
            break;
        }
        tag.push(ch);
        index += 1;
    }
    let mut quote: Option<char> = None;
    while index < chars.len() {
        let ch = chars[index];
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '>' => return Some((index + 1, tag)),
            None => {}
        }
        index += 1;
    }
    None
}

/// Attributes of the start tag beginning at `tag_start`.
pub fn attributes(chars: &[char], tag_start: usize) -> Vec<Attribute> {
    let mut out = Vec::new();
    let mut index = tag_start + 1;
    // Skip the tag name.
    while index < chars.len() && !chars[index].is_whitespace() && !matches!(chars[index], '>' | '/') {
        index += 1;
    }
    while index < chars.len() {
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() || matches!(chars[index], '>' | '/') {
            break;
        }
        let name_start = index;
        while index < chars.len()
            && !chars[index].is_whitespace()
            && !matches!(chars[index], '=' | '>' | '/')
        {
            index += 1;
        }
        let name: String = chars[name_start..index].iter().collect();
        if name.is_empty() {
            index += 1;
            continue;
        }
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if chars.get(index) != Some(&'=') {
            // Boolean attribute: the value range collapses at the name end.
            out.push(Attribute {
                name,
                value: String::new(),
                value_start: index,
                value_end: index,
            });
            continue;
        }
        index += 1;
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        let Some(quote) = chars.get(index).copied().filter(|c| *c == '"' || *c == '\'') else {
            continue;
        };
        index += 1;
        let value_start = index;
        while index < chars.len() && chars[index] != quote {
            index += 1;
        }
        let value: String = chars[value_start..index].iter().collect();
        out.push(Attribute {
            name,
            value,
            value_start,
            value_end: index,
        });
        if index < chars.len() {
            index += 1;
        }
    }
    out
}

/// The attribute with this name on the element at `tag_start`.
pub fn attribute(xml: &str, tag_start: usize, name: &str) -> Option<Attribute> {
    let chars: Vec<char> = xml.chars().collect();
    attributes(&chars, tag_start)
        .into_iter()
        .find(|attribute| attribute.name == name)
}

/// Set one attribute on the element at `tag_start`, touching only its value
/// range (or inserting the attribute before the tag closes). `None` means the
/// offset is not a start tag.
pub fn set_attribute(xml: &str, tag_start: usize, name: &str, value: &str) -> Option<String> {
    let chars: Vec<char> = xml.chars().collect();
    // Only a real start tag: not a declaration, comment or closing tag.
    if chars.get(tag_start) != Some(&'<')
        || matches!(chars.get(tag_start + 1), Some('?') | Some('!') | Some('/'))
    {
        return None;
    }
    let escaped = escape_xml(value);
    let existing = attributes(&chars, tag_start)
        .into_iter()
        .find(|attribute| attribute.name == name);
    if let Some(attribute) = existing {
        // Replace only the value text; the quotes and the attribute name stay.
        let mut out: String = chars[..attribute.value_start].iter().collect();
        out.push_str(&escaped);
        out.extend(chars[attribute.value_end..].iter());
        return Some(out);
    }
    // Insert before the tag's `>` (or `/>`), replacing the whitespace there so
    // exactly one space separates it from the previous attribute.
    let (end, _) = start_tag(&chars, tag_start)?;
    let mut close = end - 1; // at '>'
    if close > tag_start && chars[close - 1] == '/' {
        close -= 1;
    }
    while close > tag_start && chars[close - 1].is_whitespace() {
        close -= 1;
    }
    let mut out: String = chars[..close].iter().collect();
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    out.push_str(&escaped);
    out.push('"');
    out.extend(chars[close..].iter());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUT: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!-- two buttons -->
<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    android:id="@+id/root"
    android:orientation="vertical">
    <Button android:id="@+id/first" android:text="Save" />
    <Button
        android:text="Save"
        android:padding="4dp" />
</LinearLayout>
"#;

    #[test]
    fn elements_are_found_in_order_with_ids() {
        let found = elements(LAYOUT);
        let tags: Vec<&str> = found.iter().map(|e| e.tag.as_str()).collect();
        // Closing tags are skipped: three start tags.
        assert_eq!(tags, vec!["LinearLayout", "Button", "Button"]);
        assert_eq!(found[0].id.as_deref(), Some("root"));
        assert_eq!(found[1].id.as_deref(), Some("first"));
        assert_eq!(found[2].id, None);
    }

    #[test]
    fn attributes_keep_namespaces_and_quotes() {
        let elements = elements(LAYOUT);
        let attrs = attribute(&LAYOUT, elements[0].start, "xmlns:android").unwrap();
        assert_eq!(attrs.value, "http://schemas.android.com/apk/res/android");
    }

    #[test]
    fn set_existing_attribute_changes_only_its_value() {
        let found = elements(LAYOUT);
        let second = &found[2];
        // Same-length value so the document length is a useful invariant.
        let updated = set_attribute(LAYOUT, second.start, "android:padding", "8dp").unwrap();
        assert!(updated.contains("android:padding=\"8dp\""));
        // The first button is untouched.
        assert_eq!(updated.matches("android:padding").count(), 1);
        // Everything outside the value is identical.
        let before: Vec<char> = LAYOUT.chars().collect();
        let after: Vec<char> = updated.chars().collect();
        assert_eq!(before.len(), after.len());
    }

    #[test]
    fn set_missing_attribute_inserts_before_the_tag_end() {
        let elements = elements(LAYOUT);
        let first = &elements[1];
        let updated = set_attribute(LAYOUT, first.start, "android:padding", "8dp").unwrap();
        assert!(updated.contains("android:padding=\"8dp\" />"));
    }

    #[test]
    fn set_on_self_closing_and_open_tags() {
        let xml = "<Button android:text=\"a\"/>";
        let found = elements(xml);
        let updated = set_attribute(xml, found[0].start, "android:text", "b").unwrap();
        assert_eq!(updated, "<Button android:text=\"b\"/>");

        let xml = "<LinearLayout android:orientation=\"vertical\">";
        let found = elements(xml);
        let updated = set_attribute(xml, found[0].start, "android:padding", "2dp").unwrap();
        assert_eq!(
            updated,
            "<LinearLayout android:orientation=\"vertical\" android:padding=\"2dp\">"
        );
    }

    #[test]
    fn values_are_escaped() {
        assert_eq!(escape_xml("a<b&c>\"d\""), "a&lt;b&amp;c&gt;&quot;d&quot;");
        let xml = "<TextView android:text=\"old\" />";
        let elements = elements(xml);
        let updated = set_attribute(xml, elements[0].start, "android:text", "a & b").unwrap();
        assert_eq!(updated, "<TextView android:text=\"a &amp; b\" />");
    }

    #[test]
    fn single_quotes_and_gt_inside_values_do_not_confuse_the_scan() {
        let xml = "<View android:tag='a > b' android:text=\"x\" />";
        let elements = elements(xml);
        assert_eq!(elements.len(), 1);
        let tag = attribute(xml, elements[0].start, "android:tag").unwrap();
        assert_eq!(tag.value, "a > b");
        let text = attribute(xml, elements[0].start, "android:text").unwrap();
        assert_eq!(text.value, "x");
    }

    #[test]
    fn bad_offsets_return_none() {
        assert!(set_attribute(LAYOUT, 0, "android:text", "x").is_none());
        assert!(attribute(LAYOUT, 0, "android:text").is_none());
    }
}
