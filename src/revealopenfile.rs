//! Always select the open file: reveal the open file in the project tree.
//!
//! Navigation can jump to any symbol, so the tree has to follow the editor:
//! every directory on the way to the open file is expanded, everything the
//! user already expanded stays as it was, and no selection is stored here
//! because the tree widget owns the highlight.
//!
//! The tree is a flat pre-order list of [`TreeNode`]s. Paths are canonical
//! forward-slash strings; callers may hand in native Windows separators and
//! [`ancestors`] normalizes them, so the rest of the module only ever compares
//! one spelling.

/// One row of the project tree, in pre-order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNode {
    /// Forward-slash path from the project root, for example `src/main/Main.kt`.
    pub path: String,
    /// Whether a directory row shows its children.
    pub expanded: bool,
    /// Whether this row is a directory rather than a file.
    pub is_dir: bool,
}

/// Every parent directory of `path`, from the root down.
///
/// The file itself is not included and separators come back as forward
/// slashes. A file at the root has no parents and yields an empty list.
pub fn ancestors(path: &str) -> Vec<String> {
    let normalized = path.replace('\\', "/");
    let parts: Vec<&str> = normalized
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let mut parents = Vec::with_capacity(parts.len().saturating_sub(1));
    let mut current = String::new();
    // The last component is the file, so only the components before it are
    // parents. Building prefixes incrementally keeps each parent a real path
    // instead of just a bare directory name.
    for part in parts.iter().take(parts.len().saturating_sub(1)) {
        if !current.is_empty() {
            current.push('/');
        }
        current.push_str(part);
        parents.push(current.clone());
    }
    parents
}

/// Whether every parent of `path` is one of the expanded directories.
fn is_visible(path: &str, expanded_dirs: &[String]) -> bool {
    ancestors(path)
        .iter()
        .all(|parent| expanded_dirs.contains(parent))
}

/// Expand every ancestor directory of `open` and nothing else.
///
/// Unrelated rows keep their current expansion state: the user may have
/// folded or unfolded other branches by hand and revealing one file must not
/// undo that. The open file row itself is left alone because files have no
/// children.
pub fn reveal(tree: &[TreeNode], open: &str) -> Vec<TreeNode> {
    let parents = ancestors(open);
    tree.iter()
        .map(|node| {
            let mut revealed = node.clone();
            // Only directories on the open file's path are forced open.
            if revealed.is_dir && parents.contains(&revealed.path) {
                revealed.expanded = true;
            }
            revealed
        })
        .collect()
}

/// Position of the row with `path`, or `None` when the tree does not hold it.
pub fn index_of(tree: &[TreeNode], path: &str) -> Option<usize> {
    tree.iter().position(|node| node.path == path)
}

/// The row for the open file, if the tree has it.
///
/// There is no selection field to mark: the tree widget renders the highlight
/// from this lookup, so stale selection state can never disagree with `open`.
pub fn selected<'a>(tree: &'a [TreeNode], open: &str) -> Option<&'a TreeNode> {
    index_of(tree, open).map(|index| &tree[index])
}

/// Rows shown when only the ancestors of `open` are expanded.
///
/// This is the post-reveal view: a row is visible when its whole parent chain
/// is on the open file's path. Siblings under an expanded ancestor stay
/// visible, exactly like a normal tree view, while branches beside the path
/// remain folded.
pub fn visible<'a>(tree: &'a [TreeNode], open: &str) -> Vec<&'a TreeNode> {
    let expanded_dirs = ancestors(open);
    tree.iter()
        .filter(|node| is_visible(&node.path, &expanded_dirs))
        .collect()
}

/// One-line status for the tree header, for example
/// `4 row(s), 2 expanded for Main.kt`.
pub fn summary(tree: &[TreeNode], open: &str) -> String {
    let rows = visible(tree, open);
    let expanded_dirs = ancestors(open);
    let expanded = rows
        .iter()
        .filter(|node| node.is_dir && expanded_dirs.contains(&node.path))
        .count();
    format!(
        "{} row(s), {} expanded for {}",
        rows.len(),
        expanded,
        file_name(open)
    )
}

