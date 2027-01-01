//! Native Markdown tools: `markdownlint-cli2`, `markdown-link-check`, and `mdformat`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_markdown(path: &Path) -> bool {
    matches!(util::ext_lower(path).as_str(), "md" | "markdown" | "mdx" | "mkd")
}

fn heading_info(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_start_matches(' ');
    let indent = line.len() - trimmed.len();
    if indent >= 4 {
        return None;
    }
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let text = rest.trim().trim_end_matches('#').trim();
    Some((hashes, text))
}

#[derive(Debug, Default)]
struct MdLintConfig {
    line_length: usize,
    disabled: HashSet<String>,
}

impl MdLintConfig {
    fn load(args: &ToolArgs) -> Self {
        let mut cfg = Self {
            line_length: args.max_line_length.unwrap_or(120),
            disabled: HashSet::new(),
        };
        if let Some(raw) = util::read_config(
            args.config.as_deref(),
            args.root(),
            &[".markdownlint.json", ".markdownlint-cli2.jsonc", ".markdownlint.jsonc"],
        ) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(obj) = val.as_object() {
                    for (k, v) in obj {
                        let key = k.to_ascii_uppercase();
                        if v.as_bool() == Some(false) {
                            cfg.disabled.insert(key);
                        } else if key == "MD013" {
                            if let Some(len) = v.get("line_length").and_then(|x| x.as_u64()) {
                                cfg.line_length = len as usize;
                            }
                        }
                    }
                }
            }
        }
        cfg
    }

    fn enabled(&self, rule: &str) -> bool {
        !self.disabled.contains(rule)
    }
}

