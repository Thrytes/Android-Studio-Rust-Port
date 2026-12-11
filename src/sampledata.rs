//! Design-time sample data for layout previews.
//!
//! The `tools` namespace exists only for the IDE: `tools:text` shows a
//! placeholder in the preview while `android:text` is what ships in the APK.
//! This module reads those attributes, decides what the preview should render,
//! and can strip every `tools:` attribute before a layout is treated as runtime
//! XML.
//!
//! Everything is std only, so the module compiles and tests on its own as a
//! crate root.

/// One attribute of a start tag plus the source span needed to cut it out.
struct Attr<'a> {
    name: &'a str,
    value: &'a str,
    /// Start of the whitespace separating this attribute from what precedes it.
    ws_start: usize,
    /// Just after the closing quote (or after the name for a boolean attribute).
    end: usize,
}

/// A parsed start tag. `end` is just after the closing `>`.
struct Tag<'a> {
    name: &'a str,
    attrs: Vec<Attr<'a>>,
    end: usize,
}

/// Character allowed in an XML tag or attribute name.
fn is_name_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':')
}

/// End of the comment, CDATA section or declaration starting at `start`.
///
/// `None` means it is unterminated, so callers stop instead of looping.
fn skip_markup_block(text: &str, start: usize) -> Option<usize> {
    if text[start..].starts_with("<!--") {
        return text[start + 4..].find("-->").map(|end| start + 4 + end + 3);
    }
    if text[start..].starts_with("<![CDATA[") {
        return text[start + 9..].find("]]>").map(|end| start + 9 + end + 3);
    }
    text[start..].find('>').map(|end| start + end + 1)
}

/// Offset of the next start tag at or after `from`.
///
/// Comments, CDATA, declarations and closing tags are skipped: only a real
/// opening tag is returned.
fn next_start_tag(text: &str, from: usize) -> Option<usize> {
    let mut index = from;
    while let Some(offset) = text[index..].find('<') {
        index += offset;
        let rest = &text[index..];
        if rest.starts_with("<!--")
            || rest.starts_with("<![CDATA[")
            || rest.starts_with("<?")
            || rest.starts_with("<!")
            || rest.starts_with("</")
        {
            index = skip_markup_block(text, index)?;
            continue;
        }
        return Some(index);
    }
    None
}

/// Parse the start tag beginning at `start` (which must be `<`).
///
/// Quotes are tracked while scanning, so a `>` or a space inside an attribute
/// value does not end the tag. `None` means the tag is malformed or truncated.
fn parse_start_tag(text: &str, start: usize) -> Option<Tag<'_>> {
    let bytes = text.as_bytes();
    let mut index = start + 1;
    let name_start = index;
    while index < bytes.len() && is_name_char(bytes[index]) {
        index += 1;
    }
    if index == name_start {
        return None;
    }
    let name = &text[name_start..index];
    let mut attrs = Vec::new();
    loop {
        // Remember where the separator starts: removing an attribute must take
        // the whitespace in front of it, or the tag would keep a double gap.
        let ws_start = index;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        match bytes.get(index) {
            Some(b'>') => {
                return Some(Tag {
                    name,
                    attrs,
                    end: index + 1,
                })
            }
            Some(b'/') if bytes.get(index + 1) == Some(&b'>') => {
                return Some(Tag {
                    name,
                    attrs,
                    end: index + 2,
                })
            }
            Some(_) => {}
            None => return None,
        }

        let attr_start = index;
        while index < bytes.len()
            && !bytes[index].is_ascii_whitespace()
            && !matches!(bytes[index], b'=' | b'>' | b'/')
        {
            index += 1;
        }
        if index == attr_start {
            // Stray byte: skip it so a malformed tag cannot loop forever.
            index += 1;
            continue;
        }
        let attr_name = &text[attr_start..index];
        let name_end = index;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if bytes.get(index) != Some(&b'=') {
            // Boolean attribute: the value span collapses at the name end.
            attrs.push(Attr {
                name: attr_name,
                value: "",
                ws_start,
                end: name_end,
            });
            continue;
        }
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let quote = match bytes.get(index) {
            Some(&quote) if quote == b'"' || quote == b'\'' => quote,
            _ => return None,
        };
        index += 1;
        let value_start = index;
        while index < bytes.len() && bytes[index] != quote {
            index += 1;
        }
        if index >= bytes.len() {
            return None;
        }
        let value = &text[value_start..index];
        index += 1; // closing quote
        attrs.push(Attr {
            name: attr_name,
            value,
            ws_start,
            end: index,
        });
    }
}

