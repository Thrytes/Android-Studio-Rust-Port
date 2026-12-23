//! Extract a selected XML subtree into a reusable layout (RS-528).
//!
//! Android layouts are edited as text, so a full XML parser is not needed
//! here: the scanner walks tags, skips comments, CDATA and processing
//! instructions, and keeps byte offsets into the original source. Extracted
//! text is copied verbatim, which preserves the user's indentation, attribute
//! quoting and namespace prefixes.
//!
//! `subtree` numbers *elements* (start tags), not tags: closing tags are not
//! counted and a self-closing tag is one element. Tag indices are pre-order,
//! so the root is index 0 and children follow in document order.
//!
//! The file name of an extracted layout is not part of XML. `extract` records
//! it in a header comment and `summary` reads it back, falling back to the
//! root id or root tag name when the source was written by hand.

/// One tag found by the scanner.
struct Tag<'a> {
    /// Element name, exactly as written (namespace prefix included).
    name: &'a str,
    /// Byte offset of the opening `<`.
    start: usize,
    /// Byte offset just past the closing `>`.
    end: usize,
    /// Whether this is `</name>`.
    closing: bool,
    /// Whether this is `<name ... />`.
    self_closing: bool,
}

/// First tag at or after `from`, skipping text and non-element markup.
///
/// Returns `None` when the input ends or when a construct is unterminated
/// (an unclosed comment, an unterminated tag). Callers treat that as "no more
/// tags" rather than panicking on a buffer that is halfway through an edit.
fn next_tag<'a>(xml: &'a str, from: usize) -> Option<Tag<'a>> {
    let mut i = from;
    while i < xml.len() {
        let rest = &xml[i..];
        if !rest.starts_with('<') {
            // `<` is ASCII, so stepping one byte cannot split a UTF-8 char.
            i += 1;
            continue;
        }
        if let Some(comment) = rest.strip_prefix("<!--") {
            i += 4 + comment.find("-->")? + 3;
        } else if let Some(cdata) = rest.strip_prefix("<![CDATA[") {
            i += 9 + cdata.find("]]>")? + 3;
        } else if let Some(pi) = rest.strip_prefix("<?") {
            i += 2 + pi.find("?>")? + 2;
        } else if let Some(decl) = rest.strip_prefix("<!") {
            // DOCTYPE or another declaration. Android resources do not use an
            // internal subset, so the first `>` ends it.
            i += 2 + decl.find('>')? + 1;
        } else {
            let end = tag_end(xml, i)?;
            let inner = &xml[i + 1..end - 1];
            let closing = inner.starts_with('/');
            let body = inner.strip_prefix('/').unwrap_or(inner).trim_end();
            let self_closing = body.ends_with('/');
            let body = body.strip_suffix('/').unwrap_or(body);
            let name_start = body.find(|c: char| !c.is_whitespace())?;
            let name_end = body[name_start..]
                .find(char::is_whitespace)
                .map(|offset| name_start + offset)
                .unwrap_or(body.len());
            return Some(Tag {
                name: &body[name_start..name_end],
                start: i,
                end,
                closing,
                self_closing,
            });
        }
    }
    None
}

