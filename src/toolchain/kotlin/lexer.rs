//! Kotlin lexer: a small, lossless token stream with byte-offset spans.
//!
//! Produces a `Vec<Token>` per document. The lexer is total: any byte sequence
//! yields a token stream (unknown bytes become `Punctuation`, which the parser
//! reports on), so no parse ever panics on malformed source.

use crate::native_toolchain::source::Span;

/// Token kinds. Anything unrecognized still gets a span so the parser can
/// report it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    /// A Kotlin keyword (package, class, fun, val, ...).
    Keyword,
    /// An identifier (class name, function name, ...).
    Identifier,
    /// A string literal (`"..."`). Excludes raw triple-quoted strings.
    String,
    /// A numeric or hex literal.
    Number,
    /// A character literal.
    Char,
    /// An annotation: `@` followed by an identifier or qualified name.
    Annotation,
    /// Punctuation: `{ } ( ) [ ] < > , ; : ? ! .` etc.
    Punctuation,
    /// Any other operator/connector, e.g. `=`, `->`, `..`, `::`, `?:`.
    Operator,
    /// Byte offset of the end of the file.
    Eof,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

impl Token {
    pub fn len(&self) -> usize {
        self.span.len()
    }
}

/// The Kotlin keywords this subset recognizes. The parser never depends on
/// the exact set; unknown words lex as `Identifier`.
const KEYWORDS: &[&str] = &[
    "package", "import", "class", "interface", "object", "enum", "data", "fun", "val", "var", "const",
    "typealias", "companion", "constructor", "annotation", "private", "public", "internal", "protected",
    "final", "open", "abstract", "sealed", "inner", "override", "suspend", "inline", "external", "lateinit",
    "vararg", "reified", "actual", "expect", "this", "super", "is", "as", "in", "out", "by", "when",
    "if", "else", "for", "while", "do", "return", "throw", "try", "catch", "finally", "true", "false",
    "null", "it",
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

        // Whitespace: skip. Newlines are significant only to the source index.
        if byte.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        // Line and block comments are dropped.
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

        // String literal: "..." with escapes.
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
                    break; // Do not cross a line; unterminated string.
                }
                i += 1;
            }
            tokens.push(Token {
                kind: TokenKind::String,
                span: Span::new(offset, i.min(bytes.len())),
            });
            continue;
        }

        // Char literal: 'x' / '\n' etc.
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

        // Number literal: 0x…, 0o…, 0b…, or decimal with optional dots.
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

        // Annotation: @name with optional qualified segments and `(`.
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

        // Identifier / keyword.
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

        // Multi-byte operators and connectors.
        let two: &[u8] = &bytes[i.min(bytes.len())..bytes.len().min(i + 2)];
        let three: &[u8] = &bytes[i.min(bytes.len())..bytes.len().min(i + 3)];
        let four: &[u8] = &bytes[i.min(bytes.len())..bytes.len().min(i + 4)];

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
        if two == b"?." || two == b"?:" || two == b"!!" || two == b".."
        {
            i += 2;
            tokens.push(Token {
                kind: TokenKind::Operator,
                span: Span::new(offset, i),
            });
            continue;
        }
        if three == b"..." || three == b"->>" {
            i += 3;
            tokens.push(Token {
                kind: TokenKind::Operator,
                span: Span::new(offset, i),
            });
            continue;
        }
        if four == b"..=" {
            // unreachable: 4 bytes can't be "..="  with the above, but be safe
            i += 4;
            tokens.push(Token {
                kind: TokenKind::Operator,
                span: Span::new(offset, i),
            });
            continue;
        }

        // Single-byte punctuation / operator.
        match byte {
            b'{' | b'}' | b'(' | b')' | b'[' | b']' | b'<' | b'>' | b',' | b';' | b':' | b'?'
            | b'!' | b'.' | b'^' | b'`' => {
                i += 1;
                tokens.push(Token {
                    kind: TokenKind::Punctuation,
                    span: Span::new(offset, i),
                });
                continue;
            }
            b'=' | b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'~' => {
                // Identifiers: `=` can be followed by `>` handled above (`=>`).
                i += 1;
                tokens.push(Token {
                    kind: TokenKind::Operator,
                    span: Span::new(offset, i),
                });
                continue;
            }
            _ => {
                // Unknown byte: emit a one-byte punctuation token and move on.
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
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_name_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_toolchain::source::SourceText;

    #[allow(dead_code)]
    fn kinds(text: &str) -> Vec<TokenKind> {
        lex(text).into_iter().map(|t| t.kind).collect()
    }

    #[test]
    fn skips_comments_and_whitespace() {
        let tokens = lex("// hi\nclass Foo // tail\n");
        assert_eq!(
            tokens.iter().map(|t| t.kind).collect::<Vec<_>>(),
            vec![TokenKind::Keyword, TokenKind::Identifier, TokenKind::Eof]
        );
    }

    #[test]
    fn lexes_keywords_and_identifiers() {
        let tokens = lex("package import class data");
        let kinds: Vec<TokenKind> = tokens.iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::Keyword,
                TokenKind::Keyword,
                TokenKind::Keyword,
                TokenKind::Keyword,
                TokenKind::Eof
            ]
        );
    }

    #[test]
    fn lexes_strings_numbers_and_operators() {
        let tokens = lex("\"hi\" 1.5x ->  ..  ?:  ::");
        let kinds: Vec<TokenKind> = tokens.iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::String,
                TokenKind::Number,
                TokenKind::Operator,
                TokenKind::Operator,
                TokenKind::Operator,
                TokenKind::Operator,
                TokenKind::Eof
            ]
        );
    }

    #[test]
    fn unterminated_string_produces_a_token_then_eof() {
        let tokens = lex("\"never closed");
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens[0].kind, TokenKind::String);
    }

    #[test]
    fn annotations_include_qualified_names() {
        let tokens = lex("@Composable @androidx.compose.runtime.State");
        assert_eq!(tokens[0].kind, TokenKind::Annotation);
        assert_eq!(tokens[1].kind, TokenKind::Annotation);
    }

    #[test]
    fn unkown_byte_becomes_punctuation() {
        let tokens = lex("~");
        assert!(matches!(tokens[0].kind, TokenKind::Operator));
        let tokens = lex("\u{1F600}");
        assert_eq!(tokens[0].kind, TokenKind::Punctuation);
    }

    #[test]
    fn span_is_byte_accurate() {
        let src = "class Foo {}";
        let tokens = lex(src);
        let source = SourceText::new(src);
        assert_eq!(source.slice(&tokens[0].span), "class");
        assert_eq!(source.slice(&tokens[1].span), "Foo");
    }
}
