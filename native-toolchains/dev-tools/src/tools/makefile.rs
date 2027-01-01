//! Native `checkmake`: Makefile linter.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_makefile(path: &Path) -> bool {
    let name = util::name_lower(path);
    name == "makefile"
        || name == "gnumakefile"
        || name.ends_with(".mk")
        || name.ends_with(".mak")
}

fn lint_makefile(text: &str, file: &str, out: &mut Vec<Finding>) {
    let mut phony: HashSet<String> = HashSet::new();
    let mut targets: Vec<(String, usize, usize)> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut current_target_idx: Option<usize> = None;

    for (idx, raw) in text.split('\n').enumerate() {
        let line_no = idx + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim();

        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('#') {
            continue;
        }

        // Recipe line (indented).
        if line.starts_with('\t') {
            if let Some(ti) = current_target_idx {
                targets[ti].2 += 1;
            }
            continue;
        }
        if line.starts_with(' ') && current_target_idx.is_some() {
            out.push(Finding::new(
                "checkmake",
                "recipe-indent",
                Severity::Error,
                file,
                line_no,
                1,
                "recipe line indented with spaces instead of a tab",
            ));
            if let Some(ti) = current_target_idx {
                targets[ti].2 += 1;
            }
            continue;
        }

        // Variable assignment.
        if let Some(eq) = line.find('=') {
            let before = &line[..eq];
            if !before.contains(':') {
                current_target_idx = None;
                continue;
            }
        }

        // Target rule.
        if let Some((lhs, rhs)) = line.split_once(':') {
            if rhs.starts_with('=') {
                current_target_idx = None;
                continue;
            }
            let target_list = lhs.trim();
            if target_list == ".PHONY" {
                for name in rhs.split_whitespace() {
                    phony.insert(name.to_string());
                }
                current_target_idx = None;
                continue;
            }
            if target_list.starts_with('.') {
                current_target_idx = None;
                continue;
            }
            for name in target_list.split_whitespace() {
                if let Some(prev) = seen.insert(name.to_string(), line_no) {
                    if !name.contains('%') {
                        out.push(Finding::new(
                            "checkmake",
                            "duplicate-target",
                            Severity::Warning,
                            file,
                            line_no,
                            1,
                            format!("duplicate target \"{name}\" (previously defined on line {prev})"),
                        ));
                    }
                }
                targets.push((name.to_string(), line_no, 0));
                current_target_idx = Some(targets.len() - 1);
            }
        }
    }

    for (name, line_no, body_len) in &targets {
        if *body_len > 15 {
            out.push(Finding::new(
                "checkmake",
                "maxbodylength",
                Severity::Warning,
                file,
                *line_no,
                1,
                format!("target \"{name}\" body exceeds 15 lines ({body_len})"),
            ));
        }
        if matches!(name.as_str(), "all" | "clean" | "test" | "install" | "help")
            && !phony.contains(name)
        {
            out.push(Finding::new(
                "checkmake",
                "phonydeclared",
                Severity::Warning,
                file,
                *line_no,
                1,
                format!("target \"{name}\" should be declared .PHONY"),
            ));
        }
    }

    for required in ["all", "clean", "test"] {
        if !phony.contains(required) {
            out.push(Finding::new(
                "checkmake",
                "minphony",
                Severity::Info,
                file,
                1,
                1,
                format!("missing required .PHONY target \"{required}\""),
            ));
        }
    }
}

pub fn run(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("checkmake", 1);

    for path in util::collect_files(&args.paths, is_makefile) {
        let Some(content) = util::read_text_file(&path)? else {
            continue;
        };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_makefile(&content, &rel, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}
