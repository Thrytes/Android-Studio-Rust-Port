//! Referring objects for a live JVM object display.
//!
//! The debugger shows references as `from -> to field=name` lines and objects
//! as `id class` lines. This module turns those lines into sorted data and
//! answers what the "References" view asks: which objects hold the selected
//! one, what class is each holder, and how is an object reachable from another.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// One object from the heap display.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Object {
    pub id: u64,
    pub class: String,
}

/// One field reference between two objects.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Reference {
    pub from: u64,
    pub to: u64,
    pub field: String,
}

/// Parse `123 -> 456 field=context` lines into references sorted by
/// (from, to, field).
///
/// Malformed lines are skipped: a debugger transcript can mix in headers and
/// other event text, and one bad line must not drop the rest.
pub fn parse(text: &str) -> Vec<Reference> {
    let mut refs = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((from, rest)) = line.split_once("->") else {
            continue;
        };
        let Some((to, field)) = rest.split_once("field=") else {
            continue;
        };
        let Ok(from) = from.trim().parse() else {
            continue;
        };
        let Ok(to) = to.trim().parse() else {
            continue;
        };
        refs.push(Reference {
            from,
            to,
            field: field.trim().to_string(),
        });
    }
    refs.sort();
    refs
}

/// Parse `123 com.app.Activity` lines into objects sorted by (id, class).
pub fn parse_objects(text: &str) -> Vec<Object> {
    let mut objects = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        // Split once so a class name containing spaces stays intact instead of
        // being truncated to its first word.
        let Some((id, class)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let Ok(id) = id.parse() else {
            continue;
        };
        let class = class.trim();
        if class.is_empty() {
            continue;
        }
        objects.push(Object {
            id,
            class: class.to_string(),
        });
    }
    objects.sort();
    objects
}

/// References whose target is `target`, i.e. the objects holding it directly.
///
/// Sorted by source object so the list is stable regardless of transcript order.
pub fn immediate(refs: &[Reference], target: u64) -> Vec<&Reference> {
    let mut found: Vec<&Reference> = refs
        .iter()
        .filter(|reference| reference.to == target)
        .collect();
    found.sort_by(|left, right| {
        (left.from, left.to, &left.field).cmp(&(right.from, right.to, &right.field))
    });
    found
}

/// One `id class` line per object holding `target`, sorted by id.
///
/// A holder missing from `objects` is shown as `unknown`: the reference is
/// real, only its class listing is absent, so dropping it would hide evidence.
pub fn holders(refs: &[Reference], target: u64, objects: &[Object]) -> Vec<String> {
    let classes: BTreeMap<u64, &str> = objects
        .iter()
        .map(|object| (object.id, object.class.as_str()))
        .collect();
    let mut lines = Vec::new();
    let mut seen = BTreeSet::new();
    for reference in immediate(refs, target) {
        // Several fields of one holder are still one holder line.
        if !seen.insert(reference.from) {
            continue;
        }
        let class = classes.get(&reference.from).copied().unwrap_or("unknown");
        lines.push(format!("{} {}", reference.from, class));
    }
    lines
}

/// Shortest reference path from `root` to `target`, following `from -> to`.
///
/// Breadth-first search over the deduplicated edge set: every step is one
/// reference hop, so the first time `target` is reached the path is minimal.
/// Neighbours are visited in id order to keep the result deterministic.
pub fn path_to(root: u64, target: u64, refs: &[Reference]) -> Option<Vec<u64>> {
    if root == target {
        return Some(vec![root]);
    }
    let mut edges: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    for reference in refs {
        edges
            .entry(reference.from)
            .or_default()
            .insert(reference.to);
    }
    let mut parent: BTreeMap<u64, u64> = BTreeMap::new();
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    visited.insert(root);
    queue.push_back(root);
    while let Some(node) = queue.pop_front() {
        let Some(neighbours) = edges.get(&node) else {
            continue;
        };
        for &next in neighbours {
            if !visited.insert(next) {
                continue;
            }
            parent.insert(next, node);
            if next == target {
                return Some(reconstruct(target, &parent));
            }
            queue.push_back(next);
        }
    }
    None
}

