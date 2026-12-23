//! Jump between problems by severity from the editor.
//!
//! The editor keeps a flat list of [`Problem`]s sorted by file and line. The
//! navigation helpers walk that list forwards or backwards, optionally
//! skipping severities the user asked to ignore, and wrap around at the ends
//! so repeated "next problem" presses cycle forever.

/// One diagnostic reported for a source location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub path: String,
    pub line: usize,
    pub severity: String,
    pub message: String,
}

/// Severity markers as tools print them, paired with the stored spelling.
const MARKERS: [(&str, &str); 3] = [
    (": error:", "error"),
    (": warning:", "warning"),
    (": info:", "info"),
];

/// Parse `path:line: severity: message` lines into problems.
///
/// The result is sorted by path, line and severity rank so navigation can
/// assume catalog order. Lines without a location or a known severity are
/// dropped.
pub fn parse(text: &str) -> Vec<Problem> {
    let mut problems: Vec<Problem> = text.lines().filter_map(parse_line).collect();
    problems.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then(a.line.cmp(&b.line))
            .then(rank(&a.severity).cmp(&rank(&b.severity)))
    });
    problems
}

/// Parse one line, returning `None` when it is not a problem.
fn parse_line(line: &str) -> Option<Problem> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }

    // Take the earliest marker: a path may contain colons (drive letters,
    // URLs) and a message may quote another marker, but neither can appear
    // before the real severity of the line.
    let mut found: Option<(usize, &str, &str)> = None;
    for (marker, severity) in MARKERS {
        if let Some(pos) = line.find(marker) {
            if found.is_none_or(|(best, _, _)| pos < best) {
                found = Some((pos, severity, marker));
            }
        }
    }
    let (pos, severity, marker) = found?;

    // The prefix is `path:line`; split at the last colon so Windows drive
    // letters survive in the path.
    let (path, number) = line[..pos].rsplit_once(':')?;
    let number: usize = number.trim().parse().ok()?;
    if path.is_empty() {
        return None;
    }

    Some(Problem {
        path: path.to_string(),
        line: number,
        severity: severity.to_string(),
        message: line[pos + marker.len()..].trim().to_string(),
    })
}

/// Sort key for severities: errors first, unknown last.
pub fn rank(severity: &str) -> u8 {
    match severity {
        "error" => 0,
        "warning" => 1,
        "info" => 2,
        _ => 3,
    }
}

/// First problem after `current` with rank at most `min_severity`, wrapping.
///
/// `current` is a cursor position, not necessarily an existing problem: any
/// problem on a later line (or in a later file) counts as after it.
pub fn next<'a>(
    problems: &'a [Problem],
    current: Option<(&str, usize)>,
    min_severity: &str,
) -> Option<&'a Problem> {
    let limit = rank(min_severity);

    if let Some((path, line)) = current {
        let after = problems
            .iter()
            .find(|p| within(p, limit) && (p.path.as_str(), p.line) > (path, line));
        if after.is_some() {
            return after;
        }
    }

    // Wrap to the top, or start there when there is no cursor yet.
    problems.iter().find(|p| within(p, limit))
}

/// Last problem before `current` with rank at most `min_severity`, wrapping.
pub fn previous<'a>(
    problems: &'a [Problem],
    current: Option<(&str, usize)>,
    min_severity: &str,
) -> Option<&'a Problem> {
    let limit = rank(min_severity);

    if let Some((path, line)) = current {
        let before = problems
            .iter()
            .rev()
            .find(|p| within(p, limit) && (p.path.as_str(), p.line) < (path, line));
        if before.is_some() {
            return before;
        }
    }

    // Wrap to the bottom, or start there when there is no cursor yet.
    problems.iter().rev().find(|p| within(p, limit))
}

/// Every problem at least as severe as `min_severity`, in catalog order.
pub fn filter_by_severity<'a>(problems: &'a [Problem], min_severity: &str) -> Vec<&'a Problem> {
    let limit = rank(min_severity);
    problems.iter().filter(|p| within(p, limit)).collect()
}

/// One-line counter for the Problems window: `3 problem(s): 1 error, ...`.
pub fn summary(problems: &[Problem]) -> String {
    let mut errors = 0;
    let mut warnings = 0;
    let mut infos = 0;
    for problem in problems {
        match rank(&problem.severity) {
            0 => errors += 1,
            1 => warnings += 1,
            2 => infos += 1,
            _ => {}
        }
    }
    format!(
        "{} problem(s): {} error, {} warning, {} info",
        problems.len(),
        errors,
        warnings,
        infos
    )
}

