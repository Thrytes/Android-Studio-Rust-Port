//! Native `xmllint`: XML well-formedness validator and attribute/nesting checker.

use std::collections::HashSet;
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_xml(path: &Path) -> bool {
    matches!(
        util::ext_lower(path).as_str(),
        "xml" | "xsd" | "xsl" | "xslt" | "svg" | "xhtml" | "plist"
    )
}

fn line_col_at(text: &str, byte: usize) -> (usize, usize) {
    let prefix = &text[..byte.min(text.len())];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
    let col = prefix
        .rfind('\n')
        .map(|nl| prefix[nl + 1..].chars().count() + 1)
        .unwrap_or_else(|| prefix.chars().count() + 1);
    (line, col)
}

fn parse_attributes(raw: &str, file: &str, base_line: usize, out: &mut Vec<Finding>) {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let mut seen: HashSet<String> = HashSet::new();
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = raw[name_start..i].trim();
        if name.is_empty() {
            break;
        }
        if !seen.insert(name.to_string()) {
            out.push(Finding::new(
                "xmllint",
                "duplicate-attribute",
                Severity::Error,
                file,
                base_line,
                1,
                format!("duplicate attribute \"{name}\""),
            ));
        }
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            out.push(Finding::new(
                "xmllint",
                "attribute-value",
                Severity::Error,
                file,
                base_line,
                1,
                format!("attribute \"{name}\" is missing '=' and quoted value"),
            ));
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || (bytes[i] != b'"' && bytes[i] != b'\'') {
            out.push(Finding::new(
                "xmllint",
                "attribute-quote",
                Severity::Error,
                file,
                base_line,
                1,
                format!("attribute \"{name}\" value must be quoted"),
            ));
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            continue;
        }
        let q = bytes[i];
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != q {
            i += 1;
        }
        if i >= bytes.len() {
            out.push(Finding::new(
                "xmllint",
                "unclosed-quote",
                Severity::Error,
                file,
                base_line,
                1,
                format!("unclosed quote in attribute \"{name}\""),
            ));
            break;
        }
        let val = &raw[val_start..i];
        if val.contains('<') {
            out.push(Finding::new(
                "xmllint",
                "unescaped-lt",
                Severity::Error,
                file,
                base_line,
                1,
                format!("unescaped '<' in attribute \"{name}\""),
            ));
        }
        i += 1;
    }
}

