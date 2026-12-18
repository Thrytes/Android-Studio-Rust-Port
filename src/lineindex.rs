//! Offset <-> line/column conversion for editor navigation.
//!
//! Navigation (go to line, "Ln, Col" readouts, bookmarks) needs to translate
//! between a character offset into a document and a 1-based line/column pair.
//! Rescanning the text on every query is wasteful while typing, so this index
//! records where each line starts once and answers queries by binary search.
//!
//! Offsets count Rust `char`s, not bytes, so a column always matches what the
//! user sees. Lines and columns are 1-based, like an editor status bar.
//!
//! Line-count choice: an empty document has one (empty) line, and a trailing
//! newline terminates the last line rather than opening a new empty one, so
//! `"a\n"` has one line. In CRLF text the `\r` belongs to its line; only `\n`
//! starts a new one.

/// Precomputed line starts for fast offset <-> line/column lookups.
pub struct LineIndex {
    /// Char offset where each line begins; `starts[0]` is always 0.
    starts: Vec<usize>,
    /// Total chars in the indexed text, used to clamp offsets past the end.
    len: usize,
    /// Whether the text ended with `\n`, so the last line has a terminator.
    trailing_newline: bool,
}

impl LineIndex {
    /// Index `text` once; queries afterwards are cheap binary searches.
    pub fn new(text: &str) -> Self {
        let mut starts = vec![0];
        let mut len = 0;
        for (index, ch) in text.chars().enumerate() {
            len = index + 1;
            if ch == '\n' {
                starts.push(index + 1);
            }
        }
        // A trailing newline closes the last line instead of opening an empty
        // one, so drop the start it just added. The `len > 0` guard keeps the
        // empty text at one line (`starts` is `[0]` there, matching `len`).
        let trailing_newline = len > 0 && starts.last() == Some(&len);
        if trailing_newline {
            starts.pop();
        }
        Self {
            starts,
            len,
            trailing_newline,
        }
    }

    /// Number of lines; a trailing newline does not add an empty final line.
    pub fn line_count(&self) -> usize {
        self.starts.len()
    }

    /// Char offset where `line` (1-based) begins, or `None` when out of range.
    pub fn line_start(&self, line: usize) -> Option<usize> {
        if line == 0 || line > self.starts.len() {
            return None;
        }
        Some(self.starts[line - 1])
    }

    /// 1-based `(line, column)` for `offset`, clamped into the text.
    pub fn line_of(&self, offset: usize) -> (usize, usize) {
        let offset = offset.min(self.len);
        // First line whose start is after `offset`; the one before holds it.
        let line = self.starts.partition_point(|&start| start <= offset);
        let index = line - 1;
        // Offsets past the last line's content (e.g. after a trailing newline)
        // report the end column instead of running past it.
        let column = offset.min(self.line_end(index)) - self.starts[index] + 1;
        (line, column)
    }

    /// Char offset for 1-based `line`/`column`, or `None` when the line does
    /// not exist. A column past the line end clamps to the line end.
    pub fn offset(&self, line: usize, column: usize) -> Option<usize> {
        if line == 0 || line > self.starts.len() {
            return None;
        }
        let index = line - 1;
        let start = self.starts[index];
        // Columns are 1-based; saturating keeps column 0 at the line start
        // instead of underflowing, and the min clamps overlong columns.
        Some(
            start
                .saturating_add(column.saturating_sub(1))
                .min(self.line_end(index)),
        )
    }

