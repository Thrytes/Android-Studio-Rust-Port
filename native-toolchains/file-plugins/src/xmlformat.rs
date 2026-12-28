//! Local XML formatting for the editor's Reformat Code command.
//!
//! Android resource and manifest files are ordinary XML, so a small token
//! scanner is enough: tags, comments, CDATA, declarations and DOCTYPE text are
//! copied verbatim, while whitespace between tokens is rebuilt as four-space
//! indentation. A malformed document is returned untouched (apart from trailing
//! whitespace) so Reformat Code can never corrupt a buffer that is still being
//! edited.

const INDENT: &str = "    ";

/// Format an XML document with four-space indentation.
///
/// The input is returned trimmed of trailing whitespace when it cannot be
/// tokenized or when its tags do not balance.
pub fn format(text: &str) -> String {
    let Some(tokens) = tokenize(text) else {
        return text.trim_end().to_string();
    };
    if !is_balanced(&tokens) {
        return text.trim_end().to_string();
    }

    let canonical = render(&tokens);
    // Preserve the final line break of an already canonical document, but do
    // not carry stray whitespace from a messy buffer into the result.
    if text == canonical {
        canonical
    } else if !canonical.is_empty()
        && (text.strip_suffix("\r\n") == Some(canonical.as_str())
            || text.strip_suffix('\n') == Some(canonical.as_str()))
    {
        format!("{canonical}\n")
    } else {
        canonical
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    ProcessingInstruction,
    Comment,
    Cdata,
    Doctype,
    Open,
    Close,
    Empty,
    Text,
}

#[derive(Clone, Copy, Debug)]
struct Token<'a> {
    kind: Kind,
    /// The exact source text of this token, never rewritten.
    raw: &'a str,
    /// Element name for open, close and empty tags; empty otherwise.
    name: &'a str,
}

/// Split the document into tags, text and verbatim XML constructs.
///
/// Returns `None` as soon as a construct is unterminated or a tag is not
/// recognizable; callers then leave the document alone.
fn tokenize(text: &str) -> Option<Vec<Token<'_>>> {
    let mut tokens = Vec::new();
    let mut pos = 0;

    while pos < text.len() {
        if !text[pos..].starts_with('<') {
            let end = text[pos..]
                .find('<')
                .map_or(text.len(), |offset| pos + offset);
            tokens.push(Token {
                kind: Kind::Text,
                raw: &text[pos..end],
                name: "",
            });
            pos = end;
            continue;
        }

        let rest = &text[pos..];
        let (kind, end, name) = if rest.starts_with("<!--") {
            (Kind::Comment, rest.find("-->")? + 3, "")
        } else if rest.starts_with("<![CDATA[") {
            (Kind::Cdata, rest.find("]]>")? + 3, "")
        } else if rest.starts_with("<?") {
            (Kind::ProcessingInstruction, rest.find("?>")? + 2, "")
        } else if rest.starts_with("<!") {
            (Kind::Doctype, find_doctype_end(rest)?, "")
        } else if rest.starts_with("</") {
            let end = find_tag_end(rest)?;
            let raw = &rest[..end];
            (Kind::Close, end, close_tag_name(raw)?)
        } else {
            let end = find_tag_end(rest)?;
            let raw = &rest[..end];
            let kind = if is_self_closing(raw) {
                Kind::Empty
            } else {
                Kind::Open
            };
            (kind, end, open_tag_name(raw)?)
        };

        tokens.push(Token {
            kind,
            raw: &rest[..end],
            name,
        });
        pos += end;
    }

    Some(tokens)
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
                b'[' => brackets += 1,
                b']' => brackets = brackets.saturating_sub(1),
                b'>' if brackets == 0 => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

/// Read the element name from `<name ...>` or `<name .../>`.
fn open_tag_name(raw: &str) -> Option<&str> {
    let body = raw.strip_prefix('<')?.strip_suffix('>')?;
    let end = body
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(body.len());
    let name = &body[..end];
    is_valid_name(name).then_some(name)
}

/// Read the element name from `</name>`; nothing but whitespace may follow it.
fn close_tag_name(raw: &str) -> Option<&str> {
    let body = raw.strip_prefix("</")?.strip_suffix('>')?;
    let end = body
        .find(|c: char| c.is_whitespace() || c == '>')
        .unwrap_or(body.len());
    let name = &body[..end];
    if !is_valid_name(name) || !body[end..].trim().is_empty() {
        return None;
    }
    Some(name)
}

/// Conservative XML name check: enough to reject stray `<` text, not a full
/// Unicode NameStartChar table.
fn is_valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let starts_ok = first.is_alphabetic() || first == '_' || first == ':' || !first.is_ascii();
    starts_ok
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':') || !c.is_ascii())
}

/// A tag is self-closing when its last non-space character before `>` is `/`.
fn is_self_closing(raw: &str) -> bool {
    raw.strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
        .map(|body| body.trim_end().ends_with('/'))
        .unwrap_or(false)
}

