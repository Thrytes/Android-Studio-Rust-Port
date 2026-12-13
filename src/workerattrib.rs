//! Attribution for interleaved parallel test output.
//!
//! A parallel runner writes several workers into one stream, usually tagging
//! each line as `[worker-1] text` or `worker-1 text`. The tag is the only thing
//! that ties a failure back to its worker, so this module strips it once and
//! then answers the questions the Test Results window asks: which worker owns a
//! failure, which message belongs to which worker, and whether the stream really
//! interleaved two workers.
//!
//! Everything is line/string based and std only, so the module compiles and
//! tests as its own crate root.

use std::collections::{BTreeMap, HashSet};

/// One console line, tagged with the worker that produced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// Worker marker without brackets, e.g. `worker-1`.
    pub worker: String,
    /// Line content after the marker.
    pub text: String,
}

/// Parse worker-tagged lines, keeping their original order.
///
/// Accepts both `[worker-1] text` and `worker-1 text`. Blank lines and lines
/// without a worker marker and some text are skipped; markers are not carried
/// into [`Line::text`].
pub fn parse(text: &str) -> Vec<Line> {
    text.lines().filter_map(parse_line).collect()
}

/// Failures as `(worker, first token of text)`, sorted.
///
/// The first token is the test identity in a runner line such as
/// `com.app.A.testA FAILED`, which is what the results tree groups by.
pub fn failures(lines: &[Line]) -> Vec<(String, String)> {
    let mut failed: Vec<(String, String)> = lines
        .iter()
        .filter(|line| line.text.contains("FAILED"))
        .filter_map(|line| {
            line.text
                .split_whitespace()
                .next()
                .map(|test| (line.worker.clone(), test.to_string()))
        })
        .collect();
    // Tuple order sorts by worker first, then test, so equal workers stay
    // together in the results tree.
    failed.sort();
    failed
}

/// Number of lines produced by each worker, sorted by worker.
pub fn per_worker(lines: &[Line]) -> Vec<(String, usize)> {
    // BTreeMap gives the sorted order the tree view expects for free.
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for line in lines {
        *counts.entry(line.worker.clone()).or_default() += 1;
    }
    counts.into_iter().collect()
}

/// Worker of the first line containing `message`.
///
/// First wins because the caller is usually looking at one failure message and
/// wants the worker that emitted it before any retry or duplicate.
pub fn attribute(lines: &[Line], message: &str) -> Option<String> {
    lines
        .iter()
        .find(|line| line.text.contains(message))
        .map(|line| line.worker.clone())
}

/// Whether a worker appears again after another worker ran.
///
/// Adjacent repeats are one contiguous run, not interleaving. A worker that
/// starts a second run must have been interrupted by another worker, which is
/// exactly the case that makes naive "last worker" attribution wrong.
pub fn interleaved(lines: &[Line]) -> bool {
    let mut seen = HashSet::new();
    let mut previous: Option<&str> = None;

    for line in lines {
        let worker = line.worker.as_str();
        if previous == Some(worker) {
            continue;
        }
        if !seen.insert(worker) {
            return true;
        }
        previous = Some(worker);
    }

    false
}

/// One-line overview, e.g. `10 line(s) from 2 worker(s), 1 failure(s)`.
pub fn summary(lines: &[Line]) -> String {
    format!(
        "{} line(s) from {} worker(s), {} failure(s)",
        lines.len(),
        per_worker(lines).len(),
        failures(lines).len()
    )
}

