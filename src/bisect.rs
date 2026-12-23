//! Git bisect assistant over a linear commit log.
//!
//! The log is newest first, so index 0 is the newest commit and larger indices
//! are older. A bisect keeps the revisions already marked plus the candidates
//! that are still undecided; each mark cuts the candidate range down to the
//! side that can still contain the first bad commit.
//!
//! Everything is plain string work, so the search can be tested without a
//! repository or a running git.

/// One bisect in progress: known marks plus the undecided commits in log order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bisect {
    pub good: Vec<String>,
    pub bad: Vec<String>,
    pub candidates: Vec<String>,
}

/// Commit hashes from log output, newest first, one per line.
///
/// Short and full hashes are kept exactly as written. A line may carry text
/// after the hash (as `git log --oneline` does); only the hash token is kept.
/// Blank lines are skipped.
pub fn parse_log(text: &str) -> Vec<String> {
    let mut commits = Vec::new();
    for line in text.lines() {
        let mut tokens = line.split_whitespace();
        let first = match tokens.next() {
            Some(token) => token,
            None => continue,
        };
        // Full `git log` entries start with `commit <hash>`; keep the hash.
        let hash = if first == "commit" {
            match tokens.next() {
                Some(hash) => hash,
                None => continue,
            }
        } else {
            first
        };
        commits.push(hash.to_string());
    }
    commits
}

/// Begin a bisect between a known good and a known bad revision.
///
/// Candidates are the commits between the two marks: exclusive of `good`,
/// inclusive of `bad`, in log order. Both revisions must appear in the log
/// with `bad` newer than `good`; otherwise there is no range to search.
pub fn start(commits: &[String], good: &str, bad: &str) -> Bisect {
    let mut bisect = Bisect {
        good: vec![good.to_string()],
        bad: vec![bad.to_string()],
        candidates: Vec::new(),
    };
    if let (Some(good_index), Some(bad_index)) = (position(commits, good), position(commits, bad)) {
        if bad_index < good_index {
            bisect.candidates = commits[bad_index..good_index].to_vec();
        }
    }
    bisect
}

/// The middle candidate, the next revision to test.
///
/// Halving the range is what keeps bisect logarithmic; the upper middle is
/// fine for even counts and never leaves the older half larger.
pub fn next_candidate(bisect: &Bisect) -> Option<String> {
    let middle = bisect.candidates.len() / 2;
    bisect.candidates.get(middle).cloned()
}

/// Mark a revision as good and keep only newer candidates.
///
/// Older commits are behind the mark in log order (larger indices), so they
/// are removed along with the mark itself.
pub fn mark_good(bisect: &Bisect, commit: &str) -> Bisect {
    let mut next = bisect.clone();
    if let Some(index) = position(&next.candidates, commit) {
        next.candidates.truncate(index);
    }
    push_unique(&mut next.good, commit);
    next
}

/// Mark a revision as bad and keep only older candidates.
///
/// Newer commits are ahead of the mark in log order (smaller indices), so
/// they are removed along with the mark itself.
pub fn mark_bad(bisect: &Bisect, commit: &str) -> Bisect {
    let mut next = bisect.clone();
    if let Some(index) = position(&next.candidates, commit) {
        next.candidates.drain(..=index);
    }
    push_unique(&mut next.bad, commit);
    next
}

/// The failing commit once a single candidate remains.
pub fn found(bisect: &Bisect) -> Option<String> {
    match bisect.candidates.as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    }
}

/// One-line state, for example `3 candidate(s), good 1, bad 1`.
pub fn summary(bisect: &Bisect) -> String {
    format!(
        "{} candidate(s), good {}, bad {}",
        bisect.candidates.len(),
        bisect.good.len(),
        bisect.bad.len()
    )
}

/// Index of a commit in a list, if present.
fn position(commits: &[String], commit: &str) -> Option<usize> {
    commits.iter().position(|candidate| candidate == commit)
}

