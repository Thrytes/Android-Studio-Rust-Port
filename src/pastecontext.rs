//! Paste-from-another-language support for Java string literals.
//!
//! Clipboard text cannot be dropped into a Java literal verbatim: a literal may
//! not span lines and the characters `"`, `\`, newline and tab would terminate
//! or corrupt it. [`paste`] escapes the clipboard and emits one literal per
//! clipboard line joined with `+`, while [`decode`] reconstructs the value so the
//! editor can prove the paste matches the clipboard.

/// Escape the characters that would terminate or corrupt a Java string literal.
///
/// Everything else is legal inside a literal, so it is left untouched.
pub fn escape_for_java(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            other => out.push(other),
        }
    }
    out
}

/// Undo [`escape_for_java`].
///
/// Unknown escapes are kept verbatim (backslash included) so decoding never
/// silently loses characters that were pasted from another language.
pub fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                // Not one of our escapes: preserve it exactly as it came in.
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Paste `clipboard` into an existing literal body, returning Java source.
///
/// `existing` is literal content without the surrounding quotes, so it is
/// emitted as-is. Each clipboard line becomes its own literal because Java
/// literals cannot contain a raw newline; the lines are joined with `+`.
/// An empty clipboard simply re-quotes the existing content.
pub fn paste(existing: &str, clipboard: &str) -> String {
    if clipboard.is_empty() {
        return format!("\"{}\"", existing);
    }

    let lines: Vec<&str> = clipboard.split('\n').collect();
    let last = lines.len() - 1;
    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            out.push_str(" +\n");
        }
        out.push('"');
        if i == 0 {
            out.push_str(existing);
        }
        out.push_str(&escape_for_java(line));
        if i != last {
            // Keep the newline inside the literal so the joined value is exact.
            out.push_str("\\n");
        }
        out.push('"');
    }
    out
}

/// Collect the raw contents of every quoted literal in `pasted`.
///
/// Escapes are copied through untouched: skipping the character after a
/// backslash stops an escaped quote from being mistaken for the closing quote.
fn literal_contents(pasted: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quote = false;
    let mut chars = pasted.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                if in_quote {
                    parts.push(std::mem::take(&mut current));
                }
                in_quote = !in_quote;
            }
            '\\' if in_quote => {
                current.push('\\');
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            _ if in_quote => current.push(ch),
            _ => {}
        }
    }
    parts
}

/// Rebuild the pasted value: concatenate the literals, then unescape them.
pub fn decode(pasted: &str) -> String {
    unescape(&literal_contents(pasted).concat())
}

/// Whether `pasted` decodes back to `existing` followed by `clipboard`.
pub fn preserves(existing: &str, clipboard: &str, pasted: &str) -> bool {
    decode(pasted) == format!("{}{}", existing, clipboard)
}

/// Short human-readable description of a paste, e.g. `2 literal(s), 12 char(s)`.
pub fn summary(pasted: &str) -> String {
    let literals = literal_contents(pasted).len();
    let chars = decode(pasted).chars().count();
    format!("{} literal(s), {} char(s)", literals, chars)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_specials() {
        assert_eq!(
            escape_for_java("a\nb\tc\"d\\e"),
            "a\\nb\\tc\\\"d\\\\e"
        );
    }

    #[test]
    fn unescape_inverts_escape() {
        let original = "line\nnext\tcol \"quoted\" back\\slash";
        assert_eq!(unescape(&escape_for_java(original)), original);
    }

    #[test]
    fn paste_one_line() {
        assert_eq!(paste("", "hello"), "\"hello\"");
    }

    #[test]
    fn paste_two_lines_joined_with_plus() {
        assert_eq!(paste("", "first\nsecond"), "\"first\\n\" +\n\"second\"");
    }

    #[test]
    fn paste_empty_clipboard() {
        assert_eq!(paste("kept", ""), "\"kept\"");
    }

    #[test]
    fn existing_content_kept() {
        assert_eq!(paste("prefix ", "next"), "\"prefix next\"");
    }

    #[test]
    fn decode_roundtrip() {
        let clipboard = "alpha\nbeta\t\"gamma\"\\";
        assert_eq!(decode(&paste("", clipboard)), clipboard);
    }

    #[test]
    fn preserves_true() {
        let clipboard = "one\ntwo";
        let pasted = paste("head:", clipboard);
        assert!(preserves("head:", clipboard, &pasted));
    }

    #[test]
    fn summary_counts_literals_and_chars() {
        assert_eq!(
            summary(&paste("", "first\nsecond")),
            "2 literal(s), 12 char(s)"
        );
    }

    #[test]
    fn unescape_unknown_kept() {
        assert_eq!(unescape("a\\qb"), "a\\qb");
    }
}
