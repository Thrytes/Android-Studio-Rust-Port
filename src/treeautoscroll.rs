//! Keeps the project tree and the editor in sync while arrowing through files.
//!
//! Selecting a row in the tree must move the editor to the matching file and
//! keep the selected row inside the tree viewport. [`selection_after_key`]
//! applies the navigation keys, [`scroll_to_visible`] adjusts the viewport,
//! [`editor_target`] resolves the selected row to a file, and [`summary`]
//! formats the status line. The module is std-only and self-contained so it
//! can be compiled as its own crate root.

/// Rows moved by a page key: one screenful of the tree view.
const PAGE: usize = 10;

/// Extensions the editor knows how to open.
const SOURCE_EXTENSIONS: &[&str] = &[
    ".kt", ".java", ".xml", ".gradle", ".kts", ".md", ".json",
];

/// Selection after `key` is pressed over `count` rows.
///
/// Always returns a valid row index: clamped to `[0, count - 1]`, or `0` for
/// an empty tree. Unknown keys keep the (clamped) selection so stray input
/// can never move the cursor out of range.
pub fn selection_after_key(count: usize, selected: usize, key: &str) -> usize {
    if count == 0 {
        return 0;
    }
    let last = count - 1;
    let current = selected.min(last);
    match key {
        "up" => current.saturating_sub(1),
        "down" => current.saturating_add(1).min(last),
        "pageup" => current.saturating_sub(PAGE),
        "pagedown" => current.saturating_add(PAGE).min(last),
        "home" => 0,
        "end" => last,
        _ => current,
    }
}

/// Smallest scroll offset that keeps `selected` inside the viewport.
///
/// The viewport shows rows `[scroll_top, scroll_top + visible)`. When the
/// selection is already visible the offset is returned unchanged, so moving
/// within the viewport does not make the tree jump. The result is clamped to
/// the last reachable offset, which also covers degenerate viewports (empty
/// tree or zero visible rows).
pub fn scroll_to_visible(
    scroll_top: usize,
    visible: usize,
    selected: usize,
    total: usize,
) -> usize {
    if total == 0 || visible == 0 {
        return 0;
    }
    let selected = selected.min(total - 1);
    let max_scroll = total.saturating_sub(visible);
    let desired = if selected < scroll_top {
        selected
    } else if selected >= scroll_top.saturating_add(visible) {
        // One row past the bottom edge: put the selection on the last row.
        selected + 1 - visible
    } else {
        scroll_top
    };
    desired.min(max_scroll)
}

/// Resolves the row at `selected` to a path the editor can open.
///
/// Directories and rows without a source extension yield `None`, which tells
/// the editor to keep its current tab.
pub fn editor_target<'a>(rows: &'a [String], selected: usize) -> Option<&'a String> {
    rows.get(selected).filter(|row| follows(row.as_str()))
}

/// Whether `row` names a file with a known source extension.
///
/// Directory rows end with a separator and never match. The check is
/// case-insensitive because Windows file names are.
pub fn follows(row: &str) -> bool {
    let trimmed = row.trim_end();
    if trimmed.ends_with('/') || trimmed.ends_with('\\') {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    SOURCE_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
}

/// Status line under the tree, e.g. `selected 3 (Main.kt), scroll 1`.
///
/// Only the file name is shown; the path is already visible in the tree.
pub fn summary(selected: usize, scroll: usize, rows: &[String]) -> String {
    let name = rows
        .get(selected)
        .map(|row| file_name(row))
        .filter(|name| !name.is_empty())
        .unwrap_or("?");
    format!("selected {} ({}), scroll {}", selected, name, scroll)
}

/// Last path segment of `row`, for display in the status line.
fn file_name(row: &str) -> &str {
    let trimmed = row.trim_end_matches(|c| c == '/' || c == '\\');
    trimmed
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|path| path.to_string()).collect()
    }

    #[test]
    fn up_clamps_at_first_row() {
        assert_eq!(selection_after_key(5, 0, "up"), 0);
    }

    #[test]
    fn down_moves_one_row() {
        assert_eq!(selection_after_key(5, 1, "down"), 2);
    }

    #[test]
    fn down_clamps_at_last_row() {
        assert_eq!(selection_after_key(5, 4, "down"), 4);
    }

    #[test]
    fn page_down_jumps_ten_rows() {
        assert_eq!(selection_after_key(20, 2, "pagedown"), 12);
    }

    #[test]
    fn page_keys_clamp() {
        assert_eq!(selection_after_key(20, 18, "pagedown"), 19);
        assert_eq!(selection_after_key(20, 3, "pageup"), 0);
    }

    #[test]
    fn home_and_end() {
        assert_eq!(selection_after_key(5, 3, "home"), 0);
        assert_eq!(selection_after_key(5, 1, "end"), 4);
    }

    #[test]
    fn empty_tree_stays_at_zero() {
        for key in ["up", "down", "pageup", "pagedown", "home", "end"] {
            assert_eq!(selection_after_key(0, 0, key), 0);
        }
    }

    #[test]
    fn scroll_keeps_visible_selection_unchanged() {
        assert_eq!(scroll_to_visible(2, 5, 4, 20), 2);
    }

    #[test]
    fn scroll_moves_when_selection_below_viewport() {
        assert_eq!(scroll_to_visible(0, 5, 5, 20), 1);
    }

    #[test]
    fn scroll_moves_back_when_selection_above_viewport() {
        assert_eq!(scroll_to_visible(10, 5, 3, 20), 3);
    }

    #[test]
    fn scroll_clamps_at_end() {
        assert_eq!(scroll_to_visible(0, 5, 19, 20), 15);
        assert_eq!(scroll_to_visible(0, 10, 9, 5), 0);
    }

    #[test]
    fn follows_recognizes_source_files() {
        assert!(follows("Main.kt"));
        assert!(follows("app/src/main/AndroidManifest.xml"));
        assert!(follows("build.gradle"));
        assert!(follows("settings.gradle.kts"));
        assert!(follows("README.md"));
        assert!(follows("package.json"));
        assert!(follows("Main.java"));
    }

    #[test]
    fn follows_rejects_directories() {
        assert!(!follows("src/"));
        assert!(!follows("src\\main"));
        assert!(!follows("app"));
        assert!(!follows("notes.txt"));
    }

    #[test]
    fn editor_target_opens_files_only() {
        let rows = tree(&["src/", "src/Main.kt"]);
        assert_eq!(editor_target(&rows, 0), None);
        assert_eq!(
            editor_target(&rows, 1).map(String::as_str),
            Some("src/Main.kt")
        );
        assert_eq!(editor_target(&rows, 2), None);
    }

    #[test]
    fn summary_names_the_selected_file() {
        let rows = tree(&["src/", "src/ui/", "src/ui/Main.kt"]);
        assert_eq!(summary(2, 1, &rows), "selected 2 (Main.kt), scroll 1");
    }
}
