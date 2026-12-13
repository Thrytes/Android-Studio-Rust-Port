//! Heap reference paths from an object to the nearest GC root.
//!
//! A heap dump gives the two things the Memory Profiler's "References" view
//! needs: directed edges between objects (`from` holds `to`) and the set of GC
//! roots. This module answers the question an object inspector actually asks -
//! *why is this object alive* - by walking the graph breadth-first from the
//! object to the closest root, then renders that chain with class names and
//! summarises the graph.
//!
//! Everything is `std`-only and never panics: cycles are cut by a visited set
//! and a caller-supplied limit bounds the search.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// One labelled hop of a reference path.
///
/// HPROF edges are plain id pairs, so [`path_to_root`] cannot label its hops.
/// Callers that do know the reference kind (a field read or an array index)
/// can describe it with this type; [`Step::label`] gives the display form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A field reference, e.g. `mContext`.
    Field(String),
    /// An array element reference, e.g. `[3]`.
    Array(usize),
}

impl Step {
    /// Short display form: the field name, or the index in brackets.
    pub fn label(&self) -> String {
        match self {
            Step::Field(name) => name.clone(),
            Step::Array(index) => format!("[{index}]"),
        }
    }
}

/// The reference graph of one heap snapshot.
///
/// `edges` are directed `(from, to)` pairs: the object `from` references the
/// object `to`. `roots` are the objects the GC treats as roots.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReferenceGraph {
    pub edges: Vec<(u64, u64)>,
    pub roots: Vec<u64>,
}

/// Shortest path from `object` to any GC root, as object ids.
///
/// The path includes both ends. Breadth-first search guarantees the first
/// root reached is a nearest one; neighbours are visited in id order so the
/// result is deterministic. `limit` caps the number of objects in the path:
/// a path longer than `limit` is not returned. Cycles are safe because each
/// object is expanded once.
pub fn path_to_root(graph: &ReferenceGraph, object: u64, limit: usize) -> Option<Vec<u64>> {
    if limit == 0 {
        return None;
    }
    let roots: BTreeSet<u64> = graph.roots.iter().copied().collect();
    let mut adjacency: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    for &(from, to) in &graph.edges {
        adjacency.entry(from).or_default().insert(to);
    }
    let mut parent: BTreeMap<u64, u64> = BTreeMap::new();
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    visited.insert(object);
    queue.push_back((object, 1usize));
    while let Some((node, length)) = queue.pop_front() {
        // BFS pops in path-length order, so the first root popped is nearest.
        if roots.contains(&node) {
            let mut path = vec![node];
            let mut current = node;
            while let Some(&previous) = parent.get(&current) {
                path.push(previous);
                current = previous;
            }
            path.reverse();
            return Some(path);
        }
        // Extending would make the path longer than the caller allows.
        if length >= limit {
            continue;
        }
        if let Some(neighbours) = adjacency.get(&node) {
            for &next in neighbours {
                if visited.insert(next) {
                    parent.insert(next, node);
                    queue.push_back((next, length + 1));
                }
            }
        }
    }
    None
}

/// Render a path as `Class.field -> Class -> Class (root)`.
///
/// Class names are printed verbatim, so a caller that knows the reference
/// field can pass `Main.activity` for a hop. The last element is the root and
/// is marked `(root)`; an id missing from `classes` is shown as `0x<id>` so a
/// gap in the class table stays visible instead of silently shortening the
/// path.
pub fn describe(path: &[u64], classes: &[(u64, String)]) -> String {
    let names: BTreeMap<u64, &str> = classes
        .iter()
        .map(|(id, name)| (*id, name.as_str()))
        .collect();
    let mut parts = Vec::with_capacity(path.len());
    for (index, id) in path.iter().enumerate() {
        let name = names
            .get(id)
            .copied()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("0x{id:x}"));
        if index + 1 == path.len() {
            parts.push(format!("{name} (root)"));
        } else {
            parts.push(name);
        }
    }
    parts.join(" -> ")
}

