//! Join string literals across lines (parity catalog RS-426).
//!
//! Java concatenates adjacent string literals at compile time, so
//! `"abc" +` on one line and `"def"` on the next mean exactly `"abcdef"`.
//! Joining them is only safe when the joined literal unescapes to the same
//! value as the two originals concatenated - an escape split at the boundary
//! could otherwise change the text (`preserve_value` proves that per pair).
//!
//! Everything is `std` only: the scanner walks characters, not bytes, so a
//! non-ASCII literal cannot be sliced mid-character.

/// Decode the simple escapes of a Java string literal.
///
/// When `literal` is a quoted literal (optionally followed by `+`) only its
/// contents are decoded; otherwise the text is decoded as-is. `\n`, `\t`, `\"`
/// and `\\` become their characters. `\u{...}` is deliberately left as text:
/// this is an editor text transform, not a Java compiler, and unicode escapes
/// are resolved before lexing by the real compiler.
pub fn unescape(literal: &str) -> String {
    let inner = quoted_inner(literal).unwrap_or(literal);
    decode_escapes(inner)
}

/// Encode a value as the inside of a Java string literal.
///
/// Only the escapes `unescape` understands are emitted, so
/// `unescape(&escape(value)) == value` always holds. A raw carriage return is
/// left alone rather than emitted as `\r`, because decoding it back is not part
/// of the simple-escape set.
pub fn escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\t' => escaped.push_str("\\t"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

/// Join two quoted literals into one, returning `(joined literal, value)`.
///
/// Both sides must be complete quoted literals; a trailing `+` is allowed on
/// either side and is dropped. `None` means the input is not a pair of plain
/// literals (an unterminated quote, an expression, a comment...), and the
/// caller must not join it.
pub fn join_two(first: &str, second: &str) -> Option<(String, String)> {
    let first = quoted_inner(first)?;
    let second = quoted_inner(second)?;
    // Concatenating the inner text (not the decoded values) keeps escapes
    // intact: a valid literal never ends inside an escape, so no escape can
    // merge with the following literal's text.
    let joined = format!("\"{first}{second}\"");
    let value = unescape(&joined);
    Some((joined, value))
}

/// Join continued string literals in `text`, returning `(text, join count)`.
///
/// A line ending in `+` is merged with the next line when both are literals.
/// Chains keep working because a trailing `+` on the second line is carried
/// over, so `"a" +` / `"b" +` / `"c"` becomes `"abc"`. Line endings (LF or
/// CRLF) and all other lines are preserved byte for byte.
pub fn join_lines(text: &str) -> (String, usize) {
    let lines = line_parts(text);
    let mut out = String::with_capacity(text.len());
    let mut joins = 0;
    let mut index = 0;
    while index < lines.len() {
        let (mut content, mut ending) = lines[index].clone();
        while content.trim_end().ends_with('+') && index + 1 < lines.len() {
            let (next_content, next_ending) = &lines[index + 1];
            let Some((joined, _)) = join_two(&content, next_content) else {
                break;
            };
            // Keep the first line's indentation; the continuation's indent
            // only positioned the operand.
            let indent = &content[..content.len() - content.trim_start().len()];
            let carries_plus = next_content.trim_end().ends_with('+');
            content = format!("{indent}{joined}");
            if carries_plus {
                content.push_str(" +");
            }
            ending = next_ending.clone();
            joins += 1;
            index += 1;
        }
        out.push_str(&content);
        out.push_str(&ending);
        index += 1;
    }
    (out, joins)
}

/// Whether joining `first` and `second` keeps the decoded value unchanged.
///
/// This is the safety check behind `join_lines`: the joined literal must
/// unescape to exactly the concatenation of the two original values.
pub fn preserve_value(first: &str, second: &str) -> bool {
    let Some((joined, _)) = join_two(first, second) else {
        return false;
    };
    unescape(first) + &unescape(second) == unescape(&joined)
}