/// Parse one tagged line; `None` when it has no usable marker or text.
fn parse_line(raw: &str) -> Option<Line> {
    let line = raw.trim();
    if line.is_empty() {
        return None;
    }

    // Bracketed markers close with `]`; plain markers end at the first
    // whitespace. Everything after the separator is the worker's output.
    let (worker, text) = match line.strip_prefix('[') {
        Some(rest) => {
            let (worker, text) = rest.split_once(']')?;
            (worker.trim(), text.trim_start())
        }
        None => {
            let (worker, text) = line.split_once(char::is_whitespace)?;
            (worker, text.trim_start())
        }
    };

    if worker.is_empty() || text.is_empty() {
        return None;
    }

    Some(Line {
        worker: worker.to_string(),
        text: text.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(worker: &str, text: &str) -> Line {
        Line {
            worker: worker.to_string(),
            text: text.to_string(),
        }
    }

    #[test]
    fn parses_bracketed_markers_and_keeps_order() {
        let parsed = parse(
            "[worker-2] com.app.B.testB FAILED\n\
             [worker-1] com.app.A.testA PASSED",
        );

        assert_eq!(
            parsed,
            vec![
                line("worker-2", "com.app.B.testB FAILED"),
                line("worker-1", "com.app.A.testA PASSED"),
            ]
        );
    }

    #[test]
    fn parses_plain_markers() {
        let parsed = parse("worker-1 com.app.A.testA PASSED\nworker-2 com.app.B.testB FAILED");

        assert_eq!(
            parsed,
            vec![
                line("worker-1", "com.app.A.testA PASSED"),
                line("worker-2", "com.app.B.testB FAILED"),
            ]
        );
    }

    #[test]
    fn failures_are_sorted_by_worker_then_test() {
        let lines = vec![
            line("worker-2", "com.app.B.testB FAILED"),
            line("worker-1", "com.app.A.testA PASSED"),
            line("worker-1", "com.app.A.testA FAILED"),
        ];

        assert_eq!(
            failures(&lines),
            vec![
                ("worker-1".to_string(), "com.app.A.testA".to_string()),
                ("worker-2".to_string(), "com.app.B.testB".to_string()),
            ]
        );
    }

    #[test]
    fn per_worker_counts_lines_and_sorts_workers() {
        let lines = vec![
            line("worker-2", "one"),
            line("worker-1", "two"),
            line("worker-2", "three"),
        ];

        assert_eq!(
            per_worker(&lines),
            vec![("worker-1".to_string(), 1), ("worker-2".to_string(), 2)]
        );
    }

    #[test]
    fn attribute_returns_first_matching_worker() {
        let lines = vec![
            line("worker-2", "shared failure detail"),
            line("worker-1", "shared failure detail"),
        ];

        assert_eq!(attribute(&lines, "failure"), Some("worker-2".to_string()));
    }

    #[test]
    fn attribute_returns_none_when_missing() {
        let lines = vec![line("worker-1", "com.app.A.testA PASSED")];

        assert_eq!(attribute(&lines, "FAILED"), None);
    }

    #[test]
    fn detects_interleaved_workers() {
        let lines = vec![
            line("worker-1", "a"),
            line("worker-2", "b"),
            line("worker-1", "c"),
        ];

        assert!(interleaved(&lines));
    }

    #[test]
    fn contiguous_worker_runs_are_not_interleaved() {
        let lines = vec![
            line("worker-1", "a"),
            line("worker-1", "b"),
            line("worker-2", "c"),
            line("worker-2", "d"),
        ];

        assert!(!interleaved(&lines));
    }

    #[test]
    fn summary_counts_lines_workers_and_failures() {
        let lines = parse(
            "[worker-1] com.app.A.testA PASSED\n\
             [worker-2] com.app.B.testB PASSED\n\
             [worker-1] com.app.A.testA PASSED\n\
             [worker-2] com.app.B.testB PASSED\n\
             [worker-1] com.app.A.testA PASSED\n\
             [worker-2] com.app.B.testB PASSED\n\
             [worker-1] com.app.A.testA PASSED\n\
             [worker-2] com.app.B.testB PASSED\n\
             [worker-1] com.app.A.testA PASSED\n\
             [worker-2] com.app.B.testB FAILED",
        );

        assert_eq!(summary(&lines), "10 line(s) from 2 worker(s), 1 failure(s)");
    }

    #[test]
    fn empty_input_has_empty_answers() {
        let lines = parse("");

        assert!(lines.is_empty());
        assert!(failures(&lines).is_empty());
        assert!(per_worker(&lines).is_empty());
        assert_eq!(attribute(&lines, "anything"), None);
        assert!(!interleaved(&lines));
        assert_eq!(summary(&lines), "0 line(s) from 0 worker(s), 0 failure(s)");
    }
}
