//! Java `.properties` editing for Gradle configuration files.
//!
//! `gradle.properties` and `local.properties` are plain key/value files, not
//! code, so they do not need a compiler front end. This module implements the
//! Java properties syntax Gradle uses: `#`/`!` comments, `=`/`:`/whitespace
//! separators, backslash continuations and escapes, and `\uXXXX` escapes.
//! Entries keep their starting line so an editor can map an edit back to the
//! file without re-parsing the whole text.

/// One key/value pair and the 1-based line it starts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub key: String,
    pub value: String,
    pub line: usize,
}

/// Parse Java properties text.
///
/// Malformed `\u` escapes are kept literally instead of aborting the file: an
/// editor must still show and edit text that a build tool would reject.
pub fn parse(text: &str) -> Vec<Entry> {
    let lines = natural_lines(text);
    let mut entries = Vec::new();
    let mut index = 0;

    while index < lines.len() {
        let start_line = index + 1;
        let first = lines[index];
        let first_content = first.trim_start_matches(is_property_space);

        // Comments and blank lines carry no entry. A comment ending in a
        // backslash is still only a comment; Java does not continue it.
        if first_content.is_empty()
            || first_content.starts_with('#')
            || first_content.starts_with('!')
        {
            index += 1;
            continue;
        }

        let mut logical = String::new();
        let mut current = first;
        loop {
            let trailing = trailing_backslashes(current);
            if trailing.is_multiple_of(2) {
                logical.push_str(current);
                break;
            }

            if index + 1 < lines.len() {
                // The backslash escapes the line terminator. Indentation on
                // the following physical line is not part of the value.
                logical.push_str(&current[..current.len() - 1]);
                index += 1;
                current = lines[index].trim_start_matches(is_property_space);
                continue;
            }

            // Properties.load treats a trailing backslash at EOF as a
            // continuation with no following line, so the backslash is removed.
            logical.push_str(&current[..current.len() - 1]);
            break;
        }

        if let Some(entry) = parse_logical_line(&logical, start_line) {
            entries.push(entry);
        }
        index += 1;
    }

    entries
}

/// Render entries as `key=value` lines with a trailing newline.
pub fn render(entries: &[Entry]) -> String {
    let mut text = String::new();
    for entry in entries {
        text.push_str(&escape_key(&entry.key));
        text.push('=');
        text.push_str(&escape_value(&entry.value));
        text.push('\n');
    }
    text
}

/// Sort by key, case-insensitively, preserving the input order of equal keys.
pub fn sorted(entries: &[Entry]) -> Vec<Entry> {
    let mut result = entries.to_vec();
    // `sort_by` is stable, which keeps related Gradle keys in their file order.
    result.sort_by_key(|left| left.key.to_lowercase());
    result
}

/// Split on `\n`, `\r\n` or a lone `\r`, keeping 1-based line positions.
fn natural_lines(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut index = 0;

    while index < bytes.len() {
        match bytes[index] {
            b'\n' => {
                lines.push(&text[start..index]);
                index += 1;
                start = index;
            }
            b'\r' => {
                lines.push(&text[start..index]);
                index += 1;
                if index < bytes.len() && bytes[index] == b'\n' {
                    index += 1;
                }
                start = index;
            }
            _ => index += 1,
        }
    }

    if start < bytes.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// Java's properties parser treats only space, tab and form feed as separators.
fn is_property_space(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\u{000C}')
}

fn trailing_backslashes(text: &str) -> usize {
    text.chars()
        .rev()
        .take_while(|character| *character == '\\')
        .count()
}

fn parse_logical_line(line: &str, line_number: usize) -> Option<Entry> {
    let start = line
        .find(|character| !is_property_space(character))
        .unwrap_or(line.len());
    if start == line.len() {
        return None;
    }
    let rest = &line[start..];

    // A separator is the first `=`, `:` or whitespace that is not escaped.
    let mut escaped = false;
    let mut separator = None;
    for (offset, character) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '=' | ':' => {
                separator = Some((offset, character));
                break;
            }
            character if is_property_space(character) => {
                separator = Some((offset, character));
                break;
            }
            _ => {}
        }
    }

    let (key, value) = match separator {
        Some((offset, separator)) => {
            let key = &rest[..offset];
            let mut value = &rest[offset + separator.len_utf8()..];
            if is_property_space(separator) {
                value = value.trim_start_matches(is_property_space);
                // After a whitespace separator Java also ignores one `=` or `:`.
                if let Some(next) = value.chars().next() {
                    if next == '=' || next == ':' {
                        value = &value[next.len_utf8()..];
                    }
                }
            }
            (key, value.trim_start_matches(is_property_space))
        }
        None => (rest, ""),
    };

    Some(Entry {
        key: unescape(key),
        value: unescape(value),
        line: line_number,
    })
}

