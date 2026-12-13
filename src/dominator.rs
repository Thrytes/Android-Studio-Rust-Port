//! Heap dominator tree over a retained object graph.
//!
//! A heap dump is a directed graph: every object carries a shallow size and
//! edges point from an object to the objects it references. The retained size
//! of an object answers "how many bytes would be freed if it disappeared?" by
//! summing the shallow sizes that become unreachable once it is removed.
//!
//! Object id `1` is the root by convention. Reachability always starts there,
//! and `dominator` treats the root as dominating every reachable object.

use std::collections::{BTreeMap, BTreeSet};

/// Root object id by convention for every entry point in this module.
const ROOT: u64 = 1;

/// One heap object: stable id, class name and its own shallow size in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object {
    /// Unique object id from the heap dump.
    pub id: u64,
    /// Class name, e.g. `com.app.Foo`.
    pub class: String,
    /// Bytes owned by the object itself, excluding referenced objects.
    pub shallow: u64,
}

/// A reference from one object to another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    /// Object holding the reference.
    pub from: u64,
    /// Object being referenced.
    pub to: u64,
}

/// Parse `123 com.app.Foo 64` lines into objects, sorted by id.
///
/// Malformed lines are skipped: a truncated dump should still yield the
/// objects that did parse instead of losing the whole graph.
pub fn parse_objects(text: &str) -> Vec<Object> {
    let mut objects: Vec<Object> = text
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let id = parts.next()?.parse().ok()?;
            let class = parts.next()?.to_string();
            let shallow = parts.next()?.parse().ok()?;
            Some(Object { id, class, shallow })
        })
        .collect();
    objects.sort_by_key(|object| object.id);
    objects
}

/// Parse `123 -> 456` lines into edges, sorted by source then target.
///
/// Lines without the `->` separator are ignored, matching `parse_objects`.
pub fn parse_edges(text: &str) -> Vec<Edge> {
    let mut edges: Vec<Edge> = text
        .lines()
        .filter_map(|line| {
            let (from, to) = line.split_once("->")?;
            Some(Edge {
                from: from.trim().parse().ok()?,
                to: to.trim().parse().ok()?,
            })
        })
        .collect();
    edges.sort_by_key(|edge| (edge.from, edge.to));
    edges
}

/// Reference lists keyed by source object.
fn adjacency(edges: &[Edge]) -> BTreeMap<u64, Vec<u64>> {
    let mut graph: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for edge in edges {
        graph.entry(edge.from).or_default().push(edge.to);
    }
    graph
}

/// Ids reachable from `root` when `removed` is treated as absent.
///
/// Removing the root itself leaves nothing reachable, so that case returns an
/// empty set without walking the graph.
fn reachable(edges: &[Edge], root: u64, removed: Option<u64>) -> BTreeSet<u64> {
    let mut visited = BTreeSet::new();
    if removed == Some(root) {
        return visited;
    }
    let graph = adjacency(edges);
    let mut stack = vec![root];
    visited.insert(root);
    while let Some(id) = stack.pop() {
        if let Some(targets) = graph.get(&id) {
            for &target in targets {
                // Skip the removed object entirely, as if its edges vanished.
                if Some(target) == removed || !visited.insert(target) {
                    continue;
                }
                stack.push(target);
            }
        }
    }
    visited
}

/// Sum shallow sizes for the given ids; ids without an object contribute 0.
fn shallow_sum(objects: &[Object], ids: &BTreeSet<u64>) -> u64 {
    let sizes: BTreeMap<u64, u64> = objects
        .iter()
        .map(|object| (object.id, object.shallow))
        .collect();
    ids.iter()
        .map(|id| sizes.get(id).copied().unwrap_or(0))
        .sum()
}

/// Shallow bytes reachable from `root` after `removed` is deleted.
fn reachable_shallow(
    edges: &[Edge],
    objects: &[Object],
    root: u64,
    removed: Option<u64>,
) -> u64 {
    shallow_sum(objects, &reachable(edges, root, removed))
}

/// Retained size per object id, sorted by id.
///
/// Retained size is the bytes that become unreachable when the object is
/// removed: total reachable shallow bytes minus what the root still reaches
/// afterwards. Unreachable objects retain nothing, and the root retains the
/// whole reachable graph.
pub fn retained_sizes(edges: &[Edge], objects: &[Object], root: u64) -> Vec<(u64, u64)> {
    let total = reachable_shallow(edges, objects, root, None);
    let mut ids: Vec<u64> = objects.iter().map(|object| object.id).collect();
    ids.sort_unstable();
    ids.into_iter()
        .map(|id| {
            let remaining = reachable_shallow(edges, objects, root, Some(id));
            // Remaining is a subset of the reachable graph, so this cannot wrap.
            (id, total - remaining)
        })
        .collect()
}

/// Strict dominator of `target`: the smallest-retained node whose removal
/// disconnects it, ties broken by smallest id.
///
/// Returns `None` for the root itself and for objects the root cannot reach.
pub fn dominator(edges: &[Edge], objects: &[Object], target: u64) -> Option<u64> {
    if target == ROOT {
        return None;
    }
    if !reachable(edges, ROOT, None).contains(&target) {
        return None;
    }
    let total = reachable_shallow(edges, objects, ROOT, None);
    let mut candidates = retained_sizes(edges, objects, ROOT);
    // The root always dominates every reachable object, even if it is absent
    // from the object list.
    if !candidates.iter().any(|&(id, _)| id == ROOT) {
        candidates.push((ROOT, total));
    }
    let mut best: Option<(u64, u64)> = None; // (retained size, id)
    for (id, size) in candidates {
        // Every node "dominates" itself; the useful answer is a strict one.
        if id == target || reachable(edges, ROOT, Some(id)).contains(&target) {
            continue;
        }
        let better = match best {
            None => true,
            Some((best_size, best_id)) => {
                size < best_size || (size == best_size && id < best_id)
            }
        };
        if better {
            best = Some((size, id));
        }
    }
    best.map(|(_, id)| id)
}

