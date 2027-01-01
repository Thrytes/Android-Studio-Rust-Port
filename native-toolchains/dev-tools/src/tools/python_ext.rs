//! Additional native Python tools: `vulture`, `pylint`, `black`, `ruff`,
//! `ruff-format`, `mypy`, and `pyright`.

use std::fs;
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_python(p: &Path) -> bool {
    matches!(util::ext_lower(p).as_str(), "py" | "pyi")
}

/// Conservative Python formatter used by `black` and `ruff-format`.
fn format_python(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut out = Vec::new();
    let mut blank_run = 0usize;
    for raw in text.lines() {
        let line = raw.trim_end_matches([' ', '\t']);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            blank_run += 1;
            continue;
        }
        let is_top_def = !line.starts_with(' ')
            && (trimmed.starts_with("def ") || trimmed.starts_with("class "));
        if !out.is_empty() {
            let need = if is_top_def { 2 } else { blank_run.min(1) };
            for _ in 0..need {
                out.push(String::new());
            }
        }
        blank_run = 0;
        out.push(line.to_string());
    }
    out.join("\n") + "\n"
}

fn run_py_formatter(tool: &str, args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let check = args.check_only || !args.fix;
    let mut report = ToolReport::new(tool, 1);
    for path in util::collect_files(&args.paths, is_python) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let formatted = format_python(&content);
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
                    format!("would reformat {rel}"),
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

pub fn run_black(args: &ToolArgs) -> Result<ToolReport, String> {
    run_py_formatter("black", args)
}

pub fn run_ruff_format(args: &ToolArgs) -> Result<ToolReport, String> {
    run_py_formatter("ruff-format", args)
}

pub fn run_ruff(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut r = crate::tools::python::run_flake8(args)?;
    let sec = crate::tools::python::run_bandit(args)?;
    r.files_scanned = r.files_scanned.max(sec.files_scanned);
    r.findings.extend(sec.findings);
    r.tool = "ruff".to_string();
    for f in &mut r.findings {
        f.tool = "ruff".to_string();
    }
    r.sort_findings();
    Ok(r)
}

pub fn run_pylint(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut r = crate::tools::python::run_flake8(args)?;
    let docs = crate::tools::python::run_pydocstyle(args)?;
    r.findings.extend(docs.findings);
    r.tool = "pylint".to_string();
    for f in &mut r.findings {
        f.tool = "pylint".to_string();
    }
    r.exit_code = 4;
    r.sort_findings();
    Ok(r)
}

/// Native `vulture`: detects unused top-level Python functions and classes across scanned files.
pub fn run_vulture(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("vulture", 3);
    let files = util::collect_files(&args.paths, is_python);
    let mut corpus = String::new();
    let mut defs: Vec<(String, String, String, usize)> = Vec::new();

    for path in &files {
        let Some(content) = util::read_text_file(path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(path, root);
        corpus.push_str(&content);
        corpus.push('\n');
        for (idx, line) in content.lines().enumerate() {
            if line.starts_with("def ") || line.starts_with("class ") {
                let kind = if line.starts_with("def ") { "function" } else { "class" };
                let rest = line.split_whitespace().nth(1).unwrap_or("");
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !name.is_empty()
                    && !name.starts_with("test_")
                    && !name.starts_with("__")
                    && name != "main"
                {
                    defs.push((rel.clone(), kind.to_string(), name, idx + 1));
                }
            }
        }
    }

    for (rel, kind, name, line_no) in defs {
        let mut count = 0usize;
        let bytes = corpus.as_bytes();
        let mut from = 0usize;
        while let Some(pos) = corpus[from..].find(&name) {
            let start = from + pos;
            let end = start + name.len();
            let l_ok = start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_');
            let r_ok = end == bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
            if l_ok && r_ok {
                count += 1;
            }
            from = end;
        }
        if count <= 1 {
            report.findings.push(Finding::new(
                "vulture",
                "unused-code",
                Severity::Warning,
                &rel,
                line_no,
                1,
                format!("unused {kind} '{name}'"),
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

fn check_py_types(tool: &str, args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new(tool, 1);

    for path in util::collect_files(&args.paths, is_python) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let lines: Vec<&str> = content.lines().collect();

        for (idx, line) in lines.iter().enumerate() {
            let line_no = idx + 1;
            let trimmed = line.trim();
            if trimmed.starts_with("def ") && trimmed.ends_with(':') {
                let sig = trimmed;
                let has_return = sig.contains("->");
                if !has_return && !sig.starts_with("def _") {
                    report.findings.push(Finding::new(
                        tool,
                        "no-untyped-def",
                        Severity::Warning,
                        &rel,
                        line_no,
                        1,
                        "Function is missing a return type annotation",
                    ));
                }
                if sig.contains(": int = None")
                    || sig.contains(": str = None")
                    || sig.contains(": bool = None")
                {
                    report.findings.push(Finding::new(
                        tool,
                        "incompatible-default",
                        Severity::Error,
                        &rel,
                        line_no,
                        1,
                        "Incompatible default for non-Optional parameter (use Optional[...] or | None)",
                    ));
                }
                if sig.contains("-> None:") {
                    let base = line.bytes().take_while(|&b| b == b' ').count();
                    for body in &lines[idx + 1..] {
                        let bt = body.trim();
                        if bt.is_empty() || bt.starts_with('#') {
                            continue;
                        }
                        if body.bytes().take_while(|&b| b == b' ').count() <= base {
                            break;
                        }
                        if let Some(val) = bt.strip_prefix("return ") {
                            if !val.trim().is_empty() && val.trim() != "None" {
                                report.findings.push(Finding::new(
                                    tool,
                                    "return-value",
                                    Severity::Error,
                                    &rel,
                                    line_no,
                                    1,
                                    "Function annotated '-> None' returns a value",
                                ));
                            }
                        }
                    }
                }
            }
            if trimmed.contains(": Any") || trimmed.contains("-> Any") {
                report.findings.push(Finding::new(
                    tool,
                    "explicit-any",
                    Severity::Info,
                    &rel,
                    line_no,
                    1,
                    "Avoid overly broad 'Any' type annotation",
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_mypy(args: &ToolArgs) -> Result<ToolReport, String> {
    check_py_types("mypy", args)
}

pub fn run_pyright(args: &ToolArgs) -> Result<ToolReport, String> {
    check_py_types("pyright", args)
}