/// Check nesting before rendering; malformed input must be left for the user.
fn is_balanced(tokens: &[Token<'_>]) -> bool {
    let mut stack: Vec<&str> = Vec::new();

    for token in tokens {
        match token.kind {
            Kind::Open => stack.push(token.name),
            Kind::Close => {
                if stack.pop() != Some(token.name) {
                    return false;
                }
            }
            Kind::Text => {
                // Text outside an element is only legal when it is whitespace.
                if stack.is_empty() && !token.raw.trim().is_empty() {
                    return false;
                }
            }
            Kind::Cdata if stack.is_empty() => return false,
            Kind::Empty
            | Kind::Cdata
            | Kind::Comment
            | Kind::ProcessingInstruction
            | Kind::Doctype => {}
        }
    }

    stack.is_empty()
}

/// Emit one line per token, indenting by the current element depth.
fn render(tokens: &[Token<'_>]) -> String {
    let mut lines = Vec::new();
    let mut depth = 0usize;
    let mut index = 0;

    while index < tokens.len() {
        let token = tokens[index];
        match token.kind {
            Kind::Open => {
                if let Some((close, content)) = inline_content(tokens, index) {
                    // A single text run stays beside its element, matching how
                    // Android resource values are usually read and edited.
                    let mut line = String::new();
                    push_indent(&mut line, depth);
                    line.push_str(token.raw);
                    line.push_str(content);
                    line.push_str(tokens[close].raw);
                    lines.push(line);
                    index = close + 1;
                } else {
                    push_line(&mut lines, depth, token.raw);
                    depth += 1;
                    index += 1;
                }
            }
            Kind::Close => {
                depth = depth.saturating_sub(1);
                push_line(&mut lines, depth, token.raw);
                index += 1;
            }
            Kind::Text => {
                let trimmed = token.raw.trim();
                if !trimmed.is_empty() {
                    push_line(&mut lines, depth, trimmed);
                }
                index += 1;
            }
            Kind::Empty
            | Kind::Comment
            | Kind::Cdata
            | Kind::Doctype
            | Kind::ProcessingInstruction => {
                push_line(&mut lines, depth, token.raw);
                index += 1;
            }
        }
    }

    lines.join("\n")
}

/// Return the matching close index and trimmed text for an inline element.
///
/// Only an open tag followed directly by optional text and its own close tag
/// qualifies. Text containing a line break is kept in block form so the
/// formatter never invents a line that is not indented.
fn inline_content<'a>(tokens: &[Token<'a>], open: usize) -> Option<(usize, &'a str)> {
    let mut next = open + 1;
    let mut content = "";
    if let Some(token) = tokens.get(next) {
        if token.kind == Kind::Text {
            content = token.raw.trim();
            next += 1;
        }
    }

    let close = tokens.get(next)?;
    if close.kind != Kind::Close || close.name != tokens[open].name {
        return None;
    }
    if content.contains('\n') || content.contains('\r') {
        return None;
    }
    Some((next, content))
}

fn push_line(lines: &mut Vec<String>, depth: usize, text: &str) {
    let mut line = String::with_capacity(depth * INDENT.len() + text.len());
    push_indent(&mut line, depth);
    line.push_str(text);
    lines.push(line);
}

fn push_indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str(INDENT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_declaration_and_nested_resources() {
        let input = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<resources>\n<string name=\"app_name\">My App</string>\n<style name=\"AppTheme\" parent=\"Theme.Material\">\n<item name=\"colorPrimary\">@color/primary</item>\n</style>\n</resources>";
        let expected = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<resources>\n    <string name=\"app_name\">My App</string>\n    <style name=\"AppTheme\" parent=\"Theme.Material\">\n        <item name=\"colorPrimary\">@color/primary</item>\n    </style>\n</resources>";
        assert_eq!(format(input), expected);
    }

    #[test]
    fn keeps_text_only_element_inline() {
        let input = "<string name=\"x\">\n    Hello\n</string>";
        assert_eq!(format(input), "<string name=\"x\">Hello</string>");
    }

    #[test]
    fn formats_self_closing_tags() {
        let input = "<resources>\n<item name=\"x\" type=\"id\"/>\n<empty   />\n</resources>";
        let expected =
            "<resources>\n    <item name=\"x\" type=\"id\"/>\n    <empty   />\n</resources>";
        assert_eq!(format(input), expected);
    }

    #[test]
    fn indents_comments_without_rewriting_their_bodies() {
        let input = "<root>\n<!-- keep  this\n  exactly -->\n<child/>\n</root>";
        let expected = "<root>\n    <!-- keep  this\n  exactly -->\n    <child/>\n</root>";
        assert_eq!(format(input), expected);
        assert_eq!(format(expected), expected);
    }

    #[test]
    fn preserves_cdata_bodies() {
        let input = "<root><![CDATA[ <b>& raw\ntext ]]></root>";
        let expected = "<root>\n    <![CDATA[ <b>& raw\ntext ]]>\n</root>";
        assert_eq!(format(input), expected);
        assert_eq!(format(expected), expected);
    }

    #[test]
    fn normalizes_mixed_whitespace() {
        let input =
            "\r\n\t<resources>\r\n\t\t <string name=\"x\">  Hi  </string> \r\n\t</resources>  \r\n";
        let expected = "<resources>\n    <string name=\"x\">Hi</string>\n</resources>";
        assert_eq!(format(input), expected);
    }

    #[test]
    fn leaves_already_formatted_input_unchanged() {
        let formatted = "<resources>\n    <string name=\"x\">Hi</string>\n</resources>";
        assert_eq!(format(formatted), formatted);

        let with_final_break = format!("{formatted}\n");
        assert_eq!(format(&with_final_break), with_final_break);
    }

    #[test]
    fn malformed_input_does_not_panic() {
        let cases = [
            "<resources><string></resources>",
            "<root>",
            "<!-- no end",
            "<a b='x>",
            "</orphan>",
        ];
        for input in cases {
            assert_eq!(format(input), input.trim_end());
        }
    }
}
