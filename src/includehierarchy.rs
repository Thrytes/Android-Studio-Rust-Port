//! Include hierarchy explorer (RS-728).
//!
//! Traces transitive header dependencies from a translation unit through its
//! intermediate headers. The graph is kept as flat `#include` edges so direct
//! includes, reachability, the shortest chain and a depth-first hierarchy all
//! come from the same parsed data without touching the file system.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --edition 2021 --test src/includehierarchy.rs`).

use std::collections::VecDeque;

/// One `#include` edge: `from` includes `to` on the 1-based `line`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Include {
    pub from: String,
    pub to: String,
    pub line: usize,
}

/// Parse every `#include "..."` / `#include <...>` line in `files`.
///
/// Each file is `(name, source)` and lines are numbered from 1. Non-include
/// lines are ignored, and the result is sorted by file then line so the graph
/// is stable regardless of the order the caller discovered the files in.
pub fn parse(files: &[(String, &str)]) -> Vec<Include> {
    let mut out = Vec::new();
    for (name, source) in files {
        for (index, line) in source.lines().enumerate() {
            if let Some(header) = parse_line(line) {
                out.push(Include {
                    from: name.clone(),
                    to: header,
                    line: index + 1,
                });
            }
        }
    }
    out.sort_by(|a, b| a.from.cmp(&b.from).then(a.line.cmp(&b.line)));
    out
}

/// Header named by one include line, or `None` for any other line.
///
/// Text after the closing quote or angle bracket (a trailing comment, for
/// example) is ignored; a commented-out include never starts with `#`.
fn parse_line(line: &str) -> Option<String> {
    let rest = line.trim_start();
    let rest = rest.strip_prefix('#')?.trim_start();
    let rest = rest.strip_prefix("include")?.trim_start();
    if let Some(rest) = rest.strip_prefix('"') {
        let end = rest.find('"')?;
        Some(rest[..end].to_string())
    } else if let Some(rest) = rest.strip_prefix('<') {
        let end = rest.find('>')?;
        Some(rest[..end].to_string())
    } else {
        None
    }
}

/// Headers included by `file`, deduplicated, in edge order.
///
/// Edge order is source order when the edges came from `parse`, which is what
/// the hierarchy view should show. Public lookups sort their own results.
fn children(includes: &[Include], file: &str) -> Vec<String> {
    let mut out = Vec::new();
    for include in includes {
        if include.from == file && !out.contains(&include.to) {
            out.push(include.to.clone());
        }
    }
    out
}

/// Sorted, deduplicated headers included directly by `file`.
pub fn direct(includes: &[Include], file: &str) -> Vec<String> {
    let mut out = children(includes, file);
    out.sort();
    out
}

/// Every header reachable from `file`, directly or through other headers.
///
/// Breadth-first search marks files on first sight, so shared headers and
/// cycles terminate. The start file is never returned, even when a cycle leads
/// back to it, and the result is sorted for display.
pub fn transitive(includes: &[Include], file: &str) -> Vec<String> {
    let mut seen = vec![file.to_string()];
    let mut queue = VecDeque::from([file.to_string()]);

    while let Some(current) = queue.pop_front() {
        for next in direct(includes, &current) {
            if !seen.contains(&next) {
                seen.push(next.clone());
                queue.push_back(next);
            }
        }
    }

    // The start was inserted first; everything after it is reachable.
    let mut out: Vec<String> = seen.into_iter().skip(1).collect();
    out.sort();
    out
}

