//! Which fetched release branches contain a known fix.
//!
//! After a fix lands, the release dashboard needs to know which fetched
//! branches already include it. `git branch --contains <commit>` answers that
//! locally, but the dashboard works from a checked-in snapshot of branch
//! heads, one line per branch:
//!
//! ```text
//! origin/release/1.4: abc1234def, 0123456789
//! origin/release/1.5: abc1234def
//! ```
//!
//! Matching is by prefix because users paste short hashes (`abc1234`) while
//! the snapshot stores full ones. Parsing and matching are plain string work,
//! so they are testable without a repository.

use std::collections::BTreeSet;

/// One branch and the commits reachable from its head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    /// Branch name as the snapshot writes it, e.g. `origin/release/1.4`.
    pub name: String,
    /// Full commit hashes, sorted and deduplicated.
    pub commits: Vec<String>,
}

/// Parse the branch snapshot: `name: hash, hash` per line.
///
/// Branches are sorted by name and commits per branch, so the result does not
/// depend on the order git printed them in.
pub fn parse(text: &str) -> Vec<Branch> {
    let mut branches: Vec<Branch> = text.lines().filter_map(parse_line).collect();
    branches.sort_by(|a, b| a.name.cmp(&b.name));
    branches
}

/// Parse one snapshot line; `None` for blank lines and lines without a name.
fn parse_line(line: &str) -> Option<Branch> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    // Split at the first colon only: branch names may contain more of them.
    let (name, rest) = line.split_once(':')?;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    // A BTreeSet both dedupes and orders the hashes in one pass.
    let commits: BTreeSet<&str> = rest
        .split(',')
        .map(str::trim)
        .filter(|commit| !commit.is_empty())
        .collect();
    Some(Branch {
        name: name.to_string(),
        commits: commits.into_iter().map(str::to_string).collect(),
    })
}

/// Names of branches whose commit list includes `commit`.
///
/// Matching is by prefix: `abc1234` finds the stored full hash
/// `abc1234def...`. An empty hash matches nothing, since every hash starts
/// with it and the answer would be meaningless.
pub fn contains(branches: &[Branch], commit: &str) -> Vec<String> {
    if commit.is_empty() {
        return Vec::new();
    }
    let mut names: Vec<String> = branches
        .iter()
        .filter(|branch| branch.commits.iter().any(|hash| hash.starts_with(commit)))
        .map(|branch| branch.name.clone())
        .collect();
    names.sort();
    names
}

/// Branches whose name mentions `release`, sorted by name.
pub fn release_branches(branches: &[Branch]) -> Vec<&Branch> {
    let mut releases: Vec<&Branch> = branches
        .iter()
        .filter(|branch| branch.name.contains("release"))
        .collect();
    releases.sort_by(|a, b| a.name.cmp(&b.name));
    releases
}

/// One-line answer, e.g. `2 branch(es) contain abc1234`.
pub fn summary(branches: &[Branch], commit: &str) -> String {
    format!(
        "{} branch(es) contain {}",
        contains(branches, commit).len(),
        commit
    )
}

/// Commit hashes from `git log` output, in the order git printed them.
///
/// Works for `--format=%H` (hash alone) and `--oneline` (hash then subject):
/// the hash is the first token of each non-blank line.
pub fn parse_log(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(name: &str, commits: &[&str]) -> Branch {
        Branch {
            name: name.to_string(),
            commits: commits.iter().map(|commit| commit.to_string()).collect(),
        }
    }

    const SNAPSHOT: &str = "\
origin/release/1.5: def456789, abc1234def
origin/main: 999999999
origin/release/1.4: abc1234def
";

    #[test]
    fn parse_sorts_branches_and_commits() {
        assert_eq!(
            parse(SNAPSHOT),
            vec![
                branch("origin/main", &["999999999"]),
                branch("origin/release/1.4", &["abc1234def"]),
                branch("origin/release/1.5", &["abc1234def", "def456789"]),
            ]
        );
    }

    #[test]
    fn parse_dedupes_commits_and_skips_noise() {
        let branches = parse(" b: x, x, y \n\n no colon here \n a: \n");
        assert_eq!(
            branches,
            vec![branch("a", &[]), branch("b", &["x", "y"])]
        );
    }

    #[test]
    fn contains_matches_short_hash() {
        let branches = parse(SNAPSHOT);
        assert_eq!(
            contains(&branches, "abc1234"),
            vec!["origin/release/1.4", "origin/release/1.5"]
        );
    }

    #[test]
    fn contains_returns_nothing_for_unknown_hash() {
        let branches = parse(SNAPSHOT);
        assert!(contains(&branches, "deadbeef").is_empty());
        // The query may not be longer than the stored hash.
        assert!(contains(&branches, "abc1234def00").is_empty());
    }

    #[test]
    fn release_branches_filters_and_sorts() {
        let branches = parse(SNAPSHOT);
        let names: Vec<&str> = release_branches(&branches)
            .iter()
            .map(|branch| branch.name.as_str())
            .collect();
        assert_eq!(names, vec!["origin/release/1.4", "origin/release/1.5"]);
    }

    #[test]
    fn summary_counts_matches() {
        let branches = parse(SNAPSHOT);
        assert_eq!(
            summary(&branches, "abc1234"),
            "2 branch(es) contain abc1234"
        );
        assert_eq!(
            summary(&branches, "deadbeef"),
            "0 branch(es) contain deadbeef"
        );
    }

    #[test]
    fn parse_log_keeps_order() {
        let text = "abc1234def fix crash\n\n999999999 add feature\n";
        assert_eq!(parse_log(text), vec!["abc1234def", "999999999"]);
    }

    #[test]
    fn empty_inputs_are_harmless() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n\t\n").is_empty());
        assert!(contains(&[], "abc").is_empty());
        assert!(release_branches(&[]).is_empty());
        assert_eq!(summary(&[], "abc1234"), "0 branch(es) contain abc1234");
        assert!(parse_log("").is_empty());
        assert!(parse_log("\n  \n\t\n").is_empty());
        // An empty prefix would match every hash, so it matches nothing.
        let branches = parse(SNAPSHOT);
        assert!(contains(&branches, "").is_empty());
    }
}
