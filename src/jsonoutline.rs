//! Outline extraction for the Structure tool window of `.json` files.
//!
//! The scan is deliberately forgiving: half-written or malformed JSON still
//! produces the items found so far, because the Structure view should stay
//! useful while the user is typing.

/// One row in the Structure view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
    /// Text shown in the tree: a key name, or `[index]` for an array element.
    pub label: String,
    /// 1-based line where the item starts.
    pub line: usize,
    /// Nesting level; 0 is a top-level entry.
    pub depth: usize,
}

/// Build the outline for a JSON document.
///
/// Every object key becomes an item, and every object that is an element of
/// an array gets a synthetic `[index]` item so arrays of objects stay
/// navigable.
pub fn items(text: &str) -> Vec<OutlineItem> {
    let tokens = tokenize(text);
    let mut out = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();

    for (index, token) in tokens.iter().enumerate() {
        match &token.kind {
            TokenKind::Str(value) => {
                // Only a string directly before `:` is a key. Any other
                // string is a value and may occupy an array slot.
                if is_key(&tokens, index) {
                    let depth = stack.last().map_or(0, |frame| frame.depth);
                    out.push(OutlineItem {
                        label: value.clone(),
                        line: token.line,
                        depth,
                    });
                } else {
                    count_array_element(&mut stack);
                }
            }
            TokenKind::Scalar => count_array_element(&mut stack),
            TokenKind::Punct('{') => open_container(&mut stack, &mut out, true, token.line),
            TokenKind::Punct('[') => open_container(&mut stack, &mut out, false, token.line),
            // Popping whatever is open keeps mismatched closers harmless.
            TokenKind::Punct('}') | TokenKind::Punct(']') => {
                stack.pop();
            }
            TokenKind::Punct(_) => {}
        }
    }

    out
}

/// A lexical token plus the line it starts on.
struct Token {
    kind: TokenKind,
    line: usize,
}

enum TokenKind {
    /// String contents with the quotes removed and escapes decoded.
    Str(String),
    /// One of `{`, `}`, `[`, `]`, `:` or `,`.
    Punct(char),
    /// Number, `true`, `false`, `null`, or unreadable junk.
    Scalar,
}

/// One open `{` or `[`.
struct Frame {
    is_array: bool,
    /// Outline depth of entries directly inside this container.
    depth: usize,
    /// Next element index; only meaningful for arrays.
    next_index: usize,
}

fn is_key(tokens: &[Token], index: usize) -> bool {
    match tokens.get(index + 1) {
        Some(next) => matches!(&next.kind, TokenKind::Punct(':')),
        None => false,
    }
}

/// Advance the element counter when a value starts inside an array.
fn count_array_element(stack: &mut [Frame]) {
    if let Some(frame) = stack.last_mut() {
        if frame.is_array {
            frame.next_index += 1;
        }
    }
}

/// Push a newly opened `{` or `[`.
///
/// An object that is an array element also emits its `[index]` row. The index
/// counts every element, not just objects, so labels match the real position
/// even when earlier elements are scalars.
fn open_container(
    stack: &mut Vec<Frame>,
    out: &mut Vec<OutlineItem>,
    is_object: bool,
    line: usize,
) {
    let depth = match stack.last_mut() {
        Some(parent) if parent.is_array => {
            let index = parent.next_index;
            parent.next_index += 1;
            if is_object {
                out.push(OutlineItem {
                    label: format!("[{index}]"),
                    line,
                    depth: parent.depth,
                });
            }
            parent.depth + 1
        }
        // A container used as a value sits one level below the key holding it.
        Some(parent) => parent.depth + 1,
        None => 0,
    };
    stack.push(Frame {
        is_array: !is_object,
        depth,
        next_index: 0,
    });
}

/// Split the document into tokens.
///
/// Only structure matters for the outline, so numbers and literals collapse
/// into a single `Scalar` token.
fn tokenize(text: &str) -> Vec<Token> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    let mut line = 1;

    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                line += 1;
                i += 1;
            }
            b' ' | b'\t' | b'\r' => i += 1,
            b'"' => {
                let start_line = line;
                let (value, next, newlines) = scan_string(text, i + 1);
                line += newlines;
                tokens.push(Token {
                    kind: TokenKind::Str(value),
                    line: start_line,
                });
                i = next;
            }
            b'{' | b'}' | b'[' | b']' | b':' | b',' => {
                tokens.push(Token {
                    kind: TokenKind::Punct(bytes[i] as char),
                    line,
                });
                i += 1;
            }
            _ => {
                let start_line = line;
                // Stop at the next structural byte. The first byte is never a
                // delimiter here, so the loop always makes progress.
                while i < bytes.len() && !is_delimiter(bytes[i]) {
                    i += 1;
                }
                tokens.push(Token {
                    kind: TokenKind::Scalar,
                    line: start_line,
                });
            }
        }
    }

    tokens
}

