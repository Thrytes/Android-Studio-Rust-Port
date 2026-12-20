//! Extract string resource (parity catalog RS-108).
//!
//! Replaces a selected piece of hardcoded text with a reference to an Android
//! string resource and produces the `<string>` declaration that belongs in
//! `res/values/strings.xml`.
//!
//! Offsets are character offsets, matching the editor's selection model, so
//! every slice goes through `Vec<char>`: a multi-byte character before the
//! selection must not shift the answer or split a character.

/// One extraction: the reference that replaces the selection and the
/// declaration to add to the resources file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extraction {
    /// Replacement text for the selection, e.g. `getString(R.string.greeting)`.
    pub text: String,
    /// Resource name, e.g. `greeting`.
    pub key: String,
    /// Selected text, trimmed.
    pub value: String,
    /// `<string name="key">value</string>` declaration for `strings.xml`.
    pub declaration: String,
}

/// Plan an extraction, or `None` when the selection is unusable.
///
/// The surrounding syntax decides the replacement: an XML attribute value
/// becomes `@string/key`, a Kotlin/Java string literal becomes
/// `stringResource(...)` or `getString(...)`, and anything else becomes
/// `R.string.key`.
pub fn extract(text: &str, start: usize, end: usize, key: &str) -> Option<Extraction> {
    let chars: Vec<char> = text.chars().collect();
    let start = start.min(chars.len());
    let end = end.min(chars.len());
    if start >= end {
        return None;
    }

    let selection: String = chars[start..end].iter().collect();
    let value = selection.trim();
    // A resource value is one XML text node: an empty or multi-line selection
    // cannot be represented as a single `<string>` entry.
    if value.is_empty() || value.chars().any(|ch| ch == '\n' || ch == '\r') {
        return None;
    }
    let value = value.to_string();

    // XML is checked first: an attribute value is also a quoted string, but
    // only `@string/` is a valid replacement there.
    let replacement = if inside_xml_attribute(&chars, start, end) {
        format!("@string/{key}")
    } else if inside_string_literal(&chars, start, end) {
        if is_kotlin(text) {
            format!("stringResource(R.string.{key})")
        } else {
            format!("getString(R.string.{key})")
        }
    } else {
        format!("R.string.{key}")
    };

    Some(Extraction {
        text: replacement,
        key: key.to_string(),
        declaration: format!("<string name=\"{key}\">{}</string>", escape(&value)),
        value,
    })
}

/// Turn arbitrary text into an Android resource name.
///
/// The name becomes a field of the generated `R` class, so it is restricted
/// to lowercase ASCII letters, digits and `_`; a leading digit (or no text at
/// all) needs the `string_` prefix to stay a valid identifier.
pub fn key_for(value: &str) -> String {
    let mut key = String::new();
    let mut separator = false;
    for ch in value.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_alphanumeric() {
            if separator && !key.is_empty() {
                key.push('_');
            }
            separator = false;
            key.push(ch);
        } else {
            separator = true;
        }
    }
    if key.is_empty() || key.starts_with(|ch: char| ch.is_ascii_digit()) {
        format!("string_{key}")
    } else {
        key
    }
}

/// XML-escape a value for a `<string>` body.
///
/// Android strips unescaped double quotes at the edges of a value, so an edge
/// quote is written as `\"` to stay part of the text; interior quotes are
/// kept as they are. AAPT2 also treats `'` and `\` specially, so both are
/// escaped and the value round-trips exactly through [`unescape`].
pub fn escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    let count = value.chars().count();
    for (index, ch) in value.chars().enumerate() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\\' => escaped.push_str("\\\\"),
            '\'' => escaped.push_str("\\'"),
            '"' if index == 0 || index + 1 == count => {
                escaped.push('\\');
                escaped.push('"');
            }
            _ => escaped.push(ch),
        }
    }
    escaped
}

