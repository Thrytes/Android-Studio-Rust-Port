//! Layout attribute source: where a view attribute's runtime value came from.
//!
//! Parity item RS-788. At runtime a view attribute can be declared on the view
//! itself or inherited from the style the view references. This module parses a
//! layout and its style resources with plain string scanning (std only), then
//! answers which XML style supplied a value so the editor can jump to it.
//! Everything is self-contained so it can be compiled and tested on its own
//! (`rustc --edition 2021 --test src/layoutattrsrc.rs`).

use std::collections::BTreeSet;

/// One attribute declared on a view in a layout file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attr {
    /// View id without the `@+id/` prefix (`title` for `@+id/title`).
    pub view: String,
    /// Attribute name as written (`android:textSize`).
    pub name: String,
    /// Attribute value as written (`20sp`).
    pub value: String,
}

/// One tag found by the scanner, with the byte offsets that bound it.
struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
    closing: bool,
    self_closing: bool,
    /// Byte offset of the opening `<`.
    start: usize,
    /// Byte offset just past the closing `>`.
    end: usize,
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

/// Find `needle` in `hay` starting at `from`.
///
/// Why: the scanner works on bytes so it can look for ASCII delimiters without
/// ever slicing inside a multi-byte UTF-8 sequence.
fn find(hay: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    if from > hay.len() {
        return None;
    }
    if needle.is_empty() {
        return Some(from);
    }
    let mut i = from;
    while i + needle.len() <= hay.len() {
        if &hay[i..i + needle.len()] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Split the input into XML tags, skipping comments, CDATA and declarations.
fn scan_tags(text: &str) -> Vec<Tag> {
    let bytes = text.as_bytes();
    let mut tags = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        // Why: comments, CDATA and declarations contain `<` and `>` that are
        // not tag boundaries, so each is skipped as a whole.
        if bytes[i..].starts_with(b"<!--") {
            match find(bytes, i + 4, b"-->") {
                Some(end) => {
                    i = end + 3;
                    continue;
                }
                None => break,
            }
        }
        if bytes[i..].starts_with(b"<![CDATA[") {
            match find(bytes, i + 9, b"]]>") {
                Some(end) => {
                    i = end + 3;
                    continue;
                }
                None => break,
            }
        }
        if bytes[i..].starts_with(b"<?") {
            match find(bytes, i + 2, b"?>") {
                Some(end) => {
                    i = end + 2;
                    continue;
                }
                None => break,
            }
        }
        if bytes[i..].starts_with(b"<!") {
            match find(bytes, i + 2, b">") {
                Some(end) => {
                    i = end + 1;
                    continue;
                }
                None => break,
            }
        }
        // Find the closing `>` but ignore one inside a quoted value.
        let mut j = i + 1;
        let mut quote: Option<u8> = None;
        while j < bytes.len() {
            let b = bytes[j];
            match quote {
                Some(q) if b == q => quote = None,
                Some(_) => {}
                None if b == b'"' || b == b'\'' => quote = Some(b),
                None if b == b'>' => break,
                None => {}
            }
            j += 1;
        }
        if j >= bytes.len() {
            break;
        }
        let inner = &text[i + 1..j];
        let closing = inner.starts_with('/');
        let inner = inner.strip_prefix('/').unwrap_or(inner);
        let trimmed = inner.trim_end();
        let self_closing = trimmed.ends_with('/');
        let inner = if self_closing {
            trimmed[..trimmed.len() - 1].trim_end()
        } else {
            inner
        };
        let (name, attrs) = parse_tag_inner(inner);
        if !name.is_empty() {
            tags.push(Tag {
                name,
                attrs,
                closing,
                self_closing,
                start: i,
                end: j + 1,
            });
        }
        i = j + 1;
    }
    tags
}

/// Read the element name and `name="value"` pairs from a tag body.
fn parse_tag_inner(inner: &str) -> (String, Vec<(String, String)>) {
    let bytes = inner.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len && is_space(bytes[i]) {
        i += 1;
    }
    let name_start = i;
    while i < len && !is_space(bytes[i]) && bytes[i] != b'/' {
        i += 1;
    }
    let name = inner[name_start..i].to_string();
    let mut attrs = Vec::new();
    loop {
        while i < len && is_space(bytes[i]) {
            i += 1;
        }
        if i >= len || bytes[i] == b'/' {
            break;
        }
        let attr_start = i;
        while i < len && !is_space(bytes[i]) && bytes[i] != b'=' {
            i += 1;
        }
        let attr_name = inner[attr_start..i].to_string();
        while i < len && is_space(bytes[i]) {
            i += 1;
        }
        let mut value = String::new();
        if i < len && bytes[i] == b'=' {
            i += 1;
            while i < len && is_space(bytes[i]) {
                i += 1;
            }
            if i < len && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let value_start = i;
                while i < len && bytes[i] != quote {
                    i += 1;
                }
                value = inner[value_start..i].to_string();
                if i < len {
                    i += 1;
                }
            } else {
                // Why: unquoted values are invalid XML but cheap to tolerate,
                // and stop at whitespace or the self-closing slash.
                let value_start = i;
                while i < len && !is_space(bytes[i]) && bytes[i] != b'/' {
                    i += 1;
                }
                value = inner[value_start..i].to_string();
            }
        }
        if attr_name.is_empty() {
            // Why: a malformed tag must not loop forever on the same byte.
            break;
        }
        attrs.push((attr_name, value));
    }
    (name, attrs)
}

