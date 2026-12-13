//! Reviewed files: per-account review state for a pull request's files.
//!
//! The state arrives as one line per file:
//!
//! ```text
//! account=me pr=12 Main.kt viewed
//! account=me pr=12 Util.kt unviewed
//! ```
//!
//! The module parses that stream, marks a file viewed or unviewed, and
//! answers what is still pending for one account and pull request. The
//! account is part of the key, so two reviewers of the same pull request
//! keep separate state.

use std::collections::BTreeSet;

/// Review state of one file in one pull request for one account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewState {
    pub account: String,
    pub pr: u32,
    pub path: String,
    pub viewed: bool,
}

/// Parse `account=<name> pr=<number> <path> viewed|unviewed` lines, sorted
/// by account, pull request and path.
///
/// Malformed lines are skipped rather than failing the whole stream.
pub fn parse(text: &str) -> Vec<ReviewState> {
    let mut states = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let mut words: Vec<&str> = line.split_whitespace().collect();
        // Why: the flag is the last word and the path may contain spaces, so
        // only the first two words and the last one have fixed positions.
        let Some(flag) = words.pop() else {
            continue;
        };
        let viewed = match flag {
            "viewed" => true,
            "unviewed" => false,
            _ => continue,
        };
        if words.len() < 3 {
            continue;
        }
        let Some(account) = words[0].strip_prefix("account=") else {
            continue;
        };
        let Some(pr) = words[1]
            .strip_prefix("pr=")
            .and_then(|number| number.parse::<u32>().ok())
        else {
            continue;
        };
        let path = words[2..].join(" ");
        if account.is_empty() || path.is_empty() {
            continue;
        }
        states.push(ReviewState {
            account: account.to_string(),
            pr,
            path,
            viewed,
        });
    }
    // Why: every consumer shows the states in a stable order, so the parse
    // result is ordered once instead of each caller re-sorting.
    sort_states(&mut states);
    states
}

/// Return `states` with `path` marked as `viewed` for `account` and `pr`.
///
/// A file with no state yet is added, so the first mark of a file persists.
pub fn mark(
    states: &[ReviewState],
    account: &str,
    pr: u32,
    path: &str,
    viewed: bool,
) -> Vec<ReviewState> {
    let mut next = states.to_vec();
    match next
        .iter_mut()
        .find(|state| state.account == account && state.pr == pr && state.path == path)
    {
        Some(state) => state.viewed = viewed,
        // Why: nothing to update on the first mark of a file.
        None => next.push(ReviewState {
            account: account.to_string(),
            pr,
            path: path.to_string(),
            viewed,
        }),
    }
    sort_states(&mut next);
    next
}

/// Paths marked viewed for one account and pull request, sorted.
pub fn viewed_for(states: &[ReviewState], account: &str, pr: u32) -> Vec<String> {
    let mut paths: Vec<String> = states
        .iter()
        .filter(|state| state.viewed && state.account == account && state.pr == pr)
        .map(|state| state.path.clone())
        .collect();
    paths.sort();
    paths
}

/// Whether `path` is recorded as viewed for `account` and `pr`.
pub fn persists(states: &[ReviewState], account: &str, pr: u32, path: &str) -> bool {
    states.iter().any(|state| {
        state.viewed && state.account == account && state.pr == pr && state.path == path
    })
}

/// One-line status, e.g. `4 state(s): 2 viewed, 2 accounts`.
pub fn summary(states: &[ReviewState]) -> String {
    let viewed = states.iter().filter(|state| state.viewed).count();
    // Why: the set dedupes accounts that review several files.
    let accounts: BTreeSet<&str> = states
        .iter()
        .map(|state| state.account.as_str())
        .collect();
    format!(
        "{} state(s): {} viewed, {} accounts",
        states.len(),
        viewed,
        accounts.len()
    )
}

/// Sort by account, then pull request, then path.
fn sort_states(states: &mut [ReviewState]) {
    states.sort_by(|a, b| {
        a.account
            .cmp(&b.account)
            .then(a.pr.cmp(&b.pr))
            .then(a.path.cmp(&b.path))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(account: &str, pr: u32, path: &str, viewed: bool) -> ReviewState {
        ReviewState {
            account: account.to_string(),
            pr,
            path: path.to_string(),
            viewed,
        }
    }

    #[test]
    fn parse_two_states_sorted_by_account() {
        let text = "account=me pr=12 Util.kt unviewed\naccount=ada pr=7 Main.kt viewed";
        let states = parse(text);
        assert_eq!(states.len(), 2);
        assert_eq!(states[0], state("ada", 7, "Main.kt", true));
        assert_eq!(states[1], state("me", 12, "Util.kt", false));
    }

    #[test]
    fn mark_sets_viewed() {
        let states = vec![state("me", 12, "Main.kt", false)];
        let marked = mark(&states, "me", 12, "Main.kt", true);
        assert_eq!(marked.len(), 1);
        assert!(marked[0].viewed);
        // Why: callers keep the old snapshot, so mark must not mutate it.
        assert!(!states[0].viewed);
    }

    #[test]
    fn mark_clears_viewed() {
        let states = vec![state("me", 12, "Main.kt", true)];
        let marked = mark(&states, "me", 12, "Main.kt", false);
        assert_eq!(marked.len(), 1);
        assert!(!marked[0].viewed);
    }

    #[test]
    fn viewed_for_lists_only_viewed_paths_sorted() {
        let states = vec![
            state("me", 12, "Util.kt", true),
            state("me", 12, "Main.kt", true),
            state("me", 12, "Old.kt", false),
            state("me", 13, "Other.kt", true),
        ];
        assert_eq!(
            viewed_for(&states, "me", 12),
            vec!["Main.kt".to_string(), "Util.kt".to_string()]
        );
    }

    #[test]
    fn persists_reports_recorded_viewed_state() {
        let states = vec![
            state("me", 12, "Main.kt", true),
            state("me", 12, "Util.kt", false),
        ];
        assert!(persists(&states, "me", 12, "Main.kt"));
        assert!(!persists(&states, "me", 12, "Util.kt"));
        assert!(!persists(&states, "me", 12, "Missing.kt"));
    }

    #[test]
    fn other_account_is_isolated() {
        let states = vec![state("ada", 12, "Main.kt", true)];
        assert!(!persists(&states, "me", 12, "Main.kt"));
        assert!(viewed_for(&states, "me", 12).is_empty());
        let marked = mark(&states, "me", 12, "Main.kt", true);
        assert_eq!(marked.len(), 2);
        assert!(persists(&marked, "ada", 12, "Main.kt"));
        assert!(persists(&marked, "me", 12, "Main.kt"));
    }

    #[test]
    fn summary_counts_states_viewed_files_and_accounts() {
        let states = vec![
            state("me", 12, "Main.kt", true),
            state("me", 12, "Util.kt", false),
            state("ada", 7, "Main.kt", true),
            state("ada", 7, "Util.kt", false),
        ];
        assert_eq!(summary(&states), "4 state(s): 2 viewed, 2 accounts");
    }

    #[test]
    fn empty_inputs_give_empty_results() {
        assert!(parse("").is_empty());
        assert!(viewed_for(&[], "me", 12).is_empty());
        assert!(!persists(&[], "me", 12, "Main.kt"));
        assert_eq!(summary(&[]), "0 state(s): 0 viewed, 0 accounts");
    }
}
