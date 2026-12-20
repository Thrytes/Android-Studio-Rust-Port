//! Cherry-picking one commit onto the current branch (RS-308).
//!
//! A cherry-pick replays the change of a chosen commit on top of HEAD:
//!
//! ```text
//! git cherry-pick abc1234
//! ```
//!
//! When the change does not apply, git stops with conflicted paths and keeps
//! the sequencer state. [`parse_conflict`] reads those paths out of git's
//! output, and [`abort_command`] / [`continue_command`] are the two ways out.
//! Abort restores the pre-pick state, so local work is not lost; [`summary`]
//! is the one-line result for the VCS window.

use std::collections::BTreeSet;

/// Command that applies `commit`; with `no_commit` the change is only staged.
pub fn command(commit: &str, no_commit: bool) -> String {
    let commit = commit.trim();
    // A blank revision would make git fail or open its own picker; returning
    // an empty command lets the caller skip the run instead.
    if commit.is_empty() {
        return String::new();
    }

    if no_commit {
        format!("git cherry-pick --no-commit {commit}")
    } else {
        format!("git cherry-pick {commit}")
    }
}

/// Conflicted paths named by cherry-pick, status or diff output.
///
/// Accepts the porcelain unmerged codes (`UU`, `AA`, `DU`, `UD`, `AU`, `UA`,
/// `DD`), git's `CONFLICT (...)` lines and the long status labels such as
/// `both modified:`. The result is sorted and free of duplicates.
pub fn parse_conflict(output: &str) -> Vec<String> {
    let mut files = BTreeSet::new();
    for line in output.lines() {
        if let Some(path) = porcelain_path(line)
            .or_else(|| conflict_line_path(line))
            .or_else(|| status_label_path(line))
        {
            files.insert(path);
        }
    }
    files.into_iter().collect()
}

/// Path from a porcelain unmerged line such as `UU src/a.rs`.
fn porcelain_path(line: &str) -> Option<String> {
    let mut chars = line.chars();
    let x = chars.next()?;
    let y = chars.next()?;

    // Only unmerged combinations matter; a plain modification is not a
    // conflict. `U` on either side covers UU, DU, UD, AU and UA.
    let unmerged = x == 'U' || y == 'U' || (x == 'A' && y == 'A') || (x == 'D' && y == 'D');
    if !unmerged {
        return None;
    }

    // The format is exactly XY, one space, then the path.
    let path = chars.as_str().strip_prefix(' ')?.trim();
    if path.is_empty() {
        return None;
    }
    Some(clean_path(path))
}

/// Path from `CONFLICT (content): Merge conflict in src/a.rs`.
fn conflict_line_path(line: &str) -> Option<String> {
    let rest = line.trim_start().strip_prefix("CONFLICT (")?;
    let (_, rest) = rest.split_once("): ")?;

    let path = match rest.strip_prefix("Merge conflict in ") {
        Some(path) => path.trim(),
        // Modify/delete and rename forms start the sentence with the path:
        // `src/b.rs deleted in HEAD and modified in abc1234`.
        None => rest.split_whitespace().next()?,
    };
    if path.is_empty() {
        return None;
    }
    Some(clean_path(path))
}

/// Long `git status` labels that mark an unmerged path.
const STATUS_LABELS: [&str; 7] = [
    "both modified:",
    "both added:",
    "both deleted:",
    "added by us:",
    "added by them:",
    "deleted by us:",
    "deleted by them:",
];

/// Path from a long status line such as `\tboth modified:   src/a.rs`.
fn status_label_path(line: &str) -> Option<String> {
    let line = line.trim_start();
    for label in STATUS_LABELS {
        if let Some(path) = line.strip_prefix(label) {
            let path = path.trim();
            if !path.is_empty() {
                return Some(clean_path(path));
            }
        }
    }
    None
}

/// Trim a path and remove git's surrounding quotes, if any.
fn clean_path(text: &str) -> String {
    let text = text.trim();
    let Some(inner) = text
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
    else {
        return text.to_string();
    };

    // Porcelain quotes paths with C escapes; the common ones are enough for
    // display, and unknown escapes keep their character instead of vanishing.
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// Command that cancels the pick and restores the pre-pick state.
pub fn abort_command() -> &'static str {
    "git cherry-pick --abort"
}

/// Command that resumes the pick once the conflicts are resolved and staged.
pub fn continue_command() -> &'static str {
    "git cherry-pick --continue"
}

/// What abort preserves, for the recovery hint in the UI.
///
/// `git cherry-pick --abort` returns to the state before the pick. Changes
/// that were stashed beforehand stay in the stash; without a stash,
/// uncommitted changes outside the picked files remain in the worktree.
pub fn keeps_local_work(stash_before: bool) -> &'static str {
    if stash_before {
        "worktree preserved: abort restores the pre-pick state and your changes stay in the stash"
    } else {
        "worktree preserved: abort restores the pre-pick state and keeps uncommitted changes"
    }
}