/// Shortest include chain from `tu` to `target`, both ends included.
///
/// Breadth-first search guarantees the fewest edges, and sorted neighbours
/// make ties deterministic. `None` means the target is not reachable.
pub fn chain(includes: &[Include], tu: &str, target: &str) -> Option<Vec<String>> {
    if tu == target {
        return Some(vec![tu.to_string()]);
    }

    let mut seen = vec![tu.to_string()];
    let mut queue = VecDeque::from([tu.to_string()]);
    // (child, parent) for every discovered file, used to rebuild the path.
    let mut parents: Vec<(String, String)> = Vec::new();

    while let Some(current) = queue.pop_front() {
        for next in direct(includes, &current) {
            if seen.contains(&next) {
                continue;
            }
            parents.push((next.clone(), current.clone()));
            if next == target {
                return Some(path_to(&parents, tu, target));
            }
            seen.push(next.clone());
            queue.push_back(next);
        }
    }

    None
}

/// Rebuild a BFS path by walking parent links from `target` back to `start`.
fn path_to(parents: &[(String, String)], start: &str, target: &str) -> Vec<String> {
    let mut path = vec![target.to_string()];
    let mut current = target;
    while current != start {
        let Some((_, parent)) = parents.iter().find(|(child, _)| child == current) else {
            break;
        };
        path.push(parent.clone());
        current = parent.as_str();
    }
    path.reverse();
    path
}

/// Depth-first include tree from the first file that nothing includes.
///
/// Files are expanded once, so shared headers and cycles appear only at their
/// first position. Children keep edge order, and each row is `(depth, file)`.
pub fn hierarchy(includes: &[Include]) -> Vec<(usize, String)> {
    let Some(root) = first_root(includes) else {
        return Vec::new();
    };

    let mut rows = Vec::new();
    let mut visited = vec![root.clone()];
    // Explicit stack: include chains can be deep and this must not overflow
    // the call stack on hostile input.
    let mut stack = vec![(0usize, root)];

    while let Some((depth, file)) = stack.pop() {
        rows.push((depth, file.clone()));
        // Reverse the children so the first include is expanded first.
        for child in children(includes, &file).into_iter().rev() {
            if !visited.contains(&child) {
                visited.push(child.clone());
                stack.push((depth + 1, child));
            }
        }
    }

    rows
}

/// First file that no include edge points at, in order of appearance.
fn first_root(includes: &[Include]) -> Option<String> {
    let mut seen: Vec<&str> = Vec::new();
    for include in includes {
        for name in [include.from.as_str(), include.to.as_str()] {
            if !seen.contains(&name) {
                seen.push(name);
            }
        }
    }

    for name in seen {
        if !includes.iter().any(|include| include.to.as_str() == name) {
            return Some(name.to_string());
        }
    }
    None
}

