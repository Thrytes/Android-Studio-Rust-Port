//! Auto-close quotes and brackets while typing (parity catalog RS-035).
//!
//! Offsets are character offsets, matching the editor caret model. Pairing is
//! deliberately conservative: an opening bracket or quote only gets a partner
//! when the next character is whitespace or the end of the text, so typing
//! `(` before an identifier never inserts a `)` into the middle of a word.
//! The pairs are the Kotlin/XML set: `()`, `[]`, `{}`, `""` and `''`.

/// The closing delimiter for an opening one.
fn closer_for(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' => Some('"'),
        '\'' => Some('\''),
        _ => None,
    }
}

/// Whether `ch` can close a pair.
fn is_closer(ch: char) -> bool {
    matches!(ch, ')' | ']' | '}' | '"' | '\'')
}

/// Type `ch` at `caret` (character offset), returning the text and new caret.
///
/// An opening bracket or quote inserts its partner when the next character is
/// whitespace or the end of the text. Typing a closing delimiter that is
/// already under the caret moves over it instead of doubling it, which is the
/// "type through" half of the feature.
pub fn typed(text: &str, caret: usize, ch: char) -> (String, usize) {
    let caret = caret.min(text.chars().count());
    let at = byte_index(text, caret);
    let next = text[at..].chars().next();

    // Type through an existing closing delimiter instead of doubling it.
    if next == Some(ch) && is_closer(ch) {
        return (text.to_string(), caret + 1);
    }

    if let Some(close) = closer_for(ch) {
        // Pair only at a word boundary: `foo(` must not become `foo()`.
        if next.map_or(true, char::is_whitespace) {
            let mut out = String::with_capacity(text.len() + ch.len_utf8() + close.len_utf8());
            out.push_str(&text[..at]);
            out.push(ch);
            out.push(close);
            out.push_str(&text[at..]);
            return (out, caret + 1);
        }
    }

    let mut out = String::with_capacity(text.len() + ch.len_utf8());
    out.push_str(&text[..at]);
    out.push(ch);
    out.push_str(&text[at..]);
    (out, caret + 1)
}

/// Wrap `start..end` (character offsets) in the pair opened by `open`.
///
/// Returns the text and the selection that covers the wrapped content. A
/// reversed or out-of-range range clamps, and an empty selection leaves the
/// caret between the two delimiters.
pub fn wrap(text: &str, start: usize, end: usize, open: char) -> (String, usize, usize) {
    let (start, end) = clamp_range(start, end, text.chars().count());
    let start_byte = byte_index(text, start);
    let end_byte = byte_index(text, end);
    let close = closer_for(open);

    let extra = open.len_utf8() + close.map_or(0, char::len_utf8);
    let mut out = String::with_capacity(text.len() + extra);
    out.push_str(&text[..start_byte]);
    out.push(open);
    out.push_str(&text[start_byte..end_byte]);
    if let Some(close) = close {
        out.push(close);
    }
    out.push_str(&text[end_byte..]);

    // The selection stays on the original text, now shifted by the opener.
    (out, start + 1, end + 1)
}

/// Move over `ch` when it is already the next character, else `None`.
///
/// Only closing delimiters can be typed through: pressing `(` in front of an
/// existing `)` should insert a new pair, not jump over the old one.
pub fn skip_over(text: &str, caret: usize, ch: char) -> Option<usize> {
    let caret = caret.min(text.chars().count());
    let at = byte_index(text, caret);
    if text[at..].chars().next() == Some(ch) && is_closer(ch) {
        Some(caret + 1)
    } else {
        None
    }
}

/// Clamp a character range to `len` and order it low..high.
fn clamp_range(start: usize, end: usize, len: usize) -> (usize, usize) {
    let start = start.min(len);
    let end = end.min(len);
    if start <= end {
        (start, end)
    } else {
        (end, start)
    }
}

/// Byte index of a character offset, clamped to the end of `text`.
fn byte_index(text: &str, char_offset: usize) -> usize {
    text.char_indices()
        .nth(char_offset)
        .map_or(text.len(), |(byte, _)| byte)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_at_the_end_and_before_whitespace() {
        assert_eq!(typed("", 0, '('), ("()".to_string(), 1));
        assert_eq!(typed("x ", 1, '['), ("x[] ".to_string(), 2));
        assert_eq!(typed("a b", 1, '{'), ("a{} b".to_string(), 2));
    }

    #[test]
    fn does_not_pair_before_a_word() {
        assert_eq!(typed("foo", 0, '('), ("(foo".to_string(), 1));
        assert_eq!(typed("ab", 1, '"'), ("a\"b".to_string(), 2));
    }

    #[test]
    fn types_through_an_existing_closer() {
        assert_eq!(typed("()", 1, ')'), ("()".to_string(), 2));
        assert_eq!(typed("\"\"", 1, '"'), ("\"\"".to_string(), 2));
        // An opener is never skipped: a new pair is inserted instead.
        assert_eq!(typed(")", 0, '('), ("()".to_string(), 1));
    }

    #[test]
    fn inserts_a_lone_closer_when_nothing_matches() {
        assert_eq!(typed("(", 1, ')'), ("()".to_string(), 2));
        assert_eq!(typed("a", 1, ']'), ("a]".to_string(), 2));
    }

    #[test]
    fn quotes_pair() {
        assert_eq!(typed("", 0, '"'), ("\"\"".to_string(), 1));
        assert_eq!(typed("", 0, '\''), ("''".to_string(), 1));
    }

    #[test]
    fn wraps_a_selection() {
        assert_eq!(wrap("abc", 0, 3, '('), ("(abc)".to_string(), 1, 4));
        assert_eq!(wrap("abc", 3, 0, '{'), ("{abc}".to_string(), 1, 4));
    }

    #[test]
    fn wraps_an_empty_selection_between_the_delimiters() {
        assert_eq!(wrap("", 0, 0, '['), ("[]".to_string(), 1, 1));
        assert_eq!(wrap("ab", 1, 1, '"'), ("a\"\"b".to_string(), 2, 2));
    }

    #[test]
    fn unknown_opener_wraps_only_itself() {
        assert_eq!(wrap("x", 0, 1, '<'), ("<x".to_string(), 1, 2));
    }

    #[test]
    fn skip_over_only_matches_closers() {
        assert_eq!(skip_over(")", 0, ')'), Some(1));
        assert_eq!(skip_over("x)", 1, ')'), Some(2));
        assert_eq!(skip_over(")", 0, ']'), None);
        assert_eq!(skip_over("(", 0, '('), None);
        assert_eq!(skip_over("", 0, ')'), None);
    }

    #[test]
    fn caret_past_the_end_clamps() {
        assert_eq!(typed("ab", 99, '('), ("ab()".to_string(), 3));
        assert_eq!(skip_over("ab", 99, ')'), None);
    }

    #[test]
    fn character_offsets_survive_multibyte_text() {
        assert_eq!(typed("é", 1, '('), ("é()".to_string(), 2));
        assert_eq!(skip_over("é)", 1, ')'), Some(2));
        assert_eq!(wrap("é", 0, 1, '['), ("[é]".to_string(), 1, 2));
    }
}
