//! Narrowest lint suppression insertion.
//!
//! Android lint accepts the same issue id in three places, each narrower than
//! the next: an annotation on the declaration, a `tools:ignore` attribute on
//! the view, or an `<issue>` entry in `lint.xml`. The editor asks for the
//! narrowest form that fits the file, then applies it at the reported line.
//!
//! Line numbers are 1-based. Insertion preserves the file's indentation and
//! line endings, and merging an existing suppression never duplicates an id.

/// One suppression edit: where it applies, which form it uses, and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suppression {
    /// `path:line` of the finding.
    pub target: String,
    /// One of `annotation`, `xml` or `config`.
    pub kind: String,
    /// The text to insert or merge.
    pub content: String,
}

/// The narrowest suppression form a file supports.
///
/// `lint.xml` is configuration even though it is XML; any other `.xml` file is
/// a resource where a `tools:ignore` attribute stays local to the view.
pub fn narrowest(path: &str) -> &'static str {
    let name = path.rsplit(|c| c == '/' || c == '\\').next().unwrap_or(path);

    if name.eq_ignore_ascii_case("lint.xml") {
        return "config";
    }

    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".kt") || lower.ends_with(".java") {
        "annotation"
    } else if lower.ends_with(".xml") {
        "xml"
    } else {
        "config"
    }
}

/// Build the suppression for one finding.
pub fn for_issue(path: &str, line: usize, id: &str) -> Suppression {
    let kind = narrowest(path);
    let content = match kind {
        "annotation" => annotation(id),
        "xml" => xml_attribute(id),
        // A config entry can name the file, so keep the suppression scoped to
        // the finding's file instead of disabling the issue project-wide.
        _ => config_entry(id, Some(path)),
    };

    Suppression {
        target: format!("{path}:{line}"),
        kind: kind.to_string(),
        content,
    }
}

/// Kotlin/Java declaration annotation.
pub fn annotation(id: &str) -> String {
    format!("@Suppress(\"{id}\")")
}

/// XML view attribute.
pub fn xml_attribute(id: &str) -> String {
    format!("tools:ignore=\"{id}\"")
}

/// Lint configuration entry, optionally scoped to one path.
pub fn config_entry(id: &str, path: Option<&str>) -> String {
    match path {
        Some(path) => format!("<issue id=\"{id}\"><ignore path=\"{path}\"/></issue>"),
        None => format!("<issue id=\"{id}\"/>"),
    }
}

/// Insert or merge a `@Suppress` for `id` at `line`.
///
/// A suppression already attached to the declaration - on the same line or on
/// the immediately preceding annotation line - is extended in place. Otherwise
/// a new annotation line is inserted with the declaration's indentation.
pub fn insert_annotation(text: &str, line: usize, id: &str) -> Option<String> {
    let (start, end) = line_range(text, line)?;
    let target = &text[start..end];

    // Same-line annotations are already part of the declaration.
    if let Some(merged) = merge_suppress(target, id) {
        return Some(format!("{}{}{}", &text[..start], merged, &text[end..]));
    }

    // Kotlin and Java usually put the annotation on the line above.
    if line > 1 {
        if let Some((previous_start, previous_end)) = line_range(text, line - 1) {
            let previous = &text[previous_start..previous_end];
            if without_line_ending(previous).trim_start().starts_with("@Suppress") {
                if let Some(merged) = merge_suppress(previous, id) {
                    return Some(format!(
                        "{}{}{}",
                        &text[..previous_start],
                        merged,
                        &text[previous_end..]
                    ));
                }
            }
        }
    }

    let indent = indentation(target);
    let newline = if line_ending(target).is_empty() {
        if text.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        }
    } else {
        line_ending(target)
    };
    let inserted = format!("{indent}{}{newline}", annotation(id));

    Some(format!("{}{}{}", &text[..start], inserted, &text[start..]))
}

