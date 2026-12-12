//! Speed search for the project tree.
//!
//! The project tree is a flat list of rows with a depth, not a recursive node
//! type: the UI only needs to know what to indent and what to show. Speed
//! search then selects a row by typing part of its name, the same interaction
//! Android Studio offers in its tree views.
//!
//! Paths may use either separator; the model keeps the separator that was
//! passed in so a row still points at the caller's path, while matching and
//! ancestor checks split on both.

use std::collections::{BTreeMap, BTreeSet};

/// One row of the project tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeEntry {
    /// Full path of the row, as supplied by the caller (ancestors are built
    /// from the same prefix text).
    pub path: String,
    /// Nesting level; 0 is a top-level row.
    pub depth: usize,
    /// True for an ancestor directory, false for a file.
    pub is_dir: bool,
}

/// Build the flat tree rows for the given file paths.
///
/// Every ancestor directory is added once, then the file itself. Rows are
/// sorted by path so callers can render the list directly. A path ending in a
/// separator is treated as a directory.
pub fn entries(paths: &[String]) -> Vec<TreeEntry> {
    let mut rows: BTreeMap<String, TreeEntry> = BTreeMap::new();

    for path in paths {
        let trimmed = path.trim_end_matches(is_separator);
        if trimmed.is_empty() {
            continue;
        }
        let trailing_separator = trimmed.len() != path.len();

        for prefix in proper_prefixes(trimmed) {
            let row = rows.entry(prefix.to_string()).or_insert_with(|| TreeEntry {
                path: prefix.to_string(),
                depth: depth_of(prefix),
                is_dir: true,
            });
            // A path can first appear as a file and later as someone's
            // ancestor; the directory meaning wins.
            row.is_dir = true;
        }

        let row = rows.entry(trimmed.to_string()).or_insert_with(|| TreeEntry {
            path: trimmed.to_string(),
            depth: depth_of(trimmed),
            is_dir: trailing_separator,
        });
        row.is_dir |= trailing_separator;
    }

    rows.into_values().collect()
}

/// Rows whose ancestor directories are all expanded.
///
/// Top-level rows have no ancestors and are always visible. The returned rows
/// keep the input order.
pub fn visible(entries: &[TreeEntry], expanded: &[String]) -> Vec<TreeEntry> {
    let expanded: BTreeSet<&str> = expanded.iter().map(String::as_str).collect();
    entries
        .iter()
        .filter(|entry| {
            proper_prefixes(&entry.path)
                .iter()
                .all(|ancestor| expanded.contains(ancestor))
        })
        .cloned()
        .collect()
}

/// Find the next row whose last segment contains `query`, case-insensitively.
///
/// Search starts after `current` and wraps around. `None` means no row
/// matched, or the query was empty.
pub fn search(entries: &[TreeEntry], query: &str, current: Option<usize>) -> Option<usize> {
    if entries.is_empty() || query.is_empty() {
        return None;
    }
    let needle = query.to_lowercase();
    // Reduce first so an out-of-range current cannot overflow on `+ 1`.
    let start = current.map_or(0, |index| (index % entries.len() + 1) % entries.len());

    // One full lap: every row is considered once, including rows before the
    // current selection after the wrap.
    for offset in 0..entries.len() {
        let index = (start + offset) % entries.len();
        if last_segment(&entries[index].path)
            .to_lowercase()
            .contains(&needle)
        {
            return Some(index);
        }
    }
    None
}

/// Score how well `query` matches the last segment of `path`.
///
/// Exact name beats prefix, prefix beats substring, and substring beats a
/// subsequence. All comparisons are case-insensitive.
pub fn score(query: &str, path: &str) -> i32 {
    if query.is_empty() {
        return 0;
    }
    let query = query.to_lowercase();
    let name = last_segment(path).to_lowercase();

    if name == query {
        300
    } else if name.starts_with(&query) {
        200
    } else if name.contains(&query) {
        100
    } else if is_subsequence(&query, &name) {
        50
    } else {
        0
    }
}

/// Pick the best row for `typed`, with ties going to the earliest row.
///
/// The caller owns the current selection; this function only ranks rows, so a
/// selection that should stay put can be handled before calling it.
pub fn select_by_typing(entries: &[TreeEntry], typed: &str) -> Option<usize> {
    if typed.is_empty() {
        return None;
    }
    let mut best: Option<(usize, i32)> = None;
    for (index, entry) in entries.iter().enumerate() {
        let candidate = score(typed, &entry.path);
        if candidate > 0 && best.map_or(true, |(_, score)| candidate > score) {
            best = Some((index, candidate));
        }
    }
    best.map(|(index, _)| index)
}

/// One-line count of rows and directories, for a tree header.
pub fn summary(entries: &[TreeEntry]) -> String {
    let directories = entries.iter().filter(|entry| entry.is_dir).count();
    format!("{} entr(ies), {} director(ies)", entries.len(), directories)
}

fn is_separator(ch: char) -> bool {
    ch == '/' || ch == '\\'
}

fn segments(path: &str) -> Vec<&str> {
    path.split(is_separator)
        .filter(|segment| !segment.is_empty())
        .collect()
}

/// Last non-empty segment, the name shown for a tree row.
fn last_segment(path: &str) -> &str {
    path.rsplit(is_separator)
        .find(|segment| !segment.is_empty())
        .unwrap_or("")
}

/// Depth is the number of segments minus one: a top-level row is depth 0.
fn depth_of(path: &str) -> usize {
    segments(path).len().saturating_sub(1)
}

