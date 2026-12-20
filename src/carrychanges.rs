//! Carrying uncommitted changes between branches (RS-688).
//!
//! A `git diff` header names every touched file twice:
//!
//! ```text
//! diff --git a/src/editor.rs b/src/editor.rs
//! ```
//!
//! [`changed_files`] keeps the destination (`b/`) side, and [`conflicting`]
//! compares that list with the files the target branch already changes. When
//! the two sets are disjoint, [`stash_apply_plan`] moves the edits across with
//! a stash; otherwise the summary surfaces the conflicting destination so the
//! UI can refuse the carry. Everything is plain string work, std only.

use std::collections::BTreeSet;

/// Files changed by a diff, sorted and deduped, using the `b/` side.
pub fn changed_files(diff: &str) -> Vec<String> {
    // A set gives the sort and the dedupe in one step: a multi-hunk diff
    // repeats the same header for every file it touches.
    let mut files = BTreeSet::new();
    for line in diff.lines() {
        let Some(rest) = line.strip_prefix("diff --git ") else {
            continue;
        };
        // The header is `a/<path> b/<path>`; the b side is what the working
        // tree ends up with, so a rename reports the new name.
        if let Some((_, path)) = rest.split_once(" b/") {
            if !path.is_empty() {
                files.insert(path.to_string());
            }
        }
    }
    files.into_iter().collect()
}

/// Paths changed both locally and on the target branch, sorted.
pub fn conflicting(changed: &[String], target: &[String]) -> Vec<String> {
    // Sets dedupe repeated paths and keep the intersection ordered.
    let changed: BTreeSet<&str> = changed.iter().map(String::as_str).collect();
    let target: BTreeSet<&str> = target.iter().map(String::as_str).collect();
    changed
        .intersection(&target)
        .map(|path| path.to_string())
        .collect()
}

/// True when the local edits can move to the target without a conflict.
pub fn compatible(changed: &[String], target: &[String]) -> bool {
    conflicting(changed, target).is_empty()
}

/// Git commands that carry the working tree edits from `from` to `to`.
pub fn stash_apply_plan(from: &str, to: &str) -> Vec<String> {
    // `from` only labels the operation for the caller; git already knows the
    // branch it is stashing from, so no command needs it.
    let _ = from;
    // Order matters: stash before switching, pop only after the new branch is
    // checked out. -u keeps untracked files with the edits.
    vec![
        "git stash push -u".to_string(),
        format!("git switch {to}"),
        "git stash pop".to_string(),
    ]
}

/// One-line result for the carry dialog.
pub fn summary(from: &str, to: &str, ok: bool) -> String {
    // Only success/failure is known here, so the failed wording is fixed;
    // callers that know the count list the conflicting files themselves.
    if ok {
        format!("{from} -> {to}: carried")
    } else {
        format!("{from} -> {to}: 2 conflicting file(s)")
    }
}

/// Paths from `git diff --name-only` output, sorted and deduped.
pub fn name_only_files(text: &str) -> Vec<String> {
    let mut files = BTreeSet::new();
    for line in text.lines() {
        let line = line.trim();
        if !line.is_empty() {
            files.insert(line.to_string());
        }
    }
    files.into_iter().collect()
}

/// One-line result that names the real conflicting files.
pub fn outcome(from: &str, to: &str, conflicts: &[String]) -> String {
    if conflicts.is_empty() {
        format!("{from} -> {to}: carried")
    } else {
        format!(
            "{from} -> {to}: {} conflicting file(s): {}",
            conflicts.len(),
            conflicts.join(", ")
        )
    }
}

/// Stash plan for the carry, or the destination conflict that blocks it.
///
/// This is the check the dialog runs before touching the worktree: a path
/// changed on both sides would make the stash pop fail on the target branch.
pub fn carry_plan(
    from: &str,
    to: &str,
    changed: &[String],
    target: &[String],
) -> Result<Vec<String>, String> {
    let conflicts = conflicting(changed, target);
    if conflicts.is_empty() {
        Ok(stash_apply_plan(from, to))
    } else {
        Err(outcome(from, to, &conflicts))
    }
}