fn attr_value<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(n, _)| n.as_str() == name)
        .map(|(_, v)| v.as_str())
}

/// Strip the resource reference prefix so `@+id/title` and `title` compare equal.
fn id_name(raw: &str) -> &str {
    let raw = raw.trim();
    raw.strip_prefix("@+id/")
        .or_else(|| raw.strip_prefix("@id/"))
        .unwrap_or(raw)
}

/// The part of a namespaced attribute name after the colon (`textSize`).
fn local_name(name: &str) -> &str {
    name.rsplit_once(':')
        .map(|(_, local)| local)
        .unwrap_or(name)
}

/// Strip `@style/` from a style reference (`@style/TextAppearance.Title`).
fn style_name(reference: &str) -> &str {
    let reference = reference.trim();
    ["@style/", "@android:style/", "style/"]
        .iter()
        .find_map(|prefix| reference.strip_prefix(prefix))
        .unwrap_or(reference)
}

/// Parse a layout into one [`Attr`] per attribute of every view that has an id.
///
/// `android:id="@+id/title"` names the view `title`; attributes are sorted by
/// view and then by name so callers get a stable list.
pub fn parse_layout(xml: &str) -> Vec<Attr> {
    let mut attrs = Vec::new();
    for tag in scan_tags(xml) {
        if tag.closing {
            continue;
        }
        // Why: a view is addressed by its id, so a view without one cannot be
        // the target of a jump and its attributes are not collected.
        let Some(id) =
            attr_value(&tag.attrs, "android:id").or_else(|| attr_value(&tag.attrs, "id"))
        else {
            continue;
        };
        let view = id_name(id).to_string();
        for (name, value) in tag.attrs {
            attrs.push(Attr {
                view: view.clone(),
                name,
                value,
            });
        }
    }
    // Why: callers diff and display the list, so a stable order matters more
    // than document order.
    attrs.sort_by(|a, b| a.view.cmp(&b.view).then_with(|| a.name.cmp(&b.name)));
    attrs.dedup();
    attrs
}

/// Parse style resources into `(style name, items)` pairs.
///
/// Each item is `(attribute name, text value)`; styles and their items are
/// sorted by name.
pub fn parse_styles(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let tags = scan_tags(text);
    let mut styles: Vec<(String, Vec<(String, String)>)> = Vec::new();
    let mut current: Option<usize> = None;
    // Why: an item's value is text content, so the opening tag's end offset is
    // remembered until the matching closing tag arrives.
    let mut item: Option<(usize, String, usize)> = None;

    for tag in tags {
        if tag.closing {
            match tag.name.as_str() {
                "item" => {
                    if let Some((style, name, value_start)) = item.take() {
                        if let Some((_, items)) = styles.get_mut(style) {
                            items.push((name, text[value_start..tag.start].trim().to_string()));
                        }
                    }
                }
                "style" => {
                    if let Some((style, name, value_start)) = item.take() {
                        if let Some((_, items)) = styles.get_mut(style) {
                            items.push((name, text[value_start..tag.start].trim().to_string()));
                        }
                    }
                    current = None;
                }
                _ => {}
            }
            continue;
        }
        match tag.name.as_str() {
            "style" => {
                let name = attr_value(&tag.attrs, "name")
                    .unwrap_or_default()
                    .to_string();
                styles.push((name, Vec::new()));
                // Why: a self-closing style has no items and never gets a
                // closing tag, so it must not become the current style.
                current = if tag.self_closing {
                    None
                } else {
                    Some(styles.len() - 1)
                };
            }
            "item" => {
                let Some(style) = current else {
                    continue;
                };
                // Why: flush an item that never saw its closing tag at the next
                // item so one malformed entry cannot swallow the rest.
                if let Some((prev_style, prev_name, prev_start)) = item.take() {
                    if let Some((_, items)) = styles.get_mut(prev_style) {
                        items.push((prev_name, text[prev_start..tag.start].trim().to_string()));
                    }
                }
                let name = attr_value(&tag.attrs, "name")
                    .unwrap_or_default()
                    .to_string();
                if tag.self_closing {
                    if let Some((_, items)) = styles.get_mut(style) {
                        items.push((name, String::new()));
                    }
                } else {
                    item = Some((style, name, tag.end));
                }
            }
            _ => {}
        }
    }

    // Why: callers look styles up by name and diff the item list, so both
    // levels are sorted for a stable result.
    styles.sort_by(|a, b| a.0.cmp(&b.0));
    for (_, items) in styles.iter_mut() {
        items.sort_by(|a, b| a.0.cmp(&b.0));
    }
    styles
}

