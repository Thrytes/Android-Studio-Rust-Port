//! Scoped problem report for one selected document.
//!
//! The Problems window holds every diagnostic in the project, but the editor
//! usually only cares about the file in front of the user. These helpers
//! filter a flat [`Problem`] list down to one path, count it by severity and
//! pick the worst entry so the caller can render a compact header such as
//! `Main.kt: 3 problem(s): 1 error, 1 warning, 1 info`.
//!
//! Lines are 1-based, matching compiler and IDE output.

/// One diagnostic reported for a source location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub path: String,
    pub line: usize,
    pub severity: String,
    pub message: String,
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

/// Last path segment, treating both separators so Windows paths work.
fn file_name(path: &str) -> &str {
    path.rsplit(|c| c == '/' || c == '\\').next().unwrap_or(path)
}

/// Whether `tail` is the end of `full` on a path boundary.
///
/// The boundary check keeps `Main.kt` from matching `NotMain.kt`.
fn suffix_match(full: &str, tail: &str) -> bool {
    if tail.is_empty() {
        return false;
    }
    match full.strip_suffix(tail) {
        Some(prefix) => prefix.is_empty() || prefix.ends_with('/') || prefix.ends_with('\\'),
        None => false,
    }
}

/// Whether a problem belongs to the selected document.
///
/// Exact path wins; otherwise accept a shortened or expanded spelling of the
/// same file (relative vs absolute), and finally a bare file name.
fn matches(problem: &Problem, path: &str) -> bool {
    problem.path == path
        || suffix_match(&problem.path, path)
        || suffix_match(path, &problem.path)
        || (!path.is_empty() && file_name(&problem.path) == file_name(path))
}

/// Problems for one document, sorted by line then severity rank.
pub fn for_file<'a>(problems: &'a [Problem], path: &str) -> Vec<&'a Problem> {
    let mut scoped: Vec<&Problem> = problems.iter().filter(|p| matches(p, path)).collect();
    scoped.sort_by(|a, b| {
        a.line
            .cmp(&b.line)
            .then(rank(&a.severity).cmp(&rank(&b.severity)))
    });
    scoped
}

/// Number of (errors, warnings, info) in the scoped list.
pub fn counts(problems: &[&Problem]) -> (usize, usize, usize) {
    let mut tally = (0, 0, 0);
    for problem in problems {
        match rank(&problem.severity) {
            0 => tally.0 += 1,
            1 => tally.1 += 1,
            2 => tally.2 += 1,
            _ => {}
        }
    }
    tally
}

/// Header line for the scoped report, showing the file name only:
/// `Main.kt: 3 problem(s): 1 error, 1 warning, 1 info`.
pub fn summary(path: &str, problems: &[&Problem]) -> String {
    let (errors, warnings, infos) = counts(problems);
    format!(
        "{}: {} problem(s): {} error, {} warning, {} info",
        file_name(path),
        problems.len(),
        errors,
        warnings,
        infos
    )
}

/// Distinct affected lines, ascending.
pub fn lines(problems: &[&Problem]) -> Vec<usize> {
    let mut lines: Vec<usize> = problems.iter().map(|p| p.line).collect();
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// Most severe problem, breaking ties by the earliest line.
pub fn worst<'a>(problems: &[&'a Problem]) -> Option<&'a Problem> {
    problems
        .iter()
        .copied()
        .min_by_key(|p| (rank(&p.severity), p.line))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(path: &str, line: usize, severity: &str) -> Problem {
        Problem {
            path: path.to_string(),
            line,
            severity: severity.to_string(),
            message: format!("{} at {}", severity, line),
        }
    }

    fn sample() -> Vec<Problem> {
        vec![
            problem("app/src/Main.kt", 20, "warning"),
            problem("app/src/Main.kt", 12, "error"),
            problem("app/src/Main.kt", 12, "info"),
            problem("app/src/Util.kt", 3, "error"),
        ]
    }

    #[test]
    fn for_file_exact_path() {
        let problems = sample();
        let scoped = for_file(&problems, "app/src/Main.kt");
        assert_eq!(scoped.len(), 3);
    }

    #[test]
    fn for_file_suffix_match() {
        let problems = sample();
        // Relative suffix and bare file name both select the same document.
        assert_eq!(for_file(&problems, "src/Main.kt").len(), 3);
        assert_eq!(for_file(&problems, "Main.kt").len(), 3);
    }

    #[test]
    fn for_file_excludes_other_file() {
        let problems = sample();
        let scoped = for_file(&problems, "app/src/Util.kt");
        assert_eq!(scoped.len(), 1);
        assert!(scoped.iter().all(|p| p.path.ends_with("Util.kt")));
    }

    #[test]
    fn for_file_sorted_by_line_then_severity() {
        let problems = sample();
        let scoped = for_file(&problems, "Main.kt");
        let order: Vec<(usize, &str)> = scoped
            .iter()
            .map(|p| (p.line, p.severity.as_str()))
            .collect();
        assert_eq!(order, vec![(12, "error"), (12, "info"), (20, "warning")]);
    }

    #[test]
    fn counts_each_severity() {
        let problems = sample();
        let scoped = for_file(&problems, "Main.kt");
        assert_eq!(counts(&scoped), (1, 1, 1));
    }

    #[test]
    fn summary_uses_file_name() {
        let problems = sample();
        let scoped = for_file(&problems, "app/src/Main.kt");
        assert_eq!(
            summary("app/src/Main.kt", &scoped),
            "Main.kt: 3 problem(s): 1 error, 1 warning, 1 info"
        );
    }

    #[test]
    fn lines_are_unique_and_sorted() {
        let problems = sample();
        let scoped = for_file(&problems, "Main.kt");
        // Two problems share line 12; it must appear once.
        assert_eq!(lines(&scoped), vec![12, 20]);
    }

    #[test]
    fn worst_prefers_error_over_warning() {
        let problems = sample();
        let scoped = for_file(&problems, "Main.kt");
        let worst = worst(&scoped).expect("scoped problems exist");
        assert_eq!((worst.line, worst.severity.as_str()), (12, "error"));
    }

    #[test]
    fn worst_none_when_empty() {
        let scoped: Vec<&Problem> = Vec::new();
        assert!(worst(&scoped).is_none());
    }

    #[test]
    fn rank_orders_severities() {
        assert_eq!(rank("error"), 0);
        assert_eq!(rank("warning"), 1);
        assert_eq!(rank("info"), 2);
        assert_eq!(rank("other"), 3);
    }
}
