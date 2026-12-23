//! Prune stale remote branches: drop deleted remote-tracking refs, keep locals.
//!
//! `git fetch --prune` deletes remote-tracking refs under `refs/remotes/`
//! whose branch no longer exists on the remote. It never touches
//! `refs/heads/`, so a local branch with the same short name survives.
//! The listing fed to [`parse`] is one ref per line, with git's `gone`
//! marker on refs whose upstream was deleted:
//!
//! ```text
//! origin/main
//! origin/feature-x gone
//! ```
//!
//! Parsing is plain string work so the model can be tested without a
//! repository.

use std::collections::BTreeMap;

/// One remote-tracking branch as listed before pruning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteBranch {
    /// Full remote-tracking name, e.g. `origin/feature-x`.
    pub name: String,
    /// False when git marks the ref `gone` (the remote branch was deleted).
    pub exists_remotely: bool,
}

/// Parse a remote-tracking branch listing into entries sorted by name.
///
/// A `gone` token anywhere after the name marks the ref as deleted on the
/// remote; every other line is a live ref. Duplicate names keep the last
/// line, matching the final state of the listing.
pub fn parse(text: &str) -> Vec<RemoteBranch> {
    let mut by_name: BTreeMap<String, bool> = BTreeMap::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(name) = parts.next() else {
            continue;
        };
        // `gone` is git's marker for a ref whose upstream branch was deleted.
        let exists_remotely = !parts.any(|part| part == "gone");
        by_name.insert(name.to_string(), exists_remotely);
    }
    by_name
        .into_iter()
        .map(|(name, exists_remotely)| RemoteBranch {
            name,
            exists_remotely,
        })
        .collect()
}

/// Names of branches that no longer exist on the remote, sorted.
///
/// These are exactly the remote-tracking refs `git fetch --prune` removes.
pub fn stale(branches: &[RemoteBranch]) -> Vec<String> {
    let mut names: Vec<String> = branches
        .iter()
        .filter(|branch| !branch.exists_remotely)
        .map(|branch| branch.name.clone())
        .collect();
    // The input need not be sorted (callers may build it by hand).
    names.sort();
    names
}

/// Command that prunes stale remote-tracking refs.
///
/// `--dry-run` lists what would be pruned without deleting anything, which
/// is what the preview action uses.
pub fn command(dry_run: bool) -> String {
    if dry_run {
        "git fetch --prune --dry-run".to_string()
    } else {
        "git fetch --prune".to_string()
    }
}

/// Whether pruning leaves every local branch in place.
///
/// Always true: prune deletes only `refs/remotes/<remote>/<branch>`.
/// A local branch is `refs/heads/<branch>`, a different ref namespace, so
/// even a local branch sharing the short name of a stale remote survives.
/// The arguments are accepted so the caller can pass the overlap it is
/// worried about and get the same documented answer.
pub fn keeps_local(stale_branches: &[String], local_branches: &[String]) -> bool {
    // Nothing in either list changes the fact that only remote-tracking refs
    // are pruned; consume the arguments to make that explicit.
    let _ = (stale_branches, local_branches);
    true
}

/// One-line result for the prune notification: `4 branch(es), 1 stale`.
pub fn summary(branches: &[RemoteBranch]) -> String {
    format!(
        "{} branch(es), {} stale",
        branches.len(),
        stale(branches).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(name: &str, exists_remotely: bool) -> RemoteBranch {
        RemoteBranch {
            name: name.to_string(),
            exists_remotely,
        }
    }

    #[test]
    fn parse_marks_gone_and_existing_branches() {
        let branches = parse("origin/main\norigin/feature-x gone\n");
        assert_eq!(
            branches,
            vec![
                remote("origin/feature-x", false),
                remote("origin/main", true),
            ]
        );
    }

    #[test]
    fn parse_sorts_names_regardless_of_input_order() {
        let branches = parse("origin/zeta\norigin/alpha\norigin/beta gone\n");
        let names: Vec<&str> = branches.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, vec!["origin/alpha", "origin/beta", "origin/zeta"]);
    }

    #[test]
    fn stale_lists_only_missing_remote_branches() {
        let branches = vec![
            remote("origin/main", true),
            remote("origin/feature-x", false),
            remote("upstream/dev", false),
        ];
        assert_eq!(stale(&branches), vec!["origin/feature-x", "upstream/dev"]);
    }

    #[test]
    fn pruning_keeps_local_branches() {
        let stale_branches = vec!["origin/feature-x".to_string()];
        let local_branches = vec!["feature-x".to_string(), "main".to_string()];
        assert!(keeps_local(&stale_branches, &local_branches));
        assert!(keeps_local(&[], &[]));
    }

    #[test]
    fn command_has_dry_run_variant() {
        assert_eq!(command(false), "git fetch --prune");
        assert_eq!(command(true), "git fetch --prune --dry-run");
    }

    #[test]
    fn summary_counts_branches_and_stale() {
        let branches = vec![
            remote("origin/main", true),
            remote("origin/dev", true),
            remote("origin/feature-x", false),
            remote("origin/release", true),
        ];
        // Four branches total, one of them stale.
        assert_eq!(summary(&branches), "4 branch(es), 1 stale");
    }

    #[test]
    fn empty_input_yields_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n\t\n").is_empty());
        assert!(stale(&[]).is_empty());
        assert_eq!(summary(&[]), "0 branch(es), 0 stale");
    }
}
