//! Batch Q: 15 pure-Rust Git & Collaboration static tools.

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

pub fn run_gitattributes_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("gitattributes-lint", args, |p| name_lower(p) == ".gitattributes", |rel, text, report| {
        if !text.contains("text") && !text.contains("eol=") {
            report.findings.push(Finding::new("gitattributes-lint", "GA001", Severity::Info, rel, 1, 1, ".gitattributes does not configure text/eol normalization"));
        }
    })
}

pub fn run_codeowners_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("codeowners-lint", args, |p| name_lower(p) == "codeowners", |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') { continue; }
            let parts: Vec<&str> = t.split_whitespace().collect();
            if parts.len() < 2 {
                report.findings.push(Finding::new("codeowners-lint", "CO001", Severity::Error, rel, i + 1, 1, "CODEOWNERS rule missing owner handle"));
            } else if !parts[1..].iter().all(|o| o.starts_with('@') || o.contains('@')) {
                report.findings.push(Finding::new("codeowners-lint", "CO002", Severity::Warning, rel, i + 1, 1, "CODEOWNERS owner should be @user, @org/team, or email"));
            }
        }
    })
}

pub fn run_branch_policy_check(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("branch-policy-check", args, |p| name_lower(p) == ".git/head" || name_lower(p) == "head", |rel, text, report| {
        if let Some(b) = text.trim().strip_prefix("ref: refs/heads/") {
            if b.contains(' ') || b.contains("..") {
                report.findings.push(Finding::new("branch-policy-check", "BR001", Severity::Warning, rel, 1, 1, format!("non-standard branch name '{b}'")));
            }
        }
    })
}

pub fn run_changelog_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("changelog-lint", args, |p| name_lower(p).starts_with("changelog"), |rel, text, report| {
        if !text.contains("## ") {
            report.findings.push(Finding::new("changelog-lint", "CH001", Severity::Warning, rel, 1, 1, "CHANGELOG missing version headings (## [x.y.z])"));
        }
        if !text.contains("Added") && !text.contains("Changed") && !text.contains("Fixed") {
            report.findings.push(Finding::new("changelog-lint", "CH002", Severity::Info, rel, 1, 1, "consider Keep a Changelog sections (Added/Changed/Fixed)"));
        }
    })
}

pub fn run_semantic_release_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("semantic-release-lint", args, |p| name_lower(p).starts_with(".releaserc"), |rel, text, report| {
        if !text.contains("branches") {
            report.findings.push(Finding::new("semantic-release-lint", "SR001", Severity::Info, rel, 1, 1, "semantic-release config missing explicit 'branches'"));
        }
    })
}

pub fn run_renovate_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("renovate-lint", args, |p| name_lower(p) == "renovate.json", |rel, text, report| {
        if let Err(e) = serde_json::from_str::<serde_json::Value>(text) {
            report.findings.push(Finding::new("renovate-lint", "RN001", Severity::Error, rel, e.line(), e.column(), format!("invalid renovate.json: {e}")));
        }
    })
}

pub fn run_dependabot_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("dependabot-lint", args, |p| name_lower(p) == "dependabot.yml" || name_lower(p) == "dependabot.yaml", |rel, text, report| {
        if !text.contains("version:") {
            report.findings.push(Finding::new("dependabot-lint", "DB001", Severity::Error, rel, 1, 1, "dependabot.yml missing version field"));
        }
        if !text.contains("updates:") {
            report.findings.push(Finding::new("dependabot-lint", "DB002", Severity::Error, rel, 1, 1, "dependabot.yml missing updates block"));
        }
    })
}

pub fn run_issue_template_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("issue-template-lint", args, |p| p.to_string_lossy().replace('\\', "/").contains("ISSUE_TEMPLATE/"), |rel, text, report| {
        if !text.starts_with("---") && !text.contains("name:") {
            report.findings.push(Finding::new("issue-template-lint", "IT001", Severity::Warning, rel, 1, 1, "issue template missing frontmatter/name"));
        }
    })
}

pub fn run_pr_template_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("pr-template-lint", args, |p| name_lower(p).contains("pull_request_template"), |rel, text, report| {
        if text.trim().is_empty() {
            report.findings.push(Finding::new("pr-template-lint", "PR001", Severity::Warning, rel, 1, 1, "PR template is empty"));
        }
    })
}

