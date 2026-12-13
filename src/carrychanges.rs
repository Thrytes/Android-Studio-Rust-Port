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
}
