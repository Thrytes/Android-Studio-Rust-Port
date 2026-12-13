//! Create a maintenance branch from a tag.
//!
//! `git switch -c <branch> <tag>` accepts the tag name, but the branch should
//! start at the commit the tag ultimately points at. An annotated tag is an
//! object that points at another object - usually a commit, sometimes another
//! tag - so the target has to be peeled first; a lightweight tag already holds
//! the commit hash. The helpers here parse a tag listing, peel it, build the
//! switch command, validate the branch name and describe the result.
//! Everything is plain string work so it is testable without a repository.

use std::collections::BTreeMap;

/// Characters git forbids anywhere in a ref name.
const FORBIDDEN: &[char] = &['~', '^', ':', '?', '*', '[', '\\'];

/// One tag listing entry: the ref name and the object hash it points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    /// Tag name, e.g. `v1.2`.
    pub name: String,
    /// Object hash stored in the tag ref; for an annotated tag this is the
    /// tag object, not the commit.
    pub target: String,
}

/// Parse `v1.2 abc1234` lines from a tag listing, sorted by tag name.
pub fn parse_tags(text: &str) -> Vec<Tag> {
    // Why: a BTreeMap both sorts the result and drops duplicate listings
    // (the same tag may be reported for several refs); the first listing wins.
    let mut by_name: BTreeMap<String, String> = BTreeMap::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(name), Some(target)) = (parts.next(), parts.next()) else {
            // Blank line or a truncated listing without a hash.
            continue;
        };
        by_name
            .entry(name.to_string())
            .or_insert_with(|| target.to_string());
    }
    by_name
        .into_iter()
        .map(|(name, target)| Tag { name, target })
        .collect()
}

/// Follow a tag object to the commit it ultimately points at.
///
/// `tag_objects` holds `(object, points_at)` pairs for annotated tags. A
/// lightweight tag has no entry, so its target is already the commit and is
/// returned unchanged. A cycle (corrupt or hand-made objects) stops at the
/// first repeated hash instead of looping forever.
pub fn peel(tag: &Tag, tag_objects: &[(String, String)]) -> String {
    let mut current = tag.target.clone();
    // Why: tag chains are short, so a Vec of visited hashes is cheaper than a
    // HashSet allocation and keeps the membership check obvious.
    let mut seen: Vec<String> = Vec::new();
    loop {
        if seen.iter().any(|hash| hash == &current) {
            // A cycle has no commit at its end; return the repeated hash so
            // the caller gets a deterministic answer instead of a hang.
            return current;
        }
        seen.push(current.clone());
        match tag_objects.iter().find(|(object, _)| object == &current) {
            Some((_, next)) => current = next.clone(),
            None => return current,
        }
    }
}

/// The git command that starts `branch` at `commit`.
pub fn command(branch: &str, commit: &str) -> String {
    format!("git switch -c {branch} {commit}")
}

/// Check `name` against git's branch-name rules.
///
/// Mirrors `git check-ref-format --branch`, returning the first broken rule so
/// the dialog can show it next to the input instead of letting git fail later.
pub fn validate_branch(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("branch name is empty".to_string());
    }
    // `git switch -c -foo` would read -foo as an option, not a branch.
    if name.starts_with('-') {
        return Err(format!("invalid branch name {name:?}: starts with '-'"));
    }
    // Why: control characters cannot appear in a ref at all, and whitespace
    // cannot be quoted away on the command line.
    if name.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(format!(
            "invalid branch name {name:?}: contains whitespace or control characters"
        ));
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
    if name == "@" {
        return Err("invalid branch name \"@\": reserved".to_string());
    }
    // Why: each slash-separated component becomes a path element under
    // .git/refs, so empty components (`//`, trailing `/`) and dot-prefixed
    // ones are refused by git; `.lock` is reserved for its lock files.
    for part in name.split('/') {
        if part.is_empty() || part.starts_with('.') {
            return Err(format!(
                "invalid branch name {name:?}: empty or dot-prefixed path component"
            ));
        }
        if part.ends_with(".lock") {
            return Err(format!("invalid branch name {name:?}: ends with \".lock\""));
        }
    }
    if name.ends_with('.') {
        return Err(format!("invalid branch name {name:?}: ends with '.'"));
    }
    Ok(())
}

/// One-line description for the branch dialog:
/// `maintenance-1.2 from v1.2 (abc1234)`.
pub fn summary(branch: &str, tag: &Tag) -> String {
    format!("{branch} from {} ({})", tag.name, tag.target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(name: &str, target: &str) -> Tag {
        Tag {
            name: name.to_string(),
            target: target.to_string(),
        }
    }

    fn objects(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(object, next)| (object.to_string(), next.to_string()))
            .collect()
    }

    const TAGS: &str = "\
v1.2 abc1234
v1.1 def5678
";

    #[test]
    fn parse_two_tags_sorted() {
        assert_eq!(
            parse_tags(TAGS),
            vec![tag("v1.1", "def5678"), tag("v1.2", "abc1234")]
        );
    }

    #[test]
    fn peel_annotated_tag_follows_to_commit() {
        let tag = tag("v1.2", "tagobject1");
        let tag_objects = objects(&[("tagobject1", "commitabc")]);
        assert_eq!(peel(&tag, &tag_objects), "commitabc");
    }

    #[test]
    fn peel_annotated_chain_follows_every_hop() {
        // A tag of a tag: object -> object -> commit.
        let tag = tag("v1.2", "tagobject1");
        let tag_objects = objects(&[("tagobject1", "tagobject2"), ("tagobject2", "commitabc")]);
        assert_eq!(peel(&tag, &tag_objects), "commitabc");
    }

    #[test]
    fn peel_lightweight_tag_returns_target() {
        let tag = tag("v1.2", "abc1234");
        assert_eq!(peel(&tag, &[]), "abc1234");
    }

    #[test]
    fn peel_cycle_terminates() {
        let tag = tag("v1.2", "aaa");
        let tag_objects = objects(&[("aaa", "bbb"), ("bbb", "aaa")]);
        // The first repeated hash is the cycle entry.
        assert_eq!(peel(&tag, &tag_objects), "aaa");
    }

    #[test]
    fn command_switches_to_new_branch() {
        assert_eq!(
            command("maintenance-1.2", "abc1234"),
            "git switch -c maintenance-1.2 abc1234"
        );
    }

    #[test]
    fn validate_accepts_normal_branch_names() {
        for name in ["maintenance-1.2", "main", "feature/login", "release/2.1"] {
            assert_eq!(validate_branch(name), Ok(()), "{name:?} should be valid");
        }
    }

    #[test]
    fn validate_rejects_git_ref_violations() {
        for bad in [
            "",
            "has space",
            "a\tb",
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
            "a//b",
            "name.lock",
            "at@{",
            ".hidden",
            "ends.",
            "@",
        ] {
            assert!(
                validate_branch(bad).is_err(),
                "{bad:?} should be rejected"
            );
        }
    }

    #[test]
    fn summary_names_branch_tag_and_commit() {
        assert_eq!(
            summary("maintenance-1.2", &tag("v1.2", "abc1234")),
            "maintenance-1.2 from v1.2 (abc1234)"
        );
    }

    #[test]
    fn empty_text_parses_to_nothing() {
        assert!(parse_tags("").is_empty());
        assert!(parse_tags("\n  \n\t\n").is_empty());
    }
}
