//! Batch S: 9 pure-Rust Editor Productivity static tools.

use std::collections::HashSet;

use crate::util::{
    collect_files, display_rel, ext_lower, name_lower, read_text_file, Finding, Severity,
    ToolArgs, ToolReport,
};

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

pub fn run_snippet_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("snippet-lint", args, |p| ext_lower(p) == "code-snippets", |rel, text, report| {
        if let Err(e) = serde_json::from_str::<serde_json::Value>(text) {
            report.findings.push(Finding::new("snippet-lint", "SN001", Severity::Error, rel, e.line(), e.column(), format!("invalid snippet JSON: {e}")));
        }
    })
}

pub fn run_keymap_conflict_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("keymap-conflict-lint", args, |p| name_lower(p).contains("keybindings") && ext_lower(p) == "json", |rel, text, report| {
        let mut keys = HashSet::new();
        for (i, line) in text.lines().enumerate() {
            if let Some(pos) = line.find("\"key\"") {
                if let Some((_, val)) = line[pos..].split_once(':') {
                    let k = val.trim().trim_matches(|c| c == ',' || c == '"' || c == ' ').to_string();
                    if !k.is_empty() && !keys.insert(k.clone()) {
                        report.findings.push(Finding::new("keymap-conflict-lint", "KM001", Severity::Warning, rel, i + 1, 1, format!("duplicate keybinding '{k}'")));
                    }
                }
            }
        }
    })
}

pub fn run_todo_extractor(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("todo-extractor", args, |p| matches!(ext_lower(p).as_str(), "rs" | "py" | "js" | "ts" | "kt" | "java" | "dart" | "go"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            for marker in ["TODO:", "FIXME:", "HACK:", "XXX:"] {
                if line.contains(marker) {
                    report.findings.push(Finding::new("todo-extractor", "TD001", Severity::Info, rel, i + 1, 1, line.trim()));
                    break;
                }
            }
        }
    })
}

pub fn run_regex_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("regex-lint", args, |p| matches!(ext_lower(p).as_str(), "rs" | "py" | "js" | "ts" | "dart"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.contains("(.+)+") || line.contains("(.*)*") || line.contains("(\\w+)+") {
                report.findings.push(Finding::new("regex-lint", "RX001", Severity::Warning, rel, i + 1, 1, "potential catastrophic backtracking (ReDoS) regex quantifier"));
            }
        }
    })
}

pub fn run_base64_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("base64-lint", args, |p| matches!(ext_lower(p).as_str(), "b64" | "base64"), |rel, text, report| {
        let clean: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        if clean.len() % 4 != 0 || !clean.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')) {
            report.findings.push(Finding::new("base64-lint", "B64001", Severity::Error, rel, 1, 1, "invalid Base64 encoding or padding length"));
        }
    })
}

pub fn run_uuid_validator(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("uuid-validator", args, |p| matches!(ext_lower(p).as_str(), "uuid" | "txt"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.len() == 36 && t.chars().filter(|&c| c == '-').count() == 4 {
                let valid = t.bytes().enumerate().all(|(idx, b)| {
                    if matches!(idx, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() }
                });
                if !valid {
                    report.findings.push(Finding::new("uuid-validator", "UU001", Severity::Error, rel, i + 1, 1, format!("malformed UUID '{t}'")));
                }
            }
        }
    })
}

pub fn run_jwt_inspector(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("jwt-inspector", args, |p| matches!(ext_lower(p).as_str(), "jwt" | "env"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.contains("eyJ") && line.matches('.').count() >= 2 {
                report.findings.push(Finding::new("jwt-inspector", "JWT001", Severity::Warning, rel, i + 1, 1, "JWT-like token literal found in file"));
            }
        }
    })
}

fn parse_cron_field(field: &str, min: u32, max: u32) -> bool {
    for part in field.split(',') {
        let (base, step) = if let Some((b, s)) = part.split_once('/') {
            let Ok(st) = s.parse::<u32>() else { return false };
            if st == 0 { return false; }
            (b, Some(st))
        } else {
            (part, None)
        };
        let _ = step;
        if base == "*" { continue; }
        if let Some((a, b)) = base.split_once('-') {
            let (Ok(lo), Ok(hi)) = (a.parse::<u32>(), b.parse::<u32>()) else { return false };
            if lo < min || hi > max || lo > hi { return false; }
        } else {
            let Ok(v) = base.parse::<u32>() else { return false };
            if v < min || v > max { return false; }
        }
    }
    true
}

pub fn run_cron_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    const BOUNDS: [(u32, u32, &str); 5] = [
        (0, 59, "minute"),
        (0, 23, "hour"),
        (1, 31, "day-of-month"),
        (1, 12, "month"),
        (0, 7, "day-of-week"),
    ];
    scan("cron-lint", args, |p| name_lower(p).contains("cron") || ext_lower(p) == "crontab", |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') || t.starts_with('@') { continue; }
            let fields: Vec<&str> = t.split_whitespace().collect();
            if fields.len() < 5 {
                report.findings.push(Finding::new("cron-lint", "CR001", Severity::Error, rel, i + 1, 1, "cron expression requires at least 5 schedule fields"));
                continue;
            }
            for (idx, &(min, max, label)) in BOUNDS.iter().enumerate() {
                if !parse_cron_field(fields[idx], min, max) {
                    report.findings.push(Finding::new("cron-lint", "CR002", Severity::Error, rel, i + 1, 1, format!("invalid cron {label} field '{}' (expected {min}..={max})", fields[idx])));
                }
            }
        }
    })
}

pub fn run_timestamp_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("timestamp-lint", args, |p| matches!(ext_lower(p).as_str(), "json" | "yaml" | "yml" | "toml"), |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.contains("202") && line.contains("T") && line.contains(':') && line.contains("  ") && line.contains("\"date\"") {
                report.findings.push(Finding::new("timestamp-lint", "TS001", Severity::Info, rel, i + 1, 1, "verify ISO-8601 timestamp includes explicit timezone (Z or +/-HH:MM)"));
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cron_validates_field_ranges() {
        assert!(parse_cron_field("*/15", 0, 59));
        assert!(parse_cron_field("1-5", 0, 7));
        assert!(!parse_cron_field("60", 0, 59));
        assert!(!parse_cron_field("25", 0, 23));
        assert!(!parse_cron_field("0", 1, 12));
        assert!(!parse_cron_field("5-2", 0, 59));
    }
}
