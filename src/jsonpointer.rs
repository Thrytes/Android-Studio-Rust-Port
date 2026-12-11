//! JSON Pointer (RFC 6901) token handling and document navigation.
//!
//! A pointer addresses a value with a sequence of `/`-prefixed reference
//! tokens. This module decodes those tokens, walks a small self-contained JSON
//! parser, and returns the exact source slice of the selected value so callers
//! can display or edit it without losing the document's formatting.
//!
//! The public API has no error channel: a non-empty pointer that does not start
//! with `/` produces no tokens, and navigation APIs report `None` for an
//! invalid pointer, a missing path or malformed JSON.

/// Maximum container nesting accepted by the recursive parser.
///
/// The limit keeps hostile input from exhausting the stack; ordinary documents
/// are nowhere near it.
const MAX_DEPTH: usize = 256;

/// Split a JSON Pointer into decoded reference tokens.
///
/// An empty pointer addresses the whole document and yields no tokens. `~1`
/// becomes `/` and `~0` becomes `~`, decoded left to right so `~01` is the
/// literal token `~1`, not `/`.
pub fn tokens(pointer: &str) -> Vec<String> {
    if pointer.is_empty() {
        return Vec::new();
    }
    match pointer.strip_prefix('/') {
        Some(rest) => rest.split('/').map(decode_token).collect(),
        // RFC 6901 has no representation for this; return no tokens rather
        // than inventing a path that could accidentally resolve.
        None => Vec::new(),
    }
}

/// Escape one reference token for use inside a JSON Pointer.
pub fn escape(token: &str) -> String {
    let mut out = String::with_capacity(token.len());
    for ch in token.chars() {
        match ch {
            // `~` must be escaped first in a streaming pass, otherwise the
            // `~1` produced for `/` would itself be escaped again.
            '~' => out.push_str("~0"),
            '/' => out.push_str("~1"),
            _ => out.push(ch),
        }
    }
    out
}

/// Resolve `pointer` and return the raw JSON text of the selected value.
///
/// `None` means the path is absent, the pointer is invalid, or `text` is not
/// exactly one complete JSON value.
pub fn resolve(text: &str, pointer: &str) -> Option<String> {
    let root = parse_document(text)?;
    let selected = select(&root, pointer)?;
    Some(selected.raw.to_string())
}

/// Resolve `pointer` and unescape the selected value when it is a string.
///
/// Non-string values, missing paths and malformed documents all yield `None`.
pub fn get_string(text: &str, pointer: &str) -> Option<String> {
    let root = parse_document(text)?;
    let selected = select(&root, pointer)?;
    match &selected.kind {
        Kind::String(value) => Some(value.clone()),
        _ => None,
    }
}

/// Decode one reference token.
///
/// Invalid `~` escapes are preserved instead of dropped: there is no error
/// channel here, and keeping the source text is less surprising than silently
/// losing characters.
fn decode_token(token: &str) -> String {
    let mut out = String::with_capacity(token.len());
    let mut chars = token.chars();
    while let Some(ch) = chars.next() {
        if ch != '~' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('0') => out.push('~'),
            Some('1') => out.push('/'),
            Some(other) => {
                out.push('~');
                out.push(other);
            }
            None => out.push('~'),
        }
    }
    out
}

/// A parsed JSON value plus the exact source text it came from.
struct Node<'a> {
    raw: &'a str,
    kind: Kind<'a>,
}

/// The semantic shape of a [`Node`].
enum Kind<'a> {
    Null,
    Bool,
    Number,
    String(String),
    Array(Vec<Node<'a>>),
    Object(Vec<(String, Node<'a>)>),
}

/// Walk the parsed tree, following decoded pointer tokens.
fn select<'node, 'text>(
    root: &'node Node<'text>,
    pointer: &str,
) -> Option<&'node Node<'text>> {
    if pointer.is_empty() {
        return Some(root);
    }
    if !pointer.starts_with('/') {
        return None;
    }

    let mut current = root;
    for token in tokens(pointer) {
        current = match &current.kind {
            // Duplicate object names are ambiguous in JSON; the last member
            // wins, matching the usual map-building behaviour of parsers.
            Kind::Object(entries) => entries
                .iter()
                .rev()
                .find(|(key, _)| key == &token)
                .map(|(_, value)| value)?,
            Kind::Array(items) => items.get(array_index(&token)?)?,
            _ => return None,
        };
    }
    Some(current)
}

/// Parse a strict RFC 6901 array index.
///
/// `-` is the append marker used by JSON Patch, not an existing element, and
/// leading zeroes are rejected because the RFC does not allow them.
fn array_index(token: &str) -> Option<usize> {
    if token.is_empty() || token == "-" {
        return None;
    }
    let bytes = token.as_bytes();
    if bytes.first() == Some(&b'0') && bytes.len() > 1 {
        return None;
    }

    let mut index = 0usize;
    for &byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        index = index
            .checked_mul(10)?
            .checked_add((byte - b'0') as usize)?;
    }
    Some(index)
}

/// Parse exactly one JSON value, allowing surrounding whitespace.
fn parse_document(text: &str) -> Option<Node<'_>> {
    let mut parser = Parser::new(text);
    parser.skip_ws();
    let node = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos == parser.bytes.len() {
        Some(node)
    } else {
        None
    }
}

