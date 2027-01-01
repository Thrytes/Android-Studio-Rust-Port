//! Batch M: 25 pure-Rust Formatting & Linting tools.

use std::collections::HashSet;

use crate::util::{
    collect_files, display_rel, ext_lower, read_text_file, Finding, Severity, ToolArgs, ToolReport,
};

fn is_text_code(p: &std::path::Path) -> bool {
    matches!(
        ext_lower(p).as_str(),
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "kt" | "java" | "go" | "c" | "cpp" | "h"
            | "dart" | "rb" | "php" | "cs" | "swift" | "css" | "html" | "md" | "json" | "toml"
            | "yaml" | "yml" | "xml" | "sql" | "sh" | "ini" | "csv" | "tsv" | "txt"
    )
}

fn scan(
    tool: &str,
    args: &ToolArgs,
    pred: impl Fn(&std::path::Path) -> bool,
    mut check: impl FnMut(&str, &str, &mut ToolReport),
) -> Result<ToolReport, String> {
    let mut report = ToolReport::new(tool, 0);
    let root = args.root();
    let files = collect_files(&args.paths, pred);
    if files.is_empty() {
        report.skipped.push(format!("no matching files found for {tool}"));
        return Ok(report);
    }
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        check(&rel, &text, &mut report);
    }
    Ok(report)
}

pub fn run_trailing_ws_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("trailing-ws-lint", 0);
    let root = args.root();
    let files = collect_files(&args.paths, is_text_code);
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let mut changed = false;
        let mut out = String::with_capacity(text.len());
        for (i, chunk) in text.split_inclusive('\n').enumerate() {
            let (body, eol) = if let Some(b) = chunk.strip_suffix("\r\n") {
                (b, "\r\n")
            } else if let Some(b) = chunk.strip_suffix('\n') {
                (b, "\n")
            } else {
                (chunk, "")
            };
            let trimmed = body.trim_end_matches([' ', '\t']);
            if trimmed.len() != body.len() {
                report.findings.push(Finding::new("trailing-ws-lint", "WS001", Severity::Info, &rel, i + 1, trimmed.len() + 1, "trailing whitespace"));
                changed = true;
            }
            out.push_str(trimmed);
            out.push_str(eol);
        }
        if args.fix && changed {
            std::fs::write(&path, out).map_err(|e| format!("{rel}: {e}"))?;
            report.files_modified += 1;
        }
    }
    Ok(report)
}

pub fn run_bom_eol_check(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("bom-eol-check", 0);
    let root = args.root();
    let files = collect_files(&args.paths, is_text_code);
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let has_bom = text.starts_with('\u{FEFF}');
        let body = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
        let crlf = body.matches("\r\n").count();
        let lf = body.matches('\n').count().saturating_sub(crlf);
        let missing_nl = !body.is_empty() && !body.ends_with('\n');
        if has_bom {
            report.findings.push(Finding::new("bom-eol-check", "EOL001", Severity::Warning, &rel, 1, 1, "file starts with UTF-8 BOM"));
        }
        if crlf > 0 && lf > 0 {
            report.findings.push(Finding::new("bom-eol-check", "EOL002", Severity::Warning, &rel, 1, 1, format!("mixed line endings ({crlf} CRLF, {lf} LF)")));
        }
        if missing_nl {
            report.findings.push(Finding::new("bom-eol-check", "EOL003", Severity::Info, &rel, body.lines().count().max(1), 1, "missing trailing newline at EOF"));
        }
        if args.fix && (has_bom || (crlf > 0 && lf > 0) || missing_nl) {
            let mut fixed = body.replace("\r\n", "\n");
            if !fixed.is_empty() && !fixed.ends_with('\n') {
                fixed.push('\n');
            }
            std::fs::write(&path, fixed).map_err(|e| format!("{rel}: {e}"))?;
            report.files_modified += 1;
        }
    }
    Ok(report)
}

pub fn run_json_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("json-lint", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| ext_lower(p) == "json");
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        match serde_json::from_str::<serde_json::Value>(&text) {
            Err(err) => {
                report.findings.push(Finding::new("json-lint", "JSON001", Severity::Error, &rel, err.line(), err.column(), format!("invalid JSON: {err}")));
            }
            Ok(val) if args.fix => {
                let mut formatted = serde_json::to_string_pretty(&val).map_err(|e| e.to_string())?;
                formatted.push('\n');
                if formatted != text {
                    std::fs::write(&path, formatted).map_err(|e| format!("{rel}: {e}"))?;
                    report.files_modified += 1;
                }
            }
            Ok(_) => {}
        }
    }
    Ok(report)
}

