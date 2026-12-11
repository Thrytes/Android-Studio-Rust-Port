//! Adding one named value (`string`, `color`, `dimen`, `bool` or `integer`) to
//! an Android `values/*.xml` file.
//!
//! This is the model half of the "New values resource" action: validate the
//! name and value, render the XML element, and splice it into an existing
//! `<resources>` document while keeping the file's indentation and the
//! `(tag, name)` ordering Android Studio uses. The module is std-only and has
//! no `crate::` references, so it can be compiled and tested on its own.

/// Indentation used when the document has no entry to copy it from.
const DEFAULT_INDENT: &str = "    ";

/// The value resource kinds this module understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    String,
    Color,
    Dimen,
    Bool,
    Integer,
}

/// Kind/tag pairs used by both [`parse_kind`] and [`tag`].
const KINDS: [(&str, ValueKind); 5] = [
    ("string", ValueKind::String),
    ("color", ValueKind::Color),
    ("dimen", ValueKind::Dimen),
    ("bool", ValueKind::Bool),
    ("integer", ValueKind::Integer),
];

/// Maps an XML tag to the value kind it declares.
pub fn parse_kind(tag: &str) -> Option<ValueKind> {
    KINDS
        .iter()
        .find(|(known, _)| *known == tag)
        .map(|(_, kind)| *kind)
}

/// XML tag for a value kind; inverse of [`parse_kind`].
pub fn tag(kind: ValueKind) -> &'static str {
    match kind {
        ValueKind::String => "string",
        ValueKind::Color => "color",
        ValueKind::Dimen => "dimen",
        ValueKind::Bool => "bool",
        ValueKind::Integer => "integer",
    }
}

/// One named value to add to a values file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueEntry {
    pub kind: ValueKind,
    pub name: String,
    pub value: String,
}

/// Checks an Android resource name: non-empty, lowercase ASCII letters,
/// digits and `_`, and never starting with a digit.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("resource name must not be empty".to_string());
    }
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(format!(
            "resource name '{name}' must not start with a digit"
        ));
    }
    if let Some(bad) = name
        .chars()
        .find(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_'))
    {
        return Err(format!(
            "resource name '{name}' contains '{bad}'; only lowercase letters, digits and '_' are allowed"
        ));
    }
    Ok(())
}

/// Checks the value against the syntax Android expects for its kind.
pub fn validate_value(entry: &ValueEntry) -> Result<(), String> {
    match entry.kind {
        ValueKind::String => {
            // Empty string resources are legal in Android but almost always a
            // mistake in the "new value" dialog, so they are rejected here.
            if entry.value.is_empty() {
                Err("string value must not be empty".to_string())
            } else {
                Ok(())
            }
        }
        ValueKind::Color => validate_color(&entry.value),
        ValueKind::Dimen => validate_dimen(&entry.value),
        ValueKind::Bool => {
            if entry.value == "true" || entry.value == "false" {
                Ok(())
            } else {
                Err(format!("bool '{}' must be true or false", entry.value))
            }
        }
        ValueKind::Integer => entry
            .value
            .parse::<i64>()
            .map(|_| ())
            .map_err(|_| format!("integer '{}' is not a 64-bit integer", entry.value)),
    }
}

/// `#RGB`, `#ARGB`, `#RRGGBB` or `#AARRGGBB`.
fn validate_color(value: &str) -> Result<(), String> {
    let digits = value.strip_prefix('#').unwrap_or("");
    let valid_length = matches!(digits.len(), 3 | 4 | 6 | 8);
    if value.starts_with('#') && valid_length && digits.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(format!(
            "color '{value}' must be #RGB, #ARGB, #RRGGBB or #AARRGGBB"
        ))
    }
}

/// A number with an optional `dp`/`sp`/`px` suffix; a bare number is a float.
fn validate_dimen(value: &str) -> Result<(), String> {
    let number = ["dp", "sp", "px"]
        .iter()
        .find_map(|suffix| value.strip_suffix(suffix))
        .unwrap_or(value);
    // `NaN` and `inf` parse as f64 but are not dimensions.
    let valid = !number.is_empty()
        && number
            .parse::<f64>()
            .map(|parsed| parsed.is_finite())
            .unwrap_or(false);
    if valid {
        Ok(())
    } else {
        Err(format!(
            "dimension '{value}' must be a number optionally followed by dp, sp or px"
        ))
    }
}

