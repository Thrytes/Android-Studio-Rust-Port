//! Jump to the next changed file in a multi-file diff.
//!
//! A unified diff lists files in change order. Each `+++ b/<path>` header is
//! followed by hunks, and the first `@@ -a,b +c,d @@` gives the 1-based line
//! `c` in the new file where that file's changes start. Navigation wraps at
//! both ends so repeated "next changed file" presses cycle through the diff.

/// One changed file from a unified diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    /// Path relative to the repository root, without the `b/` prefix.
    pub path: String,
    /// 1-based line in the new file where the first hunk starts.
    pub first_hunk_line: usize,
}

/// Collect changed files in diff order, with their first hunk line.
///
/// Only `+++ b/<path>` headers count; deleted files (`+++ /dev/null`) have no
/// new-file path to open. A file with no hunk still appears in the walk and
/// defaults to line 1 so navigation never skips it.
pub fn parse(text: &str) -> Vec<FileDiff> {
    let mut files = Vec::new();
    let mut pending: Option<String> = None;

    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("+++ b/") {
            // A new header can arrive before the previous file had a hunk;
            // flush that file with the default instead of dropping it.
            if let Some(path) = pending.take() {
                files.push(FileDiff {
                    path,
                    first_hunk_line: 1,
                });
            }
            let path = header_path(rest);
            if !path.is_empty() {
                pending = Some(path.to_string());
            }
        } else if let Some(start) = hunk_new_start(line) {
            // Only the first hunk after a header matters. Later hunks are
            // skipped because `pending` is already consumed.
            if let Some(path) = pending.take() {
                files.push(FileDiff {
                    path,
                    first_hunk_line: start,
                });
            }
        }
    }

    if let Some(path) = pending {
        files.push(FileDiff {
            path,
            first_hunk_line: 1,
        });
    }

    files
}

/// Path from a `+++ b/` header, dropping optional timestamp metadata.
///
/// Git puts no timestamp after the path, but plain unified diffs may append
/// one after a tab. Spaces are kept because they can be part of a file name.
fn header_path(rest: &str) -> &str {
    rest.split('\t').next().unwrap_or(rest).trim()
}

/// New-file start line from an `@@ -a,b +c,d @@` header.
///
/// `c` is 1-based; the optional count after the comma is ignored. Anything
/// that is not a real hunk header yields `None`.
fn hunk_new_start(line: &str) -> Option<usize> {
    let mut parts = line.split_whitespace();
    if parts.next()? != "@@" {
        return None;
    }
    let old = parts.next()?;
    if !old.starts_with('-') {
        return None;
    }
    let new = parts.next()?;
    let range = new.strip_prefix('+')?;
    // Both `+c` (one line) and `+c,d` (d lines) are valid.
    range.split(',').next()?.parse().ok()
}

/// The file after `current`, wrapping to the first.
///
/// An unknown or missing `current` starts at the first file, so a stale
/// selection still lands on a valid entry.
pub fn next<'a>(files: &'a [FileDiff], current: Option<&str>) -> Option<&'a FileDiff> {
    if files.is_empty() {
        return None;
    }
    let index = current_index(files, current).map_or(0, |index| (index + 1) % files.len());
    files.get(index)
}

/// The file before `current`, wrapping to the last.
///
/// An unknown or missing `current` starts at the first file, matching
/// [`next`], so both directions stay usable after the diff changes.
pub fn previous<'a>(files: &'a [FileDiff], current: Option<&str>) -> Option<&'a FileDiff> {
    if files.is_empty() {
        return None;
    }
    let index =
        current_index(files, current).map_or(0, |index| (index + files.len() - 1) % files.len());
    files.get(index)
}

/// Position of `current` in the diff, if that path is still present.
fn current_index(files: &[FileDiff], current: Option<&str>) -> Option<usize> {
    current.and_then(|path| files.iter().position(|file| file.path == path))
}

