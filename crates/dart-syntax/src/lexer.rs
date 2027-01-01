//! Lossless lexer for Dart 3 source code.
//!
//! Covers:
//! - Whitespace and line/doc/nested block comments (preserved as trivia tokens)
//! - Identifiers (including `_` and `$`) and all Dart keywords / modifiers
//! - Numeric literals (decimal, float, exponent, hex `0x...`, digit separators `_`)
//! - Strings: `'...'`, `"..."`, `'''...'''`, `"""..."""`, raw `r'...'`/`r"..."`,
//!   multiline, escapes, and nested string interpolation (`$id` and `${expr}`)
//! - All Dart 3 operators and punctuation (keeping `>` distinct so generic
//!   closing brackets `>>`/`>>>` parse unambiguously)
//! - Unterminated strings/comments emit diagnostics without panicking

use crate::cst::{ParseDiagnostic, Span, Token};

/// Classification of a single Dart lexical token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    // Trivia
    Whitespace,
    LineComment,
    DocComment,
    BlockComment,

    // Literals & identifiers
    Ident,
    Number,
    /// Complete simple/raw string without interpolation (e.g. `'hi'`, `r"a\nb"`).
    StringLit,
    /// Opening/middle/closing segments of an interpolated string:
    /// `'hello $name!'` -> `StringStart("'hello ")`, `InterpSimple`, `Ident("name")`, `StringEnd("!'")`.
    /// `'a ${x + 1} b'` -> `StringStart("'a ")`, `InterpStart("${")`, ..., `InterpEnd("}")`, `StringEnd(" b'")`.
    StringStart,
    StringMid,
    StringEnd,
    InterpSimple,
    InterpStart,
    InterpEnd,

    // Punctuation & delimiters
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Semicolon,
    Comma,
    Colon,
    Dot,
    DotDot,
    DotDotDot,
    DotDotDotQuestion,
    QuestionDot,
    QuestionDotDot,
    QuestionQuestion,
    QuestionQuestionEq,
    Question,
    At,
    Hash,
    Arrow, // =>

    // Operators
    Eq,
    EqEq,
    Bang,
    BangEq,
    Lt,
    LtEq,
    LtLt,
    LtLtEq,
    Gt,
    GtEq,
    Plus,
    PlusPlus,
    PlusEq,
    Minus,
    MinusMinus,
    MinusEq,
    Star,
    StarEq,
    Slash,
    SlashEq,
    TildeSlash,
    TildeSlashEq,
    Percent,
    PercentEq,
    Tilde,
    Amp,
    AmpAmp,
    AmpEq,
    Pipe,
    PipePipe,
    PipeEq,
    Caret,
    CaretEq,

    // Special
    Eof,
    Unknown,
}

impl TokenKind {
    pub fn is_trivia(self) -> bool {
        matches!(
            self,
            Self::Whitespace | Self::LineComment | Self::DocComment | Self::BlockComment
        )
    }

    pub fn is_comment(self) -> bool {
        matches!(
            self,
            Self::LineComment | Self::DocComment | Self::BlockComment
        )
    }
}

/// Result of lexing a Dart source buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexResult {
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<ParseDiagnostic>,
}

/// Dart reserved words (cannot be used as identifiers).
pub const RESERVED_WORDS: &[&str] = &[
    "assert", "break", "case", "catch", "class", "const", "continue", "default", "do", "else",
    "enum", "extends", "false", "final", "finally", "for", "if", "in", "is", "new", "null",
    "rethrow", "return", "super", "switch", "this", "throw", "true", "try", "var", "void",
    "while", "with",
];

/// Dart built-in identifiers and contextual keywords / class modifiers.
pub const BUILTIN_AND_CONTEXTUAL_KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "base", "covariant", "deferred", "dynamic", "export",
    "extension", "external", "factory", "Function", "get", "hide", "implements", "import",
    "interface", "late", "library", "mixin", "of", "on", "operator", "part", "required",
    "sealed", "set", "show", "static", "sync", "type", "typedef", "when", "yield",
];

/// True when `word` is a Dart reserved word.
pub fn is_reserved_word(word: &str) -> bool {
    RESERVED_WORDS.contains(&word)
}

/// True when `word` is any Dart reserved, built-in, or contextual keyword.
pub fn is_any_keyword(word: &str) -> bool {
    RESERVED_WORDS.contains(&word) || BUILTIN_AND_CONTEXTUAL_KEYWORDS.contains(&word)
}

