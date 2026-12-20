//! Create a style from XML attributes (parity item RS-527).
//!
//! The layout editor lets the user select attributes of a view, move them into
//! a reusable `<style>` and replace them on the view with a `style` reference.
//! This module owns the pure text transformations behind that action:
//! parsing `name="value"` pairs out of a raw tag, rendering the style XML,
//! rewriting the tag, finding attributes two views already share and
//! summarizing the result.

/// Parse `name="value"` pairs from a raw view tag.
///
/// Document order is kept so the generated style lists items in the same
/// order the user sees them in the layout. Both quote styles are accepted
/// because layout files are hand-edited often enough to mix them.
pub fn parse_attributes(tag: &str) -> Vec<(String, String)> {
    parse_spans(tag)
        .into_iter()
        .map(|span| (span.name, span.value))
        .collect()
}

/// Render a `<style>` element with one `<item>` per attribute.
///
/// `parent` is omitted entirely when there is none; an empty `parent=""`
/// would change the resource's inheritance semantics. Values are written
/// verbatim because callers pass XML that was already valid in the tag.
pub fn style_xml(name: &str, parent: Option<&str>, attributes: &[(String, String)]) -> String {
    let mut xml = String::new();
    xml.push_str("<style name=\"");
    xml.push_str(name);
    xml.push('"');
    if let Some(parent) = parent {
        xml.push_str(" parent=\"");
        xml.push_str(parent);
        xml.push('"');
    }
    xml.push_str(">\n");

    for (attribute, value) in attributes {
        xml.push_str("    <item name=\"");
        xml.push_str(attribute);
        xml.push_str("\">");
        xml.push_str(value);
        xml.push_str("</item>\n");
    }

    xml.push_str("</style>");
    xml
}

/// Remove `moved` attributes from `tag` and reference the new style instead.
///
/// An existing `style` attribute is replaced in place so surrounding
/// attributes keep their position; otherwise the reference is appended.
/// Attributes are matched by name and value, so an attribute that merely
/// shares a name with a moved one is left alone. A string without an
/// element tag is returned unchanged.
pub fn replace_attributes(tag: &str, moved: &[(String, String)], style_name: &str) -> String {
    let Some((tag_name, attribute_text, self_closing)) = opening_tag(tag) else {
        return tag.to_string();
    };

    let mut out = String::new();
    out.push('<');
    out.push_str(tag_name);

    let mut style_written = false;
    for span in parse_spans(attribute_text) {
        if moved
            .iter()
            .any(|(name, value)| name == &span.name && value == &span.value)
        {
            continue;
        }

        if span.name == "style" {
            // Keep the first style attribute's position but never emit a
            // duplicate: a malformed tag must not gain two style references.
            if !style_written {
                write_style_attribute(&mut out, style_name);
                style_written = true;
            }
            continue;
        }

        out.push(' ');
        out.push_str(&span.name);
        out.push_str("=\"");
        out.push_str(&span.value);
        out.push('"');
    }

    if !style_written {
        write_style_attribute(&mut out, style_name);
    }

    out.push_str(if self_closing { " />" } else { ">" });
    out
}

/// Attributes that appear with the same name and value in both tags.
///
/// Sorted by name so the caller can show a stable list; duplicates are
/// collapsed because a style item only needs to be emitted once.
pub fn merge_identical(a: &str, b: &str) -> Vec<(String, String)> {
    let left = parse_attributes(a);
    let right = parse_attributes(b);

    let mut shared: Vec<(String, String)> = left
        .into_iter()
        .filter(|pair| right.contains(pair))
        .collect();
    shared.sort();
    shared.dedup();
    shared
}

/// Whether moving `moved` into a style kept every attribute of `tag`.
///
/// Rendering equality is approximated by attribute equality: the rewritten
/// tag's remaining attributes plus the style's items must cover the original
/// tag exactly (the generated `style` reference itself is ignored, and the old
/// style reference with it). This is the check behind "verify identical
/// rendering" before the user commits the move.
pub fn preserves_attributes(tag: &str, moved: &[(String, String)], rewritten: &str) -> bool {
    let without_style = |pairs: Vec<(String, String)>| -> Vec<(String, String)> {
        pairs
            .into_iter()
            .filter(|(name, _)| name != "style")
            .collect()
    };
    let mut original = without_style(parse_attributes(tag));
    let mut remaining = without_style(parse_attributes(rewritten));
    remaining.extend(moved.iter().cloned());
    original.sort();
    remaining.sort();
    original == remaining
}

