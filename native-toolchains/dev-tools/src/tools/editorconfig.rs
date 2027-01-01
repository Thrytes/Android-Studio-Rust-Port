//! Native `editorconfig-checker`: parses `.editorconfig` files and validates project files.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

#[derive(Debug, Clone)]
struct Section {
    pattern: String,
    props: HashMap<String, String>,
}

#[derive(Debug, Clone, Default)]
struct EditorConfig {
    root: bool,
    sections: Vec<Section>,
}

fn parse_editorconfig(text: &str) -> EditorConfig {
    let mut cfg = EditorConfig::default();
    let mut current: Option<Section> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            if let Some(sec) = current.take() {
                cfg.sections.push(sec);
            }
            current = Some(Section {
                pattern: line[1..line.len() - 1].trim().to_string(),
                props: HashMap::new(),
            });
            continue;
        }
        let Some((k, v)) = line.split_once('=').or_else(|| line.split_once(':')) else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim().to_ascii_lowercase();
        if let Some(sec) = current.as_mut() {
            sec.props.insert(key, val);
        } else if key == "root" {
            cfg.root = val == "true";
        }
    }
    if let Some(sec) = current {
        cfg.sections.push(sec);
    }
    cfg
}

fn expand_braces(pattern: &str) -> Vec<String> {
    let Some(open) = pattern.find('{') else {
        return vec![pattern.to_string()];
    };
    let mut depth = 0usize;
    let mut close = None;
    for (i, ch) in pattern[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + i);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else {
        return vec![pattern.to_string()];
    };
    let prefix = &pattern[..open];
    let inner = &pattern[open + 1..close];
    let suffix = &pattern[close + 1..];
    if let Some((a_s, b_s)) = inner.split_once("..") {
        if let (Ok(a), Ok(b)) = (a_s.parse::<i64>(), b_s.parse::<i64>()) {
            if (b - a).abs() <= 200 {
                let mut out = Vec::new();
                let step = if a <= b { 1 } else { -1 };
                let mut cur = a;
                loop {
                    for s in expand_braces(&format!("{prefix}{cur}{suffix}")) {
                        out.push(s);
                    }
                    if cur == b {
                        break;
                    }
                    cur += step;
                }
                return out;
            }
        }
    }
    let mut alts = Vec::new();
    let mut start = 0;
    let mut nested = 0usize;
    for (i, ch) in inner.char_indices() {
        match ch {
            '{' => nested += 1,
            '}' => nested = nested.saturating_sub(1),
            ',' if nested == 0 => {
                alts.push(&inner[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    alts.push(&inner[start..]);
    let mut out = Vec::new();
    for alt in alts {
        for s in expand_braces(&format!("{prefix}{alt}{suffix}")) {
            out.push(s);
        }
    }
    out
}

fn glob_match_simple(pat: &str, text: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = text.chars().collect();
    fn rec(p: &[char], t: &[char]) -> bool {
        let (mut pi, mut ti) = (0usize, 0usize);
        while pi < p.len() {
            match p[pi] {
                '*' => {
                    if pi + 1 < p.len() && p[pi + 1] == '*' {
                        let next = pi + 2;
                        for k in ti..=t.len() {
                            if rec(&p[next..], &t[k..]) {
                                return true;
                            }
                        }
                        return false;
                    }
                    let next = pi + 1;
                    for k in ti..=t.len() {
                        if k > ti && t[k - 1] == '/' {
                            break;
                        }
                        if rec(&p[next..], &t[k..]) {
                            return true;
                        }
                    }
                    return false;
                }
                '?' => {
                    if ti >= t.len() || t[ti] == '/' {
                        return false;
                    }
                    pi += 1;
                    ti += 1;
                }
                '[' => {
                    if ti >= t.len() || t[ti] == '/' {
                        return false;
                    }
                    let mut end = pi + 1;
                    while end < p.len() && p[end] != ']' {
                        end += 1;
                    }
                    if end >= p.len() {
                        if p[pi] != t[ti] {
                            return false;
                        }
                        pi += 1;
                        ti += 1;
                        continue;
                    }
                    let negated = pi + 1 < end && (p[pi + 1] == '!' || p[pi + 1] == '^');
                    let chars = &p[pi + 1 + usize::from(negated)..end];
                    let matched = chars.contains(&t[ti]);
                    if matched == negated {
                        return false;
                    }
                    pi = end + 1;
                    ti += 1;
                }
                c => {
                    if ti >= t.len() || t[ti] != c {
                        return false;
                    }
                    pi += 1;
                    ti += 1;
                }
            }
        }
        ti == t.len()
    }
    rec(&p, &t)
}

fn section_matches(pattern: &str, rel_from_cfg: &str) -> bool {
    let norm = rel_from_cfg.replace('\\', "/");
    let base = norm.rsplit('/').next().unwrap_or(&norm);
    for expanded in expand_braces(pattern) {
        let target = if expanded.contains('/') {
            norm.as_str()
        } else {
            base
        };
        let cleaned = expanded.trim_start_matches('/');
        if glob_match_simple(cleaned, target) {
            return true;
        }
    }
    false
}

fn effective_props(file: &Path, root: &Path) -> HashMap<String, String> {
    let mut chain: Vec<(PathBuf, EditorConfig)> = Vec::new();
    let mut dir = file.parent();
    while let Some(d) = dir {
        let ec_path = d.join(".editorconfig");
        if ec_path.is_file() {
            if let Ok(text) = fs::read_to_string(&ec_path) {
                let parsed = parse_editorconfig(&text);
                let stop = parsed.root;
                chain.push((d.to_path_buf(), parsed));
                if stop {
                    break;
                }
            }
        }
        if d == root {
            break;
        }
        dir = d.parent();
    }
    chain.reverse();
    let mut merged = HashMap::new();
    for (cfg_dir, cfg) in chain {
        let rel = util::display_rel(file, &cfg_dir);
        for sec in cfg.sections {
            if section_matches(&sec.pattern, &rel) {
                for (k, v) in sec.props {
                    if v == "unset" {
                        merged.remove(&k);
                    } else {
                        merged.insert(k, v);
                    }
                }
            }
        }
    }
    merged
}

pub fn run(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("editorconfig-checker", 1);

    let files = util::collect_files(&args.paths, |path| {
        let name = util::name_lower(path);
        name != ".editorconfig" && !name.ends_with(".lock")
    });

    if files.is_empty() {
        return Ok(report);
    }

    let mut any_config = false;
    for path in files {
        let props = effective_props(&path, root);
        if props.is_empty() {
            continue;
        }
        any_config = true;
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let mut modified = content.clone();

        if let Some(eol) = props.get("end_of_line") {
            let has_crlf = content.contains("\r\n");
            let has_bare_lf = content.replace("\r\n", "").contains('\n');
            let has_bare_cr = content.replace("\r\n", "").contains('\r');
            match eol.as_str() {
                "lf" => {
                    if has_crlf || has_bare_cr {
                        report.findings.push(Finding::new(
                            "editorconfig-checker",
                            "end_of_line",
                            Severity::Error,
                            &rel,
                            1,
                            1,
                            "expected LF line endings",
                        ));
                        if args.fix {
                            modified = modified.replace("\r\n", "\n").replace('\r', "\n");
                        }
                    }
                }
                "crlf" => {
                    if has_bare_lf || has_bare_cr {
                        report.findings.push(Finding::new(
                            "editorconfig-checker",
                            "end_of_line",
                            Severity::Error,
                            &rel,
                            1,
                            1,
                            "expected CRLF line endings",
                        ));
                        if args.fix {
                            modified = modified
                                .replace("\r\n", "\n")
                                .replace('\r', "\n")
                                .replace('\n', "\r\n");
                        }
                    }
                }
                _ => {}
            }
        }

        if let Some(final_nl) = props.get("insert_final_newline") {
            if !content.is_empty() {
                let ends_nl = content.ends_with('\n');
                if final_nl == "true" && !ends_nl {
                    report.findings.push(Finding::new(
                        "editorconfig-checker",
                        "insert_final_newline",
                        Severity::Error,
                        &rel,
                        content.lines().count().max(1),
                        1,
                        "missing final newline",
                    ));
                    if args.fix {
                        let eol = if props.get("end_of_line").map(String::as_str) == Some("crlf") {
                            "\r\n"
                        } else {
                            "\n"
                        };
                        modified.push_str(eol);
                    }
                } else if final_nl == "false" && ends_nl {
                    report.findings.push(Finding::new(
                        "editorconfig-checker",
                        "insert_final_newline",
                        Severity::Error,
                        &rel,
                        content.lines().count().max(1),
                        1,
                        "unexpected final newline",
                    ));
                    if args.fix {
                        while modified.ends_with('\n') || modified.ends_with('\r') {
                            modified.pop();
                        }
                    }
                }
            }
        }

        let trim_ws = props
            .get("trim_trailing_whitespace")
            .is_some_and(|v| v == "true");
        let indent_style = props.get("indent_style").map(String::as_str);
        let indent_size = props
            .get("indent_size")
            .and_then(|s| s.parse::<usize>().ok());
        let max_len = args
            .max_line_length
            .or_else(|| props.get("max_line_length").and_then(|s| s.parse::<usize>().ok()));

        let mut fixed_lines = Vec::new();
        for (idx, line) in modified.split_inclusive('\n').enumerate() {
            let line_no = idx + 1;
            let body = util::strip_eol(line);
            let eol = &line[body.len()..];

            if trim_ws && (body.ends_with(' ') || body.ends_with('\t')) {
                let col = body.trim_end_matches([' ', '\t']).chars().count() + 1;
                report.findings.push(Finding::new(
                    "editorconfig-checker",
                    "trim_trailing_whitespace",
                    Severity::Error,
                    &rel,
                    line_no,
                    col,
                    "trailing whitespace",
                ));
                if args.fix {
                    fixed_lines.push(format!("{}{}", body.trim_end_matches([' ', '\t']), eol));
                    continue;
                }
            }

            if let Some(style) = indent_style {
                let lead: String = body
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .collect();
                if !lead.is_empty() && !body.trim_start().starts_with('*') {
                    if style == "space" && lead.contains('\t') {
                        report.findings.push(Finding::new(
                            "editorconfig-checker",
                            "indent_style",
                            Severity::Error,
                            &rel,
                            line_no,
                            1,
                            "expected space indentation, found tab",
                        ));
                    } else if style == "tab" && lead.starts_with(' ') {
                        let tab_width = indent_size.unwrap_or(4);
                        if lead.len() >= tab_width {
                            report.findings.push(Finding::new(
                                "editorconfig-checker",
                                "indent_style",
                                Severity::Error,
                                &rel,
                                line_no,
                                1,
                                "expected tab indentation, found spaces",
                            ));
                        }
                    } else if style == "space" {
                        if let Some(size) = indent_size {
                            if size > 0 && lead.len() % size != 0 {
                                report.findings.push(Finding::new(
                                    "editorconfig-checker",
                                    "indent_size",
                                    Severity::Warning,
                                    &rel,
                                    line_no,
                                    1,
                                    format!(
                                        "indentation of {} space(s) is not a multiple of {size}",
                                        lead.len()
                                    ),
                                ));
                            }
                        }
                    }
                }
            }

            if let Some(limit) = max_len {
                let len = body.chars().count();
                if len > limit {
                    report.findings.push(Finding::new(
                        "editorconfig-checker",
                        "max_line_length",
                        Severity::Warning,
                        &rel,
                        line_no,
                        limit + 1,
                        format!("line length {len} exceeds max_line_length {limit}"),
                    ));
                }
            }

            if args.fix {
                fixed_lines.push(line.to_string());
            }
        }

        if args.fix && trim_ws {
            modified = fixed_lines.concat();
        }
        if args.fix && modified != content {
            fs::write(&path, modified).map_err(|e| format!("{}: {e}", path.display()))?;
            report.files_modified += 1;
        }
    }

    if !any_config {
        report
            .skipped
            .push("no .editorconfig found governing the scanned files".to_string());
    }
    report.sort_findings();
    Ok(report)
}
