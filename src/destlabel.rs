//! Destination labels of a Jetpack Navigation graph.
//!
//! Renaming a destination in the graph editor only changes its
//! `android:label` attribute; the tag itself (`fragment`, `dialog`,
//! `activity`) and therefore the destination class stay untouched. This
//! module reads those labels, rewrites one in place, validates user input and
//! reports how many destinations carry a label.
//!
//! Parsing is deliberately small: it understands start tags and their
//! attributes and ignores everything else (text, comments, declarations).
//! Ids are handled without their `@id/` prefix internally.

/// One attribute of a start tag. `value_start..value_end` is the byte range of
/// the text between the quotes, so callers can rewrite just the value.
struct Attr<'a> {
    name: &'a str,
    value: &'a str,
    value_start: usize,
    value_end: usize,
}

/// A start or end tag found in a document.
struct Tag<'a> {
    name: &'a str,
    attrs: Vec<Attr<'a>>,
    /// Byte offset of the `<`.
    start: usize,
    /// Byte offset just after the closing `>`.
    end: usize,
    closing: bool,
    self_closing: bool,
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

/// Split XML into tags. Comments, declarations and CDATA are skipped; quoted
/// attribute values may contain `>` without ending the tag.
fn tags(xml: &str) -> Vec<Tag<'_>> {
    let bytes = xml.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        // Only slice the string where the byte is an ASCII delimiter; that
        // keeps every offset on a UTF-8 char boundary.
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

        let start = index;
        let closing = xml[index..].starts_with("</");
        let mut cursor = index + if closing { 2 } else { 1 };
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
        let name = &xml[name_start..cursor];

        let mut attrs = Vec::new();
        let mut self_closing = false;
        if closing {
            while cursor < bytes.len() && bytes[cursor] != b'>' {
                cursor += 1;
            }
            if cursor < bytes.len() {
                cursor += 1;
            }
        } else {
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
                let key = &xml[key_start..cursor];
                while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                let mut value: &str = "";
                let mut value_start = cursor;
                let mut value_end = cursor;
                if cursor < bytes.len() && bytes[cursor] == b'=' {
                    cursor += 1;
                    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                        cursor += 1;
                    }
                    if cursor < bytes.len() && matches!(bytes[cursor], b'"' | b'\'') {
                        let quote = bytes[cursor];
                        cursor += 1;
                        value_start = cursor;
                        while cursor < bytes.len() && bytes[cursor] != quote {
                            cursor += 1;
                        }
                        value = &xml[value_start..cursor];
                        value_end = cursor;
                        if cursor < bytes.len() {
                            cursor += 1;
                        }
                    } else {
                        value_start = cursor;
                        while cursor < bytes.len()
                            && !bytes[cursor].is_ascii_whitespace()
                            && !matches!(bytes[cursor], b'>' | b'/')
                        {
                            cursor += 1;
                        }
                        value = &xml[value_start..cursor];
                        value_end = cursor;
                    }
                }
                if !key.is_empty() {
                    attrs.push(Attr {
                        name: key,
                        value,
                        value_start,
                        value_end,
                    });
                }
            }
        }

        out.push(Tag {
            name,
            attrs,
            start,
            end: cursor,
            closing,
            self_closing,
        });
        index = cursor;
    }
    out
}

fn attr<'t, 'a>(tag: &'t Tag<'a>, name: &str) -> Option<&'t Attr<'a>> {
    tag.attrs.iter().find(|attribute| attribute.name == name)
}

