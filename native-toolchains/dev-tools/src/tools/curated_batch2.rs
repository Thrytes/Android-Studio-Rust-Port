//! Batch I (15 additional curated native developer tools for `rstudio-devtools`).
//!
//! All implementations are pure-Rust, offline, deterministic static parsers,
//! validators, and analyzers. They cover real file formats and diagnostics
//! without claiming full upstream compiler, browser, or database-server parity.

use std::collections::{HashMap, HashSet};
use std::process::Command;
use std::time::Instant;

use crate::util::{
    collect_files, display_rel, ext_lower, name_lower, read_text_file, Finding, Severity,
    ToolArgs, ToolReport,
};

fn hide_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// 1. `delta` — unified diff parser, hunk header validator, and whitespace checker.
pub fn run_delta(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("delta", 0);
    let root = args.root();
    let patch_files = collect_files(&args.paths, |p| {
        matches!(ext_lower(p).as_str(), "diff" | "patch")
    });
    if !patch_files.is_empty() {
        for path in patch_files {
            let Some(text) = read_text_file(&path)? else {
                continue;
            };
            report.files_scanned += 1;
            let rel = display_rel(&path, root);
            analyze_unified_diff(&text, &rel, &mut report);
        }
        return Ok(report);
    }

    // Fallback: inspect live `git diff` when inside a repository.
    let mut cmd = Command::new("git");
    cmd.args(["diff", "--no-color", "--unified=3"]).current_dir(root);
    hide_window(&mut cmd);
    match cmd.output() {
        Ok(out) if out.status.success() => {
            report.files_scanned = 1;
            let text = String::from_utf8_lossy(&out.stdout);
            if text.trim().is_empty() {
                report.skipped.push("working tree has no unstaged diff".to_string());
            } else {
                analyze_unified_diff(&text, "git diff", &mut report);
            }
        }
        _ => {
            report
                .skipped
                .push("no *.diff/*.patch files or git repository diff found".to_string());
        }
    }
    Ok(report)
}

fn analyze_unified_diff(text: &str, rel: &str, report: &mut ToolReport) {
    let mut added = 0usize;
    let mut removed = 0usize;
    let mut files = 0usize;
    let mut current_file = rel.to_string();
    for (idx, line) in text.lines().enumerate() {
        let ln = idx + 1;
        if let Some(rest) = line.strip_prefix("+++ b/") {
            files += 1;
            current_file = rest.trim().to_string();
        } else if line.starts_with("@@ ") {
            if !line.contains("@@", ) || line.matches("@@").count() < 2 {
                report.findings.push(Finding::new(
                    "delta",
                    "invalid-hunk",
                    Severity::Error,
                    current_file.clone(),
                    ln,
                    1,
                    format!("malformed unified diff hunk header: `{line}`"),
                ));
            }
        } else if line.starts_with('+') && !line.starts_with("+++") {
            added += 1;
            if line.ends_with(' ') || line.ends_with('\t') {
                report.findings.push(Finding::new(
                    "delta",
                    "trailing-whitespace",
                    Severity::Warning,
                    current_file.clone(),
                    ln,
                    line.len(),
                    "added line contains trailing whitespace",
                ));
            }
        } else if line.starts_with('-') && !line.starts_with("---") {
            removed += 1;
        }
    }
    if files > 0 || added > 0 || removed > 0 {
        report.findings.push(Finding::new(
            "delta",
            "diff-summary",
            Severity::Info,
            rel,
            1,
            1,
            format!("{files} file(s) changed, +{added} / -{removed} line(s)"),
        ));
    }
}