pub fn run_large_file_guard(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut report = ToolReport::new("large-file-guard", 0);
    let root = args.root();
    let files = collect_files(&args.paths, |_| true);
    for path in files {
        if let Ok(meta) = std::fs::metadata(&path) {
            report.files_scanned += 1;
            if meta.len() > 10 * 1024 * 1024 {
                report.findings.push(Finding::new("large-file-guard", "LF001", Severity::Warning, display_rel(&path, root), 1, 1, format!("file is {} MiB (>10 MiB); consider Git LFS", meta.len() / (1024 * 1024))));
            }
        }
    }
    Ok(report)
}

pub fn run_conflict_marker_scan(args: &ToolArgs) -> Result<ToolReport, String> {
    const EXTS: &[&str] = &[
        "rs", "py", "js", "jsx", "mjs", "cjs", "ts", "tsx", "kt", "kts", "java", "dart",
        "go", "c", "cc", "cpp", "h", "hpp", "cs", "rb", "php", "sh", "bash", "zsh", "ps1",
        "sql", "gradle", "html", "htm", "css", "scss", "sass", "less", "vue", "svelte",
        "astro", "md", "rst", "adoc", "txt", "json", "toml", "yaml", "yml", "xml",
        "ini", "cfg", "conf", "env", "properties", "proto", "graphql", "tf", "hcl",
    ];
    scan("conflict-marker-scan", args, |p| EXTS.contains(&ext_lower(p).as_str()), |rel, text, report| {
        let mut in_conflict = false;
        let is_md = matches!(ext_lower(std::path::Path::new(rel)).as_str(), "md" | "rst" | "adoc");
        for (i, line) in text.lines().enumerate() {
            if line.starts_with("<<<<<<< ") {
                in_conflict = true;
                report.findings.push(Finding::new("conflict-marker-scan", "CM001", Severity::Error, rel, i + 1, 1, "unresolved Git merge conflict marker (start)"));
            } else if line.starts_with("||||||| ") && in_conflict {
                report.findings.push(Finding::new("conflict-marker-scan", "CM001", Severity::Error, rel, i + 1, 1, "unresolved Git merge conflict marker (diff3 base)"));
            } else if line == "=======" && (!is_md || in_conflict) {
                report.findings.push(Finding::new("conflict-marker-scan", "CM001", Severity::Error, rel, i + 1, 1, "unresolved Git merge conflict marker (separator)"));
            } else if line.starts_with(">>>>>>> ") {
                in_conflict = false;
                report.findings.push(Finding::new("conflict-marker-scan", "CM001", Severity::Error, rel, i + 1, 1, "unresolved Git merge conflict marker (end)"));
            }
        }
    })
}

pub fn run_mailmap_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("mailmap-lint", args, |p| name_lower(p) == ".mailmap", |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            if !t.is_empty() && !t.starts_with('#') && !t.contains('<') {
                report.findings.push(Finding::new("mailmap-lint", "MM001", Severity::Warning, rel, i + 1, 1, ".mailmap entry missing <email>"));
            }
        }
    })
}

pub fn run_gitmodules_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("gitmodules-lint", args, |p| name_lower(p) == ".gitmodules", |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.trim().starts_with("url = http://") {
                report.findings.push(Finding::new("gitmodules-lint", "GM001", Severity::Warning, rel, i + 1, 1, "submodule URL uses insecure http://"));
            }
        }
    })
}

pub fn run_contributing_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("contributing-lint", args, |p| name_lower(p).starts_with("contributing"), |rel, text, report| {
        if !text.to_ascii_lowercase().contains("test") {
            report.findings.push(Finding::new("contributing-lint", "CT001", Severity::Info, rel, 1, 1, "CONTRIBUTING guide does not explain how to run tests"));
        }
    })
}

pub fn run_code_of_conduct_check(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("code-of-conduct-check", args, |p| name_lower(p).starts_with("code_of_conduct"), |rel, text, report| {
        if text.trim().len() < 100 {
            report.findings.push(Finding::new("code-of-conduct-check", "COC001", Severity::Info, rel, 1, 1, "CODE_OF_CONDUCT file looks unusually short"));
        }
    })
}
