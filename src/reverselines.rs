//! Reverse line order, for the whole buffer or only a selection (parity catalog RS-434).
//!
//! Duplicate lines are ordinary lines here: reversing `a b a` yields `a b a`
//! with both copies of `a` still present, never a deduplicated result.
//!
//! Offsets are CHARACTER offsets, matching editor selections: a multi-byte
//! character counts once and is never split. Line endings stay attached to
//! their position, not to their line body, so reversing cannot change the
//! text length, invent a trailing newline or glue the last line to the next
//! one. CRLF is one break; a lone CR stays inside its line.

use std::collections::HashSet;

/// One line: its body, its break and the character range it occupies.
struct Line<'a> {
    body: &'a str,
    ending: &'a str,
    /// Character offset where the line starts.
    start: usize,
    /// Character offset just past the line's break (the next line's start).
    end: usize,
}

/// Reverse the order of every line, keeping the final-break property.
pub fn reverse(text: &str) -> String {
    let lines = split_lines(text);
    let mut out = String::with_capacity(text.len());
    for position in 0..lines.len() {
        // Bodies move, endings stay put: the last position keeps whatever
        // ending the last line had, so a trailing newline survives exactly once
        // and mixed CRLF/LF input is not rewritten.
        out.push_str(lines[lines.len() - 1 - position].body);
        out.push_str(lines[position].ending);
    }
    out
}

/// Line bodies touched by the character range `start..end`.
///
/// The range is half-open, so a selection ending exactly at a line start does
/// not include that line. An empty range touches nothing.
pub fn selected_lines(text: &str, start: usize, end: usize) -> Vec<String> {
    let (start, end) = clamp_range(text, start, end);
    split_lines(text)
        .iter()
        .filter(|line| touched(line, start, end))
        .map(|line| line.body.to_string())
        .collect()
}

/// Reverse only the lines touched by `start..end`, returning the new text and
/// the selection end offset after the operation.
///
/// The selection grows to whole lines: the returned offset is the end of the
/// reversed block (after the last selected line's break, when it has one), so a
/// partial selection becomes a full-line selection. The block keeps its
/// character length, so the offset is valid in both the old and new text.
pub fn reverse_selection(text: &str, start: usize, end: usize) -> (String, usize) {
    let (start, end) = clamp_range(text, start, end);
    let lines = split_lines(text);
    let Some((first, last)) = line_span(&lines, start, end) else {
        // Nothing touched: leave the buffer alone rather than guessing a line.
        return (text.to_string(), end);
    };
    let block_start = lines[first].start;
    let block_end = lines[last].end;

    let mut block = String::new();
    for offset in 0..(last - first + 1) {
        // Same rule as `reverse`, scoped to the block: bodies move, endings
        // stay in place so the block's length and final break are unchanged.
        block.push_str(lines[last - offset].body);
        block.push_str(lines[first + offset].ending);
    }

    let start_byte = byte_offset(text, block_start);
    let end_byte = byte_offset(text, block_end);
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..start_byte]);
    out.push_str(&block);
    out.push_str(&text[end_byte..]);
    (out, block_end)
}

/// One-line description: `4 line(s), 2 duplicate(s)`.
///
/// A duplicate is an extra occurrence beyond the first, so two copies of one
/// line count as one duplicate. A trailing newline is a line ending, not an
/// extra empty line.
pub fn summary(reversed: &str) -> String {
    let lines = split_lines(reversed);
    let unique: HashSet<&str> = lines.iter().map(|line| line.body).collect();
    format!(
        "{} line(s), {} duplicate(s)",
        lines.len(),
        lines.len() - unique.len()
    )
}

/// Split `text` into lines, tracking character offsets and keeping endings.
fn split_lines(text: &str) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut start_char = 0;
    let mut start_byte = 0;
    let mut rest = text;
    while let Some(at) = rest.find('\n') {
        let raw = &rest[..at];
        // CRLF is one break; its CR belongs to the ending so a body never ends
        // with a stray carriage return when the file uses Windows endings.
        let (body, ending) = match raw.strip_suffix('\r') {
            Some(body) => (body, "\r\n"),
            None => (raw, "\n"),
        };
        let next_char = start_char + raw.chars().count() + 1;
        lines.push(Line {
            body,
            ending,
            start: start_char,
            end: next_char,
        });
        start_byte += at + 1;
        start_char = next_char;
        rest = &text[start_byte..];
    }
    if !rest.is_empty() {
        // No final break: the last line ends with the text. A trailing break
        // was already consumed above, so it is not mistaken for an empty line.
        lines.push(Line {
            body: rest,
            ending: "",
            start: start_char,
            end: start_char + rest.chars().count(),
        });
    }
    lines
}