/// One-line description of a joined literal: `joined "abcdef" (6 char(s))`.
pub fn summary(joined: &str) -> String {
    let count = unescape(joined).chars().count();
    format!("joined {joined} ({count} char(s))")
}

/// Join the line containing `caret` with the line below it (IDE Join Lines).
///
/// `caret` is a character index - the unit the editor's caret state uses -
/// and the returned caret is in the same unit. A Java string continuation
/// (`"abc" +` followed by `"def";`) merges into one literal only when the
/// decoded value is unchanged (`preserve_value`); any other pair joins as
/// text, dropping the break and the continuation indent and keeping one
/// space where two word characters would otherwise touch. `None` means
/// there is no line below (last line, or a trailing newline).
pub fn join_at(text: &str, caret: usize) -> Option<(String, usize)> {
    let caret = char_to_byte(text, caret);
    let line_start = text[..caret].rfind('\n').map(|at| at + 1).unwrap_or(0);
    let line_end = text[caret..]
        .find('\n')
        .map(|at| caret + at)
        .unwrap_or(text.len());
    // The caret line is the last line, or only a trailing newline follows.
    if line_end + 1 >= text.len() {
        return None;
    }
    let next_start = line_end + 1;
    let next_end = text[next_start..]
        .find('\n')
        .map(|at| next_start + at)
        .unwrap_or(text.len());
    // A CR before the LF is part of the break, not of the line content.
    let left_end = if text[..line_end].ends_with('\r') {
        line_end - 1
    } else {
        line_end
    };
    let (joined, seam) = join_pair(&text[line_start..left_end], &text[next_start..next_end]);
    let caret_byte = line_start + seam;
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..line_start]);
    out.push_str(&joined);
    // Keeping the slice from the next line's end preserves its ending
    // (LF or CRLF) and everything after it byte for byte.
    out.push_str(&text[next_end..]);
    let caret = out[..caret_byte].chars().count();
    Some((out, caret))
}

/// Join two line contents, returning `(joined, seam)` where `seam` is the
/// byte offset in `joined` that the caret moves to.
fn join_pair(left: &str, right: &str) -> (String, usize) {
    let left = left.trim_end();
    let right = right.trim_start();
    if let Some(pair) = merge_literals(left, right) {
        return pair;
    }
    let spaced = needs_space(left, right);
    let mut joined = String::with_capacity(left.len() + right.len() + 1);
    joined.push_str(left);
    if spaced {
        joined.push(' ');
    }
    let seam = joined.len();
    joined.push_str(right);
    (joined, seam)
}

/// Merge `"abc" +` with `"def";` into `"abcdef";` when the value survives.
fn merge_literals(left: &str, right: &str) -> Option<(String, usize)> {
    let left = left.strip_suffix('+')?.trim_end();
    let (start, first) = trailing_literal(left)?;
    let (second, rest) = leading_literal(right)?;
    if !preserve_value(first, second) {
        return None;
    }
    let (joined, _) = join_two(first, second)?;
    let mut out = String::with_capacity(left.len() + joined.len() + rest.len());
    out.push_str(&left[..start]);
    out.push_str(&joined);
    let seam = out.len();
    out.push_str(rest);
    Some((out, seam))
}

/// Whether a plain text join needs one separating space.
fn needs_space(left: &str, right: &str) -> bool {
    let (Some(a), Some(b)) = (left.chars().last(), right.chars().next()) else {
        return false;
    };
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    if word(a) && word(b) {
        return true;
    }
    if a == ',' {
        return true;
    }
    // Operators stay readable next to an operand (`= 1`, `+ "x"`), while
    // `==`, `->` and `::` keep their two halves together.
    let operator = matches!(
        a,
        '+' | '-' | '*' | '/' | '%' | '=' | '<' | '>' | '!' | '&' | '|' | '?' | ':'
    );
    operator && (word(b) || b == '"')
}

