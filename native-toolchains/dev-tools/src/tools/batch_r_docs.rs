//! Batch R: 10 pure-Rust Documentation & Visualization static tools.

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

pub fn run_mermaid_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("mermaid-lint", args, |p| matches!(ext_lower(p).as_str(), "mmd" | "mermaid"), |rel, text, report| {
        let first = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("%%")).unwrap_or("");
        let ok = ["flowchart", "graph", "sequenceDiagram", "stateDiagram", "classDiagram", "erDiagram", "gantt", "pie", "mindmap", "xychart-beta"]
            .iter()
            .any(|k| first.starts_with(k));
        if !ok {
            report.findings.push(Finding::new("mermaid-lint", "MM001", Severity::Error, rel, 1, 1, format!("unrecognized Mermaid diagram header '{first}'")));
        }
    })
}

pub fn run_plantuml_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("plantuml-lint", args, |p| matches!(ext_lower(p).as_str(), "puml" | "plantuml"), |rel, text, report| {
        if !text.contains("@startuml") {
            report.findings.push(Finding::new("plantuml-lint", "PU001", Severity::Error, rel, 1, 1, "PlantUML file missing @startuml"));
        }
        if !text.contains("@enduml") {
            report.findings.push(Finding::new("plantuml-lint", "PU002", Severity::Error, rel, 1, 1, "PlantUML file missing @enduml"));
        }
    })
}

pub fn run_graphviz_dot_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("graphviz-dot-lint", args, |p| matches!(ext_lower(p).as_str(), "dot" | "gv"), |rel, text, report| {
        let opens = text.matches('{').count();
        let closes = text.matches('}').count();
        if opens != closes {
            report.findings.push(Finding::new("graphviz-dot-lint", "GV001", Severity::Error, rel, 1, 1, format!("unbalanced braces in DOT file ({opens} open vs {closes} close)")));
        }
    })
}

pub fn run_adr_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("adr-lint", args, |p| ext_lower(p) == "md" && p.to_string_lossy().to_ascii_lowercase().contains("adr"), |rel, text, report| {
        for sec in ["Status", "Context", "Decision"] {
            if !text.contains(sec) {
                report.findings.push(Finding::new("adr-lint", "ADR001", Severity::Warning, rel, 1, 1, format!("ADR document missing '{sec}' section")));
            }
        }
    })
}

pub fn run_openapi_summary(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("openapi-summary", args, |p| name_lower(p).contains("openapi") && matches!(ext_lower(p).as_str(), "yaml" | "yml" | "json"), |rel, text, report| {
        if ext_lower(std::path::Path::new(rel)) == "json" {
            match serde_json::from_str::<serde_json::Value>(text) {
                Ok(v) => {
                    if v.get("paths").is_none() {
                        report.findings.push(Finding::new("openapi-summary", "OA001", Severity::Error, rel, 1, 1, "OpenAPI document missing 'paths'"));
                    }
                    if v.get("info").is_none() {
                        report.findings.push(Finding::new("openapi-summary", "OA002", Severity::Error, rel, 1, 1, "OpenAPI document missing 'info'"));
                    }
                    if v.get("openapi").is_none() && v.get("swagger").is_none() {
                        report.findings.push(Finding::new("openapi-summary", "OA003", Severity::Warning, rel, 1, 1, "OpenAPI JSON missing 'openapi' or 'swagger' version field"));
                    }
                }
                Err(e) => {
                    report.findings.push(Finding::new("openapi-summary", "OA004", Severity::Error, rel, e.line(), e.column(), format!("invalid OpenAPI JSON: {e}")));
                }
            }
        } else {
            if !text.contains("paths:") {
                report.findings.push(Finding::new("openapi-summary", "OA001", Severity::Error, rel, 1, 1, "OpenAPI document missing 'paths'"));
            }
            if !text.contains("info:") {
                report.findings.push(Finding::new("openapi-summary", "OA002", Severity::Error, rel, 1, 1, "OpenAPI document missing 'info'"));
            }
        }
    })
}

