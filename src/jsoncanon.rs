//! Canonical JSON comparison and token flattening.
//!
//! The parser is a small recursive-descent reader over the source text. It
//! remembers number spellings exactly and decodes string escapes once, so the
//! canonical renderer can sort object keys and re-escape strings minimally
//! without changing values. This module is deliberately self-contained (it has
//! no `crate::` references), so `rustc --edition 2021 --test src/jsoncanon.rs`
//! can compile it as its own crate root.

/// Maximum container nesting accepted by the recursive parser.
///
/// The limit keeps hostile input from exhausting the stack; ordinary documents
/// are nowhere near it.
const MAX_DEPTH: usize = 256;

/// Parse `text` and return its canonical, pretty-printed form.
///
/// Object keys are sorted, containers use two-space indentation with one member
/// per line, and scalar spellings are preserved except that strings are
/// re-escaped minimally.
pub fn canonical(text: &str) -> Result<String, String> {
    let value = parse(text)?;
    let mut out = String::new();
    render(&value, 0, &mut out);
    Ok(out)
}

/// Compare two JSON documents by canonical form.
///
/// Parse errors compare unequal rather than being reported separately; callers
/// that need the error can use [`canonical`] directly.
pub fn equal(a: &str, b: &str) -> bool {
    match (canonical(a), canonical(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Flatten `text` into the object keys and primitive values it contains.
///
/// Containers contribute no token of their own. Object keys are visited in
/// sorted order, arrays keep their element order, and each value is visited
/// depth-first. String tokens are decoded, numbers keep their exact source
/// spelling, and `true`/`false`/`null` use their literal names.
pub fn tokens(text: &str) -> Result<Vec<String>, String> {
    let value = parse(text)?;
    let mut out = Vec::new();
    collect_tokens(&value, &mut out);
    Ok(out)
}

/// One parsed JSON value.
///
/// Numbers stay as source text so canonical output never rounds or reformats
/// them; strings are decoded so every escape spelling normalises to one form.
#[derive(Debug)]
enum Value {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

/// Parse exactly one complete JSON value, allowing surrounding whitespace.
fn parse(text: &str) -> Result<Value, String> {
    let mut parser = Parser { text, pos: 0 };
    parser.skip_whitespace();
    let value = parser.parse_value(0)?;
    parser.skip_whitespace();
    if parser.pos != text.len() {
        return Err(parser.error("trailing characters after the JSON value"));
    }
    Ok(value)
}

/// Cursor over the source text.
struct Parser<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        // `pos` only ever moves by whole characters, so this slice is valid.
        self.text[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, expected: char) -> Result<(), String> {
        match self.peek() {
            Some(ch) if ch == expected => {
                self.bump();
                Ok(())
            }
            Some(ch) => Err(self.error(format!("expected {expected:?}, found {ch:?}"))),
            None => Err(self.error(format!("expected {expected:?}, found end of input"))),
        }
    }

    fn parse_value(&mut self, depth: usize) -> Result<Value, String> {
        self.skip_whitespace();
        match self.peek() {
            Some('{') => {
                if depth >= MAX_DEPTH {
                    return Err(self.error("JSON nesting is too deep"));
                }
                self.parse_object(depth + 1)
            }
            Some('[') => {
                if depth >= MAX_DEPTH {
                    return Err(self.error("JSON nesting is too deep"));
                }
                self.parse_array(depth + 1)
            }
            Some('"') => Ok(Value::String(self.parse_string()?)),
            Some('t') => {
                self.parse_word("true")?;
                Ok(Value::Bool(true))
            }
            Some('f') => {
                self.parse_word("false")?;
                Ok(Value::Bool(false))
            }
            Some('n') => {
                self.parse_word("null")?;
                Ok(Value::Null)
            }
            Some('-') | Some('0'..='9') => Ok(Value::Number(self.parse_number()?)),
            Some(ch) => Err(self.error(format!("unexpected character {ch:?}"))),
            None => Err(self.error("expected a JSON value")),
        }
    }

    fn parse_word(&mut self, word: &str) -> Result<(), String> {
        if self.text[self.pos..].starts_with(word) {
            self.pos += word.len();
            Ok(())
        } else {
            Err(self.error(format!("expected `{word}`")))
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<Value, String> {
        self.expect('{')?;
        self.skip_whitespace();

        let mut members = Vec::new();
        if self.peek() == Some('}') {
            self.bump();
            return Ok(Value::Object(members));
        }

        loop {
            self.skip_whitespace();
            if self.peek() != Some('"') {
                return Err(self.error("expected an object key string"));
            }
            let key = self.parse_string()?;
            self.skip_whitespace();
            self.expect(':')?;
            let value = self.parse_value(depth)?;
            members.push((key, value));

            self.skip_whitespace();
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some('}') => {
                    self.bump();
                    return Ok(Value::Object(members));
                }
                Some(ch) => return Err(self.error(format!("expected `,` or `}}`, found {ch:?}"))),
                None => return Err(self.error("unterminated object")),
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<Value, String> {
        self.expect('[')?;
        self.skip_whitespace();

        let mut items = Vec::new();
        if self.peek() == Some(']') {
            self.bump();
            return Ok(Value::Array(items));
        }

        loop {
            let value = self.parse_value(depth)?;
            items.push(value);

            self.skip_whitespace();
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some(']') => {
                    self.bump();
                    return Ok(Value::Array(items));
                }
                Some(ch) => return Err(self.error(format!("expected `,` or `]`, found {ch:?}"))),
                None => return Err(self.error("unterminated array")),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect('"')?;
        let mut out = String::new();

        loop {
            match self.bump() {
                Some('"') => return Ok(out),
                Some('\\') => match self.bump() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('/') => out.push('/'),
                    Some('b') => out.push('\u{08}'),
                    Some('f') => out.push('\u{0C}'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('u') => self.parse_unicode_escape(&mut out)?,
                    Some(ch) => return Err(self.error(format!("invalid escape `\\{ch}`"))),
                    None => return Err(self.error("unterminated escape")),
                },
                // Raw control characters are not legal inside JSON strings.
                Some(ch) if ch <= '\u{1F}' => {
                    return Err(self.error("control character in string"))
                }
                Some(ch) => out.push(ch),
                None => return Err(self.error("unterminated string")),
            }
        }
    }

    /// Decode one `\uXXXX` escape, pairing UTF-16 surrogates when present.
    fn parse_unicode_escape(&mut self, out: &mut String) -> Result<(), String> {
        let first = self.parse_hex4()?;
        let scalar = if (0xD800..=0xDBFF).contains(&first) {
            // A high surrogate is only meaningful together with a low one.
            if self.bump() != Some('\\') || self.bump() != Some('u') {
                return Err(self.error("unpaired high surrogate"));
            }
            let second = self.parse_hex4()?;
            if !(0xDC00..=0xDFFF).contains(&second) {
                return Err(self.error("invalid low surrogate"));
            }
            0x1_0000 + ((first - 0xD800) << 10) + (second - 0xDC00)
        } else if (0xDC00..=0xDFFF).contains(&first) {
            return Err(self.error("unpaired low surrogate"));
        } else {
            first
        };

        match char::from_u32(scalar) {
            Some(ch) => {
                out.push(ch);
                Ok(())
            }
            None => Err(self.error("invalid unicode scalar value")),
        }
    }

    fn parse_hex4(&mut self) -> Result<u32, String> {
        let mut value = 0u32;
        for _ in 0..4 {
            let digit = self
                .bump()
                .and_then(|ch| ch.to_digit(16))
                .ok_or_else(|| self.error("expected four hexadecimal digits after `\\u`"))?;
            value = (value << 4) | digit;
        }
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<String, String> {
        let start = self.pos;

        if self.peek() == Some('-') {
            self.bump();
        }

        match self.peek() {
            Some('0') => {
                self.bump();
                if matches!(self.peek(), Some('0'..='9')) {
                    return Err(self.error("leading zero in number"));
                }
            }
            Some('1'..='9') => {
                while matches!(self.peek(), Some('0'..='9')) {
                    self.bump();
                }
            }
            _ => return Err(self.error("expected a digit")),
        }

        if self.peek() == Some('.') {
            self.bump();
            if !matches!(self.peek(), Some('0'..='9')) {
                return Err(self.error("expected a digit after the decimal point"));
            }
            while matches!(self.peek(), Some('0'..='9')) {
                self.bump();
            }
        }

        if matches!(self.peek(), Some('e' | 'E')) {
            self.bump();
            if matches!(self.peek(), Some('+' | '-')) {
                self.bump();
            }
            if !matches!(self.peek(), Some('0'..='9')) {
                return Err(self.error("expected a digit in the exponent"));
            }
            while matches!(self.peek(), Some('0'..='9')) {
                self.bump();
            }
        }

        // The lexeme is kept verbatim; canonicalisation never rewrites numbers.
        Ok(self.text[start..self.pos].to_string())
    }

    /// Build a 1-based line/column error from everything consumed so far.
    fn error(&self, message: impl AsRef<str>) -> String {
        let consumed = &self.text[..self.pos];
        let line = consumed.bytes().filter(|byte| *byte == b'\n').count() + 1;
        let column = consumed
            .rsplit('\n')
            .next()
            .map_or(1, |tail| tail.chars().count() + 1);
        format!(
            "invalid JSON at line {line}, column {column}: {}",
            message.as_ref()
        )
    }
}

/// Render one value with two-space indentation.
fn render(value: &Value, level: usize, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => out.push_str(number),
        Value::String(text) => render_string(text, out),
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            for (index, item) in items.iter().enumerate() {
                push_indent(level + 1, out);
                render(item, level + 1, out);
                if index + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(level, out);
            out.push(']');
        }
        Value::Object(members) => {
            if members.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            let sorted = sorted_members(members);
            for (index, (key, member)) in sorted.iter().enumerate() {
                push_indent(level + 1, out);
                render_string(key, out);
                out.push_str(": ");
                render(member, level + 1, out);
                if index + 1 < sorted.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(level, out);
            out.push('}');
        }
    }
}

/// Escape a decoded string with only the escapes JSON requires.
fn render_string(text: &str, out: &mut String) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch <= '\u{1F}' => {
                // Other C0 controls have no short JSON escape.
                out.push_str(&format!("\\u{:04x}", ch as u32));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

/// Indent one line by `level` two-space steps.
fn push_indent(level: usize, out: &mut String) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

/// Object members in canonical key order.
///
/// `sort_by` is stable, so duplicate keys keep their source order instead of
/// making the result depend on an arbitrary sort implementation.
fn sorted_members(members: &[(String, Value)]) -> Vec<&(String, Value)> {
    let mut sorted: Vec<_> = members.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    sorted
}

/// Append the leaf tokens of `value` in canonical traversal order.
fn collect_tokens(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Null => out.push("null".to_string()),
        Value::Bool(true) => out.push("true".to_string()),
        Value::Bool(false) => out.push("false".to_string()),
        Value::Number(number) => out.push(number.clone()),
        Value::String(text) => out.push(text.clone()),
        Value::Array(items) => {
            for item in items {
                collect_tokens(item, out);
            }
        }
        Value::Object(members) => {
            for (key, member) in sorted_members(members) {
                out.push(key.clone());
                collect_tokens(member, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_object_keys() {
        let got = canonical(r#"{"b": 2, "a": 1}"#).unwrap();
        assert_eq!(got, "{\n  \"a\": 1,\n  \"b\": 2\n}");
    }

    #[test]
    fn sorts_nested_objects_and_indents_containers() {
        let got =
            canonical(r#"{"z": {"b": [1, {"d": 4, "c": 3}], "a": true}, "y": null}"#).unwrap();
        assert_eq!(
            got,
            "{\n  \"y\": null,\n  \"z\": {\n    \"a\": true,\n    \"b\": [\n      1,\n      {\n        \"c\": 3,\n        \"d\": 4\n      }\n    ]\n  }\n}"
        );
    }

    #[test]
    fn arrays_keep_their_order() {
        assert_eq!(canonical("[3, 1, 2]").unwrap(), "[\n  3,\n  1,\n  2\n]");
        assert_eq!(canonical("[]").unwrap(), "[]");
        assert_eq!(canonical("{}").unwrap(), "{}");
    }

    #[test]
    fn strings_are_re_escaped_minimally() {
        let got = canonical(r#""a\/b\u0041\n\u00e9\uD834\uDD1E""#).unwrap();
        assert_eq!(got, "\"a/bA\\né\u{1D11E}\"");

        let control = canonical(r#""\u0000\u0001\u000b""#).unwrap();
        assert_eq!(control, "\"\\u0000\\u0001\\u000b\"");
    }

    #[test]
    fn numbers_keep_their_exact_spelling() {
        let got = canonical("[-0, 1.0, 1e+2, 10, 0.5]").unwrap();
        assert_eq!(got, "[\n  -0,\n  1.0,\n  1e+2,\n  10,\n  0.5\n]");
    }

    #[test]
    fn equal_ignores_object_key_order() {
        assert!(equal(
            r#"{"b": [1, 2], "a": true}"#,
            r#"{"a": true, "b": [1, 2]}"#
        ));
        assert!(!equal(r#"{"a": 1}"#, r#"{"a": 2}"#));
        assert!(!equal("{", "{}"));
    }

    #[test]
    fn invalid_json_is_an_error() {
        for text in [
            "",
            "{",
            r#"{"a": 1,}"#,
            "[1,]",
            "01",
            r#"{"a" 1}"#,
            r#""\q""#,
            r#""\uD800""#,
            r#""\uD800\u0041""#,
            "true false",
        ] {
            assert!(canonical(text).is_err(), "expected error for {text:?}");
            assert!(tokens(text).is_err(), "expected token error for {text:?}");
        }
    }

    #[test]
    fn tokens_follow_canonical_leaf_order() {
        let got = tokens(r#"{"b": [2, true], "a": null, "c": "x"}"#).unwrap();
        assert_eq!(got, ["a", "null", "b", "2", "true", "c", "x"]);

        assert_eq!(tokens("[3, 1, 2]").unwrap(), ["3", "1", "2"]);
        assert_eq!(tokens(r#"{"\u0061": 1}"#).unwrap(), ["a", "1"]);
    }

    #[test]
    fn excessive_nesting_is_rejected_without_panicking() {
        let too_deep = format!(
            "{}{}",
            "[".repeat(MAX_DEPTH + 1),
            "]".repeat(MAX_DEPTH + 1)
        );
        assert!(canonical(&too_deep).is_err());

        let at_limit = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        assert!(canonical(&at_limit).is_ok());
    }
}