/// Destination tags are the graph nodes a label can belong to.
fn is_destination(name: &str) -> bool {
    matches!(name, "fragment" | "dialog" | "activity")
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

/// Every labelled destination as `(bare id, android:label)`, sorted by id.
/// Destinations without a label are skipped: there is nothing to show.
pub fn parse(xml: &str) -> Vec<(String, String)> {
    let mut labels = Vec::new();
    for tag in tags(xml) {
        if tag.closing || !is_destination(tag.name) {
            continue;
        }
        let id = match attr(&tag, "android:id") {
            Some(attribute) => bare_id(attribute.value),
            None => continue,
        };
        if id.is_empty() {
            continue;
        }
        if let Some(label) = attr(&tag, "android:label") {
            labels.push((id.to_string(), label.value.to_string()));
        }
    }
    labels.sort_by(|a, b| a.0.cmp(&b.0));
    labels
}

/// Set the label of the destination whose id is `id` (bare or prefixed).
///
/// An existing attribute is rewritten in place, otherwise one is inserted
/// before the tag's closing `>`. Returns `None` when no destination matches.
/// The label text is written verbatim, so callers run [`validate_label`] and
/// [`escape`] first; that also avoids double-escaping already escaped values.
pub fn set_label(xml: &str, id: &str, label: &str) -> Option<String> {
    let wanted = bare_id(id);
    if wanted.is_empty() {
        return None;
    }
    let parsed = tags(xml);
    let target = parsed.iter().find(|tag| {
        !tag.closing
            && is_destination(tag.name)
            && attr(tag, "android:id").is_some_and(|attribute| bare_id(attribute.value) == wanted)
    })?;

    let mut out = String::with_capacity(xml.len() + label.len() + 24);
    match attr(target, "android:label") {
        Some(existing) => {
            // Rewrite only the value range so formatting, quote style and the
            // destination tag itself stay byte for byte identical.
            out.push_str(&xml[..existing.value_start]);
            out.push_str(label);
            out.push_str(&xml[existing.value_end..]);
        }
        None => {
            // Insert before `>` (or `/>`), skipping trailing whitespace so the
            // attribute never lands after the self-closing slash.
            let mut insert_at = if target.self_closing {
                target.end - 2
            } else {
                target.end - 1
            };
            while insert_at > target.start && xml.as_bytes()[insert_at - 1].is_ascii_whitespace() {
                insert_at -= 1;
            }
            out.push_str(&xml[..insert_at]);
            out.push_str(" android:label=\"");
            out.push_str(label);
            out.push('"');
            out.push_str(&xml[insert_at..]);
        }
    }
    Some(out)
}

/// True when the `&` at `index` starts a well-formed entity reference such as
/// `&amp;` or `&#160;`, so validation can tell escaped text from raw text.
fn is_entity(label: &str, index: usize) -> bool {
    let rest = &label[index..];
    let semicolon = match rest.find(';') {
        Some(position) => position,
        None => return false,
    };
    let body = &rest[1..semicolon];
    if let Some(number) = body.strip_prefix('#') {
        let digits = number
            .strip_prefix('x')
            .or_else(|| number.strip_prefix('X'))
            .unwrap_or(number);
        return !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_hexdigit());
    }
    matches!(body, "amp" | "lt" | "gt" | "quot" | "apos")
}

/// Check user input before it is written into the graph. Empty labels are
/// rejected, and `<`/`&` must already be escaped so the graph stays valid XML.
pub fn validate_label(label: &str) -> Result<(), String> {
    if label.is_empty() {
        return Err("label is empty".to_string());
    }
    if label.contains('<') {
        return Err("label contains a raw '<'; escape it as &lt;".to_string());
    }
    for (index, _) in label.match_indices('&') {
        if !is_entity(label, index) {
            return Err("label contains a raw '&'; escape it as &amp;".to_string());
        }
    }
    Ok(())
}

/// Escape the XML special characters `&`, `<`, `>` and `"`.
pub fn escape(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    for ch in label.chars() {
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

/// Look up one label by destination id (bare or prefixed).
pub fn label_of<'a>(labels: &'a [(String, String)], id: &str) -> Option<&'a str> {
    let wanted = bare_id(id);
    labels
        .iter()
        .find(|(existing, _)| existing == wanted)
        .map(|(_, label)| label.as_str())
}

