//! Local branch renaming for the VCS sidebar.
//!
//! `git branch -m <old> <new>` renames a branch without touching its commits:
//! the branch keeps pointing at the same tip, so the checked-out commit and the
//! working tree stay exactly where they were. The helpers here build that
//! command, reject names git itself would refuse, read `git branch -v`
//! listings, and pick a free name when the wanted one is already taken.

use std::collections::BTreeMap;

/// Characters git forbids anywhere in a ref name.
const FORBIDDEN: &[char] = &['~', '^', ':', '?', '*', '[', '\\'];

/// The git command that renames `old` to `new`.
pub fn command(old: &str, new: &str) -> String {
    format!("git branch -m {old} {new}")
}

/// Check `name` against git's ref-name rules.
///
/// Returns the first broken rule as an error so the rename dialog can show it
/// next to the input instead of letting git fail later.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("branch name is empty".to_string());
    }
    // `git branch -m -foo` would read -foo as an option, not a branch.
    if name.starts_with('-') {
        return Err(format!("invalid branch name {name:?}: starts with '-'"));
    }
    // Whitespace cannot be quoted away: git refs never contain it.
    if name.chars().any(char::is_whitespace) {
        return Err(format!("invalid branch name {name:?}: contains whitespace"));
    }
    if let Some(bad) = name.chars().find(|c| FORBIDDEN.contains(c)) {
        return Err(format!("invalid branch name {name:?}: contains {bad:?}"));
    }
    // `..` and `@{` are revision-range and reflog syntax, not name text.
    if name.contains("..") {
        return Err(format!("invalid branch name {name:?}: contains \"..\""));
    }
    if name.contains("@{") {
        return Err(format!("invalid branch name {name:?}: contains \"@{{"));
    }
    // A trailing slash would make the ref look like a directory; `.lock` is
    // reserved for git's own lock files.
    if name.ends_with('/') {
        return Err(format!("invalid branch name {name:?}: ends with '/'"));
    }
    if name.ends_with(".lock") {
        return Err(format!("invalid branch name {name:?}: ends with \".lock\""));
    }
    Ok(())
}

/// Parse `git branch -v` output into `(branch, head)` pairs sorted by branch.
pub fn parse(text: &str) -> Vec<(String, String)> {
    // BTreeMap gives sort-by-branch order and drops duplicate listings
    // (worktrees, remotes) in one pass; the first listing wins.
    let mut by_name: BTreeMap<String, String> = BTreeMap::new();
    for line in text.lines() {
        let Some((branch, head)) = parse_line(line) else {
            continue;
        };
        by_name.entry(branch).or_insert(head);
    }
    by_name.into_iter().collect()
}

/// Parse one listing line; `None` for blank lines.
fn parse_line(line: &str) -> Option<(String, String)> {
    let body = line.trim_start();
    // The marker column (`*` current, `+` other worktree) is one ASCII
    // character glued to the name, so slicing one byte is safe.
    let body = match body.chars().next() {
        Some('*') | Some('+') => body[1..].trim_start(),
        _ => body,
    };
    let mut parts = body.split_whitespace();
    let branch = parts.next()?;
    // Plain `git branch` has no commit column; keep the branch with an empty
    // head rather than losing its name. The subject of -v is not part of the
    // model and is ignored.
    let head = parts.next().unwrap_or("");
    Some((branch.to_string(), head.to_string()))
}

/// True when the branch still points at the same commit after the rename.
///
/// A rename moves the ref, not the commit, so an unchanged head is the proof
/// that the working tree did not move either.
pub fn same_commit(before_head: &str, after_head: &str) -> bool {
    before_head == after_head
}

/// First free branch name: `base` itself, or `base-2`, `base-3`, ... if taken.
pub fn suggest(existing: &[String], base: &str) -> String {
    if !existing.iter().any(|name| name == base) {
        return base.to_string();
    }
    // Start at 2: `base` already reads as the first attempt, so `base-1`
    // would only add confusion.
    let mut n = 2;
    loop {
        let candidate = format!("{base}-{n}");
        if !existing.iter().any(|name| name == &candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// One-line description of the rename, e.g. `main -> trunk (same commit)`.
pub fn summary(old: &str, new: &str) -> String {
    format!("{old} -> {new} (same commit)")
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTING: &str = "\
* main abc123
  feature def456
";

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn command_renames_old_to_new() {
        assert_eq!(command("main", "trunk"), "git branch -m main trunk");
    }

    #[test]
    fn validate_accepts_normal_names() {
        assert_eq!(validate_name("main"), Ok(()));
        assert_eq!(validate_name("feature/login"), Ok(()));
        assert_eq!(validate_name("release-2.1"), Ok(()));
    }

    #[test]
    fn validate_rejects_git_ref_violations() {
        for bad in [
            "",
            "has space",
            "a..b",
            "-dash",
            "tilde~",
            "caret^",
            "colon:",
            "question?",
            "star*",
            "bracket[",
            "back\\slash",
            "trail/",
            "name.lock",
            "at@{",
        ] {
            assert!(validate_name(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn parse_two_branches_sorted() {
        assert_eq!(
            parse(LISTING),
            vec![
                ("feature".to_string(), "def456".to_string()),
                ("main".to_string(), "abc123".to_string()),
            ]
        );
    }

    #[test]
    fn same_commit_tracks_head() {
        assert!(same_commit("abc123", "abc123"));
        assert!(!same_commit("abc123", "def456"));
    }

    #[test]
    fn suggest_returns_base_when_free() {
        assert_eq!(suggest(&names(&["main"]), "feature"), "feature");
        assert_eq!(suggest(&[], "feature"), "feature");
    }

    #[test]
    fn suggest_skips_taken_names() {
        assert_eq!(suggest(&names(&["feature"]), "feature"), "feature-2");
        assert_eq!(
            suggest(&names(&["feature", "feature-2"]), "feature"),
            "feature-3"
        );
    }

    #[test]
    fn summary_names_both_sides() {
        assert_eq!(summary("main", "trunk"), "main -> trunk (same commit)");
    }

    #[test]
    fn empty_text_parses_to_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n\t\n").is_empty());
    }
}