/// One-line graph size, e.g. `5 include edge(s), 3 header(s)`.
pub fn summary(includes: &[Include]) -> String {
    let mut headers: Vec<&str> = includes.iter().map(|include| include.to.as_str()).collect();
    headers.sort_unstable();
    headers.dedup();
    format!(
        "{} include edge(s), {} header(s)",
        includes.len(),
        headers.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(from: &str, to: &str, line: usize) -> Include {
        Include {
            from: from.to_string(),
            to: to.to_string(),
            line,
        }
    }

    fn names(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn parse_reads_quoted_and_angled_includes() {
        let files = vec![(
            "main.cpp".to_string(),
            "// #include \"commented.h\"\n#include \"local.h\"\n#include <vector>\nint main() {}\n",
        )];

        assert_eq!(
            parse(&files),
            vec![
                edge("main.cpp", "local.h", 2),
                edge("main.cpp", "vector", 3),
            ]
        );
    }

    #[test]
    fn parse_sorts_by_file_then_line() {
        let files = vec![
            ("z.cpp".to_string(), "#include \"b.h\"\n#include \"a.h\"\n"),
            ("a.cpp".to_string(), "\n#include <c.h>\n"),
        ];

        assert_eq!(
            parse(&files),
            vec![
                edge("a.cpp", "c.h", 2),
                edge("z.cpp", "b.h", 1),
                edge("z.cpp", "a.h", 2),
            ]
        );
    }

    #[test]
    fn direct_is_sorted_and_deduplicated() {
        let includes = vec![
            edge("tu.cpp", "b.h", 1),
            edge("tu.cpp", "a.h", 2),
            edge("tu.cpp", "b.h", 3),
            edge("other.cpp", "z.h", 1),
        ];

        assert_eq!(direct(&includes, "tu.cpp"), names(&["a.h", "b.h"]));
    }

    #[test]
    fn transitive_reaches_headers_and_survives_cycles() {
        let includes = vec![
            edge("tu.cpp", "a.h", 1),
            edge("tu.cpp", "b.h", 2),
            edge("a.h", "c.h", 1),
            edge("b.h", "c.h", 1),
            edge("b.h", "tu.cpp", 2),
            edge("c.h", "d.h", 1),
            edge("d.h", "d.h", 1),
        ];

        assert_eq!(
            transitive(&includes, "tu.cpp"),
            names(&["a.h", "b.h", "c.h", "d.h"])
        );
        // A self-include is a cycle too, and the start stays out of the result.
        assert!(transitive(&includes, "d.h").is_empty());
    }

    #[test]
    fn chain_finds_the_shortest_path() {
        let includes = vec![
            edge("tu.cpp", "a.h", 1),
            edge("tu.cpp", "z.h", 2),
            edge("a.h", "b.h", 1),
            edge("b.h", "target.h", 1),
            edge("z.h", "target.h", 1),
        ];

        assert_eq!(
            chain(&includes, "tu.cpp", "target.h"),
            Some(names(&["tu.cpp", "z.h", "target.h"]))
        );
        assert_eq!(
            chain(&includes, "tu.cpp", "a.h"),
            Some(names(&["tu.cpp", "a.h"]))
        );
    }

    #[test]
    fn chain_returns_none_when_unreachable() {
        let includes = vec![edge("tu.cpp", "a.h", 1)];

        assert_eq!(chain(&includes, "tu.cpp", "missing.h"), None);
        assert_eq!(chain(&includes, "missing.h", "a.h"), None);
    }

    #[test]
    fn hierarchy_walks_depth_first_from_the_first_root() {
        let files = vec![
            (
                "main.cpp".to_string(),
                "#include \"b.h\"\n#include \"a.h\"\n",
            ),
            ("a.h".to_string(), "#include \"c.h\"\n"),
            ("b.h".to_string(), "#include \"c.h\"\n"),
            ("c.h".to_string(), "#include \"a.h\"\n"),
        ];
        let includes = parse(&files);

        assert_eq!(
            hierarchy(&includes),
            vec![
                (0, "main.cpp".to_string()),
                (1, "b.h".to_string()),
                (2, "c.h".to_string()),
                (1, "a.h".to_string()),
            ]
        );
    }

    #[test]
    fn summary_counts_edges_and_distinct_headers() {
        let includes = vec![
            edge("tu.cpp", "a.h", 1),
            edge("tu.cpp", "b.h", 2),
            edge("a.h", "c.h", 1),
            edge("b.h", "c.h", 1),
            edge("c.h", "a.h", 1),
        ];

        assert_eq!(summary(&includes), "5 include edge(s), 3 header(s)");
    }

    #[test]
    fn empty_input_has_no_edges_or_rows() {
        let empty: Vec<Include> = Vec::new();

        assert!(parse(&[]).is_empty());
        assert!(direct(&empty, "tu.cpp").is_empty());
        assert!(transitive(&empty, "tu.cpp").is_empty());
        assert_eq!(chain(&empty, "tu.cpp", "a.h"), None);
        assert!(hierarchy(&empty).is_empty());
        assert_eq!(summary(&empty), "0 include edge(s), 0 header(s)");

        // A graph where every file is included has no hierarchy root.
        let cycle = vec![edge("a.h", "b.h", 1), edge("b.h", "a.h", 1)];
        assert!(hierarchy(&cycle).is_empty());
    }
}