/// Walk parent links back to the root, then flip to root-first order.
fn reconstruct(target: u64, parent: &BTreeMap<u64, u64>) -> Vec<u64> {
    let mut path = vec![target];
    let mut current = target;
    while let Some(&previous) = parent.get(&current) {
        path.push(previous);
        current = previous;
    }
    path.reverse();
    path
}

/// One-line count for the reference list, e.g. `5 reference(s) over 4 object(s)`.
///
/// "Object(s)" counts distinct ids on either side of a reference, which is what
/// the display can actually label; it does not claim to be the whole heap.
pub fn summary(refs: &[Reference]) -> String {
    let mut ids = BTreeSet::new();
    for reference in refs {
        ids.insert(reference.from);
        ids.insert(reference.to);
    }
    format!("{} reference(s) over {} object(s)", refs.len(), ids.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(from: u64, to: u64, field: &str) -> Reference {
        Reference {
            from,
            to,
            field: field.to_string(),
        }
    }

    fn object(id: u64, class: &str) -> Object {
        Object {
            id,
            class: class.to_string(),
        }
    }

    #[test]
    fn parse_refs_sorted() {
        // Unsorted input plus a junk line: output is ordered, junk is skipped.
        let refs = parse("9 -> 1 field=next\njunk\n2 -> 8 field=context\n2 -> 3 field=parent\n");
        assert_eq!(
            refs,
            vec![
                reference(2, 3, "parent"),
                reference(2, 8, "context"),
                reference(9, 1, "next"),
            ]
        );
    }

    #[test]
    fn parse_objects_sorted() {
        let objects = parse_objects("20 com.b.Second\n3 com.a.First\n");
        assert_eq!(
            objects,
            vec![object(3, "com.a.First"), object(20, "com.b.Second")]
        );
    }

    #[test]
    fn immediate_lists_direct_holders_sorted() {
        let refs =
            parse("5 -> 7 field=parent\n2 -> 7 field=context\n5 -> 9 field=next\n2 -> 3 field=x\n");
        let ids: Vec<u64> = immediate(&refs, 7).iter().map(|r| r.from).collect();
        assert_eq!(ids, vec![2, 5]);
        assert!(immediate(&refs, 99).is_empty());
    }

    #[test]
    fn holders_names_classes() {
        let refs = parse("5 -> 7 field=parent\n2 -> 7 field=context\n");
        let objects = vec![object(2, "com.app.Activity"), object(5, "com.app.Service")];
        assert_eq!(
            holders(&refs, 7, &objects),
            vec!["2 com.app.Activity", "5 com.app.Service"]
        );
    }

    #[test]
    fn holders_unknown_class() {
        let refs = parse("5 -> 7 field=parent\n");
        assert_eq!(holders(&refs, 7, &[]), vec!["5 unknown"]);
    }

    #[test]
    fn path_found_shortest() {
        // 1 -> 2 -> 5 is three nodes; 1 -> 3 -> 4 -> 5 is four. BFS must return
        // the shorter one even though the longer chain was written first.
        let refs = parse(
            "1 -> 3 field=a\n3 -> 4 field=b\n4 -> 5 field=c\n1 -> 2 field=d\n2 -> 5 field=e\n",
        );
        assert_eq!(path_to(1, 5, &refs), Some(vec![1, 2, 5]));
    }

    #[test]
    fn path_none() {
        let refs = parse("1 -> 2 field=a\n2 -> 3 field=b\n");
        assert_eq!(path_to(1, 9, &refs), None);
        // Direction matters: references only point from -> to.
        assert_eq!(path_to(3, 1, &refs), None);
    }

    #[test]
    fn path_same_root() {
        assert_eq!(path_to(4, 4, &[]), Some(vec![4]));
    }

    #[test]
    fn summary_counts_refs_and_ids() {
        let refs = parse(
            "1 -> 2 field=a\n2 -> 3 field=b\n3 -> 1 field=c\n1 -> 4 field=d\n4 -> 2 field=e\n",
        );
        assert_eq!(summary(&refs), "5 reference(s) over 4 object(s)");
    }

    #[test]
    fn empty() {
        assert!(parse("").is_empty());
        assert!(parse_objects("").is_empty());
        assert!(immediate(&[], 1).is_empty());
        assert!(holders(&[], 1, &[]).is_empty());
        assert_eq!(path_to(1, 2, &[]), None);
        assert_eq!(summary(&[]), "0 reference(s) over 0 object(s)");
    }
}