/// Escapes text for XML element content.
fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Renders the entry as one XML element, e.g.
/// `<string name="app_name">My App</string>`.
pub fn xml_entry(entry: &ValueEntry) -> String {
    let kind_tag = tag(entry.kind);
    format!(
        "<{kind_tag} name=\"{}\">{}</{kind_tag}>",
        entry.name,
        escape(&entry.value)
    )
}

/// Names of the simple value entries in document order.
pub fn existing_names(text: &str) -> Vec<String> {
    spans(text).into_iter().map(|span| span.name).collect()
}

/// Inserts `entry` into a values document.
///
/// The element is placed among the existing simple entries sorted by
/// `(tag, name)` and reuses the indentation of the first entry. A document
/// without a `<resources>` element gets one. A name that already exists under
/// any simple tag is rejected, because two values may not share a name.
pub fn insert(text: &str, entry: &ValueEntry) -> Result<String, String> {
    validate_name(&entry.name)?;
    validate_value(entry)?;

    let spans = spans(text);
    if spans.iter().any(|span| span.name == entry.name) {
        return Err(format!("resource '{}' already exists", entry.name));
    }

    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let element = xml_entry(entry);

    if spans.is_empty() {
        return Ok(insert_without_entries(text, &element, newline));
    }

    let indent = indent_of(text, spans[0].open_start);
    let key = (tag(entry.kind), entry.name.as_str());
    match spans
        .iter()
        .find(|span| (tag(span.kind), span.name.as_str()) > key)
    {
        Some(span) => Ok(insert_line(
            text,
            span.open_start,
            &indent,
            &element,
            newline,
        )),
        None => {
            let after = spans
                .last()
                .map(|span| span.close_end)
                .unwrap_or(text.len());
            Ok(insert_after(text, after, &indent, &element, newline))
        }
    }
}

/// One simple entry located in the document, with the byte spans needed to
/// splice text around it.
struct Span {
    kind: ValueKind,
    name: String,
    open_start: usize,
    close_end: usize,
}

/// Finds `<string|color|dimen|bool|integer name="...">` elements, skipping
/// comments, CDATA and processing instructions so their text cannot match.
fn spans(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut cursor = 0;
    while let Some(offset) = text[cursor..].find('<') {
        let start = cursor + offset;
        let rest = &text[start..];
        if rest.starts_with("<!--") {
            match rest.find("-->") {
                Some(end) => cursor = start + end + 3,
                None => break,
            }
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            match rest.find("]]>") {
                Some(end) => cursor = start + end + 3,
                None => break,
            }
            continue;
        }
        if rest.starts_with("<?") || rest.starts_with("<!") || rest.starts_with("</") {
            match rest.find('>') {
                Some(end) => cursor = start + end + 1,
                None => break,
            }
            continue;
        }

        let name_start = start + 1;
        let name_end = text[name_start..]
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .map(|len| name_start + len)
            .unwrap_or(text.len());
        let tag_name = &text[name_start..name_end];
        let Some(open_end) = tag_end(text, start) else {
            break;
        };
        cursor = open_end;

        let Some(kind) = parse_kind(tag_name) else {
            continue;
        };
        let Some(name) = attribute(text, name_end, open_end, "name") else {
            continue;
        };
        let self_closing = text[start..open_end].trim_end().ends_with("/>");
        let close_end = if self_closing {
            open_end
        } else {
            closing_end(text, open_end, tag_name).unwrap_or(open_end)
        };
        spans.push(Span {
            kind,
            name,
            open_start: start,
            close_end,
        });
    }
    spans
}

