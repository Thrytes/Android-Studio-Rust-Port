//! Native HTML linters: `htmlhint` and `html-validate`.

use std::collections::HashSet;
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

const BLOCK_ELEMENTS: &[&str] = &[
    "address", "article", "aside", "blockquote", "details", "dialog", "div", "dl", "fieldset",
    "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hr",
    "main", "nav", "ol", "p", "pre", "section", "table", "ul",
];

fn is_html(path: &Path) -> bool {
    matches!(util::ext_lower(path).as_str(), "html" | "htm" | "xhtml")
}

#[derive(Debug, Clone)]
struct Attr {
    name: String,
    value: Option<String>,
    quoted_double: bool,
}

fn parse_attrs(raw: &str) -> Vec<Attr> {
    let mut out = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let ns = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = raw[ns..i].to_string();
        if name.is_empty() {
            break;
        }
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                i += 1;
                let vs = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                let val = raw[vs..i.min(bytes.len())].to_string();
                if i < bytes.len() {
                    i += 1;
                }
                out.push(Attr {
                    name,
                    value: Some(val),
                    quoted_double: q == b'"',
                });
            } else {
                let vs = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                out.push(Attr {
                    name,
                    value: Some(raw[vs..i].to_string()),
                    quoted_double: false,
                });
            }
        } else {
            out.push(Attr {
                name,
                value: None,
                quoted_double: true,
            });
        }
    }
    out
}

fn line_at(text: &str, byte: usize) -> usize {
    text[..byte.min(text.len())]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1
}

