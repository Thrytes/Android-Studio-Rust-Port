//! Readable preview of a packaged XML entry (RS-339).
//!
//! The APK analyzer lists compiled resources as binary XML. `aapt2 dump
//! xmltree` turns one entry into a textual tree, and this module extracts the
//! element/attribute pairs from that dump so the dialog can show a readable
//! form instead of raw bytes. Binary input is detected so the caller can ask
//! for a dump instead of printing mojibake.
//!
//! Everything is std only and free of crate references.

/// Extract `(element, attribute)` pairs from an `aapt2 dump xmltree` text.
///
/// Each attribute is rendered as `name=value` and belongs to the element that
/// precedes it. Elements without attributes contribute one pair with an empty
/// attribute so they are not lost from the preview. Namespace declarations and
/// comments are skipped; an attribute before any element is kept under a
/// synthetic `(root)` element instead of being dropped.
pub fn parse_axml_text(text: &str) -> Vec<(String, String)> {
    let mut elements: Vec<(String, Vec<String>)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("E: ") {
            elements.push((element_name(rest).to_string(), Vec::new()));
        } else if let Some(rest) = line.strip_prefix("A: ") {
            if let Some((name, value)) = attribute(rest) {
                let attribute = format!("{name}={value}");
                match elements.last_mut() {
                    Some((_, attributes)) => attributes.push(attribute),
                    None => elements.push(("(root)".to_string(), vec![attribute])),
                }
            }
        }
    }

    // Flatten after collecting so an element with no attributes still keeps
    // its place in document order.
    let mut result = Vec::new();
    for (element, attributes) in elements {
        if attributes.is_empty() {
            result.push((element, String::new()));
        } else {
            for attribute in attributes {
                result.push((element.clone(), attribute));
            }
        }
    }
    result
}

/// Render parsed pairs as an indented, readable tree.
///
/// Consecutive pairs for the same element share one header. The flat pair
/// list cannot represent nesting, so sibling and nested elements with the
/// same name appear once per run rather than as a tree.
pub fn readable(entry: &[(String, String)]) -> String {
    let mut lines = Vec::new();
    let mut current: Option<&str> = None;
    for (element, attribute) in entry {
        if current != Some(element.as_str()) {
            lines.push(element.clone());
            current = Some(element);
        }
        if !attribute.is_empty() {
            lines.push(format!("  {attribute}"));
        }
    }
    lines.join("\n")
}

/// Whether `text` looks like compiled binary XML rather than a text dump.
///
/// Binary Android XML starts with the `RES_XML` chunk header `03 00 08 00`.
/// A string decoded lossily from binary data is also recognised by NULs,
/// non-printing control characters, or the replacement character.
pub fn is_binary(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() >= 4 && bytes[..4] == [0x03, 0x00, 0x08, 0x00] {
        return true;
    }
    text.chars().any(|character| {
        character == '\u{0}'
            || character == '\u{FFFD}'
            || (character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
    })
}

/// What the analyzer dialog shows for one packaged XML entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preview {
    /// Compiled binary XML: the caller must run `aapt2 dump xmltree` first.
    Binary,
    /// Text dump parsed into pairs, a readable tree and a summary line.
    Readable {
        pairs: Vec<(String, String)>,
        tree: String,
        summary: String,
    },
}

/// Build the preview for one entry.
///
/// Binary input is detected before parsing so mojibake is never shown as if
/// it were a tree.
pub fn preview(text: &str) -> Preview {
    if is_binary(text) {
        return Preview::Binary;
    }
    let pairs = parse_axml_text(text);
    Preview::Readable {
        tree: readable(&pairs),
        summary: summary(&pairs),
        pairs,
    }
}

/// One-line description of a parsed entry for the analyzer header.
pub fn summary(entry: &[(String, String)]) -> String {
    if entry.is_empty() {
        return "empty XML entry".to_string();
    }
    let mut elements: Vec<&str> = Vec::new();
    let mut attributes = 0;
    for (element, attribute) in entry {
        if !elements.contains(&element.as_str()) {
            elements.push(element);
        }
        if !attribute.is_empty() {
            attributes += 1;
        }
    }
    format!(
        "{} element(s), {} attribute(s): {}",
        elements.len(),
        attributes,
        elements.join(", ")
    )
}

