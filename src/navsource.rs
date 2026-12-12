//! Navigation graph XML <-> source view for the Navigation Editor (RS-377).
//!
//! The editor shows one navigation graph in two modes: the design canvas and
//! the XML source behind it. Both views must describe the same graph, so this
//! module keeps the tag stream as the source of truth: [`to_source`] pretty
//! prints it, [`from_source`] validates it and packs it back, and
//! [`validate_balance`] is the shared well-formedness check. Tag text and
//! attributes are preserved exactly; only indentation and blank lines change.

/// What a scanned tag means for nesting and for the source listing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `<name ...>` - pushes one level of nesting.
    Open,
    /// `</name>` - pops one level of nesting.
    Close,
    /// `<name .../>` - a complete element that never nests.
    SelfClosing,
    /// `<?...?>`, `<!DOCTYPE ...>` or CDATA - listed but never balanced.
    Declaration,
    /// `<!-- ... -->` - listed but never balanced.
    Comment,
}

/// One tag from the graph text with its original spelling.
struct Tag<'a> {
    /// Raw tag text, trimmed of surrounding whitespace.
    text: &'a str,
    /// Element name; only meaningful for element tags.
    name: &'a str,
    kind: Kind,
}

/// Public API: design/source mode toggle for the Navigation Editor.
///
/// Unknown modes fall back to the design view, which is the editor default.
pub fn switch_view(mode: &str) -> &'static str {
    match mode {
        "design" => "source",
        "source" => "design",
        _ => "design",
    }
}

/// Pretty source listing: one tag per line, four spaces per depth level.
///
/// Blank lines disappear because the listing is rebuilt from the tag stream,
/// and self-closing tags keep their spelling instead of opening a level.
pub fn to_source(graph_xml: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    for tag in tags(graph_xml) {
        match tag.kind {
            // A close tag belongs to the level of its open tag, so dedent
            // before printing it rather than after.
            Kind::Close => {
                depth = depth.saturating_sub(1);
                push_line(&mut out, depth, tag.text);
            }
            _ => {
                push_line(&mut out, depth, tag.text);
                if tag.kind == Kind::Open {
                    depth += 1;
                }
            }
        }
    }
    out
}

/// Validate a source listing and pack it back into compact XML.
///
/// The design view edits the compact form, so this is the inverse of
/// [`to_source`]: tags are concatenated without the pretty indentation. A
/// graph needs exactly one root element; declarations and comments are kept
/// in the output but do not count as roots.
pub fn from_source(source: &str) -> Result<String, String> {
    validate_balance(source)?;
    let mut compact = String::new();
    let mut depth = 0usize;
    let mut roots: Vec<&str> = Vec::new();
    for tag in tags(source) {
        match tag.kind {
            Kind::Open => {
                if depth == 0 {
                    roots.push(tag.name);
                }
                depth += 1;
            }
            Kind::Close => depth = depth.saturating_sub(1),
            Kind::SelfClosing => {
                if depth == 0 {
                    roots.push(tag.name);
                }
            }
            Kind::Declaration | Kind::Comment => {}
        }
        compact.push_str(tag.text);
    }
    match roots.len() {
        1 => Ok(compact),
        0 => Err("no root tag".to_string()),
        count => Err(format!("{count} root tags: {}", roots.join(", "))),
    }
}

/// 1-based line of the first occurrence of `id` in the source listing.
///
/// Destination ids appear in the XML with a resource prefix (`@+id/home`,
/// `@id/home`), while callers usually hold the bare name. Matching accepts
/// either spelling so the editor can jump from a canvas selection to the line.
pub fn line_of(source: &str, id: &str) -> Option<usize> {
    if id.is_empty() {
        return None;
    }
    let bare = bare_id(id);
    for (index, line) in source.lines().enumerate() {
        if line.contains(id)
            || line.contains(&format!("@+id/{bare}"))
            || line.contains(&format!("@id/{bare}"))
        {
            return Some(index + 1);
        }
    }
    None
}

