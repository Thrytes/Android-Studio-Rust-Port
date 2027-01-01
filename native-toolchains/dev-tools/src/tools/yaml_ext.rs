//! Native YAML schema, Helm chart, and Kubernetes conformance validators:
//! `yamale`, `helm-lint`, and `kubeconform`.

use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_yaml(p: &Path) -> bool {
    matches!(util::ext_lower(p).as_str(), "yaml" | "yml")
}

/// Native `yamale` schema checker (validates `schema.yaml` + `data.yaml` or YAML syntax).
pub fn run_yamale(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("yamale", 1);
    let schema_path = root.join("schema.yaml");
    let data_path = root.join("data.yaml");

    if schema_path.is_file() && data_path.is_file() {
        let schema = util::read_text_file(&schema_path)?.unwrap_or_default();
        let data = util::read_text_file(&data_path)?.unwrap_or_default();
        report.files_scanned = 2;
        for line in schema.lines() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            if let Some((key, rule)) = t.split_once(':') {
                let k = key.trim();
                let optional = rule.contains("required=False");
                if !optional && !data.lines().any(|dl| dl.trim_start().starts_with(&format!("{k}:"))) {
                    report.findings.push(Finding::new(
                        "yamale",
                        "required-key",
                        Severity::Error,
                        "data.yaml",
                        1,
                        1,
                        format!("required key '{k}' from schema.yaml is missing"),
                    ));
                }
            }
        }
        report.sort_findings();
        return Ok(report);
    }

    let mut r = crate::tools::yaml::run_lint(args)?;
    r.tool = "yamale".to_string();
    for f in &mut r.findings {
        f.tool = "yamale".to_string();
    }
    Ok(r)
}

/// Native `helm-lint` chart validator.
pub fn run_helm_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("helm-lint", 1);
    let chart = root.join("Chart.yaml");
    if !chart.is_file() {
        report.findings.push(Finding::new(
            "helm-lint",
            "missing-chart",
            Severity::Error,
            "Chart.yaml",
            1,
            1,
            "Chart.yaml not found in chart directory",
        ));
        return Ok(report);
    }
    report.files_scanned += 1;
    let text = util::read_text_file(&chart)?.unwrap_or_default();
    for field in ["apiVersion:", "name:", "version:"] {
        if !text.lines().any(|l| l.trim_start().starts_with(field)) {
            report.findings.push(Finding::new(
                "helm-lint",
                "chart-field",
                Severity::Error,
                "Chart.yaml",
                1,
                1,
                format!("Chart.yaml is missing required field '{field}'"),
            ));
        }
    }
    let templates = root.join("templates");
    if templates.is_dir() {
        for path in util::collect_files(&[templates], is_yaml) {
            let Some(content) = util::read_text_file(&path)? else { continue };
            report.files_scanned += 1;
            let rel = util::display_rel(&path, root);
            for (idx, line) in content.lines().enumerate() {
                if line.matches("{{").count() != line.matches("}}").count() {
                    report.findings.push(Finding::new(
                        "helm-lint",
                        "template-syntax",
                        Severity::Error,
                        &rel,
                        idx + 1,
                        1,
                        "unbalanced Helm template delimiters {{ }}",
                    ));
                }
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `kubeconform` Kubernetes manifest conformance validator.
pub fn run_kubeconform(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("kubeconform", 1);
    for path in util::collect_files(&args.paths, is_yaml) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        let looks_k8s = content.contains("apiVersion:") || content.contains("kind:");
        if !looks_k8s {
            continue;
        }
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        for req in ["apiVersion:", "kind:", "metadata:", "name:"] {
            if !content.contains(req) {
                report.findings.push(Finding::new(
                    "kubeconform",
                    "missing-required-field",
                    Severity::Error,
                    &rel,
                    1,
                    1,
                    format!("missing required Kubernetes field '{req}'"),
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}