/// Byte just past the `>` that closes the tag starting at `start`, ignoring
/// `>` inside quoted attribute values.
fn tag_end(text: &str, start: usize) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (offset, ch) in text[start..].char_indices() {
        match quote {
            Some(open) => {
                if ch == open {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '>' => return Some(start + offset + 1),
                _ => {}
            },
        }
    }
    None
}

/// Byte just past the matching closing tag, if it exists.
fn closing_end(text: &str, from: usize, tag_name: &str) -> Option<usize> {
    let needle = format!("</{tag_name}");
    let mut cursor = from;
    while let Some(offset) = text[cursor..].find(&needle) {
        let after_name = cursor + offset + needle.len();
        let next = text[after_name..].chars().next();
        // `</string-array>` also starts with `</string`; require the name to
        // end here before accepting it as the closing tag.
        if matches!(next, Some(c) if c.is_whitespace() || c == '>') {
            return text[after_name..]
                .find('>')
                .map(|end| after_name + end + 1);
        }
        cursor = after_name;
    }
    None
}

/// Value of one attribute in an opening tag, without a full XML dependency.
fn attribute(text: &str, from: usize, to: usize, wanted: &str) -> Option<String> {
    let mut rest = &text[from..to];
    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with('>') || rest.starts_with("/>") {
            return None;
        }
        let name_len = rest
            .find(|c: char| c.is_whitespace() || c == '=' || c == '>' || c == '/')
            .unwrap_or(rest.len());
        if name_len == 0 {
            return None;
        }
        let name = &rest[..name_len];
        rest = rest[name_len..].trim_start();
        rest = rest.strip_prefix('=')?.trim_start();
        let quote = rest.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let body = &rest[1..];
        let end = body.find(quote)?;
        if name == wanted {
            return Some(body[..end].to_string());
        }
        rest = &body[end + 1..];
    }
}

/// Start of the line containing `position`.
fn line_start(text: &str, position: usize) -> usize {
    text[..position]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0)
}

/// Indentation before `position`, or four spaces when the entry shares its
/// line with other markup.
fn indent_of(text: &str, position: usize) -> String {
    let start = line_start(text, position);
    let prefix = &text[start..position];
    if prefix.chars().all(char::is_whitespace) {
        prefix.to_string()
    } else {
        DEFAULT_INDENT.to_string()
    }
}

/// Inserts a whole line before `position`, keeping the existing indentation
/// when `position` already sits on its own line. Inline positions stay inline
/// so the new element cannot escape the surrounding tag.
fn insert_line(
    text: &str,
    position: usize,
    indent: &str,
    element: &str,
    newline: &str,
) -> String {
    let start = line_start(text, position);
    let mut out = String::with_capacity(text.len() + indent.len() + element.len() + newline.len());
    if text[start..position].chars().all(char::is_whitespace) {
        out.push_str(&text[..start]);
        out.push_str(indent);
        out.push_str(element);
        out.push_str(newline);
        out.push_str(&text[start..]);
    } else {
        out.push_str(&text[..position]);
        out.push_str(element);
        out.push_str(&text[position..]);
    }
    out
}

/// Inserts after the last entry: on the next line when the rest of the line is
/// empty, inline when markup follows, and at the end of a file with no final
/// newline.
fn insert_after(
    text: &str,
    position: usize,
    indent: &str,
    element: &str,
    newline: &str,
) -> String {
    let line_end = text[position..]
        .find('\n')
        .map(|offset| position + offset)
        .unwrap_or(text.len());
    if text[position..line_end].trim().is_empty() {
        if line_end < text.len() {
            insert_line(text, line_end + 1, indent, element, newline)
        } else {
            format!("{text}{newline}{indent}{element}")
        }
    } else {
        insert_line(text, position, indent, element, newline)
    }
}

/// The `<resources>` element of a values document.
struct ResourcesElement {
    open_end: usize,
    self_closing: bool,
    close_start: Option<usize>,
}

