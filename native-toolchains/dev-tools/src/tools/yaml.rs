//! Native YAML tools: `yamllint` and `yamlfmt`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_yaml(path: &Path) -> bool {
    matches!(util::ext_lower(path).as_str(), "yaml" | "yml")
}

/// Extract top/mapping key before an unquoted `:` on a YAML line, returning `(indent, key, rest)`.
fn parse_mapping_key(line: &str) -> Option<(usize, String, &str)> {
    let trimmed = line.trim_start_matches(' ');
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("---")
        || trimmed.starts_with("...")
        || trimmed.starts_with("- ")
        || trimmed == "-"
    {
        return None;
    }
    let indent = line.len() - trimmed.len();
    let bytes = trimmed.as_bytes();
    let mut quote: Option<u8> = None;
    for (i, &b) in bytes.iter().enumerate() {
        match quote {
            Some(q) => {
                if b == q && (i == 0 || bytes[i - 1] != b'\\') {
                    quote = None;
                }
            }
            None => match b {
                b'\'' | b'"' => quote = Some(b),
                b'#' if i > 0 && bytes[i - 1].is_ascii_whitespace() => return None,
                b':' => {
                    let next_ok = i + 1 == bytes.len() || bytes[i + 1].is_ascii_whitespace();
                    if next_ok {
                        let key = trimmed[..i].trim().trim_matches(['"', '\'']).to_string();
                        if !key.is_empty() {
                            return Some((indent, key, &trimmed[i + 1..]));
                        }
                    }
                    return None;
                }
                _ => {}
            },
        }
    }
    None
}

fn check_yaml_brackets(line: &str) -> Option<&'static str> {
    let mut quote: Option<u8> = None;
    let mut stack = Vec::new();
    let bytes = line.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        match quote {
            Some(q) => {
                if b == q && (i == 0 || bytes[i - 1] != b'\\') {
                    quote = None;
                }
            }
            None => match b {
                b'\'' | b'"' => quote = Some(b),
                b'#' if i == 0 || bytes[i - 1].is_ascii_whitespace() => break,
                b'[' | b'{' => stack.push(b),
                b']' => {
                    if stack.pop() != Some(b'[') {
                        return Some("unmatched ']' in YAML flow collection");
                    }
                }
                b'}' => {
                    if stack.pop() != Some(b'{') {
                        return Some("unmatched '}' in YAML flow collection");
                    }
                }
                _ => {}
            },
        }
    }
    if quote.is_some() {
        return Some("unterminated quoted string");
    }
    if !stack.is_empty() {
        return Some("unclosed YAML flow collection");
    }
    None
}

fn is_block_scalar_header(rest: &str) -> bool {
    let s = rest.trim();
    if s.is_empty() {
        return false;
    }
    let first = s.as_bytes()[0];
    (first == b'|' || first == b'>')
        && s[1..]
            .chars()
            .all(|c| matches!(c, '+' | '-' | '0'..='9' | ' ' | '\t'))
}