fn unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut characters = raw.chars().peekable();
    let mut pending_high = None;

    while let Some(character) = characters.next() {
        if character != '\\' {
            flush_pending_high(&mut pending_high, &mut out);
            out.push(character);
            continue;
        }

        match characters.next() {
            None => {
                // A lone final backslash has nothing to escape; keep it.
                flush_pending_high(&mut pending_high, &mut out);
                out.push('\\');
            }
            Some('t') => {
                flush_pending_high(&mut pending_high, &mut out);
                out.push('\t');
            }
            Some('n') => {
                flush_pending_high(&mut pending_high, &mut out);
                out.push('\n');
            }
            Some('r') => {
                flush_pending_high(&mut pending_high, &mut out);
                out.push('\r');
            }
            Some('f') => {
                flush_pending_high(&mut pending_high, &mut out);
                out.push('\u{000C}');
            }
            Some('u') => {
                let mut hex = String::new();
                while hex.len() < 4 {
                    match characters.peek().copied() {
                        Some(next) if next.is_ascii_hexdigit() => {
                            hex.push(next);
                            characters.next();
                        }
                        _ => break,
                    }
                }
                if hex.len() == 4 {
                    let code = u32::from_str_radix(&hex, 16).unwrap_or(0);
                    push_unicode(code, &mut pending_high, &mut out);
                } else {
                    // Not four hex digits: keep what was written so the user
                    // can see and fix the malformed escape.
                    flush_pending_high(&mut pending_high, &mut out);
                    out.push('\\');
                    out.push('u');
                    out.push_str(&hex);
                }
            }
            Some(other) => {
                // Java drops the backslash for escapes it does not know.
                flush_pending_high(&mut pending_high, &mut out);
                out.push(other);
            }
        }
    }

    flush_pending_high(&mut pending_high, &mut out);
    out
}

fn flush_pending_high(pending: &mut Option<u16>, out: &mut String) {
    if pending.take().is_some() {
        // Rust strings cannot hold a lone UTF-16 surrogate.
        out.push('\u{FFFD}');
    }
}

fn push_unicode(code: u32, pending: &mut Option<u16>, out: &mut String) {
    if let Some(high) = pending.take() {
        if (0xDC00..=0xDFFF).contains(&code) {
            let scalar = 0x1_0000 + ((high as u32 - 0xD800) << 10) + (code - 0xDC00);
            if let Some(character) = char::from_u32(scalar) {
                out.push(character);
                return;
            }
        } else {
            out.push('\u{FFFD}');
        }
    }

    match code {
        0xD800..=0xDBFF => *pending = Some(code as u16),
        0xDC00..=0xDFFF => out.push('\u{FFFD}'),
        _ => match char::from_u32(code) {
            Some(character) => out.push(character),
            None => out.push('\u{FFFD}'),
        },
    }
}

fn escape_key(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    for character in key.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{000C}' => out.push_str("\\f"),
            '=' => out.push_str("\\="),
            ':' => out.push_str("\\:"),
            '#' => out.push_str("\\#"),
            '!' => out.push_str("\\!"),
            // Any unescaped space would end the key.
            ' ' => out.push_str("\\ "),
            character if character.is_control() => {
                out.push_str(&format!("\\u{:04X}", character as u32))
            }
            character => out.push(character),
        }
    }
    out
}