fn sort_json_value(val: serde_json::Value) -> serde_json::Value {
    match val {
        serde_json::Value::Object(map) => {
            let mut sorted: std::collections::BTreeMap<String, serde_json::Value> = std::collections::BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k, sort_json_value(v));
            }
            let out: serde_json::Map<String, serde_json::Value> = sorted.into_iter().collect();
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(arr) => serde_json::Value::Array(arr.into_iter().map(sort_json_value).collect()),
        other => other,
    }
}

pub fn run_json_sort_check(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("json-sort-check", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| ext_lower(p) == "json");
    for path in files {
        let Some(text) = read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        // Check original source order BEFORE serde_json (Map is BTreeMap and sorts keys).
        let mut last: Option<String> = None;
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if line.starts_with("  \"") {
                if let Some((k, _)) = t.split_once(':') {
                    let key = k.trim_matches('"').to_string();
                    if let Some(prev) = &last {
                        if key < *prev {
                            report.findings.push(Finding::new("json-sort-check", "JS001", Severity::Info, &rel, i + 1, 1, format!("top-level key '{key}' is out of order after '{prev}'")));
                        }
                    }
                    last = Some(key);
                }
            }
        }
        if args.fix {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
                let sorted = sort_json_value(val);
                let mut formatted = serde_json::to_string_pretty(&sorted).map_err(|e| e.to_string())?;
                formatted.push('\n');
                if formatted != text {
                    std::fs::write(&path, formatted).map_err(|e| format!("{rel}: {e}"))?;
                    report.files_modified += 1;
                }
            }
        }
    }
    Ok(report)
}

fn parse_csv_record(line: &str) -> Result<usize, &'static str> {
    let mut count = 1usize;
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                } else {
                    in_quotes = false;
                }
            }
        } else if c == '"' {
            in_quotes = true;
        } else if c == ',' {
            count += 1;
        }
    }
    if in_quotes {
        Err("unterminated quoted CSV field")
    } else {
        Ok(count)
    }
}

pub fn run_toml_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("toml-lint", args, |p| ext_lower(p) == "toml", |rel, text, report| {
        let mut section = String::new();
        let mut keys = HashSet::new();
        let mut array_depth = 0usize;
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') { continue; }
            if array_depth > 0 {
                let opens = t.matches('[').count();
                let closes = t.matches(']').count();
                array_depth = array_depth.saturating_add(opens).saturating_sub(closes);
                continue;
            }
            if t.starts_with('[') {
                let valid_header = (t.starts_with("[[") && t.ends_with("]]")) || t.ends_with(']');
                if !valid_header {
                    report.findings.push(Finding::new("toml-lint", "TM001", Severity::Error, rel, i + 1, 1, "unclosed TOML table header"));
                } else {
                    section = t.to_string();
                }
                continue;
            }
            if let Some((k, v)) = t.split_once('=') {
                let key = k.trim();
                let fk = format!("{section}::{key}");
                if !keys.insert(fk) {
                    report.findings.push(Finding::new("toml-lint", "TM002", Severity::Error, rel, i + 1, 1, format!("duplicate TOML key '{key}'")));
                }
                let val = v.trim();
                let opens = val.matches('[').count();
                let closes = val.matches(']').count();
                if opens > closes {
                    array_depth += opens - closes;
                }
                if val.starts_with('"') && !val.starts_with("\"\"\"") && val.matches('"').count() < 2 {
                    report.findings.push(Finding::new("toml-lint", "TM003", Severity::Error, rel, i + 1, 1, "unterminated double-quoted TOML string"));
                }
            }
        }
        if array_depth > 0 {
            report.findings.push(Finding::new("toml-lint", "TM004", Severity::Error, rel, text.lines().count().max(1), 1, "unclosed TOML array bracket"));
        }
    })
}

pub fn run_ini_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("ini-lint", args, |p| matches!(ext_lower(p).as_str(), "ini" | "cfg"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.is_empty() || t.starts_with(';') || t.starts_with('#') { continue; }
            if t.starts_with('[') {
                if !t.ends_with(']') {
                    report.findings.push(Finding::new("ini-lint", "INI001", Severity::Error, rel, i + 1, 1, "unclosed INI section header"));
                }
            } else if !t.contains('=') && !t.contains(':') {
                report.findings.push(Finding::new("ini-lint", "INI002", Severity::Error, rel, i + 1, 1, "expected key=value pair"));
            }
        }
    })
}

