//! Paste-from-another-language support for Java string literals.
//!
//! Clipboard text cannot be dropped into a Java literal verbatim: a literal may
//! not span lines and the characters `"`, `\`, newline and tab would terminate
//! or corrupt it. [`paste`] escapes the clipboard and emits one literal per
//! clipboard line joined with `+`, while [`decode`] reconstructs the value so the
//! editor can prove the paste matches the clipboard.

/// Escape the characters that would terminate or corrupt a Java string literal.
///
/// Everything else is legal inside a literal, so it is left untouched.
pub fn escape_for_java(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            other => out.push(other),
        }
    }
    out
}

/// Undo [`escape_for_java`].
///
/// Unknown escapes are kept verbatim (backslash included) so decoding never
/// silently loses characters that were pasted from another language.
pub fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                // Not one of our escapes: preserve it exactly as it came in.
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Paste `clipboard` into an existing literal body, returning Java source.
///
/// `existing` is literal content without the surrounding quotes, so it is
/// emitted as-is. Each clipboard line becomes its own literal because Java
/// literals cannot contain a raw newline; the lines are joined with `+`.
/// An empty clipboard simply re-quotes the existing content.
pub fn paste(existing: &str, clipboard: &str) -> String {
    if clipboard.is_empty() {
        return format!("\"{}\"", existing);
    }

    let lines: Vec<&str> = clipboard.split('\n').collect();
    let last = lines.len() - 1;
    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            out.push_str(" +\n");
        }
        out.push('"');
        if i == 0 {
            out.push_str(existing);
        }
        out.push_str(&escape_for_java(line));
        if i != last {
            // Keep the newline inside the literal so the joined value is exact.
            out.push_str("\\n");
        }
        out.push('"');
    }
    out
}

/// Collect the raw contents of every quoted literal in `pasted`.
///
/// Escapes are copied through untouched: skipping the character after a
/// backslash stops an escaped quote from being mistaken for the closing quote.
fn literal_contents(pasted: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quote = false;
    let mut chars = pasted.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                if in_quote {
                    parts.push(std::mem::take(&mut current));
                }
                in_quote = !in_quote;
            }
            '\\' if in_quote => {
                current.push('\\');
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            _ if in_quote => current.push(ch),
            _ => {}
        }
    }
    parts
}

/// Rebuild the pasted value: concatenate the literals, then unescape them.
pub fn decode(pasted: &str) -> String {
    unescape(&literal_contents(pasted).concat())
}

/// Whether `pasted` decodes back to `existing` followed by `clipboard`.
pub fn preserves(existing: &str, clipboard: &str, pasted: &str) -> bool {
    decode(pasted) == format!("{}{}", existing, clipboard)
}

/// Short human-readable description of a paste, e.g. `2 literal(s), 12 char(s)`.
pub fn summary(pasted: &str) -> String {
    let literals = literal_contents(pasted).len();
    let chars = decode(pasted).chars().count();
    format!("{} literal(s), {} char(s)", literals, chars)
}

/// Character range of the Java string literal body containing `column` on
/// `line`.
///
/// `column` is a character offset within `line` and the returned `(start, end)`
/// are character offsets of the body between the quotes. A column on either
/// quote counts as inside its body, an escaped quote does not close the
/// literal, and an unterminated literal extends to the end of the line.
/// Character literals (`'x'`) and `//` comments are skipped, so a quote inside
/// them is not a string literal.
pub fn literal_bounds(line: &str, column: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '/' if chars.get(i + 1) == Some(&'/') => return None,
            '\'' => {
                i += 1;
                while i < chars.len() {
                    match chars[i] {
                        '\\' => i += 2,
                        '\'' => {
                            i += 1;
                            break;
                        }
                        _ => i += 1,
                    }
                }
            }
            '"' => {
                let start = i + 1;
                let mut j = start;
                while j < chars.len() {
                    match chars[j] {
                        '\\' => j += 2,
                        '"' => break,
                        _ => j += 1,
                    }
                }
                let end = j.min(chars.len());
                if column >= i && column <= end {
                    return Some((start, end));
                }
                i = end + 1;
            }
            _ => i += 1,
        }
    }
    None
}

/// Whether `index` sits inside an escape sequence, i.e. after an odd run of
/// backslashes.
fn inside_escape(chars: &[char], floor: usize, index: usize) -> bool {
    let mut backslashes = 0;
    let mut i = index;
    while i > floor && chars[i - 1] == '\\' {
        backslashes += 1;
        i -= 1;
    }
    backslashes % 2 == 1
}

