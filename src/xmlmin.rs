//! Small, dependency-free XML clean-up helpers.
//!
//! Android resource and manifest files are edited as text, so these helpers
//! deliberately avoid a full parser: they split the document into text,
//! markup, comments and CDATA, then rebuild only the parts the caller asked to
//! change. Markup is copied byte for byte, which keeps attribute quoting and
//! namespace prefixes exactly as the user wrote them. Malformed input is
//! treated as text instead of being rejected, so a buffer that is halfway
//! through an edit can never make these functions panic.

/// What a token means for the three transformations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Character data between markup.
    Text,
    /// A tag, XML declaration, processing instruction or DOCTYPE.
    Markup,
    /// `<!-- ... -->`.
    Comment,
    /// `<![CDATA[ ... ]]>`.
    Cdata,
}

#[derive(Clone, Copy, Debug)]
struct Token<'a> {
    kind: Kind,
    /// Exact source text. Transformations never rewrite markup.
    raw: &'a str,
}

/// Remove indentation and trim text nodes.
///
/// Attributes, declarations, comments and CDATA sections are copied exactly.
/// Whitespace inside a text node is kept: only its ends are trimmed, because
/// `Hello   world` is meaningful resource text.
pub fn minify(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());

    for token in tokenize(xml) {
        match token.kind {
            Kind::Text => {
                let text = token.raw.trim();
                if !text.is_empty() {
                    out.push_str(text);
                }
            }
            Kind::Markup | Kind::Comment | Kind::Cdata => out.push_str(token.raw),
        }
    }

    out
}

/// Remove comment blocks, including comments that span several lines.
///
/// Only real comments are removed: `<!--` inside CDATA or an attribute value
/// belongs to the surrounding token and stays untouched. An unterminated
/// comment is malformed text, so it is preserved rather than guessed at.
pub fn strip_comments(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());

    for token in tokenize(xml) {
        if token.kind != Kind::Comment {
            out.push_str(token.raw);
        }
    }

    out
}

/// Extract character data from a document, with markup removed.
///
/// Ordinary text is trimmed and runs of whitespace collapse to one space.
/// Comments are dropped. CDATA markers are dropped too, but the body between
/// them is copied verbatim: it is opaque character data, so whitespace and
/// tag-like text inside it must not be normalized or parsed.
pub fn text_content(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut pending_space = false;

    for token in tokenize(xml) {
        match token.kind {
            Kind::Text => append_text(&mut out, &mut pending_space, token.raw),
            Kind::Cdata => {
                let body = cdata_body(token.raw);
                if body.is_empty() {
                    // Keep a pending separator for the text after an empty
                    // section; there was no character data to consume it.
                    continue;
                }
                // A collapsed space before the section is still meaningful,
                // unless the raw body already starts with whitespace.
                if pending_space
                    && !out.is_empty()
                    && !ends_with_whitespace(&out)
                    && !starts_with_whitespace(body)
                {
                    out.push(' ');
                }
                pending_space = false;
                out.push_str(body);
            }
            Kind::Comment | Kind::Markup => {}
        }
    }

    out
}

/// Split a document into text, markup, comments and CDATA.
///
/// A construct that never terminates is emitted as text for the rest of the
/// input. That keeps every byte visible to callers and, more importantly,
/// keeps the scan total on an unfinished editor buffer.
fn tokenize(xml: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut pos = 0;

    while pos < xml.len() {
        let rest = &xml[pos..];

        if !rest.starts_with('<') {
            let end = rest.find('<').map_or(xml.len(), |offset| pos + offset);
            tokens.push(Token {
                kind: Kind::Text,
                raw: &xml[pos..end],
            });
            pos = end;
            continue;
        }

        let (kind, end) = if rest.starts_with("<!--") {
            match rest.find("-->") {
                Some(offset) => (Kind::Comment, offset + 3),
                None => (Kind::Text, rest.len()),
            }
        } else if rest.starts_with("<![CDATA[") {
            match rest.find("]]>") {
                Some(offset) => (Kind::Cdata, offset + 3),
                None => (Kind::Text, rest.len()),
            }
        } else if rest.starts_with("<?") {
            match rest.find("?>") {
                Some(offset) => (Kind::Markup, offset + 2),
                None => (Kind::Text, rest.len()),
            }
        } else if rest.starts_with("<!") {
            match find_doctype_end(rest) {
                Some(end) => (Kind::Markup, end),
                None => (Kind::Text, rest.len()),
            }
        } else {
            match find_tag_end(rest) {
                Some(end) => (Kind::Markup, end),
                None => (Kind::Text, rest.len()),
            }
        };

        // Every terminated construct starts with `<`, so `end` is positive.
        // Keep the loop total anyway if a future branch ever returns zero.
        if end == 0 {
            tokens.push(Token {
                kind: Kind::Text,
                raw: &rest[..1],
            });
            pos += 1;
            continue;
        }

        tokens.push(Token {
            kind,
            raw: &rest[..end],
        });
        pos += end;
    }

    tokens
}

