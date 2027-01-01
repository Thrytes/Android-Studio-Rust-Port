//! Native frontend component checkers: `svelte-check` and `vue-tsc`.

use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn check_section_balance(tool: &str, text: &str, file: &str, tag: &str, out: &mut Vec<Finding>) {
    let opens = text.matches(&format!("<{tag}")).count();
    let closes = text.matches(&format!("</{tag}>")).count();
    if opens != closes {
        out.push(Finding::new(
            tool,
            "unbalanced-section",
            Severity::Error,
            file,
            1,
            1,
            format!("unbalanced <{tag}> tags ({opens} open, {closes} close)"),
        ));
    }
}

/// Native `svelte-check`.
pub fn run_svelte_check(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("svelte-check", 1);

    for path in util::collect_files(&args.paths, |p: &Path| util::ext_lower(p) == "svelte") {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        check_section_balance("svelte-check", &content, &rel, "script", &mut report.findings);
        check_section_balance("svelte-check", &content, &rel, "style", &mut report.findings);

        let mut blocks: Vec<(&'static str, usize)> = Vec::new();
        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            if line.contains("<img") && !line.contains("alt=") {
                report.findings.push(Finding::new(
                    "svelte-check",
                    "a11y-missing-attribute",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "A11y: <img> element should have an alt attribute",
                ));
            }
            if line.contains(": any") {
                report.findings.push(Finding::new(
                    "svelte-check",
                    "ts-any",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Avoid explicit 'any' in Svelte script",
                ));
            }
            for tag in ["if", "each", "await"] {
                if line.contains(&format!("{{#{tag}")) {
                    blocks.push((tag, line_no));
                }
                if line.contains(&format!("{{/{tag}}}")) {
                    if let Some((open, _)) = blocks.pop() {
                        if open != tag {
                            report.findings.push(Finding::new(
                                "svelte-check",
                                "parse-error",
                                Severity::Error,
                                &rel,
                                line_no,
                                1,
                                format!("{{/{tag}}} does not match {{#{open}}}"),
                            ));
                        }
                    } else {
                        report.findings.push(Finding::new(
                            "svelte-check",
                            "parse-error",
                            Severity::Error,
                            &rel,
                            line_no,
                            1,
                            format!("unexpected {{/{tag}}}"),
                        ));
                    }
                }
            }
        }
        for (tag, line_no) in blocks {
            report.findings.push(Finding::new(
                "svelte-check",
                "parse-error",
                Severity::Error,
                &rel,
                line_no,
                1,
                format!("unclosed {{#{tag}}} block"),
            ));
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `vue-tsc`.
pub fn run_vue_tsc(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("vue-tsc", 2);

    for path in util::collect_files(&args.paths, |p: &Path| util::ext_lower(p) == "vue") {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        check_section_balance("vue-tsc", &content, &rel, "template", &mut report.findings);
        check_section_balance("vue-tsc", &content, &rel, "script", &mut report.findings);
        check_section_balance("vue-tsc", &content, &rel, "style", &mut report.findings);

        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            if line.contains("v-for=") && !line.contains(":key=") && !line.contains("v-bind:key=") {
                report.findings.push(Finding::new(
                    "vue-tsc",
                    "require-v-for-key",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Elements in iteration expect to have 'v-bind:key' directives",
                ));
            }
            if line.contains("v-html=") {
                report.findings.push(Finding::new(
                    "vue-tsc",
                    "no-v-html",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "'v-html' directive can lead to XSS attack",
                ));
            }
            if line.contains(": any") {
                report.findings.push(Finding::new(
                    "vue-tsc",
                    "no-explicit-any",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Avoid explicit 'any' in Vue script",
                ));
            }
            if line.contains("<img") && !line.contains("alt=") {
                report.findings.push(Finding::new(
                    "vue-tsc",
                    "a11y-img-alt",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "<img> element should include an alt attribute",
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}
