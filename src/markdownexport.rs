//! Markdown to HTML export for the editor preview.
//!
//! Only block structure is recognized: ATX headings, paragraphs, bullet
//! lists, quotes and fenced code. Inline text is escaped but not parsed,
//! matching the plain preview. Everything here is `std`-only and uses no
//! `crate::` paths, so the module can also be compiled and tested on its own
//! with `rustc --test`.

/// Escape `&`, `<`, `>`, `"` so text can be embedded in HTML.
///
/// One pass over the characters means `&` is never re-escaped: input `&lt;`
/// becomes `&amp;lt;`, which is what the user actually typed.
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

/// Export `markdown` as a complete HTML document.
///
/// The wrapper makes the result directly usable as the exported file that
/// the Markdown plugin hands to a browser or preview pane.
pub fn to_html(markdown: &str) -> String {
    format!("<html><body>{}</body></html>", to_fragment(markdown))
}

/// Export `markdown` as the body fragment alone.
///
/// Useful when the caller already owns the surrounding document, e.g. when
/// embedding the preview into a larger page.
pub fn to_fragment(markdown: &str) -> String {
    let lines = source_lines(markdown);
    let mut out = String::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if line.trim().is_empty() {
            // Blank lines only separate blocks; they never emit markup.
            i += 1;
        } else if let Some((marker, len)) = fence_start(line) {
            // Code is consumed first so `#` or `-` inside it stay literal.
            let (content, next) = code_block(&lines, i + 1, marker, len);
            push_code(&mut out, &content);
            i = next;
        } else if let Some(level) = heading_level(line) {
            push_heading(&mut out, level, &heading_text(line, level));
            i += 1;
        } else if bullet_text(line).is_some() {
            i = push_list(&mut out, &lines, i);
        } else if quote_text(line).is_some() {
            i = push_quote(&mut out, &lines, i);
        } else {
            let (text, next) = paragraph(&lines, i);
            push_paragraph(&mut out, &text);
            i = next;
        }
    }
    out
}

/// Split on `\n` and drop the `\r` of CRLF input, so Windows files export the
/// same as Unix ones and code blocks keep no stray carriage returns.
fn source_lines(text: &str) -> Vec<&str> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect()
}

/// Number of leading `#` when the line is an ATX heading.
fn heading_level(line: &str) -> Option<usize> {
    let hashes = line.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    match line.chars().nth(hashes) {
        // ATX headings need a space (or nothing) after the hashes; `#tag`
        // is ordinary text.
        None | Some(' ') | Some('\t') => Some(hashes),
        Some(_) => None,
    }
}