/// Reverse [`escape`]: XML entities and backslash escapes back to text.
pub fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '&' => {
                let rest: String = chars.clone().collect();
                let entity = ["amp;", "lt;", "gt;", "quot;", "apos;"]
                    .iter()
                    .find(|name| rest.starts_with(**name));
                match entity {
                    Some(name) => {
                        out.push(match name.trim_end_matches(';') {
                            "amp" => '&',
                            "lt" => '<',
                            "gt" => '>',
                            "quot" => '"',
                            _ => '\'',
                        });
                        for _ in 0..name.chars().count() {
                            chars.next();
                        }
                    }
                    None => out.push(ch),
                }
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Insert `declaration` into a `strings.xml` document.
///
/// The declaration joins the existing `<string>` entries in name order; when
/// the document has no resources element yet, a fresh one is wrapped around
/// it. Re-adding an existing name updates that entry instead of duplicating
/// it, because aapt rejects duplicate resource names.
pub fn append_declaration(strings_xml: &str, declaration: &str) -> String {
    let newline = if strings_xml.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let Some(close) = strings_xml.find("</resources>") else {
        return wrap_in_resources(strings_xml, declaration, newline);
    };
    let entries = string_entries(strings_xml, close);
    let name = declaration_name(declaration).unwrap_or_default();

    if !name.is_empty() {
        if let Some(entry) = entries.iter().find(|entry| entry.name == name) {
            let mut updated = String::with_capacity(strings_xml.len() + declaration.len());
            updated.push_str(&strings_xml[..entry.start]);
            updated.push_str(declaration);
            updated.push_str(&strings_xml[entry.end..]);
            return updated;
        }
    }

    if entries.is_empty() {
        return insert_without_entries(strings_xml, close, declaration, newline);
    }

    let indent = entry_indent(strings_xml, &entries[0]);
    let (at, inserted) = if let Some(entry) = entries.iter().find(|entry| entry.name > name) {
        // Insert before the first entry that sorts after the new name. Keep
        // the entry's indentation by inserting at the start of its line.
        let lead = &strings_xml[entry.line_start..entry.start];
        if lead.chars().all(|ch| ch == ' ' || ch == '\t') {
            (entry.line_start, format!("{indent}{declaration}{newline}"))
        } else {
            (entry.start, format!("{indent}{declaration}{newline}"))
        }
    } else {
        let last = entries.last().expect("entries is not empty");
        if last.line_end <= close {
            (last.line_end, format!("{indent}{declaration}{newline}"))
        } else {
            // `</resources>` shares the line with the last entry, so the new
            // entry needs its own line break before the closing tag.
            (last.end, format!("{newline}{indent}{declaration}"))
        }
    };

    let mut out = String::with_capacity(strings_xml.len() + inserted.len());
    out.push_str(&strings_xml[..at]);
    out.push_str(&inserted);
    out.push_str(&strings_xml[at..]);
    out
}

/// One `<string ...>` element already present in a resources file.
struct Entry {
    name: String,
    /// Byte offset of the opening `<`.
    start: usize,
    /// Byte offset just past `</string>` or `/>`.
    end: usize,
    /// Byte offset of the first character of the entry's line.
    line_start: usize,
    /// Byte offset just past the newline ending the entry's line, if any.
    line_end: usize,
}

/// Collect `<string>` entries that start before `limit`.
fn string_entries(xml: &str, limit: usize) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut cursor = 0;
    while cursor < limit {
        let Some(relative) = xml[cursor..limit].find("<string ") else {
            break;
        };
        let start = cursor + relative;
        let after_tag = start + "<string ".len();
        let Some(gt_relative) = xml[after_tag..limit].find('>') else {
            break;
        };
        let gt = after_tag + gt_relative;
        let end = if xml[after_tag..gt].trim_end().ends_with('/') {
            gt + 1
        } else {
            match xml[gt..limit].find("</string>") {
                Some(index) => gt + index + "</string>".len(),
                None => break,
            }
        };
        let name = declaration_name(&xml[start..end]).unwrap_or_default();
        let line_start = xml[..start].rfind('\n').map_or(0, |index| index + 1);
        let line_end = xml[end..]
            .find('\n')
            .map_or(xml.len(), |index| end + index + 1);
        entries.push(Entry {
            name,
            start,
            end,
            line_start,
            line_end,
        });
        cursor = end;
    }
    entries
}

/// The `name` attribute of a `<string ...>` declaration.
fn declaration_name(declaration: &str) -> Option<String> {
    let rest = declaration.strip_prefix("<string")?.trim_start();
    let rest = rest.strip_prefix("name=")?;
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let value = &rest[1..];
    let end = value.find(quote)?;
    Some(value[..end].to_string())
}

/// Indentation used by an existing entry, or four spaces when it has none.
fn entry_indent(xml: &str, entry: &Entry) -> String {
    let lead = &xml[entry.line_start..entry.start];
    if lead.chars().all(|ch| ch == ' ' || ch == '\t') {
        lead.to_string()
    } else {
        "    ".to_string()
    }
}