pub fn run_md_badge_check(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("md-badge-check", args, |p| ext_lower(p) == "md", |rel, text, report| {
        for (i, line) in text.lines().enumerate() {
            if line.contains("img.shields.io") && line.contains("http://") {
                report.findings.push(Finding::new("md-badge-check", "MB001", Severity::Warning, rel, i + 1, 1, "use https:// for shields.io badges"));
            }
        }
    })
}

pub fn run_heading_hierarchy(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("heading-hierarchy", args, |p| ext_lower(p) == "md", |rel, text, report| {
        let mut prev_level = 0usize;
        let mut in_fence = false;
        for (i, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("```") { in_fence = !in_fence; continue; }
            if in_fence { continue; }
            if line.starts_with('#') {
                let level = line.bytes().take_while(|&b| b == b'#').count();
                if prev_level > 0 && level > prev_level + 1 {
                    report.findings.push(Finding::new("heading-hierarchy", "HH001", Severity::Info, rel, i + 1, 1, format!("heading jumps from H{prev_level} to H{level}")));
                }
                prev_level = level;
            }
        }
    })
}

fn slugify_heading(title: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in title.trim().chars() {
        if ch.is_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if ch == ' ' || ch == '-' || ch == '_' {
            if !slug.is_empty() && !prev_dash {
                slug.push('-');
                prev_dash = true;
            }
        }
    }
    slug.trim_end_matches('-').to_string()
}

pub fn run_md_anchor_check(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("md-anchor-check", args, |p| ext_lower(p) == "md", |rel, text, report| {
        let mut anchors = std::collections::HashSet::new();
        let mut in_fence = false;
        for line in text.lines() {
            if line.trim_start().starts_with("```") { in_fence = !in_fence; continue; }
            if in_fence { continue; }
            if line.starts_with('#') {
                let heading = line.trim_start_matches('#').trim();
                let slug = slugify_heading(heading);
                if !slug.is_empty() {
                    anchors.insert(slug);
                }
            }
        }
        in_fence = false;
        for (i, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("```") { in_fence = !in_fence; continue; }
            if in_fence { continue; }
            let mut rest = line;
            while let Some(pos) = rest.find("](#") {
                let after = &rest[pos + 3..];
                let Some(end) = after.find(')') else { break };
                let target = after[..end].trim();
                if target.is_empty() {
                    report.findings.push(Finding::new("md-anchor-check", "MA001", Severity::Warning, rel, i + 1, 1, "empty Markdown anchor link '](#)'"));
                } else if !anchors.contains(&target.to_ascii_lowercase()) && !anchors.contains(&slugify_heading(target)) {
                    report.findings.push(Finding::new("md-anchor-check", "MA002", Severity::Warning, rel, i + 1, 1, format!("broken Markdown anchor '#{target}' (no matching heading)")));
                }
                rest = &after[end + 1..];
            }
        }
    })
}

pub fn run_readme_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("readme-lint", args, |p| name_lower(p) == "readme.md", |rel, text, report| {
        let lower = text.to_ascii_lowercase();
        if !text.starts_with('#') {
            report.findings.push(Finding::new("readme-lint", "RM001", Severity::Info, rel, 1, 1, "README should begin with a top-level # heading"));
        }
        if !lower.contains("install") && !lower.contains("usage") && !lower.contains("getting started") {
            report.findings.push(Finding::new("readme-lint", "RM002", Severity::Info, rel, 1, 1, "README missing Usage / Getting Started / Install section"));
        }
    })
}

pub fn run_glossary_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    scan("glossary-lint", args, |p| name_lower(p).contains("glossary") && ext_lower(p) == "md", |rel, text, report| {
        if !text.contains("## ") && !text.contains("- **") {
            report.findings.push(Finding::new("glossary-lint", "GL001", Severity::Info, rel, 1, 1, "glossary lacks structured term entries"));
        }
    })
}
