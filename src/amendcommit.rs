//! Edit the previous commit (RS-687).
//!
//! Amending rewrites the tip commit in place: the parent never moves, but the
//! tree (staged changes folded in) and the message can change. That is exactly
//! what makes amend safe for a local, unpushed tip and dangerous after a push,
//! so the helpers here model the before/after commit pair and let the caller
//! verify the parent stayed fixed before anything is rewritten.

/// A local commit as the amend dialog knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    /// Commit hash (`abc123`).
    pub hash: String,
    /// Parent commit hash; must not change across an amend.
    pub parent: String,
    /// Tree hash of the commit's snapshot.
    pub tree: String,
    /// Commit message.
    pub message: String,
}

/// Parse `abc123 parent=def456 tree=111aaa msg="Fix bug"`.
///
/// The first token is the hash; everything after it is `key=value` fields.
/// Values may be double quoted (so a message can contain spaces), with `\"`
/// and `\\` escapes. Unknown keys are ignored. Returns `None` when no hash is
/// present, because a commit without an identity cannot be amended.
pub fn parse(text: &str) -> Option<Commit> {
    let text = text.trim();
    let hash_end = text.find(char::is_whitespace).unwrap_or(text.len());
    let hash = &text[..hash_end];
    if hash.is_empty() {
        return None;
    }

    let mut parent = String::new();
    let mut tree = String::new();
    let mut message = String::new();
    let mut rest = text[hash_end..].trim_start();

    while !rest.is_empty() {
        let Some((key, after)) = rest.split_once('=') else {
            break;
        };
        let key = key.trim();
        let after = after.trim_start();
        let (value, remaining) = if let Some(quoted) = after.strip_prefix('"') {
            read_quoted(quoted)
        } else {
            let end = after.find(char::is_whitespace).unwrap_or(after.len());
            (after[..end].to_string(), &after[end..])
        };
        match key {
            "parent" => parent = value,
            "tree" => tree = value,
            "msg" => message = value,
            _ => {}
        }
        rest = remaining.trim_start();
    }

    Some(Commit {
        hash: hash.to_string(),
        parent,
        tree,
        message,
    })
}

/// Read a quoted field value, honoring backslash escapes.
///
/// Returns the unescaped value and the text after the closing quote. An
/// unterminated quote consumes the rest, so a truncated line still parses.
fn read_quoted(rest: &str) -> (String, &str) {
    let mut value = String::new();
    let mut chars = rest.char_indices();
    while let Some((i, ch)) = chars.next() {
        match ch {
            '\\' => {
                if let Some((_, escaped)) = chars.next() {
                    value.push(escaped);
                }
            }
            '"' => return (value, &rest[i + 1..]),
            _ => value.push(ch),
        }
    }
    (value, "")
}

/// Amend a commit: replace tree and/or message when given.
///
/// The parent is copied unchanged, and the hash gains an `+amended` suffix so
/// the result is distinguishable from the original in the UI. `None` leaves
/// that field alone.
pub fn amend(commit: &Commit, new_tree: Option<&str>, new_message: Option<&str>) -> Commit {
    Commit {
        hash: format!("{}+amended", commit.hash),
        parent: commit.parent.clone(),
        tree: new_tree.map(str::to_string).unwrap_or_else(|| commit.tree.clone()),
        message: new_message
            .map(str::to_string)
            .unwrap_or_else(|| commit.message.clone()),
    }
}

/// True when the amend kept the same parent.
///
/// This is the invariant that makes amend a rewrite of the tip rather than a
/// rebase of history.
pub fn parent_fixed(before: &Commit, after: &Commit) -> bool {
    before.parent == after.parent
}

/// Which fields an amend changed: `"tree"` and/or `"message"`, sorted.
pub fn changed(before: &Commit, after: &Commit) -> Vec<String> {
    let mut fields = Vec::new();
    if before.tree != after.tree {
        fields.push("tree".to_string());
    }
    if before.message != after.message {
        fields.push("message".to_string());
    }
    fields.sort();
    fields
}

/// Build `git commit --amend -m "<message>"`.
///
/// The message is double quoted, so quote and backslash are escaped; every
/// other character is passed through unchanged.
pub fn command(message: &str) -> String {
    let mut escaped = String::with_capacity(message.len());
    for ch in message.chars() {
        // Why: these are the only characters that can break out of the
        // double-quoted argument.
        if ch == '\\' || ch == '"' {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    format!("git commit --amend -m \"{}\"", escaped)
}

/// Arguments for a shell-free `git commit --amend`.
pub fn args(message: &str) -> Vec<String> {
    vec![
        "commit".to_string(),
        "--amend".to_string(),
        "-m".to_string(),
        message.to_string(),
    ]
}

/// Whether the tip is local only, so amending does not rewrite published
/// history. `ahead` is the count of commits not on the upstream.
pub fn is_local_only(ahead: usize) -> bool {
    ahead > 0
}

/// One-line warning for the dialog.
pub fn warning(ahead: usize) -> &'static str {
    if is_local_only(ahead) {
        "tip is local only: amending is safe"
    } else {
        "tip is already pushed: amending rewrites published history"
    }
}

/// A checked amend: the before/after pair, the changed fields and the command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub before: Commit,
    pub after: Commit,
    pub changed: Vec<String>,
    pub command: String,
}

/// Plan an amend of the tip.
///
/// The parent must stay fixed and at least one of tree or message must
/// change; otherwise there is nothing to rewrite and the plan is refused.
pub fn plan(
    before: &Commit,
    new_tree: Option<&str>,
    new_message: Option<&str>,
) -> Result<Plan, String> {
    let after = amend(before, new_tree, new_message);
    if !parent_fixed(before, &after) {
        return Err("the amend would move the parent".to_string());
    }
    let changed = changed(before, &after);
    if changed.is_empty() {
        return Err("nothing to amend: tree and message are unchanged".to_string());
    }
    let message = new_message.unwrap_or(&before.message);
    Ok(Plan {
        before: before.clone(),
        after,
        changed,
        command: command(message),
    })
}