    /// Char offset of the last position on 0-based line `index`: the `\n` that
    /// terminates it, or one past the final char for the last line.
    fn line_end(&self, index: usize) -> usize {
        match self.starts.get(index + 1) {
            // `starts[index + 1] - 1` is the '\n' ending this line.
            Some(&next) => next - 1,
            // The last line ends at the text end, unless a trailing newline
            // terminates it one char earlier.
            None if self.trailing_newline => self.len - 1,
            None => self.len,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_line_text_stays_on_line_one() {
        let index = LineIndex::new("hello");
        assert_eq!(index.line_count(), 1);
        assert_eq!(index.line_start(1), Some(0));
        assert_eq!(index.line_start(2), None);
        assert_eq!(index.line_of(0), (1, 1));
        assert_eq!(index.line_of(4), (1, 5));
        assert_eq!(index.offset(1, 3), Some(2));
    }

    #[test]
    fn multi_line_offsets_map_to_the_right_line() {
        let index = LineIndex::new("one\ntwo\nthree");
        assert_eq!(index.line_count(), 3);
        assert_eq!(index.line_start(2), Some(4));
        assert_eq!(index.line_start(3), Some(8));
        assert_eq!(index.line_of(0), (1, 1));
        assert_eq!(index.line_of(4), (2, 1));
        assert_eq!(index.line_of(6), (2, 3));
        assert_eq!(index.offset(3, 2), Some(9));
    }

    #[test]
    fn trailing_newline_does_not_add_an_empty_line() {
        let index = LineIndex::new("alpha\nbeta\n");
        assert_eq!(index.line_count(), 2);
        assert_eq!(index.line_start(3), None);
        // Past the end resolves to the last line's end column.
        assert_eq!(index.line_of(usize::MAX), (2, 5));
        assert_eq!(index.offset(2, 99), Some(10));
    }

    #[test]
    fn empty_text_is_one_empty_line() {
        let index = LineIndex::new("");
        assert_eq!(index.line_count(), 1);
        assert_eq!(index.line_of(0), (1, 1));
        assert_eq!(index.offset(1, 1), Some(0));
        assert_eq!(index.offset(1, 9), Some(0));
    }

    #[test]
    fn crlf_carriage_return_belongs_to_its_line() {
        let index = LineIndex::new("ab\r\ncd");
        assert_eq!(index.line_count(), 2);
        assert_eq!(index.line_start(2), Some(4));
        // Both \r and \n are columns of line 1, not a line of their own.
        assert_eq!(index.line_of(2), (1, 3));
        assert_eq!(index.line_of(3), (1, 4));
        assert_eq!(index.line_of(4), (2, 1));
        assert_eq!(index.offset(1, 4), Some(3));
        assert_eq!(index.offset(1, 50), Some(3));
    }

    #[test]
    fn unicode_offsets_count_chars_not_bytes() {
        let index = LineIndex::new("héllo\n世界");
        // "héllo" is 5 chars even though 'é' takes two bytes.
        assert_eq!(index.line_start(2), Some(6));
        assert_eq!(index.line_of(6), (2, 1));
        assert_eq!(index.line_of(1), (1, 2));
        assert_eq!(index.offset(1, 2), Some(1));
        assert_eq!(index.offset(2, 2), Some(7));
    }

    #[test]
    fn offset_past_the_end_clamps_to_the_last_line_end() {
        let index = LineIndex::new("first\nsecond");
        assert_eq!(index.line_of(12), (2, 7));
        assert_eq!(index.line_of(usize::MAX), (2, 7));
    }

    #[test]
    fn invalid_lines_return_none() {
        let index = LineIndex::new("a\nb");
        assert_eq!(index.line_start(0), None);
        assert_eq!(index.line_start(3), None);
        assert_eq!(index.offset(0, 1), None);
        assert_eq!(index.offset(3, 1), None);
    }

    #[test]
    fn columns_past_the_line_end_clamp() {
        let index = LineIndex::new("ab\ncde");
        assert_eq!(index.offset(1, 2), Some(1));
        // Line 1 ends at the newline; the last line ends past its last char.
        assert_eq!(index.offset(1, 999), Some(2));
        assert_eq!(index.offset(2, 999), Some(6));
    }

    #[test]
    fn offsets_round_trip_through_line_and_column() {
        let text = "a\nbc\r\ndéf\n\nlast";
        let index = LineIndex::new(text);
        let char_count = text.chars().count();
        for offset in 0..char_count {
            let (line, column) = index.line_of(offset);
            assert_eq!(index.offset(line, column), Some(offset), "offset {offset}");
        }
        for line in 1..=index.line_count() {
            let start = index.line_start(line).unwrap();
            assert_eq!(index.line_of(start), (line, 1), "line {line}");
        }
    }

    /// POS: freeze the offset <-> line/column conversion on mixed scripts,
    /// a tab, CRLF line endings and a combining mark. Columns are chars, not
    /// bytes and not visible width: a tab and a combining acute each occupy
    /// one column here; visual alignment belongs to the renderer.
    #[test]
    fn mixed_script_crlf_tab_and_combining_mark_round_trip() {
        // Tamil (3-byte chars), an emoji outside the BMP, "e" + combining
        // acute, a tab, and CRLF terminators.
        let text = "fun f() {\r\n\tval t = \"தமிழ்\"\r\n\tval e = \"e\u{301}😀\"\r\n}\r\n";
        let index = LineIndex::new(text);
        let char_count = text.chars().count();
        // Offsets inside the text round-trip exactly. The one-past-the-end
        // offset is deliberately excluded: with a trailing newline it clamps
        // to the last line's terminator (see the module header), so it maps
        // back to `char_count - 1` by design.
        for offset in 0..char_count {
            let (line, column) = index.line_of(offset);
            assert_eq!(
                index.offset(line, column),
                Some(offset),
                "offset {offset} must round-trip through {line}:{column}"
            );
        }
        assert_eq!(index.line_of(char_count), (4, 3));
        assert_eq!(index.offset(4, 3), Some(char_count - 1));
        // Line starts are still char offsets: line 2 begins after the CRLF,
        // and the tab counts as one char.
        assert_eq!(index.line_start(2), Some(11));
        assert_eq!(index.line_of(11), (2, 1));
        // The combining mark and the emoji are separate char columns even
        // though they render narrower/wider than one cell.
        let line3: Vec<char> = text.lines().nth(2).unwrap().chars().collect();
        let mark = line3.iter().position(|&c| c == '\u{301}').unwrap();
        let line3_start = index.line_start(3).unwrap();
        assert_eq!(index.offset(3, mark + 1), Some(line3_start + mark));
        // A CR is a normal column of its line, never a line of its own.
        assert_eq!(index.line_of(10), (1, 11));
        assert_eq!(index.line_count(), 4);
    }
}
