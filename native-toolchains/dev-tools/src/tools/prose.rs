//! Native prose and spell checkers: `cspell`, `vale`, and `textlint`.

use std::path::Path;

use crate::util::{self, Finding, Severity, ToolArgs, ToolReport};

const WEASEL_WORDS: &[&str] = &[
    "obviously", "simply", "just", "very", "actually", "basically", "clearly", "easily",
    "literally", "virtually", "somewhat",
];

fn is_prose(p: &Path) -> bool {
    matches!(
        util::ext_lower(p).as_str(),
        "md" | "markdown" | "rst" | "txt" | "adoc"
    )
}

/// Native `cspell` (reuses `spell.rs` engine with camelCase splitting and `.cspell.json`).
pub fn run_cspell(args: &ToolArgs) -> Result<ToolReport, String> {
    let mut r = crate::tools::spell::run_typos(args)?;
    r.tool = "cspell".to_string();
    for f in &mut r.findings {
        f.tool = "cspell".to_string();
        f.rule = "UnknownWord".to_string();
    }
    r.exit_code = 1;
    Ok(r)
}

/// Native `vale` prose style linter.
pub fn run_vale(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("vale", 1);

    for path in util::collect_files(&args.paths, is_prose) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let mut fence = None;

        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            if util::update_fence(line, &mut fence) || fence.is_some() {
                continue;
            }
            let words: Vec<&str> = line
                .split(|c: char| !c.is_ascii_alphabetic())
                .filter(|w| !w.is_empty())
                .collect();
            for pair in words.windows(2) {
                if pair[0].eq_ignore_ascii_case(pair[1]) && pair[0].len() >= 2 {
                    report.findings.push(Finding::new(
                        "vale",
                        "Vale.Repetition",
                        Severity::Warning,
                        &rel,
                        line_no,
                        1,
                        format!("'{}' is repeated", pair[0]),
                    ));
                }
            }
            for word in &words {
                let low = word.to_ascii_lowercase();
                if WEASEL_WORDS.contains(&low.as_str()) {
                    report.findings.push(Finding::new(
                        "vale",
                        "Vale.Weasel",
                        Severity::Info,
                        &rel,
                        line_no,
                        1,
                        format!("Consider removing filler word '{word}'"),
                    ));
                }
            }
            if line.contains('!') && !line.contains("!=") && !line.contains("![") && !line.starts_with("<!") {
                report.findings.push(Finding::new(
                    "vale",
                    "Vale.Exclamation",
                    Severity::Info,
                    &rel,
                    line_no,
                    line.find('!').unwrap_or(0) + 1,
                    "Avoid exclamation marks in technical documentation",
                ));
            }
        }
    }
    report.sort_findings();
    Ok(report)
}

/// Native `textlint` technical prose linter.
pub fn run_textlint(args: &ToolArgs) -> Result<ToolReport, String> {
    let root = args.root();
    let mut report = ToolReport::new("textlint", 1);

    for path in util::collect_files(&args.paths, is_prose) {
        let Some(content) = util::read_text_file(&path)? else { continue };
        report.files_scanned += 1;
        let rel = util::display_rel(&path, root);
        let mut fence = None;

        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            if util::update_fence(line, &mut fence) || fence.is_some() {
                continue;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.contains("  ") && !trimmed.starts_with('|') && !trimmed.starts_with('#') {
                report.findings.push(Finding::new(
                    "textlint",
                    "no-extra-spaces",
                    Severity::Warning,
                    &rel,
                    line_no,
                    trimmed.find("  ").unwrap_or(0) + 1,
                    "Multiple consecutive spaces found in prose",
                ));
            }
            if trimmed.contains("TODO") || trimmed.contains("TBD") || trimmed.contains("FIXME") {
                report.findings.push(Finding::new(
                    "textlint",
                    "no-todo",
                    Severity::Warning,
                    &rel,
                    line_no,
                    1,
                    "Found unfinished marker (TODO/TBD/FIXME) in documentation",
                ));
            }
            let words: Vec<&str> = trimmed
                .split(|c: char| !c.is_ascii_alphabetic())
                .filter(|w| !w.is_empty())
                .collect();
            for pair in words.windows(2) {
                if pair[0].eq_ignore_ascii_case(pair[1]) && pair[0].len() >= 2 {
                    report.findings.push(Finding::new(
                        "textlint",
                        "no-doubled-word",
                        Severity::Warning,
                        &rel,
                        line_no,
                        1,
                        format!("Doubled word '{}'", pair[0]),
                    ));
                }
            }
        }
    }
    report.sort_findings();
    Ok(report)
}