/// Whether the half-open range `start..end` intersects `line`.
fn touched(line: &Line<'_>, start: usize, end: usize) -> bool {
    // The range must be non-empty first: an empty range at a point inside a
    // line has no intersection even though both coordinate checks would pass.
    start < end && line.start < end && start < line.end
}

/// First and last line index touched by `start..end`, if any.
fn line_span(lines: &[Line<'_>], start: usize, end: usize) -> Option<(usize, usize)> {
    let first = lines.iter().position(|line| touched(line, start, end))?;
    let last = lines.iter().rposition(|line| touched(line, start, end))?;
    Some((first, last))
}

/// Clamp offsets to the text and order them, so stale editor ranges cannot panic.
fn clamp_range(text: &str, start: usize, end: usize) -> (usize, usize) {
    let len = text.chars().count();
    let start = start.min(len);
    let end = end.min(len);
    // A backwards selection is still a selection; keep its characters, not its
    // direction.
    if start <= end {
        (start, end)
    } else {
        (end, start)
    }
}

/// Byte offset of a character offset (or the text length at the end).
fn byte_offset(text: &str, char_offset: usize) -> usize {
    text.char_indices()
        .nth(char_offset)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverse_two_lines() {
        assert_eq!(reverse("first\nsecond"), "second\nfirst");
    }

    #[test]
    fn reverse_keeps_trailing_newline() {
        assert_eq!(reverse("first\nsecond\n"), "second\nfirst\n");
    }

    #[test]
    fn reverse_with_duplicates_keeps_both() {
        assert_eq!(reverse("a\nb\na\nc"), "c\na\nb\na");
    }

    #[test]
    fn empty_text() {
        assert_eq!(reverse(""), "");
        assert!(selected_lines("", 0, 0).is_empty());
        assert_eq!(reverse_selection("", 0, 0), (String::new(), 0));
        assert_eq!(summary(""), "0 line(s), 0 duplicate(s)");
    }

    #[test]
    fn selected_lines_middle() {
        let text = "one\ntwo\nthree\nfour";
        assert_eq!(selected_lines(text, 4, 9), vec!["two", "three"]);
    }

    #[test]
    fn selection_at_line_boundary() {
        let text = "one\ntwo\nthree";
        // [0, 4) ends exactly where line 1 starts: line 1 is not selected.
        assert_eq!(selected_lines(text, 0, 4), vec!["one"]);
    }

    #[test]
    fn reverse_selection_only_the_block() {
        let text = "a\nb\nc\nd";
        let (out, end) = reverse_selection(text, 2, 5);
        assert_eq!(out, "a\nc\nb\nd");
        assert_eq!(end, 6);
    }

    #[test]
    fn reverse_selection_one_line_unchanged() {
        let text = "a\nb\nc";
        let (out, end) = reverse_selection(text, 2, 3);
        assert_eq!(out, text);
        // The partial selection grew to the whole line, break included.
        assert_eq!(end, 4);
    }

    #[test]
    fn summary_counts_lines_and_duplicates() {
        assert_eq!(summary("b\na\nb\na\n"), "4 line(s), 2 duplicate(s)");
        assert_eq!(summary("only"), "1 line(s), 0 duplicate(s)");
    }

    #[test]
    fn single_line() {
        assert_eq!(reverse("only"), "only");
        assert_eq!(reverse("only\n"), "only\n");
        assert_eq!(selected_lines("only", 0, 4), vec!["only"]);
    }

    #[test]
    fn character_offsets() {
        // Every accented letter below is multi-byte in UTF-8 but one character.
        let text = "é\nü\nø";
        assert_eq!(selected_lines(text, 2, 3), vec!["ü"]);
        let (out, end) = reverse_selection(text, 2, 3);
        assert_eq!(out, text);
        assert_eq!(end, 4);
    }
}