/// Element name from the text after `E: `, before its `(line=...)` suffix.
fn element_name(text: &str) -> &str {
    let end = text
        .find(|character: char| character.is_whitespace() || character == '(')
        .unwrap_or(text.len());
    &text[..end]
}

/// Split one `A: ` line into its attribute name and readable value.
fn attribute(text: &str) -> Option<(String, String)> {
    let (raw_name, raw_value) = text.split_once('=')?;
    // aapt2 appends the compiled resource id in parentheses: `android:text(0x0101)`.
    let name = raw_name.split('(').next().unwrap_or(raw_name).trim();
    if name.is_empty() {
        return None;
    }
    Some((name.to_string(), clean_value(raw_value.trim())))
}

/// Turn aapt2's compiled value syntax into the text a user can read.
fn clean_value(value: &str) -> String {
    // `(Raw: "...")` carries the original source text; prefer it over the
    // compiled representation printed in front of it.
    if let Some(raw) = raw_text(value) {
        return raw;
    }
    if let Some(rest) = value.strip_prefix('(') {
        if let Some((kind, data)) = rest.split_once(')') {
            return typed_value(kind.trim(), data.trim());
        }
    }
    unquote(value).to_string()
}

/// Decode a `(type 0xNN)DATA` payload.
fn typed_value(kind: &str, data: &str) -> String {
    let code = kind
        .strip_prefix("type ")
        .and_then(|hex| u8::from_str_radix(hex.trim().trim_start_matches("0x"), 16).ok());
    match code {
        // TYPE_INT_DEC: aapt2 prints the payload in hex.
        Some(0x10) => integer(data)
            .map(|value| value.to_string())
            .unwrap_or_else(|| data.to_string()),
        // TYPE_INT_BOOLEAN.
        Some(0x12) => {
            if integer(data).unwrap_or(0) == 0 {
                "false".to_string()
            } else {
                "true".to_string()
            }
        }
        // TYPE_STRING and references are already resolved to readable text.
        _ => data.to_string(),
    }
}