/// One-line summary such as `Widget.App.Button: 3 attribute(s)`.
///
/// The name comes from the `<style>` element and the count from its
/// `<item>` children, so the line describes the style that was generated,
/// not the raw text length.
pub fn summary(style: &str) -> String {
    let count = count_item_tags(style);
    match style_element_name(style) {
        Some(name) => format!("{name}: {count} attribute(s)"),
        None => format!("{count} attribute(s)"),
    }
}

/// One parsed attribute of a view tag.
#[derive(Debug, Clone)]
struct AttributeSpan {
    name: String,
    value: String,
}

/// Scan `text` for quoted `name="value"` pairs.
///
/// The parser walks bytes instead of splitting on whitespace so values may
/// contain spaces, `=` or the other quote character.
fn parse_spans(text: &str) -> Vec<AttributeSpan> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut cursor = 0;

    while cursor < bytes.len() {
        // Skip punctuation, whitespace and the tag name itself.
        if !is_name_char(bytes[cursor]) {
            cursor += 1;
            continue;
        }

        let name_start = cursor;
        while cursor < bytes.len() && is_name_char(bytes[cursor]) {
            cursor += 1;
        }
        let name = &text[name_start..cursor];

        // XML allows whitespace around the '='.
        let mut after_name = cursor;
        while after_name < bytes.len() && bytes[after_name].is_ascii_whitespace() {
            after_name += 1;
        }
        if after_name >= bytes.len() || bytes[after_name] != b'=' {
            cursor = after_name;
            continue;
        }

        after_name += 1;
        while after_name < bytes.len() && bytes[after_name].is_ascii_whitespace() {
            after_name += 1;
        }
        let quote = match bytes.get(after_name) {
            Some(&byte) if byte == b'"' || byte == b'\'' => byte,
            // Unquoted values are not part of the XML shape a layout tag uses.
            _ => {
                cursor = after_name;
                continue;
            }
        };

        let value_start = after_name + 1;
        let mut value_end = value_start;
        while value_end < bytes.len() && bytes[value_end] != quote {
            value_end += 1;
        }

        // An unterminated value consumes the rest of the input.
        let end = if value_end < bytes.len() {
            value_end + 1
        } else {
            bytes.len()
        };

        spans.push(AttributeSpan {
            name: name.to_string(),
            value: text[value_start..value_end].to_string(),
        });

        cursor = end;
    }

    spans
}

/// Split a raw tag into its element name, attribute text and self-closing flag.
///
/// Returns `None` when the input has no complete opening tag, which is how
/// empty or already-broken snippets are passed through untouched.
fn opening_tag(text: &str) -> Option<(&str, &str, bool)> {
    let start = text.find('<')?;
    let rest = &text[start + 1..];

    let name_len = rest
        .bytes()
        .take_while(|&byte| is_name_char(byte))
        .count();
    if name_len == 0 {
        return None;
    }
    let tag_name = &rest[..name_len];
    let after_name = &rest[name_len..];

    // Find the '>' that closes the opening tag, ignoring quoted values that
    // may legally contain '>'.
    let mut quote = None;
    let mut end = None;
    for (index, &byte) in after_name.as_bytes().iter().enumerate() {
        match quote {
            Some(open) => {
                if byte == open {
                    quote = None;
                }
            }
            None => match byte {
                b'"' | b'\'' => quote = Some(byte),
                b'>' => {
                    end = Some(index);
                    break;
                }
                _ => {}
            },
        }
    }

    let end = end?;
    let attribute_text = &after_name[..end];
    let self_closing = attribute_text.trim_end().ends_with('/');
    Some((tag_name, attribute_text, self_closing))
}

/// Append ` style="@style/<name>"` to a tag being rebuilt.
fn write_style_attribute(out: &mut String, style_name: &str) {
    out.push_str(" style=\"@style/");
    out.push_str(style_name);
    out.push('"');
}

/// Name attribute of the first `<style>` element, if any.
fn style_element_name(style: &str) -> Option<String> {
    let mut offset = 0;
    while let Some(index) = style[offset..].find('<') {
        let start = offset + index;
        if let Some((tag_name, attributes, _)) = opening_tag(&style[start..]) {
            if tag_name == "style" {
                return parse_spans(attributes)
                    .into_iter()
                    .find(|span| span.name == "name")
                    .map(|span| span.value);
            }
        }
        offset = start + 1;
    }
    None
}

/// Count real `<item` elements, skipping text such as `<items>`.
fn count_item_tags(style: &str) -> usize {
    let mut count = 0;
    let mut offset = 0;
    while let Some(index) = style[offset..].find("<item") {
        let after_name = offset + index + "<item".len();
        let boundary = style[after_name..].chars().next();
        if matches!(boundary, Some(character) if character.is_whitespace() || character == '>' || character == '/')
        {
            count += 1;
        }
        offset = after_name;
    }
    count
}

