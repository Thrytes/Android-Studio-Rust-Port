//! Native JS/TS/Web formatters, linters, and dependency analyzers:
//! `prettier`, `eslint`, `biome`, `oxlint`, `standard`, `xo`, `depcheck`,
//! `deno-lint`, `deno-fmt`, `dprint`, and `tsc`.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_js_ts(p: &Path) -> bool {
    matches!(
        util::ext_lower(p).as_str(),
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts"
    )
}

fn is_ts(p: &Path) -> bool {
    matches!(util::ext_lower(p).as_str(), "ts" | "tsx" | "mts" | "cts")
}

fn is_formattable_web(p: &Path) -> bool {
    matches!(
        util::ext_lower(p).as_str(),
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "css" | "scss" | "json" | "md"
    )
}

fn strip_js_comment(line: &str) -> &str {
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
                b'"' | b'\'' | b'`' => quote = Some(bytes[i]),
                b'/' if bytes.get(i + 1) == Some(&b'/') => return &line[..i],
                _ => {}
            },
        }
        i += 1;
    }
    line
}

fn format_web_text(path: &Path, text: &str) -> String {
    let ext = util::ext_lower(path);
    match ext.as_str() {
        "md" => crate::tools::markdown::format_markdown(text),
        "json" => match serde_json::from_str::<serde_json::Value>(text) {
            Ok(val) => serde_json::to_string_pretty(&val)
                .map(|s| s + "\n")
                .unwrap_or_else(|_| text.to_string()),
            Err(_) => text.to_string(),
        },
        _ => crate::tools::brace::format_braces(text, 2),
    }
}

