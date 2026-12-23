//! Declare a missing XML namespace on the root tag.
//!
//! A prefixed attribute (`app:layout_constraintTop_toTopOf`, `tools:text`)
//! only resolves when its prefix is declared with `xmlns:`. Android Studio's
//! quick fix adds exactly one declaration to the root element, so these
//! helpers report used/declared/missing prefixes and splice the declaration
//! into the root tag without reordering or reformatting anything else.

/// Byte range of one start tag: the `<` index and the index just past `>`.
type Tag = (usize, usize);

/// Every start tag in document order.
///
/// Comments, the XML declaration and closing tags are skipped because none of
/// them can carry an attribute that needs a namespace.
fn start_tags(xml: &str) -> Vec<Tag> {
    let bytes = xml.as_bytes();
    let mut tags = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        match bytes.get(index + 1) {
            Some(b'!') | Some(b'?') | Some(b'/') => {
                // Comment, declaration or closing tag: jump to its `>`.
                while index < bytes.len() && bytes[index] != b'>' {
                    index += 1;
                }
                index += 1;
            }
            Some(_) => {
                let start = index;
                let mut quote: Option<u8> = None;
                index += 1;
                while index < bytes.len() {
                    let byte = bytes[index];
                    match quote {
                        // A `>` inside a quoted value does not close the tag.
                        Some(q) if byte == q => quote = None,
                        Some(_) => {}
                        None if byte == b'"' || byte == b'\'' => quote = Some(byte),
                        None if byte == b'>' => break,
                        None => {}
                    }
                    index += 1;
                }
                if index < bytes.len() {
                    tags.push((start, index + 1));
                }
                index += 1;
            }
            None => break,
        }
    }
    tags
}

