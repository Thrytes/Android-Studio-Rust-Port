//! Branch reset to a revision for the VCS sidebar (catalog RS-668).
//!
//! `git reset <target>` moves the branch tip to `target` and then decides how
//! much of the index and working tree to carry along:
//!
//! | mode  | HEAD   | index | working tree |
//! |-------|--------|-------|--------------|
//! | soft  | target | kept  | kept         |
//! | mixed | target | reset | kept         |
//! | hard  | target | reset | reset        |
//!
//! [`plan`] produces the command for a mode, [`expected`] the state the
//! repository should be in afterwards, and [`verify`] compares the two field
//! by field, so a reset on a disposable repository can be checked with HEAD,
//! index and working tree inspected separately instead of trusting one
//! aggregate `git status` line.

/// A repository snapshot: branch tip plus the files staged and modified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoState {
    /// Commit the branch points at.
    pub head: String,
    /// Files staged in the index.
    pub index: Vec<String>,
    /// Files modified in the working tree.
    pub worktree: Vec<String>,
}

/// Git command that performs `mode` against `target`, or nothing when unknown.
pub fn plan(mode: &str, target: &str) -> Vec<String> {
    // Branch names and hashes cannot contain whitespace, so no quoting needed.
    let command = match mode {
        "soft" => format!("git reset --soft {target}"),
        // Mixed is git's default reset: the flag is omitted on purpose.
        "mixed" => format!("git reset {target}"),
        "hard" => format!("git reset --hard {target}"),
        // An unknown mode is a caller bug; planning nothing is safer than
        // guessing a reset that could discard work.
        _ => return Vec::new(),
    };
    vec![command]
}

/// State after resetting `original` to `target_head` with `mode`.
///
/// The lists model files *changed* against HEAD: `index` is staged files and
/// `worktree` is modified files. That is why a mixed reset leaves `index`
/// empty: the index now matches the target commit, while the working tree is
/// untouched and its edits simply become unstaged. An unknown mode plans
/// nothing, so the original state is returned unchanged.
pub fn expected(original: &RepoState, target_head: &str, mode: &str) -> RepoState {
    match mode {
        "soft" => RepoState {
            head: target_head.to_string(),
            // --soft only moves the branch pointer; staged and modified files
            // stay exactly as they were.
            index: original.index.clone(),
            worktree: original.worktree.clone(),
        },
        "mixed" => RepoState {
            head: target_head.to_string(),
            // --mixed rewrites the index to the target commit, so nothing is
            // staged any more, but it never touches the working tree.
            index: Vec::new(),
            worktree: original.worktree.clone(),
        },
        "hard" => RepoState {
            head: target_head.to_string(),
            // --hard also overwrites the working tree: local edits are gone,
            // so both the index and the working tree end up clean.
            index: Vec::new(),
            worktree: Vec::new(),
        },
        _ => original.clone(),
    }
}

/// Differences between the observed and expected state, sorted.
///
/// File lists are compared as multisets: a checkout does not care in which
/// order git happens to print the paths.
pub fn verify(actual: &RepoState, expected: &RepoState) -> Vec<String> {
    let mut problems = Vec::new();
    if actual.head != expected.head {
        problems.push(format!("head: {} != {}", actual.head, expected.head));
    }
    if !same_files(&actual.index, &expected.index) {
        // Counts are what the UI shows; the exact paths are already a diff.
        problems.push(format!(
            "index: {} vs {} file(s)",
            actual.index.len(),
            expected.index.len()
        ));
    }
    if !same_files(&actual.worktree, &expected.worktree) {
        problems.push(format!(
            "worktree: {} vs {} file(s)",
            actual.worktree.len(),
            expected.worktree.len()
        ));
    }
    // Keep the report stable: HEAD, index, worktree regardless of check order.
    problems.sort();
    problems
}

/// One-line state description, e.g. `head abc1234, 2 staged, 1 modified`.
pub fn summary(state: &RepoState) -> String {
    // An empty head means nothing is checked out yet; HEAD is the name git
    // itself uses in that case.
    let head = if state.head.is_empty() {
        "HEAD"
    } else {
        state.head.as_str()
    };
    format!(
        "head {head}, {} staged, {} modified",
        state.index.len(),
        state.worktree.len()
    )
}

/// Whether two file lists hold the same paths with the same multiplicity.
fn same_files(a: &[String], b: &[String]) -> bool {
    sorted(a) == sorted(b)
}

/// Borrowed, sorted copy used for order-insensitive list comparison.
fn sorted(files: &[String]) -> Vec<&str> {
    let mut sorted: Vec<&str> = files.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    sorted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[&str]) -> Vec<String> {
        list.iter().map(|file| file.to_string()).collect()
    }

    fn state(head: &str, index: &[&str], worktree: &[&str]) -> RepoState {
        RepoState {
            head: head.to_string(),
            index: files(index),
            worktree: files(worktree),
        }
    }

    #[test]
    fn plan_each_mode_and_unknown() {
        assert_eq!(
            plan("soft", "abc1234"),
            vec!["git reset --soft abc1234".to_string()]
        );
        assert_eq!(
            plan("mixed", "abc1234"),
            vec!["git reset abc1234".to_string()]
        );
        assert_eq!(
            plan("hard", "abc1234"),
            vec!["git reset --hard abc1234".to_string()]
        );
        assert!(plan("keep", "abc1234").is_empty());
    }

    #[test]
    fn expected_soft_only_moves_head() {
        let original = state("1111111", &["staged.kt"], &["edited.kt"]);
        assert_eq!(
            expected(&original, "2222222", "soft"),
            state("2222222", &["staged.kt"], &["edited.kt"])
        );
    }

    #[test]
    fn expected_mixed_clears_index_keeps_worktree() {
        let original = state("1111111", &["staged.kt"], &["edited.kt"]);
        assert_eq!(
            expected(&original, "2222222", "mixed"),
            state("2222222", &[], &["edited.kt"])
        );
    }

    #[test]
    fn expected_hard_clears_index_and_worktree() {
        let original = state("1111111", &["staged.kt"], &["edited.kt"]);
        assert_eq!(
            expected(&original, "2222222", "hard"),
            state("2222222", &[], &[])
        );
    }

    #[test]
    fn verify_ok_is_empty() {
        let actual = state("abc1234", &["a.kt", "b.kt"], &["c.kt"]);
        let wanted = state("abc1234", &["b.kt", "a.kt"], &["c.kt"]);
        assert!(verify(&actual, &wanted).is_empty());
    }

    #[test]
    fn verify_reports_head_mismatch() {
        assert_eq!(
            verify(&state("abc1234", &[], &[]), &state("def5678", &[], &[])),
            vec!["head: abc1234 != def5678".to_string()]
        );
    }

    #[test]
    fn verify_reports_index_mismatch() {
        assert_eq!(
            verify(
                &state("abc1234", &["a.kt", "b.kt"], &[]),
                &state("abc1234", &[], &[])
            ),
            vec!["index: 2 vs 0 file(s)".to_string()]
        );
    }

    #[test]
    fn summary_counts_staged_and_modified() {
        assert_eq!(
            summary(&state("abc1234", &["a.kt", "b.kt"], &["c.kt"])),
            "head abc1234, 2 staged, 1 modified"
        );
    }

    #[test]
    fn empty_state_is_clean_and_named_head() {
        let empty = RepoState {
            head: String::new(),
            index: Vec::new(),
            worktree: Vec::new(),
        };
        assert_eq!(summary(&empty), "head HEAD, 0 staged, 0 modified");
        assert!(verify(&empty, &expected(&empty, "", "mixed")).is_empty());
    }
}
