//! Worker dependency graph for a WorkManager chain.
//!
//! Workers are written one per line: `upload <- resize, encode` means `upload`
//! runs after `resize` and `encode`, while a bare `clean` is a root worker.
//! The helpers answer the questions a chain view asks: what must finish
//! before a worker, what waits on it, and where branches fan in.
//!
//! This module is deliberately self-contained (it has no `crate::` references),
//! so `rustc --test src/workergraph.rs` can compile it as its own crate root.

use std::collections::{BTreeMap, BTreeSet, HashSet};

/// One worker and the workers it directly depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: String,
    pub deps: Vec<String>,
}

/// Reads worker declarations, one per line.
///
/// `id <- dep, dep` adds an edge from `id` to each dependency; a line with no
/// arrow declares a root. A dependency may be declared later (or not at all),
/// so every referenced worker also becomes a node. The result is sorted by id
/// and each node's deps are sorted and deduplicated.
pub fn parse(text: &str) -> Vec<Node> {
    // A map keyed by id both merges repeated declarations and keeps the final
    // node list sorted without a second sort.
    let mut by_id: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (id, deps) = match line.split_once("<-") {
            Some((id, deps)) => (id.trim(), deps),
            None => (line, ""),
        };
        if id.is_empty() {
            continue; // A stray arrow declares nothing.
        }
        let declared = by_id.entry(id.to_string()).or_default();
        for dep in deps.split(',') {
            let dep = dep.trim();
            if !dep.is_empty() {
                // BTreeSet handles sorting and deduplication in one step.
                declared.insert(dep.to_string());
            }
        }
    }
    // Referenced workers belong to the graph even when only the dependent
    // side was written down; otherwise roots() would lose real chain starts.
    let referenced: Vec<String> = by_id.values().flatten().cloned().collect();
    for dep in referenced {
        by_id.entry(dep).or_default();
    }
    by_id
        .into_iter()
        .map(|(id, deps)| Node {
            id,
            deps: deps.into_iter().collect(),
        })
        .collect()
}

/// Builds adjacency lists, following dependencies or their reverse.
fn edges(nodes: &[Node], reverse: bool) -> BTreeMap<&str, Vec<&str>> {
    let mut graph: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for node in nodes {
        if reverse {
            for dep in &node.deps {
                graph
                    .entry(dep.as_str())
                    .or_default()
                    .push(node.id.as_str());
            }
        } else {
            graph
                .entry(node.id.as_str())
                .or_default()
                .extend(node.deps.iter().map(String::as_str));
        }
    }
    graph
}

/// Collects everything reachable from `start`, never listing `start` itself.
fn reachable(nodes: &[Node], start: &str, reverse: bool) -> Vec<String> {
    let graph = edges(nodes, reverse);
    // Seeding `seen` with the start makes cycles terminate and keeps the
    // queried worker out of its own prerequisite/dependent list.
    let mut seen: HashSet<&str> = HashSet::new();
    seen.insert(start);
    let mut stack = vec![start];
    while let Some(current) = stack.pop() {
        if let Some(nexts) = graph.get(current) {
            for next in nexts {
                let next = *next;
                if seen.insert(next) {
                    stack.push(next);
                }
            }
        }
    }
    seen.remove(start);
    let mut out: Vec<String> = seen.into_iter().map(str::to_string).collect();
    out.sort();
    out
}

/// All workers `id` transitively depends on, sorted.
pub fn prerequisites(nodes: &[Node], id: &str) -> Vec<String> {
    reachable(nodes, id, false)
}

/// All workers that transitively depend on `id`, sorted.
pub fn dependents(nodes: &[Node], id: &str) -> Vec<String> {
    reachable(nodes, id, true)
}

/// The worker with the most direct dependencies and that count.
///
/// Ties go to the lexicographically smaller id so the answer does not depend
/// on input order.
pub fn fan_in(nodes: &[Node]) -> Option<(String, usize)> {
    nodes
        .iter()
        .map(|node| (node.id.as_str(), node.deps.len()))
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(a.0)))
        .map(|(id, count)| (id.to_string(), count))
}

/// Workers with no dependencies, sorted.
pub fn roots(nodes: &[Node]) -> Vec<String> {
    let mut ids: Vec<&str> = nodes
        .iter()
        .filter(|node| node.deps.is_empty())
        .map(|node| node.id.as_str())
        .collect();
    ids.sort();
    ids.dedup();
    ids.into_iter().map(str::to_string).collect()
}

