//! Native C/C++, Java, and Kotlin formatters & linters:
//! `clang-format`, `google-java-format`, `ktfmt`, `ktlint`, `detekt`, `checkstyle`.

use std::fs;
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_cpp(path: &Path) -> bool {
    matches!(
        util::ext_lower(path).as_str(),
        "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx"
    )
}

fn is_java(path: &Path) -> bool {
    util::ext_lower(path) == "java"
}

fn is_kotlin(path: &Path) -> bool {
    matches!(util::ext_lower(path).as_str(), "kt" | "kts")
}

/// Count brace delta outside strings and single-line comments.
fn brace_delta(line: &str) -> (usize, i32) {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    let mut leading_close = 0usize;
    let mut saw_code = false;
    let mut delta = 0i32;

    while i < bytes.len() {
        match quote {
            Some(q) => {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == q {
                    quote = None;
                }
            }
            None => match bytes[i] {
                b'/' if bytes.get(i + 1) == Some(&b'/') => break,
                b'"' | b'\'' => {
                    saw_code = true;
                    quote = Some(bytes[i]);
                }
                b'{' => {
                    saw_code = true;
                    delta += 1;
                }
                b'}' => {
                    if !saw_code {
                        leading_close += 1;
                    }
                    delta -= 1;
                }
                b if !b.is_ascii_whitespace() => saw_code = true,
                _ => {}
            },
        }
        i += 1;
    }
    (leading_close, delta)
}

/// Conservative brace-indentation formatter (preserves strings, comments, CRLF/LF).
pub fn format_braces(text: &str, indent_width: usize) -> String {
    if text.is_empty() {
        return String::new();
    }
    let crlf = text.contains("\r\n") && !text.replace("\r\n", "").contains('\n');
    let mut out = String::with_capacity(text.len());
    let mut depth = 0i32;
    let mut in_block_comment = false;

    for raw in text.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let rtrim = line.trim_end_matches([' ', '\t']);
        let trimmed = rtrim.trim_start_matches([' ', '\t']);

        if in_block_comment {
            out.push_str(rtrim);
            out.push('\n');
            if trimmed.contains("*/") {
                in_block_comment = false;
            }
            continue;
        }
        if trimmed.is_empty() {
            out.push('\n');
            continue;
        }
        if trimmed.starts_with("/*") {
            let spaces = " ".repeat((depth.max(0) as usize) * indent_width);
            out.push_str(&spaces);
            out.push_str(trimmed);
            out.push('\n');
            if !trimmed.contains("*/") {
                in_block_comment = true;
            }
            continue;
        }
        if trimmed.starts_with('#') {
            out.push_str(trimmed);
            out.push('\n');
            continue;
        }
        let (leading_close, delta) = brace_delta(trimmed);
        let effective = (depth - leading_close as i32).max(0) as usize;
        out.push_str(&" ".repeat(effective * indent_width));
        out.push_str(trimmed);
        out.push('\n');
        depth = (depth + delta).max(0);
    }

    if crlf {
        out.replace('\n', "\r\n")
    } else {
        out
    }
}