/// Bytes that may appear in an attribute or element name.
fn is_name_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'_' | b'-' | b'.')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attrs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn parse_tag_attributes_keeps_order() {
        let parsed = parse_attributes(
            r#"<Button android:id="@+id/btn" android:text="Hello" app:visible="true" />"#,
        );

        assert_eq!(
            parsed,
            attrs(&[
                ("android:id", "@+id/btn"),
                ("android:text", "Hello"),
                ("app:visible", "true"),
            ])
        );
    }

    #[test]
    fn parse_quoted_values() {
        let parsed =
            parse_attributes(r#"<TextView android:text="hello world" android:hint='single quoted' />"#);

        assert_eq!(
            parsed,
            attrs(&[
                ("android:text", "hello world"),
                ("android:hint", "single quoted"),
            ])
        );
    }

    #[test]
    fn style_xml_with_parent() {
        let xml = style_xml(
            "Widget.App.Button",
            Some("Widget.Material.Button"),
            &attrs(&[
                ("android:textColor", "#FFFFFF"),
                ("android:padding", "8dp"),
            ]),
        );

        assert_eq!(
            xml,
            "<style name=\"Widget.App.Button\" parent=\"Widget.Material.Button\">\n    <item name=\"android:textColor\">#FFFFFF</item>\n    <item name=\"android:padding\">8dp</item>\n</style>"
        );
    }

    #[test]
    fn style_xml_without_parent() {
        let xml = style_xml("Widget.App.Card", None, &attrs(&[("android:padding", "4dp")]));

        assert_eq!(
            xml,
            "<style name=\"Widget.App.Card\">\n    <item name=\"android:padding\">4dp</item>\n</style>"
        );
    }

    #[test]
    fn replace_removes_and_adds_style() {
        let tag = r#"<Button android:id="@+id/btn" android:text="Hello" android:padding="8dp" />"#;
        let moved = attrs(&[("android:text", "Hello"), ("android:padding", "8dp")]);

        assert_eq!(
            replace_attributes(tag, &moved, "Widget.App.Button"),
            r#"<Button android:id="@+id/btn" style="@style/Widget.App.Button" />"#
        );
    }

    #[test]
    fn replace_existing_style() {
        let tag = r#"<Button style="@style/Old" android:id="@+id/btn" />"#;

        assert_eq!(
            replace_attributes(tag, &[], "Widget.App.Button"),
            r#"<Button style="@style/Widget.App.Button" android:id="@+id/btn" />"#
        );
    }

    #[test]
    fn merge_identical_attributes() {
        let merged = merge_identical(
            r#"<Button android:id="@+id/btn" android:text="Hi" />"#,
            r#"<TextView android:text="Bye" android:id="@+id/btn" />"#,
        );

        assert_eq!(merged, attrs(&[("android:id", "@+id/btn")]));
    }

    #[test]
    fn merge_none_when_nothing_is_shared() {
        let merged = merge_identical(
            r#"<Button android:text="Hi" />"#,
            r#"<Button android:id="@+id/btn" />"#,
        );

        assert!(merged.is_empty());
    }

    #[test]
    fn summary_reports_style_name_and_count() {
        let xml = style_xml(
            "Widget.App.Button",
            None,
            &attrs(&[
                ("android:textColor", "#FFFFFF"),
                ("android:padding", "8dp"),
                ("android:textSize", "14sp"),
            ]),
        );

        assert_eq!(summary(&xml), "Widget.App.Button: 3 attribute(s)");
    }

    #[test]
    fn empty_inputs_stay_empty() {
        assert!(parse_attributes("").is_empty());
        assert!(merge_identical("", "").is_empty());
        assert_eq!(replace_attributes("", &[], "Widget.App.Button"), "");
        assert_eq!(summary(""), "0 attribute(s)");
    }

    #[test]
    fn moved_attributes_preserve_the_view() {
        let tag = r#"<Button android:id="@+id/btn" android:text="Hello" android:padding="8dp" />"#;
        let moved = attrs(&[("android:text", "Hello"), ("android:padding", "8dp")]);
        let rewritten = replace_attributes(tag, &moved, "Widget.App.Button");
        assert!(preserves_attributes(tag, &moved, &rewritten));
        // Dropping one moved attribute changes the result.
        assert!(!preserves_attributes(tag, &moved[..1], &rewritten));
        // A replaced style reference is not an attribute loss.
        let styled = r#"<Button style="@style/Old" android:text="Hi" />"#;
        let moved = attrs(&[("android:text", "Hi")]);
        let rewritten = replace_attributes(styled, &moved, "Widget.App.New");
        assert!(preserves_attributes(styled, &moved, &rewritten));
    }
}
