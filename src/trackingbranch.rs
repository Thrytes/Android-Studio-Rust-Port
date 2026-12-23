//! Tracking-branch setup for the VCS sidebar.
//!
//! A local branch may track a remote branch with a different name. Git keeps
//! that link in the config, keyed by the local branch:
//!
//! ```text
//! branch.main.remote = origin
//! branch.main.merge = refs/heads/feature-x
//! ```
//!
//! meaning `main` tracks `origin/feature-x`. The branch popup also displays
//! the link as `main -> origin/feature-x`, so both spellings are parsed here.
//! `git branch --set-upstream-to` writes the link, and the sidebar verifies a
//! write by comparing the computed upstream with the one git reports.
//! Parsing is plain string work so it is testable without a repository.

use std::collections::BTreeMap;

/// One local branch linked to a branch on a remote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tracking {
    /// Local branch name, as in `branch.<local>.remote`.
    pub local: String,
    /// Remote name, e.g. `origin`.
    pub remote: String,
    /// Branch on that remote, without the remote prefix, e.g. `feature-x`.
    pub remote_branch: String,
}

/// Parse tracking links from git config pairs and `local -> remote/branch`
/// lines, sorted by local branch.
pub fn parse(text: &str) -> Vec<Tracking> {
    // Both spellings can describe the same branch, so key by local name to
    // keep one entry per branch. A BTreeMap also gives the sorted output.
    let mut by_local: BTreeMap<String, Tracking> = BTreeMap::new();
    // `remote` and `merge` arrive as separate lines, in any order.
    let mut pending: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();

    for line in text.lines() {
        let line = line.trim();
        // Config comments would otherwise look like keys with values.
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some((key, value)) = split_pair(line) {
            if let Some((local, field)) = branch_key(key) {
                let entry = pending.entry(local.to_string()).or_default();
                match field {
                    "remote" => entry.0 = Some(value.to_string()),
                    "merge" => entry.1 = Some(strip_heads(value).to_string()),
                    _ => {}
                }
                continue;
            }
        }
        if let Some(tracking) = parse_arrow(line) {
            by_local.insert(tracking.local.clone(), tracking);
        }
    }

    // A tracking branch needs both halves: the remote name and the branch on
    // it. A lone `remote` or `merge` line is an incomplete link, so skip it.
    for (local, (remote, remote_branch)) in pending {
        if let (Some(remote), Some(remote_branch)) = (remote, remote_branch) {
            by_local.insert(
                local.clone(),
                Tracking {
                    local,
                    remote,
                    remote_branch,
                },
            );
        }
    }

    // Config pairs are what git itself reads, so they were inserted last and
    // win over a display-style arrow line for the same branch.
    by_local.into_values().collect()
}

/// Split a config line into key and value; `git config --list` uses `=` while
/// `--get-regexp` separates with a space.
fn split_pair(line: &str) -> Option<(&str, &str)> {
    if let Some((key, value)) = line.split_once('=') {
        return Some((key.trim(), value.trim()));
    }
    let split = line.find(char::is_whitespace)?;
    Some((line[..split].trim(), line[split..].trim()))
}

/// Branch name and field of a `branch.<name>.<field>` key.
fn branch_key(key: &str) -> Option<(&str, &str)> {
    let rest = key.strip_prefix("branch.")?;
    // Branch names may contain dots, so match the known fields from the end
    // instead of splitting at the first dot.
    for field in ["remote", "merge"] {
        let suffix = format!(".{field}");
        if let Some(local) = rest.strip_suffix(&suffix) {
            if !local.is_empty() {
                return Some((local, field));
            }
        }
    }
    None
}

/// `merge` stores a full ref (`refs/heads/feature-x`); the branch is the tail.
fn strip_heads(merge: &str) -> &str {
    merge.strip_prefix("refs/heads/").unwrap_or(merge)
}

/// Parse a `main -> origin/feature-x` display line.
fn parse_arrow(line: &str) -> Option<Tracking> {
    let (local, upstream) = line.split_once("->")?;
    let local = local.trim();
    let upstream = upstream.trim();
    // The first slash separates the remote from the branch; branch names may
    // contain further slashes.
    let (remote, remote_branch) = upstream.split_once('/')?;
    if local.is_empty() || remote.is_empty() || remote_branch.is_empty() {
        return None;
    }
    Some(Tracking {
        local: local.to_string(),
        remote: remote.to_string(),
        remote_branch: remote_branch.to_string(),
    })
}

