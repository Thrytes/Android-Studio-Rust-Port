//! Top-down and bottom-up views of one recording.
//!
//! A recording is a list of samples, each a root-first stack of frames plus
//! how often it occurred. Collapsing consecutive frames into aggregate
//! caller -> callee [`Edge`]s gives one call graph that both views share:
//! top-down groups by calling path from a root, bottom-up walks the same
//! edges from a leaf back through its callers. Counts are samples, so a
//! frame's inclusive count is how many samples passed through it.
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

use std::collections::{BTreeMap, BTreeSet};

/// One aggregated caller -> callee transition.
///
/// `count` is the number of samples that took this exact call, summed over
/// every stack where the two frames were consecutive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub parent: String,
    pub child: String,
    pub count: u32,
}

/// Aggregate consecutive frames from `samples` into edges.
///
/// Each sample is `(frames root-first, count)`; every consecutive pair adds
/// `count` to that call. Stacks with a single frame contribute no edges.
/// The result is deduplicated and sorted by parent, then child.
pub fn from_samples(samples: &[(Vec<String>, u32)]) -> Vec<Edge> {
    collect(samples.iter().flat_map(|(frames, count)| {
        frames
            .windows(2)
            .map(move |pair| (pair[0].clone(), pair[1].clone(), *count))
    }))
}

/// Combine two edge lists, adding counts for the same `(parent, child)`.
///
/// The result is deduplicated and sorted by parent, then child, so merged
/// recordings always render in the same order.
pub fn merge(edges: &[Edge], other: &[Edge]) -> Vec<Edge> {
    collect(
        edges
            .iter()
            .chain(other)
            .map(|edge| (edge.parent.clone(), edge.child.clone(), edge.count)),
    )
}

/// Depth-first rows `(depth, frame, inclusive count)` below `root`.
///
/// Children are visited most expensive first, then by name. The root's
/// inclusive count is the total of its outgoing calls; a child's is the
/// count of the call that reached it, which can exceed the sum of its own
/// children when stacks end there. Unknown roots yield no rows.
pub fn top_down(edges: &[Edge], root: &str) -> Vec<(usize, String, u32)> {
    let edges = normalized(edges);
    if !is_frame(&edges, root) {
        return Vec::new();
    }
    let children = adjacency(&edges, true);
    walk_tree(root, outgoing_total(&children, root), &children)
}

/// The same rows as [`top_down`], but walked from `leaf` up through callers.
///
/// Callers are visited most expensive first, then by name. The leaf's
/// inclusive count is the total of its incoming calls. Unknown leaves yield
/// no rows.
pub fn bottom_up(edges: &[Edge], leaf: &str) -> Vec<(usize, String, u32)> {
    let edges = normalized(edges);
    if !is_frame(&edges, leaf) {
        return Vec::new();
    }
    let parents = adjacency(&edges, false);
    walk_tree(leaf, outgoing_total(&parents, leaf), &parents)
}

/// Direct parents of `target`, most expensive first, then by name.
pub fn callers(edges: &[Edge], target: &str) -> Vec<(String, u32)> {
    neighbours(edges, target, false)
}

/// Direct children of `target`, most expensive first, then by name.
pub fn callees(edges: &[Edge], target: &str) -> Vec<(String, u32)> {
    neighbours(edges, target, true)
}

/// One line describing the graph: edges, unique frames and total samples.
///
/// Samples are the counts leaving the roots (frames that are never a child),
/// so a graph that is one big cycle and has no root reports zero.
pub fn summary(edges: &[Edge]) -> String {
    let edges = normalized(edges);
    let mut frames: BTreeSet<&str> = BTreeSet::new();
    let mut children: BTreeSet<&str> = BTreeSet::new();
    for edge in &edges {
        frames.insert(edge.parent.as_str());
        frames.insert(edge.child.as_str());
        children.insert(edge.child.as_str());
    }
    let samples = edges
        .iter()
        .filter(|edge| !children.contains(edge.parent.as_str()))
        .fold(0u32, |sum, edge| sum.saturating_add(edge.count));
    format!(
        "{} edge(s), {} frame(s), {} sample(s)",
        edges.len(),
        frames.len(),
        samples
    )
}

/// Aggregate `(parent, child, count)` triples, saturating on overflow.
///
/// `BTreeMap` iterates in key order, which is exactly the sorted
/// by-parent-then-child output every view expects.
fn collect(pairs: impl Iterator<Item = (String, String, u32)>) -> Vec<Edge> {
    let mut totals: BTreeMap<(String, String), u32> = BTreeMap::new();
    for (parent, child, count) in pairs {
        let total = totals.entry((parent, child)).or_insert(0);
        *total = total.saturating_add(count);
    }
    totals
        .into_iter()
        .map(|((parent, child), count)| Edge {
            parent,
            child,
            count,
        })
        .collect()
}

/// [`merge`] against nothing: dedupe and sort without a second list.
fn normalized(edges: &[Edge]) -> Vec<Edge> {
    collect(
        edges
            .iter()
            .map(|edge| (edge.parent.clone(), edge.child.clone(), edge.count)),
    )
}

/// True when `name` appears on either end of an edge.
fn is_frame(edges: &[Edge], name: &str) -> bool {
    edges
        .iter()
        .any(|edge| edge.parent == name || edge.child == name)
}

/// Call graph grouped by one end of each edge.
///
/// `forward` groups by parent (children), otherwise by child (callers). Each
/// list is sorted most expensive first, then by name, so a view is stable.
fn adjacency(edges: &[Edge], forward: bool) -> BTreeMap<String, Vec<(String, u32)>> {
    let mut map: BTreeMap<String, Vec<(String, u32)>> = BTreeMap::new();
    for edge in edges {
        let (from, to) = if forward {
            (&edge.parent, &edge.child)
        } else {
            (&edge.child, &edge.parent)
        };
        map.entry(from.clone())
            .or_default()
            .push((to.clone(), edge.count));
    }
    for list in map.values_mut() {
        list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    }
    map
}