fn escape_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let length = value.chars().count();
    for (index, character) in value.chars().enumerate() {
        match character {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{000C}' => out.push_str("\\f"),
            '=' => out.push_str("\\="),
            ':' => out.push_str("\\:"),
            '#' => out.push_str("\\#"),
            '!' => out.push_str("\\!"),
            // Interior spaces are safe in a value; edge spaces are not.
            ' ' if index == 0 || index + 1 == length => out.push_str("\\ "),
            character if character.is_control() => {
                out.push_str(&format!("\\u{:04X}", character as u32))
            }
            character => out.push(character),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, value: &str, line: usize) -> Entry {
        Entry {
            key: key.to_string(),
            value: value.to_string(),
            line,
        }
    }

    #[test]
    fn comments_and_blank_lines_are_skipped() {
        let entries = parse("# comment\n\n! another\n  # indented\na=1\n");
        assert_eq!(entries, vec![entry("a", "1", 5)]);
    }

    #[test]
    fn both_separators_and_whitespace_separator_work() {
        let entries = parse("a=1\nb: 2\nc 3\nd = 4\ne\t:\t5\n");
        assert_eq!(
            entries,
            vec![
                entry("a", "1", 1),
                entry("b", "2", 2),
                entry("c", "3", 3),
                entry("d", "4", 4),
                entry("e", "5", 5),
            ]
        );
    }

    #[test]
    fn continuation_lines_are_joined_at_the_first_line() {
        let entries = parse("a = one\\\n    two\\\n three\nb=2\n");
        assert_eq!(
            entries,
            vec![entry("a", "onetwothree", 1), entry("b", "2", 4)]
        );
    }

    #[test]
    fn escaped_values_are_decoded() {
        let entries = parse(r"a=one\ two\=three\:four\\five\nline\ttab");
        assert_eq!(entries[0].value, "one two=three:four\\five\nline\ttab");
    }

    #[test]
    fn unicode_escapes_work_in_keys_and_values() {
        let entries = parse(r"\u006b\u0065\u0079=\u00e9\uD83D\uDE00");
        assert_eq!(entries[0].key, "key");
        assert_eq!(entries[0].value, "é😀");
    }

    #[test]
    fn empty_values_are_kept() {
        let entries = parse("a=\nb:\nc\nd =\n");
        assert_eq!(
            entries,
            vec![
                entry("a", "", 1),
                entry("b", "", 2),
                entry("c", "", 3),
                entry("d", "", 4),
            ]
        );
    }

    #[test]
    fn render_and_parse_round_trip() {
        let entries = vec![
            entry("plain", "value", 1),
            entry("a b", " leading and trailing ", 2),
            entry("a=b:c#d!e", "x=y:z#w!v", 3),
            entry("#key", "line1\nline2\ttab", 4),
        ];

        let parsed = parse(&render(&entries));
        let actual: Vec<(String, String)> = parsed
            .into_iter()
            .map(|entry| (entry.key, entry.value))
            .collect();
        let expected: Vec<(String, String)> = entries
            .iter()
            .map(|entry| (entry.key.clone(), entry.value.clone()))
            .collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn sorting_is_case_insensitive_and_stable() {
        let entries = vec![
            entry("b", "1", 1),
            entry("A", "2", 2),
            entry("a", "3", 3),
            entry("B", "4", 4),
        ];

        let keys: Vec<String> = sorted(&entries)
            .into_iter()
            .map(|entry| entry.key)
            .collect();
        assert_eq!(keys, vec!["A", "a", "b", "B"]);
    }

    #[test]
    fn crlf_and_lone_cr_are_line_breaks() {
        let entries = parse("a=1\r\nb=2\rc=3\n");
        assert_eq!(
            entries,
            vec![entry("a", "1", 1), entry("b", "2", 2), entry("c", "3", 3)]
        );
    }

    #[test]
    fn a_comment_ending_in_a_backslash_is_not_continued() {
        let entries = parse("# comment\\\na=1\n");
        assert_eq!(entries, vec![entry("a", "1", 2)]);
    }

    #[test]
    fn malformed_unicode_escape_is_kept() {
        let entries = parse(r"a=\u12G4");
        assert_eq!(entries[0].value, r"\u12G4");
    }
}
