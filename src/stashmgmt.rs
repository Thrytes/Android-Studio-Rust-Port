//! Stash management for the VCS tool window.
//!
//! `git stash list` prints one entry per stash:
//!
//! ```text
//! stash@{0}: WIP on main: abc123 message
//! stash@{1}: On feature: my message (untracked)
//! ```
//!
//! [`parse`] turns that listing into the small model the window renders, and
//! the command helpers cover creating a stash (including untracked files),
//! applying one, and recovering one on the branch it came from.

/// One entry from `git stash list`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stash {
    /// Numeric part of `stash@{N}`.
    pub index: usize,
    /// Message after the branch, without the `(untracked)` marker.
    pub message: String,
    /// Branch the stash was created on.
    pub branch: String,
    /// Whether the stash includes untracked files.
    pub untracked: bool,
}

/// Parse `git stash list` output, newest entry first by descending index.
pub fn parse(text: &str) -> Vec<Stash> {
    let mut stashes: Vec<Stash> = text.lines().filter_map(parse_line).collect();
    // The catalog orders entries by descending index, so sort once here
    // instead of making every caller repeat it.
    stashes.sort_by(|left, right| right.index.cmp(&left.index));
    stashes
}

/// Parse one listing line; `None` for blank or malformed lines.
fn parse_line(line: &str) -> Option<Stash> {
    let line = line.trim();
    let rest = line.strip_prefix("stash@{")?;
    let (index, rest) = rest.split_once('}')?;
    let index = index.parse().ok()?;
    let rest = rest.strip_prefix(':')?.trim_start();

    // Both listing forms put the branch before the first colon and the
    // message after it. A commit hash may prefix the WIP message; it stays
    // there because there is no separate commit field in the model.
    let (branch, message) = if let Some(rest) = rest.strip_prefix("WIP on ") {
        rest.split_once(':')?
    } else {
        rest.strip_prefix("On ")?.split_once(':')?
    };

    let branch = branch.trim();
    if branch.is_empty() {
        return None;
    }

    let message = message.trim();
    let (message, untracked) = match message.strip_suffix("(untracked)") {
        Some(message) => (message.trim_end(), true),
        None => (message, false),
    };

    Some(Stash {
        index,
        message: message.to_string(),
        branch: branch.to_string(),
        untracked,
    })
}

/// Command that creates a stash, optionally including untracked files.
pub fn create_command(message: &str, untracked: bool) -> String {
    // Without -u, untracked files stay in the working tree and are easy to
    // lose when the stash is recovered somewhere else.
    if untracked {
        format!("git stash push -u -m \"{message}\"")
    } else {
        format!("git stash push -m \"{message}\"")
    }
}

/// Commands that recover a stash, checking out its branch first if needed.
pub fn recover_plan(stash: &Stash, current_branch: &str) -> Vec<String> {
    let mut plan = Vec::new();
    // A stash belongs to the branch it was made on. Switching first keeps the
    // pop from applying against unrelated files.
    if stash.branch != current_branch {
        plan.push(format!("git checkout {}", stash.branch));
    }
    plan.push(format!("git stash pop {}", stash_ref(stash.index)));
    plan
}

/// Command that applies a stash while keeping it in the stash list.
pub fn apply_command(index: usize) -> String {
    format!("git stash apply {}", stash_ref(index))
}

/// One-line count for the tool window, e.g. `3 stash(es), 1 with untracked file(s)`.
pub fn summary(stashes: &[Stash]) -> String {
    let untracked = stashes.iter().filter(|stash| stash.untracked).count();
    format!(
        "{} stash(es), {untracked} with untracked file(s)",
        stashes.len()
    )
}

/// Git's `stash@{N}` spelling for an index.
fn stash_ref(index: usize) -> String {
    format!("stash@{{{index}}}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stash(index: usize, message: &str, branch: &str, untracked: bool) -> Stash {
        Stash {
            index,
            message: message.to_string(),
            branch: branch.to_string(),
            untracked,
        }
    }

    #[test]
    fn parse_two_newest_first() {
        let parsed = parse(
            "stash@{0}: WIP on main: abc123 message\n\
             stash@{1}: On feature: my message (untracked)\n",
        );

        assert_eq!(
            parsed,
            vec![
                stash(1, "my message", "feature", true),
                stash(0, "abc123 message", "main", false),
            ]
        );
    }

    #[test]
    fn parse_untracked_marker() {
        let parsed = parse("stash@{2}: On bugfix: keep marker out of message (untracked)\n");

        assert_eq!(
            parsed,
            vec![stash(2, "keep marker out of message", "bugfix", true)]
        );
    }

    #[test]
    fn create_command_with_untracked() {
        assert_eq!(
            create_command("wip", true),
            "git stash push -u -m \"wip\""
        );
    }

    #[test]
    fn create_command_without_untracked() {
        assert_eq!(create_command("wip", false), "git stash push -m \"wip\"");
    }

    #[test]
    fn recover_same_branch() {
        let entry = stash(2, "wip", "feature", false);

        assert_eq!(
            recover_plan(&entry, "feature"),
            vec!["git stash pop stash@{2}"]
        );
    }

    #[test]
    fn recover_different_branch() {
        let entry = stash(2, "wip", "feature", false);

        assert_eq!(
            recover_plan(&entry, "main"),
            vec!["git checkout feature", "git stash pop stash@{2}"]
        );
    }

    #[test]
    fn apply_command_uses_index() {
        assert_eq!(apply_command(4), "git stash apply stash@{4}");
    }

    #[test]
    fn summary_counts_untracked() {
        let stashes = vec![
            stash(0, "newest", "main", true),
            stash(1, "middle", "main", false),
            stash(2, "oldest", "main", false),
        ];

        assert_eq!(summary(&stashes), "3 stash(es), 1 with untracked file(s)");
    }

    #[test]
    fn empty_listing_and_summary() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 stash(es), 0 with untracked file(s)");
    }
}