/// Byte offset just past the `>` that ends the tag starting at `start`.
///
/// Quotes are tracked so a `>` inside an attribute value does not end the tag.
fn tag_end(xml: &str, start: usize) -> Option<usize> {
    let bytes = xml.as_bytes();
    let mut quote = 0u8;
    let mut i = start + 1;
    while i < bytes.len() {
        let byte = bytes[i];
        if quote != 0 {
            if byte == quote {
                quote = 0;
            }
        } else if byte == b'"' || byte == b'\'' {
            quote = byte;
        } else if byte == b'>' {
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

/// Attributes of one tag as `(name, value)` in source order.
///
/// Values are copied verbatim: entity references such as `&amp;` stay
/// escaped, because the caller writes them straight back into XML.
fn attributes_of(xml: &str, tag: &Tag<'_>) -> Vec<(String, String)> {
    let inner = &xml[tag.start + 1..tag.end - 1];
    let body = inner.strip_prefix('/').unwrap_or(inner).trim_start();
    let name_end = body
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(body.len());
    let rest = body[name_end..].trim_end();
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    parse_attributes(rest)
}

/// Parse the `name="value"` part of a tag.
///
/// Malformed pieces (a bare name without `=`, a stray separator) are skipped
/// instead of rejected so a partially typed tag still yields what it can.
fn parse_attributes(input: &str) -> Vec<(String, String)> {
    let bytes = input.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
            && bytes[i] != b'>'
        {
            i += 1;
        }
        if name_start == i {
            i += 1; // stray `=` or `/`
            continue;
        }
        let name = &input[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let value_start;
        let value_end;
        if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
            let quote = bytes[i];
            i += 1;
            value_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            value_end = i;
            if i < bytes.len() {
                i += 1;
            }
        } else {
            value_start = i;
            while i < bytes.len()
                && !bytes[i].is_ascii_whitespace()
                && bytes[i] != b'>'
                && bytes[i] != b'/'
            {
                i += 1;
            }
            value_end = i;
        }
        out.push((name.to_string(), input[value_start..value_end].to_string()));
    }
    out
}

/// First attribute with exactly this name.
fn attribute<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// Byte offsets and text of the `tag_index`-th element (0-based, pre-order).
///
/// Only complete elements are returned: an unclosed or mismatched tag makes
/// the whole lookup `None` instead of producing a half element.
pub fn subtree(xml: &str, tag_index: usize) -> Option<(usize, usize, String)> {
    // Open elements, oldest first: (name, start offset, pre-order index).
    let mut stack: Vec<(&str, usize, usize)> = Vec::new();
    let mut next_index = 0usize;
    let mut cursor = 0usize;

    while let Some(tag) = next_tag(xml, cursor) {
        cursor = tag.end;
        if tag.closing {
            let (name, start, index) = stack.pop()?;
            if name != tag.name {
                return None;
            }
            if index == tag_index {
                return Some((start, tag.end, xml[start..tag.end].to_string()));
            }
        } else if tag.self_closing {
            if next_index == tag_index {
                return Some((tag.start, tag.end, xml[tag.start..tag.end].to_string()));
            }
            next_index += 1;
        } else {
            stack.push((tag.name, tag.start, next_index));
            next_index += 1;
        }
    }
    None
}

/// Attributes of the subtree's root tag, in source order.
pub fn root_attributes(subtree: &str) -> Vec<(String, String)> {
    match next_tag(subtree, 0) {
        Some(tag) if !tag.closing => attributes_of(subtree, &tag),
        _ => Vec::new(),
    }
}

/// Build the `<include>` line for an extracted layout.
///
/// The id is kept so code that already finds the view by id keeps working
/// after the extraction. Size attributes must be repeated on `<include>`,
/// otherwise the included root is measured with the defaults and the preview
/// changes shape.
pub fn include_line(layout: &str, attrs: &[(String, String)]) -> String {
    let name = layout.strip_prefix("@layout/").unwrap_or(layout);
    let mut line = format!("<include layout=\"@layout/{name}\"");
    if let Some(id) = attribute(attrs, "android:id") {
        line.push_str(&format!(" android:id=\"{id}\""));
    }
    for dimension in ["layout_width", "layout_height"] {
        let value = attribute(attrs, &format!("android:{dimension}"))
            .or_else(|| attribute(attrs, dimension));
        if let Some(value) = value {
            line.push_str(&format!(" android:{dimension}=\"{value}\""));
        }
    }
    line.push_str(" />");
    line
}

/// Split `xml` into `(new layout source, consuming layout)`.
///
/// The subtree becomes the root of the new layout. In the consuming layout it
/// is replaced by the include line, keeping the original indentation that
/// preceded the tag; the id travels with the include so references stay valid.
/// Namespace declarations in scope at the subtree are copied onto its new root
/// when the subtree uses them, so the extracted layout stays valid on its own.
pub fn extract(xml: &str, tag_index: usize, layout_name: &str) -> Option<(String, String)> {
    let (start, end, text) = subtree(xml, tag_index)?;
    let attrs = root_attributes(&text);
    let text = ensure_namespaces(&text, &namespaces_before(xml, start));
    let file = if layout_name.ends_with(".xml") {
        layout_name.to_string()
    } else {
        format!("{layout_name}.xml")
    };
    // The file name is not part of the XML, so record it in a comment; that is
    // what `summary` reads back when it reports the extracted layout.
    let new_layout = format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!-- {file} -->\n{text}");
    let include = include_line(layout_name, &attrs);
    let mut consumer = String::with_capacity(xml.len() - (end - start) + include.len());
    consumer.push_str(&xml[..start]);
    consumer.push_str(&include);
    consumer.push_str(&xml[end..]);
    Some((new_layout, consumer))
}

/// `xmlns:` declarations in scope at `position`, later declarations winning.
fn namespaces_before(xml: &str, position: usize) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut cursor = 0;
    while let Some(tag) = next_tag(xml, cursor) {
        if tag.start >= position {
            break;
        }
        cursor = tag.end;
        if tag.closing {
            continue;
        }
        for (name, value) in attributes_of(xml, &tag) {
            if !name.starts_with("xmlns") {
                continue;
            }
            match found.iter_mut().find(|(known, _)| *known == name) {
                Some(existing) => existing.1 = value,
                None => found.push((name, value)),
            }
        }
    }
    found
}

/// Add inherited namespace declarations the root tag lacks but the subtree uses.
fn ensure_namespaces(text: &str, inherited: &[(String, String)]) -> String {
    let Some(tag) = next_tag(text, 0) else {
        return text.to_string();
    };
    if tag.closing {
        return text.to_string();
    }
    let attrs = attributes_of(text, &tag);
    let mut additions = String::new();
    for (name, value) in inherited {
        let Some(prefix) = name.strip_prefix("xmlns:") else {
            continue;
        };
        if attrs.iter().any(|(known, _)| known == name) || !text.contains(&format!("{prefix}:")) {
            continue;
        }
        additions.push_str(&format!(" {name}=\"{value}\""));
    }
    if additions.is_empty() {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let mut at = tag.end - 1;
    while at > tag.start && bytes[at - 1].is_ascii_whitespace() {
        at -= 1;
    }
    if at > tag.start && bytes[at - 1] == b'/' {
        at -= 1;
    }
    while at > tag.start && bytes[at - 1].is_ascii_whitespace() {
        at -= 1;
    }
    let mut out = String::with_capacity(text.len() + additions.len());
    out.push_str(&text[..at]);
    out.push_str(&additions);
    out.push_str(&text[at..]);
    out
}

/// Check that `xml` has balanced tags and exactly one root element.
pub fn validate(xml: &str) -> Result<(), String> {
    let mut stack: Vec<&str> = Vec::new();
    let mut roots = 0usize;
    let mut cursor = 0usize;

    while let Some(tag) = next_tag(xml, cursor) {
        cursor = tag.end;
        if tag.closing {
            match stack.pop() {
                Some(open) if open == tag.name => {}
                Some(open) => return Err(format!("</{}> closes <{}>", tag.name, open)),
                None => return Err(format!("unexpected </{}>", tag.name)),
            }
        } else {
            if stack.is_empty() {
                roots += 1;
                if roots > 1 {
                    return Err("more than one root element".to_string());
                }
            }
            if !tag.self_closing {
                stack.push(tag.name);
            }
        }
    }

    if let Some(open) = stack.last() {
        return Err(format!("unclosed <{open}>"));
    }
    if roots == 0 {
        return Err("no root element".to_string());
    }
    Ok(())
}

/// Number of top-level elements. A valid layout has exactly one.
fn root_count(xml: &str) -> usize {
    let mut depth = 0usize;
    let mut roots = 0usize;
    let mut cursor = 0usize;
    while let Some(tag) = next_tag(xml, cursor) {
        cursor = tag.end;
        if tag.closing {
            depth = depth.saturating_sub(1);
        } else if tag.self_closing {
            if depth == 0 {
                roots += 1;
            }
        } else {
            if depth == 0 {
                roots += 1;
            }
            depth += 1;
        }
    }
    roots
}

/// File name for a layout source: header comment, then root id, then tag.
fn layout_file_name(new_layout: &str) -> String {
    if let Some(name) = first_line_file_name(new_layout) {
        return name;
    }
    if let Some(name) = comment_file_name(new_layout) {
        return name;
    }
    if let Some(tag) = next_tag(new_layout, 0) {
        let attrs = attributes_of(new_layout, &tag);
        if let Some(id) = attribute(&attrs, "android:id") {
            let bare = id
                .strip_prefix("@+id/")
                .or_else(|| id.strip_prefix("@id/"))
                .unwrap_or(id);
            let snake = snake_case(bare);
            if !snake.is_empty() {
                return format!("{snake}.xml");
            }
        }
        let local = tag.name.rsplit(':').next().unwrap_or(tag.name);
        let snake = snake_case(local);
        if !snake.is_empty() {
            return format!("{snake}.xml");
        }
    }
    "layout.xml".to_string()
}

/// A bare first line such as `fragment_header.xml` is treated as the name.
fn first_line_file_name(text: &str) -> Option<String> {
    let first = text.lines().next()?.trim();
    if first.ends_with(".xml") && !first.contains('<') {
        Some(first.to_string())
    } else {
        None
    }
}

/// First comment whose whole body is an XML file name.
fn comment_file_name(text: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(body) = trimmed
            .strip_prefix("<!--")
            .and_then(|rest| rest.strip_suffix("-->"))
        else {
            continue;
        };
        let body = body.trim();
        if body.ends_with(".xml") {
            return Some(body.to_string());
        }
    }
    None
}

/// CamelCase to snake_case, used only to guess a file name from a tag or id.
fn snake_case(name: &str) -> String {
    let mut out = String::new();
    let mut previous_was_word = false;
    for ch in name.chars() {
        if ch.is_alphanumeric() {
            if ch.is_uppercase() && previous_was_word {
                out.push('_');
            }
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            previous_was_word = ch.is_lowercase() || ch.is_ascii_digit();
        } else {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            previous_was_word = false;
        }
    }
    out.trim_matches('_').to_string()
}

/// One-line overview: `fragment_header.xml: 1 root, 5 line(s)`.
pub fn summary(new_layout: &str) -> String {
    format!(
        "{}: {} root, {} line(s)",
        layout_file_name(new_layout),
        root_count(new_layout),
        new_layout.lines().count()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUT: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    android:layout_width="match_parent"
    android:layout_height="match_parent">

    <TextView
        android:id="@+id/title"
        android:layout_width="wrap_content"
        android:layout_height="wrap_content"
        android:text="Hello" />

    <FrameLayout
        android:id="@+id/header"
        android:layout_width="match_parent"
        android:layout_height="wrap_content">
        <ImageView
            android:id="@+id/icon"
            android:layout_width="48dp"
            android:layout_height="48dp" />
    </FrameLayout>
</LinearLayout>
"#;

    #[test]
    fn subtree_finds_first_element() {
        let (start, end, text) = subtree(LAYOUT, 0).expect("root");
        assert_eq!(start, LAYOUT.find("<LinearLayout").unwrap());
        assert_eq!(
            end,
            LAYOUT.find("</LinearLayout>").unwrap() + "</LinearLayout>".len()
        );
        assert_eq!(text, LAYOUT[start..end]);
        assert!(text.starts_with("<LinearLayout"));
        assert!(text.ends_with("</LinearLayout>"));
    }

    #[test]
    fn subtree_finds_nested_element() {
        let (start, end, text) = subtree(LAYOUT, 2).expect("FrameLayout");
        assert_eq!(text, LAYOUT[start..end]);
        assert!(text.starts_with("<FrameLayout"));
        assert!(text.ends_with("</FrameLayout>"));
        assert!(text.contains("<ImageView"));

        let (_, _, icon) = subtree(LAYOUT, 3).expect("ImageView");
        assert!(icon.starts_with("<ImageView"));
        assert!(icon.ends_with("/>"));
        assert!(!icon.contains("FrameLayout"));
    }

    #[test]
    fn subtree_out_of_range_is_none() {
        assert_eq!(subtree(LAYOUT, 4), None);
        assert_eq!(subtree("", 0), None);
        assert_eq!(subtree("<a>", 1), None);
    }

    #[test]
    fn root_attributes_parses_root_tag() {
        let (_, _, text) = subtree(LAYOUT, 2).expect("FrameLayout");
        assert_eq!(
            root_attributes(&text),
            vec![
                ("android:id".to_string(), "@+id/header".to_string()),
                (
                    "android:layout_width".to_string(),
                    "match_parent".to_string()
                ),
                (
                    "android:layout_height".to_string(),
                    "wrap_content".to_string()
                ),
            ]
        );
        assert!(root_attributes("not xml").is_empty());
    }

    #[test]
    fn include_line_copies_id_and_dimensions() {
        let attrs = vec![
            ("android:id".to_string(), "@+id/header".to_string()),
            (
                "android:layout_width".to_string(),
                "match_parent".to_string(),
            ),
            (
                "android:layout_height".to_string(),
                "wrap_content".to_string(),
            ),
            ("android:background".to_string(), "@color/white".to_string()),
        ];
        assert_eq!(
            include_line("fragment_header", &attrs),
            "<include layout=\"@layout/fragment_header\" android:id=\"@+id/header\" \
             android:layout_width=\"match_parent\" android:layout_height=\"wrap_content\" />"
        );
        assert_eq!(
            include_line("@layout/plain", &[]),
            "<include layout=\"@layout/plain\" />"
        );
    }

    #[test]
    fn extract_moves_subtree_and_keeps_id() {
        let (new_layout, consumer) = extract(LAYOUT, 2, "fragment_header").expect("extract");
        assert!(new_layout.starts_with(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!-- fragment_header.xml -->\n<FrameLayout"
        ));
        assert!(new_layout.contains("<ImageView"));
        assert!(new_layout.ends_with("</FrameLayout>"));

        assert!(!consumer.contains("<FrameLayout"));
        assert!(!consumer.contains("<ImageView"));
        assert!(consumer.contains(
            "<include layout=\"@layout/fragment_header\" android:id=\"@+id/header\" \
             android:layout_width=\"match_parent\" android:layout_height=\"wrap_content\" />"
        ));
        assert!(consumer.contains("<TextView"));
        assert!(consumer.contains("</LinearLayout>"));
    }

    #[test]
    fn extract_keeps_inherited_namespaces() {
        let xml = "<?xml version=\"1.0\"?>\n<LinearLayout xmlns:android=\"http://schemas.android.com/apk/res/android\" xmlns:app=\"http://schemas.android.com/apk/res-auto\">\n    <FrameLayout android:id=\"@+id/header\" app:layout_scrollFlags=\"scroll\" />\n</LinearLayout>";
        let (new_layout, _) = extract(xml, 1, "fragment_header").expect("extract");
        // The declarations lived on the ancestor, not on the extracted root.
        assert!(new_layout.contains("xmlns:android="), "{new_layout}");
        assert!(new_layout.contains("xmlns:app="), "{new_layout}");
        assert!(new_layout.contains("<FrameLayout"), "{new_layout}");
        assert_eq!(validate(&new_layout), Ok(()));
    }

    #[test]
    fn validate_accepts_one_balanced_root() {
        assert_eq!(validate(LAYOUT), Ok(()));
        assert_eq!(validate("<a><b /></a>"), Ok(()));
    }

    #[test]
    fn validate_rejects_unbalanced_or_multiple_roots() {
        assert!(validate("<a><b></a>").is_err());
        assert!(validate("<a>").is_err());
        assert!(validate("</a>").is_err());
        assert!(validate("<a/><b/>").is_err());
        assert!(validate("").is_err());
    }

    #[test]
    fn summary_counts_root_and_lines() {
        let source = "<?xml version=\"1.0\"?>\n<!-- fragment_header.xml -->\n\
                      <LinearLayout>\n    <TextView />\n</LinearLayout>";
        assert_eq!(summary(source), "fragment_header.xml: 1 root, 5 line(s)");
    }

    #[test]
    fn empty_input_is_handled() {
        assert_eq!(subtree("", 0), None);
        assert!(root_attributes("").is_empty());
        assert_eq!(
            include_line("empty", &[]),
            "<include layout=\"@layout/empty\" />"
        );
        assert!(validate("").is_err());
        assert_eq!(summary(""), "layout.xml: 0 root, 0 line(s)");
    }
}
