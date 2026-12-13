//! Ahead/behind counts for the VCS status bar.
//!
//! When a local branch and its upstream have diverged, git reports both
//! directions at once:
//!
//! ```text
//! ## main...origin/main [ahead 2, behind 1]
//! ```
//!
//! meaning two commits exist only locally and one only upstream. The status
//! bar shows the same numbers, and the log view needs the commit hashes on
//! each side to list them. Counting is set arithmetic over hashes: a commit
//! reachable from one side but not the other is exactly one step of
//! ahead/behind. Parsing is plain string work so it is testable without a
//! repository.

use std::collections::BTreeSet;

/// Parse the `##` branch line of `git status --short --branch`.
///
/// Returns `(ahead, behind)`. A line without the bracket is a branch with no
/// divergence or no upstream, so both counts are zero. Any line that is not a
/// status branch line yields `None`.
pub fn parse_status(line: &str) -> Option<(usize, usize)> {
    let line = line.trim();
    let rest = line.strip_prefix("## ")?;

    // Counts live only inside the trailing bracket; `[gone]` and a missing
    // bracket both mean there is nothing to count.
    let mut ahead = 0;
    let mut behind = 0;
    if let Some(open) = rest.find('[') {
        if let Some(close) = rest[open..].find(']') {
            for part in rest[open + 1..open + close].split(',') {
                let part = part.trim();
                if let Some(value) = part.strip_prefix("ahead ") {
                    ahead = value.trim().parse().unwrap_or(0);
                } else if let Some(value) = part.strip_prefix("behind ") {
                    behind = value.trim().parse().unwrap_or(0);
                }
            }
        }
    }
    Some((ahead, behind))
}

/// Count commits unique to each side, as `(ahead, behind)`.
///
/// `local` and `upstream` are commit hashes reachable from each ref. A hash
/// present on one side only is one commit ahead (local) or behind (upstream);
/// shared history cancels out. Sets make duplicate hashes count once.
pub fn compute(local: &[String], upstream: &[String]) -> (usize, usize) {
    let local: BTreeSet<&str> = local.iter().map(String::as_str).collect();
    let upstream: BTreeSet<&str> = upstream.iter().map(String::as_str).collect();
    let ahead = local.difference(&upstream).count();
    let behind = upstream.difference(&local).count();
    (ahead, behind)
}

/// True when both sides have commits the other lacks.
pub fn diverged(counts: (usize, usize)) -> bool {
    counts.0 > 0 && counts.1 > 0
}

/// One-line status text, e.g. `2 ahead, 1 behind` or `up to date`.
pub fn summary(counts: (usize, usize)) -> String {
    if counts == (0, 0) {
        return "up to date".to_string();
    }
    format!("{} ahead, {} behind", counts.0, counts.1)
}

/// Collect one commit hash per non-blank line of `git log` output.
///
/// Works for `--format=%H` (hash alone) and `--oneline` (hash then subject):
/// the hash is the first token of the line.
pub fn parse_log(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hashes(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parse_status_reads_both_counts() {
        assert_eq!(
            parse_status("## main...origin/main [ahead 2, behind 1]"),
            Some((2, 1))
        );
    }

    #[test]
    fn parse_status_reads_single_count() {
        assert_eq!(
            parse_status("## main...origin/main [ahead 2]"),
            Some((2, 0))
        );
        assert_eq!(
            parse_status("## main...origin/main [behind 3]"),
            Some((0, 3))
        );
    }

    #[test]
    fn parse_status_without_bracket_is_zero() {
        assert_eq!(parse_status("## main...origin/main"), Some((0, 0)));
        assert_eq!(parse_status("## main...origin/main [gone]"), Some((0, 0)));
    }

    #[test]
    fn parse_status_rejects_non_status_lines() {
        assert_eq!(parse_status(" M src/main.rs"), None);
        assert_eq!(parse_status("ahead 2, behind 1"), None);
    }

    #[test]
    fn compute_counts_each_side_once() {
        let local = hashes(&["c3", "c2", "c1"]);
        let upstream = hashes(&["c4", "c1"]);
        // c3 and c2 exist only locally; c4 only upstream; c1 is shared.
        assert_eq!(compute(&local, &upstream), (2, 1));
    }

    #[test]
    fn compute_ignores_shared_and_duplicate_hashes() {
        let local = hashes(&["c2", "c2", "c1"]);
        let upstream = hashes(&["c1"]);
        assert_eq!(compute(&local, &upstream), (1, 0));
        assert_eq!(compute(&upstream, &upstream), (0, 0));
    }

    #[test]
    fn diverged_requires_both_sides() {
        assert!(diverged((2, 1)));
        assert!(!diverged((2, 0)));
        assert!(!diverged((0, 1)));
        assert!(!diverged((0, 0)));
    }

    #[test]
    fn summary_names_counts_or_up_to_date() {
        assert_eq!(summary((2, 1)), "2 ahead, 1 behind");
        assert_eq!(summary((2, 0)), "2 ahead, 0 behind");
        assert_eq!(summary((0, 0)), "up to date");
    }

    #[test]
    fn parse_log_reads_one_hash_per_line() {
        let text = "c3 fix crash\n\nc2 add feature\nc1 initial\n";
        assert_eq!(
            parse_log(text),
            hashes(&["c3", "c2", "c1"])
        );
    }

    #[test]
    fn empty_inputs_are_harmless() {
        assert_eq!(parse_status(""), None);
        assert_eq!(compute(&[], &[]), (0, 0));
        assert!(!diverged((0, 0)));
        assert_eq!(summary((0, 0)), "up to date");
        assert!(parse_log("").is_empty());
        assert!(parse_log("\n  \n\t\n").is_empty());
    }
}