/// Every open tag must have a matching close tag; self-closing tags are exempt.
pub fn validate_balance(xml: &str) -> Result<(), String> {
    let mut open: Vec<&str> = Vec::new();
    for tag in tags(xml) {
        match tag.kind {
            Kind::Open => open.push(tag.name),
            Kind::Close => match open.pop() {
                Some(expected) if expected == tag.name => {}
                Some(expected) => {
                    return Err(format!("</{}> closes <{}>", tag.name, expected))
                }
                None => return Err(format!("</{}> has no matching open tag", tag.name)),
            },
            Kind::SelfClosing | Kind::Declaration | Kind::Comment => {}
        }
    }
    if let Some(name) = open.pop() {
        // Name the innermost survivor: it is the tag the user has to fix first.
        return Err(format!("<{}> is not closed", name));
    }
    Ok(())
}

/// One-line status for the source tab: `12 line(s), 4 element(s)`.
///
/// Elements count start tags only (open plus self-closing), so a pretty
/// listing of four destinations reports four elements regardless of depth.
pub fn summary(source: &str) -> String {
    let lines = source.lines().count();
    let elements = tags(source)
        .iter()
        .filter(|tag| matches!(tag.kind, Kind::Open | Kind::SelfClosing))
        .count();
    format!("{lines} line(s), {elements} element(s)")
}

/// Append one tag line at `depth`, four spaces per level.
fn push_line(out: &mut String, depth: usize, text: &str) {
    for _ in 0..depth {
        out.push_str("    ");
    }
    out.push_str(text);
    out.push('\n');
}

/// Strip a resource prefix so `detail`, `@id/detail` and `@+id/detail` agree.
fn bare_id(id: &str) -> &str {
    ["@+id/", "@id/", "@+android:id/", "@android:id/"]
        .iter()
        .find_map(|prefix| id.strip_prefix(prefix))
        .unwrap_or(id)
}

/// Split the text into tags.
///
/// Text between tags is deliberately dropped: a navigation graph carries no
/// element content, and the source view shows one tag per line. Element
/// scanning is quote-aware so an attribute value containing `>` cannot end a
/// tag early.
fn tags(xml: &str) -> Vec<Tag<'_>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(offset) = xml[at..].find('<') {
        let start = at + offset;
        let rest = &xml[start..];
        // Comments, declarations and CDATA may contain '>' themselves, so
        // each construct is closed by its own terminator before the generic
        // element scan runs.
        let (end, kind) = if rest.starts_with("<!--") {
            (terminator(rest, "-->", start, xml.len()), Kind::Comment)
        } else if rest.starts_with("<?") {
            (terminator(rest, "?>", start, xml.len()), Kind::Declaration)
        } else if rest.starts_with("<![CDATA[") {
            (terminator(rest, "]]>", start, xml.len()), Kind::Declaration)
        } else if rest.starts_with("<!") {
            (terminator(rest, ">", start, xml.len()), Kind::Declaration)
        } else {
            match element_end(rest) {
                Some(index) => {
                    let span = &rest[..=index];
                    let kind = if span.starts_with("</") {
                        Kind::Close
                    } else if span.trim_end().ends_with("/>") {
                        Kind::SelfClosing
                    } else {
                        Kind::Open
                    };
                    (start + index + 1, kind)
                }
                // An unterminated tag still counts as open: the balance check
                // then reports it instead of silently dropping it.
                None => (xml.len(), Kind::Open),
            }
        };
        let text = xml[start..end].trim();
        if !text.is_empty() {
            out.push(Tag {
                text,
                name: tag_name(text),
                kind,
            });
        }
        at = end;
    }
    out
}

/// End offset of a construct running until `needle` (or the text end).
fn terminator(rest: &str, needle: &str, start: usize, len: usize) -> usize {
    match rest.find(needle) {
        Some(index) => start + index + needle.len(),
        None => len,
    }
}

/// Byte offset of the `>` that ends an element tag, ignoring quoted `>`.
fn element_end(tag: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (index, ch) in tag.char_indices() {
        match quote {
            Some(open) if ch == open => quote = None,
            Some(_) => {}
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '>' => return Some(index),
                _ => {}
            },
        }
    }
    None
}