fn check_xml_text(text: &str, file: &str, out: &mut Vec<Finding>) {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut stack: Vec<(String, usize)> = Vec::new();
    let mut root_count = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            let (line, col) = line_col_at(text, i);
            let rest = &text[i..];
            if rest.starts_with("<!--") {
                if let Some(end) = rest[4..].find("-->") {
                    let body = &rest[4..4 + end];
                    if body.contains("--") {
                        out.push(Finding::new(
                            "xmllint",
                            "comment-double-hyphen",
                            Severity::Error,
                            file,
                            line,
                            col,
                            "XML comment must not contain '--'",
                        ));
                    }
                    i += 4 + end + 3;
                    continue;
                }
                out.push(Finding::new(
                    "xmllint",
                    "unclosed-comment",
                    Severity::Error,
                    file,
                    line,
                    col,
                    "unclosed XML comment",
                ));
                return;
            }
            if rest.starts_with("<![CDATA[") {
                if let Some(end) = rest[9..].find("]]>") {
                    i += 9 + end + 3;
                    continue;
                }
                out.push(Finding::new(
                    "xmllint",
                    "unclosed-cdata",
                    Severity::Error,
                    file,
                    line,
                    col,
                    "unclosed CDATA section",
                ));
                return;
            }
            if rest.starts_with("<?") {
                if let Some(end) = rest[2..].find("?>") {
                    i += 2 + end + 2;
                    continue;
                }
                out.push(Finding::new(
                    "xmllint",
                    "unclosed-pi",
                    Severity::Error,
                    file,
                    line,
                    col,
                    "unclosed processing instruction",
                ));
                return;
            }
            if rest.starts_with("<!") {
                if let Some(end) = rest.find('>') {
                    i += end + 1;
                    continue;
                }
                out.push(Finding::new(
                    "xmllint",
                    "unclosed-decl",
                    Severity::Error,
                    file,
                    line,
                    col,
                    "unclosed XML declaration",
                ));
                return;
            }
            // Find closing '>' respecting quotes.
            let mut j = i + 1;
            let mut quote: Option<u8> = None;
            while j < bytes.len() {
                match quote {
                    Some(q) => {
                        if bytes[j] == q {
                            quote = None;
                        }
                    }
                    None => match bytes[j] {
                        b'"' | b'\'' => quote = Some(bytes[j]),
                        b'>' => break,
                        _ => {}
                    },
                }
                j += 1;
            }
            if j >= bytes.len() {
                out.push(Finding::new(
                    "xmllint",
                    "unclosed-tag",
                    Severity::Error,
                    file,
                    line,
                    col,
                    "unclosed '<' tag",
                ));
                return;
            }
            let inner = text[i + 1..j].trim();
            if let Some(close_name) = inner.strip_prefix('/') {
                let close_name = close_name.trim();
                match stack.pop() {
                    Some((open, _)) if open == close_name => {}
                    Some((open, open_line)) => {
                        out.push(Finding::new(
                            "xmllint",
                            "tag-mismatch",
                            Severity::Error,
                            file,
                            line,
                            col,
                            format!(
                                "closing tag </{close_name}> does not match <{open}> opened on line {open_line}"
                            ),
                        ));
                    }
                    None => {
                        out.push(Finding::new(
                            "xmllint",
                            "unexpected-close-tag",
                            Severity::Error,
                            file,
                            line,
                            col,
                            format!("unexpected closing tag </{close_name}>"),
                        ));
                    }
                }
            } else {
                let self_closing = inner.ends_with('/');
                let body = inner.strip_suffix('/').unwrap_or(inner).trim();
                let split = body
                    .find(|c: char| c.is_whitespace())
                    .unwrap_or(body.len());
                let name = &body[..split];
                let attrs = &body[split..];
                if name.is_empty() {
                    out.push(Finding::new(
                        "xmllint",
                        "empty-tag",
                        Severity::Error,
                        file,
                        line,
                        col,
                        "empty element name",
                    ));
                } else {
                    if stack.is_empty() {
                        root_count += 1;
                        if root_count > 1 {
                            out.push(Finding::new(
                                "xmllint",
                                "multiple-roots",
                                Severity::Error,
                                file,
                                line,
                                col,
                                format!("extra root element <{name}>"),
                            ));
                        }
                    }
                    if !attrs.trim().is_empty() {
                        parse_attributes(attrs, file, line, out);
                    }
                    if !self_closing {
                        stack.push((name.to_string(), line));
                    }
                }
            }
            i = j + 1;
            continue;
        }
        // Basic bare ampersand check in text content.
        if bytes[i] == b'&' {
            let rest = &text[i..];
            let valid = rest.starts_with("&amp;")
                || rest.starts_with("&lt;")
                || rest.starts_with("&gt;")
                || rest.starts_with("&quot;")
                || rest.starts_with("&apos;")
                || rest
                    .strip_prefix("&#")
                    .and_then(|s| s.split_once(';'))
                    .is_some_and(|(num, _)| !num.is_empty() && num.len() <= 10);
            if !valid {
                let (line, col) = line_col_at(text, i);
                out.push(Finding::new(
                    "xmllint",
                    "unescaped-entity",
                    Severity::Error,
                    file,
                    line,
                    col,
                    "unescaped '&' or invalid entity reference",
                ));
            }
        }
        i += 1;
    }

    for (open, open_line) in stack {
        out.push(Finding::new(
            "xmllint",
            "unclosed-element",
            Severity::Error,
            file,
            open_line,
            1,
            format!("element <{open}> is not closed"),
        ));
    }
    if root_count == 0 && !text.trim().is_empty() {
        out.push(Finding::new(
            "xmllint",
            "no-root",
            Severity::Error,
            file,
            1,
            1,
            "XML document has no root element",
        ));
    }
}

pub fn run(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("xmllint", 1);

    for path in util::collect_files(&args.paths, is_xml) {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        check_xml_text(&content, &rel, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}