/// Position of `current` in the diff, for the window's "n of m" label.
pub fn position(files: &[FileDiff], current: Option<&str>) -> Option<usize> {
    current_index(files, current)
}

/// Navigation state over one multi-file diff.
///
/// `current` is the path last opened; the walker keeps it across presses so
/// [`Session::next`] and [`Session::previous`] cycle the diff.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    pub files: Vec<FileDiff>,
    pub current: Option<String>,
}

impl Session {
    /// Parse a diff and start before its first file.
    pub fn new(patch: &str) -> Session {
        Session {
            files: parse(patch),
            current: None,
        }
    }

    /// The file the walker is on, if any.
    pub fn current(&self) -> Option<&FileDiff> {
        let path = self.current.as_deref()?;
        self.files.iter().find(|file| file.path == path)
    }

    /// Move to the next file (wrapping) and return it.
    // Inherent walker method: the cursor wraps, so it is not an iterator.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<&FileDiff> {
        let file = next(&self.files, self.current.as_deref())?.clone();
        self.current = Some(file.path.clone());
        self.files.iter().find(|entry| entry.path == file.path)
    }

    /// Move to the previous file (wrapping) and return it.
    pub fn previous(&mut self) -> Option<&FileDiff> {
        let file = previous(&self.files, self.current.as_deref())?.clone();
        self.current = Some(file.path.clone());
        self.files.iter().find(|entry| entry.path == file.path)
    }

    /// Editor target `<path>:<line>` for the current file.
    pub fn target(&self) -> Option<String> {
        self.current().map(open_target)
    }

    /// `2/5 app/Main.kt:12` for the window header.
    pub fn summary(&self) -> String {
        let total = self.files.len();
        match self.current() {
            Some(file) => format!(
                "{}/{} {}",
                position(&self.files, Some(&file.path)).unwrap_or(0) + 1,
                total,
                open_target(file)
            ),
            None => format!("0/{total} (not started)"),
        }
    }
}

/// Editor target for a changed file: `<path>:<line>`.
pub fn open_target(file: &FileDiff) -> String {
    format!("{}:{}", file.path, file.first_hunk_line)
}

/// File paths in the order the diff walks them.
pub fn ordered_paths(files: &[FileDiff]) -> Vec<String> {
    files.iter().map(|file| file.path.clone()).collect()
}