/// Add the first entry to a resources element that has no `<string>` yet.
fn insert_without_entries(
    xml: &str,
    close: usize,
    declaration: &str,
    newline: &str,
) -> String {
    let line_start = xml[..close].rfind('\n').map_or(0, |index| index + 1);
    let lead = &xml[line_start..close];
    let mut out = String::with_capacity(xml.len() + declaration.len() + 16);
    if lead.chars().all(|ch| ch == ' ' || ch == '\t') {
        // `</resources>` sits on its own line: add the entry above it.
        out.push_str(&xml[..line_start]);
        out.push_str(lead);
        out.push_str("    ");
        out.push_str(declaration);
        out.push_str(newline);
        out.push_str(&xml[line_start..]);
    } else {
        // The closing tag shares a line with other markup.
        out.push_str(&xml[..close]);
        out.push_str(newline);
        out.push_str("    ");
        out.push_str(declaration);
        out.push_str(newline);
        out.push_str(&xml[close..]);
    }
    out
}

/// Wrap the declaration in a resources element when the document has none.
fn wrap_in_resources(xml: &str, declaration: &str, newline: &str) -> String {
    let mut out = String::with_capacity(xml.len() + declaration.len() + 32);
    out.push_str(xml);
    if !xml.is_empty() && !xml.ends_with('\n') {
        out.push_str(newline);
    }
    out.push_str("<resources>");
    out.push_str(newline);
    out.push_str("    ");
    out.push_str(declaration);
    out.push_str(newline);
    out.push_str("</resources>");
    out
}

/// Whether the selection sits inside a quoted XML attribute value.
fn inside_xml_attribute(chars: &[char], start: usize, end: usize) -> bool {
    let Some((open, quote)) = enclosing_quote(chars, start) else {
        return false;
    };
    // The selection must stay inside the one attribute value.
    if chars[start..end].contains(&quote) || !chars[end..].contains(&quote) {
        return false;
    }
    // Attribute values are written as `name="value"`.
    let mut before = open;
    while before > 0 && chars[before - 1].is_whitespace() {
        before -= 1;
    }
    if before == 0 || chars[before - 1] != '=' {
        return false;
    }
    // ... and only inside a start tag.
    let mut i = open;
    while i > 0 {
        i -= 1;
        if chars[i] == '>' {
            return false;
        }
        if chars[i] == '<' {
            return true;
        }
    }
    false
}

/// The quote that is open at `at`, with its offset.
///
/// XML has no backslash escapes, so quotes simply toggle; tracking the exact
/// quote character keeps `"It's"` from closing early.
fn enclosing_quote(chars: &[char], at: usize) -> Option<(usize, char)> {
    let mut open: Option<(usize, char)> = None;
    for (index, &ch) in chars.iter().take(at).enumerate() {
        match open {
            Some((_, quote)) if ch == quote => open = None,
            None if ch == '"' || ch == '\'' => open = Some((index, ch)),
            _ => {}
        }
    }
    open
}

/// Whether `[start, end)` sits inside one double-quoted literal.
fn inside_string_literal(chars: &[char], start: usize, end: usize) -> bool {
    if opening_quote(chars, start).is_none() {
        return false;
    }
    // A quote before the end means the selection crosses a literal boundary.
    let mut i = start;
    while i < end {
        match chars[i] {
            '\\' => i += 2,
            '"' => return false,
            _ => i += 1,
        }
    }
    // The literal must close on the same line; an unterminated string is not
    // something a refactoring can safely rewrite.
    let mut i = end;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 2,
            '"' => return true,
            '\n' => return false,
            _ => i += 1,
        }
    }
    false
}

/// Offset of the double quote that is open at `at`, ignoring comments.
fn opening_quote(chars: &[char], at: usize) -> Option<usize> {
    let mut open = None;
    let mut i = 0;
    while i < at {
        if open.is_some() {
            match chars[i] {
                '\\' => i += 1,
                '"' => open = None,
                _ => {}
            }
        } else {
            match chars[i] {
                '/' if chars.get(i + 1) == Some(&'/') => {
                    while i < at && chars[i] != '\n' {
                        i += 1;
                    }
                    continue;
                }
                '/' if chars.get(i + 1) == Some(&'*') => {
                    i += 2;
                    while i < at && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                        i += 1;
                    }
                    i += 1;
                }
                '"' => open = Some(i),
                _ => {}
            }
        }
        i += 1;
    }
    open
}