/// One worker's place in the chain: both directions and its own fan-in.
///
/// `fan-in` here is the worker's direct dependency count, so a branch that
/// fans in at this worker is visible from the worker itself.
pub fn node_report(nodes: &[Node], id: &str) -> String {
    let deps = prerequisites(nodes, id);
    let waiting = dependents(nodes, id);
    let direct = nodes
        .iter()
        .find(|node| node.id == id)
        .map(|node| node.deps.len())
        .unwrap_or(0);
    format!(
        "{id}: {} prerequisite(s) [{}], {} dependent(s) [{}], fan-in {}",
        deps.len(),
        deps.join(", "),
        waiting.len(),
        waiting.join(", "),
        direct
    )
}

/// One-line shape of the graph, e.g. `3 node(s), 2 edge(s), fan-in upload (2)`.
pub fn summary(nodes: &[Node]) -> String {
    let edges: usize = nodes.iter().map(|node| node.deps.len()).sum();
    match fan_in(nodes) {
        Some((id, count)) => format!(
            "{} node(s), {} edge(s), fan-in {} ({})",
            nodes.len(),
            edges,
            id,
            count
        ),
        None => format!("{} node(s), {} edge(s), no fan-in", nodes.len(), edges),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(nodes: &[Node]) -> Vec<&str> {
        nodes.iter().map(|node| node.id.as_str()).collect()
    }

    #[test]
    fn parse_two_lines() {
        // Referenced workers become nodes too, so the chain is complete even
        // when only the dependent side is declared.
        let nodes = parse("upload <- resize, encode\nclean");
        assert_eq!(ids(&nodes), ["clean", "encode", "resize", "upload"]);
        assert_eq!(nodes[3].deps, ["encode", "resize"]);
        assert!(nodes[0].deps.is_empty());
    }

    #[test]
    fn parse_root() {
        let nodes = parse("clean");
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].id, "clean");
        assert!(nodes[0].deps.is_empty());
    }

    #[test]
    fn sorted_deps() {
        let nodes = parse("upload <- resize, encode, resize");
        assert_eq!(nodes[2].id, "upload");
        assert_eq!(nodes[2].deps, ["encode", "resize"]);
    }

    #[test]
    fn prerequisites_transitive() {
        let nodes = parse("upload <- resize, encode\nresize <- decode\nencode <- decode");
        assert_eq!(
            prerequisites(&nodes, "upload"),
            ["decode", "encode", "resize"]
        );
        assert!(prerequisites(&nodes, "decode").is_empty());
        assert!(prerequisites(&nodes, "missing").is_empty());
    }

    #[test]
    fn prerequisites_cycle_terminates() {
        let nodes = parse("a <- b\nb <- c\nc <- a");
        // The queried worker never lists itself, even though the cycle leads
        // back to it.
        assert_eq!(prerequisites(&nodes, "a"), ["b", "c"]);
    }

    #[test]
    fn dependents_transitive() {
        let nodes = parse("upload <- resize, encode\nresize <- decode\nencode <- decode");
        assert_eq!(dependents(&nodes, "decode"), ["encode", "resize", "upload"]);
        assert!(dependents(&nodes, "upload").is_empty());
    }

    #[test]
    fn fan_in_tie_breaks_by_id() {
        // upload and report both have two deps; the tie goes to the smaller id.
        let nodes = parse("upload <- resize, encode\nreport <- upload, clean");
        assert_eq!(fan_in(&nodes), Some(("report".to_string(), 2)));
    }

    #[test]
    fn fan_in_none() {
        assert_eq!(fan_in(&[]), None);
    }

    #[test]
    fn roots_sorted() {
        let nodes = parse("upload <- resize, encode\nresize <- decode");
        assert_eq!(roots(&nodes), ["decode", "encode"]);
    }

    #[test]
    fn node_report_lists_both_directions_and_fan_in() {
        let nodes = parse("upload <- resize, encode\nresize <- decode\nencode <- decode");
        assert_eq!(
            node_report(&nodes, "upload"),
            "upload: 3 prerequisite(s) [decode, encode, resize], 0 dependent(s) [], fan-in 2"
        );
        assert_eq!(
            node_report(&nodes, "decode"),
            "decode: 0 prerequisite(s) [], 3 dependent(s) [encode, resize, upload], fan-in 0"
        );
        assert_eq!(
            node_report(&nodes, "missing"),
            "missing: 0 prerequisite(s) [], 0 dependent(s) [], fan-in 0"
        );
    }

    #[test]
    fn summary_line() {
        let nodes = parse("upload <- resize, encode");
        assert_eq!(summary(&nodes), "3 node(s), 2 edge(s), fan-in upload (2)");
    }

    #[test]
    fn empty_text() {
        let nodes = parse("");
        assert!(nodes.is_empty());
        assert_eq!(summary(&nodes), "0 node(s), 0 edge(s), no fan-in");
    }
}
