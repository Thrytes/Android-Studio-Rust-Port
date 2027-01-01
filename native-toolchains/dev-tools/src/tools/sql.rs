//! Native `sqlfluff`: SQL syntax and style linter.

use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

const KEYWORDS: &[&str] = &[
    "select", "from", "where", "and", "or", "not", "in", "is", "null", "join", "inner", "left",
    "right", "full", "outer", "cross", "on", "as", "group", "by", "order", "having", "limit",
    "offset", "insert", "into", "values", "update", "set", "delete", "create", "table", "drop",
    "alter", "add", "primary", "key", "foreign", "references", "distinct", "union", "all",
    "case", "when", "then", "else", "end", "exists", "between", "like", "asc", "desc", "with",
];

fn is_sql(path: &Path) -> bool {
    util::ext_lower(path) == "sql"
}

fn lint_sql(text: &str, file: &str, max_len: usize, out: &mut Vec<Finding>) {
    let mut upper_kw = 0usize;
    let mut lower_kw = 0usize;
    let mut paren_depth: i32 = 0;
    let mut in_block_comment = false;
    let mut has_statement = false;

    for (idx, raw) in text.split('\n').enumerate() {
        let line_no = idx + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);

        if line.ends_with(' ') || line.ends_with('\t') {
            out.push(Finding::new(
                "sqlfluff",
                "LT01",
                Severity::Warning,
                file,
                line_no,
                line.trim_end().chars().count() + 1,
                "trailing whitespace",
            ));
        }
        if line.contains('\t') {
            out.push(Finding::new(
                "sqlfluff",
                "LT02",
                Severity::Warning,
                file,
                line_no,
                line.find('\t').unwrap_or(0) + 1,
                "tab character used instead of spaces",
            ));
        }
        if max_len > 0 && line.chars().count() > max_len {
            out.push(Finding::new(
                "sqlfluff",
                "LT05",
                Severity::Info,
                file,
                line_no,
                max_len + 1,
                format!("line too long ({} > {max_len} characters)", line.chars().count()),
            ));
        }

        let bytes = line.as_bytes();
        let mut i = 0usize;
        let mut in_single = false;
        let mut in_double = false;
        while i < bytes.len() {
            if in_block_comment {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    in_block_comment = false;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if in_single {
                if bytes[i] == b'\'' {
                    if bytes.get(i + 1) == Some(&b'\'') {
                        i += 2;
                        continue;
                    }
                    in_single = false;
                }
                i += 1;
                continue;
            }
            if in_double {
                if bytes[i] == b'"' {
                    in_double = false;
                }
                i += 1;
                continue;
            }
            match bytes[i] {
                b'-' if bytes.get(i + 1) == Some(&b'-') => break,
                b'/' if bytes.get(i + 1) == Some(&b'*') => {
                    in_block_comment = true;
                    i += 2;
                }
                b'\'' => {
                    in_single = true;
                    i += 1;
                }
                b'"' => {
                    in_double = true;
                    i += 1;
                }
                b'(' => {
                    paren_depth += 1;
                    i += 1;
                }
                b')' => {
                    paren_depth -= 1;
                    if paren_depth < 0 {
                        out.push(Finding::new(
                            "sqlfluff",
                            "PRS",
                            Severity::Error,
                            file,
                            line_no,
                            i + 1,
                            "unmatched closing parenthesis ')'",
                        ));
                        paren_depth = 0;
                    }
                    i += 1;
                }
                b'*' => {
                    let before = line[..i].trim_end().to_ascii_uppercase();
                    if before.ends_with("SELECT") || before.ends_with("SELECT DISTINCT") {
                        out.push(Finding::new(
                            "sqlfluff",
                            "AM04",
                            Severity::Warning,
                            file,
                            line_no,
                            i + 1,
                            "avoid SELECT *; specify columns explicitly",
                        ));
                    }
                    i += 1;
                }
                b if b.is_ascii_alphabetic() || b == b'_' => {
                    let start = i;
                    while i < bytes.len()
                        && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                    {
                        i += 1;
                    }
                    let word = &line[start..i];
                    let low = word.to_ascii_lowercase();
                    if KEYWORDS.contains(&low.as_str()) {
                        has_statement = true;
                        if word == word.to_ascii_uppercase() {
                            upper_kw += 1;
                        } else if word == low {
                            lower_kw += 1;
                        } else {
                            out.push(Finding::new(
                                "sqlfluff",
                                "CP01",
                                Severity::Warning,
                                file,
                                line_no,
                                start + 1,
                                format!("inconsistent keyword casing \"{word}\""),
                            ));
                        }
                    }
                }
                _ => i += 1,
            }
        }
        if in_single {
            out.push(Finding::new(
                "sqlfluff",
                "PRS",
                Severity::Error,
                file,
                line_no,
                1,
                "unterminated single-quoted string literal",
            ));
        }
    }

    if in_block_comment {
        out.push(Finding::new(
            "sqlfluff",
            "PRS",
            Severity::Error,
            file,
            text.lines().count().max(1),
            1,
            "unterminated block comment",
        ));
    }
    if paren_depth > 0 {
        out.push(Finding::new(
            "sqlfluff",
            "PRS",
            Severity::Error,
            file,
            text.lines().count().max(1),
            1,
            format!("{paren_depth} unclosed parenthesis(es)"),
        ));
    }
    if upper_kw > 0 && lower_kw > 0 {
        out.push(Finding::new(
            "sqlfluff",
            "CP01",
            Severity::Warning,
            file,
            1,
            1,
            format!(
                "mixed SQL keyword casing ({upper_kw} uppercase, {lower_kw} lowercase)"
            ),
        ));
    }
    if has_statement && !text.trim_end().ends_with(';') {
        out.push(Finding::new(
            "sqlfluff",
            "LT12",
            Severity::Info,
            file,
            text.lines().count().max(1),
            1,
            "SQL statement should end with a semicolon",
        ));
    }
    if !text.is_empty() && !text.ends_with('\n') {
        out.push(Finding::new(
            "sqlfluff",
            "LT12",
            Severity::Warning,
            file,
            text.lines().count().max(1),
            1,
            "files must end with a single trailing newline",
        ));
    }
}

pub fn run(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let max_len = args.max_line_length.unwrap_or(100);
    let mut report = ToolReport::new("sqlfluff", 1);

    for path in util::collect_files(&args.paths, is_sql) {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_sql(&content, &rel, max_len, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}