/// Heuristic language check: Kotlin resolves resources with
/// `stringResource`, Java with `getString`.
fn is_kotlin(text: &str) -> bool {
    text.contains("fun ") || text.contains("import kotlin")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Character offset of `needle`, matching the module's offset model.
    fn offset_of(text: &str, needle: &str) -> usize {
        let byte = text.find(needle).expect("needle in text");
        text[..byte].chars().count()
    }

    fn select(text: &str, needle: &str) -> (usize, usize) {
        let start = offset_of(text, needle);
        (start, start + needle.chars().count())
    }

    #[test]
    fn extract_in_kotlin_string_literal() {
        let text = "fun greet() {\n    val message = \"Hello\"\n}";
        let (start, end) = select(text, "Hello");
        let extraction = extract(text, start, end, "greeting").expect("extract");
        assert_eq!(extraction.text, "stringResource(R.string.greeting)");
        assert_eq!(extraction.key, "greeting");
        assert_eq!(extraction.value, "Hello");
        assert_eq!(
            extraction.declaration,
            "<string name=\"greeting\">Hello</string>"
        );
    }

    #[test]
    fn extract_in_java_string_literal_uses_get_string() {
        let text = "String message = \"Hello\";";
        let (start, end) = select(text, "Hello");
        let extraction = extract(text, start, end, "greeting").expect("extract");
        assert_eq!(extraction.text, "getString(R.string.greeting)");
    }

    #[test]
    fn extract_in_xml_attribute() {
        let text = "<TextView android:text=\"Hello\" />";
        let (start, end) = select(text, "Hello");
        let extraction = extract(text, start, end, "greeting").expect("extract");
        assert_eq!(extraction.text, "@string/greeting");
    }

    #[test]
    fn extract_raw_selection() {
        let text = "val message = Hello";
        let (start, end) = select(text, "Hello");
        let extraction = extract(text, start, end, "greeting").expect("extract");
        assert_eq!(extraction.text, "R.string.greeting");
    }

    #[test]
    fn offsets_are_character_offsets() {
        let text = "fun f() {\n    val s = \"héllo\"\n}";
        let (start, end) = select(text, "héllo");
        let extraction = extract(text, start, end, "hello").expect("extract");
        assert_eq!(extraction.value, "héllo");
        assert_eq!(extraction.text, "stringResource(R.string.hello)");
    }

    #[test]
    fn key_for_slugifies() {
        assert_eq!(key_for("Hello, World!"), "hello_world");
        assert_eq!(key_for("  already_slug  "), "already_slug");
        assert_eq!(key_for("A--B"), "a_b");
    }

    #[test]
    fn key_for_prefixes_digit_and_empty() {
        assert_eq!(key_for("42 answers"), "string_42_answers");
        assert_eq!(key_for(""), "string_");
        assert_eq!(key_for("!!!"), "string_");
    }

    #[test]
    fn escape_xml_and_edge_quotes() {
        assert_eq!(escape("a & b < c > d"), "a &amp; b &lt; c &gt; d");
        assert_eq!(escape("\"quoted\""), "\\\"quoted\\\"");
        assert_eq!(escape("say \"hi\" now"), "say \"hi\" now");
        assert_eq!(escape("say \"hi\""), "say \"hi\\\"");
        // AAPT2 treats apostrophes and backslashes as escapes.
        assert_eq!(escape("It's 1\\2"), "It\\'s 1\\\\2");
    }

    #[test]
    fn escape_round_trips_through_unescape() {
        for text in [
            "It's a test",
            "a & b < c > d",
            "\"quoted\"",
            "back\\slash",
            "say \"hi\" now",
        ] {
            assert_eq!(unescape(&escape(text)), text, "case: {text:?}");
        }
    }

    #[test]
    fn append_into_existing_resources_sorted() {
        let xml = "<resources>\n    <string name=\"alpha\">A</string>\n    <string name=\"zeta\">Z</string>\n</resources>";
        let out = append_declaration(xml, "<string name=\"middle\">M</string>");
        assert_eq!(
            out,
            "<resources>\n    <string name=\"alpha\">A</string>\n    <string name=\"middle\">M</string>\n    <string name=\"zeta\">Z</string>\n</resources>"
        );
    }

    #[test]
    fn append_into_empty_text() {
        assert_eq!(
            append_declaration("", "<string name=\"hello\">Hi</string>"),
            "<resources>\n    <string name=\"hello\">Hi</string>\n</resources>"
        );
    }

    #[test]
    fn append_replaces_an_existing_name() {
        let xml = "<resources>\n    <string name=\"hello\">Old</string>\n</resources>";
        let out = append_declaration(xml, "<string name=\"hello\">New</string>");
        assert_eq!(
            out,
            "<resources>\n    <string name=\"hello\">New</string>\n</resources>"
        );
    }

    #[test]
    fn empty_selection_is_none() {
        let text = "val x = 1";
        assert!(extract(text, 3, 3, "x").is_none());
        assert!(extract(text, 5, 3, "x").is_none());
    }

    #[test]
    fn multiline_selection_is_none() {
        let text = "val x = \"Hello\nWorld\"";
        let (start, end) = select(text, "Hello\nWorld");
        assert!(extract(text, start, end, "x").is_none());
    }
}
