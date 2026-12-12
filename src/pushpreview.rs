//! Push preview: what would leave this branch, shown before `git push`.
//!
//! The preview is plain data. `git status` supplies the branch header with its
//! ahead/behind counts, `git log` supplies the outgoing subjects, and the
//! module turns both into the summary lines and the push command the tool
//! window shows. Parsing never panics on malformed input; unusable lines are
//! skipped or reported as unknown.

/// One outgoing branch with the commits that are not on the remote yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outgoing {
    pub branch: String,
    pub remote: String,
    pub commits: Vec<String>,
    pub ahead: usize,
    pub behind: usize,
}

/// Parse the counts from a `git status` branch line.
///
/// Accepts `## main...origin/main [ahead 2, behind 1]`, either count alone,
/// `[gone]`, or no bracket at all (up to date). Returns `None` when the line
/// is not a branch header, so callers can tell "no upstream info" apart from
/// "not a status line".
pub fn parse_ahead_behind(line: &str) -> Option<(usize, usize)> {
    let rest = line.strip_prefix("## ")?;
    // A branch header always names something; a bare marker is malformed.
    if rest.trim().is_empty() {
        return None;
    }

    // Without a bracket the branch is in sync (or has no upstream counts).
    let Some(open) = rest.find('[') else {
        return Some((0, 0));
    };
    // An unterminated bracket carries no usable numbers either.
    let Some(close) = rest[open..].find(']').map(|offset| open + offset) else {
        return Some((0, 0));
    };

    let mut ahead = 0;
    let mut behind = 0;
    for part in rest[open + 1..close].split(',') {
        let part = part.trim();
        // Unknown markers such as `gone` or `initial pull` simply contribute
        // nothing; a bad number is treated the same way instead of failing.
        if let Some(value) = part.strip_prefix("ahead ") {
            ahead = value.trim().parse().unwrap_or(0);
        } else if let Some(value) = part.strip_prefix("behind ") {
            behind = value.trim().parse().unwrap_or(0);
        }
    }

    Some((ahead, behind))
}

/// Build the preview model from already gathered git output.
pub fn outgoing(
    branch: &str,
    remote: &str,
    commits: &[String],
    ahead: usize,
    behind: usize,
) -> Outgoing {
    Outgoing {
        branch: branch.to_string(),
        remote: remote.to_string(),
        commits: commits.to_vec(),
        ahead,
        behind,
    }
}

/// The push that would publish this branch.
///
/// Force uses `--force-with-lease` rather than plain `--force`: it refuses to
/// overwrite commits someone else pushed in the meantime.
pub fn push_command(outgoing: &Outgoing, force: bool) -> String {
    if force {
        format!(
            "git push --force-with-lease {} {}",
            outgoing.remote, outgoing.branch
        )
    } else {
        format!("git push {} {}", outgoing.remote, outgoing.branch)
    }
}

/// True when the remote has commits this branch does not: push alone is not
/// enough, the branch needs a pull (or rebase) first.
pub fn needs_pull(outgoing: &Outgoing) -> bool {
    outgoing.behind > 0
}

/// One-line headline for the preview header.
pub fn summary(outgoing: &Outgoing) -> String {
    format!(
        "{} -> {}/{}: {} commit(s) to push, {} behind",
        outgoing.branch, outgoing.remote, outgoing.branch, outgoing.ahead, outgoing.behind
    )
}

/// Subject lines from `git log --oneline`, in log order, hash stripped.
///
/// Only lines that start with a hex object name are kept, so separators or
/// decorations in the log text cannot turn into fake commits.
pub fn commit_subjects(log: &str) -> Vec<String> {
    log.lines().filter_map(commit_subject).collect()
}

fn commit_subject(line: &str) -> Option<String> {
    let (hash, subject) = line.split_once(' ')?;
    if hash.is_empty() || !hash.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    let subject = subject.trim();
    if subject.is_empty() {
        None
    } else {
        Some(subject.to_string())
    }
}

/// Rows for the preview list: the summary, then each commit indented.
pub fn display(outgoing: &Outgoing) -> Vec<String> {
    let mut rows = Vec::with_capacity(outgoing.commits.len() + 1);
    rows.push(summary(outgoing));
    for commit in &outgoing.commits {
        rows.push(format!("  {commit}"));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview() -> Outgoing {
        outgoing(
            "main",
            "origin",
            &["Fix parser".to_string(), "Add tests".to_string()],
            2,
            1,
        )
    }

    #[test]
    fn parse_ahead_and_behind() {
        assert_eq!(
            parse_ahead_behind("## main...origin/main [ahead 2, behind 1]"),
            Some((2, 1))
        );
    }

    #[test]
    fn parse_ahead_only() {
        assert_eq!(
            parse_ahead_behind("## main...origin/main [ahead 2]"),
            Some((2, 0))
        );
    }

    #[test]
    fn parse_behind_only() {
        assert_eq!(
            parse_ahead_behind("## main...origin/main [behind 1]"),
            Some((0, 1))
        );
    }

    #[test]
    fn parse_no_bracket() {
        assert_eq!(parse_ahead_behind("## main...origin/main"), Some((0, 0)));
        assert_eq!(parse_ahead_behind("## main"), Some((0, 0)));
    }

    #[test]
    fn parse_non_status_is_none() {
        assert_eq!(parse_ahead_behind(""), None);
        assert_eq!(parse_ahead_behind("M src/main.rs"), None);
        assert_eq!(parse_ahead_behind("##"), None);
        assert_eq!(parse_ahead_behind("## "), None);
    }

    #[test]
    fn outgoing_fields() {
        let preview = preview();

        assert_eq!(preview.branch, "main");
        assert_eq!(preview.remote, "origin");
        assert_eq!(preview.commits, vec!["Fix parser", "Add tests"]);
        assert_eq!(preview.ahead, 2);
        assert_eq!(preview.behind, 1);
    }

    #[test]
    fn push_command_plain() {
        assert_eq!(push_command(&preview(), false), "git push origin main");
    }

    #[test]
    fn push_command_force_uses_lease() {
        assert_eq!(
            push_command(&preview(), true),
            "git push --force-with-lease origin main"
        );
    }

    #[test]
    fn needs_pull_when_behind() {
        assert!(needs_pull(&preview()));
    }

    #[test]
    fn no_pull_when_not_behind() {
        let preview = outgoing("main", "origin", &[], 2, 0);

        assert!(!needs_pull(&preview));
    }

    #[test]
    fn summary_line() {
        assert_eq!(
            summary(&preview()),
            "main -> origin/main: 2 commit(s) to push, 1 behind"
        );
    }

    #[test]
    fn commit_subjects_from_log() {
        let log = "abc123 Fix parser\ndef456 Add tests\n\nnot a commit line\n789abc Trim input\n";

        assert_eq!(
            commit_subjects(log),
            vec!["Fix parser", "Add tests", "Trim input"]
        );
    }

    #[test]
    fn display_summary_then_indented_commits() {
        assert_eq!(
            display(&preview()),
            vec![
                "main -> origin/main: 2 commit(s) to push, 1 behind",
                "  Fix parser",
                "  Add tests",
            ]
        );
    }
}