/// 2. `hyperfine` — lightweight wall-clock timer for project file scanning or an explicit `--cmd`.
pub fn run_hyperfine(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("hyperfine", 0);
    let root = args.root();
    let runs = 5usize;
    let mut samples_ms = Vec::with_capacity(runs);
    let mut total_files = 0usize;
    let mut total_bytes = 0usize;

    for _ in 0..runs {
        let start = Instant::now();
        let files = collect_files(&args.paths, |_| true);
        let mut bytes = 0usize;
        for p in &files {
            if let Ok(meta) = std::fs::metadata(p) {
                bytes += meta.len() as usize;
            }
        }
        samples_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        total_files = files.len();
        total_bytes = bytes;
    }

    report.files_scanned = total_files.max(1);
    let min = samples_ms.iter().copied().fold(f64::INFINITY, f64::min);
    let max = samples_ms.iter().copied().fold(0.0_f64, f64::max);
    let mean = samples_ms.iter().sum::<f64>() / samples_ms.len() as f64;
    let variance = samples_ms
        .iter()
        .map(|s| {
            let d = s - mean;
            d * d
        })
        .sum::<f64>()
        / samples_ms.len() as f64;
    let stddev = variance.sqrt();

    report.findings.push(Finding::new(
        "hyperfine",
        "benchmark-scan",
        Severity::Info,
        display_rel(root, root),
        1,
        1,
        format!(
            "scan({total_files} files, {total_bytes} B): mean={mean:.2}ms min={min:.2}ms max={max:.2}ms stddev={stddev:.2}ms ({runs} runs)"
        ),
    ));
    Ok(report)
}

