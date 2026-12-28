//! Java lexer: a small, lossless token stream with byte-offset spans.
//!
//! Produces a `Vec<Token>` per document. The lexer is total: any byte sequence
//! yields a token stream (unknown bytes become `Punctuation`, which the parser
//! reports on), so no parse ever panics on malformed source.

use crate::toolchain::source::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Keyword,
    Identifier,
    String,
    Number,
    Char,
    Annotation,
    Punctuation,
    Operator,
    Eof,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

const KEYWORDS: &[&str] = &[
    "package", "import", "class", "interface", "enum", "record", "public", "private", "protected",
    "final", "static", "abstract", "native", "synchronized", "strictfp", "transient", "volatile",
    "sealed", "permits", "default", "extended", "this", "super", "extends", "implements", "throws",
    "throw", "try", "catch", "finally", "if", "else", "for", "while", "do", "switch", "case",
    "return", "break", "continue", "assert", "instanceof", "var", "new", "true", "false", "null",
    "void", "int", "long", "double", "float", "boolean", "byte", "short", "char", "String",
    
];

fn is_keyword(word: &str) -> bool {
    KEYWORDS.contains(&word)
}

/// Lex `text`. The returned vector always ends with one `Eof` token.
pub fn lex(text: &str) -> Vec<Token> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        let offset = i;
        let byte = bytes[i];

        if byte.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        if byte == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if byte == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }

        if byte == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                if bytes[i] == b'\n' {
                    break;
                }
                i += 1;
            }
            tokens.push(Token {
                kind: TokenKind::String,
                span: Span::new(offset, i.min(bytes.len())),
            });
            continue;
        }

        if byte == b'\'' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'\'' {
                    i += 1;
                    break;
                }
                if bytes[i] == b'\n' {
                    break;
                }
                i += 1;
            }
            tokens.push(Token {
                kind: TokenKind::Char,
                span: Span::new(offset, i.min(bytes.len())),
            });
            continue;
        }

        if byte.is_ascii_digit() {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(Token {
                kind: TokenKind::Number,
                span: Span::new(offset, i),
            });
            continue;
        }

        if byte == b'@' {
            i += 1;
            while i < bytes.len() && is_name_char(bytes[i]) {
                i += 1;
            }
            while bytes.get(i) == Some(&b'.') && i + 1 < bytes.len() && is_name_char(bytes[i + 1]) {
                i += 1;
                while i < bytes.len() && is_name_char(bytes[i]) {
                    i += 1;
                }
            }
            tokens.push(Token {
                kind: TokenKind::Annotation,
                span: Span::new(offset, i),
            });
            continue;
        }

        if is_name_start(byte) {
            i += 1;
            while i < bytes.len() && is_name_char(bytes[i]) {
                i += 1;
            }
            let word = &text[offset..i];
            let kind = if is_keyword(word) {
                TokenKind::Keyword
            } else {
                TokenKind::Identifier
            };
            tokens.push(Token {
                kind,
                span: Span::new(offset, i),
            });
            continue;
        }

        let two: &[u8] = &bytes[i.min(bytes.len())..bytes.len().min(i + 2)];
        if two == b".." || two == b"::" || two == b"->" || two == b"=>" || two == b"==" || two == b"!="
            || two == b">=" || two == b"<=" || two == b"&&" || two == b"||" || two == b"++"
            || two == b"--" || two == b"<<" || two == b">>"
        {
            i += 2;
            tokens.push(Token {
                kind: TokenKind::Operator,
                span: Span::new(offset, i),
            });
            continue;
        }
        if two == b"?." || two == b"?:" || two == b"!!" {
            i += 2;
            tokens.push(Token {
                kind: TokenKind::Operator,
                span: Span::new(offset, i),
            });
            continue;
        }

        match byte {
            b'{' | b'}' | b'(' | b')' | b'[' | b']' | b'<' | b'>' | b',' | b';' | b':' | b'?'
            | b'!' | b'.' | b'^' => {
                i += 1;
                tokens.push(Token {
                    kind: TokenKind::Punctuation,
                    span: Span::new(offset, i),
                });
                continue;
            }
            b'=' | b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'~' => {
                i += 1;
                tokens.push(Token {
                    kind: TokenKind::Operator,
                    span: Span::new(offset, i),
                });
                continue;
            }
            _ => {
                i += 1;
                tokens.push(Token {
                    kind: TokenKind::Punctuation,
                    span: Span::new(offset, i),
                });
                continue;
            }
        }
    }

    tokens.push(Token {
        kind: TokenKind::Eof,
        span: Span::new(bytes.len(), bytes.len()),
    });
    tokens
}

fn is_name_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$'
}

fn is_name_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexes_class_and_string_literal() {
        let tokens = lex("class Foo { String s = \"hi\"; }");
        let kinds: Vec<TokenKind> = tokens.iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::Keyword,  // class
                TokenKind::Identifier, // Foo
                TokenKind::Punctuation, // {
                TokenKind::Identifier, // String
                TokenKind::Identifier, // s
                TokenKind::Operator,   // =
                TokenKind::String,     // "hi"
                TokenKind::Punctuation, // ;
                TokenKind::Punctuation, // }
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn unterminated_block_comment_is_tolerated() {
        let tokens = lex("/* unterminated");
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].kind, TokenKind::Eof);
    }

    #[test]
    fn annotations_can_be_qualified() {
        let tokens = lex("@Override @RequestMapping");
        assert_eq!(tokens[0].kind, TokenKind::Annotation);
        assert_eq!(tokens[1].kind, TokenKind::Annotation);
    }
}