/// The quoted literal ending `text`, with its byte start, if there is one.
fn trailing_literal(text: &str) -> Option<(usize, &str)> {
    let mut open = None;
    let mut escaped = false;
    for (at, ch) in text.char_indices() {
        match open {
            None => {
                if ch == '"' {
                    open = Some(at);
                    escaped = false;
                }
            }
            Some(start) => {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    if text[at + 1..].trim().is_empty() {
                        return Some((start, &text[start..=at]));
                    }
                    open = None;
                }
            }
        }
    }
    None
}

/// The quoted literal starting `text`, with the text after it.
fn leading_literal(text: &str) -> Option<(&str, &str)> {
    if !text.starts_with('"') {
        return None;
    }
    let mut escaped = false;
    for (at, ch) in text.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Some((&text[..=at], &text[at + 1..]));
        }
    }
    None
}

/// Byte offset of a character index, clamped to the end of `text`.
fn char_to_byte(text: &str, caret: usize) -> usize {
    text.char_indices()
        .nth(caret)
        .map(|(at, _)| at)
        .unwrap_or(text.len())
}

/// The text inside a quoted literal, or `None` when `text` is not exactly one.
///
/// A single trailing `+` is tolerated because continued lines carry it. The
/// closing quote is found by scanning escapes, never by `rfind('"')`: the last
/// quote of `"a\""` is escaped and does not close the literal.
fn quoted_inner(text: &str) -> Option<&str> {
    let text = text.trim();
    let text = match text.strip_suffix('+') {
        Some(rest) => rest.trim_end(),
        None => text,
    };
    let mut chars = text.char_indices();
    match chars.next() {
        Some((_, '"')) => {}
        _ => return None,
    }
    let mut escaped = false;
    for (index, ch) in chars {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            // A closing quote must end the argument; anything after it means
            // this is an expression, not one literal.
            return if text[index + 1..].trim().is_empty() {
                Some(&text[1..index])
            } else {
                None
            };
        }
    }
    // Unterminated: the final quote was escaped, or there was none.
    None
}