/// Lex `source` into tokens without returning diagnostics.
pub fn lex(source: &str) -> Vec<Token> {
    lex_with_diagnostics(source).tokens
}

/// Lex `source` into lossless tokens plus any lexical diagnostics.
pub fn lex_with_diagnostics(source: &str) -> LexResult {
    let mut lexer = Lexer::new(source);
    lexer.run();
    LexResult {
        tokens: lexer.tokens,
        diagnostics: lexer.diagnostics,
    }
}

#[derive(Debug, Clone, Copy)]
struct StringMode {
    quote: u8,
    triple: bool,
    brace_depth: usize,
}

#[derive(Debug, Clone, Copy)]
enum LexMode {
    Normal,
    InterpExpr(StringMode),
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    tokens: Vec<Token>,
    diagnostics: Vec<ParseDiagnostic>,
    modes: Vec<LexMode>,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            tokens: Vec::with_capacity(src.len() / 4 + 16),
            diagnostics: Vec::new(),
            modes: vec![LexMode::Normal],
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn push(&mut self, kind: TokenKind, start: usize, end: usize) {
        self.tokens.push(Token::new(kind, Span::new(start, end)));
    }

    fn run(&mut self) {
        // Optional UTF-8 BOM treated as whitespace so offsets remain exact.
        if self.bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            self.push(TokenKind::Whitespace, 0, 3);
            self.pos = 3;
        }

        while self.pos < self.bytes.len() {
            let start = self.pos;
            let b = self.bytes[self.pos];

            // Whitespace
            if b.is_ascii_whitespace() {
                while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                    self.pos += 1;
                }
                self.push(TokenKind::Whitespace, start, self.pos);
                continue;
            }

            // Comments
            if b == b'/' && self.peek_at(1) == Some(b'/') {
                let is_doc = self.peek_at(2) == Some(b'/') && self.peek_at(3) != Some(b'/');
                self.pos += 2;
                while self.pos < self.bytes.len()
                    && self.bytes[self.pos] != b'\n'
                    && self.bytes[self.pos] != b'\r'
                {
                    self.pos += 1;
                }
                let kind = if is_doc {
                    TokenKind::DocComment
                } else {
                    TokenKind::LineComment
                };
                self.push(kind, start, self.pos);
                continue;
            }
            if b == b'/' && self.peek_at(1) == Some(b'*') {
                self.lex_block_comment();
                continue;
            }

            // Raw strings: r'...' / r"..." / r'''...''' / r"""..."""
            if b == b'r' && matches!(self.peek_at(1), Some(b'\'' | b'"')) {
                self.lex_raw_string();
                continue;
            }

            // Strings (simple, triple, interpolated)
            if b == b'\'' || b == b'"' {
                let triple = self.peek_at(1) == Some(b) && self.peek_at(2) == Some(b);
                self.pos += if triple { 3 } else { 1 };
                let mode = StringMode {
                    quote: b,
                    triple,
                    brace_depth: 0,
                };
                self.lex_string_segment(start, mode, true);
                continue;
            }

            // Numbers
            if b.is_ascii_digit()
                || (b == b'.' && self.peek_at(1).is_some_and(|n| n.is_ascii_digit()))
            {
                self.lex_number();
                continue;
            }

            // Identifiers & keywords
            if is_ident_start_byte(b) {
                self.pos += 1;
                while self.pos < self.bytes.len() && is_ident_part_byte(self.bytes[self.pos]) {
                    self.pos += 1;
                }
                self.push(TokenKind::Ident, start, self.pos);
                continue;
            }

            // Non-ASCII UTF-8 characters (either Unicode whitespace/ident or unknown)
            if !b.is_ascii() {
                if let Some(ch) = self.src[self.pos..].chars().next() {
                    if ch.is_whitespace() {
                        self.pos += ch.len_utf8();
                        while let Some(next) = self.src[self.pos..].chars().next() {
                            if next.is_whitespace() {
                                self.pos += next.len_utf8();
                            } else {
                                break;
                            }
                        }
                        self.push(TokenKind::Whitespace, start, self.pos);
                        continue;
                    }
                    if ch.is_alphabetic() {
                        self.pos += ch.len_utf8();
                        while let Some(next) = self.src[self.pos..].chars().next() {
                            if next.is_alphanumeric() || next == '_' || next == '$' {
                                self.pos += next.len_utf8();
                            } else {
                                break;
                            }
                        }
                        self.push(TokenKind::Ident, start, self.pos);
                        continue;
                    }
                    self.pos += ch.len_utf8();
                    self.push(TokenKind::Unknown, start, self.pos);
                    self.diagnostics.push(ParseDiagnostic::error(
                        Span::new(start, self.pos),
                        "DART_LEX_CHAR",
                        format!("Unexpected character '{ch}'"),
                    ));
                    continue;
                }
            }