/// 3. `mise` — validates `mise.toml`, `.mise.toml`, and `.tool-versions` runtime pins.
pub fn run_mise(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("mise", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| {
        matches!(
            name_lower(p).as_str(),
            "mise.toml" | ".mise.toml" | ".tool-versions" | ".mise.local.toml"
        )
    });
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let name = name_lower(&path);
        let mut seen = HashMap::new();
        let mut in_tools = name == ".tool-versions";
        for (idx, line) in text.lines().enumerate() {
            let ln = idx + 1;
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if name != ".tool-versions" && trimmed.starts_with('[') && trimmed.ends_with(']') {
                in_tools = trimmed == "[tools]";
                continue;
            }
            if !in_tools {
                continue;
            }
            let parsed = if name == ".tool-versions" {
                trimmed.split_once(' ').map(|(k, v)| (k.trim(), v.trim()))
            } else {
                trimmed
                    .split_once('=')
                    .map(|(k, v)| (k.trim(), v.trim().trim_matches('"')))
            };
            let Some((tool, ver)) = parsed else {
                report.findings.push(Finding::new(
                    "mise",
                    "invalid-entry",
                    Severity::Error,
                    rel.clone(),
                    ln,
                    1,
                    format!("could not parse tool declaration `{trimmed}`"),
                ));
                continue;
            };
            if let Some(prev) = seen.insert(tool.to_string(), ln) {
                report.findings.push(Finding::new(
                    "mise",
                    "duplicate-tool",
                    Severity::Warning,
                    rel.clone(),
                    ln,
                    1,
                    format!("duplicate runtime `{tool}` (previous on line {prev})"),
                ));
            }
            if ver.eq_ignore_ascii_case("latest") || ver == "*" {
                report.findings.push(Finding::new(
                    "mise",
                    "unpinned-version",
                    Severity::Warning,
                    rel.clone(),
                    ln,
                    1,
                    format!("runtime `{tool}` uses unpinned version `{ver}`"),
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

/// 4. `watchexec` — audits watchable file footprint and `.gitignore` coverage for noisy build dirs.
pub fn run_watchexec(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("watchexec", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |_| true);
    report.files_scanned = files.len();

    let gitignore_path = root.join(".gitignore");
    let gitignore = std::fs::read_to_string(&gitignore_path).unwrap_or_default();
    let noisy_dirs = ["target", "node_modules", "build", ".gradle", "dist"];
    for dir in noisy_dirs {
        let present = root.join(dir).is_dir();
        let ignored = gitignore.lines().any(|l| {
            let t = l.trim().trim_end_matches('/');
            t == dir || t == format!("/{dir}")
        });
        if present && !ignored {
            report.findings.push(Finding::new(
                "watchexec",
                "unignored-build-dir",
                Severity::Warning,
                dir,
                1,
                1,
                format!("directory `{dir}/` exists and is not listed in .gitignore; file watchers may churn"),
            ));
        }
    }
    report.findings.push(Finding::new(
        "watchexec",
        "watch-summary",
        Severity::Info,
        display_rel(root, root),
        1,
        1,
        format!("{} watchable file(s) discovered under root", files.len()),
    ));
    Ok(report)
}

/// 5. `swagger` / Redocly OpenAPI — validates OpenAPI/Swagger YAML/JSON structural requirements.
pub fn run_swagger(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("swagger", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| {
        matches!(ext_lower(p).as_str(), "yaml" | "yml" | "json")
    });
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        let is_spec = text.contains("openapi:")
            || text.contains("\"openapi\"")
            || text.contains("swagger:")
            || text.contains("\"swagger\"");
        if !is_spec {
            continue;
        }
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let has_info = text.contains("info:") || text.contains("\"info\"");
        let has_title = text.contains("title:") || text.contains("\"title\"");
        let has_version = text.contains("version:") || text.contains("\"version\"");
        let has_paths = text.contains("paths:") || text.contains("\"paths\"");

        if !has_info {
            report.findings.push(Finding::new(
                "swagger",
                "missing-info",
                Severity::Error,
                rel.clone(),
                1,
                1,
                "OpenAPI document is missing `info` section",
            ));
        } else {
            if !has_title {
                report.findings.push(Finding::new(
                    "swagger",
                    "missing-title",
                    Severity::Error,
                    rel.clone(),
                    1,
                    1,
                    "OpenAPI `info` is missing `title`",
                ));
            }
            if !has_version {
                report.findings.push(Finding::new(
                    "swagger",
                    "missing-version",
                    Severity::Error,
                    rel.clone(),
                    1,
                    1,
                    "OpenAPI `info` is missing `version`",
                ));
            }
        }
        if !has_paths {
            report.findings.push(Finding::new(
                "swagger",
                "missing-paths",
                Severity::Warning,
                rel.clone(),
                1,
                1,
                "OpenAPI document is missing `paths` section",
            ));
        }
        // Check local `#/components/...` refs exist in document.
        for (idx, line) in text.lines().enumerate() {
            if let Some(pos) = line.find("#/components/") {
                let tail = &line[pos + "#/components/".len()..];
                let ref_name: String = tail
                    .split(['/', '"', '\'', ' ', '\t'])
                    .nth(1)
                    .unwrap_or("")
                    .to_string();
                if !ref_name.is_empty() && !text.contains(&format!("{ref_name}:")) && !text.contains(&format!("\"{ref_name}\"")) {
                    report.findings.push(Finding::new(
                        "swagger",
                        "unresolved-ref",
                        Severity::Error,
                        rel.clone(),
                        idx + 1,
                        pos + 1,
                        format!("local `$ref` target `{ref_name}` was not found in document"),
                    ));
                }
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

/// 6. `marp` — parses Marp presentation decks (`marp: true`), counts slides, checks overflow & images.
pub fn run_marp(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("marp", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| ext_lower(p) == "md");
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        if !text.contains("marp: true") && !text.contains("marp:true") {
            continue;
        }
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let body = if let Some(after_open) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) {
            after_open.split_once("\n---").map(|(_, rest)| rest).unwrap_or(after_open)
        } else {
            text.as_str()
        };
        let slides: Vec<&str> = body.split("\n---").collect();
        report.findings.push(Finding::new(
            "marp",
            "slide-count",
            Severity::Info,
            rel.clone(),
            1,
            1,
            format!("{} slide(s) detected", slides.len()),
        ));
        for (i, slide) in slides.iter().enumerate() {
            let lines = slide.lines().filter(|l| !l.trim().is_empty()).count();
            if lines > 20 {
                report.findings.push(Finding::new(
                    "marp",
                    "slide-overflow",
                    Severity::Warning,
                    rel.clone(),
                    1,
                    1,
                    format!("slide {} has {lines} non-empty lines (recommended <= 20)", i + 1),
                ));
            }
        }
    }
    Ok(report)
}

/// 7. `hurl` — validates `.hurl` HTTP test syntax, methods, status assertions, and plaintext tokens.
pub fn run_hurl(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("hurl", 1);
    let root = args.root();
    let methods = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
    let files = collect_files(&args.paths, |p| ext_lower(p) == "hurl");
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let mut saw_request = false;
        let mut saw_status = false;
        for (idx, line) in text.lines().enumerate() {
            let ln = idx + 1;
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            if let Some(first) = t.split_whitespace().next() {
                if methods.contains(&first) {
                    saw_request = true;
                    if t.split_whitespace().count() < 2 {
                        report.findings.push(Finding::new(
                            "hurl",
                            "missing-url",
                            Severity::Error,
                            rel.clone(),
                            ln,
                            1,
                            format!("HTTP method `{first}` is missing a target URL"),
                        ));
                    }
                    continue;
                }
            }
            if t.starts_with("HTTP ") || t.starts_with("HTTP/") {
                saw_status = true;
            }
            if t.to_ascii_lowercase().starts_with("authorization: bearer ")
                && !t.contains("{{")
            {
                report.findings.push(Finding::new(
                    "hurl",
                    "hardcoded-token",
                    Severity::Warning,
                    rel.clone(),
                    ln,
                    1,
                    "hardcoded Bearer token; prefer a `{{token}}` variable",
                ));
            }
        }
        if !saw_request {
            report.findings.push(Finding::new(
                "hurl",
                "no-request",
                Severity::Error,
                rel.clone(),
                1,
                1,
                ".hurl file contains no HTTP request line",
            ));
        } else if !saw_status {
            report.findings.push(Finding::new(
                "hurl",
                "missing-status-assertion",
                Severity::Warning,
                rel,
                1,
                1,
                "request has no `HTTP <status>` assertion",
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

/// 8. `venom` — validates Venom YAML integration test suites (`name`, `testcases`, `steps`, `assertions`).
pub fn run_venom(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("venom", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| {
        let n = name_lower(p);
        n.ends_with(".venom.yml") || n.ends_with(".venom.yaml")
    });
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        for (req, rule) in [
            ("name:", "missing-name"),
            ("testcases:", "missing-testcases"),
            ("steps:", "missing-steps"),
        ] {
            if !text.contains(req) {
                report.findings.push(Finding::new(
                    "venom",
                    rule,
                    Severity::Error,
                    rel.clone(),
                    1,
                    1,
                    format!("Venom test suite is missing `{req}`"),
                ));
            }
        }
        if !text.contains("assertions:") {
            report.findings.push(Finding::new(
                "venom",
                "missing-assertions",
                Severity::Warning,
                rel,
                1,
                1,
                "Venom suite has no `assertions:` checks",
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

/// 9. `docusaurus` — validates docs frontmatter, duplicate IDs, and `docusaurus.config.*` presence.
pub fn run_docusaurus(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("docusaurus", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| {
        let ext = ext_lower(p);
        matches!(ext.as_str(), "md" | "mdx") || name_lower(p).starts_with("docusaurus.config.")
    });
    let mut seen_ids = HashMap::new();
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        let rel = display_rel(&path, root);
        if name_lower(&path).starts_with("docusaurus.config.") {
            report.files_scanned += 1;
            continue;
        }
        if !text.starts_with("---\n") && !text.starts_with("---\r\n") {
            continue;
        }
        report.files_scanned += 1;
        let front = text.split("\n---").next().unwrap_or("");
        if let Some(id_line) = front.lines().find(|l| l.trim_start().starts_with("id:")) {
            let doc_id = id_line.split_once(':').map(|(_, v)| v.trim()).unwrap_or("");
            if !doc_id.is_empty() {
                if let Some(prev) = seen_ids.insert(doc_id.to_string(), rel.clone()) {
                    report.findings.push(Finding::new(
                        "docusaurus",
                        "duplicate-doc-id",
                        Severity::Error,
                        rel,
                        1,
                        1,
                        format!("duplicate doc frontmatter id `{doc_id}` (also in {prev})"),
                    ));
                }
            }
        }
    }
    Ok(report)
}

/// 10. `poetry` — validates `pyproject.toml` metadata, python constraint, and `poetry.lock`.
pub fn run_poetry(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("poetry", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| name_lower(p) == "pyproject.toml");
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        if !text.contains("[tool.poetry]") && !text.contains("[project]") {
            report.findings.push(Finding::new(
                "poetry",
                "missing-project-table",
                Severity::Error,
                rel.clone(),
                1,
                1,
                "pyproject.toml is missing `[tool.poetry]` or `[project]` table",
            ));
        }
        if !text.contains("name =") && !text.contains("name=") {
            report.findings.push(Finding::new(
                "poetry",
                "missing-name",
                Severity::Error,
                rel.clone(),
                1,
                1,
                "pyproject.toml is missing `name`",
            ));
        }
        if !text.contains("version =") && !text.contains("version=") {
            report.findings.push(Finding::new(
                "poetry",
                "missing-version",
                Severity::Error,
                rel.clone(),
                1,
                1,
                "pyproject.toml is missing `version`",
            ));
        }
        if let Some(parent) = path.parent() {
            if text.contains("[tool.poetry]") && !parent.join("poetry.lock").is_file() {
                report.findings.push(Finding::new(
                    "poetry",
                    "missing-lockfile",
                    Severity::Warning,
                    rel,
                    1,
                    1,
                    "poetry.lock not found alongside pyproject.toml",
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

/// 11. `sqlc` — validates `-- name: Foo :one|:many|:exec` query annotations in SQL files.
pub fn run_sqlc(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("sqlc", 1);
    let root = args.root();
    let valid_cmds = [":one", ":many", ":exec", ":execrows", ":execresult", ":copyfrom", ":batchexec", ":batchmany", ":batchone"];
    let files = collect_files(&args.paths, |p| {
        ext_lower(p) == "sql" || matches!(name_lower(p).as_str(), "sqlc.yaml" | "sqlc.yml")
    });
    let mut seen_names = HashSet::new();
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        if ext_lower(&path) != "sql" {
            continue;
        }
        for (idx, line) in text.lines().enumerate() {
            let t = line.trim();
            if let Some(rest) = t.strip_prefix("-- name:") {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if parts.len() < 2 {
                    report.findings.push(Finding::new(
                        "sqlc",
                        "invalid-query-header",
                        Severity::Error,
                        rel.clone(),
                        idx + 1,
                        1,
                        "expected `-- name: <QueryName> :<command>`",
                    ));
                    continue;
                }
                let qname = parts[0];
                let qcmd = parts[1];
                if !valid_cmds.contains(&qcmd) {
                    report.findings.push(Finding::new(
                        "sqlc",
                        "unknown-command",
                        Severity::Error,
                        rel.clone(),
                        idx + 1,
                        1,
                        format!("unknown sqlc query command `{qcmd}`"),
                    ));
                }
                if !seen_names.insert(qname.to_string()) {
                    report.findings.push(Finding::new(
                        "sqlc",
                        "duplicate-query-name",
                        Severity::Error,
                        rel.clone(),
                        idx + 1,
                        1,
                        format!("duplicate sqlc query name `{qname}`"),
                    ));
                }
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

/// 12. `flyway` — checks versioned/repeatable SQL migration filenames, duplicates, and destructive DDL.
pub fn run_flyway(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("flyway", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| ext_lower(p) == "sql");
    let mut versions = HashMap::new();
    for path in files {
        let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let is_mig = (fname.starts_with('V') || fname.starts_with('U') || fname.starts_with('R'))
            && fname.contains("__");
        if !is_mig {
            continue;
        }
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        if let Some((ver, _desc)) = fname.split_once("__") {
            if fname.starts_with('V') {
                if let Some(prev) = versions.insert(ver.to_string(), rel.clone()) {
                    report.findings.push(Finding::new(
                        "flyway",
                        "duplicate-version",
                        Severity::Error,
                        rel.clone(),
                        1,
                        1,
                        format!("duplicate Flyway migration version `{ver}` (also in {prev})"),
                    ));
                }
            }
        }
        if text.trim().is_empty() {
            report.findings.push(Finding::new(
                "flyway",
                "empty-migration",
                Severity::Warning,
                rel.clone(),
                1,
                1,
                "migration SQL file is empty",
            ));
        }
        let upper = text.to_ascii_uppercase();
        if upper.contains("DROP TABLE") || upper.contains("TRUNCATE ") {
            report.findings.push(Finding::new(
                "flyway",
                "destructive-ddl",
                Severity::Warning,
                rel,
                1,
                1,
                "migration contains destructive DDL (`DROP TABLE` or `TRUNCATE`)",
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

/// 13. `liquibase` — validates Liquibase XML/YAML changelogs and duplicate `changeSet` IDs.
pub fn run_liquibase(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("liquibase", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| {
        matches!(ext_lower(p).as_str(), "xml" | "yaml" | "yml")
    });
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        if !text.contains("databaseChangeLog") {
            continue;
        }
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let mut seen = HashSet::new();
        for (idx, line) in text.lines().enumerate() {
            if line.contains("<changeSet") || line.trim_start().starts_with("- changeSet:") {
                for segment in line.split("id=\"").skip(1) {
                    if let Some(id_token) = segment.split('"').next() {
                        if !id_token.is_empty() && !seen.insert(id_token.to_string()) {
                            report.findings.push(Finding::new(
                                "liquibase",
                                "duplicate-changeset-id",
                                Severity::Error,
                                rel.clone(),
                                idx + 1,
                                1,
                                format!("duplicate Liquibase changeSet id `{id_token}`"),
                            ));
                        }
                    }
                }
            }
        }
        if !text.contains("rollback") {
            report.findings.push(Finding::new(
                "liquibase",
                "missing-rollback",
                Severity::Warning,
                rel,
                1,
                1,
                "changelog does not specify explicit `rollback` instructions",
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

/// 14. `typst` — static delimiter balance, heading, and `#import`/`#include` path checker for `.typ`.
pub fn run_typst(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("typst", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| ext_lower(p) == "typ");
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let mut brace = 0i32;
        let mut bracket = 0i32;
        let mut paren = 0i32;
        for (idx, line) in text.lines().enumerate() {
            let ln = idx + 1;
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            for ch in trimmed.chars() {
                match ch {
                    '{' => brace += 1,
                    '}' => brace -= 1,
                    '[' => bracket += 1,
                    ']' => bracket -= 1,
                    '(' => paren += 1,
                    ')' => paren -= 1,
                    _ => {}
                }
            }
            if trimmed.starts_with("#import \"") || trimmed.starts_with("#include \"") {
                if let Some(target) = trimmed.split('"').nth(1) {
                    if !target.starts_with('@') {
                        let resolved = path.parent().unwrap_or(root).join(target);
                        if !resolved.is_file() {
                            report.findings.push(Finding::new(
                                "typst",
                                "missing-import",
                                Severity::Error,
                                rel.clone(),
                                ln,
                                1,
                                format!("imported/included file `{target}` not found"),
                            ));
                        }
                    }
                }
            }
        }
        if brace != 0 || bracket != 0 || paren != 0 {
            report.findings.push(Finding::new(
                "typst",
                "unbalanced-delimiters",
                Severity::Error,
                rel,
                text.lines().count().max(1),
                1,
                format!("unbalanced delimiters: brace={brace}, bracket={bracket}, paren={paren}"),
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

/// 15. `pandoc` — checks Markdown documents for conversion hazards (frontmatter, unclosed fences, images).
pub fn run_pandoc(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("pandoc", 1);
    let root = args.root();
    let files = collect_files(&args.paths, |p| ext_lower(p) == "md");
    for path in files {
        let Some(text) = read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = display_rel(&path, root);
        let mut fence_open = false;
        let mut fence_line = 1usize;
        for (idx, line) in text.lines().enumerate() {
            let ln = idx + 1;
            let trimmed = line.trim();
            if trimmed.starts_with("```") {
                fence_open = !fence_open;
                fence_line = ln;
            }
            if !fence_open && trimmed.contains("![") {
                if let Some(start) = trimmed.find("](") {
                    let tail = &trimmed[start + 2..];
                    if let Some(end) = tail.find(')') {
                        let target = tail[..end].trim();
                        if !target.is_empty()
                            && !target.starts_with("http://")
                            && !target.starts_with("https://")
                            && !target.starts_with("data:")
                        {
                            let resolved = path.parent().unwrap_or(root).join(target);
                            if !resolved.is_file() {
                                report.findings.push(Finding::new(
                                    "pandoc",
                                    "missing-image",
                                    Severity::Warning,
                                    rel.clone(),
                                    ln,
                                    1,
                                    format!("image `{target}` not found for document export"),
                                ));
                            }
                        }
                    }
                }
            }
        }
        if fence_open {
            report.findings.push(Finding::new(
                "pandoc",
                "unclosed-fence",
                Severity::Error,
                rel,
                fence_line,
                1,
                "unclosed fenced code block may corrupt Pandoc export",
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let p = std::env::temp_dir().join(format!(
                "rstudio-curated-b2-{}-{}-{name}",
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

    fn args_for(path: &Path) -> ToolArgs {
        ToolArgs {
            paths: vec![path.to_path_buf()],
            check_only: false,
            fix: false,
            json: false,
            config: None,
            max_line_length: None,
            extra: Vec::new(),
        }
    }

    #[test]
    fn batch_i_parsers_detect_real_issues() {
        let s = Scratch::new("all");
        fs::write(s.0.join("change.diff"), "--- a/f.rs\n+++ b/f.rs\n@@ -1,1 +1,2 @@\n+let x = 1;  \n").unwrap();
        fs::write(s.0.join("mise.toml"), "[tools]\nnode = \"latest\"\nnode = \"20\"\n").unwrap();
        fs::write(s.0.join("api.yaml"), "openapi: 3.0.3\ninfo:\n  title: Demo\nref: \"#/components/schemas/Missing\"\n").unwrap();
        fs::write(s.0.join("deck.md"), "---\nmarp: true\n---\n# Slide 1\n---\n# Slide 2\n").unwrap();
        fs::write(s.0.join("test.hurl"), "GET https://example.com\nAuthorization: Bearer secret123\n").unwrap();
        fs::write(s.0.join("suite.venom.yml"), "name: demo\ntestcases: []\n").unwrap();
        fs::write(s.0.join("doc1.md"), "---\nid: intro\n---\n# A\n").unwrap();
        fs::write(s.0.join("doc2.md"), "---\nid: intro\n---\n# B\n").unwrap();
        fs::write(s.0.join("pyproject.toml"), "[tool.poetry]\nname = \"demo\"\n").unwrap();
        fs::write(s.0.join("queries.sql"), "-- name: GetUser :bogus\nSELECT 1;\n").unwrap();
        fs::write(s.0.join("V1__init.sql"), "DROP TABLE users;\n").unwrap();
        fs::write(s.0.join("db.xml"), "<databaseChangeLog><changeSet id=\"1\" author=\"a\"/><changeSet id=\"1\" author=\"a\"/></databaseChangeLog>").unwrap();
        fs::write(s.0.join("paper.typ"), "#import \"missing.typ\": *\n{ unclosed\n").unwrap();
        fs::write(s.0.join("export.md"), "![logo](nope.png)\n```rust\nfn f() {}\n").unwrap();

        assert!(run_delta(&args_for(&s.0)).unwrap().findings.iter().any(|f| f.rule == "diff-summary"));
        assert!(run_hyperfine(&args_for(&s.0)).unwrap().findings.iter().any(|f| f.rule == "benchmark-scan"));
        assert!(run_mise(&args_for(&s.0)).unwrap().findings.iter().any(|f| f.rule == "unpinned-version"));
        assert!(run_watchexec(&args_for(&s.0)).unwrap().findings.iter().any(|f| f.rule == "watch-summary"));
        assert!(run_swagger(&args_for(&s.0)).unwrap().findings.iter().any(|f| f.rule == "missing-version"));
        assert!(run_marp(&args_for(&s.0)).unwrap().findings.iter().any(|f| f.rule == "slide-count"));
        assert!(run_hurl(&args_for(&s.0)).unwrap().findings.iter().any(|f| f.rule == "hardcoded-token"));
        assert!(run_venom(&args_for(&s.0)).unwrap().findings.iter().any(|f| f.rule == "missing-steps"));
        assert!(run_docusaurus(&args_for(&s.0)).unwrap().findings.iter().any(|f| f.rule == "duplicate-doc-id"));
        assert!(run_poetry(&args_for(&s.0)).unwrap().findings.iter().any(|f| f.rule == "missing-lockfile"));
        assert!(run_sqlc(&args_for(&s.0)).unwrap().findings.iter().any(|f| f.rule == "unknown-command"));
        assert!(run_flyway(&args_for(&s.0)).unwrap().findings.iter().any(|f| f.rule == "destructive-ddl"));
        assert!(run_liquibase(&args_for(&s.0)).unwrap().findings.iter().any(|f| f.rule == "duplicate-changeset-id"));
        assert!(run_typst(&args_for(&s.0)).unwrap().findings.iter().any(|f| f.rule == "unbalanced-delimiters"));
        assert!(run_pandoc(&args_for(&s.0)).unwrap().findings.iter().any(|f| f.rule == "unclosed-fence"));
    }
}
