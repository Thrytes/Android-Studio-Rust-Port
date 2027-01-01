//! Configurable lexical scanner shared by every language profile.
//!
//! The scanner masks comments and strings while preserving byte offsets and
//! newlines, so regex symbol rules and delimiter checks never match inside
//! comments or strings. It reports unterminated comments/strings and unbalanced
//! delimiters as bounded, lexical diagnostics.

use crate::types::{
    byte_range_to_range, Diagnostic, Range, Token, TokenKind, SEVERITY_ERROR, SEVERITY_WARNING,
};

#[derive(Clone, Copy)]
pub struct LexConfig {
    pub line_comment: &'static str,
    pub block_comment: Option<(&'static str, &'static str)>,
    pub strings: &'static [&'static str],
    pub keywords: &'static [&'static str],
    pub case_insensitive: bool,
    pub extra_ident: &'static [char],
    pub check_balanced: bool,
}

pub struct LexOutput {
    pub masked: String,
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn is_ident_char(ch: char, extra: &[char]) -> bool {
    ch.is_alphanumeric() || ch == '_' || extra.contains(&ch)
}

pub fn scan(text: &str, cfg: &LexConfig) -> LexOutput {
    let bytes = text.as_bytes();
    let mut masked = bytes.to_vec();
    let mut tokens = Vec::new();
    let mut diagnostics = Vec::new();
    let mut brackets: Vec<(char, usize)> = Vec::new();
    let mut i = 0usize;

    let mask = |masked: &mut Vec<u8>, start: usize, end: usize| {
        for b in &mut masked[start..end] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
    };
    let push_diag = |diagnostics: &mut Vec<Diagnostic>, severity: u64, start: usize, end: usize, msg: &str| {
        diagnostics.push(Diagnostic {
            range: byte_range_to_range(text, start, end.min(text.len())),
            severity,
            message: msg.to_string(),
            source: None,
        });
    };

    while i < bytes.len() {
        let rest = &text[i..];

        if let Some((open, close)) = cfg.block_comment {
            if !open.is_empty() && rest.starts_with(open) {
                let start = i;
                i += open.len();
                let mut depth = 1usize;
                while i < bytes.len() {
                    if text[i..].starts_with(close) {
                        depth -= 1;
                        i += close.len();
                        if depth == 0 {
                            break;
                        }
                        continue;
                    }
                    if text[i..].starts_with(open) {
                        depth += 1;
                        i += open.len();
                        continue;
                    }
                    let ch = text[i..].chars().next().unwrap();
                    i += ch.len_utf8();
                }
                if depth > 0 {
                    push_diag(&mut diagnostics, SEVERITY_ERROR, start, bytes.len(), "Unterminated block comment");
                }
                mask(&mut masked, start, i);
                tokens.push(Token {
                    range: byte_range_to_range(text, start, i),
                    kind: TokenKind::Comment,
                });
                continue;
            }
        }

        if !cfg.line_comment.is_empty() && rest.starts_with(cfg.line_comment) {
            let start = i;
            i += cfg.line_comment.len();
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            mask(&mut masked, start, i);
            tokens.push(Token {
                range: byte_range_to_range(text, start, i),
                kind: TokenKind::Comment,
            });
            continue;
        }

        if let Some(delim) = cfg.strings.iter().find(|d| !d.is_empty() && rest.starts_with(**d)) {
            let start = i;
            i += delim.len();
            let mut closed = false;
            while i < bytes.len() {
                if text[i..].starts_with(delim) {
                    i += delim.len();
                    closed = true;
                    break;
                }
                let ch = text[i..].chars().next().unwrap();
                if ch == '\\' {
                    i += 1;
                    if i < bytes.len() {
                        let next = text[i..].chars().next().unwrap();
                        i += next.len_utf8();
                    }
                    continue;
                }
                i += ch.len_utf8();
            }
            if !closed {
                push_diag(&mut diagnostics, SEVERITY_ERROR, start, bytes.len(), "Unterminated string");
            }
            mask(&mut masked, start, i);
            tokens.push(Token {
                range: byte_range_to_range(text, start, i),
                kind: TokenKind::String,
            });
            continue;
        }

        let ch = text[i..].chars().next().unwrap();
        if ch.is_whitespace() {
            i += ch.len_utf8();
            continue;
        }

        if ch.is_ascii_digit() {
            let start = i;
            i += ch.len_utf8();
            while i < bytes.len() {
                let c = text[i..].chars().next().unwrap();
                if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            tokens.push(Token {
                range: byte_range_to_range(text, start, i),
                kind: TokenKind::Number,
            });
            continue;
        }

        if ch.is_alphabetic() || ch == '_' || cfg.extra_ident.contains(&ch) {
            let start = i;
            i += ch.len_utf8();
            while i < bytes.len() {
                let c = text[i..].chars().next().unwrap();
                if is_ident_char(c, cfg.extra_ident) {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            let word = &text[start..i];
            let keyword = if cfg.case_insensitive {
                cfg.keywords.iter().any(|k| k.eq_ignore_ascii_case(word))
            } else {
                cfg.keywords.contains(&word)
            };
            tokens.push(Token {
                range: byte_range_to_range(text, start, i),
                kind: if keyword {
                    TokenKind::Keyword
                } else {
                    TokenKind::Identifier
                },
            });
            continue;
        }

        // Delimiters and punctuation (only outside comments and strings).
        match ch {
            '(' | '[' | '{' => {
                if cfg.check_balanced {
                    brackets.push((ch, i));
                }
            }
            ')' | ']' | '}' => {
                if cfg.check_balanced {
                    let expected = match ch {
                        ')' => '(',
                        ']' => '[',
                        _ => '{',
                    };
                    match brackets.pop() {
                        Some((open, _)) if open == expected => {}
                        _ => push_diag(
                            &mut diagnostics,
                            SEVERITY_ERROR,
                            i,
                            i + ch.len_utf8(),
                            &format!("Unexpected '{ch}'"),
                        ),
                    }
                }
            }
            _ => {}
        }
        tokens.push(Token {
            range: byte_range_to_range(text, i, i + ch.len_utf8()),
            kind: TokenKind::Symbol,
        });
        i += ch.len_utf8();
    }

    for (open, at) in brackets.into_iter().rev() {
        let close = match open {
            '(' => ')',
            '[' => ']',
            _ => '}',
        };
        push_diag(
            &mut diagnostics,
            SEVERITY_WARNING,
            at,
            at + open.len_utf8(),
            &format!("Expected '{close}'"),
        );
    }

    diagnostics.sort_by_key(|d| (d.range.start.line, d.range.start.character));

    LexOutput {
        masked: String::from_utf8(masked).unwrap_or_else(|_| text.to_string()),
        tokens,
        diagnostics,
    }
}

/// Word span around `byte` in masked text.
pub fn word_span(masked: &str, byte: usize, extra: &[char]) -> Option<Range> {
    let mut byte = byte.min(masked.len());
    while byte > 0 && !masked.is_char_boundary(byte) {
        byte -= 1;
    }
    let is_word = |ch: char| is_ident_char(ch, extra);
    let before = masked[..byte].chars().next_back();
    let after = masked[byte..].chars().next();
    let inside = before.is_some_and(is_word) || after.is_some_and(is_word);
    if !inside {
        return None;
    }
    let mut start = byte;
    while let Some(ch) = masked[..start].chars().next_back() {
        if is_word(ch) {
            start -= ch.len_utf8();
        } else {
            break;
        }
    }
    let mut end = byte;
    while let Some(ch) = masked[end..].chars().next() {
        if is_word(ch) {
            end += ch.len_utf8();
        } else {
            break;
        }
    }
    if start == end {
        None
    } else {
        Some(byte_range_to_range(masked, start, end))
    }
}
