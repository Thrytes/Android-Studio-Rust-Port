//! Native linters & formatters for Perl, Scala, Zig, Haskell, Clojure, Ruby, and PHP:
//! `perlcritic`, `scalafmt`, `zig-fmt`, `ormolu`, `hlint`, `clj-kondo`,
//! `rubocop`, `phpcs`, `php-cs-fixer`, and `phpstan`.

use std::fs;
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn run_brace_tool(tool: &str, width: usize, args: &ToolArgs, pred: fn(&Path) -> bool) -> Result<ToolReport, String> {
    let root = args.root();
    let check = args.check_only || !args.fix;
    let mut report = ToolReport::new(tool, 1);
    for path in util::collect_files(&args.paths, pred) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let formatted = crate::tools::brace::format_braces(&content, width);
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

pub fn run_scalafmt(args: &ToolArgs) -> Result<ToolReport, String> {
    run_brace_tool("scalafmt", 2, args, |p| matches!(util::ext_lower(p).as_str(), "scala" | "sc" | "sbt"))
}

pub fn run_zig_fmt(args: &ToolArgs) -> Result<ToolReport, String> {
    run_brace_tool("zig-fmt", 4, args, |p| util::ext_lower(p) == "zig")
}

pub fn run_php_cs_fixer(args: &ToolArgs) -> Result<ToolReport, String> {
    run_brace_tool("php-cs-fixer", 4, args, |p| util::ext_lower(p) == "php")
}

pub fn run_ormolu(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let check = args.check_only || !args.fix;
    let mut report = ToolReport::new("ormolu", 1);
    for path in util::collect_files(&args.paths, |p| matches!(util::ext_lower(p).as_str(), "hs" | "lhs")) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let formatted: String = content
            .lines()
            .map(|l| l.trim_end_matches([' ', '\t']).replace('\t', "  "))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        if formatted != content {
            let rel = util::display_rel(&path, root);
            if check {
                report.findings.push(Finding::new(
                    "ormolu",
                    "formatting",
                    Severity::Error,
                    &rel,
                    1,
                    1,
                    "file would be reformatted by ormolu",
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

pub fn run_hlint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("hlint", 1);
    for path in util::collect_files(&args.paths, |p| matches!(util::ext_lower(p).as_str(), "hs" | "lhs")) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let code = line.split("--").next().unwrap_or(line);
            if code.contains("== True") || code.contains("== False") {
                report.findings.push(Finding::new("hlint", "Redundant ==" , Severity::Warning, &rel, line_no, 1, "Redundant boolean comparison"));
            }
            if code.contains("length ") && code.contains("== 0") {
                report.findings.push(Finding::new("hlint", "Use null", Severity::Warning, &rel, line_no, 1, "Use 'null' instead of 'length x == 0'"));
            }
            if code.contains("head ") || code.contains("tail ") {
                report.findings.push(Finding::new("hlint", "Avoid partial function", Severity::Info, &rel, line_no, 1, "Avoid partial functions head/tail"));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_clj_kondo(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("clj-kondo", 2);
    for path in util::collect_files(&args.paths, |p| matches!(util::ext_lower(p).as_str(), "clj" | "cljs" | "cljc" | "edn")) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let mut stack = Vec::new();
        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let code = line.split(';').next().unwrap_or(line);
            if code.contains("(do ") && code.matches('(').count() == 2 {
                report.findings.push(Finding::new("clj-kondo", "redundant-do", Severity::Info, &rel, line_no, 1, "redundant do"));
            }
            for ch in code.bytes() {
                match ch {
                    b'(' | b'[' | b'{' => stack.push((ch, line_no)),
                    b')' => if stack.pop().map(|x| x.0) != Some(b'(') {
                        report.findings.push(Finding::new("clj-kondo", "syntax", Severity::Error, &rel, line_no, 1, "unmatched ')'"));
                    },
                    b']' => if stack.pop().map(|x| x.0) != Some(b'[') {
                        report.findings.push(Finding::new("clj-kondo", "syntax", Severity::Error, &rel, line_no, 1, "unmatched ']'"));
                    },
                    b'}' => if stack.pop().map(|x| x.0) != Some(b'{') {
                        report.findings.push(Finding::new("clj-kondo", "syntax", Severity::Error, &rel, line_no, 1, "unmatched '}'"));
                    },
                    _ => {}
                }
            }
        }
        for (ch, line_no) in stack {
            report.findings.push(Finding::new("clj-kondo", "syntax", Severity::Error, &rel, line_no, 1, format!("unclosed '{}'", ch as char)));
        }
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_perlcritic(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("perlcritic", 2);
    for path in util::collect_files(&args.paths, |p| matches!(util::ext_lower(p).as_str(), "pl" | "pm")) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        if !content.contains("use strict") {
            report.findings.push(Finding::new("perlcritic", "TestingAndDebugging::RequireUseStrict", Severity::Error, &rel, 1, 1, "Code before strictures are enabled"));
        }
        if !content.contains("use warnings") {
            report.findings.push(Finding::new("perlcritic", "TestingAndDebugging::RequireUseWarnings", Severity::Warning, &rel, 1, 1, "Code before warnings are enabled"));
        }
        for (idx, line) in content.lines().enumerate() {
            let code = line.split('#').next().unwrap_or(line);
            if code.contains("eval ") || code.contains("eval(") {
                report.findings.push(Finding::new("perlcritic", "BuiltinFunctions::ProhibitStringyEval", Severity::Error, &rel, idx + 1, 1, "Expression form of eval"));
            }
            if code.contains('`') {
                report.findings.push(Finding::new("perlcritic", "InputOutput::ProhibitBacktickOperators", Severity::Info, &rel, idx + 1, 1, "Use IPC/system instead of backticks"));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_rubocop(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let max_len = args.max_line_length.unwrap_or(120);
    let mut report = ToolReport::new("rubocop", 1);
    for path in util::collect_files(&args.paths, |p| util::ext_lower(p) == "rb") {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        if !content.contains("frozen_string_literal: true") {
            report.findings.push(Finding::new("rubocop", "Style/FrozenStringLiteralComment", Severity::Info, &rel, 1, 1, "Missing frozen string literal comment"));
        }
        for (idx, raw) in content.split('\n').enumerate() {
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            let line_no = idx + 1;
            if line.ends_with(' ') || line.ends_with('\t') {
                report.findings.push(Finding::new("rubocop", "Layout/TrailingWhitespace", Severity::Warning, &rel, line_no, 1, "Trailing whitespace detected"));
            }
            if line.chars().count() > max_len {
                report.findings.push(Finding::new("rubocop", "Layout/LineLength", Severity::Warning, &rel, line_no, max_len + 1, format!("Line is too long ({} > {max_len})", line.chars().count())));
            }
            if line.contains("eval(") {
                report.findings.push(Finding::new("rubocop", "Security/Eval", Severity::Error, &rel, line_no, 1, "The use of eval is a serious security risk"));
            }
            if line.trim() == "binding.pry" || line.trim() == "byebug" {
                report.findings.push(Finding::new("rubocop", "Lint/Debugger", Severity::Warning, &rel, line_no, 1, "Remove debugger entry point"));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_phpcs(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let max_len = args.max_line_length.unwrap_or(120);
    let mut report = ToolReport::new("phpcs", 2);
    for path in util::collect_files(&args.paths, |p| util::ext_lower(p) == "php") {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        for (idx, raw) in content.split('\n').enumerate() {
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            let line_no = idx + 1;
            if line.ends_with(' ') || line.ends_with('\t') {
                report.findings.push(Finding::new("phpcs", "Squiz.WhiteSpace.SuperfluousWhitespace", Severity::Warning, &rel, line_no, 1, "Whitespace found at end of line"));
            }
            if line.contains('\t') {
                report.findings.push(Finding::new("phpcs", "Generic.WhiteSpace.DisallowTabIndent", Severity::Warning, &rel, line_no, 1, "Spaces must be used to indent lines; tabs are not allowed"));
            }
            if line.chars().count() > max_len {
                report.findings.push(Finding::new("phpcs", "Generic.Files.LineLength", Severity::Warning, &rel, line_no, max_len + 1, format!("Line exceeds {max_len} characters")));
            }
        }
        if !content.ends_with('\n') {
            report.findings.push(Finding::new("phpcs", "PSR2.Files.EndFileNewline", Severity::Warning, &rel, content.lines().count().max(1), 1, "Expected 1 newline at end of file"));
        }
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_phpstan(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("phpstan", 1);
    for path in util::collect_files(&args.paths, |p| util::ext_lower(p) == "php") {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let code = line.split("//").next().unwrap_or(line);
            if code.contains("eval(") {
                report.findings.push(Finding::new("phpstan", "security.eval", Severity::Error, &rel, line_no, 1, "Avoid eval()"));
            }
            if code.contains("var_dump(") || code.contains("print_r(") {
                report.findings.push(Finding::new("phpstan", "debug.call", Severity::Warning, &rel, line_no, 1, "Remove debug output call"));
            }
            if code.contains(" == ") && !code.contains(" === ") {
                report.findings.push(Finding::new("phpstan", "comparison.loose", Severity::Info, &rel, line_no, 1, "Prefer strict '===' comparison"));
            }
            if code.contains("catch") && code.contains("{}") {
                report.findings.push(Finding::new("phpstan", "empty.catch", Severity::Warning, &rel, line_no, 1, "Empty catch block"));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}