/// Attributes of the first XML start tag in `text`, in source order.
///
/// Comments, declarations and closing tags before the tag are skipped. Values
/// are returned raw: entities and `@` references are not resolved here.
pub fn attributes(text: &str) -> Vec<(String, String)> {
    let mut from = 0;
    while let Some(start) = next_start_tag(text, from) {
        if let Some(tag) = parse_start_tag(text, start) {
            return tag
                .attrs
                .into_iter()
                .map(|attr| (attr.name.to_string(), attr.value.to_string()))
                .collect();
        }
        // Malformed tag: keep looking after it.
        from = start + 1;
    }
    Vec::new()
}

/// Value of the first attribute named `name`.
fn find_attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(attr, _)| attr == name)
        .map(|(_, value)| value.as_str())
}

/// Text the design preview should show, preferring `tools:text`.
///
/// A value starting with `@` is returned verbatim: it is a resource reference,
/// and resolving it belongs to the preview, not to this module. `android:text`
/// is the fallback so a layout without sample data still previews its real
/// text.
pub fn design_text(attrs: &[(String, String)]) -> Option<String> {
    find_attr(attrs, "tools:text")
        .or_else(|| find_attr(attrs, "android:text"))
        .map(str::to_string)
}

/// Text that ships with the app: only `android:text` is read at runtime.
pub fn runtime_text(attrs: &[(String, String)]) -> Option<String> {
    find_attr(attrs, "android:text").map(str::to_string)
}

/// Placeholder text for a widget that has no sample data of its own.
pub fn sample_for(tag: &str) -> &'static str {
    match tag {
        "TextView" => "Sample text",
        "EditText" => "Sample input",
        "Button" => "Button",
        _ => "Sample",
    }
}

/// What the preview renders: explicit design text, else a widget placeholder.
pub fn resolve_text(attrs: &[(String, String)], tag: &str) -> String {
    design_text(attrs).unwrap_or_else(|| sample_for(tag).to_string())
}

/// Remove every `tools:` attribute from the start tags in `text`.
///
/// The whitespace separating a removed attribute from the previous token goes
/// with it, while everything else - comments, text nodes, declarations,
/// closing tags, quote style and the remaining attributes - is copied
/// unchanged. This turns a design-time layout into runtime XML.
pub fn strip_tools(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut from = 0;
    while let Some(start) = next_start_tag(text, from) {
        let Some(tag) = parse_start_tag(text, start) else {
            from = start + 1;
            continue;
        };
        out.push_str(&text[copied..start]);
        out.push('<');
        out.push_str(tag.name);
        for attr in &tag.attrs {
            if !attr.name.starts_with("tools:") {
                out.push_str(&text[attr.ws_start..attr.end]);
            }
        }
        // After the last attribute there is only whitespace and `>` or `/>`;
        // copying it as authored keeps self-closing tags spaced as they were.
        let tail_start = tag
            .attrs
            .last()
            .map_or(start + 1 + tag.name.len(), |attr| attr.end);
        out.push_str(&text[tail_start..tag.end]);
        copied = tag.end;
        from = tag.end;
    }
    out.push_str(&text[copied..]);
    out
}