/// Find the closing `>` of a tag, ignoring `>` inside quoted attributes.
fn find_tag_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote = None;

    for (index, &byte) in bytes.iter().enumerate().skip(1) {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'>' => return Some(index + 1),
                _ => {}
            },
        }
    }

    None
}

/// Find the end of `<!...>`, allowing a DOCTYPE internal subset to contain `>`.
fn find_doctype_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote = None;
    let mut brackets = 0usize;

    for (index, &byte) in bytes.iter().enumerate().skip(2) {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'[' => brackets = brackets.saturating_add(1),
                b']' => brackets = brackets.saturating_sub(1),
                b'>' if brackets == 0 => return Some(index + 1),
                _ => {}
            },
        }
    }

    None
}

/// Append ordinary character data, collapsing whitespace across calls.
///
/// `pending_space` carries a separator across markup: `Hello <b>world</b>`
/// keeps the space even though the tag between the two text nodes is dropped.
fn append_text(out: &mut String, pending_space: &mut bool, text: &str) {
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() {
                *pending_space = true;
            }
            continue;
        }

        if *pending_space {
            if !ends_with_whitespace(out) {
                out.push(' ');
            }
            *pending_space = false;
        }
        out.push(ch);
    }
}

/// Inner text of a CDATA token, without its `<![CDATA[` and `]]>` markers.
fn cdata_body(raw: &str) -> &str {
    raw.strip_prefix("<![CDATA[")
        .and_then(|body| body.strip_suffix("]]>"))
        .unwrap_or(raw)
}

fn starts_with_whitespace(text: &str) -> bool {
    text.chars().next().map_or(false, char::is_whitespace)
}

fn ends_with_whitespace(text: &str) -> bool {
    text.chars().next_back().map_or(false, char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minifies_a_pretty_printed_document() {
        let input = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
                     <resources>\n\
                     \x20   <string name=\"app_name\">  My   App  </string>\n\
                     \x20   <item name=\"x\" />\n\
                     </resources>\n";
        let expected = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
                        <resources>\
                        <string name=\"app_name\">My   App</string>\
                        <item name=\"x\" />\
                        </resources>";
        assert_eq!(minify(input), expected);
    }

    #[test]
    fn minify_keeps_meaningful_spaces_inside_text() {
        assert_eq!(
            minify("<p>  Hello   world  </p>"),
            "<p>Hello   world</p>"
        );
    }

    #[test]
    fn minify_preserves_declaration_comments_and_cdata() {
        let input = "<?xml version=\"1.0\"?>\n\
                     <root>\n\
                     \x20 <!-- keep  this -->\n\
                     \x20 <![CDATA[ <b>raw</b>\n  text ]]>\n\
                     </root>";
        let expected = "<?xml version=\"1.0\"?>\
                        <root>\
                        <!-- keep  this -->\
                        <![CDATA[ <b>raw</b>\n  text ]]>\
                        </root>";
        assert_eq!(minify(input), expected);
    }

    #[test]
    fn minify_does_not_rewrite_attributes() {
        let input = "<a title=\"x > y\" data-x='keep  spacing'>  z  </a>";
        assert_eq!(
            minify(input),
            "<a title=\"x > y\" data-x='keep  spacing'>z</a>"
        );
    }

    #[test]
    fn strip_comments_removes_single_and_multi_line_blocks() {
        let input = "<root>\n  <!-- one\n     two -->\n  <a><!-- inline --></a>\n</root>";
        assert_eq!(strip_comments(input), "<root>\n  \n  <a></a>\n</root>");
    }

    #[test]
    fn strip_comments_leaves_cdata_and_attribute_text_alone() {
        let input =
            "<root attr=\"<!-- not a comment -->\"><![CDATA[<!-- raw -->]]></root>";
        assert_eq!(strip_comments(input), input);
    }

    #[test]
    fn text_content_walks_nested_xml() {
        let input = "<root>\n  <p>Hello <b>world</b>!</p>\n  <p>Second</p>\n</root>";
        assert_eq!(text_content(input), "Hello world! Second");
    }

    #[test]
    fn text_content_keeps_cdata_body_raw() {
        let input = "<root>Hello <![CDATA[<b>raw</b> &  text]]> world</root>";
        assert_eq!(text_content(input), "Hello <b>raw</b> &  text world");
    }

    #[test]
    fn malformed_input_does_not_panic() {
        let cases = [
            "",
            "<root>",
            "<root><child></root>",
            "<!-- no end",
            "<![CDATA[ no end",
            "<?xml version=\"1.0\"",
            "<a b='x>",
            "plain < text",
            "</orphan>",
        ];

        for input in cases {
            let _ = minify(input);
            let _ = strip_comments(input);
            let _ = text_content(input);
        }

        // An unfinished comment is not a block yet, so stripping keeps it.
        assert_eq!(strip_comments("<!-- no end"), "<!-- no end");
    }
}
