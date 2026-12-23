//! Design-time preview layout for navigation destinations.
//!
//! A fragment or dialog destination usually inflates its layout at runtime.
//! While editing the navigation graph the Design panel can instead show a
//! chosen layout, stored as `tools:layout="@layout/..."` on the destination
//! tag. This module reads those choices, rewrites one in place, validates
//! layout references, suggests a layout for a destination, and summarises how
//! many destinations already have a preview.
//!
//! Parsing is deliberately small: it understands start tags and their
//! attributes and ignores text, comments, declarations and closing tags. Ids
//! are compared without their `@id/` or `@+id/` prefix.

/// One attribute of a start tag. `value_start..value_end` is the byte range of
/// the text between the quotes, so callers can rewrite just the value.
struct Attr<'a> {
    name: &'a str,
    value: &'a str,
    value_start: usize,
    value_end: usize,
}

/// A start tag found in a document.
struct Tag<'a> {
    name: &'a str,
    attrs: Vec<Attr<'a>>,
    /// Byte offset of the `<`.
    start: usize,
    /// Byte offset just after the closing `>`.
    end: usize,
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

/// Every start tag in document order. Closing tags, comments, CDATA sections
/// and declarations are skipped; quoted attribute values may contain `>`
/// without ending the tag.
fn start_tags(xml: &str) -> Vec<Tag<'_>> {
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
        if xml[index..].starts_with("</") {
            index = skip_past(bytes, index + 2, b">");
            continue;
        }
        if xml[index..].starts_with("<!") {
            index = skip_past(bytes, index + 2, b">");
            continue;
        }

        let start = index;
        let mut cursor = index + 1;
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

        out.push(Tag {
            name,
            attrs,
            start,
            end: cursor,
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

/// Only fragment and dialog destinations can carry a design-time preview.
fn is_destination(tag: &Tag<'_>) -> bool {
    matches!(tag.name, "fragment" | "dialog")
}

/// Convert a CamelCase identifier to lowercase snake case. Digits and runs of
/// capitals are handled (`HTTPServer` -> `http_server`) because destination
/// classes are matched against snake-case layout file names.
fn to_snake(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::with_capacity(name.len() + 4);
    for (index, &ch) in chars.iter().enumerate() {
        if ch.is_ascii_uppercase() {
            let previous = index.checked_sub(1).and_then(|i| chars.get(i)).copied();
            let next = chars.get(index + 1).copied();
            let boundary = match previous {
                Some(prev) if prev.is_ascii_lowercase() || prev.is_ascii_digit() => true,
                // Last capital of an acronym before a normal word.
                Some(prev) if prev.is_ascii_uppercase() => {
                    next.is_some_and(|next| next.is_ascii_lowercase())
                }
                _ => false,
            };
            if boundary && !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('_') {
            // Treat separators (`_`, `-`, `.`, spaces) as one underscore.
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

/// Normalise a layout reference or file name to a snake-case name for fuzzy
/// matching: `@layout/Fragment_Foo.xml` -> `fragment_foo`.
fn snake_layout(layout: &str) -> String {
    let name = layout.trim();
    let name = name.strip_prefix("@layout/").unwrap_or(name);
    let name = name.strip_suffix(".xml").unwrap_or(name);
    to_snake(name)
}

/// Destination id (prefix stripped) -> `tools:layout` value for fragment and
/// dialog tags, sorted by id. Destinations without a preview layout are left
/// out; a repeated id keeps its first entry.
pub fn parse(xml: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for tag in start_tags(xml) {
        if !is_destination(&tag) {
            continue;
        }
        let id = match attr(&tag, "android:id") {
            Some(attribute) => bare_id(attribute.value),
            None => continue,
        };
        let layout = match attr(&tag, "tools:layout") {
            Some(attribute) => attribute.value.trim(),
            None => continue,
        };
        if id.is_empty() || out.iter().any(|(existing, _)| existing.as_str() == id) {
            continue;
        }
        out.push((id.to_string(), layout.to_string()));
    }
    out.sort();
    out
}

/// Replace or insert `tools:layout="@layout/<layout>"` on the first fragment
/// or dialog destination whose id matches. `id` and `layout` may be bare or
/// prefixed. Returns `None` when no such destination exists.
pub fn set_layout(xml: &str, id: &str, layout: &str) -> Option<String> {
    let wanted = bare_id(id);
    if wanted.is_empty() {
        return None;
    }
    let tag = start_tags(xml).into_iter().find(|tag| {
        is_destination(tag)
            && attr(tag, "android:id").is_some_and(|attribute| bare_id(attribute.value) == wanted)
    })?;

    // Accept `foo`, `@layout/foo` and stray whitespace from editor input.
    let layout = layout.trim();
    let name = layout.strip_prefix("@layout/").unwrap_or(layout);
    let value = format!("@layout/{}", name);

    let mut out = String::with_capacity(xml.len() + value.len() + 16);
    match attr(&tag, "tools:layout") {
        Some(existing) => {
            // Rewrite only the value range so formatting and other attributes
            // stay byte for byte identical.
            out.push_str(&xml[..existing.value_start]);
            out.push_str(&value);
            out.push_str(&xml[existing.value_end..]);
        }
        None => {
            // Insert before the tag closes, keeping any trailing space before
            // `/>` or `>` outside the new attribute.
            let mut insert_at = if tag.self_closing {
                tag.end.saturating_sub(2)
            } else {
                tag.end.saturating_sub(1)
            };
            while insert_at > tag.start && xml.as_bytes()[insert_at - 1].is_ascii_whitespace() {
                insert_at -= 1;
            }
            out.push_str(&xml[..insert_at]);
            out.push_str(" tools:layout=\"");
            out.push_str(&value);
            out.push('"');
            out.push_str(&xml[insert_at..]);
        }
    }
    Some(out)
}

/// Check that a value is a `@layout/<name>` reference with a lowercase snake
/// case name (the form Android resource tooling accepts).
pub fn validate_layout(value: &str) -> Result<(), String> {
    let value = value.trim();
    let name = value
        .strip_prefix("@layout/")
        .ok_or_else(|| format!("'{}' is not a @layout/ reference", value))?;
    if name.is_empty() {
        return Err("layout name is empty".to_string());
    }
    let mut chars = name.chars();
    let first = chars.next().unwrap();
    if !first.is_ascii_lowercase() {
        return Err(format!(
            "layout name '{}' must start with a lowercase letter",
            name
        ));
    }
    if !chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_') {
        return Err(format!(
            "layout name '{}' must be lowercase snake case",
            name
        ));
    }
    if name.ends_with('_') || name.contains("__") {
        return Err(format!(
            "layout name '{}' must be lowercase snake case",
            name
        ));
    }
    Ok(())
}

/// The name inside a `@layout/` reference, or `None` when the value is not
/// such a reference (or the name is empty).
pub fn layout_name(value: &str) -> Option<String> {
    let name = value.trim().strip_prefix("@layout/")?;
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// Suggest an available layout for a destination id. `FooFragment` becomes
/// `foo_fragment`; the destination kind suffix is also tried on its own so
/// the conventional `fragment_foo` matches. Matching is case-insensitive
/// snake, first exactly and then as an underscore-delimited suffix.
pub fn suggest(destination_id: &str, layouts: &[String]) -> Option<String> {
    let snake = to_snake(bare_id(destination_id));
    if snake.is_empty() {
        return None;
    }
    let mut keys = vec![snake.clone()];
    for suffix in ["_fragment", "_dialog", "_activity"] {
        if let Some(base) = snake.strip_suffix(suffix) {
            if !base.is_empty() {
                keys.push(base.to_string());
            }
        }
    }

    for key in &keys {
        if let Some(layout) = layouts
            .iter()
            .find(|layout| snake_layout(layout) == key.as_str())
        {
            return Some(layout.clone());
        }
    }
    for key in &keys {
        let suffix = format!("_{}", key);
        if let Some(layout) = layouts
            .iter()
            .find(|layout| snake_layout(layout).ends_with(&suffix))
        {
            return Some(layout.clone());
        }
    }
    None
}

/// One-line description: total destinations and how many have a preview.
pub fn summary(xml: &str) -> String {
    let mut ids: Vec<&str> = Vec::new();
    for tag in start_tags(xml) {
        if !is_destination(&tag) {
            continue;
        }
        if let Some(id) = attr(&tag, "android:id") {
            let id = bare_id(id.value);
            if !id.is_empty() && !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    format!(
        "{} destination(s), {} with a preview layout",
        ids.len(),
        parse(xml).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAPH: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<navigation xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:tools="http://schemas.android.com/tools"
    android:id="@+id/nav"
    app:startDestination="@id/home">
    <fragment
        android:id="@+id/home"
        tools:layout="@layout/fragment_home" />
    <dialog android:id="@+id/help" tools:layout="@layout/dialog_help" />
    <fragment android:id="@+id/detail" />
</navigation>"#;

    #[test]
    fn parse_is_sorted_and_strips_id_prefix() {
        assert_eq!(
            parse(GRAPH),
            vec![
                ("help".to_string(), "@layout/dialog_help".to_string()),
                ("home".to_string(), "@layout/fragment_home".to_string()),
            ]
        );
    }

    #[test]
    fn parse_ignores_non_destinations_and_missing_layouts() {
        let xml = r#"<activity android:id="@+id/main" tools:layout="@layout/activity_main" />
            <fragment android:id="@+id/no_layout" />"#;
        assert!(parse(xml).is_empty());
    }

    #[test]
    fn set_replaces_existing_layout() {
        let updated = set_layout(GRAPH, "home", "fragment_home_v2").unwrap();
        assert!(updated.contains(r#"tools:layout="@layout/fragment_home_v2""#));
        assert!(!updated.contains(r#"tools:layout="@layout/fragment_home""#));
        // Untouched destinations keep their preview.
        assert!(updated.contains(r#"tools:layout="@layout/dialog_help""#));
    }

    #[test]
    fn set_adds_layout_and_normalizes_prefix() {
        let bare = set_layout(GRAPH, "detail", "fragment_detail").unwrap();
        let prefixed = set_layout(GRAPH, "@+id/detail", "@layout/fragment_detail").unwrap();
        assert_eq!(bare, prefixed);
        assert!(bare.contains(r#"tools:layout="@layout/fragment_detail""#));
        assert!(!bare.contains("@layout/@layout/"));
        assert_eq!(
            parse(&bare)
                .iter()
                .find(|(id, _)| id.as_str() == "detail")
                .map(|(_, layout)| layout.as_str()),
            Some("@layout/fragment_detail")
        );
    }

    #[test]
    fn set_missing_destination_is_none() {
        assert_eq!(set_layout(GRAPH, "missing", "fragment_missing"), None);
        assert_eq!(set_layout("", "home", "fragment_home"), None);
    }

    #[test]
    fn validate_accepts_layout_reference() {
        assert_eq!(validate_layout("@layout/fragment_home"), Ok(()));
        assert_eq!(validate_layout("@layout/item_2"), Ok(()));
    }

    #[test]
    fn validate_rejects_bad_names() {
        assert!(validate_layout("fragment_home").is_err());
        assert!(validate_layout("@layout/").is_err());
        assert!(validate_layout("@layout/FragmentHome").is_err());
        assert!(validate_layout("@layout/fragment-home").is_err());
        assert!(validate_layout("@drawable/icon").is_err());
        assert!(validate_layout("@layout/_hidden").is_err());
    }

    #[test]
    fn layout_name_strips_prefix() {
        assert_eq!(
            layout_name("@layout/fragment_home").as_deref(),
            Some("fragment_home")
        );
        assert_eq!(layout_name("fragment_home"), None);
        assert_eq!(layout_name("@layout/"), None);
    }

    #[test]
    fn suggest_matches_exact_and_suffix() {
        let layouts = vec!["fragment_foo".to_string(), "other".to_string()];
        assert_eq!(
            suggest("FooFragment", &layouts).as_deref(),
            Some("fragment_foo")
        );
        let layouts = vec!["foo_fragment".to_string()];
        assert_eq!(
            suggest("FooFragment", &layouts).as_deref(),
            Some("foo_fragment")
        );
        let layouts = vec!["FRAGMENT_FOO".to_string()];
        assert_eq!(
            suggest("FooFragment", &layouts).as_deref(),
            Some("FRAGMENT_FOO")
        );
    }

    #[test]
    fn suggest_none_when_no_layout_matches() {
        assert_eq!(suggest("FooFragment", &["other".to_string()]), None);
        assert_eq!(suggest("FooFragment", &[]), None);
    }

    #[test]
    fn summary_counts_destinations_and_previews() {
        assert_eq!(summary(GRAPH), "3 destination(s), 2 with a preview layout");
        let one = r#"<navigation><fragment android:id="@+id/a" tools:layout="@layout/a" />
            <fragment android:id="@+id/b" /><dialog android:id="@+id/c" /></navigation>"#;
        assert_eq!(summary(one), "3 destination(s), 1 with a preview layout");
    }

    #[test]
    fn empty_document() {
        assert!(parse("").is_empty());
        assert_eq!(summary(""), "0 destination(s), 0 with a preview layout");
    }
}
