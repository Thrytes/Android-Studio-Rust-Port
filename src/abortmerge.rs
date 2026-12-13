//! Abort an in-progress merge (RS-680).
//!
//! After a conflicted `git merge`, `git status` is the source of truth for
//! what happened: unmerged paths mean a conflict is still open, a MERGE_HEAD
//! mention (or git's "all conflicts fixed" line) means a merge is still in
//! progress even with a clean index, and "nothing to commit, working tree
//! clean" means there is nothing to abort.
//!
//! `git merge --abort` restores the pre-merge state of a clean disposable
//! working tree, so the helpers here only classify status text and never
//! touch the repository themselves.

use std::collections::BTreeSet;

/// What `git status` says about a merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// No merge and no local changes.
    Clean,
    /// A merge is in progress, but every conflict has been resolved.
    Merging,
    /// A merge is in progress with unmerged paths left to resolve.
    Conflicted,
    /// The text did not match any known status wording.
    Unknown,
}

/// Classify `git status` output.
///
/// Conflicts win over everything else: while unmerged paths exist, aborting
/// is the only safe bulk action regardless of what other lines say. A
/// MERGE_HEAD mention is checked before the clean wording because a merge can
/// have a clean index yet still be in progress.
pub fn parse_status(text: &str) -> State {
    if text.lines().any(|line| line.starts_with("UU ")) || text.contains("You have unmerged paths")
    {
        return State::Conflicted;
    }
    if text.contains("All conflicts fixed but you are still merging") || text.contains("MERGE_HEAD")
    {
        return State::Merging;
    }
    if text.contains("nothing to commit, working tree clean") {
        return State::Clean;
    }
    State::Unknown
}

/// The command that restores the pre-merge state.
pub fn abort_command() -> &'static str {
    "git merge --abort"
}

/// The branch named by the `On branch X` status line, if present.
///
/// This is the branch the disposable tree returns to after the abort, so the
/// caller can show it before running [`abort_command`].
pub fn pre_merge_state(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        line.strip_prefix("On branch ")
            .map(str::trim)
            .filter(|branch| !branch.is_empty())
            .map(str::to_string)
    })
}

/// Whether aborting makes sense for this state.
pub fn can_abort(state: State) -> bool {
    matches!(state, State::Merging | State::Conflicted)
}

/// Paths from `UU ` (both modified) status lines, sorted.
///
/// A set both de-duplicates and sorts, so a path repeated between short and
/// long status output appears once.
pub fn conflicted_files(text: &str) -> Vec<String> {
    let mut files = BTreeSet::new();
    for line in text.lines() {
        if let Some(path) = line.strip_prefix("UU ") {
            let path = path.trim();
            if !path.is_empty() {
                files.insert(path.to_string());
            }
        }
    }
    files.into_iter().collect()
}

/// One-line description of the state for the UI.
///
/// [`State`] carries no file list, so the conflicted wording has no count;
/// callers that need one append `conflicted_files(text).len()`.
pub fn summary(state: State) -> String {
    match state {
        State::Clean => "working tree clean".to_string(),
        State::Merging => "merge in progress".to_string(),
        State::Conflicted => "merge in progress: conflicted file(s)".to_string(),
        State::Unknown => "merge state unknown".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFLICTED: &str = "\
On branch main
You have unmerged paths.
  (fix conflicts and run \"git commit\")
  (use \"git merge --abort\" to abort the merge)

Unmerged paths:
  (use \"git add <file>...\" to mark resolution)
	both modified:   src/b.rs
	both modified:   src/a.rs
";

    const CONFLICTED_SHORT: &str = "\
On branch main
UU src/b.rs
UU src/a.rs
UU src/b.rs
";

    const MERGING: &str = "\
On branch main
All conflicts fixed but you are still merging.
  (use \"git commit\" to conclude merge)
";

    const MERGING_MERGE_HEAD: &str = "\
On branch main
You are in the middle of a merge -- MERGE_HEAD exists.
";

    const CLEAN: &str = "\
On branch main
nothing to commit, working tree clean
";

    #[test]
    fn parse_conflicted_from_unmerged_paths() {
        assert_eq!(parse_status(CONFLICTED), State::Conflicted);
        assert_eq!(parse_status(CONFLICTED_SHORT), State::Conflicted);
    }

    #[test]
    fn parse_conflicted_wins_over_merge_head() {
        let text = "MERGE_HEAD exists\nYou have unmerged paths.\n";
        assert_eq!(parse_status(text), State::Conflicted);
    }

    #[test]
    fn parse_merging() {
        assert_eq!(parse_status(MERGING), State::Merging);
        assert_eq!(parse_status(MERGING_MERGE_HEAD), State::Merging);
    }

    #[test]
    fn parse_clean() {
        assert_eq!(parse_status(CLEAN), State::Clean);
    }

    #[test]
    fn parse_unknown() {
        assert_eq!(parse_status("On branch main\n"), State::Unknown);
        assert_eq!(parse_status("some unrelated output"), State::Unknown);
    }

    #[test]
    fn abort_command_is_merge_abort() {
        assert_eq!(abort_command(), "git merge --abort");
    }

    #[test]
    fn pre_merge_state_reads_branch() {
        assert_eq!(pre_merge_state(CLEAN), Some("main".to_string()));
        assert_eq!(
            pre_merge_state("On branch feature/login\nnothing else"),
            Some("feature/login".to_string())
        );
    }

    #[test]
    fn pre_merge_state_none_without_branch() {
        assert_eq!(pre_merge_state(""), None);
        assert_eq!(pre_merge_state("HEAD detached at abc123"), None);
        assert_eq!(pre_merge_state("On branch \n"), None);
    }

    #[test]
    fn can_abort_each_state() {
        assert!(can_abort(State::Merging));
        assert!(can_abort(State::Conflicted));
        assert!(!can_abort(State::Clean));
        assert!(!can_abort(State::Unknown));
    }

    #[test]
    fn conflicted_files_sorted_and_unique() {
        assert_eq!(
            conflicted_files(CONFLICTED_SHORT),
            vec!["src/a.rs".to_string(), "src/b.rs".to_string()]
        );
        // The long status spells conflicts as "both modified:"; only the
        // porcelain `UU ` lines are part of the contract.
        assert!(conflicted_files(CONFLICTED).is_empty());
    }

    #[test]
    fn conflicted_files_ignores_other_lines() {
        assert!(conflicted_files(CLEAN).is_empty());
        assert!(conflicted_files(" M src/a.rs\n?? new.txt\n").is_empty());
    }

    #[test]
    fn summary_describes_state() {
        assert_eq!(summary(State::Clean), "working tree clean");
        assert_eq!(summary(State::Merging), "merge in progress");
        assert_eq!(
            summary(State::Conflicted),
            "merge in progress: conflicted file(s)"
        );
        assert_eq!(summary(State::Unknown), "merge state unknown");
    }

    #[test]
    fn empty_input() {
        assert_eq!(parse_status(""), State::Unknown);
        assert_eq!(pre_merge_state(""), None);
        assert!(conflicted_files("").is_empty());
        assert!(!can_abort(parse_status("")));
    }
}
