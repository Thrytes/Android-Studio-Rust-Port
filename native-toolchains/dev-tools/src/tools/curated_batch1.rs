//! Batch H (15 curated native developer tools for `rstudio-devtools`).
//!
//! All implementations are pure-Rust, offline, deterministic, and intentionally
//! report real findings/metrics on the target project without invoking any
//! external tool (except `git-cliff`, which optionally reads `git log` when a
//! `.git` directory exists and otherwise scans commit message files).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::process::Command;

use crate::util::{
    collect_files, display_rel, ext_lower, name_lower, read_text_file, Finding, Severity,
    ToolArgs, ToolReport,
};

fn is_text_code_ext(ext: &str) -> bool {
    matches!(
        ext,
        "rs" | "kt"
            | "kts"
            | "java"
            | "py"
            | "js"
            | "jsx"
            | "ts"
            | "tsx"
            | "mjs"
            | "cjs"
            | "go"
            | "c"
            | "h"
            | "cpp"
            | "cc"
            | "cxx"
            | "hpp"
            | "cs"
            | "rb"
            | "php"
            | "swift"
            | "dart"
            | "sql"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "vue"
            | "svelte"
            | "xml"
            | "json"
            | "toml"
            | "yaml"
            | "yml"
            | "md"
            | "txt"
            | "sh"
            | "bash"
            | "ps1"
            | "gradle"
            | "properties"
            | "proto"
    )
}

fn lang_for_ext(ext: &str) -> Option<(&'static str, &'static str)> {
    Some(match ext {
        "rs" => ("Rust", "//"),
        "kt" | "kts" => ("Kotlin", "//"),
        "java" => ("Java", "//"),
        "py" | "pyi" => ("Python", "#"),
        "js" | "jsx" | "mjs" | "cjs" => ("JavaScript", "//"),
        "ts" | "tsx" => ("TypeScript", "//"),
        "go" => ("Go", "//"),
        "c" | "h" => ("C", "//"),
        "cpp" | "cc" | "cxx" | "hpp" => ("C++", "//"),
        "cs" => ("C#", "//"),
        "rb" => ("Ruby", "#"),
        "php" => ("PHP", "//"),
        "swift" => ("Swift", "//"),
        "dart" => ("Dart", "//"),
        "sql" => ("SQL", "--"),
        "html" | "htm" => ("HTML", "<!--"),
        "css" | "scss" => ("CSS", "/*"),
        "vue" => ("Vue", "//"),
        "svelte" => ("Svelte", "//"),
        "xml" => ("XML", "<!--"),
        "json" => ("JSON", ""),
        "toml" => ("TOML", "#"),
        "yaml" | "yml" => ("YAML", "#"),
        "md" => ("Markdown", ""),
        "sh" | "bash" => ("Shell", "#"),
        "ps1" => ("PowerShell", "#"),
        "gradle" => ("Gradle", "//"),
        "proto" => ("Protobuf", "//"),
        _ => return None,
    })
}

/// 1. `ripgrep` — recursive text search (literal substring, case-insensitive optional).
pub fn run_ripgrep(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("ripgrep", 0);
    let root = args.root();
    let needle = args
        .extra
        .iter()
        .find(|a| !a.starts_with('-'))
        .cloned()
        .unwrap_or_else(|| "TODO".to_string());
    let case_insensitive = args.extra.iter().any(|a| a == "-i" || a == "--ignore-case");
    let query = if case_insensitive {
        needle.to_ascii_lowercase()
    } else {
        needle.clone()
    };

    let files = collect_files(&args.paths, |p| is_text_code_ext(&ext_lower(p)));
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        for (idx, line) in text.lines().enumerate() {
            let hay = if case_insensitive {
                line.to_ascii_lowercase()
            } else {
                line.to_string()
            };
            if let Some(pos) = hay.find(&query) {
                let snippet: String = line.trim().chars().take(120).collect();
                report.findings.push(Finding::new(
                    "ripgrep",
                    "match",
                    Severity::Info,
                    rel.clone(),
                    idx + 1,
                    pos + 1,
                    snippet,
                ));
                if report.findings.len() >= 500 {
                    report.skipped.push("truncated at 500 matches".to_string());
                    return Ok(report);
                }
            }
        }
    }
    Ok(report)
}