fn check_html(tool: &str, semantic_mode: bool, text: &str, file: &str, out: &mut Vec<Finding>) {
    let lower_all = text.trim_start().to_ascii_lowercase();
    let is_full_doc = lower_all.starts_with("<!doctype") || lower_all.contains("<html");
    if !lower_all.starts_with("<!doctype html") && is_full_doc {
        out.push(Finding::new(
            tool,
            "doctype-first",
            Severity::Warning,
            file,
            1,
            1,
            "document should begin with <!DOCTYPE html>",
        ));
    }

    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut stack: Vec<(String, usize)> = Vec::new();
    let mut ids: HashSet<String> = HashSet::new();
    let mut has_title = false;
    let mut has_html_lang = false;
    let mut last_heading = 0usize;
    let mut in_raw: Option<&'static str> = None;

    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &text[i..];
        let line = line_at(text, i);

        if let Some(tag) = in_raw {
            let close = format!("</{tag}");
            if rest.to_ascii_lowercase().starts_with(&close) {
                in_raw = None;
            } else {
                i += 1;
                continue;
            }
        }

        if rest.starts_with("<!--") {
            if let Some(end) = rest[4..].find("-->") {
                i += 4 + end + 3;
                continue;
            }
            break;
        }
        if rest.starts_with("<!") {
            if let Some(end) = rest.find('>') {
                i += end + 1;
                continue;
            }
            break;
        }
        let Some(rel_end) = rest.find('>') else {
            break;
        };
        let inner = rest[1..rel_end].trim();
        i += rel_end + 1;
        if inner.is_empty() {
            continue;
        }

        if let Some(close) = inner.strip_prefix('/') {
            let name = close.trim().to_ascii_lowercase();
            if let Some(pos) = stack.iter().rposition(|(open, _)| *open == name) {
                while stack.len() > pos + 1 {
                    let (unclosed, open_line) = stack.pop().unwrap();
                    out.push(Finding::new(
                        tool,
                        "tag-pair",
                        Severity::Error,
                        file,
                        open_line,
                        1,
                        format!("tag <{unclosed}> was not closed before </{name}>"),
                    ));
                }
                stack.pop();
            } else {
                out.push(Finding::new(
                    tool,
                    "tag-pair",
                    Severity::Error,
                    file,
                    line,
                    1,
                    format!("unmatched closing tag </{name}>"),
                ));
            }
            continue;
        }

        let self_closing = inner.ends_with('/');
        let body = inner.strip_suffix('/').unwrap_or(inner).trim();
        let split = body
            .find(|c: char| c.is_whitespace())
            .unwrap_or(body.len());
        let raw_name = &body[..split];
        let tag = raw_name.to_ascii_lowercase();
        let attrs = parse_attrs(&body[split..]);

        if raw_name != tag {
            out.push(Finding::new(
                tool,
                "tagname-lowercase",
                Severity::Warning,
                file,
                line,
                1,
                format!("tag <{raw_name}> should be lowercase"),
            ));
        }

        if tag == "title" {
            has_title = true;
        }
        if tag == "font" || tag == "center" || tag == "marquee" {
            out.push(Finding::new(
                tool,
                "no-deprecated",
                Severity::Warning,
                file,
                line,
                1,
                format!("deprecated element <{tag}>"),
            ));
        }

        let mut seen_attrs = HashSet::new();
        let mut has_alt = false;
        let mut has_type = false;
        for attr in &attrs {
            let alow = attr.name.to_ascii_lowercase();
            if attr.name != alow {
                out.push(Finding::new(
                    tool,
                    "attr-lowercase",
                    Severity::Warning,
                    file,
                    line,
                    1,
                    format!("attribute \"{}\" should be lowercase", attr.name),
                ));
            }
            if !seen_attrs.insert(alow.clone()) {
                out.push(Finding::new(
                    tool,
                    "attr-no-duplication",
                    Severity::Error,
                    file,
                    line,
                    1,
                    format!("duplicate attribute \"{}\" on <{tag}>", attr.name),
                ));
            }
            if attr.value.is_some() && !attr.quoted_double {
                out.push(Finding::new(
                    tool,
                    "attr-value-double-quotes",
                    Severity::Warning,
                    file,
                    line,
                    1,
                    format!("attribute \"{}\" should use double quotes", attr.name),
                ));
            }
            if alow == "id" {
                if let Some(id_val) = &attr.value {
                    if !id_val.is_empty() && !ids.insert(id_val.clone()) {
                        out.push(Finding::new(
                            tool,
                            "id-unique",
                            Severity::Error,
                            file,
                            line,
                            1,
                            format!("duplicate id \"{id_val}\""),
                        ));
                    }
                }
            }
            if alow == "alt" {
                has_alt = true;
            }
            if alow == "type" {
                has_type = true;
            }
            if alow == "lang" && tag == "html" {
                has_html_lang = attr.value.as_ref().is_some_and(|v| !v.trim().is_empty());
            }
            if matches!(alow.as_str(), "src" | "href")
                && attr.value.as_deref() == Some("")
            {
                out.push(Finding::new(
                    tool,
                    "src-not-empty",
                    Severity::Warning,
                    file,
                    line,
                    1,
                    format!("attribute \"{alow}\" on <{tag}> must not be empty"),
                ));
            }
        }

        if tag == "img" && !has_alt {
            out.push(Finding::new(
                tool,
                "alt-require",
                Severity::Warning,
                file,
                line,
                1,
                "<img> element is missing an alt attribute",
            ));
        }

        if semantic_mode {
            if tag == "button" && !has_type {
                out.push(Finding::new(
                    tool,
                    "require-button-type",
                    Severity::Warning,
                    file,
                    line,
                    1,
                    "<button> should specify an explicit type attribute",
                ));
            }
            if tag.len() == 2 && tag.starts_with('h') {
                if let Some(lvl) = tag[1..].parse::<usize>().ok().filter(|n| (1..=6).contains(n)) {
                    if last_heading > 0 && lvl > last_heading + 1 {
                        out.push(Finding::new(
                            tool,
                            "heading-level",
                            Severity::Warning,
                            file,
                            line,
                            1,
                            format!("heading level skipped from <h{last_heading}> to <h{lvl}>"),
                        ));
                    }
                    last_heading = lvl;
                }
            }
            if BLOCK_ELEMENTS.contains(&tag.as_str())
                && stack.iter().any(|(open, _)| open == "p")
            {
                out.push(Finding::new(
                    tool,
                    "element-permitted-content",
                    Severity::Error,
                    file,
                    line,
                    1,
                    format!("block element <{tag}> is not allowed inside <p>"),
                ));
            }
            if matches!(tag.as_str(), "a" | "button")
                && stack.iter().any(|(open, _)| open == &tag)
            {
                out.push(Finding::new(
                    tool,
                    "no-nested-interactive",
                    Severity::Error,
                    file,
                    line,
                    1,
                    format!("nested <{tag}> element is invalid"),
                ));
            }
        }

        if tag == "script" && !self_closing {
            in_raw = Some("script");
        } else if tag == "style" && !self_closing {
            in_raw = Some("style");
        }
        if !self_closing && !VOID_ELEMENTS.contains(&tag.as_str()) {
            stack.push((tag, line));
        }
    }

    for (open, open_line) in stack {
        out.push(Finding::new(
            tool,
            "tag-pair",
            Severity::Error,
            file,
            open_line,
            1,
            format!("unclosed tag <{open}>"),
        ));
    }
    if is_full_doc && !has_title {
        out.push(Finding::new(
            tool,
            "title-require",
            Severity::Warning,
            file,
            1,
            1,
            "HTML document is missing a <title> element",
        ));
    }
    if semantic_mode && is_full_doc && !has_html_lang {
        out.push(Finding::new(
            tool,
            "html-has-lang",
            Severity::Warning,
            file,
            1,
            1,
            "<html> element should include a non-empty lang attribute",
        ));
    }
}

pub fn run_htmlhint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("htmlhint", 1);
    for path in util::collect_files(&args.paths, is_html) {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        check_html("htmlhint", false, &content, &rel, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_html_validate(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("html-validate", 1);
    for path in util::collect_files(&args.paths, is_html) {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        check_html("html-validate", true, &content, &rel, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}
