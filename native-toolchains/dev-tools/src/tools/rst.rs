//! Native reStructuredText checkers: `doc8` and `rstcheck`.

use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_rst(path: &Path) -> bool {
    matches!(util::ext_lower(path).as_str(), "rst" | "rest")
}

fn is_adornment_char(c: char) -> bool {
    matches!(
        c,
        '=' | '-' | '`' | ':' | '.' | '\'' | '"' | '~' | '^' | '_' | '*' | '+' | '#'
    )
}

fn adornment_line(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_end();
    if trimmed.len() < 2 {
        return None;
    }
    let first = trimmed.chars().next()?;
    if !is_adornment_char(first) {
        return None;
    }
    if trimmed.chars().all(|c| c == first) {
        Some((first, trimmed.chars().count()))
    } else {
        None
    }
}

/// Native `doc8` style checker for `.rst` files.
pub fn run_doc8(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let max_len = args.max_line_length.unwrap_or(79);
    let mut report = ToolReport::new("doc8", 1);

    for path in util::collect_files(&args.paths, is_rst) {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let lines: Vec<&str> = content.split('\n').collect();

        for (idx, raw) in lines.iter().enumerate() {
            let line_no = idx + 1;
            let has_cr = raw.ends_with('\r');
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            if has_cr {
                report.findings.push(Finding::new(
                    "doc8",
                    "D004",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "carriage return (CRLF) line ending found",
                ));
            }
            if line.ends_with(' ') || line.ends_with('\t') {
                report.findings.push(Finding::new(
                    "doc8",
                    "D002",
                    Severity::Warning,
                    &rel,
                    line_no,
                    line.trim_end().chars().count() + 1,
                    "trailing whitespace",
                ));
            }
            if line.contains('\t') {
                report.findings.push(Finding::new(
                    "doc8",
                    "D003",
                    Severity::Warning,
                    &rel,
                    line_no,
                    line.find('\t').unwrap_or(0) + 1,
                    "tabulation used for indentation",
                ));
            }
            if line.chars().count() > max_len && !line.trim_start().starts_with(".. ") {
                report.findings.push(Finding::new(
                    "doc8",
                    "D001",
                    Severity::Warning,
                    &rel,
                    line_no,
                    max_len + 1,
                    format!("line too long ({} > {max_len} characters)", line.chars().count()),
                ));
            }
        }
        if !content.is_empty() && !content.ends_with('\n') {
            report.findings.push(Finding::new(
                "doc8",
                "D005",
                Severity::Warning,
                &rel,
                lines.len().max(1),
                1,
                "no newline at end of file",
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `rstcheck` syntax validator for `.rst` files.
pub fn run_rstcheck(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("rstcheck", 1);

    for path in util::collect_files(&args.paths, is_rst) {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let lines: Vec<&str> = content.lines().collect();

        for idx in 0..lines.len() {
            let line_no = idx + 1;
            let line = lines[idx];
            let trimmed = line.trim_end();

            // Section title underline length check.
            if let Some((_, len)) = adornment_line(trimmed) {
                if idx > 0 {
                    let prev = lines[idx - 1].trim_end();
                    let prev_len = prev.chars().count();
                    if !prev.is_empty()
                        && adornment_line(prev).is_none()
                        && !prev.trim_start().starts_with("..")
                        && len < prev_len
                    {
                        report.findings.push(Finding::new(
                            "rstcheck",
                            "title-underline-short",
                            Severity::Warning,
                            &rel,
                            line_no,
                            1,
                            format!(
                                "Title underline too short ({len} < {prev_len}) for \"{prev}\""
                            ),
                        ));
                    }
                }
            }

            // Directive syntax check (`.. name:: ...`).
            if let Some(rest) = trimmed.strip_prefix(".. ") {
                if let Some(sep) = rest.find("::") {
                    let name = rest[..sep].trim();
                    if name.is_empty()
                        || !name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                    {
                        report.findings.push(Finding::new(
                            "rstcheck",
                            "malformed-directive",
                            Severity::Error,
                            &rel,
                            line_no,
                            1,
                            format!("invalid directive name \"{name}\""),
                        ));
                    }
                }
            }

            // Inline double-backtick literal balance check.
            let doubles = trimmed.matches("``").count();
            if doubles % 2 != 0 && !trimmed.trim_start().starts_with("..") {
                report.findings.push(Finding::new(
                    "rstcheck",
                    "inline-literal-mismatch",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "unmatched inline literal marker (``)",
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}
