//! HTML entity encoding, decoding and tag stripping.
//!
//! The editor shows generated HTML (previews, build reports, exported docs) and
//! sometimes needs the plain text behind it, or needs to put plain text safely
//! into HTML. This module is the single place for that conversion.
//!
//! Deliberately small and std-only: it covers the five characters that matter
//! in HTML text/attributes, the handful of named entities the app actually
//! emits, and decimal/hex character references. It is not a full HTML parser -
//! unknown entities stay literal instead of being guessed at.

/// Longest entity body (`&` ... `;` content) we are willing to look at.
///
/// Bounds work on a stray `&` followed by a far-away `;`: the scan is cheap but
/// an arbitrary-length numeric reference would parse into nothing useful.
const MAX_ENTITY_LEN: usize = 32;

/// Escape the characters that are special in HTML text and attributes.
///
/// `'` becomes `&#39;` rather than `&apos;` because `&apos;` is not defined in
/// HTML 4 and older renderers show it literally.
pub fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// Decode named and numeric character references, one pass left to right.
///
/// One pass means `&amp;lt;` becomes `&lt;`, not `<`: the text was escaped
/// once, so it is decoded once. Invalid references (`&copy;`, `&#;`,
/// out-of-range code points) are kept exactly as written.
pub fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if ch != '&' {
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }
        // `&` is one byte, so a successful match always advances past it.
        match entity_at(rest) {
            Some((decoded, consumed)) => {
                out.push(decoded);
                index += consumed;
            }
            None => {
                out.push('&');
                index += 1;
            }
        }
    }
    out
}

/// Remove tags, decode entities and collapse whitespace.
///
/// Tags are removed before decoding so an entity inside an attribute
/// (`title="a &gt; b"`) disappears with the attribute instead of leaking into
/// the text. Whitespace is collapsed afterwards so decoded text wraps the way
/// a browser would display it.
pub fn strip_tags(html: &str) -> String {
    let without_tags = remove_tags(html);
    let decoded = decode(&without_tags);
    collapse_whitespace(&decoded)
}

/// Return the decoded character and the bytes consumed, for text starting
/// with `&`.
fn entity_at(text: &str) -> Option<(char, usize)> {
    let semi = text.find(';')?;
    // semi == 0 would mean an empty body; semi == 1 is `&;`.
    if !(2..=MAX_ENTITY_LEN).contains(&semi) {
        return None;
    }
    let body = &text[1..semi];
    let decoded = if let Some(number) = body.strip_prefix('#') {
        let code = if let Some(hex) = number.strip_prefix('x').or_else(|| number.strip_prefix('X')) {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            number.parse::<u32>().ok()?
        };
        // Rejects surrogates and anything past U+10FFFF.
        char::from_u32(code)?
    } else {
        match body {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            "nbsp" => '\u{a0}',
            _ => return None,
        }
    };
    Some((decoded, semi + 1))
}

/// Drop `<...>` spans, honouring quotes so `title="a > b"` does not end the
/// tag early.
fn remove_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut chars = html.chars();
    while let Some(ch) = chars.next() {
        if ch != '<' {
            out.push(ch);
            continue;
        }
        // Buffer the candidate tag: if it never closes, it was not a tag and
        // must be emitted as text rather than silently swallowing the tail.
        let mut tag = String::new();
        let mut quote: Option<char> = None;
        let mut closed = false;
        for c in chars.by_ref() {
            tag.push(c);
            match quote {
                Some(q) if c == q => quote = None,
                Some(_) => {}
                None if c == '"' || c == '\'' => quote = Some(c),
                None if c == '>' => {
                    closed = true;
                    break;
                }
                None => {}
            }
        }
        if !closed {
            out.push('<');
            out.push_str(&tag);
        }
    }
    out
}

/// Collapse runs of HTML whitespace to one space and trim the ends.
///
/// Only ASCII whitespace counts. `&nbsp;` decodes to U+00A0 and must survive:
/// its whole purpose is a space that does not collapse.
fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for ch in text.chars() {
        if matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0c') {
            // Leading whitespace is dropped because nothing is pending yet.
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_all_five_special_characters() {
        assert_eq!(encode("&<>\"'"), "&amp;&lt;&gt;&quot;&#39;");
        assert_eq!(encode("plain"), "plain");
    }

    #[test]
    fn decodes_named_entities() {
        assert_eq!(
            decode("&amp;&lt;&gt;&quot;&apos;&nbsp;"),
            "&<>\"'\u{a0}"
        );
    }

    #[test]
    fn decodes_numeric_and_hex_references() {
        assert_eq!(decode("&#65;&#x42;&#X43;"), "ABC");
        // Surrogate, out of range and overflow stay literal.
        assert_eq!(
            decode("&#xD800;&#x110000;&#99999999999999999999;"),
            "&#xD800;&#x110000;&#99999999999999999999;"
        );
    }

    #[test]
    fn unknown_or_unterminated_entities_stay_literal() {
        assert_eq!(decode("&copy; &amp &#; &"), "&copy; &amp &#; &");
    }

    #[test]
    fn encode_decode_round_trips() {
        let original = "a & b < c > d \"e\" 'f' \u{a0}";
        assert_eq!(decode(&encode(original)), original);
    }

    #[test]
    fn strips_tags_with_quoted_gt_and_nesting() {
        let html = "<div title=\"a > b\" data-x='c>d'>Hello <b>bold &amp; brave</b><br/></div>";
        assert_eq!(strip_tags(html), "Hello bold & brave");
    }

    #[test]
    fn strip_tags_collapses_whitespace_and_trims() {
        assert_eq!(
            strip_tags("  <p>\n  one \t two </p>\n <p>three</p> "),
            "one two three"
        );
    }

    #[test]
    fn strip_tags_keeps_unterminated_tag_as_text() {
        assert_eq!(strip_tags("a < b"), "a < b");
        assert_eq!(strip_tags("<"), "<");
    }

    #[test]
    fn strip_tags_preserves_nbsp() {
        assert_eq!(strip_tags("a&nbsp;b"), "a\u{a0}b");
    }
}
