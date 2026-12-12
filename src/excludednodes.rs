//! Excluded nodes in the project tree: an excluded folder can be revealed in
//! the tree while it stays outside the search index.
//!
//! A node is one path in the tree plus whether an exclusion covers it. The
//! exclusion check compares whole path segments case-insensitively, so
//! `build` covers `build/output` but not `builder`. Revealing excluded rows is
//! a display choice only: [`indexed`] always drops them, so a revealed folder
//! is never searched.
//!
//! This module is deliberately standalone: it uses only `std`, so it can also
//! be compiled as its own crate root.

/// One row of the project tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    /// Path as supplied by the caller, so the row still opens the file.
    pub path: String,
    /// Whether an excluded folder covers this path.
    pub excluded: bool,
}

/// Normalize one path for comparison.
fn normalize(path: &str) -> String {
    // Paths come from Windows, are hand-edited in settings, and may carry a
    // trailing separator; none of that should change which folder they name.
    let slashed = path.trim().replace('\\', "/");
    slashed.trim_end_matches('/').to_string()
}

/// Whether `node_path` is `folder` or lives inside it, ignoring case.
///
/// Comparison is per segment: `build` matches `build/out` but not `builder`,
/// and only from the start of the path, so `src/build` is not covered.
pub fn is_within(node_path: &str, folder: &str) -> bool {
    let path = normalize(node_path).to_lowercase();
    let folder = normalize(folder).to_lowercase();
    // An empty folder would be a prefix of every path, so it is ignored
    // rather than silently excluding the whole workspace.
    if path.is_empty() || folder.is_empty() {
        return false;
    }
    path.strip_prefix(folder.as_str())
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Build one node per path, flagging paths covered by an exclusion.
///
/// The result is sorted by path so the tree rows are stable regardless of the
/// order the caller collected the paths in.
pub fn build(paths: &[String], excluded: &[String]) -> Vec<Node> {
    let mut nodes: Vec<Node> = paths
        .iter()
        .map(|path| Node {
            path: path.clone(),
            excluded: excluded.iter().any(|folder| is_within(path, folder)),
        })
        .collect();
    nodes.sort_by(|left, right| left.path.cmp(&right.path));
    nodes
}

/// Nodes that are not excluded, in their original order.
///
/// This is the search index view: revealing excluded rows in the tree does
/// not feed them back into search.
pub fn indexed<'a>(nodes: &'a [Node]) -> Vec<&'a Node> {
    nodes.iter().filter(|node| !node.excluded).collect()
}

/// Whether a node is shown, given the tree's "show excluded" toggle.
pub fn visible(node: &Node, show_excluded: bool) -> bool {
    show_excluded || !node.excluded
}

/// Flat tree rows as `(depth, last segment, excluded)`.
///
/// Depth is the number of parent segments, so a top-level path is 0. Excluded
/// rows are skipped unless `show_excluded` is set.
pub fn tree_rows(nodes: &[Node], show_excluded: bool) -> Vec<(usize, String, bool)> {
    nodes
        .iter()
        .filter(|node| visible(node, show_excluded))
        .map(|node| {
            let path = normalize(&node.path);
            let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
            let depth = segments.len().saturating_sub(1);
            let name = segments.last().copied().unwrap_or("").to_string();
            (depth, name, node.excluded)
        })
        .collect()
}

/// One-line tree summary, e.g. `12 node(s), 4 excluded, 8 shown`.
pub fn summary(nodes: &[Node], show_excluded: bool) -> String {
    let excluded = nodes.iter().filter(|node| node.excluded).count();
    // Count through `visible` so the summary always agrees with the rows.
    let shown = nodes
        .iter()
        .filter(|node| visible(node, show_excluded))
        .count();
    format!(
        "{} node(s), {} excluded, {} shown",
        nodes.len(),
        excluded,
        shown
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn node(path: &str, excluded: bool) -> Node {
        Node {
            path: path.to_string(),
            excluded,
        }
    }

    #[test]
    fn build_flags_descendants_and_not_siblings() {
        let paths = strings(&["src/main.rs", "builder", "build/output", "build"]);
        let excluded = strings(&["build"]);
        let nodes = build(&paths, &excluded);
        let flags: Vec<(&str, bool)> = nodes
            .iter()
            .map(|node| (node.path.as_str(), node.excluded))
            .collect();
        assert_eq!(
            flags,
            vec![
                ("build", true),
                ("build/output", true),
                ("builder", false),
                ("src/main.rs", false),
            ]
        );
    }

    #[test]
    fn build_ignores_case_and_separators() {
        let paths = strings(&["BUILD\\Dumps\\x.txt", "build/dumps2/y.txt"]);
        let excluded = strings(&["Build/Dumps/"]);
        let nodes = build(&paths, &excluded);
        assert!(nodes[0].excluded);
        assert!(!nodes[1].excluded);
    }

    #[test]
    fn is_within_checks_segment_boundaries() {
        assert!(is_within("build/output", "build"));
        assert!(is_within("build", "build"));
        assert!(is_within("Build/Output", "build"));
        assert!(!is_within("builder", "build"));
        assert!(!is_within("src/build/output", "build"));
        assert!(!is_within("build/output", ""));
    }

    #[test]
    fn indexed_filters_excluded_and_keeps_order() {
        let nodes = vec![
            node("a", false),
            node("b", true),
            node("c", false),
        ];
        let kept: Vec<&str> = indexed(&nodes)
            .iter()
            .map(|node| node.path.as_str())
            .collect();
        assert_eq!(kept, vec!["a", "c"]);
    }

    #[test]
    fn tree_rows_hide_excluded_by_default() {
        let nodes = vec![node("a", false), node("a/b", true), node("a/c", false)];
        assert_eq!(
            tree_rows(&nodes, false),
            vec![(0, "a".to_string(), false), (1, "c".to_string(), false)]
        );
        assert_eq!(
            tree_rows(&nodes, true),
            vec![
                (0, "a".to_string(), false),
                (1, "b".to_string(), true),
                (1, "c".to_string(), false),
            ]
        );
    }

    #[test]
    fn tree_rows_handle_windows_separators() {
        let nodes = vec![node("src\\main\\Main.kt", false)];
        assert_eq!(
            tree_rows(&nodes, false),
            vec![(2, "Main.kt".to_string(), false)]
        );
    }

    #[test]
    fn visible_respects_the_toggle() {
        assert!(visible(&node("a", false), false));
        assert!(!visible(&node("b", true), false));
        assert!(visible(&node("b", true), true));
    }

    #[test]
    fn summary_counts_both_modes() {
        let nodes = vec![node("a", false), node("b", true), node("c", false)];
        assert_eq!(summary(&nodes, false), "3 node(s), 1 excluded, 2 shown");
        assert_eq!(summary(&nodes, true), "3 node(s), 1 excluded, 3 shown");
    }

    #[test]
    fn empty_inputs_are_harmless() {
        assert!(build(&[], &[]).is_empty());
        assert!(indexed(&[]).is_empty());
        assert!(tree_rows(&[], true).is_empty());
        assert_eq!(summary(&[], false), "0 node(s), 0 excluded, 0 shown");
    }
}
