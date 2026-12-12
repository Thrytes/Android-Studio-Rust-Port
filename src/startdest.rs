//! Start destination of a Jetpack Navigation graph.
//!
//! The graph editor's first screen is the `app:startDestination` of the root
//! `<navigation>` element. This module reads that reference, lists the
//! destinations a graph actually declares, rewrites the start in place, and
//! reports whether the declared start still points at a real destination.
//!
//! Parsing is deliberately small: it understands start tags and their
//! attributes and ignores everything else (text, comments, declarations).
//! Ids are handled without their `@id/` prefix internally; XML output always
//! uses the reference form `@id/`.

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

/// Strip the Android resource prefix so ids compare regardless of how they
/// were written in XML (`@+id/home`, `@id/home` or `home`).
fn bare_id(value: &str) -> &str {
    let value = value.trim();
    value
        .strip_prefix("@+id/")
        .or_else(|| value.strip_prefix("@id/"))
        .unwrap_or(value)
}

fn first_navigation(xml: &str) -> Option<Tag<'_>> {
    tags(xml)
        .into_iter()
        .find(|tag| !tag.closing && tag.name == "navigation")
}

fn push_id(ids: &mut Vec<String>, value: &str) {
    let id = bare_id(value);
    // Deduplicate in document order: the same destination may be referenced
    // more than once when graphs are merged.
    if !id.is_empty() && !ids.iter().any(|existing| existing == id) {
        ids.push(id.to_string());
    }
}

/// The start destination declared on the first `<navigation>` tag, without
/// the `@id/` prefix.
pub fn parse_start(xml: &str) -> Option<String> {
    let navigation = first_navigation(xml)?;
    let value = attr(&navigation, "app:startDestination")?.value;
    let id = bare_id(value);
    if id.is_empty() {
        None
    } else {
        Some(id.to_string())
    }
}

/// Every destination id declared on fragment, dialog, activity and nested
/// navigation children, deduplicated in document order and without prefix.
pub fn destination_ids(xml: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut depth = 0usize;
    let mut seen_navigation = false;
    for tag in tags(xml) {
        if tag.closing {
            if tag.name == "navigation" && depth > 0 {
                depth -= 1;
            }
            continue;
        }
        match tag.name {
            "navigation" => {
                // The root graph is the container, not a destination; nested
                // graphs are destinations of their parent.
                if seen_navigation && depth > 0 {
                    if let Some(id) = attr(&tag, "android:id") {
                        push_id(&mut ids, id.value);
                    }
                }
                seen_navigation = true;
                if !tag.self_closing {
                    depth += 1;
                }
            }
            "fragment" | "dialog" | "activity" => {
                if depth > 0 {
                    if let Some(id) = attr(&tag, "android:id") {
                        push_id(&mut ids, id.value);
                    }
                }
            }
            _ => {}
        }
    }
    ids
}

/// Replace the start destination of the first `<navigation>` tag. `id` may be
/// bare or prefixed. Returns `None` when the document has no navigation tag.
pub fn set_start(xml: &str, id: &str) -> Option<String> {
    let navigation = first_navigation(xml)?;
    let wanted = bare_id(id);
    let mut out = String::with_capacity(xml.len() + wanted.len() + 24);
    match attr(&navigation, "app:startDestination") {
        Some(start) => {
            // Rewrite only the value range so formatting and other attributes
            // stay byte for byte identical.
            out.push_str(&xml[..start.value_start]);
            out.push_str("@id/");
            out.push_str(wanted);
            out.push_str(&xml[start.value_end..]);
        }
        None => {
            // No start yet: insert one just before the tag closes.
            let mut insert_at = if navigation.self_closing {
                navigation.end - 2
            } else {
                navigation.end - 1
            };
            while insert_at > navigation.start
                && xml.as_bytes()[insert_at - 1].is_ascii_whitespace()
            {
                insert_at -= 1;
            }
            out.push_str(&xml[..insert_at]);
            out.push_str(" app:startDestination=\"@id/");
            out.push_str(wanted);
            out.push('"');
            out.push_str(&xml[insert_at..]);
        }
    }
    Some(out)
}

/// Check that the graph declares a start destination and that it names a real
/// destination.
pub fn validate(xml: &str) -> Result<(), String> {
    let ids = destination_ids(xml);
    match parse_start(xml) {
        Some(start) => {
            if ids.iter().any(|id| id == &start) {
                Ok(())
            } else {
                Err(format!("start destination '{}' not found", start))
            }
        }
        None => Err("graph has no start destination".to_string()),
    }
}

