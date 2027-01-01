//! Shared LSP-adjacent types: UTF-16 positions, ranges, diagnostics and symbols.

use serde::{Deserialize, Serialize};

/// A zero-based LSP position; `character` counts UTF-16 code units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Position {
    pub line: usize,
    pub character: usize,
}

/// A half-open range of LSP positions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub range: Range,
    /// LSP severity: 1 error, 2 warning, 3 info, 4 hint.
    pub severity: u64,
    pub message: String,
    pub source: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    /// LSP SymbolKind (5 class, 6 method, 10 enum, 11 interface, 12 function,
    /// 13 variable, 14 constant, 23 struct, ...).
    pub kind: u64,
    pub range: Range,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub insert_text: String,
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Keyword,
    String,
    Comment,
    Number,
    Symbol,
    Identifier,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub range: Range,
    pub kind: TokenKind,
}

pub const SEVERITY_ERROR: u64 = 1;
pub const SEVERITY_WARNING: u64 = 2;

/// Convert a byte offset into an LSP position (UTF-16 columns).
pub fn byte_to_position(text: &str, byte: usize) -> Position {
    let mut byte = byte.min(text.len());
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    let prefix = &text[..byte];
    let line = prefix.bytes().filter(|b| *b == b'\n').count();
    let line_start = prefix.rfind('\n').map(|i| i + 1).unwrap_or(0);
    Position {
        line,
        character: utf16_len(&prefix[line_start..]),
    }
}

/// Convert an LSP position into a byte offset. Characters past the line end
/// clamp to the end of the line; missing lines return `None`.
pub fn position_to_byte(text: &str, position: Position) -> Option<usize> {
    let mut line_start = 0usize;
    for (index, raw) in text.split_inclusive('\n').enumerate() {
        if index == position.line {
            let content = raw
                .strip_suffix('\n')
                .unwrap_or(raw)
                .strip_suffix('\r')
                .unwrap_or_else(|| raw.strip_suffix('\n').unwrap_or(raw));
            let mut units = 0usize;
            for (offset, ch) in content.char_indices() {
                if units >= position.character {
                    return Some(line_start + offset);
                }
                units += ch.len_utf16();
            }
            return Some(line_start + content.len());
        }
        line_start += raw.len();
    }
    if position.line == text.split_inclusive('\n').count() && line_start == text.len() {
        return Some(text.len());
    }
    None
}

/// Byte range -> LSP range.
pub fn byte_range_to_range(text: &str, start: usize, end: usize) -> Range {
    let start = start.min(text.len());
    let end = end.max(start).min(text.len());
    Range {
        start: byte_to_position(text, start),
        end: byte_to_position(text, end),
    }
}

pub fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// Apply one LSP content change to `text`. When `range` is absent the edit is
/// a full-document replacement. Returns `None` for an invalid range.
pub fn apply_change(text: &str, range: Option<Range>, replacement: &str) -> Option<String> {
    if text.len().max(replacement.len()) > 8 * 1024 * 1024 {
        return None;
    }
    let mut out = text.to_string();
    if let Some(range) = range {
        let start = position_to_byte(&out, range.start)?;
        let end = position_to_byte(&out, range.end)?;
        if start > end {
            return None;
        }
        out.replace_range(start..end, replacement);
    } else {
        out = replacement.to_string();
    }
    (out.len() <= 8 * 1024 * 1024).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_count_utf16_columns() {
        let text = "a🚀b\nsecond";
        let position = byte_to_position(text, "a🚀".len());
        assert_eq!(position, Position { line: 0, character: 3 });
        let byte = position_to_byte(text, Position { line: 1, character: 3 }).unwrap();
        assert_eq!(&text[byte..], "ond");
    }

    #[test]
    fn position_clamps_past_line_end() {
        let text = "abc\r\ndef";
        let byte = position_to_byte(text, Position { line: 0, character: 99 }).unwrap();
        assert_eq!(byte, 3);
        assert_eq!(position_to_byte(text, Position { line: 9, character: 0 }), None);
    }

    #[test]
    fn apply_change_supports_incremental_edits_and_unicode() {
        let text = "let name = \"héllo\";\n";
        let range = Range {
            start: Position { line: 0, character: 12 },
            end: Position { line: 0, character: 17 },
        };
        let out = apply_change(text, Some(range), "wörld").unwrap();
        assert_eq!(out, "let name = \"wörld\";\n");
        assert_eq!(apply_change("a", None, "b").unwrap(), "b");
    }
}