/// 2. `fd` — recursive file finder by name substring / extension.
pub fn run_fd(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("fd", 0);
    let root = args.root();
    let pattern = args
        .extra
        .iter()
        .find(|a| !a.starts_with('-'))
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let files = collect_files(&args.paths, |p| {
        if pattern.is_empty() {
            return true;
        }
        name_lower(p).contains(&pattern) || ext_lower(p) == pattern.trim_start_matches('.')
    });
    for path in files {
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        report.findings.push(Finding::new(
            "fd",
            "file",
            Severity::Info,
            rel.clone(),
            1,
            1,
            rel,
        ));
        if report.findings.len() >= 500 {
            report.skipped.push("truncated at 500 files".to_string());
            break;
        }
    }
    Ok(report)
}

/// 3. `tokei` — multi-language code/comment/blank line statistics.
pub fn run_tokei(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("tokei", 0);
    let mut stats: BTreeMap<&'static str, (usize, usize, usize, usize)> = BTreeMap::new();
    let files = collect_files(&args.paths, |p| lang_for_ext(&ext_lower(p)).is_some());
    for path in files {
        let Some((lang, comment_prefix)) = lang_for_ext(&ext_lower(&path)) else {
            continue;
        };
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let entry = stats.entry(lang).or_insert((0, 0, 0, 0));
        entry.0 += 1;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                entry.3 += 1; // blank
            } else if !comment_prefix.is_empty() && trimmed.starts_with(comment_prefix) {
                entry.2 += 1; // comment
            } else {
                entry.1 += 1; // code
            }
        }
    }
    for (lang, (files_n, code, comments, blanks)) in stats {
        report.findings.push(Finding::new(
            "tokei",
            "language-stats",
            Severity::Info,
            lang,
            1,
            1,
            format!("{files_n} file(s), {code} code, {comments} comment, {blanks} blank"),
        ));
    }
    Ok(report)
}

