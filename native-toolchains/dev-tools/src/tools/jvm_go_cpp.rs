//! Native Java, Go, C++, and Protobuf static analyzers & formatters:
//! `spotbugs`, `golangci-lint`, `staticcheck`, `go-vet`, `gofmt`, `clang-tidy`, and `buf`.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_go(p: &Path) -> bool {
    util::ext_lower(p) == "go"
}
fn is_java(p: &Path) -> bool {
    util::ext_lower(p) == "java"
}
fn is_cpp(p: &Path) -> bool {
    matches!(
        util::ext_lower(p).as_str(),
        "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx"
    )
}

/// Native `spotbugs` Java bug-pattern detector.
pub fn run_spotbugs(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("spotbugs", 1);
    for path in util::collect_files(&args.paths, is_java) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let t = line.trim();
            if t.contains("catch (Exception") && t.contains("{}") {
                report.findings.push(Finding::new(
                    "spotbugs",
                    "DE_MIGHT_IGNORE",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Method might ignore exception",
                ));
            }
            if t.contains("new String(") || t.contains(".getBytes()") {
                report.findings.push(Finding::new(
                    "spotbugs",
                    "DM_DEFAULT_ENCODING",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Reliance on default platform encoding; pass StandardCharsets.UTF_8",
                ));
            }
            if t.contains("== \"") || t.contains("!= \"") {
                report.findings.push(Finding::new(
                    "spotbugs",
                    "ES_COMPARING_STRINGS_WITH_EQ",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Comparison of String objects using == or !=",
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

fn lint_go(tool: &str, text: &str, file: &str, out: &mut Vec<Finding>) {
    let mut has_pkg_comment = false;
    for (idx, line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let t = line.trim();
        if t.starts_with("// Package ") {
            has_pkg_comment = true;
        }
        if t.contains("== true") || t.contains("== false") || t.contains("!= true") || t.contains("!= false") {
            out.push(Finding::new(
                tool,
                "S1002",
                Severity::Info,
                file,
                line_no,
                1,
                "should omit comparison to bool constant",
            ));
        }
        if t.contains("fmt.Println(") && t.contains("%") {
            out.push(Finding::new(
                tool,
                "govet/printf",
                Severity::Warning,
                file,
                line_no,
                1,
                "fmt.Println call has possible formatting directive '%'",
            ));
        }
        if t.starts_with("_ = ") {
            out.push(Finding::new(
                tool,
                "errcheck",
                Severity::Info,
                file,
                line_no,
                1,
                "value explicitly discarded with blank identifier",
            ));
        }
        if t.contains("if ") && t.contains("{}") {
            out.push(Finding::new(
                tool,
                "SA9003",
                Severity::Warning,
                file,
                line_no,
                1,
                "empty branch",
            ));
        }
        if let Some((lhs, rhs)) = t.split_once(" = ") {
            if !lhs.trim().is_empty() && lhs.trim() == rhs.trim() {
                out.push(Finding::new(
                    tool,
                    "self-assign",
                    Severity::Warning,
                    file,
                    line_no,
                    1,
                    format!("self-assignment of {}", lhs.trim()),
                ));
            }
        }
    }
    if text.contains("package ") && !has_pkg_comment && !text.contains("package main") {
        out.push(Finding::new(
            tool,
            "ST1000",
            Severity::Info,
            file,
            1,
            1,
            "package should have a package comment",
        ));
    }
}

pub fn run_golangci_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("golangci-lint", 1);
    for path in util::collect_files(&args.paths, is_go) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_go("golangci-lint", &content, &rel, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_staticcheck(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("staticcheck", 1);
    for path in util::collect_files(&args.paths, is_go) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_go("staticcheck", &content, &rel, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_go_vet(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("go-vet", 1);
    for path in util::collect_files(&args.paths, is_go) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_go("go-vet", &content, &rel, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

/// Native `gofmt` (tab-indented brace formatting matching Go convention).
pub fn run_gofmt(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let check = args.check_only || !args.fix;
    let mut report = ToolReport::new("gofmt", 1);
    for path in util::collect_files(&args.paths, is_go) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let spaced = crate::tools::brace::format_braces(&content, 2);
        let formatted: String = spaced
            .lines()
            .map(|l| {
                let n = l.bytes().take_while(|&b| b == b' ').count() / 2;
                format!("{}{}", "\t".repeat(n), l.trim_start_matches(' '))
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        if formatted != content {
            let rel = util::display_rel(&path, root);
            if check {
                report.findings.push(Finding::new(
                    "gofmt",
                    "formatting",
                    Severity::Error,
                    &rel,
                    1,
                    1,
                    "file is not gofmt-formatted",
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

/// Native `clang-tidy` C++ modernizer and bugprone checks.
pub fn run_clang_tidy(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("clang-tidy", 1);
    for path in util::collect_files(&args.paths, is_cpp) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let code = line.split("//").next().unwrap_or(line).trim();
            if code.contains("NULL") {
                report.findings.push(Finding::new(
                    "clang-tidy",
                    "modernize-use-nullptr",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "use nullptr instead of NULL",
                ));
            }
            if code.contains("using namespace std;") {
                report.findings.push(Finding::new(
                    "clang-tidy",
                    "google-build-using-namespace",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "avoid 'using namespace std;'",
                ));
            }
            if code.contains(" new ") && !code.contains("make_unique") && !code.contains("make_shared") {
                report.findings.push(Finding::new(
                    "clang-tidy",
                    "cppcoreguidelines-owning-memory",
                    Severity::Info,
                    &rel,
                    line_no,
                    1,
                    "prefer std::make_unique / std::make_shared over raw new",
                ));
            }
            if code.contains("catch") && code.contains("{}") {
                report.findings.push(Finding::new(
                    "clang-tidy",
                    "bugprone-empty-catch",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "empty catch handler",
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `buf` Protobuf linter (reuses `protolint` + checks duplicate field numbers).
pub fn run_buf(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut r = crate::tools::langs::run_protolint(args)?;
    let root = args.root();
    for path in util::collect_files(&args.paths, |p| util::ext_lower(p) == "proto") {
        let Some(content) = util::read_text_file(&path)? else { continue };
        let rel = util::display_rel(&path, root);
        let mut nums = HashSet::new();
        for (idx, line) in content.lines().enumerate() {
            let t = line.split("//").next().unwrap_or(line).trim();
            if t.starts_with("message ") || t == "}" {
                nums.clear();
            } else if let Some((_, rhs)) = t.split_once('=') {
                let num = rhs.trim().trim_end_matches(';').trim();
                if num.chars().all(|c| c.is_ascii_digit()) && !num.is_empty() && !nums.insert(num.to_string()) {
                    r.findings.push(Finding::new(
                        "buf",
                        "DUPLICATE_FIELD_NUMBER",
                        Severity::Error,
                        &rel,
                        idx + 1,
                        1,
                        format!("duplicate field number {num}"),
                    ));
                }
            }
        }
    }
    r.tool = "buf".to_string();
    for f in &mut r.findings {
        f.tool = "buf".to_string();
    }
    r.sort_findings();
    Ok(r)
}
