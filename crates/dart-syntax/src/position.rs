//! UTF-8 byte offset <-> LSP UTF-16 `(line, character)` position conversions.
//!
//! All syntax spans inside `dart` store UTF-8 byte offsets `[start, end)`.
//! LSP requires 0-based lines and 0-based columns counted in UTF-16 code units.
//! [`LineIndex`] precomputes line start offsets once so lookups are `O(log n)`.

/// A 0-based LSP position whose `character` counts UTF-16 code units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

impl Position {
    pub const fn new(line: u32, character: u32) -> Self {
        Self { line, character }
    }
}

/// Precomputed byte-offset index of line starts in a UTF-8 source document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineIndex {
    line_starts: Vec<usize>,
    len: usize,
}

impl LineIndex {
    /// Build a line index for `text`. Handles LF (`\n`), CRLF (`\r\n`), and CR (`\r`).
    pub fn new(text: &str) -> Self {
        let mut line_starts = vec![0];
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\n' => {
                    line_starts.push(i + 1);
                    i += 1;
                }
                b'\r' => {
                    if bytes.get(i + 1) == Some(&b'\n') {
                        line_starts.push(i + 2);
                        i += 2;
                    } else {
                        line_starts.push(i + 1);
                        i += 1;
                    }
                }
                _ => i += 1,
            }
        }
        Self {
            line_starts,
            len: text.len(),
        }
    }

    /// Number of lines in the document (always at least 1).
    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// Convert a UTF-8 byte offset (clamped to document bounds and char
    /// boundaries) into a 0-based UTF-16 LSP [`Position`].
    pub fn offset_to_position(&self, text: &str, offset: usize) -> Position {
        let mut clamped = clamp_char_boundary(text, offset.min(self.len));
        let line = match self.line_starts.binary_search(&clamped) {
            Ok(idx) => idx,
            Err(idx) => idx.saturating_sub(1),
        };
        let line_start = self.line_starts[line];
        // Avoid placing a position strictly between '\r' and '\n' in CRLF.
        if clamped > line_start
            && text.as_bytes().get(clamped - 1) == Some(&b'\r')
            && text.as_bytes().get(clamped) == Some(&b'\n')
        {
            clamped -= 1;
        }
        let col_utf16: usize = text[line_start..clamped].chars().map(char::len_utf16).sum();
        Position::new(line as u32, col_utf16 as u32)
    }

    /// Convert a 0-based UTF-16 LSP [`Position`] into a UTF-8 byte offset.
    /// Out-of-range lines clamp to end-of-document; out-of-range columns clamp
    /// to end-of-line (before the line terminator).
    pub fn position_to_offset(&self, text: &str, pos: Position) -> usize {
        let line = pos.line as usize;
        if line >= self.line_starts.len() {
            return self.len;
        }
        let line_start = self.line_starts[line];
        let raw_line_end = self.line_starts.get(line + 1).copied().unwrap_or(self.len);
        let mut line_end = raw_line_end;
        let bytes = text.as_bytes();
        if line_end > line_start && bytes[line_end - 1] == b'\n' {
            line_end -= 1;
        }
        if line_end > line_start && bytes[line_end - 1] == b'\r' {
            line_end -= 1;
        }
        let mut utf16 = 0u32;
        for (rel, ch) in text[line_start..line_end].char_indices() {
            if utf16 >= pos.character {
                return line_start + rel;
            }
            let next = utf16 + ch.len_utf16() as u32;
            if next > pos.character {
                // Position falls inside a surrogate pair; clamp to start of char.
                return line_start + rel;
            }
            utf16 = next;
        }
        line_end
    }

    /// Return the byte offset of the start of `line` (0-based), or document end.
    pub fn line_start(&self, line: usize) -> usize {
        self.line_starts.get(line).copied().unwrap_or(self.len)
    }
}

/// Clamp `offset` backward to the nearest UTF-8 character boundary.
pub fn clamp_char_boundary(text: &str, offset: usize) -> usize {
    let mut i = offset.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_and_crlf_roundtrip() {
        let text = "void main() {\r\n  print('hi');\r\n}\r\n";
        let idx = LineIndex::new(text);
        assert_eq!(idx.line_count(), 4);
        assert_eq!(idx.position_to_offset(text, Position::new(1, 2)), 17);
        assert_eq!(idx.offset_to_position(text, 17), Position::new(1, 2));
        // Column past line end clamps before \r\n.
        assert_eq!(idx.position_to_offset(text, Position::new(0, 99)), 13);
    }

    #[test]
    fn utf16_surrogate_pairs_and_multibyte_utf8() {
        let text = "final s = '😀é';";
        let idx = LineIndex::new(text);
        let emoji_start = text.find('😀').unwrap();
        let emoji_end = emoji_start + '😀'.len_utf8();
        let pos_start = idx.offset_to_position(text, emoji_start);
        let pos_end = idx.offset_to_position(text, emoji_end);
        assert_eq!(pos_start, Position::new(0, 11));
        // Emoji is 2 UTF-16 code units.
        assert_eq!(pos_end, Position::new(0, 13));
        assert_eq!(idx.position_to_offset(text, pos_start), emoji_start);
        assert_eq!(idx.position_to_offset(text, pos_end), emoji_end);
        // Mid-surrogate clamps cleanly.
        assert_eq!(
            idx.position_to_offset(text, Position::new(0, 12)),
            emoji_start
        );
        // After 'é' (2 UTF-8 bytes, 1 UTF-16 unit).
        let e_end = emoji_end + 'é'.len_utf8();
        assert_eq!(idx.offset_to_position(text, e_end), Position::new(0, 14));
        assert_eq!(idx.position_to_offset(text, Position::new(0, 14)), e_end);
    }

    #[test]
    fn empty_and_out_of_range() {
        let idx = LineIndex::new("");
        assert_eq!(idx.line_count(), 1);
        assert_eq!(idx.offset_to_position("", 0), Position::new(0, 0));
        assert_eq!(idx.position_to_offset("", Position::new(5, 5)), 0);
    }

    #[test]
    fn crlf_midpoint_roundtrips_before_terminator() {
        let text = "a\r\nb";
        let idx = LineIndex::new(text);
        let p = idx.offset_to_position(text, 2);
        assert_eq!(p, Position::new(0, 1));
        assert_eq!(idx.position_to_offset(text, p), 1);
    }
}
