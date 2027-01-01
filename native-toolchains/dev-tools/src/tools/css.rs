//! Native `stylelint`: CSS/SCSS/LESS linter.

use std::collections::HashSet;
use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

fn is_css(path: &Path) -> bool {
    matches!(util::ext_lower(path).as_str(), "css" | "scss" | "less")
}

fn lint_css(text: &str, file: &str, out: &mut Vec<Finding>) {
    if text.trim().is_empty() {
        out.push(Finding::new(
            "stylelint",
            "no-empty-source",
            Severity::Error,
            file,
            1,
            1,
            "Unexpected empty source",
        ));
        return;
    }

    let mut props: HashSet<String> = HashSet::new();
    let mut brace_depth = 0i32;
    let mut block_has_decl = false;
    let mut block_open_line = 0usize;

    for (idx, raw) in text.split('\n').enumerate() {
        let line_no = idx + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim();

        if line.ends_with(' ') || line.ends_with('\t') {
            out.push(Finding::new(
                "stylelint",
                "no-eol-whitespace",
                Severity::Warning,
                file,
                line_no,
                line.trim_end().chars().count() + 1,
                "Unexpected trailing whitespace",
            ));
        }

        if trimmed.contains("{}") || (trimmed.contains('{') && trimmed.contains('}') && trimmed.split_once('{').and_then(|(_, r)| r.split_once('}')).is_some_and(|(b, _)| b.trim().is_empty())) {
            out.push(Finding::new(
                "stylelint",
                "block-no-empty",
                Severity::Error,
                file,
                line_no,
                1,
                "Unexpected empty block",
            ));
        } else if trimmed.ends_with('{') {
            brace_depth += 1;
            block_has_decl = false;
            block_open_line = line_no;
            props.clear();
        } else if trimmed == "}" {
            if brace_depth > 0 && !block_has_decl {
                out.push(Finding::new(
                    "stylelint",
                    "block-no-empty",
                    Severity::Error,
                    file,
                    block_open_line.max(1),
                    1,
                    "Unexpected empty block",
                ));
            }
            brace_depth = (brace_depth - 1).max(0);
            props.clear();
        } else if brace_depth > 0 && !trimmed.is_empty() && !trimmed.starts_with("/*") {
            if let Some((prop, val)) = trimmed.split_once(':') {
                block_has_decl = true;
                let key = prop.trim().to_ascii_lowercase();
                if !key.is_empty() && !key.starts_with('&') && !props.insert(key.clone()) {
                    out.push(Finding::new(
                        "stylelint",
                        "declaration-block-no-duplicate-properties",
                        Severity::Error,
                        file,
                        line_no,
                        1,
                        format!("Unexpected duplicate property \"{key}\""),
                    ));
                }
                if val.contains("!important") {
                    out.push(Finding::new(
                        "stylelint",
                        "declaration-no-important",
                        Severity::Warning,
                        file,
                        line_no,
                        1,
                        "Avoid !important",
                    ));
                }
                // Check hex color validity (#RGB, #RGBA, #RRGGBB, #RRGGBBAA).
                if let Some(hash) = val.find('#') {
                    let tail: String = val[hash + 1..]
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric())
                        .collect();
                    if !tail.is_empty() {
                        let valid_len = matches!(tail.len(), 3 | 4 | 6 | 8);
                        let valid_hex = tail.chars().all(|c| c.is_ascii_hexdigit());
                        if !valid_len || !valid_hex {
                            out.push(Finding::new(
                                "stylelint",
                                "color-no-invalid-hex",
                                Severity::Error,
                                file,
                                line_no,
                                1,
                                format!("Unexpected invalid hex color \"#{tail}\""),
                            ));
                        }
                    }
                }
            }
        }
    }

    if !text.ends_with('\n') {
        out.push(Finding::new(
            "stylelint",
            "no-missing-end-of-source-newline",
            Severity::Warning,
            file,
            text.lines().count().max(1),
            1,
            "Unexpected missing end-of-source newline",
        ));
    }
}

pub fn run(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("stylelint", 1);
    for path in util::collect_files(&args.paths, is_css) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        lint_css(&content, &rel, &mut report.findings);
    }
    report.sort_findings();
    Ok(report)
}