/// One-line result, e.g. `cherry-pick abc1234: 2 conflict(s): a.rs, b.rs`.
pub fn summary(commit: &str, conflicts: &[String]) -> String {
    let commit = commit.trim();
    // An empty revision still needs a readable label in the status line.
    let label = if commit.is_empty() {
        "(no commit)"
    } else {
        commit
    };

    if conflicts.is_empty() {
        format!("cherry-pick {label}: no conflicts")
    } else {
        format!(
            "cherry-pick {label}: {} conflict(s): {}",
            conflicts.len(),
            conflicts.join(", ")
        )
    }
}

/// State of one cherry-pick driven from the VCS window.
///
/// The module never runs Git itself: the window runs a command and hands the
/// captured output plus the exit status to [`Session::record`]. The session
/// then knows whether the sequencer is waiting for Continue or Abort.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    /// Revision being picked, exactly as the user typed it.
    pub commit: String,
    /// Conflicted paths git reported; resolved ones are removed.
    pub conflicts: Vec<String>,
    /// True while git's sequencer waits for continue or abort.
    pub in_progress: bool,
    /// Last captured output, one entry per line, for the window.
    pub output: Vec<String>,
}

impl Session {
    /// Start a pick of `commit`; a blank revision starts nothing.
    pub fn new(commit: &str) -> Option<Session> {
        let commit = commit.trim();
        if commit.is_empty() {
            return None;
        }
        Some(Session {
            commit: commit.to_string(),
            ..Session::default()
        })
    }

    /// The command the window should run for this session.
    pub fn pick_command(&self) -> String {
        command(&self.commit, false)
    }

    /// Record git's output after a run. `success` is the exit status.
    ///
    /// A failed pick with conflicts leaves the sequencer in progress; a
    /// failure without conflicts (bad revision, dirty tree) does not.
    pub fn record(&mut self, output: &str, success: bool) {
        self.output = output.lines().map(|line| line.to_string()).collect();
        self.conflicts = parse_conflict(output);
        self.in_progress = !success && !self.conflicts.is_empty();
    }

    /// Mark one conflicted path as resolved. Returns whether it was listed.
    pub fn resolve(&mut self, path: &str) -> bool {
        let before = self.conflicts.len();
        self.conflicts.retain(|conflict| conflict != path);
        self.conflicts.len() != before
    }

    /// Continue is safe only once every reported conflict is resolved.
    pub fn can_continue(&self) -> bool {
        self.in_progress && self.conflicts.is_empty()
    }

    /// Abort is available while the sequencer runs.
    pub fn can_abort(&self) -> bool {
        self.in_progress
    }