/// Insert or merge `tools:ignore` into the first opening tag on `line`.
pub fn insert_xml_attribute(text: &str, line: usize, id: &str) -> Option<String> {
    let (line_start, line_end) = line_range(text, line)?;
    let target = without_line_ending(&text[line_start..line_end]);
    let tag_start = line_start + find_tag_start(target)?;
    let tag_end = tag_end(text, tag_start)?;
    let tag = &text[tag_start..tag_end];

    if let Some((value_start, value_end, _quote)) = attribute_value(tag, "tools:ignore") {
        let value = &tag[value_start..value_end];
        if list_contains(value, id) {
            return Some(text.to_string());
        }

        let trimmed = value.trim_end();
        let merged = if trimmed.trim().is_empty() {
            id.to_string()
        } else if trimmed.ends_with(',') {
            format!("{trimmed} {id}")
        } else {
            format!("{trimmed}, {id}")
        };
        let absolute_start = tag_start + value_start;
        let absolute_end = tag_start + value_end;
        return Some(format!(
            "{}{}{}",
            &text[..absolute_start],
            merged,
            &text[absolute_end..]
        ));
    }

    // Insert before the closing token, but after any whitespace that already
    // separates the last attribute from `>` or `/>`. That keeps the common
    // `<View />` shape from gaining a double space.
    let before_close = &tag[..tag.len() - 1];
    let trimmed = before_close.trim_end();
    let close_start = if trimmed.ends_with('/') {
        trimmed.len() - 1
    } else {
        tag.len() - 1
    };
    let mut insert_at = close_start;
    let bytes = text.as_bytes();
    while insert_at > tag_start && bytes[insert_at - 1].is_ascii_whitespace() {
        insert_at -= 1;
    }

    Some(format!(
        "{} {}{}",
        &text[..insert_at],
        xml_attribute(id),
        &text[insert_at..]
    ))
}

/// Whether `id` is already covered by a `@Suppress` or `tools:ignore`.
pub fn is_suppressed(text: &str, id: &str) -> bool {
    suppress_contains(text, id) || tools_ignore_contains(text, id)
}

/// Byte range of one 1-based line, including its line ending when present.
fn line_range(text: &str, line: usize) -> Option<(usize, usize)> {
    if line == 0 {
        return None;
    }

    let mut start = 0;
    let mut current = 1;
    for (index, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            if current == line {
                return Some((start, index + 1));
            }
            current += 1;
            start = index + 1;
        }
    }

    // A trailing newline does not create a second empty line: line N+1 of a
    // file ending in a newline is out of range, not an editable blank line.
    if current == line && start < text.len() {
        Some((start, text.len()))
    } else {
        None
    }
}

/// Line without its `\n` or `\r\n` ending.
fn without_line_ending(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

/// The line ending used by `line`, or an empty string for the last line.
fn line_ending(line: &str) -> &'static str {
    if line.ends_with("\r\n") {
        "\r\n"
    } else if line.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

/// Leading spaces and tabs of a line.
fn indentation(line: &str) -> &str {
    let content = without_line_ending(line);
    let trimmed = content.trim_start_matches(|c| c == ' ' || c == '\t');
    &content[..content.len() - trimmed.len()]
}

/// Index of the `)` matching the `(` at `open`, ignoring parentheses in strings.
fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes.get(open) != Some(&b'(') {
        return None;
    }

    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    for (offset, byte) in bytes[open..].iter().enumerate() {
        let index = open + offset;
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if *byte == b'\\' {
                escaped = true;
            } else if *byte == q {
                quote = None;
            }
            continue;
        }

        match *byte {
            b'"' | b'\'' => quote = Some(*byte),
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }

    None
}

/// Whether a quoted, comma/space separated list contains `id` exactly.
fn quoted_list_contains(list: &str, id: &str) -> bool {
    let bytes = list.as_bytes();
    let mut index = 0;

    while index < bytes.len() {
        let quote = bytes[index];
        if quote != b'"' && quote != b'\'' {
            index += 1;
            continue;
        }

        let start = index + 1;
        let mut end = start;
        let mut escaped = false;
        while end < bytes.len() {
            if escaped {
                escaped = false;
            } else if bytes[end] == b'\\' {
                escaped = true;
            } else if bytes[end] == quote {
                break;
            }
            end += 1;
        }

        if end <= bytes.len() {
            if list_contains(&list[start..end], id) {
                return true;
            }
        }
        index = end + 1;
    }

    false
}

/// Whether a comma/space separated id list contains `id` exactly.
fn list_contains(list: &str, id: &str) -> bool {
    list.split(|c: char| c == ',' || c.is_whitespace())
        .any(|part| part == id)
}

/// Merge `id` into the first `@Suppress(...)` on `line`.
fn merge_suppress(line: &str, id: &str) -> Option<String> {
    let start = line.find("@Suppress")?;
    let after_name = start + "@Suppress".len();
    let tail = &line[after_name..];
    let open_rel = tail.find('(')?;
    if !tail[..open_rel].trim().is_empty() {
        return None;
    }

    let open = after_name + open_rel;
    let close = matching_paren(line, open)?;
    let args = &line[open + 1..close];
    if quoted_list_contains(args, id) {
        return Some(line.to_string());
    }

    let trimmed = args.trim_end();
    let merged = if trimmed.trim().is_empty() {
        format!("\"{id}\"")
    } else if trimmed.ends_with(',') {
        format!("{trimmed} \"{id}\"")
    } else {
        format!("{trimmed}, \"{id}\"")
    };

    Some(format!("{}{}{}", &line[..open + 1], merged, &line[close..]))
}