/// Element name of a raw tag: `</fragment>` and `<fragment .../>` both give
/// `fragment`.
fn tag_name(text: &str) -> &str {
    let inner = text.trim_start_matches('<').trim_start();
    let inner = inner.strip_prefix('/').unwrap_or(inner);
    inner
        .split(|ch: char| ch.is_whitespace() || ch == '/' || ch == '>')
        .next()
        .unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_source_indents_nested_tags() {
        let xml = "<navigation><fragment><action/></fragment></navigation>";
        assert_eq!(
            to_source(xml),
            "<navigation>\n    <fragment>\n        <action/>\n    </fragment>\n</navigation>\n"
        );
    }

    #[test]
    fn to_source_keeps_self_closing_tags() {
        let xml = "<navigation>\n\n<fragment android:id=\"@+id/home\" />\n</navigation>";
        assert_eq!(
            to_source(xml),
            "<navigation>\n    <fragment android:id=\"@+id/home\" />\n</navigation>\n"
        );
    }

    #[test]
    fn to_source_removes_blank_lines() {
        assert_eq!(
            to_source("\n\n<navigation>\n\n\n</navigation>\n\n"),
            "<navigation>\n</navigation>\n"
        );
    }

    #[test]
    fn from_source_roundtrips_with_to_source() {
        let xml = "<navigation><fragment android:id=\"@+id/home\"><action android:id=\"@+id/go\" app:destination=\"@id/detail\"/></fragment></navigation>";
        assert_eq!(from_source(&to_source(xml)).unwrap(), xml);
    }

    #[test]
    fn from_source_rejects_imbalance() {
        assert_eq!(
            from_source("<navigation><fragment></navigation>"),
            Err("</navigation> closes <fragment>".to_string())
        );
        assert_eq!(
            from_source("<navigation>"),
            Err("<navigation> is not closed".to_string())
        );
    }

    #[test]
    fn from_source_needs_exactly_one_root() {
        assert_eq!(from_source(""), Err("no root tag".to_string()));
        assert_eq!(
            from_source("<a/><b/>"),
            Err("2 root tags: a, b".to_string())
        );
        assert_eq!(
            from_source("<?xml version=\"1.0\"?><a/>").unwrap(),
            "<?xml version=\"1.0\"?><a/>"
        );
    }

    #[test]
    fn line_of_finds_ids_with_or_without_prefix() {
        let source = "<navigation>\n    <fragment android:id=\"@+id/home\"/>\n    <fragment android:id=\"@+id/detail\"/>\n</navigation>\n";
        assert_eq!(line_of(source, "home"), Some(2));
        assert_eq!(line_of(source, "detail"), Some(3));
        assert_eq!(line_of(source, "@+id/detail"), Some(3));
        assert_eq!(line_of(source, "@id/detail"), Some(3));
    }

    #[test]
    fn line_of_missing_id_is_none() {
        assert_eq!(line_of("<navigation/>", "missing"), None);
        assert_eq!(line_of("<navigation/>", ""), None);
    }

    #[test]
    fn switch_view_toggles_and_falls_back_to_design() {
        assert_eq!(switch_view("design"), "source");
        assert_eq!(switch_view("source"), "design");
        assert_eq!(switch_view("split"), "design");
        assert_eq!(switch_view(""), "design");
    }

    #[test]
    fn validate_balance_accepts_well_formed_xml() {
        assert_eq!(validate_balance(""), Ok(()));
        assert_eq!(
            validate_balance("<navigation><fragment/><action></action></navigation>"),
            Ok(())
        );
        assert_eq!(
            validate_balance("<?xml version=\"1.0\"?><!-- note --><navigation/>"),
            Ok(())
        );
    }

    #[test]
    fn validate_balance_names_the_unbalanced_tag() {
        assert_eq!(
            validate_balance("<navigation><fragment>"),
            Err("<fragment> is not closed".to_string())
        );
        assert_eq!(
            validate_balance("</navigation>"),
            Err("</navigation> has no matching open tag".to_string())
        );
        assert_eq!(
            validate_balance("<navigation></fragment>"),
            Err("</fragment> closes <navigation>".to_string())
        );
    }

    #[test]
    fn summary_counts_lines_and_elements() {
        let source = "<navigation>\n    <fragment/>\n    <fragment>\n        <action/>\n    </fragment>\n</navigation>\n";
        assert_eq!(summary(source), "6 line(s), 4 element(s)");
    }

    #[test]
    fn empty_input_is_handled() {
        assert_eq!(to_source(""), "");
        assert_eq!(summary(""), "0 line(s), 0 element(s)");
        assert_eq!(line_of("", "id"), None);
        assert_eq!(from_source(""), Err("no root tag".to_string()));
        assert_eq!(validate_balance(""), Ok(()));
    }
}
