//! Detached HEAD recovery for the VCS sidebar (catalog RS-675).
//!
//! `git status` names the checkout on its first line:
//!
//! ```text
//! On branch main
//! HEAD detached at abc1234
//! ```
//!
//! A detached HEAD points straight at a commit instead of a branch, so new
//! commits are not reachable from any branch and would be lost by a switch.
//! [`parse`] reads the status text, [`describe`] explains the state, and
//! [`recover_command`] creates a branch that keeps the work. Everything is
//! plain string work, so it is testable without a repository.

/// The checkout HEAD names: a branch, or a bare commit when detached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    /// Checked-out branch, or `None` for a detached HEAD.
    pub branch: Option<String>,
    /// Commit hash (or revision) HEAD points at; empty when unknown.
    pub commit: String,
}

/// Parse `git status` text into the current HEAD.
///
/// `HEAD detached at <rev>` clears the branch, `On branch <name>` sets it, and
/// the first hash-looking token elsewhere supplies the commit. Missing parts
/// stay empty.
pub fn parse(text: &str) -> Head {
    let mut head = Head {
        branch: None,
        commit: String::new(),
    };
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line
            .strip_prefix("HEAD detached at ")
            .or_else(|| line.strip_prefix("HEAD detached from "))
        {
            // Detached means HEAD has no branch; the revision is its identity.
            head.branch = None;
            if let Some(revision) = first_token(rest) {
                head.commit = revision.to_string();
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("On branch ") {
            if let Some(branch) = first_token(rest) {
                head.branch = Some(branch.to_string());
            }
            continue;
        }
        // `git log --oneline` starts with the hash and `git log` writes
        // `commit <hash>`; both are read, and the first one wins.
        if head.commit.is_empty() {
            if let Some(hash) = hash_token(line) {
                head.commit = hash.to_string();
            }
        }
    }
    head
}

/// Whether HEAD points at a commit instead of a branch.
pub fn is_detached(head: &Head) -> bool {
    head.branch.is_none()
}

/// Human-readable state, e.g. `on branch main`.
pub fn describe(head: &Head) -> String {
    match &head.branch {
        Some(branch) => format!("on branch {branch}"),
        None => format!(
            "detached HEAD at {} - commits here are not on a branch",
            commit_label(head)
        ),
    }
}

/// Git command that gets back onto a branch without losing the detached work.
pub fn recover_command(head: &Head) -> String {
    match &head.branch {
        Some(branch) => format!("git switch {branch}"),
        None => {
            // HEAD still names the commit when the status text had no hash.
            let target = if head.commit.is_empty() {
                "HEAD"
            } else {
                head.commit.as_str()
            };
            format!("git switch -c recovered {target}")
        }
    }
}

/// One-line state, e.g. `main at abc1234` or `detached at abc1234`.
pub fn summary(head: &Head) -> String {
    match &head.branch {
        Some(branch) => format!("{branch} at {}", commit_label(head)),
        None => format!("detached at {}", commit_label(head)),
    }
}

/// Commit shown in labels; `unknown` when the text carried no hash.
fn commit_label(head: &Head) -> &str {
    if head.commit.is_empty() {
        "unknown"
    } else {
        head.commit.as_str()
    }
}

/// First whitespace-separated token, if any.
fn first_token(text: &str) -> Option<&str> {
    text.split_whitespace().next()
}

/// Hash token at the start of a log line, or after `commit`.
fn hash_token(line: &str) -> Option<&str> {
    let mut tokens = line.split_whitespace();
    let first = tokens.next()?;
    if is_hash(first) {
        return Some(first);
    }
    // Full `git log` entries read `commit <hash>`.
    if first == "commit" {
        let hash = tokens.next()?;
        if is_hash(hash) {
            return Some(hash);
        }
    }
    None
}

/// Whether a token looks like a git hash.
///
/// Git abbreviates hashes to as few as four hex characters, so anything from
/// four up to a full SHA-1 is accepted; longer prose words still have to be
/// entirely hexadecimal to match.
fn is_hash(token: &str) -> bool {
    (4..=40).contains(&token.len()) && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(branch: Option<&str>, commit: &str) -> Head {
        Head {
            branch: branch.map(str::to_string),
            commit: commit.to_string(),
        }
    }

    #[test]
    fn parse_detached_head() {
        assert_eq!(
            parse("HEAD detached at abc1234\n"),
            head(None, "abc1234")
        );
    }

    #[test]
    fn parse_on_branch_with_hash() {
        let text = "\
On branch main
Your branch is up to date with 'origin/main'.

abc1234 Fix the build
";
        assert_eq!(parse(text), head(Some("main"), "abc1234"));
    }

    #[test]
    fn parse_defaults() {
        assert_eq!(parse(""), head(None, ""));
        assert_eq!(
            parse("nothing to commit, working tree clean\n"),
            head(None, "")
        );
    }

    #[test]
    fn is_detached_reflects_branch() {
        assert!(is_detached(&head(None, "abc1234")));
        assert!(!is_detached(&head(Some("main"), "abc1234")));
    }

    #[test]
    fn describe_detached_and_branch() {
        assert_eq!(
            describe(&head(None, "abc1234")),
            "detached HEAD at abc1234 - commits here are not on a branch"
        );
        assert_eq!(describe(&head(Some("main"), "abc1234")), "on branch main");
    }

    #[test]
    fn recover_detached_and_branch() {
        assert_eq!(
            recover_command(&head(None, "abc1234")),
            "git switch -c recovered abc1234"
        );
        assert_eq!(
            recover_command(&head(Some("main"), "abc1234")),
            "git switch main"
        );
    }

    #[test]
    fn summary_detached_and_branch() {
        assert_eq!(summary(&head(None, "abc1234")), "detached at abc1234");
        assert_eq!(summary(&head(Some("main"), "abc1234")), "main at abc1234");
    }

    #[test]
    fn empty_text_is_unknown() {
        let head = parse("");
        assert_eq!(head.branch, None);
        assert_eq!(head.commit, "");
        assert!(is_detached(&head));
        assert_eq!(
            describe(&head),
            "detached HEAD at unknown - commits here are not on a branch"
        );
        assert_eq!(recover_command(&head), "git switch -c recovered HEAD");
        assert_eq!(summary(&head), "detached at unknown");
    }
}