fn run_web_formatter(
    tool: &str,
    args: &ToolArgs,
    predicate: fn(&Path) -> bool,
) -> Result<ToolReport, String> {
    let root = args.root();
    let check = args.check_only || !args.fix;
    let mut report = ToolReport::new(tool, 1);
    for path in util::collect_files(&args.paths, predicate) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let formatted = format_web_text(&path, &content);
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

fn lint_js_text(
    tool: &str,
    text: &str,
    file: &str,
    strict_standard: bool,
    ts_rules: bool,
    out: &mut Vec<Finding>,
) {
    let mut brace_depth = 0i32;
    for (idx, raw) in text.split('\n').enumerate() {
        let line_no = idx + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let code = strip_js_comment(line);
        let trimmed = code.trim();

        if line.ends_with(' ') || line.ends_with('\t') {
            out.push(Finding::new(
                tool,
                "no-trailing-spaces",
                Severity::Warning,
                file,
                line_no,
                line.trim_end().chars().count() + 1,
                "Trailing spaces not allowed",
            ));
        }
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("var ") || trimmed.contains(" var ") || trimmed.contains("(var ") {
            out.push(Finding::new(
                tool,
                "no-var",
                Severity::Warning,
                file,
                line_no,
                1,
                "Unexpected var, use let or const instead",
            ));
        }
        if trimmed.contains("debugger;") || trimmed == "debugger" {
            out.push(Finding::new(
                tool,
                "no-debugger",
                Severity::Error,
                file,
                line_no,
                1,
                "Unexpected 'debugger' statement",
            ));
        }
        if trimmed.contains("eval(") {
            out.push(Finding::new(
                tool,
                "no-eval",
                Severity::Error,
                file,
                line_no,
                1,
                "eval can be harmful",
            ));
        }
        if trimmed.contains("console.log(") && !strict_standard {
            out.push(Finding::new(
                tool,
                "no-console",
                Severity::Info,
                file,
                line_no,
                1,
                "Unexpected console statement",
            ));
        }
        if (trimmed.contains(" == ") || trimmed.contains(" != "))
            && !trimmed.contains("== null")
            && !trimmed.contains("!= null")
        {
            out.push(Finding::new(
                tool,
                "eqeqeq",
                Severity::Warning,
                file,
                line_no,
                1,
                "Expected '===' / '!==' instead of loose equality",
            ));
        }
        if trimmed.contains("catch") && trimmed.contains("{}") {
            out.push(Finding::new(
                tool,
                "no-empty",
                Severity::Warning,
                file,
                line_no,
                1,
                "Empty block statement",
            ));
        }
        if strict_standard && trimmed.ends_with(';') && !trimmed.starts_with("for ") && !trimmed.starts_with("for(") {
            out.push(Finding::new(
                tool,
                "semi",
                Severity::Warning,
                file,
                line_no,
                trimmed.len(),
                "Extra semicolon (StandardJS forbids semicolons)",
            ));
        }
        if ts_rules && (trimmed.contains(": any") || trimmed.contains("as any")) {
            out.push(Finding::new(
                tool,
                "no-explicit-any",
                Severity::Warning,
                file,
                line_no,
                1,
                "Unexpected any; specify a different type",
            ));
        }
        if ts_rules && line.contains("@ts-ignore") {
            out.push(Finding::new(
                tool,
                "ban-ts-comment",
                Severity::Warning,
                file,
                line_no,
                1,
                "Use @ts-expect-error instead of @ts-ignore",
            ));
        }
        for ch in code.bytes() {
            if ch == b'{' {
                brace_depth += 1;
            } else if ch == b'}' {
                brace_depth -= 1;
            }
        }
    }
    if brace_depth != 0 {
        out.push(Finding::new(
            tool,
            "syntax",
            Severity::Error,
            file,
            text.lines().count().max(1),
            1,
            format!("unbalanced braces (delta {brace_depth})"),
        ));
    }
    if !text.is_empty() && !text.ends_with('\n') {
        out.push(Finding::new(
            tool,
            "eol-last",
            Severity::Warning,
            file,
            text.lines().count().max(1),
            1,
            "Newline required at end of file",
        ));
    }
}

pub fn run_prettier(args: &ToolArgs) -> Result<ToolReport, String> {
    run_web_formatter("prettier", args, is_formattable_web)
}

pub fn run_deno_fmt(args: &ToolArgs) -> Result<ToolReport, String> {
    run_web_formatter("deno-fmt", args, is_formattable_web)
}

pub fn run_dprint(args: &ToolArgs) -> Result<ToolReport, String> {
    run_web_formatter("dprint", args, is_formattable_web)
}

pub fn run_eslint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("eslint", 1);
    for path in util::collect_files(&args.paths, is_js_ts) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_js_text("eslint", &content, &rel, false, is_ts(&path), &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_biome(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("biome", 1);
    for path in util::collect_files(&args.paths, is_formattable_web) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        if is_js_ts(&path) {
            lint_js_text("biome", &content, &rel, false, is_ts(&path), &mut report.findings);
        }
        let formatted = format_web_text(&path, &content);
        if formatted != content {
            report.findings.push(Finding::new(
                "biome",
                "format",
                Severity::Info,
                &rel,
                1,
                1,
                "file formatting differs from Biome defaults",
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_oxlint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("oxlint", 1);
    for path in util::collect_files(&args.paths, is_js_ts) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_js_text("oxlint", &content, &rel, false, is_ts(&path), &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_standard(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("standard", 1);
    for path in util::collect_files(&args.paths, is_js_ts) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_js_text("standard", &content, &rel, true, false, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_xo(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("xo", 1);
    for path in util::collect_files(&args.paths, is_js_ts) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_js_text("xo", &content, &rel, false, is_ts(&path), &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_deno_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("deno-lint", 1);
    for path in util::collect_files(&args.paths, is_js_ts) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_js_text("deno-lint", &content, &rel, false, true, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

pub fn run_tsc(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("tsc", 2);
    for path in util::collect_files(&args.paths, is_ts) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_js_text("tsc", &content, &rel, false, true, &mut report.findings);
        let mut parens = 0i32;
        let mut brackets = 0i32;
        for line in content.lines() {
            for ch in strip_js_comment(line).bytes() {
                match ch {
                    b'(' => parens += 1,
                    b')' => parens -= 1,
                    b'[' => brackets += 1,
                    b']' => brackets -= 1,
                    _ => {}
                }
            }
        }
        if parens != 0 || brackets != 0 {
            report.findings.push(Finding::new(
                "tsc",
                "TS1005",
                Severity::Error,
                &rel,
                content.lines().count().max(1),
                1,
                format!("syntax error: unbalanced delimiters (parens={parens}, brackets={brackets})"),
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `depcheck`: compares `package.json` dependencies against JS/TS imports.
pub fn run_depcheck(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("depcheck", 255);
    let pkg_path = root.join("package.json");
    if !pkg_path.is_file() {
        report
            .skipped
            .push("no package.json found at project root".to_string());
        return Ok(report);
    }
    let pkg_text = fs::read_to_string(&pkg_path).map_err(|e| e.to_string())?;
    report.files_scanned += 1;
    let pkg: serde_json::Value =
        serde_json::from_str(&pkg_text).map_err(|e| format!("package.json: {e}"))?;

    let mut declared: HashSet<String> = HashSet::new();
    if let Some(obj) = pkg.get("dependencies").and_then(|v| v.as_object()) {
        for key in obj.keys() {
            declared.insert(key.clone());
        }
    }
    let mut used: HashSet<String> = HashSet::new();
    for path in util::collect_files(&args.paths, is_js_ts) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        for line in content.lines() {
            for marker in ["from \"", "from '", "require(\"", "require('", "import \"", "import '"] {
                if let Some(rest) = line.split(marker).nth(1) {
                    let q = if marker.ends_with('"') { '"' } else { '\'' };
                    if let Some((spec, _)) = rest.split_once(q) {
                        if !spec.starts_with('.') && !spec.starts_with("node:") {
                            let pkg_name = if spec.starts_with('@') {
                                let parts: Vec<&str> = spec.splitn(3, '/').collect();
                                if parts.len() >= 2 {
                                    format!("{}/{}", parts[0], parts[1])
                                } else {
                                    spec.to_string()
                                }
                            } else {
                                spec.split('/').next().unwrap_or(spec).to_string()
                            };
                            used.insert(pkg_name);
                        }
                    }
                }
            }
        }
    }

    let mut unused: Vec<_> = declared.difference(&used).collect();
    unused.sort();
    for dep in unused {
        report.findings.push(Finding::new(
            "depcheck",
            "unused-dependency",
            Severity::Warning,
            "package.json",
            1,
            1,
            format!("unused dependency \"{dep}\""),
        ));
    }
    report.sort_findings();
    Ok(report)
}