/// Native `yamllint`.
pub fn run_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let max_len = args.max_line_length.unwrap_or(120);
    let mut report = ToolReport::new("yamllint", 1);

    for path in util::collect_files(&args.paths, is_yaml) {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_text(&content, &rel, max_len, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

fn lint_text(text: &str, file: &str, max_len: usize, out: &mut Vec<Finding>) {
    let mut block_indent: Option<usize> = None;
    let mut seen_keys: HashMap<usize, HashSet<String>> = HashMap::new();
    let mut prev_indent = 0usize;

    for (idx, raw) in text.split('\n').enumerate() {
        let line_no = idx + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim();

        if let Some(bi) = block_indent {
            if trimmed.is_empty() {
                continue;
            }
            let cur_indent = line.bytes().take_while(|&b| b == b' ').count();
            if cur_indent > bi {
                continue;
            }
            block_indent = None;
        }

        if trimmed.is_empty() {
            continue;
        }
        if trimmed == "---" {
            seen_keys.clear();
            continue;
        }

        if line.ends_with(' ') || line.ends_with('\t') {
            out.push(Finding::new(
                "yamllint",
                "trailing-spaces",
                Severity::Error,
                file,
                line_no,
                line.trim_end().chars().count() + 1,
                "trailing spaces",
            ));
        }
        let lead_ws = line.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
        if line[..lead_ws].contains('\t') {
            out.push(Finding::new(
                "yamllint",
                "indentation",
                Severity::Error,
                file,
                line_no,
                1,
                "tab character used for indentation",
            ));
        } else if lead_ws % 2 != 0 && !trimmed.starts_with('#') {
            out.push(Finding::new(
                "yamllint",
                "indentation",
                Severity::Warning,
                file,
                line_no,
                1,
                format!("odd indentation ({lead_ws} spaces); expected multiple of 2"),
            ));
        }

        if max_len > 0 && line.chars().count() > max_len && !trimmed.starts_with('#') {
            out.push(Finding::new(
                "yamllint",
                "line-length",
                Severity::Warning,
                file,
                line_no,
                max_len + 1,
                format!("line too long ({} > {max_len} characters)", line.chars().count()),
            ));
        }

        if !trimmed.starts_with('#') {
            if let Some(msg) = check_yaml_brackets(line) {
                out.push(Finding::new(
                    "yamllint",
                    "syntax",
                    Severity::Error,
                    file,
                    line_no,
                    1,
                    msg,
                ));
            }
        }

        if let Some((indent, key, rest)) = parse_mapping_key(line) {
            if indent < prev_indent {
                seen_keys.retain(|&level, _| level <= indent);
            }
            if trimmed.starts_with("- ") {
                seen_keys.retain(|&level, _| level < indent);
            }
            let bucket = seen_keys.entry(indent).or_default();
            if !bucket.insert(key.clone()) {
                out.push(Finding::new(
                    "yamllint",
                    "key-duplicates",
                    Severity::Error,
                    file,
                    line_no,
                    indent + 1,
                    format!("duplication of key \"{key}\" in mapping"),
                ));
            }
            prev_indent = indent;
            if is_block_scalar_header(rest) {
                block_indent = Some(indent);
            }
            let val = rest.trim();
            if matches!(val, "yes" | "no" | "Yes" | "No" | "on" | "off" | "ON" | "OFF") {
                out.push(Finding::new(
                    "yamllint",
                    "truthy",
                    Severity::Warning,
                    file,
                    line_no,
                    indent + key.len() + 3,
                    format!("truthy value \"{val}\" should be quoted or use true/false"),
                ));
            }
        } else if trimmed.starts_with("- ") || trimmed == "-" {
            seen_keys.retain(|&level, _| level < lead_ws);
        }
    }

    if !text.is_empty() && !text.ends_with('\n') {
        out.push(Finding::new(
            "yamllint",
            "new-line-at-end-of-file",
            Severity::Warning,
            file,
            text.lines().count().max(1),
            1,
            "no new line character at the end of file",
        ));
    }
}

/// Conservative idempotent YAML formatter: normalizes CRLF, trailing whitespace,
/// colon spacing on simple mappings, and single trailing newline while preserving
/// comments, quotes, anchors, and block scalars verbatim.
pub fn format_yaml(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(text.len());
    let mut block_indent: Option<usize> = None;
    let mut blank_run = 0usize;

    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim();
        if let Some(bi) = block_indent {
            if trimmed.is_empty() {
                out.push('\n');
                continue;
            }
            let cur_indent = line.bytes().take_while(|&b| b == b' ').count();
            if cur_indent > bi {
                out.push_str(line.trim_end_matches([' ', '\t']));
                out.push('\n');
                continue;
            }
            block_indent = None;
        }
        if trimmed.is_empty() {
            blank_run += 1;
            if blank_run == 1 {
                out.push('\n');
            }
            continue;
        }
        blank_run = 0;
        let rtrim = line.trim_end_matches([' ', '\t']);
        if let Some((indent, _key, rest)) = parse_mapping_key(rtrim) {
            if is_block_scalar_header(rest) {
                block_indent = Some(indent);
            }
            let colon_pos = rtrim.len() - rest.len();
            let before = rtrim[..colon_pos].trim_end();
            let after = rest.trim_start();
            if after.is_empty() {
                out.push_str(before);
            } else {
                out.push_str(before);
                out.push(' ');
                out.push_str(after);
            }
            out.push('\n');
        } else {
            out.push_str(rtrim);
            out.push('\n');
        }
    }
    while out.ends_with("\n\n") {
        out.pop();
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Native `yamlfmt` (`--check` / `-lint` reports diffs; `--fix` formats in place).
pub fn run_format(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let check = args.check_only || !args.fix;
    let mut report = ToolReport::new("yamlfmt", 1);

    for path in util::collect_files(&args.paths, is_yaml) {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let formatted = format_yaml(&content);
        if formatted != content {
            let rel = util::display_rel(&path, root);
            if check {
                report.findings.push(Finding::new(
                    "yamlfmt",
                    "formatting",
                    Severity::Error,
                    &rel,
                    1,
                    1,
                    "file would be reformatted by yamlfmt",
                ));
            } else {
                fs::write(&path, formatted).map_err(|e| format!("{}: {e}", path.display()))?;
                report.files_modified += 1;
            }
        }
    }
    report.sort_findings();
    Ok(report)
}