/// Heading text without the leading hashes and surrounding whitespace.
fn heading_text(line: &str, level: usize) -> String {
    line.chars()
        .skip(level)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Opening fence: three or more backticks or tildes, plus an ignored info
/// string such as ```` ```rust ````.
fn fence_start(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    let marker = trimmed.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let len = trimmed.chars().take_while(|&c| c == marker).count();
    if len >= 3 {
        Some((marker, len))
    } else {
        None
    }
}

/// Closing fence: at least as long as the opener and nothing else after it,
/// so a line like ```` ```rust ```` inside code does not end the block.
fn fence_end(line: &str, marker: char, min_len: usize) -> bool {
    let trimmed = line.trim_start();
    let len = trimmed.chars().take_while(|&c| c == marker).count();
    len >= min_len && trimmed.chars().skip(len).all(|c| c.is_whitespace())
}

/// Collect inner lines verbatim (joined with `\n`) and return the index just
/// past the closing fence. An unclosed fence runs to the end of the input,
/// which is what editors usually show.
fn code_block(lines: &[&str], start: usize, marker: char, min_len: usize) -> (String, usize) {
    let mut inner = Vec::new();
    let mut i = start;
    while i < lines.len() {
        if fence_end(lines[i], marker, min_len) {
            return (inner.join("\n"), i + 1);
        }
        inner.push(lines[i]);
        i += 1;
    }
    (inner.join("\n"), i)
}

/// Bullet text for `-`, `*` or `+` followed by a space.
fn bullet_text(line: &str) -> Option<&str> {
    let rest = line
        .strip_prefix('-')
        .or_else(|| line.strip_prefix('*'))
        .or_else(|| line.strip_prefix('+'))?;
    // The space is part of the marker; `-5` or `*ptr` stay plain text.
    rest.strip_prefix(' ')
}

/// Quote text with `>` and one optional following space removed.
fn quote_text(line: &str) -> Option<&str> {
    let rest = line.strip_prefix('>')?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

/// Whether a line begins a new block, which ends a running paragraph.
fn starts_block(line: &str) -> bool {
    fence_start(line).is_some()
        || heading_level(line).is_some()
        || bullet_text(line).is_some()
        || quote_text(line).is_some()
}

/// Join consecutive plain lines into one paragraph with single spaces and
/// return the index of the line that ended it.
fn paragraph(lines: &[&str], start: usize) -> (String, usize) {
    let mut parts = Vec::new();
    let mut i = start;
    while i < lines.len() {
        let line = lines[i];
        if line.trim().is_empty() || starts_block(line) {
            break;
        }
        parts.push(line.trim());
        i += 1;
    }
    (parts.join(" "), i)
}

/// Append one heading element; `level` is already in 1..=6.
fn push_heading(out: &mut String, level: usize, text: &str) {
    out.push_str(&format!("<h{level}>{}</h{level}>", escape_html(text)));
}

/// Append one paragraph element.
fn push_paragraph(out: &mut String, text: &str) {
    out.push_str("<p>");
    out.push_str(&escape_html(text));
    out.push_str("</p>");
}

/// Append a fenced code block with its content escaped, never parsed.
fn push_code(out: &mut String, content: &str) {
    out.push_str("<pre><code>");
    out.push_str(&escape_html(content));
    out.push_str("</code></pre>");
}

/// Emit one `<ul>` for the run of bullet lines starting at `start` and
/// return the index of the first line after it.
fn push_list(out: &mut String, lines: &[&str], start: usize) -> usize {
    out.push_str("<ul>");
    let mut i = start;
    while i < lines.len() {
        let text = match bullet_text(lines[i]) {
            Some(text) => text,
            None => break,
        };
        out.push_str("<li>");
        out.push_str(&escape_html(text));
        out.push_str("</li>");
        i += 1;
    }
    out.push_str("</ul>");
    i
}

/// Emit one `<blockquote>` for the run of quote lines starting at `start`.
///
/// Consecutive lines are folded into a single paragraph, mirroring how
/// ordinary paragraph lines join, and the index after the run is returned.
fn push_quote(out: &mut String, lines: &[&str], start: usize) -> usize {
    let mut parts = Vec::new();
    let mut i = start;
    while i < lines.len() {
        let text = match quote_text(lines[i]) {
            Some(text) => text,
            None => break,
        };
        let text = text.trim();
        // An empty `>` line is a separator, not a word to join.
        if !text.is_empty() {
            parts.push(text);
        }
        i += 1;
    }
    out.push_str("<blockquote><p>");
    out.push_str(&escape_html(&parts.join(" ")));
    out.push_str("</p></blockquote>");
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_html_covers_the_four_specials() {
        assert_eq!(
            escape_html(r#"<a href="x">&</a>"#),
            "&lt;a href=&quot;x&quot;&gt;&amp;&lt;/a&gt;"
        );
        assert_eq!(escape_html("plain text"), "plain text");
    }

    #[test]
    fn empty_input_exports_nothing() {
        assert_eq!(to_fragment(""), "");
        assert_eq!(to_fragment("\n\n"), "");
        assert_eq!(to_html(""), "<html><body></body></html>");
    }

    #[test]
    fn headings_map_to_h1_through_h6() {
        let doc = "# one\n## two\n### three\n#### four\n##### five\n###### six\n####### seven";
        assert_eq!(
            to_fragment(doc),
            "<h1>one</h1><h2>two</h2><h3>three</h3><h4>four</h4>\
             <h5>five</h5><h6>six</h6><p>####### seven</p>"
        );
    }

    #[test]
    fn paragraph_lines_join_until_a_blank_line() {
        assert_eq!(
            to_fragment("first\nsecond\n   third\n\nnext"),
            "<p>first second third</p><p>next</p>"
        );
    }

    #[test]
    fn bullets_group_into_one_list_until_interrupted() {
        assert_eq!(
            to_fragment("- a\n* b\n+ c\n\n- d"),
            "<ul><li>a</li><li>b</li><li>c</li></ul><ul><li>d</li></ul>"
        );
    }

    #[test]
    fn quotes_become_a_blockquote() {
        assert_eq!(
            to_fragment("> first\n> second\n\nafter"),
            "<blockquote><p>first second</p></blockquote><p>after</p>"
        );
    }

    #[test]
    fn code_fence_keeps_markup_as_escaped_text() {
        let doc = "```\n<tag>\n# not a heading\n- not a bullet\n```\n";
        assert_eq!(
            to_fragment(doc),
            "<pre><code>&lt;tag&gt;\n# not a heading\n- not a bullet</code></pre>"
        );
    }

    #[test]
    fn tilde_fence_works_too() {
        assert_eq!(
            to_fragment("~~~\ncode\n~~~\n"),
            "<pre><code>code</code></pre>"
        );
    }

    #[test]
    fn inline_markup_is_escaped_not_parsed() {
        assert_eq!(
            to_fragment("# <b>bold</b> & more"),
            "<h1>&lt;b&gt;bold&lt;/b&gt; &amp; more</h1>"
        );
    }

    #[test]
    fn to_html_wraps_the_fragment() {
        assert_eq!(
            to_html("# title"),
            "<html><body><h1>title</h1></body></html>"
        );
    }
}