/// Value declared directly on the view, if any.
pub fn direct<'a>(attrs: &'a [Attr], view: &str, name: &str) -> Option<&'a str> {
    let view = id_name(view);
    // Why: exact names win; the local-name fallback lets a caller ask for
    // `textSize` when the layout wrote `android:textSize`.
    attrs
        .iter()
        .find(|a| a.view.as_str() == view && a.name.as_str() == name)
        .or_else(|| {
            attrs
                .iter()
                .find(|a| a.view.as_str() == view && local_name(&a.name) == local_name(name))
        })
        .map(|a| a.value.as_str())
}

/// The style name and value that supplied an inherited value.
///
/// A direct attribute wins and is reported as `("(direct)", value)`. Otherwise
/// the view's `style` reference is resolved against `styles`; `None` means the
/// value is not declared anywhere the module can see.
pub fn source<'a>(
    attrs: &'a [Attr],
    styles: &'a [(String, Vec<(String, String)>)],
    view: &str,
    name: &str,
) -> Option<(String, String)> {
    // Why: a value declared on the view itself overrides any style, so it is
    // reported as the source instead of the style name.
    if let Some(value) = direct(attrs, view, name) {
        return Some(("(direct)".to_string(), value.to_string()));
    }
    let style_ref = direct(attrs, view, "style")?;
    let style_name = style_name(style_ref);
    let (stored_name, items) = styles.iter().find(|(n, _)| n.as_str() == style_name)?;
    let value = item_value(items, name)?;
    Some((stored_name.clone(), value.to_string()))
}

fn item_value<'a>(items: &'a [(String, String)], name: &str) -> Option<&'a str> {
    items
        .iter()
        .find(|(n, _)| n.as_str() == name)
        .or_else(|| {
            items
                .iter()
                .find(|(n, _)| local_name(n) == local_name(name))
        })
        .map(|(_, v)| v.as_str())
}

/// 1-based line of the `<item name="...">` inside `style` in the styles text.
///
/// This is the jump target for the source picker: the runtime value came from
/// that item, so the editor opens the styles file at that line. Matching uses
/// local names like [`source`], so `textSize` finds `android:textSize`. The
/// scan is line based; an item split across lines is found on its first line.
pub fn item_line(styles_text: &str, style: &str, name: &str) -> Option<u64> {
    let mut current = String::new();
    for (index, line) in styles_text.lines().enumerate() {
        if let Some(start) = line.find("<style") {
            current = tag_attr(&line[start..], "name").unwrap_or_default();
        }
        if current != style {
            continue;
        }
        if let Some(start) = line.find("<item") {
            if tag_attr(&line[start..], "name")
                .is_some_and(|item| local_name(&item) == local_name(name))
            {
                return Some(index as u64 + 1);
            }
        }
    }
    None
}

/// Attribute `name` on the first tag of `fragment`, e.g. `<item name="x">`.
fn tag_attr(fragment: &str, name: &str) -> Option<String> {
    let inner = fragment.strip_prefix('<')?;
    let inner = inner.split('>').next()?;
    let (_, attrs) = parse_tag_inner(inner);
    attr_value(&attrs, name).map(str::to_string)
}