/// Git command that links `local` to the given upstream branch.
pub fn command(local: &str, remote_branch: &str) -> String {
    format!("git branch --set-upstream-to={remote_branch} {local}")
}

/// Upstream as git spells it: `<remote>/<remote_branch>`.
pub fn upstream(tracking: &Tracking) -> String {
    format!("{}/{}", tracking.remote, tracking.remote_branch)
}

/// True when the configured upstream equals `expected`, e.g. `origin/feature-x`.
pub fn verify(tracking: &Tracking, expected: &str) -> bool {
    upstream(tracking) == expected
}

/// True when the local branch and the remote branch have different leaf names.
pub fn different_names(tracking: &Tracking) -> bool {
    leaf(&tracking.local) != leaf(&tracking.remote_branch)
}

/// Last path segment of a branch name.
fn leaf(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// One-line count of tracking branches and those tracking a renamed branch.
pub fn summary(trackings: &[Tracking]) -> String {
    let different = trackings.iter().filter(|t| different_names(t)).count();
    format!(
        "{} branch(es), {} tracking a differently named branch",
        trackings.len(),
        different
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracking(local: &str, remote: &str, remote_branch: &str) -> Tracking {
        Tracking {
            local: local.to_string(),
            remote: remote.to_string(),
            remote_branch: remote_branch.to_string(),
        }
    }

    const CONFIG: &str = "\
branch.main.remote = origin
branch.main.merge = refs/heads/feature-x
branch.dev.remote = upstream
branch.dev.merge = refs/heads/dev
";

    #[test]
    fn parse_config_pairs() {
        assert_eq!(
            parse(CONFIG),
            vec![
                tracking("dev", "upstream", "dev"),
                tracking("main", "origin", "feature-x"),
            ]
        );
    }

    #[test]
    fn parse_config_without_spaces_or_merge_prefix() {
        let text = "branch.main.remote=origin\nbranch.main.merge=feature-x\n";
        assert_eq!(parse(text), vec![tracking("main", "origin", "feature-x")]);
    }

    #[test]
    fn parse_skips_incomplete_pairs() {
        // `remote` without `merge` (or the reverse) is not a tracking branch.
        assert!(parse("branch.main.remote = origin\n").is_empty());
        assert!(parse("branch.main.merge = refs/heads/feature-x\n").is_empty());
    }

    #[test]
    fn parse_arrow_form() {
        assert_eq!(
            parse("main -> origin/feature-x\nfeature/y -> origin/y\n"),
            vec![
                tracking("feature/y", "origin", "y"),
                tracking("main", "origin", "feature-x"),
            ]
        );
    }

    #[test]
    fn parse_is_sorted_by_local() {
        let text = "\
main -> origin/feature-x
dev -> origin/dev
release -> origin/release
";
        let trackings = parse(text);
        let locals: Vec<&str> = trackings.iter().map(|t| t.local.as_str()).collect();
        assert_eq!(locals, vec!["dev", "main", "release"]);
    }

    #[test]
    fn upstream_is_remote_slash_branch() {
        assert_eq!(
            upstream(&tracking("main", "origin", "feature-x")),
            "origin/feature-x"
        );
    }

    #[test]
    fn verify_matches_expected_upstream() {
        let tracking = tracking("main", "origin", "feature-x");
        assert!(verify(&tracking, "origin/feature-x"));
        assert!(!verify(&tracking, "origin/main"));
        assert!(!verify(&tracking, "feature-x"));
    }

    #[test]
    fn different_names_compares_leaves() {
        assert!(different_names(&tracking("main", "origin", "feature-x")));
        assert!(!different_names(&tracking(
            "feature/x",
            "origin",
            "feature/x"
        )));
        // Same leaf under a different prefix is still the same branch name.
        assert!(!different_names(&tracking("release/2.0", "origin", "2.0")));
    }

    #[test]
    fn command_sets_upstream() {
        assert_eq!(
            command("main", "origin/feature-x"),
            "git branch --set-upstream-to=origin/feature-x main"
        );
    }

    #[test]
    fn summary_counts_branches_and_renames() {
        assert_eq!(
            summary(&parse(CONFIG)),
            "2 branch(es), 1 tracking a differently named branch"
        );
        let same = vec![tracking("feature/x", "origin", "feature/x")];
        assert_eq!(
            summary(&same),
            "1 branch(es), 0 tracking a differently named branch"
        );
    }

    #[test]
    fn empty_input_yields_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n\t\n").is_empty());
        assert_eq!(
            summary(&[]),
            "0 branch(es), 0 tracking a differently named branch"
        );
    }
}