/// One-line count for the diff tool window, e.g. `3 file(s) changed`.
pub fn summary(files: &[FileDiff]) -> String {
    format!("{} file(s) changed", files.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = r#"diff --git a/app/Main.kt b/app/Main.kt
index 1111111..2222222 100644
--- a/app/Main.kt
+++ b/app/Main.kt
@@ -10,2 +12,4 @@ fun main
-old
+new
@@ -30,2 +32,3 @@ fun other
-old2
+new2
diff --git a/app/Util.kt b/app/Util.kt
--- a/app/Util.kt
+++ b/app/Util.kt
@@ -1 +1 @@
-old
+new
"#;

    fn files() -> Vec<FileDiff> {
        parse(DIFF)
    }

    #[test]
    fn parse_keeps_files_in_diff_order() {
        let files = files();

        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "app/Main.kt");
        assert_eq!(files[1].path, "app/Util.kt");
    }

    #[test]
    fn parse_reads_first_hunk_line() {
        let files = files();

        // `+12,4` carries a count; `+1` omits it but still names the start.
        assert_eq!(files[0].first_hunk_line, 12);
        assert_eq!(files[1].first_hunk_line, 1);
    }

    #[test]
    fn parse_defaults_missing_hunk_to_one() {
        let files = parse("+++ b/only.rs\nnot a hunk\n");
        assert_eq!(
            files,
            vec![FileDiff {
                path: "only.rs".to_string(),
                first_hunk_line: 1,
            }]
        );

        // A following header must not swallow the file that had no hunk.
        let files = parse("+++ b/empty.rs\n+++ b/next.rs\n@@ -1 +7,2 @@\n");
        assert_eq!(files[0].first_hunk_line, 1);
        assert_eq!(files[1].first_hunk_line, 7);
    }

    #[test]
    fn next_wraps() {
        let files = files();

        assert_eq!(
            next(&files, Some("app/Main.kt")).map(|file| file.path.as_str()),
            Some("app/Util.kt")
        );
        assert_eq!(
            next(&files, Some("app/Util.kt")).map(|file| file.path.as_str()),
            Some("app/Main.kt")
        );
    }

    #[test]
    fn previous_wraps() {
        let files = files();

        assert_eq!(
            previous(&files, Some("app/Util.kt")).map(|file| file.path.as_str()),
            Some("app/Main.kt")
        );
        assert_eq!(
            previous(&files, Some("app/Main.kt")).map(|file| file.path.as_str()),
            Some("app/Util.kt")
        );
    }

    #[test]
    fn next_from_unknown_starts_first() {
        let files = files();

        assert_eq!(
            next(&files, Some("missing.kt")).map(|file| file.path.as_str()),
            Some("app/Main.kt")
        );
        assert_eq!(
            next(&files, None).map(|file| file.path.as_str()),
            Some("app/Main.kt")
        );
    }

    #[test]
    fn open_target_joins_path_and_line() {
        let file = FileDiff {
            path: "src/Main.kt".to_string(),
            first_hunk_line: 42,
        };

        assert_eq!(open_target(&file), "src/Main.kt:42");
    }

    #[test]
    fn ordered_paths_follow_diff_order() {
        assert_eq!(ordered_paths(&files()), vec!["app/Main.kt", "app/Util.kt"]);
    }

    #[test]
    fn summary_counts_files() {
        assert_eq!(summary(&files()), "2 file(s) changed");
    }

    #[test]
    fn empty_diff_has_no_navigation() {
        let files = parse("");

        assert!(files.is_empty());
        assert_eq!(next(&files, None), None);
        assert_eq!(previous(&files, None), None);
        assert!(ordered_paths(&files).is_empty());
        assert_eq!(summary(&files), "0 file(s) changed");

        let mut session = Session::new("");
        assert_eq!(session.next(), None);
        assert_eq!(session.previous(), None);
        assert_eq!(session.target(), None);
        assert_eq!(session.summary(), "0/0 (not started)");
    }

    #[test]
    fn session_walks_forward_and_wraps() {
        let mut session = Session::new(DIFF);
        assert_eq!(
            session.next().map(|file| file.path.as_str()),
            Some("app/Main.kt")
        );
        assert_eq!(
            session.next().map(|file| file.path.as_str()),
            Some("app/Util.kt")
        );
        assert_eq!(
            session.next().map(|file| file.path.as_str()),
            Some("app/Main.kt")
        );
    }

    #[test]
    fn session_walks_backward() {
        let mut session = Session::new(DIFF);
        assert_eq!(
            session.previous().map(|file| file.path.as_str()),
            Some("app/Main.kt")
        );
        assert_eq!(
            session.previous().map(|file| file.path.as_str()),
            Some("app/Util.kt")
        );
    }

    #[test]
    fn session_target_is_the_current_first_hunk() {
        let mut session = Session::new(DIFF);
        session.next();
        assert_eq!(session.target().as_deref(), Some("app/Main.kt:12"));
        session.next();
        assert_eq!(session.target().as_deref(), Some("app/Util.kt:1"));
    }

    #[test]
    fn session_summary_shows_position() {
        let mut session = Session::new(DIFF);
        assert_eq!(session.summary(), "0/2 (not started)");
        session.next();
        assert_eq!(session.summary(), "1/2 app/Main.kt:12");
        session.next();
        assert_eq!(session.summary(), "2/2 app/Util.kt:1");
        // A stale current path is simply not found.
        session.current = Some("gone.kt".to_string());
        assert_eq!(session.current(), None);
        assert_eq!(position(&session.files, Some("gone.kt")), None);
    }
}
