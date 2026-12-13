//! Toggle a `/* ... */` block comment over a selection (parity catalog RS-032).
//!
//! The editor speaks character offsets, so the public entry points take
//! character indices and convert them to byte boundaries before slicing. A
//! selection that is reversed or past the end of the document clamps instead
//! of panicking. The whole toggle is returned as one replacement text so the
//! caller can record a single undo step.

/// Toggle a block comment around `start..end` (character offsets).
///
/// When the selected range is already wrapped in `/*` and `*/` (surrounding
/// whitespace ignored) the delimiters are removed; otherwise they are added.
/// Returns the new text and the resulting selection. An empty selection
/// inserts an empty comment pair with the caret between the delimiters.
pub fn toggle(text: &str, start: usize, end: usize) -> (String, usize, usize) {
    let (start, end) = clamp_range(start, end, text.chars().count());

    // Nothing selected: there is no code to wrap, so leave an empty comment
    // and keep the caret inside it for the body the user types next.
    if start == end {
        let at = byte_index(text, start);
        let mut out = String::with_capacity(text.len() + 4);
        out.push_str(&text[..at]);
        out.push_str("/**/");
        out.push_str(&text[at..]);
        return (out, start + 2, start + 2);
    }

    let start_byte = byte_index(text, start);
    let end_byte = byte_index(text, end);

    // Indentation and trailing newlines are not part of the commented code:
    // ignore them when deciding whether the selection is already wrapped.
    let open = skip_whitespace(text, start_byte, end_byte, true);
    let close = skip_whitespace(text, start_byte, end_byte, false);

    if close >= open + 4 && text[open..].starts_with("/*") && text[..close].ends_with("*/") {
        // Remove the closer first so the opener's byte offsets stay valid.
        let mut out = String::with_capacity(text.len() - 4);
        out.push_str(&text[..open]);
        out.push_str(&text[open + 2..close - 2]);
        out.push_str(&text[close..]);
        let selection_start = text[..open].chars().count();
        let selection_end = selection_start + text[open + 2..close - 2].chars().count();
        return (out, selection_start, selection_end);
    }

    let mut out = String::with_capacity(text.len() + 4);
    out.push_str(&text[..start_byte]);
    out.push_str("/*");
    out.push_str(&text[start_byte..end_byte]);
    out.push_str("*/");
    out.push_str(&text[end_byte..]);
    (out, start, end + 4)
}

/// Whether a closed block comment starts at or after `start`.
///
/// Leading whitespace is ignored. The check is local to the text at `start`:
/// it asks whether a selection beginning there is wrapped, not whether the
/// offset happens to sit inside an earlier comment.
pub fn is_commented(text: &str, start: usize) -> bool {
    let start = start.min(text.chars().count());
    let rest = text[byte_index(text, start)..].trim_start();
    rest.starts_with("/*") && rest[2..].contains("*/")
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

/// First non-whitespace byte inside `start..end`, or the range edge.
///
/// `forward` selects the first such byte; otherwise the byte just past the
/// last non-whitespace character is returned. Both edges are char boundaries.
fn skip_whitespace(text: &str, start: usize, end: usize, forward: bool) -> usize {
    if forward {
        let mut at = start;
        for (offset, ch) in text[start..end].char_indices() {
            if !ch.is_whitespace() {
                return start + offset;
            }
            at = start + offset + ch.len_utf8();
        }
        at
    } else {
        for (offset, ch) in text[start..end].char_indices().rev() {
            if !ch.is_whitespace() {
                return start + offset + ch.len_utf8();
            }
        }
        start
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_a_selection() {
        let (text, start, end) = toggle("let x = 1;", 4, 5);
        assert_eq!(text, "let /*x*/ = 1;");
        // The selection covers the inserted delimiters.
        assert_eq!((start, end), (4, 9));
        assert!(is_commented(&text, start));
    }

    #[test]
    fn multiline_selection_keeps_line_breaks() {
        let source = "a\nb\nc";
        let (wrapped, start, end) = toggle(source, 0, 5);
        assert_eq!(wrapped, "/*a\nb\nc*/");
        assert_eq!((start, end), (0, 9));
        let (back, start, end) = toggle(&wrapped, start, end);
        assert_eq!(back, source);
        assert_eq!((start, end), (0, 5));
    }

    #[test]
    fn toggle_is_its_own_inverse() {
        let source = "if (x) {\n    y();\n}";
        let first = toggle(source, 3, 18);
        let second = toggle(&first.0, first.1, first.2);
        assert_eq!(second.0, source);
        assert_eq!((second.1, second.2), (3, 18));
    }

    #[test]
    fn uncomments_with_surrounding_whitespace() {
        let (text, start, end) = toggle("  /* x */  ", 0, 11);
        // The delimiters go, the inner space and the outer padding stay.
        assert_eq!(text, "   x   ");
        assert_eq!((start, end), (2, 5));
    }

    #[test]
    fn is_commented_needs_an_opener_and_a_closer() {
        assert!(is_commented("  /* x */", 0));
        assert!(!is_commented("/* still open", 0));
        assert!(!is_commented("x /* y */", 0));
        assert!(!is_commented("plain", 0));
    }

    #[test]
    fn empty_selection_inserts_an_empty_comment() {
        let (text, start, end) = toggle("ab", 1, 1);
        assert_eq!(text, "a/**/b");
        assert_eq!((start, end), (3, 3));
    }

    #[test]
    fn reversed_and_out_of_range_selections_clamp() {
        let (text, _, _) = toggle("let x = 1;", 5, 4);
        assert_eq!(text, "let /*x*/ = 1;");
        let (text, start, end) = toggle("ab", 99, 99);
        assert_eq!(text, "ab/**/");
        assert_eq!((start, end), (4, 4));
    }

    #[test]
    fn character_offsets_survive_multibyte_text() {
        let source = "éé x";
        let (wrapped, start, end) = toggle(source, 3, 4);
        assert_eq!(wrapped, "éé /*x*/");
        assert_eq!((start, end), (3, 8));
        let (back, start, end) = toggle(&wrapped, start, end);
        assert_eq!(back, source);
        assert_eq!((start, end), (3, 4));
    }
}