/// Native `markdownlint-cli2`.
pub fn run_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let cfg = MdLintConfig::load(args);
    let mut report = ToolReport::new("markdownlint-cli2", 1);

    for path in util::collect_files(&args.paths, is_markdown) {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_text(&content, &rel, &cfg, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}

fn lint_text(text: &str, file: &str, cfg: &MdLintConfig, out: &mut Vec<Finding>) {
    let mut fence: Option<(char, usize)> = None;
    let mut fence_open_line = 0usize;
    let mut last_level = 0usize;
    let mut seen_headings: HashSet<String> = HashSet::new();
    let mut blank_run = 0usize;
    let mut list_marker: Option<char> = None;

    for (idx, raw) in text.split('\n').enumerate() {
        let line_no = idx + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let was_in_fence = fence.is_some();
        let fence_line = util::update_fence(line, &mut fence);
        if !was_in_fence && fence.is_some() {
            fence_open_line = line_no;
            blank_run = 0;
            continue;
        }
        if fence_line || fence.is_some() {
            blank_run = 0;
            continue;
        }

        if cfg.enabled("MD009") && (line.ends_with(' ') || line.ends_with('\t')) {
            // Allow standard two-space hard line break.
            let stripped = line.trim_end_matches(' ');
            if line.ends_with('\t') || line.len() - stripped.len() != 2 {
                let col = line.trim_end_matches([' ', '\t']).chars().count() + 1;
                out.push(Finding::new(
                    "markdownlint-cli2",
                    "MD009",
                    Severity::Warning,
                    file,
                    line_no,
                    col,
                    "trailing spaces",
                ));
            }
        }
        if cfg.enabled("MD010") && line.contains('\t') {
            let col = line.find('\t').map(|b| line[..b].chars().count() + 1).unwrap_or(1);
            out.push(Finding::new(
                "markdownlint-cli2",
                "MD010",
                Severity::Warning,
                file,
                line_no,
                col,
                "hard tab character",
            ));
        }

        if line.trim().is_empty() {
            blank_run += 1;
            if cfg.enabled("MD012") && blank_run == 2 {
                out.push(Finding::new(
                    "markdownlint-cli2",
                    "MD012",
                    Severity::Warning,
                    file,
                    line_no,
                    1,
                    "multiple consecutive blank lines",
                ));
            }
            continue;
        }
        blank_run = 0;

        if cfg.enabled("MD013") && cfg.line_length > 0 && line.chars().count() > cfg.line_length {
            let trimmed = line.trim_start();
            // Skip tables and heading lines from length warnings.
            if !trimmed.starts_with('|') && !trimmed.starts_with('#') {
                out.push(Finding::new(
                    "markdownlint-cli2",
                    "MD013",
                    Severity::Info,
                    file,
                    line_no,
                    cfg.line_length + 1,
                    format!(
                        "line length {} exceeds limit {}",
                        line.chars().count(),
                        cfg.line_length
                    ),
                ));
            }
        }

        if let Some((level, heading)) = heading_info(line) {
            if cfg.enabled("MD001") && last_level > 0 && level > last_level + 1 {
                out.push(Finding::new(
                    "markdownlint-cli2",
                    "MD001",
                    Severity::Warning,
                    file,
                    line_no,
                    1,
                    format!("heading level jumped from h{last_level} to h{level}"),
                ));
            }
            last_level = level;

            if cfg.enabled("MD024") && !heading.is_empty() {
                let key = heading.to_ascii_lowercase();
                if !seen_headings.insert(key) {
                    out.push(Finding::new(
                        "markdownlint-cli2",
                        "MD024",
                        Severity::Warning,
                        file,
                        line_no,
                        1,
                        format!("duplicate heading \"{heading}\""),
                    ));
                }
            }
        }

        // Unordered list marker consistency (MD004).
        let trimmed = line.trim_start();
        if let Some(marker @ ('-' | '*' | '+')) = trimmed.chars().next() {
            if trimmed.len() >= 2 && trimmed.as_bytes()[1] == b' ' {
                if cfg.enabled("MD004") {
                    if let Some(expected) = list_marker {
                        if marker != expected {
                            out.push(Finding::new(
                                "markdownlint-cli2",
                                "MD004",
                                Severity::Warning,
                                file,
                                line_no,
                                1,
                                format!(
                                    "unordered list marker '{marker}' does not match '{expected}'"
                                ),
                            ));
                        }
                    } else {
                        list_marker = Some(marker);
                    }
                }
            }
        }

        // Missing image alt text (MD045).
        if cfg.enabled("MD045") && line.contains("![](") {
            let col = line.find("![](").map(|b| line[..b].chars().count() + 1).unwrap_or(1);
            out.push(Finding::new(
                "markdownlint-cli2",
                "MD045",
                Severity::Warning,
                file,
                line_no,
                col,
                "image is missing alternate text",
            ));
        }

        // Missing space after ATX hashes (MD018).
        if cfg.enabled("MD018") {
            let h = trimmed.bytes().take_while(|&b| b == b'#').count();
            if (1..=6).contains(&h) && trimmed.len() > h {
                let next = trimmed.as_bytes()[h];
                if next != b' ' && next != b'\t' && next != b'#' && !trimmed.starts_with("#!") {
                    out.push(Finding::new(
                        "markdownlint-cli2",
                        "MD018",
                        Severity::Warning,
                        file,
                        line_no,
                        1,
                        "no space after hash on ATX style heading",
                    ));
                }
            }
        }
    }

    if let Some((marker, _)) = fence {
        out.push(Finding::new(
            "markdownlint-cli2",
            "MD040",
            Severity::Error,
            file,
            fence_open_line.max(1),
            1,
            format!("unclosed fenced code block ({marker}{marker}{marker})"),
        ));
    }

    if cfg.enabled("MD047") && !text.is_empty() && !text.ends_with('\n') {
        out.push(Finding::new(
            "markdownlint-cli2",
            "MD047",
            Severity::Warning,
            file,
            text.lines().count().max(1),
            1,
            "file should end with a single newline",
        ));
    }
}

/// Extract inline `[label](target)` and image `![alt](target)` links from one line,
/// skipping inline code spans.
fn extract_inline_links(line: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut in_code = false;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            in_code = !in_code;
            i += 1;
            continue;
        }
        if in_code {
            i += 1;
            continue;
        }
        if bytes[i] == b'[' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] != b']' {
                if bytes[j] == b'\\' {
                    j += 1;
                }
                j += 1;
            }
            if j + 1 < bytes.len() && bytes[j] == b']' && bytes[j + 1] == b'(' {
                let start = j + 2;
                let mut k = start;
                let mut depth = 1usize;
                while k < bytes.len() && depth > 0 {
                    match bytes[k] {
                        b'(' => depth += 1,
                        b')' => depth -= 1,
                        _ => {}
                    }
                    if depth > 0 {
                        k += 1;
                    }
                }
                if depth == 0 {
                    let raw = line[start..k].trim();
                    let target = raw
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .trim_matches(['<', '>']);
                    if !target.is_empty() {
                        out.push((line[..i].chars().count() + 1, target.to_string()));
                    }
                    i = k + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

fn collect_headings(text: &str) -> HashSet<String> {
    let mut fence = None;
    let mut slugs = HashSet::new();
    for raw in text.lines() {
        if util::update_fence(raw, &mut fence) || fence.is_some() {
            continue;
        }
        if let Some((_, heading)) = heading_info(raw) {
            slugs.insert(util::slugify(heading));
        }
    }
    slugs
}

/// Native `markdown-link-check` (offline local file and anchor verification).
pub fn run_link_check(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("markdown-link-check", 1);
    let mut heading_cache: HashMap<String, HashSet<String>> = HashMap::new();
    let mut external_skipped = 0usize;

    let files = util::collect_files(&args.paths, is_markdown);
    for path in files {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let base_dir = path.parent().unwrap_or(root);
        let slugs = collect_headings(&content);
        let mut fence = None;
        heading_cache.insert(rel.clone(), slugs.clone());

        for (idx, raw) in content.lines().enumerate() {
            let line_no = idx + 1;
            if util::update_fence(raw, &mut fence) || fence.is_some() {
                continue;
            }
            for (col, target) in extract_inline_links(raw) {
                if target.starts_with("http://")
                    || target.starts_with("https://")
                    || target.starts_with("mailto:")
                    || target.starts_with("tel:")
                {
                    external_skipped += 1;
                    continue;
                }
                if let Some(anchor) = target.strip_prefix('#') {
                    let wanted = anchor.to_ascii_lowercase();
                    if !wanted.is_empty() && !slugs.contains(&wanted) {
                        report.findings.push(Finding::new(
                            "markdown-link-check",
                            "broken-anchor",
                            Severity::Error,
                            &rel,
                            line_no,
                            col,
                            format!("heading anchor \"#{anchor}\" not found in document"),
                        ));
                    }
                    continue;
                }
                let (file_part, anchor_part) = match target.split_once('#') {
                    Some((f, a)) => (f, Some(a)),
                    None => (target.as_str(), None),
                };
                let resolved = base_dir.join(file_part);
                if !resolved.exists() {
                    report.findings.push(Finding::new(
                        "markdown-link-check",
                        "broken-link",
                        Severity::Error,
                        &rel,
                        line_no,
                        col,
                        format!("local link target \"{target}\" does not exist"),
                    ));
                    continue;
                }
                if let Some(anchor) = anchor_part {
                    if !anchor.is_empty() && resolved.is_file() && is_markdown(&resolved) {
                        let key = util::display_rel(&resolved, root);
                        let other_slugs = if let Some(cached) = heading_cache.get(&key) {
                            cached.clone()
                        } else if let Ok(Some(other)) = util::read_text_file(&resolved) {
                            let parsed = collect_headings(&other);
                            heading_cache.insert(key, parsed.clone());
                            parsed
                        } else {
                            continue;
                        };
                        if !other_slugs.contains(&anchor.to_ascii_lowercase()) {
                            report.findings.push(Finding::new(
                                "markdown-link-check",
                                "broken-anchor",
                                Severity::Error,
                                &rel,
                                line_no,
                                col,
                                format!("anchor \"#{anchor}\" not found in \"{file_part}\""),
                            ));
                        }
                    }
                }
            }
        }
    }
    if external_skipped > 0 {
        report.skipped.push(format!(
            "{external_skipped} external URL(s) skipped (offline native check)"
        ));
    }
    report.sort_findings();
    Ok(report)
}

/// Format Markdown conservatively and idempotently.
pub fn format_markdown(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    // Preserve front matter verbatim.
    let (front, body) = if text.starts_with("---\n") || text.starts_with("---\r\n") {
        let search_from = if text.starts_with("---\r\n") { 5 } else { 4 };
        if let Some(end) = text[search_from..].find("\n---") {
            let close = search_from + end + 4;
            let after_close = text[close..].find('\n').map(|n| close + n + 1).unwrap_or(text.len());
            (&text[..after_close], &text[after_close..])
        } else {
            ("", text)
        }
    } else {
        ("", text)
    };

    let mut out = String::with_capacity(text.len());
    out.push_str(&front.replace("\r\n", "\n"));
    let mut fence: Option<(char, usize)> = None;
    let mut blank_run = 0usize;

    for raw in body.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let was_in_fence = fence.is_some();
        let is_fence = util::update_fence(line, &mut fence);
        if was_in_fence || is_fence || fence.is_some() {
            blank_run = 0;
            out.push_str(line);
            out.push('\n');
            continue;
        }
        if line.trim().is_empty() {
            blank_run += 1;
            if blank_run == 1 {
                out.push('\n');
            }
            continue;
        }
        blank_run = 0;
        let trimmed_right = line.trim_end_matches([' ', '\t']);
        // Normalize ATX heading separator to a single space.
        let lead = trimmed_right.trim_start_matches(' ');
        let hashes = lead.bytes().take_while(|&b| b == b'#').count();
        if trimmed_right.len() - lead.len() < 4
            && (1..=6).contains(&hashes)
            && lead[hashes..].starts_with([' ', '\t'])
            && !lead[hashes..].trim().is_empty()
        {
            out.push_str(&trimmed_right[..trimmed_right.len() - lead.len()]);
            out.push_str(&lead[..hashes]);
            out.push(' ');
            out.push_str(lead[hashes..].trim_start_matches([' ', '\t']));
            out.push('\n');
        } else if line.ends_with("  ") && !line.ends_with("   ") {
            // Preserve Markdown two-space hard break.
            out.push_str(line);
            out.push('\n');
        } else {
            out.push_str(trimmed_right);
            out.push('\n');
        }
    }

    // Ensure exactly one trailing newline.
    while out.ends_with("\n\n") {
        out.pop();
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Native `mdformat` (check mode reports diffs with exit 1; write mode formats in place).
pub fn run_format(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let check = args.check_only || !args.fix;
    let mut report = ToolReport::new("mdformat", 1);

    for path in util::collect_files(&args.paths, is_markdown) {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let formatted = format_markdown(&content);
        if formatted != content {
            let rel = util::display_rel(&path, root);
            if check {
                report.findings.push(Finding::new(
                    "mdformat",
                    "formatting",
                    Severity::Error,
                    &rel,
                    1,
                    1,
                    "file would be reformatted by mdformat",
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