/// Record a mark once; repeating a mark should not inflate the summary.
fn push_unique(marks: &mut Vec<String>, commit: &str) {
    if !marks.iter().any(|mark| mark == commit) {
        marks.push(commit.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Five commits, newest first.
    fn commits() -> Vec<String> {
        ["c5", "c4", "c3", "c2", "c1"]
            .iter()
            .map(|hash| hash.to_string())
            .collect()
    }

    fn bisect() -> Bisect {
        start(&commits(), "c1", "c5")
    }

    #[test]
    fn parse_log_keeps_hashes_in_log_order() {
        let text = "c5 newest change\n\nc4\nc3 older change\n";

        assert_eq!(parse_log(text), vec!["c5", "c4", "c3"]);
        assert_eq!(
            parse_log("abc1234\n0123456789abcdef\n"),
            vec!["abc1234", "0123456789abcdef"]
        );
    }

    #[test]
    fn start_slices_candidates_between_good_and_bad() {
        let bisect = start(&commits(), "c2", "c5");

        // c5 (the bad mark) is included; c2 (the good mark) is excluded.
        assert_eq!(bisect.candidates, vec!["c5", "c4", "c3"]);
        assert_eq!(bisect.good, vec!["c2"]);
        assert_eq!(bisect.bad, vec!["c5"]);
    }

    #[test]
    fn next_candidate_is_the_middle() {
        let bisect = start(&commits(), "c2", "c5");

        assert_eq!(next_candidate(&bisect), Some("c4".to_string()));
        assert_eq!(
            next_candidate(&Bisect {
                good: Vec::new(),
                bad: Vec::new(),
                candidates: Vec::new(),
            }),
            None
        );
    }

    #[test]
    fn mark_good_narrows_to_newer_candidates() {
        let marked = mark_good(&bisect(), "c3");

        // c3 and the older c2 are gone; c5 and c4 are newer than the mark.
        assert_eq!(marked.candidates, vec!["c5", "c4"]);
        assert_eq!(marked.good, vec!["c1", "c3"]);
    }

    #[test]
    fn mark_bad_narrows_to_older_candidates() {
        let marked = mark_bad(&bisect(), "c4");

        // c5 and c4 are newer than or equal to the mark and are dropped.
        assert_eq!(marked.candidates, vec!["c3", "c2"]);
        assert_eq!(marked.bad, vec!["c5", "c4"]);
    }

    #[test]
    fn found_reports_the_last_candidate() {
        let mut bisect = bisect();
        bisect.candidates = vec!["c4".to_string()];

        assert_eq!(found(&bisect), Some("c4".to_string()));
    }

    #[test]
    fn found_is_none_until_one_candidate_remains() {
        let mut bisect = bisect();
        assert_eq!(found(&bisect), None);

        bisect.candidates = vec!["c4".to_string(), "c3".to_string()];
        assert_eq!(found(&bisect), None);

        bisect.candidates.clear();
        assert_eq!(found(&bisect), None);
    }

    #[test]
    fn summary_counts_candidates_and_marks() {
        let bisect = start(&commits(), "c2", "c5");
        assert_eq!(summary(&bisect), "3 candidate(s), good 1, bad 1");

        let marked = mark_bad(&bisect, "c4");
        assert_eq!(summary(&marked), "1 candidate(s), good 1, bad 2");
    }

    #[test]
    fn empty_input_has_no_candidates() {
        assert!(parse_log("").is_empty());
        assert!(parse_log("\n  \n\t\n").is_empty());

        let bisect = start(&[], "c1", "c5");
        assert!(bisect.candidates.is_empty());
        assert_eq!(next_candidate(&bisect), None);
        assert_eq!(found(&bisect), None);
        assert_eq!(
            summary(&Bisect {
                good: Vec::new(),
                bad: Vec::new(),
                candidates: Vec::new(),
            }),
            "0 candidate(s), good 0, bad 0"
        );
    }
}
