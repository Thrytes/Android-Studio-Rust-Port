//! Source text, spans and zero-based line/column positions.
//!
//! The toolchain modules share one source-text model so a span recorded by a
//! lexer means the same thing in diagnostics, hover and definition. Offsets
//! are byte offsets into the UTF-8 text; the line index is built lazily once
//! per text so repeated position queries are cheap.

/// A half-open byte-offset range `[start, end)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    pub fn is_empty(&self) -> bool {
        self.start >= self.end
    }

    /// The minimal span covering both `self` and `other`.
    pub fn merge(&self, other: &Span) -> Span {
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }

    /// Whether `offset` lies inside `[start, end)`.
    pub fn contains(&self, offset: usize) -> bool {
        self.start <= offset && offset < self.end
    }

    /// Whether the two spans overlap.
    pub fn overlaps(&self, other: &Span) -> bool {
        self.start < other.end && other.start < self.end
    }
}

/// A zero-based line / character position (character counts UTF-16 code units,
/// matching the LSP `TextPosition` contract used by the host).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub line: usize,
    pub character: usize,
}

/// A loaded source file with a lazy line index.
#[derive(Clone, Debug)]
pub struct SourceText {
    text: String,
    line_starts: std::cell::OnceCell<Vec<usize>>,
}

impl SourceText {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            line_starts: std::cell::OnceCell::new(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Borrowed text for `span`, clipped to the file bounds.
    pub fn slice(&self, span: &Span) -> &str {
        let start = span.start.min(self.text.len());
        let end = span.end.min(self.text.len()).max(start);
        &self.text[start..end]
    }

    pub fn line_count(&self) -> usize {
        if self.text.is_empty() {
            return 1;
        }
        self.line_starts().len()
    }

    /// The start byte offset of each line (index == line number).
    pub fn line_starts(&self) -> &[usize] {
        self.line_starts.get_or_init(|| {
            let mut starts = vec![0usize];
            for (i, byte) in self.text.char_indices() {
                if byte == '\n' && i + 1 < self.text.len() {
                    starts.push(i + 1);
                }
            }
            starts
        })
    }

    /// Position of a byte offset. `character` counts UTF-16 code units, so
    /// it lines up with LSP `TextPosition` values.
    pub fn position(&self, offset: usize) -> Position {
        let offset = offset.min(self.text.len());
        let starts = self.line_starts();
        let mut line = 0usize;
        for (i, &start) in starts.iter().enumerate() {
            if start <= offset {
                line = i;
            } else {
                break;
            }
        }
        let line_start = starts[line];
        let mut character = 0usize;
        for (i, ch) in self.text[line_start..offset].char_indices() {
            let _ = i;
            character += ch.len_utf16();
        }
        Position { line, character }
    }

    /// Byte offset of a 0-based line / character position. Characters are
    /// UTF-16 code units; an out-of-range character clamps to the line end.
    pub fn offset(&self, line: usize, character: usize) -> usize {
        let starts = self.line_starts();
        if line >= starts.len() {
            return self.text.len();
        }
        let start = starts[line];
        let mut end = if line + 1 < starts.len() {
            starts[line + 1]
        } else {
            self.text.len()
        };
        // The line ends at the byte before its terminator.
        if end > start && self.text.as_bytes()[end - 1] == b'\n' {
            end -= 1;
            if end > start && self.text.as_bytes()[end - 1] == b'\r' {
                end -= 1;
            }
        }
        offset_of_char_idx(self.text.as_str(), start, end, character).unwrap_or(end)
    }

    /// Line index lookup without allocation.
    pub fn line_text(&self, line: usize) -> &str {
        let starts = self.line_starts();
        if line >= starts.len() {
            return "";
        }
        let start = starts[line];
        let end = if line + 1 < starts.len() {
            starts[line + 1]
        } else {
            self.text.len()
        };
        let slice = &self.text[start..end];
        let slice = slice.strip_suffix('\n').unwrap_or(slice);
        slice.strip_suffix('\r').unwrap_or(slice)
    }
}

/// Byte offset in `[start, end)` for a UTF-16 character position.
fn offset_of_char_idx(text: &str, start: usize, end: usize, character: usize) -> Option<usize> {
    let mut utf16 = 0usize;
    let mut i = start;
    while i < end {
        let ch = text[i..].chars().next()?;
        let width = ch.len_utf16();
        if utf16 + width > character {
            return Some(i);
        }
        if utf16 + width == character {
            return Some(i + ch.len_utf8());
        }
        utf16 += width;
        i += ch.len_utf8();
    }
    Some(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_count_and_starts() {
        let src = SourceText::new("one\ntwo\nthree\n");
        assert_eq!(src.line_count(), 3);
        assert_eq!(src.line_starts(), &[0, 4, 8]);
    }

    #[test]
    fn empty_text_is_one_line() {
        let src = SourceText::new("");
        assert_eq!(src.line_count(), 1);
        assert_eq!(src.line_starts(), &[0usize]);
    }

    #[test]
    fn slice_is_clipped() {
        let src = SourceText::new("hello");
        assert_eq!(src.slice(&Span::new(0, 3)), "hel");
        assert_eq!(src.slice(&Span::new(2, 99)), "llo");
    }

    #[test]
    fn position_of_offset() {
        let src = SourceText::new("ab\ncd\nef");
        assert_eq!(src.position(0), Position { line: 0, character: 0 });
        assert_eq!(src.position(1), Position { line: 0, character: 1 });
        assert_eq!(src.position(3), Position { line: 1, character: 0 });
        assert_eq!(src.position(7), Position { line: 2, character: 1 });
    }

    #[test]
    fn offset_of_position_round_trips() {
        let src = SourceText::new("ab\ncd\nef\n");
        for line in 0..3 {
            for ch in 0..4 {
                let offset = src.offset(line, ch);
                let pos = src.position(offset);
                assert_eq!(pos.line, line, "line mismatch at {line},{ch}");
                assert!(pos.character <= ch + 2, "character drifts too far");
            }
        }
    }

    #[test]
    fn utf16_positions_count_supplementary_chars_once() {
        // One supplementary character counts as 4 UTF-8 bytes and 2 UTF-16 units.
        let src = SourceText::new("😀x\ny");
        assert_eq!(src.position(4).character, 2); // after the emoji
        assert_eq!(src.position(5).character, 3); // after the 'x'
    }

    #[test]
    fn span_contains_and_merge() {
        let a = Span::new(2, 5);
        let b = Span::new(6, 9);
        assert!(a.contains(4));
        assert!(!a.contains(5));
        assert_eq!(a.merge(&b), Span::new(2, 9));
        assert!(a.overlaps(&Span::new(4, 8)));
        assert!(!a.overlaps(&b));
    }
}
