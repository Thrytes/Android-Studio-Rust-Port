//! JSON validation, pretty-printing and minification for the editor.
//!
//! The scanner keeps every token as a slice of the original text, so strings,
//! numbers and literals are never rewritten: formatting only changes the
//! whitespace between tokens. Structural checking is a small recursive-descent
//! parser over that token stream, and every failure is reported as a 1-based
//! line/column pair instead of panicking on malformed input.

const INDENT: &str = "    ";

/// Check that `text` is exactly one complete JSON value.
pub fn validate(text: &str) -> Result<(), String> {
    let tokens = tokenize(text)?;
    check_structure(&tokens, text)
}

/// Pretty-print `text` with four-space indentation.
///
/// Objects and arrays get one member per line and commas stay at the end of
/// the previous line. Malformed JSON is rejected instead of half-formatted.
pub fn format(text: &str) -> Result<String, String> {
    let tokens = tokenize(text)?;
    check_structure(&tokens, text)?;
    Ok(render(&tokens))
}

/// Remove all whitespace outside strings.
///
/// Malformed JSON is rejected rather than silently squeezed, so the result is
/// always a valid single-line document and token text is preserved exactly.
pub fn minify(text: &str) -> Result<String, String> {
    let tokens = tokenize(text)?;
    check_structure(&tokens, text)?;
    let mut out = String::with_capacity(text.len());
    for token in &tokens {
        out.push_str(token.raw);
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    String,
    Number,
    True,
    False,
    Null,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Colon,
}

#[derive(Clone, Copy, Debug)]
struct Token<'a> {
    kind: Kind,
    /// Exact source text of the token; never rewritten.
    raw: &'a str,
    /// 1-based position of the first character, for error messages.
    line: usize,
    column: usize,
}

/// Character cursor that tracks 1-based line/column while scanning.
struct Cursor<'a> {
    text: &'a str,
    pos: usize,
    line: usize,
    column: usize,
}

impl<'a> Cursor<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            pos: 0,
            line: 1,
            column: 1,
        }
    }

    fn peek(&self) -> Option<char> {
        self.text[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        // Columns count characters, not bytes, so unicode text points at the
        // character a reader actually sees.
        if c == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        Some(c)
    }

    fn consume_word(&mut self, word: &str) -> bool {
        if !self.text[self.pos..].starts_with(word) {
            return false;
        }
        for _ in word.chars() {
            self.bump();
        }
        true
    }
}

/// Split `text` into JSON tokens, skipping whitespace between them.
fn tokenize(text: &str) -> Result<Vec<Token<'_>>, String> {
    let mut cursor = Cursor::new(text);
    let mut tokens = Vec::new();

    while let Some(c) = cursor.peek() {
        if matches!(c, ' ' | '\t' | '\n' | '\r') {
            cursor.bump();
            continue;
        }

        let start = cursor.pos;
        let line = cursor.line;
        let column = cursor.column;
        let kind = match c {
            '"' => {
                scan_string(&mut cursor)?;
                Kind::String
            }
            '{' | '}' | '[' | ']' | ',' | ':' => {
                cursor.bump();
                match c {
                    '{' => Kind::LBrace,
                    '}' => Kind::RBrace,
                    '[' => Kind::LBracket,
                    ']' => Kind::RBracket,
                    ',' => Kind::Comma,
                    _ => Kind::Colon,
                }
            }
            't' | 'f' | 'n' => scan_literal(&mut cursor)?,
            '-' | '0'..='9' => {
                scan_number(&mut cursor)?;
                Kind::Number
            }
            other => {
                return Err(error_at(
                    line,
                    column,
                    format!("unexpected character {other:?}"),
                ));
            }
        };
        tokens.push(Token {
            kind,
            raw: &text[start..cursor.pos],
            line,
            column,
        });
    }

    Ok(tokens)
}

/// Scan a string token, honoring the JSON escape set.
fn scan_string(cursor: &mut Cursor<'_>) -> Result<(), String> {
    let (start_line, start_column) = (cursor.line, cursor.column);
    cursor.bump(); // opening quote

    loop {
        let Some(c) = cursor.peek() else {
            // Point at the opening quote: that is where the fix starts.
            return Err(error_at(start_line, start_column, "unterminated string"));
        };
        match c {
            '"' => {
                cursor.bump();
                return Ok(());
            }
            '\\' => {
                let (line, column) = (cursor.line, cursor.column);
                cursor.bump();
                match cursor.bump() {
                    Some('"') | Some('\\') | Some('/') | Some('b') | Some('f') | Some('n')
                    | Some('r') | Some('t') => {}
                    Some('u') => scan_unicode_escape(cursor)?,
                    Some(other) => {
                        return Err(error_at(
                            line,
                            column,
                            format!("invalid escape '\\{other}'"),
                        ));
                    }
                    None => return Err(error_at(start_line, start_column, "unterminated string")),
                }
            }
            // Raw control characters are not legal inside JSON strings.
            c if (c as u32) < 0x20 => {
                return Err(error_at(
                    cursor.line,
                    cursor.column,
                    "control character in string",
                ));
            }
            _ => {
                cursor.bump();
            }
        }
    }
}