/// Byte offset of the first opening tag on a line.
fn find_tag_start(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }

        match bytes.get(index + 1) {
            Some(b'!') | Some(b'?') | Some(b'/') => {
                // Skip declarations, comments and closing tags on this line.
                match line[index..].find('>') {
                    Some(end) => index += end + 1,
                    None => return None,
                }
            }
            // XML names start with a letter, `_` or `:`. Requiring that keeps
            // a comparison such as `a < b` from looking like a tag.
            Some(next) if next.is_ascii_alphabetic() || matches!(next, b'_' | b':') => {
                return Some(index)
            }
            _ => index += 1,
        }
    }

    None
}

/// End offset (just after `>`) of the tag starting at `start`.
fn tag_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote: Option<u8> = None;
    let mut index = start + 1;

    while index < bytes.len() {
        if let Some(q) = quote {
            if bytes[index] == q {
                quote = None;
            }
        } else {
            match bytes[index] {
                b'"' | b'\'' => quote = Some(bytes[index]),
                b'>' => return Some(index + 1),
                _ => {}
            }
        }
        index += 1;
    }

    None
}

/// Value range and quote of attribute `name` inside one tag.
fn attribute_value(tag: &str, name: &str) -> Option<(usize, usize, u8)> {
    let bytes = tag.as_bytes();
    let needle = name.as_bytes();
    let mut index = 0;
    let mut quote: Option<u8> = None;

    while index < bytes.len() {
        if let Some(q) = quote {
            if bytes[index] == q {
                quote = None;
            }
            index += 1;
            continue;
        }
        if bytes[index] == b'"' || bytes[index] == b'\'' {
            quote = Some(bytes[index]);
            index += 1;
            continue;
        }

        if bytes[index..].starts_with(needle) {
            let before_ok = index == 0 || !is_attribute_name_byte(bytes[index - 1]);
            let after_name = index + needle.len();
            let after_ok =
                after_name >= bytes.len() || !is_attribute_name_byte(bytes[after_name]);
            if before_ok && after_ok {
                let mut cursor = after_name;
                while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                if bytes.get(cursor) == Some(&b'=') {
                    cursor += 1;
                    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                        cursor += 1;
                    }
                    if let Some(&value_quote) = bytes
                        .get(cursor)
                        .filter(|byte| **byte == b'"' || **byte == b'\'')
                    {
                        let start = cursor + 1;
                        let mut end = start;
                        while end < bytes.len() && bytes[end] != value_quote {
                            end += 1;
                        }
                        if end < bytes.len() {
                            return Some((start, end, value_quote));
                        }
                    }
                }
            }
        }
        index += 1;
    }

    None
}

/// Characters that can continue an XML attribute name.
fn is_attribute_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':' | b'.')
}

/// Whether any `@Suppress(...)` in `text` contains `id`.
fn suppress_contains(text: &str, id: &str) -> bool {
    let mut from = 0;

    while let Some(relative) = text[from..].find("@Suppress") {
        let position = from + relative;
        let tail = &text[position + "@Suppress".len()..];
        if let Some(open) = tail.find('(') {
            if tail[..open].trim().is_empty() {
                if let Some(close) = matching_paren(tail, open) {
                    if quoted_list_contains(&tail[open + 1..close], id) {
                        return true;
                    }
                }
            }
        }
        from = position + 1;
    }

    false
}