            // Handle braces interacting with string interpolation `${ ... }`
            if b == b'{' {
                if let Some(LexMode::InterpExpr(ref mut sm)) = self.modes.last_mut() {
                    sm.brace_depth += 1;
                }
                self.pos += 1;
                self.push(TokenKind::LBrace, start, self.pos);
                continue;
            }
            if b == b'}' {
                if let Some(LexMode::InterpExpr(sm)) = self.modes.last_mut() {
                    if sm.brace_depth == 0 {
                        let sm = *sm;
                        self.modes.pop();
                        self.pos += 1;
                        self.push(TokenKind::InterpEnd, start, self.pos);
                        let seg_start = self.pos;
                        self.lex_string_segment(seg_start, sm, false);
                        continue;
                    } else {
                        sm.brace_depth -= 1;
                    }
                }
                self.pos += 1;
                self.push(TokenKind::RBrace, start, self.pos);
                continue;
            }

            self.lex_punct();
        }

        // Report unclosed string interpolation expression frames.
        while let Some(mode) = self.modes.pop() {
            if matches!(mode, LexMode::InterpExpr(_)) {
                self.diagnostics.push(ParseDiagnostic::error(
                    Span::new(self.bytes.len(), self.bytes.len()),
                    "DART_LEX_INTERP",
                    "Unterminated string interpolation '${...}'",
                ));
            }
        }

        self.push(TokenKind::Eof, self.bytes.len(), self.bytes.len());
    }

    fn lex_block_comment(&mut self) {
        let start = self.pos;
        let is_doc = self.peek_at(2) == Some(b'*') && self.peek_at(3) != Some(b'/');
        self.pos += 2;
        let mut depth = 1usize;
        while self.pos < self.bytes.len() && depth > 0 {
            if self.bytes[self.pos] == b'/' && self.peek_at(1) == Some(b'*') {
                depth += 1;
                self.pos += 2;
            } else if self.bytes[self.pos] == b'*' && self.peek_at(1) == Some(b'/') {
                depth -= 1;
                self.pos += 2;
            } else {
                self.pos += 1;
            }
        }
        let kind = if is_doc {
            TokenKind::DocComment
        } else {
            TokenKind::BlockComment
        };
        self.push(kind, start, self.pos);
        if depth > 0 {
            self.diagnostics.push(ParseDiagnostic::error(
                Span::new(start, self.pos),
                "DART_LEX_COMMENT",
                "Unterminated block comment",
            ));
        }
    }

    fn lex_raw_string(&mut self) {
        let start = self.pos;
        let quote = self.bytes[self.pos + 1];
        let triple = self.peek_at(2) == Some(quote) && self.peek_at(3) == Some(quote);
        self.pos += if triple { 4 } else { 2 };
        let mut closed = false;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if !triple && (b == b'\n' || b == b'\r') {
                break;
            }
            if b == quote {
                if !triple {
                    self.pos += 1;
                    closed = true;
                    break;
                } else if self.peek_at(1) == Some(quote) && self.peek_at(2) == Some(quote) {
                    self.pos += 3;
                    closed = true;
                    break;
                }
            }
            self.pos += 1;
        }
        self.push(TokenKind::StringLit, start, self.pos);
        if !closed {
            self.diagnostics.push(ParseDiagnostic::error(
                Span::new(start, self.pos),
                "DART_LEX_STRING",
                "Unterminated raw string literal",
            ));
        }
    }

    /// Lexes the body of a non-raw string until closing quote or `${` interpolation.
    /// Uses a loop for simple `$ident` interpolations to prevent stack overflow on
    /// long flat interpolated strings.
    fn lex_string_segment(&mut self, mut seg_start: usize, mode: StringMode, mut is_first: bool) {
        loop {
            if self.pos >= self.bytes.len() {
                let kind = if is_first {
                    TokenKind::StringLit
                } else {
                    TokenKind::StringEnd
                };
                self.push(kind, seg_start, self.pos);
                self.diagnostics.push(ParseDiagnostic::error(
                    Span::new(seg_start, self.pos),
                    "DART_LEX_STRING",
                    "Unterminated string literal",
                ));
                return;
            }

            let b = self.bytes[self.pos];

            // Single-line string terminates on newline with diagnostic.
            if !mode.triple && (b == b'\n' || b == b'\r') {
                let kind = if is_first {
                    TokenKind::StringLit
                } else {
                    TokenKind::StringEnd
                };
                self.push(kind, seg_start, self.pos);
                self.diagnostics.push(ParseDiagnostic::error(
                    Span::new(seg_start, self.pos),
                    "DART_LEX_STRING",
                    "Unterminated string literal",
                ));
                return;
            }

            // Escape sequence (single-line strings may not escape raw newlines).
            if b == b'\\' {
                if !mode.triple && matches!(self.peek_at(1), Some(b'\n' | b'\r')) {
                    self.pos += 1;
                    let kind = if is_first {
                        TokenKind::StringLit
                    } else {
                        TokenKind::StringEnd
                    };
                    self.push(kind, seg_start, self.pos);
                    self.diagnostics.push(ParseDiagnostic::error(
                        Span::new(seg_start, self.pos),
                        "DART_LEX_STRING",
                        "Unterminated string literal",
                    ));
                    return;
                }
                self.pos += 1;
                if self.pos < self.bytes.len() {
                    if let Some(ch) = self.src[self.pos..].chars().next() {
                        self.pos += ch.len_utf8();
                    } else {
                        self.pos += 1;
                    }
                }
                continue;
            }

            // Interpolation: `${...}` or `$ident`
            if b == b'$' {
                if self.peek_at(1) == Some(b'{') {
                    let kind = if is_first {
                        TokenKind::StringStart
                    } else {
                        TokenKind::StringMid
                    };
                    self.push(kind, seg_start, self.pos);
                    let interp_start = self.pos;
                    self.pos += 2;
                    self.push(TokenKind::InterpStart, interp_start, self.pos);
                    self.modes.push(LexMode::InterpExpr(mode));
                    return;
                }
                if self
                    .peek_at(1)
                    .is_some_and(|n| n.is_ascii_alphabetic() || n == b'_')
                {
                    let kind = if is_first {
                        TokenKind::StringStart
                    } else {
                        TokenKind::StringMid
                    };
                    self.push(kind, seg_start, self.pos);
                    let dollar_start = self.pos;
                    self.pos += 1;
                    self.push(TokenKind::InterpSimple, dollar_start, self.pos);
                    let id_start = self.pos;
                    self.pos += 1;
                    while self.pos < self.bytes.len()
                        && (self.bytes[self.pos].is_ascii_alphanumeric()
                            || self.bytes[self.pos] == b'_')
                    {
                        self.pos += 1;
                    }
                    self.push(TokenKind::Ident, id_start, self.pos);
                    seg_start = self.pos;
                    is_first = false;
                    continue;
                }
                // Invalid unescaped '$' sequence (e.g. "$", "$1", "$$x").
                self.diagnostics.push(ParseDiagnostic::error(
                    Span::new(self.pos, self.pos + 1),
                    "DART_LEX_INTERP",
                    "Expected identifier or '{' after '$' in string literal",
                ));
                self.pos += 1;
                continue;
            }

            // Closing quote
            if b == mode.quote {
                if !mode.triple {
                    self.pos += 1;
                    let kind = if is_first {
                        TokenKind::StringLit
                    } else {
                        TokenKind::StringEnd
                    };
                    self.push(kind, seg_start, self.pos);
                    return;
                }
                if self.peek_at(1) == Some(mode.quote) && self.peek_at(2) == Some(mode.quote) {
                    self.pos += 3;
                    let kind = if is_first {
                        TokenKind::StringLit
                    } else {
                        TokenKind::StringEnd
                    };
                    self.push(kind, seg_start, self.pos);
                    return;
                }
            }

            if let Some(ch) = self.src[self.pos..].chars().next() {
                self.pos += ch.len_utf8();
            } else {
                self.pos += 1;
            }
        }
    }

    fn lex_number(&mut self) {
        let start = self.pos;
        if self.bytes[self.pos] == b'0' && matches!(self.peek_at(1), Some(b'x' | b'X')) {
            self.pos += 2;
            let digits_start = self.pos;
            while self
                .peek()
                .is_some_and(|b| b.is_ascii_hexdigit() || b == b'_')
            {
                self.pos += 1;
            }
            let digits = &self.bytes[digits_start..self.pos];
            if digits.is_empty() || !digits.iter().any(|b| b.is_ascii_hexdigit()) {
                self.diagnostics.push(ParseDiagnostic::error(
                    Span::new(start, self.pos),
                    "DART_LEX_NUMBER",
                    "Expected hex digits after '0x'",
                ));
            } else if !has_valid_digit_separators(digits) {
                self.diagnostics.push(ParseDiagnostic::error(
                    Span::new(start, self.pos),
                    "DART_LEX_NUMBER",
                    "Invalid digit separator '_' in hex literal",
                ));
            }
            self.push(TokenKind::Number, start, self.pos);
            return;
        }

        let int_start = self.pos;
        while self
            .peek()
            .is_some_and(|b| b.is_ascii_digit() || b == b'_')
        {
            self.pos += 1;
        }
        let int_part = &self.bytes[int_start..self.pos];
        if !int_part.is_empty() && !has_valid_digit_separators(int_part) {
            self.diagnostics.push(ParseDiagnostic::error(
                Span::new(int_start, self.pos),
                "DART_LEX_NUMBER",
                "Invalid digit separator '_' in numeric literal",
            ));
        }

        // Fractional part only when '.' is followed by a digit (so `1.toString()` works).
        if self.peek() == Some(b'.') && self.peek_at(1).is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
            let frac_start = self.pos;
            while self
                .peek()
                .is_some_and(|b| b.is_ascii_digit() || b == b'_')
            {
                self.pos += 1;
            }
            let frac_part = &self.bytes[frac_start..self.pos];
            if !has_valid_digit_separators(frac_part) {
                self.diagnostics.push(ParseDiagnostic::error(
                    Span::new(frac_start, self.pos),
                    "DART_LEX_NUMBER",
                    "Invalid digit separator '_' in numeric literal",
                ));
            }
        }

        // Optional exponent
        if matches!(self.peek(), Some(b'e' | b'E')) {
            let save = self.pos;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if self.peek().is_some_and(|b| b.is_ascii_digit()) {
                let exp_start = self.pos;
                while self
                    .peek()
                    .is_some_and(|b| b.is_ascii_digit() || b == b'_')
                {
                    self.pos += 1;
                }
                let exp_part = &self.bytes[exp_start..self.pos];
                if !has_valid_digit_separators(exp_part) {
                    self.diagnostics.push(ParseDiagnostic::error(
                        Span::new(exp_start, self.pos),
                        "DART_LEX_NUMBER",
                        "Invalid digit separator '_' in exponent",
                    ));
                }
            } else {
                self.pos = save;
            }
        }

        self.push(TokenKind::Number, start, self.pos);
    }

    fn lex_punct(&mut self) {
        let start = self.pos;
        let b0 = self.bytes[self.pos];
        let b1 = self.peek_at(1);
        let b2 = self.peek_at(2);
        let b3 = self.peek_at(3);

        let (kind, len) = match (b0, b1, b2, b3) {
            (b'.', Some(b'.'), Some(b'.'), Some(b'?')) => (TokenKind::DotDotDotQuestion, 4),
            (b'.', Some(b'.'), Some(b'.'), _) => (TokenKind::DotDotDot, 3),
            (b'?', Some(b'.'), Some(b'.'), _) => (TokenKind::QuestionDotDot, 3),
            (b'?', Some(b'?'), Some(b'='), _) => (TokenKind::QuestionQuestionEq, 3),
            (b'<', Some(b'<'), Some(b'='), _) => (TokenKind::LtLtEq, 3),
            (b'~', Some(b'/'), Some(b'='), _) => (TokenKind::TildeSlashEq, 3),
            (b'.', Some(b'.'), _, _) => (TokenKind::DotDot, 2),
            (b'?', Some(b'.'), _, _) => (TokenKind::QuestionDot, 2),
            (b'?', Some(b'?'), _, _) => (TokenKind::QuestionQuestion, 2),
            (b'=', Some(b'>'), _, _) => (TokenKind::Arrow, 2),
            (b'=', Some(b'='), _, _) => (TokenKind::EqEq, 2),
            (b'!', Some(b'='), _, _) => (TokenKind::BangEq, 2),
            (b'<', Some(b'='), _, _) => (TokenKind::LtEq, 2),
            (b'<', Some(b'<'), _, _) => (TokenKind::LtLt, 2),
            (b'>', Some(b'='), _, _) => (TokenKind::GtEq, 2),
            (b'+', Some(b'+'), _, _) => (TokenKind::PlusPlus, 2),
            (b'+', Some(b'='), _, _) => (TokenKind::PlusEq, 2),
            (b'-', Some(b'-'), _, _) => (TokenKind::MinusMinus, 2),
            (b'-', Some(b'='), _, _) => (TokenKind::MinusEq, 2),
            (b'*', Some(b'='), _, _) => (TokenKind::StarEq, 2),
            (b'/', Some(b'='), _, _) => (TokenKind::SlashEq, 2),
            (b'~', Some(b'/'), _, _) => (TokenKind::TildeSlash, 2),
            (b'%', Some(b'='), _, _) => (TokenKind::PercentEq, 2),
            (b'&', Some(b'&'), _, _) => (TokenKind::AmpAmp, 2),
            (b'&', Some(b'='), _, _) => (TokenKind::AmpEq, 2),
            (b'|', Some(b'|'), _, _) => (TokenKind::PipePipe, 2),
            (b'|', Some(b'='), _, _) => (TokenKind::PipeEq, 2),
            (b'^', Some(b'='), _, _) => (TokenKind::CaretEq, 2),
            (b'(', _, _, _) => (TokenKind::LParen, 1),
            (b')', _, _, _) => (TokenKind::RParen, 1),
            (b'{', _, _, _) => (TokenKind::LBrace, 1),
            (b'}', _, _, _) => (TokenKind::RBrace, 1),
            (b'[', _, _, _) => (TokenKind::LBracket, 1),
            (b']', _, _, _) => (TokenKind::RBracket, 1),
            (b';', _, _, _) => (TokenKind::Semicolon, 1),
            (b',', _, _, _) => (TokenKind::Comma, 1),
            (b':', _, _, _) => (TokenKind::Colon, 1),
            (b'.', _, _, _) => (TokenKind::Dot, 1),
            (b'?', _, _, _) => (TokenKind::Question, 1),
            (b'@', _, _, _) => (TokenKind::At, 1),
            (b'#', _, _, _) => (TokenKind::Hash, 1),
            (b'=', _, _, _) => (TokenKind::Eq, 1),
            (b'!', _, _, _) => (TokenKind::Bang, 1),
            (b'<', _, _, _) => (TokenKind::Lt, 1),
            (b'>', _, _, _) => (TokenKind::Gt, 1),
            (b'+', _, _, _) => (TokenKind::Plus, 1),
            (b'-', _, _, _) => (TokenKind::Minus, 1),
            (b'*', _, _, _) => (TokenKind::Star, 1),
            (b'/', _, _, _) => (TokenKind::Slash, 1),
            (b'%', _, _, _) => (TokenKind::Percent, 1),
            (b'~', _, _, _) => (TokenKind::Tilde, 1),
            (b'&', _, _, _) => (TokenKind::Amp, 1),
            (b'|', _, _, _) => (TokenKind::Pipe, 1),
            (b'^', _, _, _) => (TokenKind::Caret, 1),
            _ => (TokenKind::Unknown, 1),
        };

        self.pos += len;
        self.push(kind, start, self.pos);
        if kind == TokenKind::Unknown {
            self.diagnostics.push(ParseDiagnostic::error(
                Span::new(start, self.pos),
                "DART_LEX_CHAR",
                format!("Unexpected character '{}'", b0 as char),
            ));
        }
    }
}