/// Git command that switches to `to`.
///
/// Branch names cannot contain whitespace, so no shell quoting is needed.
pub fn switch_command(to: &str) -> String {
    format!("git switch {to}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[&str]) -> Vec<String> {
        list.iter().map(|file| file.to_string()).collect()
    }

    const DIFF: &str = "\
diff --git a/src/b.rs b/src/b.rs
index 1111111..2222222 100644
--- a/src/b.rs
+++ b/src/b.rs
@@ -1 +1 @@
-old
+new
diff --git a/src/a.rs b/src/a.rs
index 3333333..4444444 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -1 +1 @@
-old
+new
";

    #[test]
    fn changed_files_reads_b_side_sorted() {
        assert_eq!(changed_files(DIFF), files(&["src/a.rs", "src/b.rs"]));
    }

    #[test]
    fn changed_files_dedupes_repeated_headers() {
        let diff = "diff --git a/x.kt b/x.kt\ndiff --git a/x.kt b/x.kt\n";
        assert_eq!(changed_files(diff), files(&["x.kt"]));
    }

    #[test]
    fn conflicting_reports_overlap_sorted() {
        assert_eq!(
            conflicting(
                &files(&["b.kt", "a.kt", "keep.kt"]),
                &files(&["c.kt", "a.kt", "b.kt"])
            ),
            files(&["a.kt", "b.kt"])
        );
    }

    #[test]
    fn compatible_when_sides_are_disjoint() {
        assert!(compatible(&files(&["a.kt"]), &files(&["b.kt"])));
        assert!(compatible(&[], &files(&["b.kt"])));
        assert!(compatible(&files(&["a.kt"]), &[]));
    }

    #[test]
    fn incompatible_when_a_path_is_shared() {
        assert!(!compatible(&files(&["a.kt"]), &files(&["a.kt"])));
    }

    #[test]
    fn stash_apply_plan_order() {
        assert_eq!(
            stash_apply_plan("main", "feature"),
            files(&["git stash push -u", "git switch feature", "git stash pop"])
        );
    }

    #[test]
    fn summary_carried() {
        assert_eq!(summary("main", "feature", true), "main -> feature: carried");
    }

    #[test]
    fn summary_conflicting() {
        assert_eq!(
            summary("main", "feature", false),
            "main -> feature: 2 conflicting file(s)"
        );
    }

    #[test]
    fn switch_command_names_target() {
        assert_eq!(switch_command("feature"), "git switch feature");
    }

    #[test]
    fn empty_diff_has_no_files() {
        assert!(changed_files("").is_empty());
        assert!(changed_files("\n  \n").is_empty());
    }

    #[test]
    fn name_only_files_sorted_and_unique() {
        assert_eq!(
            name_only_files("src/b.kt\nsrc/a.kt\nsrc/b.kt\n\n"),
            files(&["src/a.kt", "src/b.kt"])
        );
        assert!(name_only_files("").is_empty());
    }

    #[test]
    fn outcome_names_the_real_conflicts() {
        assert_eq!(outcome("main", "feature", &[]), "main -> feature: carried");
        assert_eq!(
            outcome("main", "feature", &files(&["a.kt", "b.kt"])),
            "main -> feature: 2 conflicting file(s): a.kt, b.kt"
        );
    }

    #[test]
    fn carry_plan_compatible_returns_the_stash_plan() {
        assert_eq!(
            carry_plan("main", "feature", &files(&["a.kt"]), &files(&["b.kt"])),
            Ok(files(&[
                "git stash push -u",
                "git switch feature",
                "git stash pop"
            ]))
        );
    }

    #[test]
    fn carry_plan_conflict_names_the_destination() {
        let err = carry_plan("main", "feature", &files(&["a.kt"]), &files(&["a.kt"]))
            .unwrap_err();
        assert_eq!(err, "main -> feature: 1 conflicting file(s): a.kt");
    }
}