fn run_brace_formatter(
    tool: &str,
    indent_width: usize,
    args: &ToolArgs,
    predicate: fn(&Path) -> bool,
) -> Result<ToolReport, String> {
    let root = args.root();
    let check = args.check_only || !args.fix;
    let mut report = ToolReport::new(tool, 1);

    for path in util::collect_files(&args.paths, predicate) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let formatted = format_braces(&content, indent_width);
        if formatted != content {
            let rel = util::display_rel(&path, root);
            if check {
                report.findings.push(Finding::new(
                    tool,
                    "formatting",
                    Severity::Error,
                    &rel,
                    1,
                    1,
                    format!("file would be reformatted by {tool}"),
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

pub fn run_clang_format(args: &ToolArgs) -> Result<ToolReport, String> {
    run_brace_formatter("clang-format", 2, args, is_cpp)
}

pub fn run_google_java_format(args: &ToolArgs) -> Result<ToolReport, String> {
    run_brace_formatter("google-java-format", 2, args, is_java)
}

pub fn run_ktfmt(args: &ToolArgs) -> Result<ToolReport, String> {
    run_brace_formatter("ktfmt", 2, args, is_kotlin)
}

fn lint_jvm_style(
    tool: &str,
    text: &str,
    file: &str,
    max_len: usize,
    is_kt: bool,
    out: &mut Vec<Finding>,
) {
    let mut blank_run = 0usize;
    for (idx, raw) in text.split('\n').enumerate() {
        let line_no = idx + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim();

        if trimmed.is_empty() {
            blank_run += 1;
            if is_kt && blank_run > 1 {
                out.push(Finding::new(
                    tool,
                    "no-consecutive-blank-lines",
                    Severity::Warning,
                    file,
                    line_no,
                    1,
                    "Needless blank line(s)",
                ));
            }
            continue;
        }
        blank_run = 0;

        if line.ends_with(' ') || line.ends_with('\t') {
            out.push(Finding::new(
                tool,
                "no-trailing-spaces",
                Severity::Warning,
                file,
                line_no,
                line.trim_end().chars().count() + 1,
                "Trailing space(s)",
            ));
        }
        if line.contains('\t') {
            out.push(Finding::new(
                tool,
                "no-tab-character",
                Severity::Warning,
                file,
                line_no,
                line.find('\t').unwrap_or(0) + 1,
                "Tab character found; use spaces",
            ));
        }
        if max_len > 0 && line.chars().count() > max_len {
            out.push(Finding::new(
                tool,
                "max-line-length",
                Severity::Warning,
                file,
                line_no,
                max_len + 1,
                format!("Line length {} exceeds {max_len}", line.chars().count()),
            ));
        }
        if trimmed.starts_with("import ") && trimmed.contains(".*") {
            out.push(Finding::new(
                tool,
                if is_kt { "no-wildcard-imports" } else { "AvoidStarImport" },
                Severity::Warning,
                file,
                line_no,
                1,
                "Wildcard import",
            ));
        }
        if is_kt && trimmed.ends_with(';') {
            out.push(Finding::new(
                tool,
                "no-semi",
                Severity::Warning,
                file,
                line_no,
                line.len(),
                "Unnecessary semicolon",
            ));
        }
        if trimmed.contains("catch") && trimmed.contains("{}") {
            out.push(Finding::new(
                tool,
                "EmptyCatchBlock",
                Severity::Warning,
                file,
                line_no,
                1,
                "Empty catch block",
            ));
        }
    }
    if !text.is_empty() && !text.ends_with('\n') {
        out.push(Finding::new(
            tool,
            "final-newline",
            Severity::Warning,
            file,
            text.lines().count().max(1),
            1,
            "File must end with a newline",
        ));
    }
}

pub fn run_ktlint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let max_len = args.max_line_length.unwrap_or(100);
    let mut report = ToolReport::new("ktlint", 1);
    for path in util::collect_files(&args.paths, is_kotlin) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_jvm_style("ktlint", &content, &rel, max_len, true, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_checkstyle(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let max_len = args.max_line_length.unwrap_or(100);
    let mut report = ToolReport::new("checkstyle", 1);
    for path in util::collect_files(&args.paths, is_java) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_jvm_style("checkstyle", &content, &rel, max_len, false, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_detekt(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let max_len = args.max_line_length.unwrap_or(120);
    let mut report = ToolReport::new("detekt", 1);
    for path in util::collect_files(&args.paths, is_kotlin) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let lines: Vec<&str> = content.lines().collect();
        let mut fn_count = 0usize;
        let mut depth = 0i32;

        for (idx, line) in lines.iter().enumerate() {
            let line_no = idx + 1;
            let trimmed = line.trim();
            if line.chars().count() > max_len {
                report.findings.push(Finding::new(
                    "detekt",
                    "MaxLineLength",
                    Severity::Warning,
                    &rel,
                    line_no,
                    max_len + 1,
                    format!("Line detected that is longer than the defined maximum ({max_len})"),
                ));
            }
            if trimmed.starts_with("import ") && trimmed.contains(".*") {
                report.findings.push(Finding::new(
                    "detekt",
                    "WildcardImport",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Wildcard import detected",
                ));
            }
            if trimmed.starts_with("fun ") || trimmed.contains(" fun ") {
                fn_count += 1;
            }
            if trimmed.contains("println(") {
                report.findings.push(Finding::new(
                    "detekt",
                    "ForbiddenMethodCall",
                    Severity::Info,
                    &rel,
                    line_no,
                    1,
                    "Avoid println() in production code",
                ));
            }
            if trimmed.contains("catch") && trimmed.contains("{}") {
                report.findings.push(Finding::new(
                    "detekt",
                    "EmptyCatchBlock",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "This empty block of code can be removed",
                ));
            }
            let (_, delta) = brace_delta(trimmed);
            depth = (depth + delta).max(0);
            if depth >= 5 {
                report.findings.push(Finding::new(
                    "detekt",
                    "NestedBlockDepth",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    format!("Block nesting depth {depth} exceeds threshold 4"),
                ));
            }
        }
        if fn_count > 15 {
            report.findings.push(Finding::new(
                "detekt",
                "TooManyFunctions",
                Severity::Warning,
                &rel,
                1,
                1,
                format!("File contains {fn_count} functions (threshold 15)"),
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}
