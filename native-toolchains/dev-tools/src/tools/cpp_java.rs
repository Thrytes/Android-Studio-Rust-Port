//! Native C/C++ and Java static analysis & style tools:
//! `cppcheck`, `cpplint`, and `pmd`.

use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_cpp(path: &Path) -> bool {
    matches!(
        util::ext_lower(path).as_str(),
        "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx"
    )
}

fn is_cpp_header(path: &Path) -> bool {
    matches!(util::ext_lower(path).as_str(), "h" | "hh" | "hpp" | "hxx")
}

fn is_java(path: &Path) -> bool {
    util::ext_lower(path) == "java"
}

fn strip_c_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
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
                b'"' | b'\'' => quote = Some(bytes[i]),
                b'/' if bytes.get(i + 1) == Some(&b'/') => return &line[..i],
                _ => {}
            },
        }
        i += 1;
    }
    line
}

/// Native `cppcheck`.
pub fn run_cppcheck(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("cppcheck", 1);
    let unsafe_calls: &[(&str, &str, Severity, &str)] = &[
        ("unsafeFunc", "gets(", Severity::Error, "gets() is unsafe and removed in C11; use fgets()"),
        ("unsafeFunc", "strcpy(", Severity::Warning, "strcpy() risks buffer overflow; prefer strncpy()/strlcpy()"),
        ("unsafeFunc", "strcat(", Severity::Warning, "strcat() risks buffer overflow; prefer strncat()"),
        ("unsafeFunc", "sprintf(", Severity::Warning, "sprintf() risks buffer overflow; use snprintf()"),
        ("unsafeFunc", "vsprintf(", Severity::Warning, "vsprintf() risks buffer overflow; use vsnprintf()"),
        ("systemCall", "system(", Severity::Warning, "avoid system() with untrusted input"),
        ("systemCall", "popen(", Severity::Warning, "avoid popen() with untrusted input"),
    ];

    for path in util::collect_files(&args.paths, is_cpp) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let mut pp_depth = 0i32;

        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let code = strip_c_comment(line);
            let trimmed = code.trim();

            if trimmed.starts_with("#if") {
                pp_depth += 1;
            } else if trimmed.starts_with("#endif") {
                pp_depth -= 1;
                if pp_depth < 0 {
                    report.findings.push(Finding::new(
                        "cppcheck",
                        "preprocessorError",
                        Severity::Error,
                        &rel,
                        line_no,
                        1,
                        "unmatched #endif directive",
                    ));
                    pp_depth = 0;
                }
            }

            for &(rule, needle, sev, msg) in unsafe_calls {
                if let Some(pos) = code.find(needle) {
                    let ok = pos == 0
                        || !(code.as_bytes()[pos - 1].is_ascii_alphanumeric()
                            || code.as_bytes()[pos - 1] == b'_'
                            || code.as_bytes()[pos - 1] == b'.');
                    if ok {
                        report.findings.push(Finding::new(
                            "cppcheck",
                            rule,
                            sev,
                            &rel,
                            line_no,
                            pos + 1,
                            msg,
                        ));
                    }
                }
            }
            if trimmed.contains("catch") && trimmed.contains("{}") {
                report.findings.push(Finding::new(
                    "cppcheck",
                    "emptyCatch",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "empty catch block swallows exceptions",
                ));
            }
        }
        if pp_depth > 0 {
            report.findings.push(Finding::new(
                "cppcheck",
                "preprocessorError",
                Severity::Error,
                &rel,
                content.lines().count().max(1),
                1,
                format!("{pp_depth} unclosed #if/#ifdef directive(s)"),
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `cpplint` (Google C++ style checks).
pub fn run_cpplint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let max_len = args.max_line_length.unwrap_or(80);
    let mut report = ToolReport::new("cpplint", 1);

    for path in util::collect_files(&args.paths, is_cpp) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let is_hdr = is_cpp_header(&path);
        let has_guard = content.contains("#pragma once") || content.contains("#ifndef ");

        if is_hdr && !has_guard {
            report.findings.push(Finding::new(
                "cpplint",
                "build/header_guard",
                Severity::Warning,
                &rel,
                1,
                1,
                "No #ifndef header guard or #pragma once found",
            ));
        }

        for (idx, raw) in content.split('\n').enumerate() {
            let line_no = idx + 1;
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            if line.ends_with(' ') || line.ends_with('\t') {
                report.findings.push(Finding::new(
                    "cpplint",
                    "whitespace/end_of_line",
                    Severity::Warning,
                    &rel,
                    line_no,
                    line.trim_end().chars().count() + 1,
                    "Line ends in whitespace",
                ));
            }
            if line.contains('\t') {
                report.findings.push(Finding::new(
                    "cpplint",
                    "whitespace/tab",
                    Severity::Warning,
                    &rel,
                    line_no,
                    line.find('\t').unwrap_or(0) + 1,
                    "Tab found; better to use spaces",
                ));
            }
            if max_len > 0 && line.chars().count() > max_len {
                report.findings.push(Finding::new(
                    "cpplint",
                    "whitespace/line_length",
                    Severity::Warning,
                    &rel,
                    line_no,
                    max_len + 1,
                    format!("Lines should be <= {max_len} characters long ({})", line.chars().count()),
                ));
            }
            if is_hdr && line.trim().starts_with("using namespace ") {
                report.findings.push(Finding::new(
                    "cpplint",
                    "build/namespaces",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Do not use namespace using-directives in headers",
                ));
            }
            if let Some(pos) = line.find("TODO") {
                let tail = &line[pos + 4..];
                if !tail.starts_with('(') {
                    report.findings.push(Finding::new(
                        "cpplint",
                        "readability/todo",
                        Severity::Info,
                        &rel,
                        line_no,
                        pos + 1,
                        "Missing username in TODO; it should look like TODO(name): ...",
                    ));
                }
            }
        }
        if !content.is_empty() && !content.ends_with('\n') {
            report.findings.push(Finding::new(
                "cpplint",
                "whitespace/ending_newline",
                Severity::Warning,
                &rel,
                content.lines().count().max(1),
                1,
                "Could not find a newline character at the end of the file",
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `pmd` Java static analyzer.
pub fn run_pmd(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("pmd", 4);

    for path in util::collect_files(&args.paths, is_java) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let mut depth = 0i32;

        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let code = strip_c_comment(line);
            let trimmed = code.trim();

            if trimmed.contains("catch") && trimmed.contains("{}") {
                report.findings.push(Finding::new(
                    "pmd",
                    "EmptyCatchBlock",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Avoid empty catch blocks",
                ));
            }
            if trimmed.contains("catch (Throwable") || trimmed.contains("catch(Throwable") {
                report.findings.push(Finding::new(
                    "pmd",
                    "AvoidCatchingThrowable",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "A catch statement should never catch throwable since it includes errors",
                ));
            }
            if trimmed.contains("System.out.print") || trimmed.contains("System.err.print") {
                report.findings.push(Finding::new(
                    "pmd",
                    "SystemPrintln",
                    Severity::Info,
                    &rel,
                    line_no,
                    1,
                    "System.out.println is used; prefer a logger",
                ));
            }
            if trimmed.contains(".printStackTrace()") {
                report.findings.push(Finding::new(
                    "pmd",
                    "AvoidPrintStackTrace",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Avoid printStackTrace(); use a logger call instead",
                ));
            }
            if (trimmed.contains("== \"") || trimmed.contains("!= \"")) && !trimmed.contains("null") {
                report.findings.push(Finding::new(
                    "pmd",
                    "CompareObjectsWithEquals",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Use equals() to compare object references/strings",
                ));
            }
            if trimmed.contains("if (") && trimmed.ends_with(';') {
                report.findings.push(Finding::new(
                    "pmd",
                    "EmptyIfStmt",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Avoid empty if statements",
                ));
            }
            for ch in code.bytes() {
                if ch == b'{' {
                    depth += 1;
                    if depth >= 6 {
                        report.findings.push(Finding::new(
                            "pmd",
                            "AvoidDeeplyNestedIfStmts",
                            Severity::Warning,
                            &rel,
                            line_no,
                            1,
                            format!("Block nesting depth {depth} is too deep"),
                        ));
                    }
                } else if ch == b'}' {
                    depth = (depth - 1).max(0);
                }
            }
        }
    }
    report.sort_findings();
    Ok(report)
}