fn is_delimiter(byte: u8) -> bool {
    byte.is_ascii_whitespace()
        || matches!(byte, b'{' | b'}' | b'[' | b']' | b':' | b',' | b'"')
}

/// Read a string body starting just after the opening quote.
///
/// Returns the decoded contents, the byte offset after the closing quote, and
/// the number of newlines crossed (malformed strings can contain raw ones).
fn scan_string(text: &str, start: usize) -> (String, usize, usize) {
    let mut raw = String::new();
    let mut newlines = 0;
    let mut escaped = false;

    for (offset, ch) in text[start..].char_indices() {
        let position = start + offset;
        if escaped {
            escaped = false;
            if ch == '\n' {
                newlines += 1;
            }
            raw.push(ch);
            continue;
        }
        match ch {
            '"' => return (unescape(&raw), position + 1, newlines),
            '\\' => {
                escaped = true;
                raw.push(ch);
            }
            '\n' => {
                newlines += 1;
                raw.push(ch);
            }
            _ => raw.push(ch),
        }
    }

    // Unclosed string: the rest of the document is its body.
    (unescape(&raw), text.len(), newlines)
}

/// Resolve JSON escapes for display. Unknown escapes stay visible verbatim.
fn unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some('/') => out.push('/'),
            Some('b') => out.push('\u{0008}'),
            Some('f') => out.push('\u{000C}'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('u') => push_unicode_escape(&mut out, &mut chars),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Decode `\uXXXX`; invalid code points are dropped rather than panicking.
fn push_unicode_escape(out: &mut String, chars: &mut std::str::Chars<'_>) {
    let mut code = 0u32;
    for _ in 0..4 {
        let digit = match chars.next().and_then(|ch| ch.to_digit(16)) {
            Some(digit) => digit,
            None => return,
        };
        code = code * 16 + digit;
    }
    if let Some(ch) = char::from_u32(code) {
        out.push(ch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label_list(found: &[OutlineItem]) -> Vec<&str> {
        found.iter().map(|item| item.label.as_str()).collect()
    }

    #[test]
    fn flat_object() {
        let found = items("{\n  \"a\": 1,\n  \"b\": \"two\"\n}");
        assert_eq!(label_list(&found), ["a", "b"]);
        assert_eq!(found[0].line, 2);
        assert_eq!(found[1].line, 3);
        assert_eq!(found[0].depth, 0);
        assert_eq!(found[1].depth, 0);
    }

    #[test]
    fn nested_objects_and_arrays_of_objects() {
        let text = "{\n  \"outer\": {\n    \"inner\": 1\n  },\n  \"list\": [\n    {\"x\": 1},\n    {\"y\": 2}\n  ]\n}";
        let found = items(text);
        assert_eq!(
            label_list(&found),
            ["outer", "inner", "list", "[0]", "x", "[1]", "y"]
        );
        // Index rows sit one level below the key that holds the array.
        assert_eq!(found[3].depth, 1);
        assert_eq!(found[4].depth, 2);
        assert_eq!(found[5].depth, 1);
        assert_eq!(found[6].depth, 2);
        assert_eq!(found[3].line, 6);
        assert_eq!(found[5].line, 7);
    }

    #[test]
    fn string_values_hide_structure_characters() {
        let text = "{\"key\": \"value with { and : and \\\" quote\", \"a\\\"b\": 2}";
        let found = items(text);
        assert_eq!(label_list(&found), ["key", "a\"b"]);
    }

    #[test]
    fn empty_object() {
        assert!(items("{}").is_empty());
        assert!(items("  ").is_empty());
    }

    #[test]
    fn malformed_input_returns_partial_outline() {
        let found = items("{\n  \"a\": {\n    \"b\": 1");
        assert_eq!(label_list(&found), ["a", "b"]);
    }
}