/// Consume exactly four hex digits after `\u`.
fn scan_unicode_escape(cursor: &mut Cursor<'_>) -> Result<(), String> {
    for _ in 0..4 {
        let (line, column) = (cursor.line, cursor.column);
        match cursor.bump() {
            Some(c) if c.is_ascii_hexdigit() => {}
            Some(other) => {
                return Err(error_at(
                    line,
                    column,
                    format!("invalid unicode escape digit {other:?}"),
                ));
            }
            None => return Err(error_at(line, column, "unterminated unicode escape")),
        }
    }
    Ok(())
}

/// Scan `true`, `false` or `null`.
fn scan_literal(cursor: &mut Cursor<'_>) -> Result<Kind, String> {
    let (line, column) = (cursor.line, cursor.column);
    let (word, kind) = match cursor.peek() {
        Some('t') => ("true", Kind::True),
        Some('f') => ("false", Kind::False),
        _ => ("null", Kind::Null),
    };
    if cursor.consume_word(word) {
        Ok(kind)
    } else {
        Err(error_at(line, column, format!("expected '{word}'")))
    }
}

/// Scan a number; the raw text is kept, only its grammar is checked here.
fn scan_number(cursor: &mut Cursor<'_>) -> Result<(), String> {
    let (line, column) = (cursor.line, cursor.column);
    let start = cursor.pos;
    while matches!(
        cursor.peek(),
        Some(c) if c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E')
    ) {
        cursor.bump();
    }
    let raw = &cursor.text[start..cursor.pos];
    if is_valid_number(raw) {
        Ok(())
    } else {
        Err(error_at(line, column, format!("invalid number {raw:?}")))
    }
}

/// JSON number grammar: `-?(0|[1-9]\d*)(\.\d+)?([eE][+-]?\d+)?`.
fn is_valid_number(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    let mut index = 0;

    if bytes.get(index) == Some(&b'-') {
        index += 1;
    }

    // Integer part: a lone zero, or a non-zero digit followed by any digits.
    match bytes.get(index) {
        Some(&b'0') => index += 1,
        Some(&b) if b.is_ascii_digit() => {
            index += 1;
            while is_digit(bytes.get(index)) {
                index += 1;
            }
        }
        _ => return false,
    }

    if bytes.get(index) == Some(&b'.') {
        index += 1;
        if !is_digit(bytes.get(index)) {
            return false;
        }
        while is_digit(bytes.get(index)) {
            index += 1;
        }
    }

    if matches!(bytes.get(index), Some(&b'e') | Some(&b'E')) {
        index += 1;
        if matches!(bytes.get(index), Some(&b'+') | Some(&b'-')) {
            index += 1;
        }
        if !is_digit(bytes.get(index)) {
            return false;
        }
        while is_digit(bytes.get(index)) {
            index += 1;
        }
    }

    index == bytes.len()
}

fn is_digit(byte: Option<&u8>) -> bool {
    byte.is_some_and(u8::is_ascii_digit)
}

/// Recursive-descent checker over the token stream.
struct Parser<'t, 'a> {
    tokens: &'t [Token<'a>],
    index: usize,
    /// Position just past the input, used for "unexpected end" errors.
    eof_line: usize,
    eof_column: usize,
}