/// Whether any `tools:ignore` attribute in `text` contains `id`.
fn tools_ignore_contains(text: &str, id: &str) -> bool {
    let mut from = 0;

    while let Some(relative) = text[from..].find("tools:ignore") {
        let position = from + relative;
        let tail = &text[position + "tools:ignore".len()..];
        let after_name = tail.trim_start();
        if let Some(after_equals) = after_name.strip_prefix('=') {
            let after_equals = after_equals.trim_start();
            if let Some(quote) = after_equals
                .chars()
                .next()
                .filter(|c| *c == '"' || *c == '\'')
            {
                if let Some(end) = after_equals[1..].find(quote) {
                    if list_contains(&after_equals[1..1 + end], id) {
                        return true;
                    }
                }
            }
        }
        from = position + 1;
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrowest_follows_the_file_extension() {
        assert_eq!(narrowest("app/src/Main.kt"), "annotation");
        assert_eq!(narrowest("app/src/Main.java"), "annotation");
        assert_eq!(narrowest("res/layout/main.xml"), "xml");
        assert_eq!(narrowest("lint.xml"), "config");
        assert_eq!(narrowest("build.gradle"), "config");
    }

    #[test]
    fn for_issue_builds_an_annotation_for_kotlin() {
        let suppression = for_issue("app/src/Main.kt", 12, "HardcodedText");
        assert_eq!(suppression.target, "app/src/Main.kt:12");
        assert_eq!(suppression.kind, "annotation");
        assert_eq!(suppression.content, "@Suppress(\"HardcodedText\")");
    }

    #[test]
    fn for_issue_builds_an_xml_attribute_for_layouts() {
        let suppression = for_issue("res/layout/main.xml", 7, "HardcodedText");
        assert_eq!(suppression.target, "res/layout/main.xml:7");
        assert_eq!(suppression.kind, "xml");
        assert_eq!(suppression.content, "tools:ignore=\"HardcodedText\"");
    }

    #[test]
    fn builders_emit_each_supported_form() {
        assert_eq!(annotation("HardcodedText"), "@Suppress(\"HardcodedText\")");
        assert_eq!(
            xml_attribute("HardcodedText"),
            "tools:ignore=\"HardcodedText\""
        );
        assert_eq!(
            config_entry("HardcodedText", Some("app/src/Main.kt")),
            "<issue id=\"HardcodedText\"><ignore path=\"app/src/Main.kt\"/></issue>"
        );
        assert_eq!(
            config_entry("HardcodedText", None),
            "<issue id=\"HardcodedText\"/>"
        );
    }

    #[test]
    fn insert_annotation_adds_an_indented_line() {
        let text = "class Main {\n    fun title() = \"Hi\"\n}\n";
        let out = insert_annotation(text, 2, "HardcodedText").expect("line exists");
        assert_eq!(
            out,
            "class Main {\n    @Suppress(\"HardcodedText\")\n    fun title() = \"Hi\"\n}\n"
        );
    }

    #[test]
    fn insert_annotation_merges_an_existing_suppress() {
        let text = "    @Suppress(\"Unused\")\n    fun title() = \"Hi\"\n";
        let out = insert_annotation(text, 2, "HardcodedText").expect("line exists");
        assert_eq!(
            out,
            "    @Suppress(\"Unused\", \"HardcodedText\")\n    fun title() = \"Hi\"\n"
        );
    }

    #[test]
    fn insert_xml_attribute_adds_before_the_tag_close() {
        let text = "<TextView android:text=\"Hi\" />\n";
        let out = insert_xml_attribute(text, 1, "HardcodedText").expect("line exists");
        assert_eq!(
            out,
            "<TextView android:text=\"Hi\" tools:ignore=\"HardcodedText\" />\n"
        );
    }

    #[test]
    fn insert_xml_attribute_merges_an_existing_ignore() {
        let text = "<TextView tools:ignore=\"Unused\" />\n";
        let out = insert_xml_attribute(text, 1, "HardcodedText").expect("line exists");
        assert_eq!(
            out,
            "<TextView tools:ignore=\"Unused, HardcodedText\" />\n"
        );
    }

    #[test]
    fn insertion_rejects_lines_out_of_range() {
        assert_eq!(
            insert_annotation("fun main() {}\n", 0, "HardcodedText"),
            None
        );
        assert_eq!(
            insert_annotation("fun main() {}\n", 2, "HardcodedText"),
            None
        );
        assert_eq!(
            insert_xml_attribute("<TextView />\n", 2, "HardcodedText"),
            None
        );
    }

    #[test]
    fn is_suppressed_finds_both_forms_and_rejects_other_ids() {
        assert!(is_suppressed(
            "@Suppress(\"Unused\", \"HardcodedText\")\n",
            "HardcodedText"
        ));
        assert!(is_suppressed(
            "<TextView tools:ignore=\"HardcodedText\" />\n",
            "HardcodedText"
        ));
        assert!(!is_suppressed(
            "@Suppress(\"Unused\")\n",
            "HardcodedText"
        ));
        assert!(!is_suppressed(
            "<TextView tools:ignore=\"Unused\" />\n",
            "HardcodedText"
        ));
    }
}