/// Every proper ancestor prefix of `path`, preserving the original
/// separators. Repeated separators collapse to one prefix.
fn proper_prefixes(path: &str) -> Vec<&str> {
    let trimmed = path.trim_end_matches(is_separator);
    let mut prefixes: Vec<&str> = Vec::new();

    for (index, ch) in trimmed.char_indices() {
        if !is_separator(ch) {
            continue;
        }
        let prefix = trimmed[..index].trim_end_matches(is_separator);
        if !prefix.is_empty() && prefixes.last().copied() != Some(prefix) {
            prefixes.push(prefix);
        }
    }
    prefixes
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut remaining = haystack.chars();
    needle
        .chars()
        .all(|wanted| remaining.any(|candidate| candidate == wanted))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    fn row(path: &str, depth: usize, is_dir: bool) -> TreeEntry {
        TreeEntry {
            path: path.to_string(),
            depth,
            is_dir,
        }
    }

    #[test]
    fn entries_builds_unique_ancestors_sorted_with_depths() {
        let rows = entries(&paths(&[
            "src/main.rs",
            "src/lib.rs",
            "README.md",
            "src/ui/button.rs",
            "src/main.rs",
        ]));

        assert_eq!(
            rows,
            vec![
                row("README.md", 0, false),
                row("src", 0, true),
                row("src/lib.rs", 1, false),
                row("src/main.rs", 1, false),
                row("src/ui", 1, true),
                row("src/ui/button.rs", 2, false),
            ]
        );
    }

    #[test]
    fn entries_keeps_windows_separators() {
        let rows = entries(&paths(&[r"src\ui\button.rs"]));
        assert_eq!(
            rows,
            vec![
                row("src", 0, true),
                row(r"src\ui", 1, true),
                row(r"src\ui\button.rs", 2, false),
            ]
        );
    }

    #[test]
    fn visible_needs_every_ancestor_expanded() {
        let rows = entries(&paths(&[
            "README.md",
            "src/main.rs",
            "src/ui/button.rs",
        ]));

        assert_eq!(
            visible(&rows, &paths(&["src"])),
            vec![
                row("README.md", 0, false),
                row("src", 0, true),
                row("src/main.rs", 1, false),
                row("src/ui", 1, true),
            ]
        );

        // `src/ui` is visible under `src`, but its child still needs `src/ui`
        // itself to be expanded.
        let shown = visible(&rows, &paths(&["src"]));
        assert!(!shown.iter().any(|entry| entry.path == "src/ui/button.rs"));

        assert_eq!(
            visible(&rows, &paths(&["src", "src/ui"])).len(),
            rows.len()
        );
        assert_eq!(
            visible(&rows, &[]),
            vec![row("README.md", 0, false), row("src", 0, true)]
        );
    }

    #[test]
    fn search_starts_after_current_and_wraps() {
        let rows: Vec<TreeEntry> = entries(&paths(&[
            "a/Alpha.kt",
            "b/beta.kt",
            "c/ALPHABET.kt",
        ]))
        .into_iter()
        .filter(|entry| !entry.is_dir)
        .collect();

        assert_eq!(search(&rows, "alpha", None), Some(0));
        assert_eq!(search(&rows, "alpha", Some(0)), Some(2));
        assert_eq!(search(&rows, "alpha", Some(1)), Some(2));
        assert_eq!(search(&rows, "alpha", Some(2)), Some(0));
        assert_eq!(search(&rows, "zzz", None), None);
        assert_eq!(search(&rows, "", None), None);
    }

    #[test]
    fn score_ladder() {
        let path = "src/FooBar.kt";
        assert_eq!(score("FooBar.kt", path), 300);
        assert_eq!(score("foobar.kt", path), 300);
        assert_eq!(score("foo", path), 200);
        assert_eq!(score("bar", path), 100);
        assert_eq!(score("fbk", path), 50);
        assert_eq!(score("xyz", path), 0);
        assert_eq!(score("src", path), 0);
        assert_eq!(score("", path), 0);
    }

    #[test]
    fn select_by_typing_prefers_best_then_earliest() {
        let rows = entries(&paths(&[
            "Main.kt",
            "MainViewModel.kt",
            "Other.kt",
        ]));

        // Both names are prefixes of `Main`; the earlier row wins the tie.
        assert_eq!(select_by_typing(&rows, "Main"), Some(0));
        assert_eq!(select_by_typing(&rows, "ViewModel"), Some(1));
        // Exact match beats the prefix match on `Main.kt`.
        assert_eq!(select_by_typing(&rows, "MainViewModel.kt"), Some(1));
        assert_eq!(select_by_typing(&rows, "zzz"), None);
        assert_eq!(select_by_typing(&rows, ""), None);
    }

    #[test]
    fn summary_counts_rows_and_directories() {
        let rows = vec![
            row("README.md", 0, false),
            row("src", 0, true),
            row("src/main.rs", 1, false),
            row("src/ui", 1, true),
            row("src/ui/button.rs", 2, false),
        ];
        assert_eq!(summary(&rows), "5 entr(ies), 2 director(ies)");
    }

    #[test]
    fn empty_inputs_stay_empty() {
        assert!(entries(&[]).is_empty());
        assert!(visible(&[], &[]).is_empty());
        assert_eq!(search(&[], "x", None), None);
        assert_eq!(select_by_typing(&[], "x"), None);
        assert_eq!(summary(&[]), "0 entr(ies), 0 director(ies)");
        assert_eq!(score("x", ""), 0);
    }
}