pub fn run_csv_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("csv-lint", args, |p| ext_lower(p) == "csv", |rel, text, report| {
        let mut expected = None;
        for (i, line) in text.lines().enumerate() {
            if line.trim().is_empty() { continue; }
            match parse_csv_record(line) {
                Err(msg) => {
                    report.findings.push(Finding::new("csv-lint", "CSV002", Severity::Error, rel, i + 1, 1, msg));
                }
                Ok(cols) => match expected {
                    None => expected = Some(cols),
                    Some(e) if e != cols => {
                        report.findings.push(Finding::new("csv-lint", "CSV001", Severity::Error, rel, i + 1, 1, format!("expected {e} columns, found {cols}")));
                    }
                    _ => {}
                },
            }
        }
    })
}

pub fn run_tsv_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("tsv-lint", args, |p| ext_lower(p) == "tsv", |rel, text, report| {
        let mut expected = None;
        for (i, line) in text.lines().enumerate() {
            if line.trim().is_empty() { continue; }
            let cols = line.split('\t').count();
            match expected {
                None => expected = Some(cols),
                Some(e) if e != cols => {
                    report.findings.push(Finding::new("tsv-lint", "TSV001", Severity::Error, rel, i + 1, 1, format!("expected {e} tab-separated columns, found {cols}")));
                }
                _ => {}
            }
        }
    })
}

pub fn run_md_toc_check(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("md-toc-check", args, |p| ext_lower(p) == "md", |rel, text, report| {
        let headings = text.lines().filter(|l| l.starts_with('#')).count();
        if headings >= 6 && !text.contains("Table of Contents") && !text.contains("## Contents") {
            report.findings.push(Finding::new("md-toc-check", "TOC001", Severity::Info, rel, 1, 1, format!("long Markdown doc ({headings} headings) without Table of Contents")));
        }
    })
}

fn count_md_table_cols(row: &str) -> usize {
    let mut cols = 0usize;
    let mut in_code = false;
    let mut prev_bs = false;
    for c in row.chars() {
        if prev_bs {
            prev_bs = false;
            continue;
        }
        if c == '\\' {
            prev_bs = true;
        } else if c == '`' {
            in_code = !in_code;
        } else if c == '|' && !in_code {
            cols += 1;
        }
    }
    cols.saturating_sub(1)
}

pub fn run_md_table_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("md-table-lint", args, |p| ext_lower(p) == "md", |rel, text, report| {
        let mut expected = None;
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.starts_with('|') && t.ends_with('|') {
                let cols = count_md_table_cols(t);
                match expected {
                    None => expected = Some(cols),
                    Some(e) if e != cols => {
                        report.findings.push(Finding::new("md-table-lint", "MT001", Severity::Warning, rel, i + 1, 1, format!("table row has {cols} columns, header has {e}")));
                    }
                    _ => {}
                }
            } else {
                expected = None;
            }
        }
    })
}

pub fn run_import_sort_check(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("import-sort-check", args, |p| matches!(ext_lower(p).as_str(), "rs" | "py" | "dart" | "kt" | "java"), |rel, text, report| {
        let mut last: Option<String> = None;
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.starts_with("import ") || t.starts_with("use ") {
                let cur = t.to_string();
                if let Some(prev) = &last {
                    if cur.split_whitespace().next() == prev.split_whitespace().next() && cur < *prev {
                        report.findings.push(Finding::new("import-sort-check", "IMP001", Severity::Info, rel, i + 1, 1, "import statement is not alphabetically sorted"));
                    }
                }
                last = Some(cur);
            } else if !t.is_empty() && !t.starts_with("//") && !t.starts_with('#') {
                last = None;
            }
        }
    })
}

pub fn run_license_header_check(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("license-header-check", args, |p| matches!(ext_lower(p).as_str(), "rs" | "go" | "java" | "kt" | "dart" | "ts" | "js" | "py"), |rel, text, report| {
        let head: String = text.lines().take(5).collect::<Vec<_>>().join("\n").to_ascii_lowercase();
        if !head.contains("license") && !head.contains("spdx") && !head.contains("copyright") {
            report.findings.push(Finding::new("license-header-check", "LH001", Severity::Info, rel, 1, 1, "missing SPDX/license/copyright header in first 5 lines"));
        }
    })
}