/// Paste `clipboard` at the caret when it sits inside a Java string literal.
///
/// `caret` and `anchor` are character offsets into `text`. The clipboard is
/// escaped so the literal stays valid Java (no raw line break, quote, tab or
/// backslash) and a selection fully inside the same literal is replaced.
/// Returns the whole new document text and the caret after it, or `None` when
/// the clipboard is empty, the caret is not inside a literal, the selection
/// leaves it, or an edge sits inside an escape sequence.
pub fn paste_at_caret(
    text: &str,
    caret: usize,
    anchor: usize,
    clipboard: &str,
) -> Option<(String, usize)> {
    if clipboard.is_empty() {
        return None;
    }
    let chars: Vec<char> = text.chars().collect();
    let caret = caret.min(chars.len());
    let anchor = anchor.min(chars.len());
    let line_start = chars[..caret]
        .iter()
        .rposition(|c| *c == '\n')
        .map(|p| p + 1)
        .unwrap_or(0);
    let line_end = chars[caret..]
        .iter()
        .position(|c| *c == '\n')
        .map(|p| caret + p)
        .unwrap_or(chars.len());
    let line: String = chars[line_start..line_end].iter().collect();
    let (body_start, body_end) = literal_bounds(&line, caret - line_start)?;
    let body_start = line_start + body_start;
    let body_end = line_start + body_end;
    let start = caret.min(anchor);
    let end = caret.max(anchor);
    if start < body_start || end > body_end {
        return None;
    }
    if inside_escape(&chars, body_start, start) || inside_escape(&chars, body_start, end) {
        return None;
    }
    let escaped = escape_for_java(clipboard);
    let mut out: String = chars[..start].iter().collect();
    out.push_str(&escaped);
    out.extend(chars[end..].iter());
    Some((out, start + escaped.chars().count()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_specials() {
        assert_eq!(escape_for_java("a\nb\tc\"d\\e"), "a\\nb\\tc\\\"d\\\\e");
    }

    #[test]
    fn unescape_inverts_escape() {
        let original = "line\nnext\tcol \"quoted\" back\\slash";
        assert_eq!(unescape(&escape_for_java(original)), original);
    }

    #[test]
    fn paste_one_line() {
        assert_eq!(paste("", "hello"), "\"hello\"");
    }

    #[test]
    fn paste_two_lines_joined_with_plus() {
        assert_eq!(paste("", "first\nsecond"), "\"first\\n\" +\n\"second\"");
    }

    #[test]
    fn paste_empty_clipboard() {
        assert_eq!(paste("kept", ""), "\"kept\"");
    }

    #[test]
    fn existing_content_kept() {
        assert_eq!(paste("prefix ", "next"), "\"prefix next\"");
    }

    #[test]
    fn decode_roundtrip() {
        let clipboard = "alpha\nbeta\t\"gamma\"\\";
        assert_eq!(decode(&paste("", clipboard)), clipboard);
    }

    #[test]
    fn preserves_true() {
        let clipboard = "one\ntwo";
        let pasted = paste("head:", clipboard);
        assert!(preserves("head:", clipboard, &pasted));
    }

    #[test]
    fn summary_counts_literals_and_chars() {
        assert_eq!(
            summary(&paste("", "first\nsecond")),
            "2 literal(s), 12 char(s)"
        );
    }

    #[test]
    fn unescape_unknown_kept() {
        assert_eq!(unescape("a\\qb"), "a\\qb");
    }

    #[test]
    fn escape_carriage_return() {
        assert_eq!(escape_for_java("a\r\nb"), "a\\r\\nb");
        assert_eq!(unescape("a\\r\\nb"), "a\r\nb");
    }

    #[test]
    fn crlf_clipboard_roundtrip() {
        let clipboard = "first\r\nsecond\r\n";
        assert_eq!(decode(&paste("", clipboard)), clipboard);
    }

    fn char_index(text: &str, byte: usize) -> usize {
        text[..byte].chars().count()
    }

    #[test]
    fn literal_bounds_finds_body() {
        let line = "String s = \"hello\";";
        let quote = line.find('"').unwrap();
        assert_eq!(literal_bounds(line, quote), Some((quote + 1, quote + 6)));
        assert_eq!(
            literal_bounds(line, quote + 3),
            Some((quote + 1, quote + 6))
        );
        assert_eq!(literal_bounds(line, 0), None);
        assert_eq!(literal_bounds(line, line.len()), None);
    }

    #[test]
    fn literal_bounds_skips_escaped_quote_and_comment() {
        let line = "String s = \"say \\\"hi\\\"\"; // \"not a literal\"";
        let open = line.find('"').unwrap();
        let (start, end) = literal_bounds(line, open + 1).unwrap();
        let body: String = line.chars().skip(start).take(end - start).collect();
        assert_eq!(unescape(&body), "say \"hi\"");
        let comment_quote = line.rfind('"').unwrap();
        assert_eq!(literal_bounds(line, comment_quote), None);
    }

    #[test]
    fn literal_bounds_skips_char_literal() {
        let line = "char c = '\"'; int x = 1;";
        let quote = line.find('"').unwrap();
        assert_eq!(literal_bounds(line, quote), None);
    }

    #[test]
    fn literal_bounds_unterminated_extends_to_end() {
        let line = "String s = \"abc";
        assert_eq!(literal_bounds(line, line.len()), Some((12, 15)));
    }

    #[test]
    fn paste_at_caret_in_empty_literal_matches_clipboard() {
        let source = "String s = \"\";";
        let caret = source.find('"').unwrap() + 1;
        let clipboard = "one\ntwo \"quoted\"\tend";
        let (text, new_caret) = paste_at_caret(source, caret, caret, clipboard).unwrap();
        assert_eq!(text, "String s = \"one\\ntwo \\\"quoted\\\"\\tend\";");
        assert_eq!(
            new_caret,
            caret + escape_for_java(clipboard).chars().count()
        );
        // The pasted literal decodes back to the clipboard exactly.
        let (start, end) = literal_bounds(&text, new_caret).unwrap();
        let body: String = text.chars().skip(start).take(end - start).collect();
        assert_eq!(unescape(&body), clipboard);
    }

    #[test]
    fn paste_at_caret_keeps_surrounding_content() {
        let source = "String s = \"ab\";";
        let caret = source.find('"').unwrap() + 2;
        let (text, _) = paste_at_caret(source, caret, caret, "X\nY").unwrap();
        assert_eq!(text, "String s = \"aX\\nYb\";");
    }

    #[test]
    fn paste_at_caret_replaces_selection_inside_literal() {
        let source = "String s = \"abcd\";";
        let quote = source.find('"').unwrap();
        let (text, caret) = paste_at_caret(source, quote + 2, quote + 4, "Z").unwrap();
        assert_eq!(text, "String s = \"aZd\";");
        assert_eq!(caret, quote + 3);
    }

    #[test]
    fn paste_at_caret_outside_literal_is_none() {
        let source = "int x = 1; // \"comment\"";
        assert!(paste_at_caret(source, 4, 4, "text").is_none());
        let comment_quote = source.rfind('"').unwrap();
        assert!(paste_at_caret(source, comment_quote, comment_quote, "text").is_none());
    }

    #[test]
    fn paste_at_caret_empty_clipboard_is_none() {
        let source = "String s = \"\";";
        let caret = source.find('"').unwrap() + 1;
        assert!(paste_at_caret(source, caret, caret, "").is_none());
    }

    #[test]
    fn paste_at_caret_selection_leaving_literal_is_none() {
        let source = "String s = \"ab\"; int y = 2;";
        let quote = source.find('"').unwrap();
        assert!(paste_at_caret(source, quote + 1, quote + 8, "Z").is_none());
    }

    #[test]
    fn paste_at_caret_refuses_inside_escape() {
        let source = "String s = \"a\\nb\";";
        let caret = source.find("\\n").unwrap() + 1;
        assert!(paste_at_caret(source, caret, caret, "X").is_none());
    }

    #[test]
    fn paste_at_caret_uses_character_offsets() {
        let source = "String s = \"தமிழ்\";";
        let quote = char_index(source, source.find('"').unwrap());
        let caret = quote + 1;
        let (text, _) = paste_at_caret(source, caret, caret, "ok\nfine").unwrap();
        assert_eq!(text, "String s = \"ok\\nfineதமிழ்\";");
        let (start, end) = literal_bounds(&text, caret + 1).unwrap();
        let body: String = text.chars().skip(start).take(end - start).collect();
        assert_eq!(unescape(&body), format!("ok\nfine{}", "தமிழ்"));
    }
}