    /// Recovery hint for the window, from [`keeps_local_work`].
    pub fn abort_hint(&self) -> &'static str {
        keeps_local_work(false)
    }

    /// Clear the sequencer state after a successful abort or continue.
    pub fn finish(&mut self) {
        self.in_progress = false;
        self.conflicts.clear();
    }

    /// State plus [`summary`] for the window header.
    pub fn status_line(&self) -> String {
        let state = if self.in_progress {
            "in progress"
        } else if self.output.is_empty() {
            "ready"
        } else {
            "finished"
        };
        format!("{state} - {}", summary(&self.commit, &self.conflicts))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[&str]) -> Vec<String> {
        list.iter().map(|file| file.to_string()).collect()
    }

    const CONFLICT_OUTPUT: &str = "\
Auto-merging src/a.rs
CONFLICT (content): Merge conflict in src/a.rs
CONFLICT (modify/delete): src/b.rs deleted in HEAD and modified in abc1234. Version abc1234 of src/b.rs left in tree.
error: could not apply abc1234... Add the parser
hint: after resolving the conflicts, mark the corrected paths
";

    const STATUS: &str = "\
On branch main
You are currently cherry-picking commit abc1234.
  (fix conflicts and run \"git cherry-pick --continue\")
  (use \"git cherry-pick --abort\" to cancel the cherry-pick operation)

Unmerged paths:
  (use \"git add <file>...\" to mark resolution)
\tboth modified:   src/a.rs
\tdeleted by us:   src/c.rs
";

    #[test]
    fn command_plain() {
        assert_eq!(command("abc1234", false), "git cherry-pick abc1234");
    }

    #[test]
    fn command_no_commit_trims_revision() {
        assert_eq!(
            command(" abc1234 ", true),
            "git cherry-pick --no-commit abc1234"
        );
    }

    #[test]
    fn command_blank_commit_is_empty() {
        assert_eq!(command("", false), "");
        assert_eq!(command("   ", true), "");
    }

    #[test]
    fn parse_conflict_from_messages() {
        assert_eq!(
            parse_conflict(CONFLICT_OUTPUT),
            files(&["src/a.rs", "src/b.rs"])
        );
    }

    #[test]
    fn parse_conflict_from_status_labels() {
        assert_eq!(
            parse_conflict(STATUS),
            files(&["src/a.rs", "src/c.rs"])
        );
    }

    #[test]
    fn parse_conflict_from_porcelain() {
        let output = "UU src/a.rs\nAA src/b.rs\nDU src/c.rs\n M plain.rs\n?? new.rs\n";

        assert_eq!(
            parse_conflict(output),
            files(&["src/a.rs", "src/b.rs", "src/c.rs"])
        );
    }

    #[test]
    fn parse_conflict_sorted_and_unique() {
        let output = "UU src/b.rs\nCONFLICT (content): Merge conflict in src/b.rs\nUU src/a.rs\n";

        assert_eq!(parse_conflict(output), files(&["src/a.rs", "src/b.rs"]));
    }

    #[test]
    fn parse_conflict_ignores_non_conflict_lines() {
        assert!(parse_conflict("").is_empty());
        assert!(parse_conflict(
            " M src/a.rs\n?? new.rs\nerror: could not apply abc1234\n"
        )
        .is_empty());
    }

    #[test]
    fn parse_conflict_unquotes_porcelain_paths() {
        assert_eq!(
            parse_conflict("UU \"src/my file.rs\"\n"),
            files(&["src/my file.rs"])
        );
    }

    #[test]
    fn abort_and_continue_commands() {
        assert_eq!(abort_command(), "git cherry-pick --abort");
        assert_eq!(continue_command(), "git cherry-pick --continue");
    }

    #[test]
    fn keeps_local_work_mentions_preservation() {
        assert!(keeps_local_work(false).contains("preserved"));
        assert!(keeps_local_work(true).contains("stash"));
        assert_ne!(keeps_local_work(true), keeps_local_work(false));
    }

    #[test]
    fn summary_clean_and_conflicted() {
        assert_eq!(summary("abc1234", &[]), "cherry-pick abc1234: no conflicts");
        assert_eq!(
            summary("abc1234", &files(&["src/a.rs", "src/b.rs"])),
            "cherry-pick abc1234: 2 conflict(s): src/a.rs, src/b.rs"
        );
    }

    #[test]
    fn summary_empty_commit_label() {
        assert_eq!(summary("  ", &[]), "cherry-pick (no commit): no conflicts");
    }

    #[test]
    fn session_starts_from_a_trimmed_commit_and_rejects_blank() {
        assert!(Session::new("  ").is_none());
        let session = Session::new(" abc1234 ").unwrap();
        assert_eq!(session.commit, "abc1234");
        assert_eq!(session.pick_command(), "git cherry-pick abc1234");
        assert_eq!(
            session.status_line(),
            "ready - cherry-pick abc1234: no conflicts"
        );
    }

    #[test]
    fn session_records_a_clean_pick() {
        let mut session = Session::new("abc1234").unwrap();
        session.record(
            "[main def5678] Add the parser\n 1 file changed, 2 insertions(+)\n",
            true,
        );
        assert!(session.conflicts.is_empty());
        assert!(!session.in_progress);
        assert_eq!(session.output.len(), 2);
        assert_eq!(
            session.status_line(),
            "finished - cherry-pick abc1234: no conflicts"
        );
    }

    #[test]
    fn session_records_conflicts_and_blocks_continue() {
        let mut session = Session::new("abc1234").unwrap();
        session.record(CONFLICT_OUTPUT, false);
        assert_eq!(session.conflicts, files(&["src/a.rs", "src/b.rs"]));
        assert!(session.in_progress);
        assert!(session.can_abort());
        assert!(!session.can_continue());
        assert!(session.abort_hint().contains("preserved"));
    }

    #[test]
    fn session_resolves_paths_one_by_one() {
        let mut session = Session::new("abc1234").unwrap();
        session.record(CONFLICT_OUTPUT, false);
        assert!(session.resolve("src/a.rs"));
        assert!(!session.resolve("src/a.rs"));
        assert!(!session.can_continue());
        assert!(session.resolve("src/b.rs"));
        assert!(session.can_continue());
    }

    #[test]
    fn session_failure_without_conflicts_is_not_in_progress() {
        let mut session = Session::new("badrev").unwrap();
        session.record("fatal: bad revision 'badrev'\n", false);
        assert!(!session.in_progress);
        assert!(!session.can_abort());
    }

    #[test]
    fn session_finish_clears_the_sequencer_state() {
        let mut session = Session::new("abc1234").unwrap();
        session.record(CONFLICT_OUTPUT, false);
        session.finish();
        assert!(!session.in_progress);
        assert!(session.conflicts.is_empty());
        assert_eq!(session.commit, "abc1234");
    }
}