/// Parse a decimal or `0x`-prefixed integer payload.
fn integer(text: &str) -> Option<i64> {
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => i64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

/// The quoted text after aapt2's `(Raw: ...)` marker.
fn raw_text(value: &str) -> Option<String> {
    let at = value.find("(Raw:")?;
    quoted(value[at + 5..].trim_start())
}

/// Read one double-quoted string, honouring backslash escapes.
fn quoted(text: &str) -> Option<String> {
    let mut characters = text.chars();
    if characters.next() != Some('"') {
        return None;
    }
    let mut out = String::new();
    let mut escaped = false;
    for character in characters {
        if escaped {
            match character {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                other => {
                    // Keep unknown escapes as written so `\n` does not become
                    // a real line break inside a one-line attribute.
                    out.push('\\');
                    out.push(other);
                }
            }
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == '"' {
            return Some(out);
        } else {
            out.push(character);
        }
    }
    None
}

/// Strip one pair of surrounding quotes, if present.
fn unquote(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = r#"N: android=http://schemas.android.com/apk/res/android
E: LinearLayout (line=1)
  A: android:layout_width(0x01010000)=match_parent
  A: android:layout_height(0x01010001)=wrap_content
  A: android:orientation(0x010100c4)=(type 0x10)0x1
  E: TextView (line=2)
    A: android:text(0x0101014f)="Hello = world" (Raw: "Hello = world")
    A: android:enabled(0x0101000e)=(type 0x12)0x0
  E: requestFocus (line=3)
"#;

    #[test]
    fn parse_extracts_elements_and_attributes() {
        assert_eq!(
            parse_axml_text(DUMP),
            vec![
                (
                    "LinearLayout".to_string(),
                    "android:layout_width=match_parent".to_string()
                ),
                (
                    "LinearLayout".to_string(),
                    "android:layout_height=wrap_content".to_string()
                ),
                (
                    "LinearLayout".to_string(),
                    "android:orientation=1".to_string()
                ),
                (
                    "TextView".to_string(),
                    "android:text=Hello = world".to_string()
                ),
                (
                    "TextView".to_string(),
                    "android:enabled=false".to_string()
                ),
                ("requestFocus".to_string(), String::new()),
            ]
        );
    }

    #[test]
    fn readable_groups_attributes_under_their_element() {
        assert_eq!(
            readable(&parse_axml_text(DUMP)),
            "LinearLayout\n  \
             android:layout_width=match_parent\n  \
             android:layout_height=wrap_content\n  \
             android:orientation=1\n\
             TextView\n  \
             android:text=Hello = world\n  \
             android:enabled=false\n\
             requestFocus"
        );
    }

    #[test]
    fn typed_values_decode() {
        let dump = "E: View\n  A: android:padding(0x1)=(type 0x10)-1\n  A: android:visible(0x2)=(type 0x12)0x1\n";
        assert_eq!(
            parse_axml_text(dump),
            vec![
                ("View".to_string(), "android:padding=-1".to_string()),
                ("View".to_string(), "android:visible=true".to_string()),
            ]
        );
    }

    #[test]
    fn escaped_quotes_in_raw_text_are_decoded() {
        let dump = r#"E: TextView
  A: android:text(0x1)="a \"b\"" (Raw: "a \"b\"")
"#;
        assert_eq!(
            parse_axml_text(dump),
            vec![("TextView".to_string(), "android:text=a \"b\"".to_string())]
        );
    }

    #[test]
    fn attribute_before_any_element_gets_a_root() {
        let dump = "A: package=com.example\nE: manifest\n";
        assert_eq!(
            parse_axml_text(dump),
            vec![
                ("(root)".to_string(), "package=com.example".to_string()),
                ("manifest".to_string(), String::new()),
            ]
        );
    }

    #[test]
    fn malformed_attribute_lines_are_skipped() {
        let dump = "E: View\n  A: no separator\n  A: (0x1)=value\n  A: android:id(0x2)=@+id/root\n";
        assert_eq!(
            parse_axml_text(dump),
            vec![(
                "View".to_string(),
                "android:id=@+id/root".to_string()
            )]
        );
    }

    #[test]
    fn text_dump_is_not_binary() {
        assert!(!is_binary(DUMP));
        assert!(!is_binary(""));
    }

    #[test]
    fn binary_forms_are_detected() {
        // RES_XML chunk header as a UTF-8 string.
        assert!(is_binary("\u{3}\u{0}\u{8}\u{0}rest"));
        assert!(is_binary("abc\u{0}def"));
        assert!(is_binary("decoded \u{FFFD} text"));
        assert!(is_binary("bell\u{7}"));
    }

    #[test]
    fn summary_counts_unique_elements_and_attributes() {
        let entry = parse_axml_text(DUMP);
        assert_eq!(
            summary(&entry),
            "3 element(s), 5 attribute(s): LinearLayout, TextView, requestFocus"
        );
        assert_eq!(summary(&[]), "empty XML entry");
    }

    #[test]
    fn preview_of_a_text_dump_is_readable() {
        let preview = preview(DUMP);
        match preview {
            Preview::Readable {
                pairs,
                tree,
                summary,
            } => {
                assert_eq!(pairs, parse_axml_text(DUMP));
                assert_eq!(tree, readable(&pairs));
                assert!(summary.starts_with("3 element(s)"));
                assert!(tree.contains("LinearLayout"));
            }
            Preview::Binary => panic!("a text dump is not binary"),
        }
    }

    #[test]
    fn preview_of_binary_input_asks_for_a_dump() {
        assert_eq!(preview("abc\u{0}def"), Preview::Binary);
        assert_eq!(preview("\u{3}\u{0}\u{8}\u{0}rest"), Preview::Binary);
        assert_eq!(
            preview(""),
            Preview::Readable {
                pairs: Vec::new(),
                tree: String::new(),
                summary: "empty XML entry".to_string(),
            }
        );
    }
}
