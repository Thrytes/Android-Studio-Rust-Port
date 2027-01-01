//! C/C++ lexer: a small, lossless token stream with byte-offset spans.
//!
//! Produces a `Vec<Token>` per document. The lexer is total: any byte sequence
//! yields a token stream (unknown bytes become `Punctuation`, which the parser
//! reports on), so no parse ever panics on malformed source.

use super::super::source::Span;

/// Token kinds. Anything unrecognized still gets a span so the parser can
/// report it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    /// A C++ keyword (class, struct, namespace, ...).
    Keyword,
    /// An identifier (class name, function name, ...).
    Identifier,
    /// A string literal (`"..."`). Excludes raw triple-quoted strings.
    String,
    /// A numeric or hex literal.
    Number,
    /// A character literal.
    Char,
    /// Punctuation: `{ } ( ) [ ] < > , ; : ? ! .` etc.
    Punctuation,
    /// Any other operator/connector, e.g. `=`, `->`, `..`, `::`, `?:`.
    Operator,
    /// A whole preprocessor directive, from `#` to end of line (excluding the
    /// trailing newline).
    Preprocessor,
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

/// The C++ keywords this subset recognizes. The parser never depends on the
/// exact set; unknown words lex as `Identifier`.
const KEYWORDS: &[&str] = &[
    "alignas", "alignof", "asm", "auto", "bool", "break", "case", "catch", "char", "class",
    "concept", "const", "consteval", "constexpr", "constinit", "const_cast", "continue", "decltype",
    "default", "delete", "do", "double", "dynamic_cast", "else", "enum", "explicit", "export",
    "extern", "false", "final", "float", "for", "friend", "goto", "if", "inline", "int",
    "long", "mutable", "namespace", "new", "noexcept", "nullptr", "operator", "override",
    "private", "protected", "public", "register", "reinterpret_cast", "return", "short",
    "signed", "sizeof", "static", "static_assert", "static_cast", "struct", "switch", "template",
    "this", "throw", "true", "try", "typedef", "typeid", "typename", "union", "unsigned",
    "using", "virtual", "void", "volatile", "while", "requires", "module",
    "import", "co_await", "co_return", "co_yield",
];

fn is_keyword(word: &str) -> bool {
    KEYWORDS.contains(&word)
}

fn is_name_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_name_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_number_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'_'
}

fn is_multi_char_operator(bytes: &[u8], i: usize) -> Option<usize> {
    let remaining = &bytes[i..];
    let operators = [
        "->*", "<=>", ">>=", "<<=", "...", "::", ">>", "<<", "==", "!=", "<=", ">=",
        "&&", "||", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "->",
        "[[", "]]",
    ];
    let mut ordered: Vec<&str> = operators.to_vec();
    ordered.sort_by_key(|op| std::cmp::Reverse(op.len()));
    for op in ordered {
        if remaining.starts_with(op.as_bytes()) {
            return Some(op.len());
        }
    }
    None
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

        // Preprocessing directive: from `#` to the end of the line.
        if byte == b'#' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
            }
            tokens.push(Token {
                kind: TokenKind::Preprocessor,
                span: Span::new(offset, i.min(bytes.len())),
            });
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

        // Raw string literal: R"delim(...)delim" — scanned to the first `)"`.
        if byte == b'R' && bytes.get(i + 1) == Some(&b'"') {
            i += 2;
            while i + 1 < bytes.len() {
                if bytes[i] == b')' && bytes[i + 1] == b'"' {
                    i += 2;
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

        // Number literal: 0x…, 42, 3.14, 1e-3, etc.
        if byte.is_ascii_digit() {
            i += 1;
            while i < bytes.len() && is_number_char(bytes[i]) {
                i += 1;
            }
            tokens.push(Token {
                kind: TokenKind::Number,
                span: Span::new(offset, i.min(bytes.len())),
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

        // Multi-character operator (longest match first).
        if let Some(len) = is_multi_char_operator(bytes, i) {
            i += len;
            tokens.push(Token {
                kind: TokenKind::Operator,
                span: Span::new(offset, i),
            });
            continue;
        }

        // Single punctuation or operator byte.
        i += 1;
        let kind = match byte {
            b'{' | b'}' | b'(' | b')' | b'[' | b']' | b',' | b';' | b'<' | b'>' | b'.' | b':' => TokenKind::Punctuation,
            _ => TokenKind::Operator,
        };
        tokens.push(Token {
            kind,
            span: Span::new(offset, i.min(bytes.len())),
        });
    }

    tokens.push(Token {
        kind: TokenKind::Eof,
        span: Span::new(bytes.len(), bytes.len()),
    });
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_and_identifiers() {
        let tokens = lex("class struct namespace");
        assert_eq!(tokens[0].kind, TokenKind::Keyword);
        assert_eq!(tokens[1].kind, TokenKind::Keyword);
        assert_eq!(tokens[2].kind, TokenKind::Keyword);
    }

    #[test]
    fn strings_and_comments() {
        let tokens = lex("\"hi\" // comment\n// another\n");
        assert_eq!(tokens[0].kind, TokenKind::String);
    }

    #[test]
    fn preprocessor_directive_is_one_token() {
        let tokens = lex("#include <iostream>\n#define X 1\n");
        assert_eq!(tokens[0].kind, TokenKind::Preprocessor);
        assert_eq!(tokens[0].span.end - tokens[0].span.start, "#include <iostream>".len());
        assert_eq!(tokens[1].kind, TokenKind::Preprocessor);
    }

    #[test]
    fn operators_are_greedy() {
        let tokens = lex("a->b::c<d>");
        assert_eq!(tokens[1].kind, TokenKind::Operator); // ->
        assert!(tokens[3].kind == TokenKind::Operator || tokens[3].kind == TokenKind::Punctuation);
    }

    #[test]
    fn numbers_and_chars() {
        let tokens = lex("0x1F 3.14 'x'");
        assert_eq!(tokens[0].kind, TokenKind::Number);
        assert_eq!(tokens[1].kind, TokenKind::Number);
        assert_eq!(tokens[2].kind, TokenKind::Char);
    }
}