/// One-line graph overview, e.g. `4 edge(s) over 5 object(s) with 2 root(s)`.
///
/// Objects are distinct ids on either side of an edge plus every root; this is
/// what the display can label, not a claim about the whole heap.
pub fn summary(graph: &ReferenceGraph) -> String {
    let mut objects = BTreeSet::new();
    for &(from, to) in &graph.edges {
        objects.insert(from);
        objects.insert(to);
    }
    objects.extend(graph.roots.iter().copied());
    let roots = graph.roots.iter().copied().collect::<BTreeSet<_>>().len();
    format!(
        "{} edge(s) over {} object(s) with {} root(s)",
        graph.edges.len(),
        objects.len(),
        roots
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_graph(edges: &[(u64, u64)], roots: &[u64]) -> ReferenceGraph {
        ReferenceGraph {
            edges: edges.to_vec(),
            roots: roots.to_vec(),
        }
    }

    #[test]
    fn step_labels() {
        assert_eq!(Step::Field("mContext".to_string()).label(), "mContext");
        assert_eq!(Step::Array(3).label(), "[3]");
    }

    #[test]
    fn path_direct_to_root() {
        let graph = make_graph(&[(1, 2), (2, 3)], &[3]);
        assert_eq!(path_to_root(&graph, 1, 10), Some(vec![1, 2, 3]));
    }

    #[test]
    fn path_shortest_wins() {
        // 1 -> 3 -> 4 -> 5 is longer than 1 -> 2 -> 5; BFS must pick the latter
        // even though the long chain is written first.
        let graph = make_graph(&[(1, 3), (3, 4), (4, 5), (1, 2), (2, 5)], &[5]);
        assert_eq!(path_to_root(&graph, 1, 10), Some(vec![1, 2, 5]));
    }

    #[test]
    fn path_cycle_safe() {
        let graph = make_graph(&[(1, 2), (2, 3), (3, 1), (3, 4)], &[4]);
        assert_eq!(path_to_root(&graph, 1, 10), Some(vec![1, 2, 3, 4]));
    }

    #[test]
    fn path_limit() {
        let graph = make_graph(&[(1, 2), (2, 3), (3, 4)], &[4]);
        // Four objects are needed, so a three-object limit cannot reach it.
        assert_eq!(path_to_root(&graph, 1, 3), None);
        assert_eq!(path_to_root(&graph, 1, 4), Some(vec![1, 2, 3, 4]));
        assert_eq!(path_to_root(&graph, 1, 0), None);
    }

    #[test]
    fn path_object_is_root() {
        let graph = make_graph(&[], &[7]);
        assert_eq!(path_to_root(&graph, 7, 1), Some(vec![7]));
    }

    #[test]
    fn path_no_root() {
        let graph = make_graph(&[(1, 2), (2, 3)], &[]);
        assert_eq!(path_to_root(&graph, 1, 10), None);
        // Direction matters: edges only point from -> to.
        let graph = make_graph(&[(1, 2)], &[1]);
        assert_eq!(path_to_root(&graph, 2, 10), None);
    }

    #[test]
    fn describe_marks_root() {
        let path = [10, 20, 30];
        let classes = [
            (10, "Main.activity".to_string()),
            (20, "View.mContext".to_string()),
            (30, "Activity".to_string()),
        ];
        assert_eq!(
            describe(&path, &classes),
            "Main.activity -> View.mContext -> Activity (root)"
        );
    }

    #[test]
    fn describe_unknown_id() {
        assert_eq!(describe(&[40], &[]), "0x28 (root)");
        assert_eq!(describe(&[], &[]), "");
    }

    #[test]
    fn summary_counts_graph() {
        let graph = make_graph(&[(1, 2), (2, 3)], &[3, 3]);
        // A duplicated root is still one root.
        assert_eq!(
            summary(&graph),
            "2 edge(s) over 3 object(s) with 1 root(s)"
        );
        assert_eq!(summary(&ReferenceGraph::default()), "0 edge(s) over 0 object(s) with 0 root(s)");
    }

    #[test]
    fn empty() {
        assert_eq!(path_to_root(&ReferenceGraph::default(), 1, 5), None);
        assert!(describe(&[], &[]).is_empty());
        assert_eq!(summary(&ReferenceGraph::default()), "0 edge(s) over 0 object(s) with 0 root(s)");
    }
}