/// Finds the first real `<resources>` opening tag, outside comments.
fn resources(text: &str) -> Option<ResourcesElement> {
    let mut cursor = 0;
    while let Some(offset) = text[cursor..].find('<') {
        let start = cursor + offset;
        let rest = &text[start..];
        if rest.starts_with("<!--") {
            cursor = rest
                .find("-->")
                .map(|end| start + end + 3)
                .unwrap_or(text.len());
            continue;
        }
        if rest.starts_with("</") || rest.starts_with("<!") || rest.starts_with("<?") {
            cursor = rest
                .find('>')
                .map(|end| start + end + 1)
                .unwrap_or(text.len());
            continue;
        }
        let open_end = tag_end(text, start)?;
        let name_start = start + 1;
        let name_end = text[name_start..]
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .map(|len| name_start + len)
            .unwrap_or(text.len());
        if &text[name_start..name_end] == "resources" {
            let self_closing = text[start..open_end].trim_end().ends_with("/>");
            let close_start = if self_closing {
                None
            } else {
                text[open_end..]
                    .find("</resources")
                    .map(|offset| open_end + offset)
            };
            return Some(ResourcesElement {
                open_end,
                self_closing,
                close_start,
            });
        }
        cursor = open_end;
    }
    None
}

/// Leading whitespace of the first element line inside a range; four spaces
/// when there is nothing to copy.
fn detect_indent(text: &str, from: usize, to: usize) -> String {
    for line in text[from..to].lines() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with("</resources") {
            continue;
        }
        return line[..line.len() - trimmed.len()].to_string();
    }
    DEFAULT_INDENT.to_string()
}

