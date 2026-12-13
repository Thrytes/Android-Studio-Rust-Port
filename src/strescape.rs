//! Android string-resource escaping.
//!
//! Values in `strings.xml` are not raw text: AAPT2 parses apostrophes and
//! double quotes as syntax unless they are backslash-escaped, and a leading
//! `@` or `?` is read as a resource reference. These helpers apply exactly
//! those rules so a value can be inserted into a string literal and read back
//! unchanged.

/// Escape a value for use inside an Android string resource.
///
/// Only the characters AAPT2 treats specially are touched: apostrophes and
/// double quotes anywhere, and a resource-reference sigil in the first
/// position. Newlines stay literal - Android resources accept them as-is.
pub fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for (index, ch) in value.chars().enumerate() {
        match ch {
            '\'' => out.push_str("\\'"),
            '"' => out.push_str("\\\""),
            // Only a LEADING @ or ? means "resource reference"; one in the
            // middle of the text is ordinary content.
            '@' | '?' if index == 0 => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out
}

/// Undo [`escape`]: drop the backslash in front of an escapable character.
///
/// Unrecognised backslash sequences (Windows paths, regexes) are kept as-is,
/// so values that never contained a real escape survive the round trip.
pub fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some(next) if matches!(next, '\'' | '"' | '@' | '?') => out.push(next),
                // Not one of our escapes: keep the backslash and the char.
                Some(next) => {
                    out.push('\\');
                    out.push(next);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Escape the three characters that are illegal in XML text.
pub fn xml_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

/// Wrap a value in double quotes when Android would otherwise trim it or read
/// it as a reference: surrounding whitespace, or a leading `@`/`?`.
pub fn quote(value: &str) -> String {
    let needs_quotes = value.starts_with('@')
        || value.starts_with('?')
        || value.starts_with(char::is_whitespace)
        || value.ends_with(char::is_whitespace);
    if needs_quotes {
        format!("\"{value}\"")
    } else {
        value.to_string()
    }
}

/// Whether escaping and unescaping returns the original value.
pub fn roundtrip(value: &str) -> bool {
    unescape(&escape(value)) == value
}

/// One-line report for the resource editor: the escaped text and its length
/// in characters.
pub fn summary(value: &str) -> String {
    let escaped = escape(value);
    format!("escaped: {escaped} ({} char(s))", escaped.chars().count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_apostrophe() {
        assert_eq!(escape("it's"), "it\\'s");
    }

    #[test]
    fn escape_quote() {
        assert_eq!(escape("say \"hi\""), "say \\\"hi\\\"");
    }

    #[test]
    fn escape_leading_at() {
        assert_eq!(escape("@string/name"), "\\@string/name");
        assert_eq!(escape("?attr/color"), "\\?attr/color");
    }

    #[test]
    fn escape_normal() {
        // Newlines and interior @ are kept: neither is special there.
        assert_eq!(escape("Hello\nWorld @ home"), "Hello\nWorld @ home");
    }

    #[test]
    fn unescape_roundtrip() {
        assert_eq!(unescape("it\\'s"), "it's");
        assert_eq!(unescape("say \\\"hi\\\""), "say \"hi\"");
        assert_eq!(unescape("\\@id"), "@id");
    }

    #[test]
    fn xml_escape_text() {
        assert_eq!(xml_escape("a & b < c > d"), "a &amp; b &lt; c &gt; d");
    }

    #[test]
    fn quote_padded() {
        assert_eq!(quote("  hi  "), "\"  hi  \"");
        assert_eq!(quote("@id"), "\"@id\"");
    }

    #[test]
    fn quote_plain() {
        assert_eq!(quote("hi"), "hi");
    }

    #[test]
    fn roundtrip_true() {
        assert!(roundtrip("it's a \"test\" @ home"));
    }

    #[test]
    fn summary_line() {
        assert_eq!(summary("'hi'"), "escaped: \\'hi\\' (6 char(s))");
    }

    #[test]
    fn empty() {
        assert_eq!(escape(""), "");
        assert_eq!(unescape(""), "");
        assert_eq!(xml_escape(""), "");
        assert_eq!(quote(""), "");
        assert!(roundtrip(""));
        assert_eq!(summary(""), "escaped:  (0 char(s))");
    }
}