/// Attribute names of one start tag, in document order (tag name excluded).
fn attribute_names(xml: &str, (start, end): Tag) -> Vec<&str> {
    // Drop the `<` and `>` so only the tag body is parsed.
    let content = &xml[start + 1..end - 1];
    let bytes = content.as_bytes();
    let mut names = Vec::new();
    let mut index = 0;
    // Skip the element name: it may be prefixed too, but it is not an
    // attribute and must not count as a used namespace.
    while index < bytes.len()
        && !bytes[index].is_ascii_whitespace()
        && !matches!(bytes[index], b'/' | b'>')
    {
        index += 1;
    }
    while index < bytes.len() {
        while index < bytes.len() && (bytes[index].is_ascii_whitespace() || bytes[index] == b'/') {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let name_start = index;
        while index < bytes.len()
            && !bytes[index].is_ascii_whitespace()
            && !matches!(bytes[index], b'=' | b'/' | b'>')
        {
            index += 1;
        }
        let name = &content[name_start..index];
        if !name.is_empty() {
            names.push(name);
        }
        // Skip the value so spaces inside quotes are not read as new names.
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index < bytes.len() && bytes[index] == b'=' {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            if index < bytes.len() && (bytes[index] == b'"' || bytes[index] == b'\'') {
                let quote = bytes[index];
                index += 1;
                while index < bytes.len() && bytes[index] != quote {
                    index += 1;
                }
                index += 1;
            } else {
                while index < bytes.len() && !bytes[index].is_ascii_whitespace() {
                    index += 1;
                }
            }
        }
    }
    names
}

/// The prefix of `name` when it is a namespaced attribute, e.g. `app` for
/// `app:layout_constraintTop_toTopOf`.
fn prefix_of(name: &str) -> Option<&str> {
    let (prefix, _) = name.split_once(':')?;
    if prefix.is_empty() {
        None
    } else {
        Some(prefix)
    }
}

/// Prefixes used by attributes anywhere in the document, sorted and deduped.
///
/// `xmlns` is excluded because `xmlns:app` is a declaration, not a use, and
/// the reserved `xml` prefix is always bound, so it needs no declaration.
pub fn prefixes(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    for tag in start_tags(xml) {
        for name in attribute_names(xml, tag) {
            if let Some(prefix) = prefix_of(name) {
                if prefix != "xmlns" && prefix != "xml" {
                    out.push(prefix.to_string());
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Prefixes declared with `xmlns:` on the root tag, sorted and deduped.
pub fn declared(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(tag) = start_tags(xml).first() {
        for name in attribute_names(xml, *tag) {
            if let Some(prefix) = name.strip_prefix("xmlns:") {
                if !prefix.is_empty() {
                    out.push(prefix.to_string());
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Prefixes used but not declared on the root tag, sorted.
///
/// The root is the scope that matters here: `add_namespace` declares there,
/// so a prefix counts as missing exactly when that insertion would help.
pub fn missing(xml: &str) -> Vec<String> {
    let declared = declared(xml);
    let mut out: Vec<String> = prefixes(xml)
        .into_iter()
        .filter(|prefix| !declared.contains(prefix))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The `xmlns:` declaration for a prefix.
///
/// Android, app and tools have fixed schema URLs; anything else gets a
/// placeholder URN so the document stays well formed.
pub fn declaration(prefix: &str) -> String {
    let uri = match prefix {
        "android" => "http://schemas.android.com/apk/res/android",
        "app" => "http://schemas.android.com/apk/res-auto",
        "tools" => "http://schemas.android.com/tools",
        _ => return format!("xmlns:{prefix}=\"urn:{prefix}\""),
    };
    format!("xmlns:{prefix}=\"{uri}\"")
}

/// Insert `xmlns:<prefix>` into the root tag, or return the document
/// unchanged when the prefix is already declared.
///
/// Returns `None` when the document has no root start tag. Existing
/// attributes keep their order; only the new declaration is added.
pub fn add_namespace(xml: &str, prefix: &str) -> Option<String> {
    let (start, end) = *start_tags(xml).first()?;
    if declared(xml).iter().any(|declared| declared == prefix) {
        return Some(xml.to_string());
    }
    let bytes = xml.as_bytes();
    // `end - 1` is the root tag's closing `>`.
    let close = end - 1;
    let mut at = close;
    if close > start {
        // A self-closing root must stay `<... />`: insert before the `/`,
        // not between `/` and `>`.
        let mut index = close;
        while index > start && bytes[index - 1].is_ascii_whitespace() {
            index -= 1;
        }
        if index > start && bytes[index - 1] == b'/' {
            at = index - 1;
        }
    }
    let before = &xml[..at];
    let mut inserted = String::new();
    if !before.chars().last().is_some_and(char::is_whitespace) {
        inserted.push(' ');
    }
    inserted.push_str(&declaration(prefix));
    if at != close {
        // Keep the `/` separated from the declaration for readability.
        inserted.push(' ');
    }
    let mut out = String::with_capacity(xml.len() + inserted.len());
    out.push_str(before);
    out.push_str(&inserted);
    out.push_str(&xml[at..]);
    Some(out)
}

/// One-line report, e.g. `2 namespace(s) used, 1 missing`.
pub fn summary(xml: &str) -> String {
    format!(
        "{} namespace(s) used, {} missing",
        prefixes(xml).len(),
        missing(xml).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUT: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    android:orientation="vertical">
    <TextView app:layout_constraintTop_toTopOf="parent"
        tools:text="Preview" />
</LinearLayout>"#;

    #[test]
    fn prefixes_are_used_attribute_prefixes_sorted_and_deduped() {
        assert_eq!(prefixes(LAYOUT), vec!["android", "app", "tools"]);
        // The element name is not an attribute, and repeated uses collapse.
        assert_eq!(
            prefixes(r#"<android.widget.LinearLayout foo:a="1" foo:b="2" />"#),
            vec!["foo"]
        );
    }

    #[test]
    fn xmlns_declarations_are_not_used_prefixes() {
        let xml = r#"<LinearLayout xmlns:android="a" xmlns="b" xmlns:tools="c" />"#;
        assert_eq!(prefixes(xml), Vec::<String>::new());
    }

    #[test]
    fn declared_prefixes_come_from_the_root_tag_only() {
        let xml = r#"<LinearLayout xmlns:android="a"><View xmlns:tools="b" /></LinearLayout>"#;
        assert_eq!(declared(xml), vec!["android"]);
        assert_eq!(declared(""), Vec::<String>::new());
    }

    #[test]
    fn missing_prefixes_are_used_but_not_declared() {
        assert_eq!(missing(LAYOUT), vec!["app", "tools"]);
        assert_eq!(
            missing(r#"<LinearLayout xmlns:android="a" android:id="@+id/x" app:foo="1" />"#),
            vec!["app"]
        );
    }

    #[test]
    fn nothing_is_missing_when_every_prefix_is_declared() {
        let xml =
            r#"<LinearLayout xmlns:android="a" xmlns:app="b" android:id="@+id/x" app:foo="1" />"#;
        assert!(missing(xml).is_empty());
    }

    #[test]
    fn reserved_xml_prefix_is_not_a_missing_namespace() {
        let xml = r#"<resources xml:space="preserve" />"#;
        assert_eq!(prefixes(xml), Vec::<String>::new());
        assert!(missing(xml).is_empty());
        assert_eq!(summary(xml), "0 namespace(s) used, 0 missing");
    }

    #[test]
    fn declaration_knows_android_app_and_tools() {
        assert_eq!(
            declaration("android"),
            r#"xmlns:android="http://schemas.android.com/apk/res/android""#
        );
        assert_eq!(
            declaration("app"),
            r#"xmlns:app="http://schemas.android.com/apk/res-auto""#
        );
        assert_eq!(
            declaration("tools"),
            r#"xmlns:tools="http://schemas.android.com/tools""#
        );
    }

    #[test]
    fn declaration_falls_back_to_urn_for_unknown_prefixes() {
        assert_eq!(declaration("custom"), r#"xmlns:custom="urn:custom""#);
    }

    #[test]
    fn add_namespace_inserts_before_the_root_tag_end() {
        let xml = "<LinearLayout android:orientation=\"vertical\">\n    <View />\n</LinearLayout>";
        let fixed = add_namespace(xml, "app").unwrap();
        assert_eq!(
            fixed,
            "<LinearLayout android:orientation=\"vertical\" xmlns:app=\"http://schemas.android.com/apk/res-auto\">\n    <View />\n</LinearLayout>"
        );
    }

    #[test]
    fn add_namespace_keeps_a_self_closing_root_well_formed() {
        let xml = r#"<View android:id="@+id/x" />"#;
        let fixed = add_namespace(xml, "tools").unwrap();
        assert_eq!(
            fixed,
            r#"<View android:id="@+id/x" xmlns:tools="http://schemas.android.com/tools" />"#
        );
    }

    #[test]
    fn add_namespace_leaves_an_already_declared_prefix_unchanged() {
        let xml = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android" />"#;
        assert_eq!(add_namespace(xml, "android").as_deref(), Some(xml));
    }

    #[test]
    fn add_namespace_without_a_root_tag_is_none() {
        assert_eq!(add_namespace("", "app"), None);
        assert_eq!(add_namespace(r#"<?xml version="1.0"?>"#, "app"), None);
        assert_eq!(add_namespace("<!-- only a comment -->", "app"), None);
    }

    #[test]
    fn summary_counts_used_and_missing_namespaces() {
        assert_eq!(summary(LAYOUT), "3 namespace(s) used, 2 missing");
        assert_eq!(summary(""), "0 namespace(s) used, 0 missing");
    }

    #[test]
    fn empty_input_has_nothing_to_report() {
        assert!(prefixes("").is_empty());
        assert!(declared("").is_empty());
        assert!(missing("").is_empty());
    }
}