/// Handles documents with no simple entries yet: create `<resources>`, expand
/// a self-closing one, or insert before its closing tag.
fn insert_without_entries(text: &str, element: &str, newline: &str) -> String {
    let Some(resources) = resources(text) else {
        let mut out = String::from(text);
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(newline);
        }
        out.push_str("<resources>");
        out.push_str(newline);
        out.push_str(DEFAULT_INDENT);
        out.push_str(element);
        out.push_str(newline);
        out.push_str("</resources>");
        out.push_str(newline);
        return out;
    };

    if resources.self_closing {
        let mut out = String::with_capacity(text.len() + element.len() + 2 * newline.len());
        // Drop `/>` and re-open the element so it can hold the new line.
        out.push_str(&text[..resources.open_end - 2]);
        out.push('>');
        out.push_str(newline);
        out.push_str(DEFAULT_INDENT);
        out.push_str(element);
        out.push_str(newline);
        out.push_str("</resources>");
        out.push_str(&text[resources.open_end..]);
        return out;
    }

    let Some(close_start) = resources.close_start else {
        // Truncated document: add the entry and close the element.
        let mut out = String::from(text);
        if !out.ends_with('\n') {
            out.push_str(newline);
        }
        out.push_str(DEFAULT_INDENT);
        out.push_str(element);
        out.push_str(newline);
        out.push_str("</resources>");
        out.push_str(newline);
        return out;
    };

    let indent = detect_indent(text, resources.open_end, close_start);
    insert_line(text, close_start, &indent, element, newline)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: ValueKind, name: &str, value: &str) -> ValueEntry {
        ValueEntry {
            kind,
            name: name.to_string(),
            value: value.to_string(),
        }
    }

    #[test]
    fn parse_kind_accepts_each_simple_tag() {
        assert_eq!(parse_kind("string"), Some(ValueKind::String));
        assert_eq!(parse_kind("color"), Some(ValueKind::Color));
        assert_eq!(parse_kind("dimen"), Some(ValueKind::Dimen));
        assert_eq!(parse_kind("bool"), Some(ValueKind::Bool));
        assert_eq!(parse_kind("integer"), Some(ValueKind::Integer));
    }

    #[test]
    fn parse_kind_rejects_other_tags() {
        assert_eq!(parse_kind("style"), None);
        assert_eq!(parse_kind("string-array"), None);
        assert_eq!(parse_kind("String"), None);
        assert_eq!(parse_kind(""), None);
    }

    #[test]
    fn tag_roundtrips_with_parse_kind() {
        for (tag_name, kind) in KINDS {
            assert_eq!(tag(kind), tag_name);
            assert_eq!(parse_kind(tag_name), Some(kind));
        }
    }

    #[test]
    fn validate_name_accepts_android_names() {
        assert_eq!(validate_name("app_name"), Ok(()));
        assert_eq!(validate_name("a1"), Ok(()));
        assert_eq!(validate_name("_private"), Ok(()));
    }

    #[test]
    fn validate_name_rejects_bad_names() {
        assert!(validate_name("").is_err());
        assert!(validate_name("1app").is_err());
        assert!(validate_name("App").is_err());
        assert!(validate_name("app-name").is_err());
        assert!(validate_name("app name").is_err());
    }

    #[test]
    fn validate_value_accepts_each_kind() {
        for (kind, value) in [
            (ValueKind::String, "Hello"),
            (ValueKind::Color, "#fff"),
            (ValueKind::Color, "#8fff"),
            (ValueKind::Color, "#ff00ff"),
            (ValueKind::Color, "#80ff00ff"),
            (ValueKind::Dimen, "16dp"),
            (ValueKind::Dimen, "16sp"),
            (ValueKind::Dimen, "2px"),
            (ValueKind::Dimen, "1.5"),
            (ValueKind::Bool, "true"),
            (ValueKind::Bool, "false"),
            (ValueKind::Integer, "42"),
            (ValueKind::Integer, "-7"),
        ] {
            assert_eq!(
                validate_value(&entry(kind, "x", value)),
                Ok(()),
                "{kind:?} {value}"
            );
        }
    }

    #[test]
    fn validate_value_rejects_each_kind() {
        for (kind, value) in [
            (ValueKind::String, ""),
            (ValueKind::Color, "fff"),
            (ValueKind::Color, "#ff"),
            (ValueKind::Color, "#ggg"),
            (ValueKind::Color, "#fffff"),
            (ValueKind::Dimen, "dp"),
            (ValueKind::Dimen, "16dip"),
            (ValueKind::Dimen, "wide"),
            (ValueKind::Bool, "True"),
            (ValueKind::Bool, "1"),
            (ValueKind::Integer, "4.2"),
            (ValueKind::Integer, "x"),
        ] {
            assert!(
                validate_value(&entry(kind, "x", value)).is_err(),
                "{kind:?} {value}"
            );
        }
    }

    #[test]
    fn xml_entry_renders_tag_and_escapes() {
        assert_eq!(
            xml_entry(&entry(ValueKind::String, "app_name", "My App")),
            "<string name=\"app_name\">My App</string>"
        );
        assert_eq!(
            xml_entry(&entry(ValueKind::Color, "primary", "#ff0000")),
            "<color name=\"primary\">#ff0000</color>"
        );
        assert_eq!(
            xml_entry(&entry(ValueKind::String, "greeting", "Tom & Jerry <3 > 2")),
            "<string name=\"greeting\">Tom &amp; Jerry &lt;3 &gt; 2</string>"
        );
    }

    #[test]
    fn insert_keeps_entries_sorted_by_tag_then_name() {
        let text = "<resources>\n    <color name=\"accent\">#00ff00</color>\n    <string name=\"app_name\">App</string>\n</resources>\n";
        let out = insert(text, &entry(ValueKind::Color, "primary", "#ff0000")).unwrap();
        assert_eq!(
            out,
            "<resources>\n    <color name=\"accent\">#00ff00</color>\n    <color name=\"primary\">#ff0000</color>\n    <string name=\"app_name\">App</string>\n</resources>\n"
        );

        let out = insert(&out, &entry(ValueKind::Bool, "enabled", "true")).unwrap();
        assert!(out.starts_with(
            "<resources>\n    <bool name=\"enabled\">true</bool>\n    <color name=\"accent\">"
        ));
    }

    #[test]
    fn insert_sorts_within_one_tag_by_name() {
        let text = "<resources>\n    <string name=\"b\">B</string>\n    <string name=\"d\">D</string>\n</resources>\n";
        let out = insert(text, &entry(ValueKind::String, "c", "C")).unwrap();
        assert_eq!(existing_names(&out), vec!["b", "c", "d"]);
    }

    #[test]
    fn insert_rejects_duplicate_name_under_any_tag() {
        let text = "<resources>\n    <color name=\"shared\">#fff</color>\n</resources>\n";
        let error = insert(text, &entry(ValueKind::String, "shared", "S")).unwrap_err();
        assert!(error.contains("shared"));
    }

    #[test]
    fn insert_into_empty_text_creates_resources() {
        let out = insert("", &entry(ValueKind::String, "app_name", "My App")).unwrap();
        assert_eq!(
            out,
            "<resources>\n    <string name=\"app_name\">My App</string>\n</resources>\n"
        );
    }

    #[test]
    fn insert_into_empty_resources_uses_default_indent() {
        let out = insert(
            "<resources>\n</resources>",
            &entry(ValueKind::Dimen, "gap", "8dp"),
        )
        .unwrap();
        assert_eq!(
            out,
            "<resources>\n    <dimen name=\"gap\">8dp</dimen>\n</resources>"
        );
    }

    #[test]
    fn insert_after_last_entry_stays_inside_resources() {
        let text = "<resources>\n    <string name=\"a\">A</string>\n</resources>\n";
        let out = insert(text, &entry(ValueKind::String, "z", "Z")).unwrap();
        assert_eq!(
            out,
            "<resources>\n    <string name=\"a\">A</string>\n    <string name=\"z\">Z</string>\n</resources>\n"
        );
    }

    #[test]
    fn insert_preserves_first_entry_indent() {
        let text = "<resources>\n\t<string name=\"b\">B</string>\n</resources>\n";
        let out = insert(text, &entry(ValueKind::String, "a", "A")).unwrap();
        assert_eq!(
            out,
            "<resources>\n\t<string name=\"a\">A</string>\n\t<string name=\"b\">B</string>\n</resources>\n"
        );
    }

    #[test]
    fn existing_names_lists_simple_entries_in_order() {
        let text = "<resources>\n    <string name=\"a\">A</string>\n    <!-- <color name=\"hidden\">#000</color> -->\n    <color name=\"b\">#fff</color>\n    <string-array name=\"array\">\n        <item>x</item>\n    </string-array>\n    <dimen name=\"c\">4dp</dimen>\n    <bool name=\"d\">true</bool>\n    <integer name=\"e\">1</integer>\n</resources>";
        assert_eq!(existing_names(text), vec!["a", "b", "c", "d", "e"]);
    }

    #[test]
    fn insert_after_multiline_entry_and_keeps_crlf() {
        let text =
            "<resources>\r\n    <string name=\"a\">one\r\ntwo</string>\r\n</resources>\r\n";
        let out = insert(text, &entry(ValueKind::String, "b", "B")).unwrap();
        assert_eq!(
            out,
            "<resources>\r\n    <string name=\"a\">one\r\ntwo</string>\r\n    <string name=\"b\">B</string>\r\n</resources>\r\n"
        );
    }

    #[test]
    fn insert_expands_self_closing_resources() {
        let out = insert("<resources/>", &entry(ValueKind::String, "a", "A")).unwrap();
        assert_eq!(
            out,
            "<resources>\n    <string name=\"a\">A</string>\n</resources>"
        );
    }

    #[test]
    fn insert_creates_resources_after_xml_declaration() {
        let out = insert(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>",
            &entry(ValueKind::String, "a", "A"),
        )
        .unwrap();
        assert_eq!(
            out,
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<resources>\n    <string name=\"a\">A</string>\n</resources>\n"
        );
    }

    #[test]
    fn insert_into_inline_resources_stays_well_formed() {
        let text = "<resources><string name=\"b\">B</string></resources>";
        let out = insert(text, &entry(ValueKind::String, "a", "A")).unwrap();
        assert_eq!(
            out,
            "<resources><string name=\"a\">A</string><string name=\"b\">B</string></resources>"
        );
    }

    #[test]
    fn insert_validates_name_and_value() {
        assert!(insert("<resources/>", &entry(ValueKind::String, "Bad", "x")).is_err());
        assert!(insert("<resources/>", &entry(ValueKind::Bool, "ok", "yes")).is_err());
    }
}
