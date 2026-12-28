//! Shared LSP-adjacent types for the file-languages plugin.
//!
//! Positions are 0-based and columns count UTF-16 code units, matching the LSP
//! default and the host's `crate::lsp` client. Offsets used internally are
//! character indices (not byte offsets), mirroring `crate::lsp::position_at`
//! and `crate::lsp::offset_at` so edit ranges round-trip with the host.

/// A zero-based LSP position; `character` counts UTF-16 code units.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct Position {
    pub line: usize,
    pub character: usize,
}

/// A half-open range of LSP positions.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

/// A highlighted token returned by `LanguageOps::tokenize`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub range: Range,
    pub kind: TokenKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Keyword,
    String,
    Comment,
    Number,
    Symbol,
    Variable,
    Text,
}

/// One document symbol for `textDocument/documentSymbol`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    /// LSP SymbolKind (5 class, 6 method, 10 enum, 11 interface, 12 function,
    /// 13 variable, ...).
    pub kind: u64,
    pub range: Range,
    pub children: Vec<Symbol>,
}

/// One completion candidate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub insert_text: String,
    pub detail: Option<String>,
    /// Exact replacement range when known; callers replace the identifier
    /// prefix before the caret otherwise.
    pub range: Option<Range>,
}

/// One diagnostic published with `textDocument/publishDiagnostics`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub range: Range,
    /// LSP severity: 1 error, 2 warning, 3 info, 4 hint.
    pub severity: u64,
    pub message: String,
    pub source: Option<String>,
}

pub const SEVERITY_ERROR: u64 = 1;
pub const SEVERITY_WARNING: u64 = 2;
pub const SEVERITY_INFO: u64 = 3;
pub const SEVERITY_HINT: u64 = 4;

/// Comment styles understood by the shared scanner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CommentStyle {
    /// `//` line comments and `/* ... */` block comments (C-like).
    #[default]
    Slash,
    /// `#` line comments (Python, Ruby, YAML, TOML, HCL, INI, ...).
    Hash,
    /// `--` line comments (SQL, Lua).
    Dash,
}

/// Convert a character index into a UTF-16 LSP position.
pub fn char_offset_to_position(text: &str, char_offset: usize) -> Position {
    let prefix = &text[..char_to_byte_offset(text, char_offset)];
    Position {
        line: prefix.matches('\n').count(),
        character: utf16_len(prefix.rsplit('\n').next().unwrap()),
    }
}

pub fn checked_byte(text: &str, pos: Position) -> Option<usize> {
    let start = if pos.line == 0 {
        0
    } else {
        text.match_indices('\n').nth(pos.line - 1)?.0 + 1
    };
    let raw = text[start..].split('\n').next()?;
    let line = raw.strip_suffix('\r').unwrap_or(raw);

    let mut units = 0;
    for (byte, ch) in line.char_indices() {
        if units == pos.character {
            return Some(start + byte);
        }
        units += ch.len_utf16();
    }
    (units == pos.character).then_some(start + line.len())
}

/// Convert a UTF-16 LSP position back to a character index.
///
/// Characters past the end of a line clamp to the line end.
pub fn position_to_char_offset(text: &str, position: Position) -> usize {
    let mut offset = 0usize;
    for (index, raw) in text.split_inclusive('\n').enumerate() {
        if index == position.line {
            let mut units = 0usize;
            for ch in raw.chars() {
                if ch == '\n' {
                    break;
                }
                if units >= position.character {
                    return offset;
                }
                units += ch.len_utf16();
                offset += 1;
            }
            return offset;
        }
        offset += raw.chars().count();
    }
    offset.min(text.chars().count())
}

/// Convert source-ordered spans without rescanning the entire document for each one.
pub(crate) struct Positions<'a> {
    text: &'a str,
    byte: usize,
    pos: Position,
}
impl<'a> Positions<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            byte: 0,
            pos: Position::default(),
        }
    }
    fn at(&mut self, byte: usize) -> Position {
        if byte < self.byte {
            self.byte = 0;
            self.pos = Position::default();
        }
        for ch in self.text[self.byte..byte].chars() {
            if ch == '\n' {
                self.pos.line += 1;
                self.pos.character = 0
            } else {
                self.pos.character += ch.len_utf16()
            }
        }
        self.byte = byte;
        self.pos
    }
    pub fn range(&mut self, span: std::ops::Range<usize>) -> Range {
        Range {
            start: self.at(span.start),
            end: self.at(span.end),
        }
    }
}

pub fn byte_range_to_range(text: &str, span: std::ops::Range<usize>) -> Range {
    Positions::new(text).range(span)
}

/// Character index -> byte offset, for slicing the original text.
pub fn char_to_byte_offset(text: &str, char_offset: usize) -> usize {
    let char_offset = char_offset.min(text.chars().count());
    text.char_indices()
        .nth(char_offset)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
}

/// UTF-16 length of a substring.
pub fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_round_trips_through_character_index() {
        let text = "héllo\nwořld\n";
        let chars = text.chars().count();
        for index in 0..=chars {
            let position = char_offset_to_position(text, index);
            let back = position_to_char_offset(text, position);
            assert_eq!(back, index, "char index {index} round trip");
        }
    }

    #[test]
    fn positions_count_utf16_columns() {
        // emoji counts as two UTF-16 units.
        let text = "a🚀b";
        let position = char_offset_to_position(text, 2); // after the emoji
        assert_eq!(position.character, 3); // 'a'(1) + emoji(2)
    }

    #[test]
    fn clamps_past_end_of_line() {
        let text = "abc\ndef";
        let position = Position {
            line: 0,
            character: 100,
        };
        assert_eq!(position_to_char_offset(text, position), 3);
    }
}
