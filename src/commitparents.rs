//! Commit parent handling for the parity port.
//!
//! A commit line looks like `abc123 parents=def456,111aaa tree=222bbb`.
//! Parents are optional so root commits keep the same line format.

/// A commit with its parent hashes and tree hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub parents: Vec<String>,
    pub tree: String,
}

/// Parse commit lines, sorted by hash.
///
/// Sorting here keeps callers deterministic without making each of them
/// sort again, which matches how the parity catalog compares output.
pub fn parse(text: &str) -> Vec<Commit> {
    let mut commits: Vec<Commit> = text.lines().filter_map(parse_line).collect();
    commits.sort_by(|a, b| a.hash.cmp(&b.hash));
    commits
}

fn parse_line(line: &str) -> Option<Commit> {
    let mut fields = line.split_whitespace();
    let hash = fields.next()?.to_string();
    let mut parents = Vec::new();
    let mut tree = None;

    for field in fields {
        if let Some(value) = field.strip_prefix("parents=") {
            // Empty entries are ignored so a trailing comma stays harmless.
            parents = value
                .split(',')
                .filter(|parent| !parent.is_empty())
                .map(str::to_string)
                .collect();
        } else if let Some(value) = field.strip_prefix("tree=") {
            tree = Some(value.to_string());
        }
    }

    Some(Commit {
        hash,
        parents,
        tree: tree?,
    })
}

/// Resolve the parents of `hash` to commits present in `commits`.
///
/// Missing parents are skipped because a slice may hold only part of the
/// history, and callers still want to open the parents that exist.
pub fn parent_commits<'a>(commits: &'a [Commit], hash: &str) -> Vec<&'a Commit> {
    let Some(commit) = commits.iter().find(|commit| commit.hash == hash) else {
        return Vec::new();
    };

    commit
        .parents
        .iter()
        .filter_map(|parent| commits.iter().find(|commit| &commit.hash == parent))
        .collect()
}

/// Whether the resolved parents of `hash` have different trees.
///
/// Zero or one resolved parent cannot differ, so only a real merge with at
/// least two known parents is compared.
pub fn trees_differ(commits: &[Commit], hash: &str) -> bool {
    let parents = parent_commits(commits, hash);
    let Some(first) = parents.first() else {
        return false;
    };

    parents.iter().any(|parent| parent.tree != first.tree)
}

/// A merge commit has two or more parents.
pub fn is_merge(commit: &Commit) -> bool {
    commit.parents.len() >= 2
}

/// Human-readable counts used by the parity output checks.
pub fn summary(commits: &[Commit]) -> String {
    let merges = commits.iter().filter(|commit| is_merge(commit)).count();
    format!("{} commit(s), {} merge(s)", commits.len(), merges)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Commit> {
        parse(
            "abc123 parents=def456,111aaa tree=tree1\n\
             def456 tree=tree2\n\
             111aaa tree=tree3",
        )
    }

    #[test]
    fn parses_two_commits_sorted_by_hash() {
        let commits = parse("bbb222 tree=tree2\naaa111 parents=bbb222 tree=tree1");

        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].hash, "aaa111");
        assert_eq!(commits[0].parents, vec!["bbb222"]);
        assert_eq!(commits[0].tree, "tree1");
        assert_eq!(commits[1].hash, "bbb222");
        assert!(commits[1].parents.is_empty());
    }

    #[test]
    fn parses_commit_without_parents() {
        let commits = parse("abc123 tree=222bbb");

        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].hash, "abc123");
        assert!(commits[0].parents.is_empty());
        assert_eq!(commits[0].tree, "222bbb");
    }

    #[test]
    fn resolves_parent_commits() {
        let commits = sample();
        let parents = parent_commits(&commits, "abc123");

        let hashes: Vec<&str> = parents.iter().map(|commit| commit.hash.as_str()).collect();
        assert_eq!(hashes, vec!["def456", "111aaa"]);
    }

    #[test]
    fn skips_unknown_parent() {
        let commits = parse("abc123 parents=missing,def456 tree=tree1\ndef456 tree=tree2");
        let parents = parent_commits(&commits, "abc123");

        assert_eq!(parents.len(), 1);
        assert_eq!(parents[0].hash, "def456");
    }

    #[test]
    fn trees_differ_for_merge_with_different_trees() {
        assert!(trees_differ(&sample(), "abc123"));
    }

    #[test]
    fn trees_do_not_differ_for_same_tree_or_single_parent() {
        let same = parse(
            "abc123 parents=def456,111aaa tree=tree1\n\
             def456 tree=tree1\n\
             111aaa tree=tree1",
        );
        let single = parse("abc123 parents=def456 tree=tree1\ndef456 tree=tree2");

        assert!(!trees_differ(&same, "abc123"));
        assert!(!trees_differ(&single, "abc123"));
        assert!(!trees_differ(&single, "def456"));
    }

    #[test]
    fn detects_merge_commits() {
        let commits = sample();
        let merge = commits.iter().find(|commit| commit.hash == "abc123").unwrap();
        let plain = commits.iter().find(|commit| commit.hash == "def456").unwrap();

        assert!(is_merge(merge));
        assert!(!is_merge(plain));
    }

    #[test]
    fn summarizes_commits_and_merges() {
        let commits = parse(
            "abc123 parents=def456,111aaa tree=tree1\n\
             def456 tree=tree2\n\
             111aaa tree=tree3",
        );

        assert_eq!(summary(&commits), "3 commit(s), 1 merge(s)");
    }

    #[test]
    fn handles_empty_input() {
        let commits = parse("");

        assert!(commits.is_empty());
        assert!(!trees_differ(&commits, "abc123"));
        assert_eq!(summary(&commits), "0 commit(s), 0 merge(s)");
    }
}