/// Whether a problem passes the severity filter.
fn within(problem: &Problem, limit: u8) -> bool {
    rank(&problem.severity) <= limit
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three problems across two files, already in catalog order.
    fn sample() -> Vec<Problem> {
        parse(
            "app/src/Main.kt:20: warning: unused variable\n\
             app/src/Main.kt:12: error: unresolved reference\n\
             app/src/Util.kt:3: info: deprecated call",
        )
    }

    #[test]
    fn parse_two_lines_sorted() {
        let problems = parse(
            "app/src/Util.kt:7: info: deprecated call\n\
             app/src/Main.kt:12: error: unresolved reference",
        );
        assert_eq!(problems.len(), 2);
        // Sorted by path, so Main.kt comes before Util.kt regardless of input.
        assert_eq!(problems[0].path, "app/src/Main.kt");
        assert_eq!(problems[0].line, 12);
        assert_eq!(problems[0].severity, "error");
        assert_eq!(problems[0].message, "unresolved reference");
        assert_eq!(problems[1].path, "app/src/Util.kt");
        assert_eq!(problems[1].severity, "info");
    }

    #[test]
    fn parse_keeps_windows_paths() {
        // The drive-letter colon must stay in the path, not become the line.
        let problems = parse(r"C:\proj\Main.kt:9: warning: shadowed name");
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].path, r"C:\proj\Main.kt");
        assert_eq!(problems[0].line, 9);
    }

    #[test]
    fn next_from_current() {
        let problems = sample();
        // No cursor: start at the top of the catalog.
        let first = next(&problems, None, "info");
        assert_eq!(
            first.map(|p| (p.path.as_str(), p.line)),
            Some(("app/src/Main.kt", 12))
        );
        let found = next(&problems, Some(("app/src/Main.kt", 12)), "info");
        assert_eq!(
            found.map(|p| (p.path.as_str(), p.line)),
            Some(("app/src/Main.kt", 20))
        );
    }

    #[test]
    fn next_wraps() {
        let problems = sample();
        let found = next(&problems, Some(("app/src/Util.kt", 3)), "info");
        assert_eq!(
            found.map(|p| (p.path.as_str(), p.line)),
            Some(("app/src/Main.kt", 12))
        );
    }

    #[test]
    fn next_filters_by_severity() {
        let problems = sample();
        // The info problem after the cursor is too weak for "warning",
        // so the search wraps to the first error.
        let found = next(&problems, Some(("app/src/Main.kt", 20)), "warning");
        assert_eq!(
            found.map(|p| (p.path.as_str(), p.line)),
            Some(("app/src/Main.kt", 12))
        );

        // Only errors: nothing else qualifies, so it wraps to itself.
        let only_error = next(&problems, Some(("app/src/Main.kt", 12)), "error");
        assert_eq!(
            only_error.map(|p| (p.path.as_str(), p.line)),
            Some(("app/src/Main.kt", 12))
        );
    }

    #[test]
    fn previous_from_current() {
        let problems = sample();
        let found = previous(&problems, Some(("app/src/Util.kt", 3)), "info");
        assert_eq!(
            found.map(|p| (p.path.as_str(), p.line)),
            Some(("app/src/Main.kt", 20))
        );
    }

    #[test]
    fn previous_wraps() {
        let problems = sample();
        let found = previous(&problems, Some(("app/src/Main.kt", 12)), "info");
        assert_eq!(
            found.map(|p| (p.path.as_str(), p.line)),
            Some(("app/src/Util.kt", 3))
        );
    }

    #[test]
    fn filter_by_severity_keeps_stronger() {
        let problems = sample();
        assert_eq!(filter_by_severity(&problems, "info").len(), 3);
        assert_eq!(filter_by_severity(&problems, "warning").len(), 2);
        let errors = filter_by_severity(&problems, "error");
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].severity, "error");
    }

    #[test]
    fn rank_orders_severities() {
        assert_eq!(rank("error"), 0);
        assert_eq!(rank("warning"), 1);
        assert_eq!(rank("info"), 2);
        assert_eq!(rank("other"), 3);
    }

    #[test]
    fn summary_counts_each_severity() {
        let problems = sample();
        assert_eq!(
            summary(&problems),
            "3 problem(s): 1 error, 1 warning, 1 info"
        );
    }

    #[test]
    fn empty_yields_none() {
        let problems: Vec<Problem> = parse("");
        assert!(problems.is_empty());
        assert!(next(&problems, None, "info").is_none());
        assert!(previous(&problems, None, "info").is_none());
        assert!(filter_by_severity(&problems, "info").is_empty());
        assert_eq!(
            summary(&problems),
            "0 problem(s): 0 error, 0 warning, 0 info"
        );
    }
}