/// One-line counts shown next to the source picker.
pub fn summary(attrs: &[Attr], styles: &[(String, Vec<(String, String)>)]) -> String {
    let views: BTreeSet<&str> = attrs.iter().map(|a| a.view.as_str()).collect();
    format!(
        "{} view(s), {} attribute(s), {} style(s)",
        views.len(),
        attrs.len(),
        styles.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUT: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    android:id="@+id/root"
    android:orientation="vertical">
    <!-- The title inherits its colour from the text appearance. -->
    <TextView
        android:id="@+id/title"
        android:textSize="20sp"
        style="@style/TextAppearance.Title" />
    <Button android:id="@+id/action" android:text="Go" />
</LinearLayout>"#;

    const STYLES: &str = r#"<resources>
    <style name="TextAppearance.Title">
        <item name="android:textSize">18sp</item>
        <item name="android:textColor">#333333</item>
    </style>
    <style name="Widget.Button" parent="Widget">
        <item name="android:padding">4dp</item>
    </style>
</resources>"#;

    #[test]
    fn parse_layout_reads_two_views() {
        let attrs = parse_layout(
            r#"<TextView android:id="@+id/title" android:textSize="20sp" />
               <Button android:id="@+id/ok" android:text="Go" />"#,
        );
        assert_eq!(attrs.len(), 4);
        // Sorted by view then name: `ok` before `title`.
        assert_eq!(attrs[0].view, "ok");
        assert_eq!(attrs[0].name, "android:id");
        assert_eq!(attrs[0].value, "@+id/ok");
        assert_eq!(attrs[1].name, "android:text");
        assert_eq!(attrs[2].view, "title");
        assert_eq!(attrs[2].name, "android:id");
        assert_eq!(attrs[3].name, "android:textSize");
        assert_eq!(attrs[3].value, "20sp");
    }

    #[test]
    fn parse_layout_skips_comments_and_views_without_ids() {
        let attrs = parse_layout(
            r#"<LinearLayout><!-- <TextView android:id="@+id/ghost" /> -->
               <TextView android:text="no id" />
               <Button android:id="@+id/real" /></LinearLayout>"#,
        );
        assert_eq!(attrs.len(), 1);
        assert_eq!(attrs[0].view, "real");
    }

    #[test]
    fn parse_styles_reads_items() {
        let styles = parse_styles(STYLES);
        assert_eq!(styles.len(), 2);
        assert_eq!(styles[0].0, "TextAppearance.Title");
        assert_eq!(
            styles[0].1,
            vec![
                ("android:textColor".to_string(), "#333333".to_string()),
                ("android:textSize".to_string(), "18sp".to_string()),
            ]
        );
        assert_eq!(styles[1].0, "Widget.Button");
        assert_eq!(
            styles[1].1,
            vec![("android:padding".to_string(), "4dp".to_string())]
        );
    }

    #[test]
    fn direct_found_and_missing() {
        let attrs = parse_layout(LAYOUT);
        assert_eq!(direct(&attrs, "title", "android:textSize"), Some("20sp"));
        // The id prefix is accepted on the query side too.
        assert_eq!(
            direct(&attrs, "@+id/title", "android:textSize"),
            Some("20sp")
        );
        assert_eq!(direct(&attrs, "title", "android:textColor"), None);
        assert_eq!(direct(&attrs, "missing", "android:textSize"), None);
    }

    #[test]
    fn source_direct_wins() {
        let attrs = parse_layout(LAYOUT);
        let styles = parse_styles(STYLES);
        assert_eq!(
            source(&attrs, &styles, "title", "android:textSize"),
            Some(("(direct)".to_string(), "20sp".to_string()))
        );
    }

    #[test]
    fn source_from_style() {
        let attrs = parse_layout(LAYOUT);
        let styles = parse_styles(STYLES);
        assert_eq!(
            source(&attrs, &styles, "title", "android:textColor"),
            Some(("TextAppearance.Title".to_string(), "#333333".to_string()))
        );
    }

    #[test]
    fn source_missing_none() {
        let attrs = parse_layout(LAYOUT);
        let styles = parse_styles(STYLES);
        // No direct value and no style on the view.
        assert_eq!(source(&attrs, &styles, "action", "android:textColor"), None);
        // Style exists but does not define the attribute.
        assert_eq!(source(&attrs, &styles, "title", "android:padding"), None);
        // Unknown view.
        assert_eq!(source(&attrs, &styles, "missing", "android:textSize"), None);
    }

    #[test]
    fn item_line_finds_the_jump_target() {
        assert_eq!(
            item_line(STYLES, "TextAppearance.Title", "android:textColor"),
            Some(4)
        );
        // Local-name matching: the query may omit the android: prefix.
        assert_eq!(
            item_line(STYLES, "TextAppearance.Title", "textSize"),
            Some(3)
        );
        assert_eq!(item_line(STYLES, "Missing", "android:textColor"), None);
        assert_eq!(
            item_line(STYLES, "TextAppearance.Title", "android:padding"),
            None
        );
    }

    #[test]
    fn summary_counts_views_attributes_and_styles() {
        let attrs = parse_layout(
            r#"<TextView android:id="@+id/a" android:text="x" />
               <Button android:id="@+id/b" />"#,
        );
        let styles = parse_styles(r#"<style name="S"><item name="android:text">y</item></style>"#);
        assert_eq!(
            summary(&attrs, &styles),
            "2 view(s), 3 attribute(s), 1 style(s)"
        );
    }

    #[test]
    fn empty_xml() {
        assert!(parse_layout("").is_empty());
        assert!(parse_styles("").is_empty());
        assert_eq!(direct(&[], "title", "android:textSize"), None);
        assert_eq!(source(&[], &[], "title", "android:textSize"), None);
        assert_eq!(summary(&[], &[]), "0 view(s), 0 attribute(s), 0 style(s)");
    }
}
