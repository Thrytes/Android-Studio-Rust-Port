//! Package-tree compaction for the project view.
//!
//! Android projects produce long runs of single-child packages
//! (`com.example.app.feature.detail`), which waste one row per level in the
//! project tree. This module builds the package tree from dotted names,
//! collapses those chains into one row, and expands them again as soon as a
//! sibling package appears.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/compactpackages.rs`).

/// One package in the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageNode {
    /// Dotted name after compaction (`a.b.c`); empty for the synthetic root.
    pub name: String,
    /// Nested packages, always sorted by name.
    pub children: Vec<PackageNode>,
}

/// Build the package tree for dotted package names.
///
/// The returned node is a synthetic root with an empty name; its children are
/// the top-level packages. Repeated paths and shared prefixes produce one node,
/// not duplicates.
pub fn from_paths(paths: &[String]) -> PackageNode {
    let mut root = PackageNode {
        name: String::new(),
        children: Vec::new(),
    };
    for path in paths {
        let segments: Vec<&str> = path
            .split('.')
            .filter(|segment| !segment.is_empty())
            .collect();
        insert(&mut root, &segments);
    }
    sort_children(&mut root);
    root
}

/// Insert one package path, reusing nodes that already exist.
fn insert(node: &mut PackageNode, segments: &[&str]) {
    let Some((first, rest)) = segments.split_first() else {
        return;
    };
    // Reuse the child with this name so two paths sharing a prefix stay one branch.
    let index = match node.children.iter().position(|child| child.name == *first) {
        Some(index) => index,
        None => {
            node.children.push(PackageNode {
                name: (*first).to_string(),
                children: Vec::new(),
            });
            node.children.len() - 1
        }
    };
    insert(&mut node.children[index], rest);
}

/// Sort every level so the tree order is stable regardless of input order.
fn sort_children(node: &mut PackageNode) {
    node.children
        .sort_by(|left, right| left.name.cmp(&right.name));
    for child in &mut node.children {
        sort_children(child);
    }
}

/// Collapse single-child package chains into dotted names.
///
/// `a` -> `b` -> `c` becomes `a.b.c`. A node with more than one child keeps its
/// children separate, which is exactly the "expand when a sibling appears"
/// behaviour. The synthetic root is never collapsed: it is the container that
/// defines "top-level".
pub fn compact(node: &PackageNode) -> PackageNode {
    let mut result = PackageNode {
        name: node.name.clone(),
        children: node.children.iter().map(compact).collect(),
    };
    if result.name.is_empty() {
        return result;
    }
    // Keep folding while there is exactly one child: after each merge the new
    // node may again have a single child.
    while result.children.len() == 1 {
        let child = result.children.pop().expect("length checked");
        result.name.push('.');
        result.name.push_str(&child.name);
        result.children = child.children;
    }
    result
}

/// Depth-indented rows for display: `(depth, name)` in tree order.
///
/// The synthetic root gets no row and consumes no depth, so top-level packages
/// start at `depth`.
pub fn flatten(node: &PackageNode, depth: usize) -> Vec<(usize, String)> {
    let mut rows = Vec::new();
    collect_rows(node, depth, &mut rows);
    rows
}

/// Append one node and its descendants to `rows`.
fn collect_rows(node: &PackageNode, depth: usize, rows: &mut Vec<(usize, String)>) {
    let child_depth = if node.name.is_empty() {
        // The root only groups top-level packages; showing an empty row (and
        // indenting everything under it) would waste a level.
        depth
    } else {
        rows.push((depth, node.name.clone()));
        depth + 1
    };
    for child in &node.children {
        collect_rows(child, child_depth, rows);
    }
}

/// Number of package nodes, excluding the synthetic root.
pub fn count(node: &PackageNode) -> usize {
    let own = if node.name.is_empty() { 0 } else { 1 };
    own + node.children.iter().map(count).sum::<usize>()
}

/// One-line counts, e.g. `5 package(s), 2 top-level`.
pub fn summary(node: &PackageNode) -> String {
    let top_level = if node.name.is_empty() {
        node.children.len()
    } else {
        1
    };
    format!("{} package(s), {} top-level", count(node), top_level)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    fn names(nodes: &[PackageNode]) -> Vec<&str> {
        nodes.iter().map(|node| node.name.as_str()).collect()
    }

    #[test]
    fn from_paths_builds_sorted_tree_for_two_packages() {
        let tree = from_paths(&paths(&["com.example", "com.demo"]));
        assert_eq!(tree.name, "");
        assert_eq!(tree.children.len(), 1);
        assert_eq!(tree.children[0].name, "com");
        // Sorted, not input order.
        assert_eq!(names(&tree.children[0].children), vec!["demo", "example"]);
    }

    #[test]
    fn nested_single_child_is_compacted() {
        let tree = compact(&from_paths(&paths(&["a.b.c.d"])));
        assert_eq!(tree.children.len(), 1);
        assert_eq!(tree.children[0].name, "a.b.c.d");
        assert!(tree.children[0].children.is_empty());
    }

    #[test]
    fn sibling_packages_expand_instead_of_compacting() {
        let tree = compact(&from_paths(&paths(&["a.b.c", "a.b.d"])));
        assert_eq!(tree.children.len(), 1);
        // `a` still folds `b`, but `b` cannot fold either sibling.
        assert_eq!(tree.children[0].name, "a.b");
        assert_eq!(names(&tree.children[0].children), vec!["c", "d"]);
    }

    #[test]
    fn compaction_applies_recursively() {
        let tree = compact(&from_paths(&paths(&["a.b.c.d", "a.b.e.f"])));
        assert_eq!(tree.children.len(), 1);
        let shared = &tree.children[0];
        assert_eq!(shared.name, "a.b");
        // Each branch past the split compacts on its own.
        assert_eq!(names(&shared.children), vec!["c.d", "e.f"]);
    }

    #[test]
    fn flatten_reports_depth_and_name() {
        let tree = compact(&from_paths(&paths(&["a.b.c", "a.b.d"])));
        assert_eq!(
            flatten(&tree, 0),
            vec![
                (0, "a.b".to_string()),
                (1, "c".to_string()),
                (1, "d".to_string()),
            ]
        );
    }

    #[test]
    fn count_excludes_the_root() {
        let tree = from_paths(&paths(&["a.b.c", "d.e"]));
        assert_eq!(count(&tree), 5);
        // Compaction displays each chain as one row.
        assert_eq!(count(&compact(&tree)), 2);
    }

    #[test]
    fn summary_reports_packages_and_top_level() {
        let tree = from_paths(&paths(&["a.b.c", "d.e"]));
        assert_eq!(summary(&tree), "5 package(s), 2 top-level");
        assert_eq!(summary(&compact(&tree)), "2 package(s), 2 top-level");
    }

    #[test]
    fn empty_input_yields_empty_root() {
        let tree = from_paths(&[]);
        assert_eq!(tree.name, "");
        assert!(tree.children.is_empty());
        assert_eq!(count(&tree), 0);
        assert!(flatten(&tree, 0).is_empty());
        assert_eq!(summary(&tree), "0 package(s), 0 top-level");
        assert!(compact(&tree).children.is_empty());
    }

    #[test]
    fn duplicate_and_blank_segments_do_not_create_duplicates() {
        let tree = from_paths(&paths(&["a.b", "a.b", "a..b"]));
        assert_eq!(tree.children.len(), 1);
        assert_eq!(tree.children[0].name, "a");
        assert_eq!(names(&tree.children[0].children), vec!["b"]);
    }
}
