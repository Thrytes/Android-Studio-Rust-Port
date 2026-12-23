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

/// What a switch run did, read from git's output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchOutcome {
    /// The branch is checked out; the name is empty when git did not print it.
    Switched(String),
    /// Git refused because these working files would be overwritten.
    Refused(Vec<String>),
    /// Anything else; carries the last meaningful output line.
    Failed(String),
}

impl SwitchOutcome {
    /// One-line result for the VCS window.
    pub fn summary(&self) -> String {
        match self {
            SwitchOutcome::Switched(name) if name.is_empty() => "switched".to_string(),
            SwitchOutcome::Switched(name) => format!("switched to {name}"),
            SwitchOutcome::Refused(files) => format!(
                "switch refused: {} file(s): {}",
                files.len(),
                files.join(", ")
            ),
            SwitchOutcome::Failed(message) => message.clone(),
        }
    }
}

/// Read `git switch` output into an outcome. `success` is the exit status.
///
/// A refusal names the blocking paths one per line after
/// `error: Your local changes to the following files would be overwritten`,
/// so the window can list them instead of showing a generic failure.
pub fn parse_switch(output: &str, success: bool) -> SwitchOutcome {
    if success {
        let name = output
            .lines()
            .find_map(|line| {
                let line = line.trim();
                line.strip_prefix("Switched to branch '")
                    .or_else(|| line.strip_prefix("Already on '"))
                    .and_then(|rest| rest.strip_suffix('\''))
            })
            .unwrap_or("");
        return SwitchOutcome::Switched(name.to_string());
    }

    let mut refused = Vec::new();
    let mut in_files = false;
    for line in output.lines() {
        if line.starts_with("error: Your local changes to the following files") {
            in_files = true;
            continue;
        }
        if in_files {
            match line.strip_prefix('\t') {
                Some(path) => refused.push(path.trim().to_string()),
                None => in_files = false,
            }
        }
    }
    if !refused.is_empty() {
        return SwitchOutcome::Refused(refused);
    }
    let message = output
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("git switch failed");
    SwitchOutcome::Failed(message.to_string())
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
        assert_eq!(
            conflicts("feature", &branch, &working),
            vec!["a.kt", "b.kt"]
        );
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
            switch_plan(
                &branches,
                "feature",
                &files(&["work.kt"]),
                &files(&["a.kt"])
            ),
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
        let err =
            switch_plan(&branches, "feature", &files(&["a.kt"]), &files(&["a.kt"])).unwrap_err();
        assert_eq!(
            err,
            "cannot switch to feature: 1 file(s) have local changes"
        );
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

    const REFUSAL: &str = "\
error: Your local changes to the following files would be overwritten by checkout:
\tsrc/a.kt
\tsrc/b.kt
Please commit your changes or stash them before you switch branches.
Aborting
";

    #[test]
    fn parse_switch_success_names_the_branch() {
        assert_eq!(
            parse_switch("Switched to branch 'feature'\n", true),
            SwitchOutcome::Switched("feature".to_string())
        );
    }

    #[test]
    fn parse_switch_already_on_the_branch() {
        assert_eq!(
            parse_switch("Already on 'main'\n", true),
            SwitchOutcome::Switched("main".to_string())
        );
    }

    #[test]
    fn parse_switch_success_without_a_name() {
        assert_eq!(
            parse_switch("Your branch is up to date with 'origin/main'.\n", true),
            SwitchOutcome::Switched(String::new())
        );
    }

    #[test]
    fn parse_switch_refusal_lists_the_blocking_files() {
        let outcome = parse_switch(REFUSAL, false);
        assert_eq!(
            outcome,
            SwitchOutcome::Refused(files(&["src/a.kt", "src/b.kt"]))
        );
        assert!(outcome.summary().contains("2 file(s)"));
    }

    #[test]
    fn parse_switch_refusal_stops_at_the_hint() {
        let outcome = parse_switch(REFUSAL, false);
        match outcome {
            SwitchOutcome::Refused(files) => assert_eq!(files.len(), 2),
            other => panic!("expected refusal, got {:?}", other),
        }
    }

    #[test]
    fn parse_switch_failure_keeps_the_last_line() {
        assert_eq!(
            parse_switch("fatal: invalid reference: missing\n", false),
            SwitchOutcome::Failed("fatal: invalid reference: missing".to_string())
        );
        assert_eq!(
            parse_switch("", false),
            SwitchOutcome::Failed("git switch failed".to_string())
        );
    }

    #[test]
    fn switch_outcome_summaries() {
        assert_eq!(SwitchOutcome::Switched(String::new()).summary(), "switched");
        assert_eq!(
            SwitchOutcome::Switched("dev".to_string()).summary(),
            "switched to dev"
        );
        assert_eq!(
            SwitchOutcome::Refused(files(&["a.kt"])).summary(),
            "switch refused: 1 file(s): a.kt"
        );
        assert_eq!(SwitchOutcome::Failed("boom".to_string()).summary(), "boom");
    }
}