/// Byte-oriented recursive-descent parser over a UTF-8 document.
struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn parse_value(&mut self, depth: usize) -> Option<Node<'a>> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.skip_ws();
        match self.peek()? {
            b'{' => self.parse_object(depth),
            b'[' => self.parse_array(depth),
            b'"' => {
                let (raw, value) = self.parse_string()?;
                Some(Node {
                    raw,
                    kind: Kind::String(value),
                })
            }
            b't' => self.literal("true", Kind::Bool),
            b'f' => self.literal("false", Kind::Bool),
            b'n' => self.literal("null", Kind::Null),
            b'-' | b'0'..=b'9' => {
                let raw = self.parse_number()?;
                Some(Node {
                    raw,
                    kind: Kind::Number,
                })
            }
            _ => None,
        }
    }

    fn parse_object(&mut self, depth: usize) -> Option<Node<'a>> {
        let start = self.pos;
        self.pos += 1; // `{`
        self.skip_ws();
        let mut entries = Vec::new();

        if self.peek() == Some(b'}') {
            self.pos += 1;
        } else {
            loop {
                self.skip_ws();
                let (_, key) = self.parse_string()?;
                self.skip_ws();
                if self.peek() != Some(b':') {
                    return None;
                }
                self.pos += 1;
                let value = self.parse_value(depth + 1)?;
                entries.push((key, value));
                self.skip_ws();
                match self.peek() {
                    Some(b',') => self.pos += 1,
                    Some(b'}') => {
                        self.pos += 1;
                        break;
                    }
                    _ => return None,
                }
            }
        }

        Some(Node {
            raw: self.text.get(start..self.pos)?,
            kind: Kind::Object(entries),
        })
    }

    fn parse_array(&mut self, depth: usize) -> Option<Node<'a>> {
        let start = self.pos;
        self.pos += 1; // `[`
        self.skip_ws();
        let mut items = Vec::new();

        if self.peek() == Some(b']') {
            self.pos += 1;
        } else {
            loop {
                items.push(self.parse_value(depth + 1)?);
                self.skip_ws();
                match self.peek() {
                    Some(b',') => self.pos += 1,
                    Some(b']') => {
                        self.pos += 1;
                        break;
                    }
                    _ => return None,
                }
            }
        }

        Some(Node {
            raw: self.text.get(start..self.pos)?,
            kind: Kind::Array(items),
        })
    }

    fn literal(&mut self, word: &str, kind: Kind<'a>) -> Option<Node<'a>> {
        let end = self.pos.checked_add(word.len())?;
        if self.text.get(self.pos..end) != Some(word) {
            return None;
        }
        let raw = self.text.get(self.pos..end)?;
        self.pos = end;
        Some(Node { raw, kind })
    }

    /// Scan a JSON number exactly as RFC 8259 defines it.
    fn parse_number(&mut self) -> Option<&'a str> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }

        match self.peek()? {
            b'0' => {
                self.pos += 1;
                // A leading zero may not be followed by another digit.
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return None;
                }
            }
            b'1'..=b'9' => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return None,
        }

        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return None;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }

        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return None;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }

        self.text.get(start..self.pos)
    }

    /// Scan a string and decode its escapes.
    fn parse_string(&mut self) -> Option<(&'a str, String)> {
        let start = self.pos;
        if self.peek() != Some(b'"') {
            return None;
        }
        self.pos += 1;

        let mut decoded = String::new();
        let mut segment = self.pos;
        loop {
            let byte = *self.bytes.get(self.pos)?;
            match byte {
                b'"' => {
                    decoded.push_str(self.text.get(segment..self.pos)?);
                    self.pos += 1;
                    return Some((self.text.get(start..self.pos)?, decoded));
                }
                b'\\' => {
                    decoded.push_str(self.text.get(segment..self.pos)?);
                    self.pos += 1;
                    let escape = *self.bytes.get(self.pos)?;
                    self.pos += 1;
                    match escape {
                        b'"' => decoded.push('"'),
                        b'\\' => decoded.push('\\'),
                        b'/' => decoded.push('/'),
                        b'b' => decoded.push('\u{0008}'),
                        b'f' => decoded.push('\u{000C}'),
                        b'n' => decoded.push('\n'),
                        b'r' => decoded.push('\r'),
                        b't' => decoded.push('\t'),
                        b'u' => {
                            let code = self.hex4()?;
                            self.push_unicode(code, &mut decoded)?;
                        }
                        _ => return None,
                    }
                    segment = self.pos;
                }
                // Raw control characters are not allowed inside JSON strings.
                b if b < 0x20 => return None,
                _ => self.pos += 1,
            }
        }
    }

    fn hex4(&mut self) -> Option<u32> {
        let mut value = 0u32;
        for _ in 0..4 {
            let byte = *self.bytes.get(self.pos)?;
            let digit = match byte {
                b'0'..=b'9' => (byte - b'0') as u32,
                b'a'..=b'f' => (byte - b'a') as u32 + 10,
                b'A'..=b'F' => (byte - b'A') as u32 + 10,
                _ => return None,
            };
            value = value * 16 + digit;
            self.pos += 1;
        }
        Some(value)
    }

    /// Append a `\uXXXX` scalar, joining a valid surrogate pair.
    fn push_unicode(&mut self, code: u32, out: &mut String) -> Option<()> {
        let scalar = if (0xD800..=0xDBFF).contains(&code) {
            match self.text.get(self.pos..) {
                Some(rest) if rest.starts_with("\\u") => {}
                _ => return None,
            }
            self.pos += 2;
            let low = self.hex4()?;
            if !(0xDC00..=0xDFFF).contains(&low) {
                return None;
            }
            0x1_0000 + ((code - 0xD800) << 10) + (low - 0xDC00)
        } else if (0xDC00..=0xDFFF).contains(&code) {
            // A lone low surrogate has no Unicode scalar representation.
            return None;
        } else {
            code
        };

        out.push(char::from_u32(scalar)?);
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_split_and_decode() {
        assert_eq!(tokens(""), Vec::<String>::new());
        assert_eq!(
            tokens("/a/b"),
            vec!["a".to_string(), "b".to_string()]
        );
        assert_eq!(tokens("/~0"), vec!["~".to_string()]);
        assert_eq!(tokens("/a~1b"), vec!["a/b".to_string()]);
        assert_eq!(tokens("/~01"), vec!["~1".to_string()]);
        // `/` is one empty reference token, not the root pointer.
        assert_eq!(tokens("/"), vec![String::new()]);
        // Invalid pointers have no tokens.
        assert_eq!(tokens("a/b"), Vec::<String>::new());
    }

    #[test]
    fn escape_is_reversible() {
        assert_eq!(escape("a/b~c"), "a~1b~0c");
        let token = "a/b~c";
        assert_eq!(tokens(&format!("/{}", escape(token))), vec![token.to_string()]);
    }

    #[test]
    fn root_pointer_selects_whole_document() {
        let doc = "{\n  \"a\": [1, 2]\n}";
        assert_eq!(resolve(doc, ""), Some(doc.to_string()));
    }

    #[test]
    fn object_member() {
        assert_eq!(
            resolve(r#"{"answer": 42}"#, "/answer"),
            Some("42".to_string())
        );
    }

    #[test]
    fn nested_object() {
        assert_eq!(
            resolve(r#"{"a":{"b":{"c":"deep"}}}"#, "/a/b/c"),
            Some("\"deep\"".to_string())
        );
    }

    #[test]
    fn array_index() {
        assert_eq!(
            resolve(r#"{"items":[true,false,null]}"#, "/items/2"),
            Some("null".to_string())
        );
    }

    #[test]
    fn escaped_key() {
        assert_eq!(
            resolve(r#"{"a/b":1,"a~b":2}"#, "/a~1b"),
            Some("1".to_string())
        );
        assert_eq!(
            resolve(r#"{"a/b":1,"a~b":2}"#, "/a~0b"),
            Some("2".to_string())
        );
    }

    #[test]
    fn missing_key_is_none() {
        assert_eq!(resolve(r#"{"a":1}"#, "/b"), None);
    }

    #[test]
    fn index_out_of_range_is_none() {
        assert_eq!(resolve(r#"{"a":[1]}"#, "/a/1"), None);
        assert_eq!(resolve(r#"{"a":[1]}"#, "/a/-"), None);
        assert_eq!(resolve(r#"{"a":[1]}"#, "/a/01"), None);
    }

    #[test]
    fn get_string_unescapes() {
        let doc = r#"{"s":"line\nquote:\" tab:\t unicode:\u0041"}"#;
        assert_eq!(
            get_string(doc, "/s"),
            Some("line\nquote:\" tab:\t unicode:A".to_string())
        );
        // Non-strings are not silently stringified.
        assert_eq!(get_string(r#"{"n":1}"#, "/n"), None);
    }

    #[test]
    fn get_string_joins_surrogate_pairs() {
        assert_eq!(
            get_string(r#"{"s":"\uD83D\uDE00"}"#, "/s"),
            Some("😀".to_string())
        );
    }

    #[test]
    fn malformed_json_is_none() {
        assert_eq!(resolve(r#"{"a":}"#, "/a"), None);
        assert_eq!(resolve(r#"{"a":1"#, "/a"), None);
        assert_eq!(resolve(r#"{"a":1} trailing"#, "/a"), None);
        assert_eq!(resolve(r#"{"a":01}"#, "/a"), None);
        assert_eq!(get_string(r#"{"a":"unterminated}"#, "/a"), None);
    }
}
