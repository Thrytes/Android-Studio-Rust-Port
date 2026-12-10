//! Branches panel model for the VCS sidebar.
//!
//! `git branch -a` prints one entry per line: a marker column (`*` for the
//! current branch, `+` for a branch checked out in another worktree, a space
//! otherwise) followed by the branch name. Remote branches are listed under
//! `remotes/`, and `remotes/<remote>/HEAD` is a symbolic pointer rendered as
//! `HEAD -> origin/main`; it points at a branch instead of being one, so it
//! is skipped. Parsing is plain string work so the panel can be tested
//! without a repository.

/// One entry of the branches panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    /// Display name; a `remotes/` prefix is already stripped.
    pub name: String,
    /// True for the branch git marks with `*`.
    pub current: bool,
    /// True when the branch lives under `remotes/`.
    pub remote: bool,
}

/// Prefix git uses to list remote-tracking branches.
const REMOTE_PREFIX: &str = "remotes/";

/// Parse `git branch -a` output into panel entries.
pub fn parse(text: &str) -> Vec<Branch> {
    text.lines().filter_map(parse_line).collect()
}

/// Parse one output line; `None` for blank lines and symbolic HEAD entries.
fn parse_line(line: &str) -> Option<Branch> {
    let body = line.trim_start();
    // A marker is one character glued to the name (`* main`); the space-only
    // form has no marker at all, so inspect the first character directly.
    let (marker, rest) = match body.chars().next() {
        Some(marker @ ('*' | '+')) => (Some(marker), &body[marker.len_utf8()..]),
        _ => (None, body),
    };
    let name = rest.trim();
    if name.is_empty() {
        return None;
    }
    // `remotes/origin/HEAD -> origin/main` is a pointer, not a branch.
    if name.contains(" -> ") {
        return None;
    }
    let (name, remote) = match name.strip_prefix(REMOTE_PREFIX) {
        Some(stripped) => (stripped, true),
        None => (name, false),
    };
    Some(Branch {
        name: name.to_string(),
        // `+` means checked out in another worktree, which the panel shows as
        // not current: only the `*` branch is the one in this checkout.
        current: marker == Some('*'),
        remote,
    })
}

/// Name of the current branch, when git marked one.
pub fn current(branches: &[Branch]) -> Option<&str> {
    branches
        .iter()
        .find(|branch| branch.current)
        .map(|branch| branch.name.as_str())
}

/// Local branches, in listing order.
pub fn local(branches: &[Branch]) -> Vec<&Branch> {
    branches.iter().filter(|branch| !branch.remote).collect()
}

/// Remote-tracking branches, in listing order.
pub fn remote(branches: &[Branch]) -> Vec<&Branch> {
    branches.iter().filter(|branch| branch.remote).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(name: &str, current: bool, remote: bool) -> Branch {
        Branch {
            name: name.to_string(),
            current,
            remote,
        }
    }

    const MIXED: &str = "\
* main
  feature/x
+ hotfix
  remotes/origin/main
  remotes/origin/HEAD -> origin/main
  remotes/upstream/dev
";

    #[test]
    fn mixed_output_keeps_every_real_branch() {
        let branches = parse(MIXED);
        assert_eq!(
            branches,
            vec![
                branch("main", true, false),
                branch("feature/x", false, false),
                branch("hotfix", false, false),
                branch("origin/main", false, true),
                branch("upstream/dev", false, true),
            ]
        );
    }

    #[test]
    fn remote_prefix_is_stripped() {
        let branches = parse("  remotes/origin/main\n");
        assert_eq!(branches, vec![branch("origin/main", false, true)]);
        assert!(!branches[0].name.starts_with(REMOTE_PREFIX));
    }

    #[test]
    fn head_arrow_is_skipped() {
        let branches = parse("  remotes/origin/HEAD -> origin/main\n");
        assert!(branches.is_empty());
    }

    #[test]
    fn worktree_marker_is_kept_but_not_current() {
        let branches = parse("+ hotfix\n");
        assert_eq!(branches, vec![branch("hotfix", false, false)]);
        assert_eq!(current(&branches), None);
    }

    #[test]
    fn current_returns_marked_branch() {
        let branches = parse(MIXED);
        assert_eq!(current(&branches), Some("main"));
        assert_eq!(current(&parse("  feature/x\n")), None);
        assert_eq!(current(&[]), None);
    }

    #[test]
    fn local_and_remote_filters_split_branches() {
        let branches = parse(MIXED);
        let locals: Vec<&str> = local(&branches).iter().map(|b| b.name.as_str()).collect();
        let remotes: Vec<&str> = remote(&branches).iter().map(|b| b.name.as_str()).collect();
        assert_eq!(locals, vec!["main", "feature/x", "hotfix"]);
        assert_eq!(remotes, vec!["origin/main", "upstream/dev"]);
    }

    #[test]
    fn empty_input_yields_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n\t\n").is_empty());
        assert_eq!(current(&[]), None);
        assert!(local(&[]).is_empty());
        assert!(remote(&[]).is_empty());
    }
}
