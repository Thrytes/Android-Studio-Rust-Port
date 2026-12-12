//! One-level tree expansion for the project tree.
//!
//! The tree is a flat list of node paths such as `src` and `src/ui/Panel.kt`.
//! A node's parent is its path with the last `/` segment removed, so the
//! ancestor chain is derived from the path itself and no separate parent map
//! is needed. Expanding a node reveals its direct children only; deeper rows
//! stay hidden until every ancestor on the path is expanded.
//!
//! Everything is std only and free of crate references, so this file can be
//! compiled and tested on its own as a crate root.

/// Expansion state of the project tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeState {
    pub expanded: Vec<String>,
    pub selected: String,
}

/// Canonical expanded set: sorted and duplicate free.
///
/// `expanded` behaves like a set, so keeping one canonical order makes state
/// comparisons stable no matter how many times the user toggled a node.
fn normalize(mut nodes: Vec<String>) -> Vec<String> {
    nodes.sort_unstable();
    nodes.dedup();
    nodes
}

/// Parent path of `node`, or `None` when it is a root.
fn parent_of(node: &str) -> Option<&str> {
    node.rfind('/').map(|idx| &node[..idx])
}

/// Whether every ancestor of `node` is expanded.
///
/// One-level semantics: a row is visible only when the whole path above it is
/// open. A collapsed ancestor hides its entire subtree, not just its children.
fn ancestors_expanded(expanded: &[String], node: &str) -> bool {
    let mut parent = parent_of(node);
    while let Some(path) = parent {
        if !is_expanded(expanded, path) {
            return false;
        }
        parent = parent_of(path);
    }
    true
}

/// Expand the selected node when collapsed, collapse it otherwise.
pub fn toggle(state: &TreeState) -> TreeState {
    let mut expanded = state.expanded.clone();
    if is_expanded(&expanded, &state.selected) {
        expanded.retain(|entry| entry != &state.selected);
    } else {
        expanded.push(state.selected.clone());
    }
    TreeState {
        expanded: normalize(expanded),
        selected: state.selected.clone(),
    }
}

/// Add the selected node to the expanded set, leaving its children collapsed.
///
/// `children` is accepted for caller symmetry (the UI already knows them) but
/// is deliberately never added here: expanding one level must not open the
/// grandchildren as well.
pub fn expand_one(state: &TreeState, children: &[String]) -> TreeState {
    let _ = children;
    let mut expanded = state.expanded.clone();
    if !is_expanded(&expanded, &state.selected) {
        expanded.push(state.selected.clone());
    }
    TreeState {
        expanded: normalize(expanded),
        selected: state.selected.clone(),
    }
}

/// Remove the selected node from the expanded set.
pub fn collapse(state: &TreeState) -> TreeState {
    let mut expanded = state.expanded.clone();
    expanded.retain(|entry| entry != &state.selected);
    TreeState {
        expanded,
        selected: state.selected.clone(),
    }
}

/// Rows visible in the tree, in input order.
///
/// A row is visible when every ancestor is expanded. Root rows have no
/// ancestors and are always visible.
pub fn rows(tree: &[String], expanded: &[String]) -> Vec<String> {
    tree.iter()
        .filter(|node| ancestors_expanded(expanded, node))
        .cloned()
        .collect()
}

/// Whether `node` is in the expanded set.
pub fn is_expanded(expanded: &[String], node: &str) -> bool {
    expanded.iter().any(|entry| entry == node)
}

/// Status line, e.g. `3 node(s) expanded, selected src/ui`.
pub fn summary(state: &TreeState) -> String {
    format!(
        "{} node(s) expanded, selected {}",
        state.expanded.len(),
        state.selected
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn state(expanded: &[&str], selected: &str) -> TreeState {
        TreeState {
            expanded: names(expanded),
            selected: selected.to_string(),
        }
    }

    #[test]
    fn toggle_expands_collapsed_selection() {
        let out = toggle(&state(&[], "src"));
        assert_eq!(out.expanded, names(&["src"]));
        assert_eq!(out.selected, "src");
    }

    #[test]
    fn toggle_collapses_expanded_selection() {
        let out = toggle(&state(&["lib", "src"], "src"));
        assert_eq!(out.expanded, names(&["lib"]));
    }

    #[test]
    fn toggle_keeps_expanded_sorted_and_deduped() {
        let out = toggle(&state(&["src", "lib", "src"], "ui"));
        assert_eq!(out.expanded, names(&["lib", "src", "ui"]));
    }

    #[test]
    fn expand_one_leaves_children_collapsed() {
        let tree = names(&["src", "src/main.rs", "src/ui", "src/ui/Panel.kt"]);
        let children = names(&["src/main.rs", "src/ui"]);
        let out = expand_one(&state(&[], "src"), &children);
        assert_eq!(out.expanded, names(&["src"]));
        // One level: the direct children show, the grandchild stays hidden.
        assert_eq!(
            rows(&tree, &out.expanded),
            names(&["src", "src/main.rs", "src/ui"])
        );
    }

    #[test]
    fn expand_one_is_idempotent() {
        let out = expand_one(&state(&["src"], "src"), &[]);
        assert_eq!(out.expanded, names(&["src"]));
    }

    #[test]
    fn collapse_removes_selected_only() {
        let out = collapse(&state(&["lib", "src"], "src"));
        assert_eq!(out.expanded, names(&["lib"]));
        assert_eq!(out.selected, "src");
    }

    #[test]
    fn is_expanded_checks_membership() {
        let expanded = names(&["a"]);
        assert!(is_expanded(&expanded, "a"));
        assert!(!is_expanded(&expanded, "b"));
    }

    #[test]
    fn rows_shows_direct_children_of_expanded_node() {
        let tree = names(&["src", "src/main.rs", "src/ui", "lib"]);
        assert_eq!(
            rows(&tree, &names(&["src"])),
            names(&["src", "src/main.rs", "src/ui", "lib"])
        );
        // Collapsed: only the roots remain.
        assert_eq!(rows(&tree, &[]), names(&["src", "lib"]));
    }

    #[test]
    fn rows_nested_two_levels_need_every_ancestor() {
        let tree = names(&[
            "src",
            "src/ui",
            "src/ui/Panel.kt",
            "src/ui/dialog",
            "src/ui/dialog/Confirm.kt",
            "src/main.rs",
        ]);
        // `src` open only: `src/ui` is visible but its children are not.
        assert_eq!(
            rows(&tree, &names(&["src"])),
            names(&["src", "src/ui", "src/main.rs"])
        );
        // Both levels open: the grandchildren appear.
        assert_eq!(
            rows(&tree, &names(&["src", "src/ui"])),
            names(&[
                "src",
                "src/ui",
                "src/ui/Panel.kt",
                "src/ui/dialog",
                "src/main.rs"
            ])
        );
        // A collapsed middle node still hides its subtree.
        assert_eq!(
            rows(&tree, &names(&["src", "src/ui/dialog"])),
            names(&["src", "src/ui", "src/main.rs"])
        );
    }

    #[test]
    fn summary_reports_count_and_selection() {
        let out = summary(&state(&["lib", "src"], "src"));
        assert_eq!(out, "2 node(s) expanded, selected src");
    }

    #[test]
    fn empty_state_is_harmless() {
        let empty = state(&[], "");
        assert!(rows(&[], &empty.expanded).is_empty());
        assert!(!is_expanded(&empty.expanded, "x"));
        assert_eq!(summary(&empty), "0 node(s) expanded, selected ");
        assert_eq!(collapse(&empty), empty);
    }
}
