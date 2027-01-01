//! Native Shell tools: `shellcheck` and `shfmt`.

use std::fs;
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_shell(path: &Path) -> bool {
    let ext = util::ext_lower(path);
    let name = util::name_lower(path);
    matches!(ext.as_str(), "sh" | "bash" | "zsh" | "ksh")
        || matches!(name.as_str(), ".bashrc" | ".bash_profile" | ".zshrc")
}

fn lint_shell(text: &str, file: &str, out: &mut Vec<Finding>) {
    let lines: Vec<&str> = text.lines().collect();
    if let Some(first) = lines.first() {
        if !first.starts_with("#!") {
            out.push(Finding::new(
                "shellcheck",
                "SC2148",
                Severity::Error,
                file,
                1,
                1,
                "Tips depend on target shell and yours is unknown; add a shebang",
            ));
        }
    }

    for (idx, line) in lines.iter().enumerate() {
        let line_no = idx + 1;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.contains('`') && !trimmed.contains("\\`") {
            out.push(Finding::new(
                "shellcheck",
                "SC2006",
                Severity::Info,
                file,
                line_no,
                1,
                "Use $(...) notation instead of legacy backticks `...`",
            ));
        }
        if (trimmed.starts_with("cd ") || trimmed.contains("&& cd ") || trimmed.contains("; cd "))
            && !trimmed.contains("||")
        {
            out.push(Finding::new(
                "shellcheck",
                "SC2164",
                Severity::Warning,
                file,
                line_no,
                1,
                "Use 'cd ... || exit' in case cd fails",
            ));
        }
        if trimmed.contains("if [ $?") || trimmed.contains("if [ \"$?\"") {
            out.push(Finding::new(
                "shellcheck",
                "SC2181",
                Severity::Info,
                file,
                line_no,
                1,
                "Check exit code directly with e.g. 'if ! mycmd;', not indirectly with $?",
            ));
        }
        // Detect simple unquoted `$VAR` outside double/single quotes.
        let bytes = line.as_bytes();
        let mut in_single = false;
        let mut in_double = false;
        let mut i = 0usize;
        while i < bytes.len() {
            match bytes[i] {
                b'\'' if !in_double => in_single = !in_single,
                b'"' if !in_single => in_double = !in_double,
                b'#' if !in_single && !in_double => break,
                b'$' if !in_single && !in_double => {
                    if bytes.get(i + 1) == Some(&b'(') {
                        out.push(Finding::new(
                            "shellcheck",
                            "SC2046",
                            Severity::Warning,
                            file,
                            line_no,
                            i + 1,
                            "Quote command substitution to prevent word splitting",
                        ));
                    } else if bytes.get(i + 1).is_some_and(|b| b.is_ascii_alphabetic() || *b == b'{' || *b == b'_') {
                        out.push(Finding::new(
                            "shellcheck",
                            "SC2086",
                            Severity::Info,
                            file,
                            line_no,
                            i + 1,
                            "Double quote to prevent globbing and word splitting",
                        ));
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

pub fn format_shell(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(text.len());
    let mut depth = 0i32;

    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            out.push('\n');
            continue;
        }
        let dec = matches!(
            trimmed,
            "fi" | "done" | "esac" | "elif" | "else" | "}"
        ) || trimmed.starts_with("elif ")
            || trimmed.starts_with("else ")
            || trimmed.starts_with(";;");
        if dec && trimmed != ";;" {
            depth = (depth - 1).max(0);
        }
        out.push_str(&"  ".repeat(depth as usize));
        out.push_str(trimmed);
        out.push('\n');

        let inc = trimmed.ends_with(" then")
            || trimmed == "then"
            || trimmed.ends_with(" do")
            || trimmed == "do"
            || trimmed.ends_with('{')
            || trimmed.starts_with("else")
            || trimmed.starts_with("elif ");
        if inc && !trimmed.contains("; fi") && !trimmed.contains("; done") {
            depth += 1;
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

pub fn run_shellcheck(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("shellcheck", 1);
    for path in util::collect_files(&args.paths, is_shell) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_shell(&content, &rel, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_shfmt(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let check = args.check_only || !args.fix;
    let mut report = ToolReport::new("shfmt", 1);
    for path in util::collect_files(&args.paths, is_shell) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let formatted = format_shell(&content);
        if formatted != content {
            let rel = util::display_rel(&path, root);
            if check {
                report.findings.push(Finding::new(
                    "shfmt",
                    "formatting",
                    Severity::Error,
                    &rel,
                    1,
                    1,
                    "file would be reformatted by shfmt",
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