/// One-line summary for the commit list: `abc123 (parent def456): Fix bug`.
pub fn summary(commit: &Commit) -> String {
    format!(
        "{} (parent {}): {}",
        commit.hash, commit.parent, commit.message
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(hash: &str, parent: &str, tree: &str, message: &str) -> Commit {
        Commit {
            hash: hash.to_string(),
            parent: parent.to_string(),
            tree: tree.to_string(),
            message: message.to_string(),
        }
    }

    const LINE: &str = "abc123 parent=def456 tree=111aaa msg=\"Fix bug\"";

    #[test]
    fn parse_full_line() {
        assert_eq!(
            parse(LINE),
            Some(commit("abc123", "def456", "111aaa", "Fix bug"))
        );
    }

    #[test]
    fn parse_minimal_and_empty() {
        // No hash means nothing to amend.
        assert_eq!(parse(""), None);
        assert_eq!(parse("   \n\t "), None);
        // A bare hash is a commit with no recorded fields yet.
        assert_eq!(
            parse("abc123"),
            Some(commit("abc123", "", "", ""))
        );
    }

    #[test]
    fn parse_quoted_message_with_escapes() {
        assert_eq!(
            parse("abc123 parent=def456 msg=\"say \\\"hi\\\" \\\\ bye\""),
            Some(commit("abc123", "def456", "", "say \"hi\" \\ bye"))
        );
    }

    #[test]
    fn amend_tree() {
        let before = commit("abc123", "def456", "111aaa", "Fix bug");
        let after = amend(&before, Some("222bbb"), None);
        assert_eq!(after.tree, "222bbb");
        assert_eq!(after.message, "Fix bug");
        assert_eq!(after.hash, "abc123+amended");
        assert_eq!(after.parent, "def456");
    }

    #[test]
    fn amend_message() {
        let before = commit("abc123", "def456", "111aaa", "Fix bug");
        let after = amend(&before, None, Some("Fix crash"));
        assert_eq!(after.tree, "111aaa");
        assert_eq!(after.message, "Fix crash");
    }

    #[test]
    fn amend_both() {
        let before = commit("abc123", "def456", "111aaa", "Fix bug");
        let after = amend(&before, Some("222bbb"), Some("Fix crash"));
        assert_eq!(
            after,
            commit("abc123+amended", "def456", "222bbb", "Fix crash")
        );
    }

    #[test]
    fn parent_fixed_true_and_false() {
        let before = commit("abc123", "def456", "111aaa", "Fix bug");
        assert!(parent_fixed(&before, &amend(&before, Some("222bbb"), None)));

        let mut rebased = amend(&before, None, Some("Fix crash"));
        rebased.parent = "999zzz".to_string();
        assert!(!parent_fixed(&before, &rebased));
    }

    #[test]
    fn changed_lists_fields_sorted() {
        let before = commit("abc123", "def456", "111aaa", "Fix bug");
        assert!(changed(&before, &amend(&before, None, None)).is_empty());
        assert_eq!(
            changed(&before, &amend(&before, Some("222bbb"), None)),
            vec!["tree".to_string()]
        );
        assert_eq!(
            changed(&before, &amend(&before, None, Some("Fix crash"))),
            vec!["message".to_string()]
        );
        assert_eq!(
            changed(&before, &amend(&before, Some("222bbb"), Some("Fix crash"))),
            vec!["message".to_string(), "tree".to_string()]
        );
    }

    #[test]
    fn command_is_amend_with_message() {
        assert_eq!(
            command("Fix bug"),
            "git commit --amend -m \"Fix bug\""
        );
        assert_eq!(
            command("say \"hi\""),
            "git commit --amend -m \"say \\\"hi\\\"\""
        );
    }

    #[test]
    fn summary_shows_parent_and_message() {
        assert_eq!(
            summary(&commit("abc123", "def456", "111aaa", "Fix bug")),
            "abc123 (parent def456): Fix bug"
        );
    }

    #[test]
    fn args_amend_without_quoting() {
        assert_eq!(
            args("say \"hi\""),
            vec!["commit", "--amend", "-m", "say \"hi\""]
        );
    }

    #[test]
    fn local_only_decides_the_warning() {
        assert!(is_local_only(1));
        assert!(!is_local_only(0));
        assert!(warning(2).contains("safe"));
        assert!(warning(0).contains("published"));
    }

    #[test]
    fn plan_amends_the_message_and_keeps_the_parent() {
        let before = commit("abc123", "def456", "111aaa", "Fix bug");
        let plan = plan(&before, None, Some("Fix crash")).unwrap();
        assert_eq!(plan.changed, vec!["message".to_string()]);
        assert_eq!(plan.after.parent, before.parent);
        assert_eq!(plan.after.message, "Fix crash");
        assert_eq!(plan.command, "git commit --amend -m \"Fix crash\"");
    }

    #[test]
    fn plan_amends_the_tree_only() {
        let before = commit("abc123", "def456", "111aaa", "Fix bug");
        let plan = plan(&before, Some("222bbb"), None).unwrap();
        assert_eq!(plan.changed, vec!["tree".to_string()]);
        // The message is unchanged, so the command repeats it.
        assert_eq!(plan.command, "git commit --amend -m \"Fix bug\"");
    }

    #[test]
    fn plan_refuses_when_nothing_changes() {
        let before = commit("abc123", "def456", "111aaa", "Fix bug");
        let err = plan(&before, None, None).unwrap_err();
        assert!(err.contains("nothing to amend"));
    }
}