fn has_valid_digit_separators(digits: &[u8]) -> bool {
    if digits.first() == Some(&b'_') || digits.last() == Some(&b'_') {
        return false;
    }
    !digits.windows(2).any(|w| w == [b'_', b'_'])
}

fn is_ident_start_byte(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

fn is_ident_part_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        lex(src)
            .into_iter()
            .filter(|t| !t.kind.is_trivia() && t.kind != TokenKind::Eof)
            .map(|t| t.kind)
            .collect()
    }

    #[test]
    fn lossless_coverage_of_all_bytes() {
        let src = "/// Doc\nclass Foo { final x = r'a\\n'; /* outer /* inner */ */ }\n";
        let res = lex_with_diagnostics(src);
        assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
        let mut cursor = 0;
        for tok in &res.tokens {
            if tok.kind == TokenKind::Eof {
                break;
            }
            assert_eq!(tok.span.start, cursor);
            cursor = tok.span.end;
        }
        assert_eq!(cursor, src.len());
    }

    #[test]
    fn string_interpolation_simple_and_nested() {
        let src = r#""hi $name, ${items['a${b}']}!""#;
        let res = lex_with_diagnostics(src);
        assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
        let ks: Vec<_> = res
            .tokens
            .iter()
            .filter(|t| !t.kind.is_trivia() && t.kind != TokenKind::Eof)
            .map(|t| t.kind)
            .collect();
        assert_eq!(
            ks,
            vec![
                TokenKind::StringStart,
                TokenKind::InterpSimple,
                TokenKind::Ident,
                TokenKind::StringMid,
                TokenKind::InterpStart,
                TokenKind::Ident,
                TokenKind::LBracket,
                TokenKind::StringStart,
                TokenKind::InterpStart,
                TokenKind::Ident,
                TokenKind::InterpEnd,
                TokenKind::StringEnd,
                TokenKind::RBracket,
                TokenKind::InterpEnd,
                TokenKind::StringEnd,
            ]
        );
    }

    #[test]
    fn unterminated_string_and_comment_produce_diagnostics() {
        let r1 = lex_with_diagnostics("void main() {\n  print('Hello");
        assert!(r1.diagnostics.iter().any(|d| d.code == "DART_LEX_STRING"));
        let r2 = lex_with_diagnostics("/* outer /* inner */");
        assert!(r2.diagnostics.iter().any(|d| d.code == "DART_LEX_COMMENT"));
    }

    #[test]
    fn numbers_and_dot_method_calls() {
        assert_eq!(
            kinds("1.toString() 0xDEAD_BEEF 3.14e-2"),
            vec![
                TokenKind::Number,
                TokenKind::Dot,
                TokenKind::Ident,
                TokenKind::LParen,
                TokenKind::RParen,
                TokenKind::Number,
                TokenKind::Number,
            ]
        );
    }

    #[test]
    fn raw_and_triple_strings() {
        let res = lex_with_diagnostics("final a = r'\\n$x'; final b = \"\"\"line1\nline2\"\"\";");
        assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
        assert_eq!(
            kinds("r'\\n$x' \"\"\"a\nb\"\"\""),
            vec![TokenKind::StringLit, TokenKind::StringLit]
        );
    }

    #[test]
    fn unicode_identifiers_and_strings() {
        let res = lex_with_diagnostics("final 变量 = 'héllo 😀';");
        assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
        let non_trivia: Vec<_> = res
            .tokens
            .iter()
            .filter(|t| !t.kind.is_trivia() && t.kind != TokenKind::Eof)
            .collect();
        assert_eq!(non_trivia[0].text("final 变量 = 'héllo 😀';"), "final");
        assert_eq!(non_trivia[1].text("final 变量 = 'héllo 😀';"), "变量");
    }

    #[test]
    fn flat_interpolation_does_not_stack_overflow() {
        let src = format!("final s = '{}';", "$a".repeat(20_000));
        let res = lex_with_diagnostics(&src);
        assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics.first());
    }

    #[test]
    fn invalid_escape_newline_dollar_and_numbers_emit_diagnostics() {
        let r_nl = lex_with_diagnostics("\"a\\\nb\"");
        assert!(r_nl.diagnostics.iter().any(|d| d.code == "DART_LEX_STRING"));

        let r_dollar = lex_with_diagnostics(r#""$1""#);
        assert!(r_dollar.diagnostics.iter().any(|d| d.code == "DART_LEX_INTERP"));

        for bad in ["0x", "0x_1", "1_", "1__2", "1_.2"] {
            let r = lex_with_diagnostics(bad);
            assert!(
                r.diagnostics.iter().any(|d| d.code == "DART_LEX_NUMBER"),
                "expected DART_LEX_NUMBER for {bad:?}: {:?}",
                r.diagnostics
            );
        }
    }
}