/// Last path component, used for the header label.
fn file_name(path: &str) -> &str {
    path.rsplit(|ch| ch == '/' || ch == '\\')
        .next()
        .unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(path: &str, is_dir: bool, expanded: bool) -> TreeNode {
        TreeNode {
            path: path.to_string(),
            expanded,
            is_dir,
        }
    }

    /// src/main holds the open file, src/test is a sibling branch.
    fn sample() -> Vec<TreeNode> {
        vec![
            row("src", true, false),
            row("src/main", true, false),
            row("src/main/Main.kt", false, false),
            row("src/main/Util.kt", false, false),
            row("src/test", true, false),
            row("src/test/MainTest.kt", false, false),
            row("README.md", false, false),
        ]
    }

    #[test]
    fn ancestors_lists_every_parent() {
        assert_eq!(
            ancestors("src/main/kotlin/Main.kt"),
            vec!["src", "src/main", "src/main/kotlin"]
        );
        // Native Windows separators are accepted and normalized.
        assert_eq!(
            ancestors(r"src\main\Main.kt"),
            vec!["src", "src/main"]
        );
    }

    #[test]
    fn ancestors_root_file_is_empty() {
        assert!(ancestors("Main.kt").is_empty());
    }

    #[test]
    fn reveal_expands_only_ancestors() {
        let tree = sample();
        let revealed = reveal(&tree, "src/main/Main.kt");
        let expanded: Vec<&str> = revealed
            .iter()
            .filter(|node| node.is_dir && node.expanded)
            .map(|node| node.path.as_str())
            .collect();
        assert_eq!(expanded, vec!["src", "src/main"]);
        // The open file row and unrelated rows are untouched.
        assert_eq!(revealed[2], tree[2]);
        assert!(!revealed[4].expanded);
    }

    #[test]
    fn reveal_already_expanded_is_unchanged() {
        let mut tree = sample();
        for node in &mut tree {
            if node.is_dir {
                node.expanded = true;
            }
        }
        assert_eq!(reveal(&tree, "src/main/Main.kt"), tree);
        // A root file needs no expansion at all.
        assert_eq!(reveal(&sample(), "README.md"), sample());
    }

    #[test]
    fn index_found_and_missing() {
        let tree = sample();
        assert_eq!(index_of(&tree, "src/main/Main.kt"), Some(2));
        assert_eq!(index_of(&tree, "src/missing.kt"), None);
    }

    #[test]
    fn selected_returns_open_file() {
        let tree = sample();
        let node = selected(&tree, "src/main/Main.kt").expect("open file is in the tree");
        assert_eq!(node.path, "src/main/Main.kt");
        assert!(!node.is_dir);
        assert!(selected(&tree, "src/missing.kt").is_none());
    }

    #[test]
    fn visible_rows_follow_open_path() {
        let tree = sample();
        let paths: Vec<&str> = visible(&tree, "src/main/Main.kt")
            .iter()
            .map(|node| node.path.as_str())
            .collect();
        assert_eq!(
            paths,
            vec![
                "src",
                "src/main",
                "src/main/Main.kt",
                "src/main/Util.kt",
                "src/test",
                "README.md",
            ]
        );
    }

    #[test]
    fn summary_counts_rows_and_expanded_ancestors() {
        let tree = vec![
            row("src", true, false),
            row("src/main", true, false),
            row("src/main/Main.kt", false, false),
            row("src/main/Other.kt", false, false),
        ];
        assert_eq!(
            summary(&tree, "src/main/Main.kt"),
            "4 row(s), 2 expanded for Main.kt"
        );
    }

    #[test]
    fn empty_tree_has_no_rows() {
        assert!(visible(&[], "Main.kt").is_empty());
        assert_eq!(reveal(&[], "Main.kt"), Vec::<TreeNode>::new());
        assert_eq!(summary(&[], "Main.kt"), "0 row(s), 0 expanded for Main.kt");
        assert!(selected(&[], "Main.kt").is_none());
        assert_eq!(index_of(&[], "Main.kt"), None);
    }
}