/// One-line description of the graph: destination count and labelled count.
pub fn summary(xml: &str) -> String {
    // Merge repeated ids: a graph may declare the same destination twice when
    // sub-graphs are included.
    let mut destinations: Vec<(&str, bool)> = Vec::new();
    for tag in tags(xml) {
        if tag.closing || !is_destination(tag.name) {
            continue;
        }
        let id = match attr(&tag, "android:id") {
            Some(attribute) => bare_id(attribute.value),
            None => continue,
        };
        if id.is_empty() {
            continue;
        }
        let labelled = attr(&tag, "android:label").is_some();
        let mut merged = false;
        for entry in destinations.iter_mut() {
            if entry.0 == id {
                entry.1 = entry.1 || labelled;
                merged = true;
                break;
            }
        }
        if !merged {
            destinations.push((id, labelled));
        }
    }
    let labelled = destinations.iter().filter(|entry| entry.1).count();
    format!(
        "{} destination(s), {} labelled",
        destinations.len(),
        labelled
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAPH: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<navigation xmlns:android="http://schemas.android.com/apk/res/android"
    android:id="@+id/nav">
    <fragment android:id="@+id/home" android:label="Home" />
    <dialog android:id="@+id/help" android:label="Help" />
    <activity android:id="@+id/settings" />
</navigation>"#;

    #[test]
    fn parse_two_labels_sorted() {
        assert_eq!(
            parse(GRAPH),
            vec![
                ("help".to_string(), "Help".to_string()),
                ("home".to_string(), "Home".to_string()),
            ]
        );
    }

    #[test]
    fn parse_skips_destination_without_label() {
        assert!(parse(GRAPH).iter().all(|(id, _)| id != "settings"));
    }

    #[test]
    fn set_label_replaces_existing() {
        let updated = set_label(GRAPH, "home", "Start").unwrap();
        assert_eq!(label_of(&parse(&updated), "home"), Some("Start"));
        assert!(!updated.contains(r#"android:label="Home""#));
        // The destination class is untouched: still a fragment with the id.
        assert!(updated.contains(r#"<fragment android:id="@+id/home""#));
    }

    #[test]
    fn set_label_adds_attribute() {
        let updated = set_label(GRAPH, "@id/settings", "Settings").unwrap();
        assert!(
            updated.contains(r#"<activity android:id="@+id/settings" android:label="Settings" />"#)
        );
        assert_eq!(label_of(&parse(&updated), "settings"), Some("Settings"));
    }

    #[test]
    fn set_label_inserts_into_open_tag() {
        let updated = set_label(
            r#"<fragment android:id="@+id/home"></fragment>"#,
            "home",
            "Home",
        )
        .unwrap();
        assert!(updated.contains(r#"<fragment android:id="@+id/home" android:label="Home">"#));
    }

    #[test]
    fn set_label_missing_is_none() {
        assert_eq!(set_label(GRAPH, "missing", "X"), None);
        assert_eq!(set_label(GRAPH, "", "X"), None);
    }

    #[test]
    fn validate_accepts_plain_and_escaped() {
        assert_eq!(validate_label("Home"), Ok(()));
        assert_eq!(validate_label("A &amp; B"), Ok(()));
        assert_eq!(validate_label("A > B"), Ok(()));
    }

    #[test]
    fn validate_rejects_raw_amp() {
        assert!(validate_label("A & B").is_err());
        assert!(validate_label("A < B").is_err());
    }

    #[test]
    fn validate_rejects_empty() {
        assert!(validate_label("").is_err());
    }

    #[test]
    fn escape_covers_xml_specials() {
        assert_eq!(
            escape(r#"A & B < C > "D""#),
            "A &amp; B &lt; C &gt; &quot;D&quot;"
        );
    }

    #[test]
    fn label_of_finds_id() {
        let labels = parse(GRAPH);
        assert_eq!(label_of(&labels, "home"), Some("Home"));
        assert_eq!(label_of(&labels, "@id/help"), Some("Help"));
        assert_eq!(label_of(&labels, "missing"), None);
    }

    #[test]
    fn summary_counts_destinations_and_labels() {
        assert_eq!(summary(GRAPH), "3 destination(s), 2 labelled");
        assert_eq!(summary("<navigation />"), "0 destination(s), 0 labelled");
    }
}