/// Whether `dominator_id` retains more than its own shallow size.
///
/// A true result means the object really dominates something: removing it
/// frees bytes beyond itself. Uses id 1 as the root.
pub fn verify(edges: &[Edge], objects: &[Object], dominator_id: u64) -> bool {
    let shallow = objects
        .iter()
        .find(|object| object.id == dominator_id)
        .map(|object| object.shallow)
        .unwrap_or(0);
    let retained = retained_sizes(edges, objects, ROOT)
        .into_iter()
        .find(|&(id, _)| id == dominator_id)
        .map(|(_, size)| size)
        .unwrap_or(0);
    retained > shallow
}

/// One-line graph description, e.g. `5 object(s), 6 edge(s), root 1`.
pub fn summary(objects: &[Object], edges: &[Edge]) -> String {
    format!(
        "{} object(s), {} edge(s), root {}",
        objects.len(),
        edges.len(),
        ROOT
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Chain graph: 1 -> 2 -> 3 -> 4 with distinct shallow sizes.
    fn heap() -> (Vec<Object>, Vec<Edge>) {
        let objects = parse_objects("4 leaf 8\n3 child 64\n1 root 16\n2 parent 32");
        let edges = parse_edges("3 -> 4\n1 -> 2\n2 -> 3");
        (objects, edges)
    }

    fn retained(objects: &[Object], edges: &[Edge], id: u64) -> u64 {
        retained_sizes(edges, objects, ROOT)
            .into_iter()
            .find(|&(object_id, _)| object_id == id)
            .map(|(_, size)| size)
            .unwrap_or(0)
    }

    #[test]
    fn parses_objects_sorted_by_id() {
        let objects = parse_objects("4 leaf 8\n3 child 64\n1 root 16\n2 parent 32\nbroken");
        assert_eq!(objects.len(), 4);
        assert_eq!(
            objects[0],
            Object {
                id: 1,
                class: "root".to_string(),
                shallow: 16
            }
        );
        assert_eq!(
            objects[3],
            Object {
                id: 4,
                class: "leaf".to_string(),
                shallow: 8
            }
        );
    }

    #[test]
    fn parses_edges_sorted() {
        let edges = parse_edges("3 -> 4\n1 -> 2\n2 -> 3\nnot an edge");
        assert_eq!(
            edges,
            vec![
                Edge { from: 1, to: 2 },
                Edge { from: 2, to: 3 },
                Edge { from: 3, to: 4 },
            ]
        );
    }

    #[test]
    fn retained_leaf_equals_shallow() {
        let (objects, edges) = heap();
        assert_eq!(retained(&objects, &edges, 4), 8);
    }

    #[test]
    fn retained_parent_larger_than_shallow() {
        let (objects, edges) = heap();
        assert_eq!(retained(&objects, &edges, 2), 104);
        assert!(retained(&objects, &edges, 2) > 32);
        assert_eq!(retained(&objects, &edges, 1), 120);
    }

    #[test]
    fn retained_sizes_sorted_by_id() {
        let (objects, edges) = heap();
        let ids: Vec<u64> = retained_sizes(&edges, &objects, ROOT)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(ids, vec![1, 2, 3, 4]);
    }

    #[test]
    fn dominator_of_grandchild() {
        let (objects, edges) = heap();
        // 4 is a grandchild of 2; its closest dominator is its parent 3.
        assert_eq!(dominator(&edges, &objects, 4), Some(3));
        assert_eq!(dominator(&edges, &objects, 3), Some(2));
    }

    #[test]
    fn dominator_shared_only_by_root() {
        let objects = parse_objects("1 root 10\n2 left 20\n3 right 30\n4 shared 40");
        let edges = parse_edges("1 -> 2\n1 -> 3\n2 -> 4\n3 -> 4");
        // Neither 2 nor 3 dominates 4: the other branch still reaches it.
        assert_eq!(dominator(&edges, &objects, 4), Some(1));
    }

    #[test]
    fn dominator_none_for_root() {
        let (objects, edges) = heap();
        assert_eq!(dominator(&edges, &objects, 1), None);
    }

    #[test]
    fn dominator_none_for_unreachable() {
        let (objects, edges) = heap();
        assert_eq!(dominator(&edges, &objects, 9), None);
    }

    #[test]
    fn verifies_dominator() {
        let (objects, edges) = heap();
        assert!(verify(&edges, &objects, 2));
        assert!(verify(&edges, &objects, 1));
        assert!(!verify(&edges, &objects, 4));
        assert!(!verify(&edges, &objects, 9));
    }

    #[test]
    fn summarises_graph() {
        let (objects, edges) = heap();
        assert_eq!(summary(&objects, &edges), "4 object(s), 3 edge(s), root 1");
    }

    #[test]
    fn empty_graph_is_harmless() {
        assert!(parse_objects("").is_empty());
        assert!(parse_edges("").is_empty());
        assert!(retained_sizes(&[], &[], ROOT).is_empty());
        assert_eq!(dominator(&[], &[], ROOT), None);
        assert!(!verify(&[], &[], ROOT));
        assert_eq!(summary(&[], &[]), "0 object(s), 0 edge(s), root 1");
    }
}
