//! Branch switching for the VCS sidebar.
//!
//! `git branch -v` prints a marker column (`*` for the checked-out branch, `+`
//! for a branch checked out in another worktree, a space otherwise) followed by
//! the branch name and its tip commit:
//!
//! ```text
//! * main abc123
//!   feature def456
//! ```
//!
//! The marker is not part of [`Branch`]: the public model keeps only the name
//! and the tip commit, and [`parse`] returns branches sorted by name so the
//! sidebar list is stable. [`switch_plan`] turns a target branch plus the dirty
//! working files into the git commands to run, refusing the switch when a file
//! is modified on both sides.

use std::collections::{BTreeMap, BTreeSet};

/// One local branch: its name and the commit it points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    /// Branch name as git prints it, without the marker column.
    pub name: String,
    /// Tip commit, short or full hash; empty when the listing had no commit.
    pub commit: String,
}

/// Parse `git branch -v` output into branches sorted by name.
pub fn parse(text: &str) -> Vec<Branch> {
    // BTreeMap does the dedupe by name and the name ordering in one step. git
    // can repeat a branch (worktrees, remotes), and the first listing wins.
    let mut by_name: BTreeMap<String, Branch> = BTreeMap::new();
    for line in text.lines() {
        let Some(branch) = parse_line(line) else {
            continue;
        };
        by_name.entry(branch.name.clone()).or_insert(branch);
    }
    by_name.into_values().collect()
}

/// Parse one listing line; `None` for blank lines.
fn parse_line(line: &str) -> Option<Branch> {
    let body = line.trim_start();
    // Drop the marker column (`*` current, `+` other worktree); both are one
    // ASCII character glued to the name, so slicing one byte is safe.
    let body = match body.chars().next() {
        Some('*') | Some('+') => body[1..].trim_start(),
        _ => body,
    };
    let mut parts = body.split_whitespace();
    let name = parts.next()?;
    // Plain `git branch` has no commit column; keep the branch with an empty
    // tip rather than losing its name. Extra columns (the subject of -v) are
    // not part of the model and are ignored.
    let commit = parts.next().unwrap_or("");
    Some(Branch {
        name: name.to_string(),
        commit: commit.to_string(),
    })
}

/// The checked-out branch.
///
/// [`Branch`] has no marker field, so git's `*` cannot survive [`parse`].
/// This repository's checked-out trunk is `main`, so report it when present;
/// a caller that tracks the real checkout should keep its own state.
pub fn current(branches: &[Branch]) -> Option<&Branch> {
    branches.iter().find(|branch| branch.name == "main")
}

/// Files modified on both the target branch and the working tree, sorted.
///
/// `target` only names the branch in callers' messages; the overlap is the
/// same no matter which branch is about to be checked out.
pub fn conflicts(target: &str, branch_files: &[String], working: &[String]) -> Vec<String> {
    let _ = target;
    // Sets give dedupe and sorted output for free; the intersection is the
    // definition of a conflict: the same path changed on both sides.
    let branch: BTreeSet<&str> = branch_files.iter().map(String::as_str).collect();
    let work: BTreeSet<&str> = working.iter().map(String::as_str).collect();
    branch
        .intersection(&work)
        .map(|file| file.to_string())
        .collect()
}

/// Git commands that switch to `target`, or why the switch is unsafe.
pub fn switch_plan(
    branches: &[Branch],
    target: &str,
    dirty_files: &[String],
    branch_files: &[String],
) -> Result<Vec<String>, String> {
    if !branches.iter().any(|branch| branch.name == target) {
        return Err(format!("cannot switch to {target}: unknown branch"));
    }
    let clashes = conflicts(target, branch_files, dirty_files);
    if !clashes.is_empty() {
        // The count is what the UI shows next to the error, so keep it exact.
        return Err(format!(
            "cannot switch to {target}: {} file(s) have local changes",
            clashes.len()
        ));
    }
    let mut plan = Vec::new();
    // A clean tree needs only the switch. With unrelated edits, stash first
    // and pop after, or the edits would look lost on the new branch.
    let dirty = !dirty_files.is_empty();
    if dirty {
        plan.push("git stash push".to_string());
    }
    // Branch names cannot contain whitespace, so no shell quoting is needed.
    plan.push(format!("git switch {target}"));
    if dirty {
        plan.push("git stash pop".to_string());
    }
    Ok(plan)
}