impl<'a> Parser<'_, 'a> {
    fn peek(&self) -> Option<Token<'a>> {
        self.tokens.get(self.index).copied()
    }

    fn advance(&mut self) {
        self.index += 1;
    }

    fn token_error(&self, token: Token<'_>, message: impl std::fmt::Display) -> String {
        error_at(token.line, token.column, message)
    }

    fn eof_error(&self, message: impl std::fmt::Display) -> String {
        error_at(self.eof_line, self.eof_column, message)
    }

    fn parse_document(&mut self) -> Result<(), String> {
        self.parse_value()?;
        match self.peek() {
            None => Ok(()),
            Some(token) => Err(self.token_error(
                token,
                format!("unexpected {} after top-level value", describe(&token)),
            )),
        }
    }

    fn parse_value(&mut self) -> Result<(), String> {
        let Some(token) = self.peek() else {
            return Err(self.eof_error("unexpected end of input, expected a value"));
        };
        match token.kind {
            Kind::LBrace => self.parse_object(),
            Kind::LBracket => self.parse_array(),
            Kind::String | Kind::Number | Kind::True | Kind::False | Kind::Null => {
                self.advance();
                Ok(())
            }
            _ => Err(self.token_error(
                token,
                format!("expected a value, found {}", describe(&token)),
            )),
        }
    }

    fn parse_object(&mut self) -> Result<(), String> {
        self.advance(); // '{'

        if matches!(self.peek().map(|token| token.kind), Some(Kind::RBrace)) {
            self.advance();
            return Ok(());
        }

        loop {
            let Some(token) = self.peek() else {
                return Err(self.eof_error("unexpected end of input, expected a string key"));
            };
            if token.kind != Kind::String {
                return Err(self.token_error(
                    token,
                    format!("expected a string key, found {}", describe(&token)),
                ));
            }
            self.advance();

            match self.peek() {
                Some(token) if token.kind == Kind::Colon => self.advance(),
                Some(token) => {
                    return Err(self.token_error(
                        token,
                        format!("expected ':' after object key, found {}", describe(&token)),
                    ));
                }
                None => return Err(self.eof_error("unexpected end of input, expected ':'")),
            }

            self.parse_value()?;

            match self.peek() {
                Some(token) if token.kind == Kind::Comma => {
                    self.advance();
                    // A comma directly before the close is the classic trailing
                    // comma mistake; name it instead of a vague "expected key".
                    if let Some(next) = self.peek() {
                        if next.kind == Kind::RBrace {
                            return Err(self.token_error(next, "trailing comma in object"));
                        }
                    }
                }
                Some(token) if token.kind == Kind::RBrace => {
                    self.advance();
                    return Ok(());
                }
                Some(token) => {
                    return Err(self.token_error(
                        token,
                        format!("expected ',' or '}}' in object, found {}", describe(&token)),
                    ));
                }
                None => {
                    return Err(self.eof_error("unexpected end of input, expected ',' or '}'"));
                }
            }
        }
    }

    fn parse_array(&mut self) -> Result<(), String> {
        self.advance(); // '['

        if matches!(self.peek().map(|token| token.kind), Some(Kind::RBracket)) {
            self.advance();
            return Ok(());
        }

        loop {
            self.parse_value()?;

            match self.peek() {
                Some(token) if token.kind == Kind::Comma => {
                    self.advance();
                    if let Some(next) = self.peek() {
                        if next.kind == Kind::RBracket {
                            return Err(self.token_error(next, "trailing comma in array"));
                        }
                    }
                }
                Some(token) if token.kind == Kind::RBracket => {
                    self.advance();
                    return Ok(());
                }
                Some(token) => {
                    return Err(self.token_error(
                        token,
                        format!("expected ',' or ']' in array, found {}", describe(&token)),
                    ));
                }
                None => {
                    return Err(self.eof_error("unexpected end of input, expected ',' or ']'"));
                }
            }
        }
    }
}