/// Sum of the calls leaving `frame`: its inclusive count as a view root.
fn outgoing_total(next: &BTreeMap<String, Vec<(String, u32)>>, frame: &str) -> u32 {
    next.get(frame).map_or(0, |list| {
        list.iter()
            .fold(0u32, |sum, (_, count)| sum.saturating_add(*count))
    })
}

/// One end of `target`'s edges as `(name, count)`, most expensive first.
fn neighbours(edges: &[Edge], target: &str, forward: bool) -> Vec<(String, u32)> {
    let mut totals: BTreeMap<String, u32> = BTreeMap::new();
    for edge in edges {
        let (from, to) = if forward {
            (&edge.parent, &edge.child)
        } else {
            (&edge.child, &edge.parent)
        };
        if from == target {
            let total = totals.entry(to.clone()).or_insert(0);
            *total = total.saturating_add(edge.count);
        }
    }
    let mut list: Vec<(String, u32)> = totals.into_iter().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list
}

/// Pre-order rows from `start`, guarding against cycles on the current path.
fn walk_tree(
    start: &str,
    inclusive: u32,
    next: &BTreeMap<String, Vec<(String, u32)>>,
) -> Vec<(usize, String, u32)> {
    let mut rows = Vec::new();
    let mut path = Vec::new();
    push_rows(start, inclusive, 0, next, &mut path, &mut rows);
    rows
}

/// Append `frame` and its subtree to `rows`.
fn push_rows(
    frame: &str,
    inclusive: u32,
    depth: usize,
    next: &BTreeMap<String, Vec<(String, u32)>>,
    path: &mut Vec<String>,
    rows: &mut Vec<(usize, String, u32)>,
) {
    rows.push((depth, frame.to_string(), inclusive));
    // Recursion shows up as a cycle: repeat the frame once, then stop.
    if path.iter().any(|seen| seen == frame) {
        return;
    }
    path.push(frame.to_string());
    if let Some(children) = next.get(frame) {
        for (child, count) in children {
            push_rows(child, *count, depth + 1, next, path, rows);
        }
    }
    path.pop();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(frames: &[&str], count: u32) -> (Vec<String>, u32) {
        (
            frames.iter().map(|frame| frame.to_string()).collect(),
            count,
        )
    }

    fn edge(parent: &str, child: &str, count: u32) -> Edge {
        Edge {
            parent: parent.to_string(),
            child: child.to_string(),
            count,
        }
    }

    /// `main -> load -> parse` and `main -> save`, with duplicate stacks and
    /// one single-frame stack that must not create an edge.
    fn recording() -> Vec<Edge> {
        from_samples(&[
            sample(&["main", "load", "parse"], 3),
            sample(&["main", "load", "parse"], 2),
            sample(&["main", "save"], 4),
            sample(&["main"], 9),
        ])
    }

    #[test]
    fn from_samples_merges_duplicate_edges() {
        assert_eq!(
            recording(),
            vec![
                edge("load", "parse", 5),
                edge("main", "load", 5),
                edge("main", "save", 4),
            ]
        );
    }

    #[test]
    fn merge_adds_counts() {
        let merged = merge(
            &[edge("main", "load", 5), edge("main", "save", 4)],
            &[edge("main", "load", 2), edge("load", "parse", 1)],
        );
        assert_eq!(
            merged,
            vec![
                edge("load", "parse", 1),
                edge("main", "load", 7),
                edge("main", "save", 4),
            ]
        );
    }

    #[test]
    fn top_down_walks_children_most_expensive_first() {
        assert_eq!(
            top_down(&recording(), "main"),
            vec![
                (0, "main".to_string(), 9),
                (1, "load".to_string(), 5),
                (2, "parse".to_string(), 5),
                (1, "save".to_string(), 4),
            ]
        );
    }

    #[test]
    fn bottom_up_walks_callers_from_leaf() {
        assert_eq!(
            bottom_up(&recording(), "parse"),
            vec![
                (0, "parse".to_string(), 5),
                (1, "load".to_string(), 5),
                (2, "main".to_string(), 5),
            ]
        );
    }

    #[test]
    fn callers_lists_direct_parents() {
        let edges = vec![
            edge("a", "target", 3),
            edge("b", "target", 7),
            edge("target", "c", 2),
        ];
        assert_eq!(
            callers(&edges, "target"),
            vec![("b".to_string(), 7), ("a".to_string(), 3)]
        );
    }

    #[test]
    fn callees_lists_direct_children() {
        let edges = vec![
            edge("target", "a", 3),
            edge("target", "b", 7),
            edge("target", "c", 2),
        ];
        assert_eq!(
            callees(&edges, "target"),
            vec![
                ("b".to_string(), 7),
                ("a".to_string(), 3),
                ("c".to_string(), 2),
            ]
        );
    }

    #[test]
    fn summary_counts_edges_frames_and_samples() {
        let edges = vec![
            edge("main", "load", 60),
            edge("main", "save", 40),
            edge("load", "parse", 25),
            edge("load", "cache", 15),
        ];
        assert_eq!(summary(&edges), "4 edge(s), 5 frame(s), 100 sample(s)");
        assert_eq!(summary(&[]), "0 edge(s), 0 frame(s), 0 sample(s)");
    }

    #[test]
    fn unknown_root_or_leaf_is_empty() {
        let edges = recording();
        assert!(top_down(&edges, "missing").is_empty());
        assert!(bottom_up(&edges, "missing").is_empty());
    }
}