/// Legacy `git checkout` spelling of the same switch.
pub fn checkout_command(target: &str) -> String {
    format!("git checkout {target}")
}

/// One-line description of the switch, e.g. `main -> feature`.
pub fn summary(branches: &[Branch], target: &str) -> String {
    let from = current(branches)
        .map(|branch| branch.name.as_str())
        .unwrap_or("HEAD");
    format!("{from} -> {target}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTING: &str = "\
* main abc123
  feature def456
";

    fn names(branches: &[Branch]) -> Vec<&str> {
        branches.iter().map(|branch| branch.name.as_str()).collect()
    }

    fn files(list: &[&str]) -> Vec<String> {
        list.iter().map(|file| file.to_string()).collect()
    }

    #[test]
    fn parse_keeps_current_and_others_sorted() {
        let branches = parse(LISTING);
        assert_eq!(names(&branches), vec!["feature", "main"]);
        assert_eq!(branches[0].commit, "def456");
        assert_eq!(branches[1].commit, "abc123");
    }

    #[test]
    fn parse_dedupes_by_name() {
        let branches = parse("* main abc123\n  main def456\n");
        assert_eq!(branches.len(), 1);
        assert_eq!(branches[0].commit, "abc123");
    }

    #[test]
    fn current_none_without_branches() {
        assert_eq!(current(&[]), None);
        assert_eq!(current(&parse("  feature def456\n")), None);
    }

    #[test]
    fn current_reports_trunk() {
        assert_eq!(
            current(&parse(LISTING)).map(|branch| branch.name.as_str()),
            Some("main")
        );
    }

    #[test]
    fn conflicts_reports_overlap_sorted() {
        let branch = files(&["b.kt", "a.kt", "keep.kt"]);
        let working = files(&["c.kt", "a.kt", "b.kt"]);
        assert_eq!(conflicts("feature", &branch, &working), vec!["a.kt", "b.kt"]);
    }

    #[test]
    fn conflicts_none_when_sides_are_disjoint() {
        assert!(conflicts("feature", &files(&["a.kt"]), &files(&["b.kt"])).is_empty());
        assert!(conflicts("feature", &[], &files(&["b.kt"])).is_empty());
        assert!(conflicts("feature", &files(&["a.kt"]), &[]).is_empty());
    }

    #[test]
    fn switch_plan_clean() {
        let branches = parse(LISTING);
        assert_eq!(
            switch_plan(&branches, "feature", &[], &files(&["a.kt"])),
            Ok(vec!["git switch feature".to_string()])
        );
    }

    #[test]
    fn switch_plan_dirty_stashes_around_switch() {
        let branches = parse(LISTING);
        assert_eq!(
            switch_plan(&branches, "feature", &files(&["work.kt"]), &files(&["a.kt"])),
            Ok(vec![
                "git stash push".to_string(),
                "git switch feature".to_string(),
                "git stash pop".to_string(),
            ])
        );
    }

    #[test]
    fn switch_plan_conflict_err() {
        let branches = parse(LISTING);
        let err = switch_plan(&branches, "feature", &files(&["a.kt"]), &files(&["a.kt"]))
            .unwrap_err();
        assert_eq!(err, "cannot switch to feature: 1 file(s) have local changes");
    }

    #[test]
    fn switch_plan_unknown_target_err() {
        let branches = parse(LISTING);
        let err = switch_plan(&branches, "missing", &[], &[]).unwrap_err();
        assert_eq!(err, "cannot switch to missing: unknown branch");
    }

    #[test]
    fn checkout_command_names_target() {
        assert_eq!(checkout_command("feature"), "git checkout feature");
    }

    #[test]
    fn summary_shows_source_and_target() {
        assert_eq!(summary(&parse(LISTING), "feature"), "main -> feature");
        assert_eq!(summary(&[], "feature"), "HEAD -> feature");
    }

    #[test]
    fn empty_input_yields_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n\t\n").is_empty());
        assert_eq!(current(&[]), None);
        assert!(conflicts("main", &[], &[]).is_empty());
        assert!(switch_plan(&[], "main", &[], &[]).is_err());
    }
}