fn check_structure(tokens: &[Token<'_>], text: &str) -> Result<(), String> {
    let (eof_line, eof_column) = end_position(text);
    let mut parser = Parser {
        tokens,
        index: 0,
        eof_line,
        eof_column,
    };
    parser.parse_document()
}

fn describe(token: &Token<'_>) -> &'static str {
    match token.kind {
        Kind::String => "a string",
        Kind::Number => "a number",
        Kind::True => "'true'",
        Kind::False => "'false'",
        Kind::Null => "'null'",
        Kind::LBrace => "'{'",
        Kind::RBrace => "'}'",
        Kind::LBracket => "'['",
        Kind::RBracket => "']'",
        Kind::Comma => "','",
        Kind::Colon => "':'",
    }
}

/// Rebuild the document as lines with four-space indentation.
///
/// Tokens are only ever copied; layout comes from the container depth.
fn render(tokens: &[Token<'_>]) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    let mut index = 0;

    while index < tokens.len() {
        let token = tokens[index];
        match token.kind {
            Kind::LBrace | Kind::LBracket => {
                out.push_str(token.raw);
                // Empty containers read better on one line: {} and [].
                if let Some(next) = tokens.get(index + 1) {
                    if is_empty_pair(token.kind, next.kind) {
                        out.push_str(next.raw);
                        index += 2;
                        continue;
                    }
                }
                depth += 1;
                push_newline_indent(&mut out, depth);
            }
            Kind::RBrace | Kind::RBracket => {
                depth = depth.saturating_sub(1);
                push_newline_indent(&mut out, depth);
                out.push_str(token.raw);
            }
            Kind::Comma => {
                out.push_str(token.raw);
                push_newline_indent(&mut out, depth);
            }
            Kind::Colon => {
                out.push_str(token.raw);
                out.push(' ');
            }
            Kind::String | Kind::Number | Kind::True | Kind::False | Kind::Null => {
                out.push_str(token.raw);
            }
        }
        index += 1;
    }

    out
}

fn is_empty_pair(open: Kind, close: Kind) -> bool {
    matches!(
        (open, close),
        (Kind::LBrace, Kind::RBrace) | (Kind::LBracket, Kind::RBracket)
    )
}

fn push_newline_indent(out: &mut String, depth: usize) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str(INDENT);
    }
}

fn error_at(line: usize, column: usize, message: impl std::fmt::Display) -> String {
    format!("line {line}, column {column}: {message}")
}

/// 1-based position just past the last character of `text`.
fn end_position(text: &str) -> (usize, usize) {
    let mut line = 1;
    let mut column = 1;
    for c in text.chars() {
        if c == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_formats_nested_structures() {
        let input = r#"{"app":{"name":"Rust Studio","versions":[1,2,{"beta":true}],"meta":null}}"#;
        assert!(validate(input).is_ok());

        let expected = "{\n    \"app\": {\n        \"name\": \"Rust Studio\",\n        \"versions\": [\n            1,\n            2,\n            {\n                \"beta\": true\n            }\n        ],\n        \"meta\": null\n    }\n}";
        assert_eq!(format(input).unwrap(), expected);
        assert_eq!(minify(expected).unwrap(), input);
    }

    #[test]
    fn keeps_braces_and_escaped_quotes_inside_strings() {
        let input = r#"{"text":"a { brace } and \"quoted\" text","path":"C:\\tmp"}"#;
        assert!(validate(input).is_ok());

        let pretty = format(input).unwrap();
        assert!(pretty.contains(r#""text": "a { brace } and \"quoted\" text""#));
        assert!(pretty.contains(r#""path": "C:\\tmp""#));
        assert_eq!(minify(&pretty).unwrap(), input);
    }

    #[test]
    fn preserves_unicode_text_and_escapes() {
        let input = "{\"greeting\":\"héllo 世界 🚀\",\"escaped\":\"\\u00e9\"}";
        assert!(validate(input).is_ok());

        let pretty = format(input).unwrap();
        assert!(pretty.contains("héllo 世界 🚀"));
        // \u escapes are token text: the formatter must not decode them.
        assert!(pretty.contains("\\u00e9"));
        assert_eq!(minify(&pretty).unwrap(), input);
    }

    #[test]
    fn rejects_trailing_commas() {
        for input in ["{\"a\": 1,}", "[1, 2,]"] {
            let error = validate(input).unwrap_err();
            assert!(error.contains("trailing comma"), "{error}");
            assert!(format(input).is_err());
            assert!(minify(input).is_err());
        }

        // The position must follow line breaks in the original text.
        let error = validate("{\n    \"a\": 1,\n}").unwrap_err();
        assert!(error.starts_with("line 3, column 1:"), "{error}");
    }

    #[test]
    fn reports_unclosed_braces() {
        assert!(validate("{").is_err());

        let error = validate("{\"a\": [1, 2}").unwrap_err();
        assert!(error.starts_with("line 1, column 12:"), "{error}");
        assert!(error.contains("expected ',' or ']' in array"), "{error}");
    }

    #[test]
    fn reports_unclosed_strings() {
        let error = validate("{\"a\": \"oops}").unwrap_err();
        assert!(error.contains("unterminated string"), "{error}");
        assert!(format("\"abc").is_err());
        assert!(minify("\"abc").is_err());
    }

    #[test]
    fn rejects_malformed_numbers() {
        for input in ["01", "1.", "-", "1e", "[1, 2.]"] {
            assert!(validate(input).is_err(), "{input}");
        }
    }

    #[test]
    fn format_then_minify_round_trips() {
        let inputs = [
            "{\"a\":1,\"b\":[true,false,null],\"c\":{\"d\":\"e\"}}",
            "[1, 2.5e-3, -4]",
            "\"top level\"",
            "{}",
            "[]",
            "{\"empty\":{},\"list\":[]}",
        ];
        for input in inputs {
            let formatted = format(input).unwrap();
            assert_eq!(
                minify(&formatted).unwrap(),
                minify(input).unwrap(),
                "{input}"
            );
        }
    }

    #[test]
    fn rejects_empty_input() {
        assert_eq!(
            validate("").unwrap_err(),
            "line 1, column 1: unexpected end of input, expected a value"
        );
        assert!(validate(" \n\t ").is_err());
        assert!(format("").is_err());
        assert!(minify("").is_err());
    }
}
