//! Deleting a local branch from the VCS sidebar.
//!
//! `git branch -d` deletes a branch only when its tip is already merged;
//! `git branch -D` is the explicit override. When the safe form refuses, git
//! prints:
//!
//! ```text
//! error: the branch 'feature' is not fully merged
//! hint: If you are sure you want to delete it, run 'git branch -D feature'
//! ```
//!
//! The helpers here build the command, test a branch against the merged list,
//! reproduce that refusal for the UI, and read the branch back out of git's
//! output. Everything is plain string work so it is testable without a
//! repository.

/// Prefix of git's error line for an unmerged branch.
const REFUSAL_PREFIX: &str = "error: the branch '";

/// Suffix of git's error line for an unmerged branch.
const REFUSAL_SUFFIX: &str = "' is not fully merged";

/// The git command that deletes `branch`; `force` selects `-D`.
pub fn command(branch: &str, force: bool) -> String {
    // Why: -d is the safe form and refuses unmerged commits; -D is the
    // override the refusal hint points the user at.
    let flag = if force { "-D" } else { "-d" };
    format!("git branch {flag} {branch}")
}

/// True when `branch` appears in the merged-branch listing.
pub fn is_merged(branch: &str, merged: &[String]) -> bool {
    // Why: `git branch --merged` lists one branch per line; callers hand us
    // the names, so membership is the whole test.
    merged.iter().any(|name| name == branch)
}

/// Git's refusal for deleting an unmerged branch with `-d`.
pub fn refusal(branch: &str) -> String {
    format!(
        "{REFUSAL_PREFIX}{branch}{REFUSAL_SUFFIX}\n\
         hint: If you are sure you want to delete it, run 'git branch -D {branch}'"
    )
}

/// Branch named by git's "not fully merged" refusal, if present.
pub fn parse_refused(output: &str) -> Option<String> {
    // Why: match the whole error line instead of the first quoted word, so a
    // branch name containing punctuation comes back unchanged.
    output.lines().find_map(|line| {
        let rest = line.strip_prefix(REFUSAL_PREFIX)?;
        let branch = rest.strip_suffix(REFUSAL_SUFFIX)?;
        (!branch.is_empty()).then(|| branch.to_string())
    })
}

/// One-line result for the branch list after a delete attempt.
pub fn summary(merged: bool, branch: &str) -> String {
    // Why: the caller already knows whether git deleted or refused; keeping
    // the wording here makes every part of the sidebar agree.
    if merged {
        format!("{branch}: deleted")
    } else {
        format!("{branch}: refused (not fully merged)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn command_uses_safe_delete_by_default() {
        assert_eq!(command("feature", false), "git branch -d feature");
    }

    #[test]
    fn command_uses_force_delete_when_asked() {
        assert_eq!(command("feature", true), "git branch -D feature");
    }

    #[test]
    fn is_merged_matches_exact_branch_name() {
        let merged = names(&["main", "feature/login"]);
        assert!(is_merged("main", &merged));
        assert!(is_merged("feature/login", &merged));
        assert!(!is_merged("feature", &merged));
        assert!(!is_merged("main", &[]));
    }

    #[test]
    fn refusal_contains_branch_and_hint() {
        let text = refusal("feature/login");
        assert_eq!(
            text,
            "error: the branch 'feature/login' is not fully merged\n\
             hint: If you are sure you want to delete it, run 'git branch -D feature/login'"
        );
        assert!(text.contains("feature/login"));
    }

    #[test]
    fn parse_refused_reads_branch_from_full_refusal() {
        assert_eq!(
            parse_refused(&refusal("feature")),
            Some("feature".to_string())
        );
    }

    #[test]
    fn parse_refused_reads_short_output() {
        // Some callers only keep git's first line (or trim the hint away).
        let short = "error: the branch 'hotfix' is not fully merged\n";
        assert_eq!(parse_refused(short), Some("hotfix".to_string()));
    }

    #[test]
    fn parse_refused_ignores_other_output() {
        assert_eq!(parse_refused("Deleted branch feature (was abc123)."), None);
        assert_eq!(parse_refused(""), None);
        assert_eq!(
            parse_refused("error: the branch 'feature' is missing"),
            None
        );
    }

    #[test]
    fn summary_reports_delete_and_refusal() {
        assert_eq!(summary(true, "feature"), "feature: deleted");
        assert_eq!(
            summary(false, "feature"),
            "feature: refused (not fully merged)"
        );
    }
}