pub fn run_copyright_year_check(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("copyright-year-check", args, |p| is_text_code(p), |rel, text, report| {
        for (i, line) in text.lines().take(10).enumerate() {
            let l = line.to_ascii_lowercase();
            if l.contains("copyright") && (l.contains("2018") || l.contains("2019") || l.contains("2020")) && !l.contains("2026") && !l.contains("2027") {
                report.findings.push(Finding::new("copyright-year-check", "CY001", Severity::Info, rel, i + 1, 1, "outdated copyright year in header"));
            }
        }
    })
}

pub fn run_naming_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("naming-lint", args, |p| matches!(ext_lower(p).as_str(), "rs" | "py" | "ts" | "js" | "dart"), |rel, _text, report| {
        if let Some(stem) = std::path::Path::new(rel).file_stem().and_then(|s| s.to_str()) {
            if stem.contains(' ') {
                report.findings.push(Finding::new("naming-lint", "NM001", Severity::Warning, rel, 1, 1, format!("source filename '{stem}' contains spaces")));
            }
        }
    })
}

pub fn run_line_length_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("line-length-lint", args, is_text_code, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.chars().count() > 140 && !line.contains("http://") && !line.contains("https://") {
                report.findings.push(Finding::new("line-length-lint", "LL001", Severity::Info, rel, i + 1, 141, format!("line length {} exceeds 140 chars", line.chars().count())));
            }
        }
    })
}

pub fn run_indent_check(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("indent-check", args, is_text_code, |rel, text, report| {
        let mut spaces = 0usize;
        let mut tabs = 0usize;
        for line in text.lines() {
            if line.starts_with('\t') { tabs += 1; }
            else if line.starts_with("  ") { spaces += 1; }
        }
        if spaces > 0 && tabs > 0 && !rel.ends_with("Makefile") && !rel.ends_with(".tsv") {
            report.findings.push(Finding::new("indent-check", "ID001", Severity::Warning, rel, 1, 1, format!("mixed tab ({tabs}) and space ({spaces}) indentation")));
        }
    })
}

pub fn run_comment_density(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("comment-density", args, |p| matches!(ext_lower(p).as_str(), "rs" | "py" | "ts" | "js" | "kt" | "java" | "go" | "dart"), |rel, text, report| {
        let code_lines = text.lines().filter(|l| !l.trim().is_empty()).count();
        let comment_lines = text.lines().filter(|l| {
            let t = l.trim();
            t.starts_with("//") || t.starts_with('#') || t.starts_with("/*") || t.starts_with('*')
        }).count();
        if code_lines >= 200 && comment_lines == 0 {
            report.findings.push(Finding::new("comment-density", "CD001", Severity::Info, rel, 1, 1, format!("{code_lines} non-empty lines with 0 comments")));
        }
    })
}

pub fn run_duplicate_lines(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("duplicate-lines", args, is_text_code, |rel, text, report| {
        let mut prev = "";
        let mut run = 0usize;
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.len() >= 12 && t == prev {
                run += 1;
                if run == 2 {
                    report.findings.push(Finding::new("duplicate-lines", "DL001", Severity::Info, rel, i + 1, 1, "consecutive identical non-trivial lines"));
                }
            } else {
                prev = t;
                run = 1;
            }
        }
    })
}

pub fn run_magic_number_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("magic-number-lint", args, |p| matches!(ext_lower(p).as_str(), "rs" | "kt" | "java" | "ts" | "js" | "py" | "dart"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.starts_with("//") || t.starts_with('#') || t.starts_with("const ") || t.starts_with("static ") { continue; }
            if t.contains("86400") || t.contains("604800") || t.contains("3600000") {
                report.findings.push(Finding::new("magic-number-lint", "MN001", Severity::Info, rel, i + 1, 1, "extract duration magic number into a named constant"));
            }
        }
    })
}

pub fn run_hardcoded_url_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("hardcoded-url-lint", args, |p| matches!(ext_lower(p).as_str(), "rs" | "kt" | "java" | "ts" | "js" | "py" | "dart"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.starts_with("//") || t.starts_with('#') { continue; }
            if t.contains("http://") && !t.contains("localhost") && !t.contains("127.0.0.1") && !t.contains("example.com") {
                report.findings.push(Finding::new("hardcoded-url-lint", "URL001", Severity::Warning, rel, i + 1, 1, "hardcoded insecure http:// URL"));
            }
        }
    })
}

pub fn run_absolute_path_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("absolute-path-lint", args, |p| matches!(ext_lower(p).as_str(), "rs" | "py" | "ts" | "js" | "kt" | "java" | "dart" | "yaml" | "yml"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.starts_with("//") || t.starts_with('#') { continue; }
            if t.contains("C:\\Users\\") || t.contains("/Users/") || t.contains("/home/") {
                report.findings.push(Finding::new("absolute-path-lint", "AP001", Severity::Warning, rel, i + 1, 1, "machine-specific absolute user directory path"));
            }
        }
    })
}