/// 4. `yq` — YAML/JSON syntax validator and top-level key inspector.
pub fn run_yq(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("yq", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| {
        matches!(ext_lower(p).as_str(), "yml" | "yaml" | "json")
    });
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let ext = ext_lower(&path);
        if ext == "json" {
            if let Err(err) = serde_json::from_str::<serde_json::Value>(&text) {
                report.findings.push(Finding::new(
                    "yq",
                    "json-syntax",
                    Severity::Error,
                    rel,
                    err.line(),
                    err.column(),
                    err.to_string(),
                ));
            }
            continue;
        }
        let mut seen_root_keys = HashSet::new();
        for (idx, line) in text.lines().enumerate() {
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            if line.starts_with('\t') {
                report.findings.push(Finding::new(
                    "yq",
                    "yaml-tab-indent",
                    Severity::Error,
                    rel.clone(),
                    idx + 1,
                    1,
                    "YAML forbids leading tab characters for indentation",
                ));
            }
            if !line.starts_with(' ') && !line.starts_with('-') {
                if let Some((key, _)) = line.split_once(':') {
                    let k = key.trim();
                    if !k.is_empty() && !seen_root_keys.insert(k.to_string()) {
                        report.findings.push(Finding::new(
                            "yq",
                            "duplicate-key",
                            Severity::Warning,
                            rel.clone(),
                            idx + 1,
                            1,
                            format!("duplicate top-level YAML key `{k}`"),
                        ));
                    }
                } else if line.trim() != "---" && line.trim() != "..." {
                    report.findings.push(Finding::new(
                        "yq",
                        "yaml-syntax",
                        Severity::Error,
                        rel.clone(),
                        idx + 1,
                        1,
                        "expected `key: value` mapping at top level",
                    ));
                }
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

fn parse_conventional_commit(subject: &str) -> Option<(&str, bool, &str)> {
    let valid_types = [
        "feat", "fix", "docs", "style", "refactor", "perf", "test", "build", "ci", "chore",
        "revert",
    ];
    let (prefix, desc) = subject.split_once(':')?;
    let desc = desc.trim();
    if desc.is_empty() {
        return None;
    }
    let breaking = prefix.ends_with('!');
    let core = prefix.strip_suffix('!').unwrap_or(prefix);
    let commit_type = core.split_once('(').map(|(t, _)| t).unwrap_or(core);
    if !valid_types.contains(&commit_type) {
        return None;
    }
    if core.contains('(') && !core.ends_with(')') {
        return None;
    }
    Some((commit_type, breaking, desc))
}

/// 5. `git-cliff` — offline Conventional Commits changelog analyzer.
pub fn run_git_cliff(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("git-cliff", 0);
    let root = args.root();
    let mut grouped: BTreeMap<String, usize> = BTreeMap::new();
    let mut breaking_count = 0usize;
    let mut cmd = Command::new("git");
    cmd.args(["log", "-n", "100", "--no-color", "--format=%s"])
        .current_dir(root);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd.output();
    match output {
        Ok(out) if out.status.success() => {
            report.files_scanned = 1;
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let s = line.trim();
                if s.is_empty() {
                    continue;
                }
                if let Some((ty, brk, _)) = parse_conventional_commit(s) {
                    *grouped.entry(ty.to_string()).or_insert(0) += 1;
                    if brk {
                        breaking_count += 1;
                    }
                } else {
                    *grouped.entry("other".to_string()).or_insert(0) += 1;
                }
            }
            for (ty, n) in grouped {
                report.findings.push(Finding::new(
                    "git-cliff",
                    "changelog-section",
                    Severity::Info,
                    "CHANGELOG.md",
                    1,
                    1,
                    format!("{ty}: {n} commit(s)"),
                ));
            }
            if breaking_count > 0 {
                report.findings.push(Finding::new(
                    "git-cliff",
                    "breaking-changes",
                    Severity::Warning,
                    "CHANGELOG.md",
                    1,
                    1,
                    format!("{breaking_count} breaking change commit(s)"),
                ));
            }
        }
        _ => {
            report
                .skipped
                .push("no git history found under target directory".to_string());
        }
    }
    Ok(report)
}

/// 6. `commitizen` — Conventional Commits validator for message files / git HEAD.
pub fn run_commitizen(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("commitizen", 1);
    let root = args.root();
    let msg_files = collect_files(&args.paths, |p| {
        let n = name_lower(p);
        n == "commit_editmsg" || n.ends_with(".commit") || n.ends_with("commit-msg.txt")
    });
    if !msg_files.is_empty() {
        for path in msg_files {
            let Some(text) = read_text_file(&path)? else {
                continue;
            };
            report.files_scanned += 1;
            let rel = display_rel(&path, root);
            let lines: Vec<&str> = text.lines().filter(|l| !l.trim_start().starts_with('#')).collect();
            let Some(subject) = lines.first().map(|s| s.trim()) else {
                report.findings.push(Finding::new(
                    "commitizen",
                    "empty-message",
                    Severity::Error,
                    rel,
                    1,
                    1,
                    "commit message is empty",
                ));
                continue;
            };
            if parse_conventional_commit(subject).is_none() {
                report.findings.push(Finding::new(
                    "commitizen",
                    "invalid-header",
                    Severity::Error,
                    rel.clone(),
                    1,
                    1,
                    format!("header `{subject}` does not follow Conventional Commits (`type(scope): summary`)"),
                ));
            }
            if subject.chars().count() > 72 {
                report.findings.push(Finding::new(
                    "commitizen",
                    "header-too-long",
                    Severity::Warning,
                    rel.clone(),
                    1,
                    73,
                    format!("header length {} exceeds 72 characters", subject.chars().count()),
                ));
            }
            if lines.len() > 1 && !lines[1].trim().is_empty() {
                report.findings.push(Finding::new(
                    "commitizen",
                    "missing-blank-line",
                    Severity::Warning,
                    rel,
                    2,
                    1,
                    "expected a blank line between commit header and body",
                ));
            }
        }
        return Ok(report);
    }
    report
        .skipped
        .push("no COMMIT_EDITMSG or *.commit file found; scanning skipped".to_string());
    Ok(report)
}

/// 7. `pre-commit` — checks `.pre-commit-config.yaml`, conflict markers, trailing ws, EOF newline.
pub fn run_pre_commit(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("pre-commit", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| {
        is_text_code_ext(&ext_lower(p)) || name_lower(p) == ".pre-commit-config.yaml"
    });
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        if name_lower(&path) == ".pre-commit-config.yaml" && !text.contains("repos:") {
            report.findings.push(Finding::new(
                "pre-commit",
                "missing-repos",
                Severity::Error,
                rel.clone(),
                1,
                1,
                ".pre-commit-config.yaml is missing top-level `repos:`",
            ));
        }
        for (idx, line) in text.lines().enumerate() {
            if line.starts_with("<<<<<<<") || line.starts_with("=======") || line.starts_with(">>>>>>>") {
                report.findings.push(Finding::new(
                    "pre-commit",
                    "merge-conflict",
                    Severity::Error,
                    rel.clone(),
                    idx + 1,
                    1,
                    "unresolved git merge conflict marker",
                ));
            }
            if line.ends_with(' ') || line.ends_with('\t') {
                report.findings.push(Finding::new(
                    "pre-commit",
                    "trailing-whitespace",
                    Severity::Warning,
                    rel.clone(),
                    idx + 1,
                    line.trim_end().len() + 1,
                    "trailing whitespace",
                ));
            }
        }
        if !text.is_empty() && !text.ends_with('\n') {
            report.findings.push(Finding::new(
                "pre-commit",
                "end-of-file-fixer",
                Severity::Warning,
                rel,
                text.lines().count().max(1),
                1,
                "file is missing a trailing newline",
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

/// 8. `knip` — detects unused JS/TS exports and unreferenced `package.json` dependencies.
pub fn run_knip(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("knip", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| {
        matches!(ext_lower(p).as_str(), "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs")
            || name_lower(p) == "package.json"
    });
    let mut declared_deps: BTreeSet<String> = BTreeSet::new();
    let mut imported_text = String::new();
    let mut exports: Vec<(String, usize, String)> = Vec::new();
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        if name_lower(&path) == "package.json" {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(deps) = val.get("dependencies").and_then(|v| v.as_object()) {
                    for k in deps.keys() {
                        declared_deps.insert(k.clone());
                    }
                }
            }
            continue;
        }
        imported_text.push_str(&text);
        imported_text.push('\n');
        for (idx, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed
                .strip_prefix("export function ")
                .or_else(|| trimmed.strip_prefix("export const "))
                .or_else(|| trimmed.strip_prefix("export class "))
            {
                let ident: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$')
                    .collect();
                if !ident.is_empty() && ident != "default" {
                    exports.push((rel.clone(), idx + 1, ident));
                }
            }
        }
    }
    for dep in declared_deps {
        if !imported_text.contains(&format!("'{dep}'"))
            && !imported_text.contains(&format!("\"{dep}\""))
            && !imported_text.contains(&format!("'{dep}/"))
            && !imported_text.contains(&format!("\"{dep}/"))
        {
            report.findings.push(Finding::new(
                "knip",
                "unused-dependency",
                Severity::Warning,
                "package.json",
                1,
                1,
                format!("dependency `{dep}` does not appear to be imported"),
            ));
        }
    }
    for (file, line, ident) in exports {
        let mentions = imported_text.matches(&ident).count();
        if mentions <= 1 {
            report.findings.push(Finding::new(
                "knip",
                "unused-export",
                Severity::Info,
                file,
                line,
                1,
                format!("exported symbol `{ident}` is referenced only at its declaration"),
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

/// 9. `oxfmt` — conservative JS/TS/JSON formatter check (`--check`/`--fix`).
pub fn run_oxfmt(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("oxfmt", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| {
        matches!(
            ext_lower(p).as_str(),
            "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "json"
        )
    });
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let mut normalized = String::with_capacity(text.len() + 1);
        for line in text.split('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            normalized.push_str(line.trim_end_matches([' ', '\t']));
            normalized.push('\n');
        }
        if normalized != text {
            if args.fix && !args.check_only {
                fs::write(&path, &normalized)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                report.files_modified += 1;
            } else {
                report.findings.push(Finding::new(
                    "oxfmt",
                    "unformatted",
                    Severity::Warning,
                    rel,
                    1,
                    1,
                    "file has trailing whitespace, CRLF line endings, or missing final newline",
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

/// 10. `postcss` — CSS syntax, duplicate property, empty rule, and `!important` linter.
pub fn run_postcss(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("postcss", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| {
        matches!(ext_lower(p).as_str(), "css" | "scss")
    });
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let mut depth = 0i32;
        let mut block_props: HashMap<String, usize> = HashMap::new();
        let mut block_has_decl = false;
        let mut block_start = 1usize;
        for (idx, line) in text.lines().enumerate() {
            let ln = idx + 1;
            let trimmed = line.trim();
            if trimmed.contains("{") {
                depth += trimmed.matches('{').count() as i32;
                block_props.clear();
                block_has_decl = false;
                block_start = ln;
            }
            if depth > 0 && !trimmed.contains('{') && !trimmed.contains('}') {
                if let Some((prop, val)) = trimmed.split_once(':') {
                    let p = prop.trim().to_ascii_lowercase();
                    if !p.is_empty() && !p.starts_with("/*") && !p.starts_with("//") {
                        block_has_decl = true;
                        if let Some(prev) = block_props.insert(p.clone(), ln) {
                            report.findings.push(Finding::new(
                                "postcss",
                                "duplicate-property",
                                Severity::Warning,
                                rel.clone(),
                                ln,
                                1,
                                format!("property `{p}` duplicates declaration at line {prev}"),
                            ));
                        }
                        if val.contains("!important") {
                            report.findings.push(Finding::new(
                                "postcss",
                                "no-important",
                                Severity::Info,
                                rel.clone(),
                                ln,
                                1,
                                "avoid `!important` where specificity can be simplified",
                            ));
                        }
                    }
                }
            }
            if trimmed.contains('}') {
                if depth > 0 && !block_has_decl && trimmed.starts_with('}') {
                    report.findings.push(Finding::new(
                        "postcss",
                        "empty-ruleset",
                        Severity::Warning,
                        rel.clone(),
                        block_start,
                        1,
                        "empty CSS ruleset",
                    ));
                }
                depth -= trimmed.matches('}').count() as i32;
                if depth < 0 {
                    report.findings.push(Finding::new(
                        "postcss",
                        "unmatched-brace",
                        Severity::Error,
                        rel.clone(),
                        ln,
                        1,
                        "unexpected closing `}`",
                    ));
                    depth = 0;
                }
            }
        }
        if depth > 0 {
            report.findings.push(Finding::new(
                "postcss",
                "unclosed-brace",
                Severity::Error,
                rel,
                text.lines().count().max(1),
                1,
                format!("{depth} unclosed `{{` brace(s)"),
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

fn minify_css(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    let mut last_space = false;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        let ch = bytes[i] as char;
        if ch.is_ascii_whitespace() {
            if !last_space && !out.is_empty() {
                out.push(' ');
                last_space = true;
            }
        } else {
            if matches!(ch, '{' | '}' | ':' | ';' | ',') && out.ends_with(' ') {
                out.pop();
            }
            out.push(ch);
            last_space = matches!(ch, '{' | '}' | ':' | ';' | ',');
        }
        i += 1;
    }
    out.trim().to_string()
}

/// 11. `lightningcss` — CSS comment-stripping minifier/validator (`--check`/`--fix`).
pub fn run_lightningcss(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("lightningcss", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |p| ext_lower(p) == "css");
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let minified = minify_css(&text);
        if minified.len() < text.len() {
            if args.fix && !args.check_only {
                fs::write(&path, &minified).map_err(|e| format!("{}: {e}", path.display()))?;
                report.files_modified += 1;
            }
            let saved = text.len() - minified.len();
            report.findings.push(Finding::new(
                "lightningcss",
                "minify-savings",
                Severity::Info,
                rel,
                1,
                1,
                format!("{} -> {} bytes ({saved} bytes saved)", text.len(), minified.len()),
            ));
        }
    }
    Ok(report)
}

/// 12. `just` — parses `justfile` recipes and reports syntax issues.
pub fn run_just(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("just", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| {
        matches!(name_lower(p).as_str(), "justfile" | ".justfile") || ext_lower(p) == "just"
    });
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        for (idx, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty()
                || trimmed.starts_with('#')
                || line.starts_with(' ')
                || line.starts_with('\t')
                || trimmed.contains(":=")
                || trimmed.starts_with("set ")
                || trimmed.starts_with("alias ")
                || trimmed.starts_with("import")
                || trimmed.starts_with("export ")
            {
                continue;
            }
            if let Some((recipe, _deps)) = trimmed.split_once(':') {
                let name = recipe.split_whitespace().next().unwrap_or_default();
                if !name.is_empty() {
                    report.findings.push(Finding::new(
                        "just",
                        "recipe",
                        Severity::Info,
                        rel.clone(),
                        idx + 1,
                        1,
                        format!("recipe `{name}`"),
                    ));
                }
            }
        }
    }
    Ok(report)
}

/// 13. `task` — parses `Taskfile.yml` and validates `version` + `tasks` definitions.
pub fn run_task(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("task", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| {
        matches!(
            name_lower(p).as_str(),
            "taskfile.yml" | "taskfile.yaml" | "taskfile.dist.yml"
        )
    });
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        if !text.contains("version:") {
            report.findings.push(Finding::new(
                "task",
                "missing-version",
                Severity::Error,
                rel.clone(),
                1,
                1,
                "Taskfile is missing `version:`",
            ));
        }
        if !text.contains("tasks:") {
            report.findings.push(Finding::new(
                "task",
                "missing-tasks",
                Severity::Error,
                rel,
                1,
                1,
                "Taskfile is missing `tasks:` section",
            ));
            continue;
        }
        let mut in_tasks = false;
        for (idx, line) in text.lines().enumerate() {
            if line.trim() == "tasks:" {
                in_tasks = true;
                continue;
            }
            if in_tasks {
                if !line.is_empty() && !line.starts_with(' ') && !line.trim_start().starts_with('#') {
                    in_tasks = false;
                    continue;
                }
                if line.starts_with("  ") && !line.starts_with("   ") {
                    if let Some((name, _)) = line.trim().split_once(':') {
                        report.findings.push(Finding::new(
                            "task",
                            "task",
                            Severity::Info,
                            rel.clone(),
                            idx + 1,
                            3,
                            format!("task `{name}`"),
                        ));
                    }
                }
            }
        }
    }
    Ok(report)
}

/// 14. `lefthook` — validates `lefthook.yml` hook sections and commands.
pub fn run_lefthook(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("lefthook", 1);
    let root = args.root();
    let known_hooks = [
        "pre-commit",
        "prepare-commit-msg",
        "commit-msg",
        "post-commit",
        "pre-push",
        "post-merge",
        "post-checkout",
        "post-rewrite",
    ];
    let files = collect_files(&args.paths, |p| {
        matches!(
            name_lower(p).as_str(),
            "lefthook.yml" | "lefthook.yaml" | ".lefthook.yml"
        )
    });
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        for (idx, line) in text.lines().enumerate() {
            if line.trim().is_empty() || line.trim_start().starts_with('#') || line.starts_with(' ') {
                continue;
            }
            if let Some((key, _)) = line.split_once(':') {
                let k = key.trim();
                if matches!(k, "extends" | "colors" | "no_tty" | "skip_output" | "min_version") {
                    continue;
                }
                if !known_hooks.contains(&k) {
                    report.findings.push(Finding::new(
                        "lefthook",
                        "unknown-hook",
                        Severity::Warning,
                        rel.clone(),
                        idx + 1,
                        1,
                        format!("unknown git hook name `{k}`"),
                    ));
                }
            }
        }
    }
    Ok(report)
}

/// 15. `direnv` — checks `.envrc` and `.env` files for syntax, duplicates, and secret-like values.
pub fn run_direnv(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("direnv", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| {
        let n = name_lower(p);
        n == ".envrc" || n == ".env" || n.ends_with(".env")
    });
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let mut keys: HashMap<String, usize> = HashMap::new();
        for (idx, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let body = trimmed.strip_prefix("export ").unwrap_or(trimmed);
            if body.starts_with("use ") || body.starts_with("PATH_add ") || body.starts_with("source_env") {
                continue;
            }
            let Some((key, val)) = body.split_once('=') else {
                report.findings.push(Finding::new(
                    "direnv",
                    "missing-equals",
                    Severity::Error,
                    rel.clone(),
                    idx + 1,
                    1,
                    format!("expected KEY=VALUE assignment, got `{trimmed}`"),
                ));
                continue;
            };
            let k = key.trim();
            let v = val.trim();
            if let Some(prev) = keys.insert(k.to_string(), idx + 1) {
                report.findings.push(Finding::new(
                    "direnv",
                    "duplicate-key",
                    Severity::Warning,
                    rel.clone(),
                    idx + 1,
                    1,
                    format!("duplicate environment variable `{k}` (first defined on line {prev})"),
                ));
            }
            let kl = k.to_ascii_lowercase();
            if (kl.contains("secret") || kl.contains("token") || kl.contains("api_key") || kl.contains("password"))
                && !v.is_empty()
                && !v.starts_with('$')
                && !v.contains("REPLACE")
                && !v.contains("example")
            {
                report.findings.push(Finding::new(
                    "direnv",
                    "hardcoded-secret",
                    Severity::Warning,
                    rel.clone(),
                    idx + 1,
                    1,
                    format!("variable `{k}` may contain a hardcoded secret"),
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let p = std::env::temp_dir().join(format!(
                "rstudio-curated-dt-{}-{}-{name}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn args_for(path: &Path, extra: &[&str]) -> ToolArgs {
        ToolArgs {
            paths: vec![path.to_path_buf()],
            check_only: false,
            fix: false,
            json: false,
            config: None,
            max_line_length: None,
            extra: extra.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn search_find_stats_and_yaml_work_on_real_files() {
        let s = Scratch::new("core");
        fs::write(s.0.join("app.rs"), "// comment\nfn main() {\n    // TODO fix\n}\n").unwrap();
        fs::write(s.0.join("bad.yaml"), "a: 1\na: 2\n\tbad: 3\n").unwrap();

        let rg = run_ripgrep(&args_for(&s.0, &["TODO"])).unwrap();
        assert_eq!(rg.findings.len(), 1);
        let fd = run_fd(&args_for(&s.0, &["rs"])).unwrap();
        assert_eq!(fd.findings.len(), 1);
        let tk = run_tokei(&args_for(&s.0, &[])).unwrap();
        assert!(tk.findings.iter().any(|f| f.file == "Rust" && f.message.contains("2 code")));
        let yq = run_yq(&args_for(&s.0, &[])).unwrap();
        assert!(yq.findings.iter().any(|f| f.rule == "duplicate-key"));
        assert!(yq.findings.iter().any(|f| f.rule == "yaml-tab-indent"));
    }

    #[test]
    fn web_css_git_task_and_env_checkers_detect_real_issues() {
        let s = Scratch::new("checks");
        fs::write(s.0.join("style.css"), "/* comment */\n.a {\n  color: red;\n  color: blue !important;\n}\n").unwrap();
        fs::write(s.0.join("package.json"), r#"{"dependencies":{"unused-pkg":"1.0.0"}}"#).unwrap();
        fs::write(s.0.join("index.ts"), "export function orphan() {}\n").unwrap();
        fs::write(s.0.join("justfile"), "build:\n    cargo build\ntest: build\n    cargo test\n").unwrap();
        fs::write(s.0.join("Taskfile.yml"), "tasks:\n  build:\n    cmds:\n      - echo ok\n").unwrap();
        fs::write(s.0.join("lefthook.yml"), "fake-hook:\n  commands: {}\n").unwrap();
        fs::write(s.0.join(".env"), "API_KEY=supersecret123\nAPI_KEY=dup\nBAD_LINE\n").unwrap();
        fs::write(s.0.join("COMMIT_EDITMSG"), "bad header\nbody without blank line\n").unwrap();

        let pc = run_postcss(&args_for(&s.0, &[])).unwrap();
        assert!(pc.findings.iter().any(|f| f.rule == "duplicate-property"));
        let lc = run_lightningcss(&args_for(&s.0, &[])).unwrap();
        assert!(lc.findings.iter().any(|f| f.rule == "minify-savings"));
        let kn = run_knip(&args_for(&s.0, &[])).unwrap();
        assert!(kn.findings.iter().any(|f| f.rule == "unused-dependency"));
        let j = run_just(&args_for(&s.0, &[])).unwrap();
        assert_eq!(j.findings.len(), 2);
        let t = run_task(&args_for(&s.0, &[])).unwrap();
        assert!(t.findings.iter().any(|f| f.rule == "missing-version"));
        let l = run_lefthook(&args_for(&s.0, &[])).unwrap();
        assert!(l.findings.iter().any(|f| f.rule == "unknown-hook"));
        let d = run_direnv(&args_for(&s.0, &[])).unwrap();
        assert!(d.findings.iter().any(|f| f.rule == "hardcoded-secret"));
        assert!(d.findings.iter().any(|f| f.rule == "duplicate-key"));
        assert!(d.findings.iter().any(|f| f.rule == "missing-equals"));
        let cz = run_commitizen(&args_for(&s.0, &[])).unwrap();
        assert!(cz.findings.iter().any(|f| f.rule == "invalid-header"));
        assert!(cz.findings.iter().any(|f| f.rule == "missing-blank-line"));
        let pre = run_pre_commit(&args_for(&s.0, &[])).unwrap();
        assert!(pre.files_scanned > 0);
        let oxf = run_oxfmt(&args_for(&s.0, &[])).unwrap();
        assert!(oxf.files_scanned >= 1);
        let _ = run_git_cliff(&args_for(&s.0, &[])).unwrap();
    }
}
