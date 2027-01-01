//! Native infrastructure, API spec, Terraform, and template linters/formatters:
//! `kube-linter`, `ansible-lint`, `spectral`, `terraform-fmt`, `tflint`, and `djlint`.

use std::fs;
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_yaml(p: &Path) -> bool {
    matches!(util::ext_lower(p).as_str(), "yaml" | "yml")
}
fn is_yaml_or_json(p: &Path) -> bool {
    matches!(util::ext_lower(p).as_str(), "yaml" | "yml" | "json")
}
fn is_tf(p: &Path) -> bool {
    matches!(util::ext_lower(p).as_str(), "tf" | "tfvars" | "hcl")
}
fn is_template(p: &Path) -> bool {
    matches!(util::ext_lower(p).as_str(), "html" | "htm" | "jinja" | "j2" | "djhtml")
}

/// Native `kube-linter` for Kubernetes YAML manifests.
pub fn run_kube_linter(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("kube-linter", 1);

    for path in util::collect_files(&args.paths, is_yaml) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        let is_k8s = content.contains("apiVersion:") && content.contains("kind:");
        if !is_k8s {
            continue;
        }
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let is_workload = content.contains("kind: Deployment")
            || content.contains("kind: StatefulSet")
            || content.contains("kind: DaemonSet")
            || content.contains("kind: Pod");

        if is_workload {
            if !content.contains("readOnlyRootFilesystem: true") {
                report.findings.push(Finding::new(
                    "kube-linter",
                    "no-read-only-root-fs",
                    Severity::Warning,
                    &rel,
                    1,
                    1,
                    "container should set securityContext.readOnlyRootFilesystem: true",
                ));
            }
            if !content.contains("runAsNonRoot: true") {
                report.findings.push(Finding::new(
                    "kube-linter",
                    "run-as-non-root",
                    Severity::Warning,
                    &rel,
                    1,
                    1,
                    "container should set securityContext.runAsNonRoot: true",
                ));
            }
            if !content.contains("limits:") {
                report.findings.push(Finding::new(
                    "kube-linter",
                    "unset-cpu-requirements",
                    Severity::Warning,
                    &rel,
                    1,
                    1,
                    "container is missing resource limits/requests",
                ));
            }
            if !content.contains("readinessProbe:") {
                report.findings.push(Finding::new(
                    "kube-linter",
                    "no-readiness-probe",
                    Severity::Info,
                    &rel,
                    1,
                    1,
                    "container is missing a readinessProbe",
                ));
            }
        }
        for (idx, line) in content.lines().enumerate() {
            let t = line.trim();
            if t.starts_with("image:") && t.ends_with(":latest") {
                report.findings.push(Finding::new(
                    "kube-linter",
                    "latest-tag",
                    Severity::Error,
                    &rel,
                    idx + 1,
                    1,
                    format!("avoid mutable :latest image tag ({t})"),
                ));
            }
            if t == "privileged: true" {
                report.findings.push(Finding::new(
                    "kube-linter",
                    "privileged-container",
                    Severity::Error,
                    &rel,
                    idx + 1,
                    1,
                    "privileged containers should be avoided",
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `ansible-lint`.
pub fn run_ansible_lint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("ansible-lint", 2);

    for path in util::collect_files(&args.paths, is_yaml) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        let looks_ansible = content.contains("tasks:")
            || content.contains("hosts:")
            || content.contains("ansible.builtin.");
        if !looks_ansible {
            continue;
        }
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let has_changed_when = content.contains("changed_when:");

        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let t = line.trim();
            let item = t.strip_prefix("- ").unwrap_or(t).trim_start();
            if (item.starts_with("shell:") || item.starts_with("ansible.builtin.shell:")) && !has_changed_when {
                report.findings.push(Finding::new(
                    "ansible-lint",
                    "no-changed-when",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Commands should not change things if nothing needs doing (add changed_when)",
                ));
            }
            if item == "become: yes" || item == "become: no" {
                report.findings.push(Finding::new(
                    "ansible-lint",
                    "yaml[truthy]",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Use true/false instead of yes/no for boolean values",
                ));
            }
            if item.starts_with("sudo:") {
                report.findings.push(Finding::new(
                    "ansible-lint",
                    "deprecated-sudo",
                    Severity::Error,
                    &rel,
                    line_no,
                    1,
                    "Deprecated 'sudo:' directive; use 'become: true'",
                ));
            }
            if item == "state: latest" {
                report.findings.push(Finding::new(
                    "ansible-lint",
                    "package-latest",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Package installs should not use state: latest",
                ));
            }
            if let Some((_, val)) = t.split_once(':') {
                let v = val.trim();
                if v.starts_with("{{") && !v.starts_with("\"") && !v.starts_with('\'') {
                    report.findings.push(Finding::new(
                        "ansible-lint",
                        "var-spacing",
                        Severity::Warning,
                        &rel,
                        line_no,
                        1,
                        "Quote YAML values that start with Jinja2 '{{ ... }}'",
                    ));
                }
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `spectral` OpenAPI/AsyncAPI linter.
pub fn run_spectral(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("spectral", 1);

    for path in util::collect_files(&args.paths, is_yaml_or_json) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        let is_openapi = content.contains("openapi:")
            || content.contains("\"openapi\"")
            || content.contains("swagger:")
            || content.contains("\"swagger\"");
        if !is_openapi {
            continue;
        }
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        for (rule, key, msg) in [
            ("info-contact", "contact", "Info object should have 'contact' object"),
            ("info-description", "description", "Info object should have 'description'"),
            ("oas3-api-servers", "servers", "OpenAPI 'servers' should be present and non-empty"),
            ("operation-operationId", "operationId", "Operations must define 'operationId'"),
            ("operation-description", "summary", "Operations should define a 'summary' or 'description'"),
            ("oas3-schema", "responses", "OpenAPI paths should declare 'responses'"),
        ] {
            if !content.contains(key) {
                report.findings.push(Finding::new(
                    "spectral",
                    rule,
                    Severity::Warning,
                    &rel,
                    1,
                    1,
                    msg,
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `terraform-fmt` (HCL block indentation, trailing ws, EOF newline).
pub fn run_terraform_fmt(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let check = args.check_only || !args.fix;
    let mut report = ToolReport::new("terraform-fmt", 3);

    for path in util::collect_files(&args.paths, is_tf) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let formatted = crate::tools::brace::format_braces(&content, 2);
        if formatted != content {
            let rel = util::display_rel(&path, root);
            if check {
                report.findings.push(Finding::new(
                    "terraform-fmt",
                    "formatting",
                    Severity::Error,
                    &rel,
                    1,
                    1,
                    "file would be reformatted by terraform fmt",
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

/// Native `tflint` Terraform/HCL static checker.
pub fn run_tflint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("tflint", 2);

    for path in util::collect_files(&args.paths, is_tf) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let lines: Vec<&str> = content.lines().collect();
        let mut depth = 0i32;

        for (idx, line) in lines.iter().enumerate() {
            let line_no = idx + 1;
            let trimmed = line.split('#').next().unwrap_or(line).trim();
            if trimmed.starts_with("variable ") || trimmed.starts_with("output ") {
                let block_end = lines[idx..].iter().position(|l| l.trim() == "}").unwrap_or(lines.len() - idx);
                let block = lines[idx..idx + block_end].join("\n");
                if !block.contains("description") {
                    report.findings.push(Finding::new(
                        "tflint",
                        "terraform_documented_variables",
                        Severity::Warning,
                        &rel,
                        line_no,
                        1,
                        "variable/output block is missing a description",
                    ));
                }
            }
            if trimmed.starts_with("module ") {
                let block_end = lines[idx..].iter().position(|l| l.trim() == "}").unwrap_or(lines.len() - idx);
                let block = lines[idx..idx + block_end].join("\n");
                if block.contains("source") && !block.contains("version") && !block.contains("./") {
                    report.findings.push(Finding::new(
                        "tflint",
                        "terraform_module_pinned_source",
                        Severity::Warning,
                        &rel,
                        line_no,
                        1,
                        "registry module is missing a pinned 'version' constraint",
                    ));
                }
            }
            if trimmed.contains("\"${var.") && trimmed.ends_with("}\"") {
                report.findings.push(Finding::new(
                    "tflint",
                    "terraform_deprecated_interpolation",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Interpolation-only expressions are deprecated; use var.name directly",
                ));
            }
            for ch in trimmed.bytes() {
                if ch == b'{' {
                    depth += 1;
                } else if ch == b'}' {
                    depth -= 1;
                }
            }
        }
        if depth != 0 {
            report.findings.push(Finding::new(
                "tflint",
                "syntax",
                Severity::Error,
                &rel,
                lines.len().max(1),
                1,
                format!("unbalanced braces in Terraform file (delta {depth})"),
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `djlint` HTML/Jinja/Django template linter.
pub fn run_djlint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("djlint", 1);

    for path in util::collect_files(&args.paths, is_template) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let mut stack: Vec<(&'static str, usize)> = Vec::new();

        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            if line.ends_with(' ') || line.ends_with('\t') {
                report.findings.push(Finding::new(
                    "djlint",
                    "T003",
                    Severity::Warning,
                    &rel,
                    line_no,
                    line.trim_end().chars().count() + 1,
                    "trailing whitespace in template",
                ));
            }
            if line.contains("<img") && !line.contains("alt=") {
                report.findings.push(Finding::new(
                    "djlint",
                    "H006",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "img tag should have alt attribute",
                ));
            }
            if line.contains("style=\"") || line.contains("style='") {
                report.findings.push(Finding::new(
                    "djlint",
                    "H021",
                    Severity::Info,
                    &rel,
                    line_no,
                    1,
                    "Inline styles should be avoided",
                ));
            }
            if line.matches("{{").count() != line.matches("}}").count() {
                report.findings.push(Finding::new(
                    "djlint",
                    "T027",
                    Severity::Error,
                    &rel,
                    line_no,
                    1,
                    "unbalanced template expression delimiters {{ }}",
                ));
            }
            for tag in ["if", "for", "block"] {
                let open_pat = format!("{{% {tag}");
                let close_pat = format!("{{% end{tag}");
                if line.contains(&open_pat) {
                    stack.push((tag, line_no));
                }
                if line.contains(&close_pat) {
                    match stack.pop() {
                        Some((open, _)) if open == tag => {}
                        Some((open, open_line)) => {
                            report.findings.push(Finding::new(
                                "djlint",
                                "T001",
                                Severity::Error,
                                &rel,
                                line_no,
                                1,
                                format!("end{tag} does not match {open} opened on line {open_line}"),
                            ));
                        }
                        None => {
                            report.findings.push(Finding::new(
                                "djlint",
                                "T001",
                                Severity::Error,
                                &rel,
                                line_no,
                                1,
                                format!("unexpected end{tag} tag"),
                            ));
                        }
                    }
                }
            }
        }
        for (tag, line_no) in stack {
            report.findings.push(Finding::new(
                "djlint",
                "T001",
                Severity::Error,
                &rel,
                line_no,
                1,
                format!("unclosed {{% {tag} %}} tag"),
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}