pub fn run_unused_css_var(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("unused-css-var", args, |p| matches!(ext_lower(p).as_str(), "css" | "scss"), |rel, text, report| {
        let mut defs = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.starts_with("--") {
                if let Some((name, _)) = t.split_once(':') {
                    defs.push((i + 1, name.trim().to_string()));
                }
            }
        }
        for (ln, name) in defs {
            if !text.contains(&format!("var({name}")) {
                report.findings.push(Finding::new("unused-css-var", "UCV001", Severity::Info, rel, ln, 1, format!("CSS custom property '{name}' appears unused in this file")));
            }
        }
    })
}

pub fn run_todo_age_check(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("todo-age-check", args, is_text_code, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if (line.contains("TODO") || line.contains("FIXME")) && (line.contains("2020") || line.contains("2021") || line.contains("2022")) {
                report.findings.push(Finding::new("todo-age-check", "TA001", Severity::Info, rel, i + 1, 1, "aged TODO/FIXME comment references past year"));
            }
        }
    })
}

pub fn run_emoji_code_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("emoji-code-lint", args, |p| matches!(ext_lower(p).as_str(), "rs" | "py" | "kt" | "java" | "go" | "c" | "cpp"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.chars().any(|c| ('\u{1F300}'..='\u{1FAFF}').contains(&c)) {
                report.findings.push(Finding::new("emoji-code-lint", "EM001", Severity::Info, rel, i + 1, 1, "emoji character found in source code"));
            }
        }
    })
}

pub fn run_unicode_bidi_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("unicode-bidi-lint", args, is_text_code, |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.chars().any(|c| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')) {
                report.findings.push(Finding::new("unicode-bidi-lint", "BD001", Severity::Error, rel, i + 1, 1, "hidden Unicode bidirectional control character detected (Trojan Source risk)"));
            }
        }
    })
}

pub fn run_file_size_budget(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("file-size-budget", args, is_text_code, |rel, text, report| {
        if text.lines().count() > 2000 {
            report.findings.push(Finding::new("file-size-budget", "FS001", Severity::Info, rel, 1, 1, format!("source file has {} lines (>2000)", text.lines().count())));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_sort_and_bom_and_trailing_ws_fix_are_idempotent() {
        let dir = std::env::temp_dir().join(format!("dt-m-prod-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let jf = dir.join("cfg.json");
        std::fs::write(&jf, "{\"z\":1,\"a\":{\"d\":2,\"c\":3}}").unwrap();
        let args = ToolArgs::parse(&["--fix".into(), jf.to_string_lossy().into()]);
        run_json_sort_check(&args).unwrap();
        let once = std::fs::read_to_string(&jf).unwrap();
        assert!(once.find("\"a\"").unwrap() < once.find("\"z\"").unwrap());
        assert!(once.find("\"c\"").unwrap() < once.find("\"d\"").unwrap());
        let r2 = run_json_sort_check(&args).unwrap();
        assert_eq!(r2.files_modified, 0, "second format pass must be idempotent");

        let tf = dir.join("eol.txt");
        std::fs::write(&tf, "\u{FEFF}a   \r\nb\t").unwrap();
        let a2 = ToolArgs::parse(&["--fix".into(), tf.to_string_lossy().into()]);
        run_trailing_ws_lint(&a2).unwrap();
        run_bom_eol_check(&a2).unwrap();
        let fixed = std::fs::read_to_string(&tf).unwrap();
        assert_eq!(fixed, "a\nb\n");

        let cf = dir.join("quoted.csv");
        std::fs::write(&cf, "id,name,note\n1,\"Ada, Lovelace\",\"hi \"\"there\"\"\"\n").unwrap();
        let rc = run_csv_lint(&ToolArgs::parse(&[cf.to_string_lossy().into()])).unwrap();
        assert!(rc.findings.is_empty(), "RFC 4180 quoted commas must pass: {:?}", rc.findings);

        let mf = dir.join("table.md");
        std::fs::write(&mf, "| A | B |\n| `x|y` | z\\|w |\n").unwrap();
        let rm = run_md_table_lint(&ToolArgs::parse(&[mf.to_string_lossy().into()])).unwrap();
        assert!(rm.findings.is_empty(), "escaped/code-span pipes must pass: {:?}", rm.findings);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