/// The first destination id when the start is missing or invalid, otherwise
/// `None` (nothing to fix).
pub fn suggest(xml: &str) -> Option<String> {
    let ids = destination_ids(xml);
    let first = ids.first()?.clone();
    match parse_start(xml) {
        Some(start) if ids.iter().any(|id| id == &start) => None,
        _ => Some(first),
    }
}

/// One-line description of the start and destination count.
pub fn summary(xml: &str) -> String {
    match parse_start(xml) {
        Some(start) => format!(
            "start: {}, {} destination(s)",
            start,
            destination_ids(xml).len()
        ),
        None => "start: none".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAPH: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<navigation xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:app="http://schemas.android.com/apk/res-auto"
    android:id="@+id/nav"
    app:startDestination="@id/home">
    <fragment android:id="@+id/home" />
    <activity android:id="@+id/settings" />
    <dialog android:id="@+id/help" />
    <navigation android:id="@+id/account" app:startDestination="@id/profile">
        <fragment android:id="@+id/profile" />
        <fragment android:id="@+id/home" />
    </navigation>
</navigation>"#;

    #[test]
    fn parse_start_strips_prefix() {
        assert_eq!(parse_start(GRAPH).as_deref(), Some("home"));
        assert_eq!(
            parse_start(r#"<navigation app:startDestination="@+id/detail" />"#).as_deref(),
            Some("detail")
        );
    }

    #[test]
    fn parse_start_missing() {
        assert_eq!(parse_start(r#"<navigation android:id="@+id/nav" />"#), None);
        assert_eq!(parse_start("not xml at all"), None);
    }

    #[test]
    fn destination_ids_are_nested_and_deduped() {
        assert_eq!(
            destination_ids(GRAPH),
            vec!["home", "settings", "help", "account", "profile"]
        );
    }

    #[test]
    fn set_start_replaces_value() {
        let updated = set_start(GRAPH, "settings").unwrap();
        assert_eq!(parse_start(&updated).as_deref(), Some("settings"));
        assert!(updated.contains(r#"app:startDestination="@id/settings""#));
        assert!(!updated.contains(r#"app:startDestination="@id/home""#));
        // The rest of the document is untouched.
        assert!(updated.contains(r#"<fragment android:id="@+id/home" />"#));
    }

    #[test]
    fn set_start_without_prefix() {
        let updated = set_start(GRAPH, "help").unwrap();
        assert_eq!(parse_start(&updated).as_deref(), Some("help"));
    }

    #[test]
    fn set_start_missing_tag_none() {
        assert_eq!(set_start("<fragment android:id=\"@+id/home\" />", "home"), None);
    }

    #[test]
    fn set_start_inserts_when_attribute_missing() {
        let updated = set_start("<navigation>\n</navigation>", "home").unwrap();
        assert_eq!(parse_start(&updated).as_deref(), Some("home"));
        let updated = set_start("<navigation />", "home").unwrap();
        assert_eq!(parse_start(&updated).as_deref(), Some("home"));
    }

    #[test]
    fn validate_ok() {
        assert_eq!(validate(GRAPH), Ok(()));
    }

    #[test]
    fn validate_missing_start_is_err() {
        let xml = r#"<navigation><fragment android:id="@+id/home" /></navigation>"#;
        assert!(validate(xml).is_err());
    }

    #[test]
    fn validate_unknown_start_is_err() {
        let xml = r#"<navigation app:startDestination="@id/missing">
            <fragment android:id="@+id/home" />
        </navigation>"#;
        assert!(validate(xml).is_err());
    }

    #[test]
    fn suggest_offers_first_destination_when_start_invalid() {
        let xml = r#"<navigation app:startDestination="@id/missing">
            <fragment android:id="@+id/home" />
            <dialog android:id="@+id/help" />
        </navigation>"#;
        assert_eq!(suggest(xml).as_deref(), Some("home"));
        let no_start = r#"<navigation><fragment android:id="@+id/home" /></navigation>"#;
        assert_eq!(suggest(no_start).as_deref(), Some("home"));
    }

    #[test]
    fn suggest_is_none_when_start_valid() {
        assert_eq!(suggest(GRAPH), None);
    }

    #[test]
    fn summary_both_forms() {
        assert_eq!(summary(GRAPH), "start: home, 5 destination(s)");
        assert_eq!(summary("<navigation />"), "start: none");
    }
}