/// Whether the design-time text can also reach the running app.
///
/// `tools:text` alone is preview-only, so it never ships. Once `android:text`
/// is present the runtime reads that value instead, and a layout without any
/// `tools:text` has nothing sample-only to leak.
pub fn ships_as_runtime(text: &str) -> bool {
    let attrs = attributes(text);
    let has_tools = attrs.iter().any(|(name, _)| name == "tools:text");
    let has_android = attrs.iter().any(|(name, _)| name == "android:text");
    !(has_tools && !has_android)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn attributes_come_from_the_first_start_tag() {
        let xml = "<?xml version=\"1.0\"?>\n\
                   <!-- <Button tools:text=\"ignored\" /> -->\n\
                   <TextView\n    android:id=\"@+id/title\"\n    android:text=\"Hello\"\n    tools:text=\"Preview\" />";
        let attrs = attributes(xml);
        assert_eq!(attrs.len(), 3);
        assert_eq!(attrs[0], pairs(&[("android:id", "@+id/title")])[0]);
        assert_eq!(attrs[1], pairs(&[("android:text", "Hello")])[0]);
        assert_eq!(attrs[2], pairs(&[("tools:text", "Preview")])[0]);
    }

    #[test]
    fn quoted_values_keep_spaces_and_angle_brackets() {
        let xml = r#"<TextView android:text="Hello, world > everyone" tools:text='two words' />"#;
        let attrs = attributes(xml);
        assert_eq!(attrs[0].1, "Hello, world > everyone");
        assert_eq!(attrs[1].1, "two words");
    }

    #[test]
    fn comments_before_the_tag_are_skipped() {
        let xml = "<!-- <Button tools:text=\"ignored\" /> --><TextView android:text=\"Real\" />";
        assert_eq!(attributes(xml), pairs(&[("android:text", "Real")]));
    }

    #[test]
    fn tools_text_wins_over_android_text() {
        let attrs = pairs(&[("android:text", "Runtime"), ("tools:text", "Preview")]);
        assert_eq!(design_text(&attrs).as_deref(), Some("Preview"));
        assert_eq!(runtime_text(&attrs).as_deref(), Some("Runtime"));
    }

    #[test]
    fn tools_text_reference_is_returned_verbatim() {
        let attrs = pairs(&[("tools:text", "@string/placeholder")]);
        assert_eq!(design_text(&attrs).as_deref(), Some("@string/placeholder"));
    }

    #[test]
    fn android_text_is_the_fallback() {
        let attrs = pairs(&[("android:text", "Real")]);
        assert_eq!(design_text(&attrs).as_deref(), Some("Real"));
        assert_eq!(design_text(&[]), None);
        assert_eq!(runtime_text(&attrs).as_deref(), Some("Real"));
        assert_eq!(runtime_text(&pairs(&[("tools:text", "Preview")])), None);
    }

    #[test]
    fn sample_text_matches_the_widget() {
        assert_eq!(sample_for("TextView"), "Sample text");
        assert_eq!(sample_for("EditText"), "Sample input");
        assert_eq!(sample_for("Button"), "Button");
        assert_eq!(sample_for("ImageView"), "Sample");
    }

    #[test]
    fn resolve_text_prefers_design_text() {
        assert_eq!(resolve_text(&[], "TextView"), "Sample text");
        assert_eq!(resolve_text(&[], "Button"), "Button");
        assert_eq!(
            resolve_text(&pairs(&[("tools:text", "Preview")]), "EditText"),
            "Preview"
        );
    }

    #[test]
    fn strip_tools_removes_only_tools_attributes() {
        let xml = "<TextView android:text=\"Real\" tools:text=\"Preview\" \
                   android:id=\"@+id/tv\" tools:visibility=\"gone\" />";
        assert_eq!(
            strip_tools(xml),
            "<TextView android:text=\"Real\" android:id=\"@+id/tv\" />"
        );

        // Comments and closing tags are untouched; every start tag is cleaned.
        let layout = "<!-- keep tools:text here -->\n\
                      <TextView tools:text=\"a\" android:text=\"b\">\n  \
                      <Button tools:visibility=\"gone\" android:text=\"Go\" />\n\
                      </TextView>";
        assert_eq!(
            strip_tools(layout),
            "<!-- keep tools:text here -->\n\
             <TextView android:text=\"b\">\n  \
             <Button android:text=\"Go\" />\n\
             </TextView>"
        );
    }

    #[test]
    fn strip_tools_keeps_the_tag_close() {
        assert_eq!(
            strip_tools("<TextView android:text=\"Real\" tools:text=\"Preview\" />"),
            "<TextView android:text=\"Real\" />"
        );
        assert_eq!(
            strip_tools("<TextView tools:text=\"Preview\">"),
            "<TextView>"
        );
    }

    #[test]
    fn ships_as_runtime_only_when_android_text_is_present() {
        assert!(!ships_as_runtime("<TextView tools:text=\"Preview\" />"));
        assert!(ships_as_runtime(
            "<TextView tools:text=\"Preview\" android:text=\"Real\" />"
        ));
        assert!(ships_as_runtime("<TextView android:text=\"Real\" />"));
        assert!(ships_as_runtime("<TextView />"));
    }
}
