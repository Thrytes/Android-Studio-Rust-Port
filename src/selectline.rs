//! Selecting the current logical line, even when it soft-wraps.
//!
//! The editor works in two coordinate systems at once: logical lines split
//! the buffer at `\n`, while display rows are what the viewport draws after a
//! long line wraps. "Select current line" takes the whole logical line, so a
//! caret on the second display row of a wrapped statement still selects the
//! statement once - the helpers here keep the two notions apart and let the
//! caller ask for either.
//!
//! Every offset is a character offset (Unicode scalar value), never a byte
//! offset, matching how the editor stores caret positions. CRLF text is
//! handled too: the `\r` belongs to the line break, not to the line content.

/// Wrap width used by [`summary`].
///
/// The summary is a compact status-bar string, so it wraps at a narrow width
/// where wrapping actually shows: a 40-character line reads as two rows.
const SUMMARY_WIDTH: usize = 20;

/// Start..end of the logical line containing `caret`, newline excluded.
///
/// `caret` is already clamped to the text. A caret at the end of the text
/// belongs to the last line - after a trailing newline that is the empty line
/// the caret sits on. The end is the position of the line break, with a `\r`
/// before it treated as part of a CRLF break rather than line content.
fn line_bounds(chars: &[char], caret: usize) -> (usize, usize) {
    // Offsets count characters, so the search runs on chars: byte positions
    // would not line up with what the editor stores.
    let start = chars[..caret]
        .iter()
        .rposition(|&c| c == '\n')
        .map_or(0, |i| i + 1);
    let mut end = chars[caret..]
        .iter()
        .position(|&c| c == '\n')
        .map_or(chars.len(), |i| caret + i);
    // In a CRLF file the CR is the first half of the break; keeping it would
    // make the "line" end in a stray control character.
    if end > start && end < chars.len() && chars[end - 1] == '\r' {
        end -= 1;
    }
    (start, end)
}

/// Start..end of the logical line containing `caret`, newline excluded.
///
/// `caret` is clamped to the text, and a caret at the end of the text belongs
/// to the last line.
pub fn logical_line(text: &str, caret: usize) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    line_bounds(&chars, caret.min(chars.len()))
}

/// Like [`logical_line`], plus the line break when there is one.
///
/// Taking the break with the line means deleting a selected line removes the
/// line instead of leaving an empty one behind. A CRLF break is taken whole.
pub fn select_line(text: &str, caret: usize) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    let (start, mut end) = line_bounds(&chars, caret.min(chars.len()));
    if end < chars.len() && chars[end] == '\r' && end + 1 < chars.len() && chars[end + 1] == '\n' {
        end += 2;
    } else if end < chars.len() && chars[end] == '\n' {
        end += 1;
    }
    (start, end)
}

/// Rows a line of `len` characters occupies at `width` columns.
fn rows_for(len: usize, width: usize) -> usize {
    // A zero width cannot wrap, and an empty line still needs a row for the
    // caret; both are one row.
    if width == 0 || len <= width {
        return 1;
    }
    // Ceiling division, written without `len + width` so a huge line cannot
    // overflow.
    len.saturating_sub(1) / width + 1
}

/// Number of display rows `line` occupies at a wrap width of `width`.
///
/// Wrapping is by character, the way the editor counts columns. A width of 0
/// means no wrapping, and any line is at least one row tall.
pub fn wrapped_rows(line: &str, width: usize) -> usize {
    rows_for(line.chars().count(), width)
}

/// `(index, rows, char length)` for every logical line in `text`.
///
/// Lines are 0-based and ordered as in the buffer, so the vector can be
/// indexed by line number. A trailing newline ends the text with an empty
/// line - the one the caret sits on at the end of the buffer - and it is
/// reported too. `width` is the wrap width, as in [`wrapped_rows`].
pub fn display_rows(text: &str, width: usize) -> Vec<(usize, usize, usize)> {
    text.split('\n')
        .enumerate()
        .map(|(index, raw)| {
            // CRLF: the CR belongs to the break, not to the visible line.
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            let len = line.chars().count();
            (index, rows_for(len, width), len)
        })
        .collect()
}