/// Decode `\n`, `\t`, `\"` and `\\`; keep every other escape as written.
fn decode_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            // `\u{...}` and unknown escapes stay text: decoding them would
            // claim a compiler's job and could change the value silently.
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Split `text` into `(content, line ending)` pairs without losing endings.
fn line_parts(text: &str) -> Vec<(String, String)> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find('\n') {
        let line = &rest[..at];
        // A CR before the LF belongs to the ending, not the content.
        let (content, ending) = match line.strip_suffix('\r') {
            Some(content) => (content, "\r\n"),
            None => (line, "\n"),
        };
        parts.push((content.to_string(), ending.to_string()));
        rest = &rest[at + 1..];
    }
    if !rest.is_empty() {
        parts.push((rest.to_string(), String::new()));
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_two_literals() {
        assert_eq!(
            join_two(r#""ab""#, r#""cd""#),
            Some((r#""abcd""#.to_string(), "abcd".to_string()))
        );
    }

    #[test]
    fn plus_on_first_line_is_accepted() {
        assert_eq!(
            join_two(r#""ab" +"#, r#""cd""#),
            Some((r#""abcd""#.to_string(), "abcd".to_string()))
        );
    }

    #[test]
    fn plus_on_second_line_is_accepted() {
        assert_eq!(
            join_two(r#""ab""#, r#""cd" +"#),
            Some((r#""abcd""#.to_string(), "abcd".to_string()))
        );
    }

    #[test]
    fn unescapes_simple_escapes() {
        assert_eq!(unescape(r#""a\nb\tc\"d\\e""#), "a\nb\tc\"d\\e");
        // Unicode escapes are text, not decoded.
        assert_eq!(unescape(r#""\u{1F600}""#), r#"\u{1F600}"#);
    }

    #[test]
    fn escape_roundtrips() {
        let value = "line\n\ttab \"quoted\" back\\slash";
        assert_eq!(unescape(&escape(value)), value);
    }

    #[test]
    fn value_is_preserved() {
        assert!(preserve_value(r#""ab""#, r#""cd""#));
        assert!(preserve_value(r#""a\n" +"#, r#""b\t""#));
        assert!(!preserve_value("ab", r#""cd""#));
    }

    #[test]
    fn non_literals_do_not_join() {
        assert_eq!(join_two("ab", r#""cd""#), None);
        assert_eq!(join_two(r#""ab"#, r#""cd""#), None);
        assert_eq!(join_two(r#""a" + "b""#, r#""c""#), None);
    }

    #[test]
    fn join_lines_counts_joins() {
        let text = "\"abc\" +\n    \"def\" +\n    \"ghi\"\nplain\n";
        let (joined, count) = join_lines(text);
        assert_eq!(count, 2);
        assert_eq!(joined, "\"abcdefghi\"\nplain\n");
    }

    #[test]
    fn join_lines_keeps_crlf() {
        let (joined, count) = join_lines("\"a\" +\r\n\"b\"\r\n");
        assert_eq!(count, 1);
        assert_eq!(joined, "\"ab\"\r\n");
    }

    #[test]
    fn summary_reports_length() {
        assert_eq!(summary(r#""abcdef""#), r#"joined "abcdef" (6 char(s))"#);
    }

    #[test]
    fn text_without_joins_is_unchanged() {
        let text = "int x = 1;\nString s = \"abc\";\n";
        assert_eq!(join_lines(text), (text.to_string(), 0));

        // A `+` that is not followed by a literal is left alone.
        let arithmetic = "let y = 1 +\n2;\n";
        assert_eq!(join_lines(arithmetic), (arithmetic.to_string(), 0));
    }

    #[test]
    fn join_at_merges_java_string_literals_and_keeps_the_value() {
        let text = "String s = \"abc\" +\n    \"def\";\nint n = 1;\n";
        let (joined, caret) = join_at(text, 5).unwrap();
        assert_eq!(joined, "String s = \"abcdef\";\nint n = 1;\n");
        let before_caret: String = joined.chars().take(caret).collect();
        assert!(before_caret.ends_with("\"abcdef\""), "{before_caret:?}");
        // Same compiled value as the two original literals concatenated.
        let originals = format!("{}{}", unescape("\"abc\""), unescape("\"def\""));
        assert_eq!(unescape("\"abcdef\""), originals);
    }

    #[test]
    fn join_at_preserves_escaped_literal_values() {
        let text = "String s = \"a\\n\" +\n  \"b\\t\";\n";
        let (joined, _) = join_at(text, 0).unwrap();
        assert_eq!(joined, "String s = \"a\\nb\\t\";\n");
        assert_eq!(unescape("\"a\\nb\\t\""), "a\nb\t");
    }

    #[test]
    fn join_at_inserts_one_space_between_words() {
        let (joined, _) = join_at("int x =\n    1;\n", 0).unwrap();
        assert_eq!(joined, "int x = 1;\n");
    }

    #[test]
    fn join_at_keeps_punctuation_tight() {
        let (joined, _) = join_at("foo(\n    bar)\n", 0).unwrap();
        assert_eq!(joined, "foo(bar)\n");
    }

    #[test]
    fn join_at_keeps_crlf() {
        let (joined, _) = join_at("\"a\" +\r\n  \"b\"\r\n", 0).unwrap();
        assert_eq!(joined, "\"ab\"\r\n");
    }

    #[test]
    fn join_at_last_line_does_nothing() {
        assert_eq!(join_at("a\nb", 3), None);
        assert_eq!(join_at("a\n", 0), None);
    }

    #[test]
    fn join_at_caret_is_a_character_index() {
        let text = "val s = \"héllo\" +\n    \"wörld\"\n";
        let caret = text[..text.find('+').unwrap()].chars().count();
        let (joined, _) = join_at(text, caret).unwrap();
        assert_eq!(joined, "val s = \"héllowörld\"\n");
    }
}