/// Status-bar summary of the caret's line: `line 2, 40 char(s), 2 display row(s)`.
///
/// The line number is 1-based like the gutter. Character count and display
/// rows describe the whole logical line, not just the display row the caret
/// happens to be on - a wrapped line is still one line.
pub fn summary(text: &str, caret: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let (start, end) = line_bounds(&chars, caret.min(chars.len()));
    let index = chars[..start].iter().filter(|&&c| c == '\n').count() + 1;
    let len = end - start;
    format!(
        "line {index}, {len} char(s), {} display row(s)",
        rows_for(len, SUMMARY_WIDTH)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_line_middle() {
        let text = "first\nsecond\nthird";
        // Caret inside "second": the range covers that whole line only.
        assert_eq!(logical_line(text, 8), (6, 12));
        // A caret on the newline is still at the end of the line it ends.
        assert_eq!(logical_line(text, 5), (0, 5));
    }

    #[test]
    fn logical_line_at_start() {
        let text = "alpha\nbeta";
        assert_eq!(logical_line(text, 0), (0, 5));
    }

    #[test]
    fn caret_at_end_of_text() {
        let text = "one\ntwo";
        // Offset == char count: the caret sits at the end of the last line.
        assert_eq!(logical_line(text, 7), (4, 7));
        // Past the end clamps to the same place.
        assert_eq!(logical_line(text, 99), (4, 7));
        // A trailing newline opens an empty last line for the end caret.
        assert_eq!(logical_line("one\n", 4), (4, 4));
        assert_eq!(logical_line("", 0), (0, 0));
    }

    #[test]
    fn last_line_without_newline() {
        let text = "a\nbb";
        assert_eq!(logical_line(text, 2), (2, 4));
        assert_eq!(logical_line(text, 4), (2, 4));
    }

    #[test]
    fn select_line_includes_newline() {
        let text = "abc\ndef";
        // The range grows over the `\n` so the whole line is selected.
        assert_eq!(select_line(text, 1), (0, 4));
        // A caret on the newline still selects the line it ends.
        assert_eq!(select_line(text, 3), (0, 4));
    }

    #[test]
    fn select_line_last_line_without_newline() {
        let text = "abc\ndef";
        assert_eq!(select_line(text, 5), (4, 7));
        // Nothing to include at the end of the buffer.
        assert_eq!(select_line("abc\n", 4), (4, 4));
        assert_eq!(select_line("", 0), (0, 0));
    }

    #[test]
    fn wrapped_rows_short_and_long() {
        // Short lines and the empty line still occupy the caret's row.
        assert_eq!(wrapped_rows("hello", 10), 1);
        assert_eq!(wrapped_rows("", 10), 1);
        // Exactly the width fits on one row; one more character wraps.
        assert_eq!(wrapped_rows("0123456789", 10), 1);
        assert_eq!(wrapped_rows("0123456789x", 10), 2);
        assert_eq!(wrapped_rows(&"x".repeat(21), 10), 3);
    }

    #[test]
    fn wrapped_rows_width_zero() {
        // A zero-width viewport cannot wrap: everything stays on one row.
        assert_eq!(wrapped_rows("abcdef", 0), 1);
        assert_eq!(wrapped_rows("", 0), 1);
    }

    #[test]
    fn display_rows_per_line() {
        // "a much longer line" is 18 chars: 8 + 8 + 2 -> three rows at width 8.
        assert_eq!(
            display_rows("short\na much longer line", 8),
            vec![(0, 1, 5), (1, 3, 18)]
        );
        // The empty line after a trailing newline is reported too.
        assert_eq!(display_rows("ab\n", 4), vec![(0, 1, 2), (1, 1, 0)]);
        assert_eq!(display_rows("", 4), vec![(0, 1, 0)]);
    }

    #[test]
    fn summary_of_caret_line() {
        let text = "one\ntwo\nthree";
        assert_eq!(summary(text, 5), "line 2, 3 char(s), 1 display row(s)");
        // The catalog example: a 40-character line is two rows at the
        // summary width.
        let long = format!("x\n{}", "y".repeat(40));
        assert_eq!(summary(&long, 2), "line 2, 40 char(s), 2 display row(s)");
        // Line numbers are 1-based, like the gutter.
        assert_eq!(summary("only", 0), "line 1, 4 char(s), 1 display row(s)");
    }

    #[test]
    fn offsets_count_characters_not_bytes() {
        // 'é' is two bytes but one character, so the newline is at offset 1.
        let text = "é\n日本";
        assert_eq!(logical_line(text, 0), (0, 1));
        assert_eq!(logical_line(text, 2), (2, 4));
        assert_eq!(select_line(text, 0), (0, 2));
        assert_eq!(logical_line(text, text.chars().count()), (2, 4));
    }

    #[test]
    fn crlf_break_is_not_line_content() {
        let text = "ab\r\ncd";
        // The `\r` belongs to the break: the logical line is just "ab".
        assert_eq!(logical_line(text, 1), (0, 2));
        // Selecting the line takes the whole CRLF with it.
        assert_eq!(select_line(text, 1), (0, 4));
        assert_eq!(display_rows(text, 10), vec![(0, 1, 2), (1, 1, 2)]);
        assert_eq!(summary(text, 1), "line 1, 2 char(s), 1 display row(s)");
    }
}
