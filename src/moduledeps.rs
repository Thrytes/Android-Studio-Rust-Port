//! Package dependency graph for the Project view (RS-442).
//!
//! Java and Kotlin files declare their package and pull in other packages with
//! `import` lines. Only the package root matters here: `import com.app.foo.Bar`
//! and `import com.app.foo.*` both depend on `com.app.foo`. Cycles are reported
//! as member lists that start at the smallest member, so the output does not
//! depend on file or input order.

use std::collections::{BTreeMap, BTreeSet, HashSet};

/// One `import` line: the package root it names and its 1-based line number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub path: String,
    pub line: usize,
}

/// Upper bound on enumerated cycles: a real project can have exponentially
/// many, and the view only needs a sample to flag the cycle.
const MAX_CYCLES: usize = 20;

/// Parse `import` lines from `text`, keeping only the package root.
///
/// `import com.app.foo.Bar` and `import com.app.foo.*` both become
/// `com.app.foo`. Static imports name a member, so the member and its class are
/// both dropped. Results are sorted by path, then line.
pub fn parse_imports(text: &str) -> Vec<Import> {
    let mut imports = Vec::new();

    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let Some(rest) = line.strip_prefix("import ") else {
            continue;
        };
        // Drop the terminator and any trailing comment before splitting.
        let rest = rest.split(';').next().unwrap_or(rest);
        let rest = rest.split("//").next().unwrap_or(rest).trim();
        let (rest, is_static) = match rest.strip_prefix("static ") {
            Some(member) => (member.trim(), true),
            None => (rest, false),
        };

        let mut parts: Vec<&str> = rest.split('.').filter(|part| !part.is_empty()).collect();
        // A class import ends in the class, a wildcard import in `*`; a static
        // import also names the member before that.
        let removals = if is_static { 2 } else { 1 };
        for _ in 0..removals {
            parts.pop();
        }
        if parts.is_empty() {
            continue;
        }

        imports.push(Import {
            path: parts.join("."),
            line: index + 1,
        });
    }

    // Sorting by line as well keeps duplicate roots in source order.
    imports.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
    imports
}

/// Trim a package name and drop a trailing wildcard.
///
/// `com.app.foo.*` becomes `com.app.foo`.
pub fn normalize(package: &str) -> String {
    let trimmed = package.trim();
    trimmed.strip_suffix(".*").unwrap_or(trimmed).to_string()
}

/// Build the package dependency graph from source files.
///
/// Each file contributes its package (declared or derived from its path) and
/// the package roots it imports. Files sharing a package are merged, each
/// package's imports are deduped and sorted, and entries are sorted by package.
pub fn graph(files: &[(String, &str)]) -> Vec<(String, Vec<String>)> {
    let mut packages: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for (path, text) in files {
        let package = package_of(path, text);
        let imports = packages.entry(package).or_default();
        for import in parse_imports(text) {
            imports.insert(import.path);
        }
    }

    packages
        .into_iter()
        .map(|(package, imports)| (package, imports.into_iter().collect()))
        .collect()
}

/// Every elementary cycle in `graph`, capped at [`MAX_CYCLES`].
///
/// Each cycle lists its members starting at the smallest one; the start is not
/// repeated, so a self-dependency is a single-member cycle.
pub fn cycles(graph: &[(String, Vec<String>)]) -> Vec<Vec<String>> {
    let adjacency = adjacency(graph);
    let starts: Vec<&str> = adjacency.keys().copied().collect();
    let mut found = Vec::new();

    for start in starts {
        let mut path = vec![start.to_string()];
        let mut on_path = HashSet::new();
        on_path.insert(start.to_string());
        walk(
            start,
            start,
            &adjacency,
            &mut path,
            &mut on_path,
            &mut found,
        );
        if found.len() >= MAX_CYCLES {
            break;
        }
    }

    found
}

/// First cycle in [`cycles`] order, if the graph has one.
pub fn has_cycle(graph: &[(String, Vec<String>)]) -> Option<Vec<String>> {
    cycles(graph).into_iter().next()
}

/// One-line counts for the dependency view, e.g.
/// `5 package(s), 8 edge(s), 1 cycle(s)`.
pub fn summary(graph: &[(String, Vec<String>)]) -> String {
    let edges: usize = graph.iter().map(|(_, imports)| imports.len()).sum();
    format!(
        "{} package(s), {} edge(s), {} cycle(s)",
        graph.len(),
        edges,
        cycles(graph).len()
    )
}

/// Declared package of `text`, or the package implied by `path`.
fn package_of(path: &str, text: &str) -> String {
    declared_package(text).unwrap_or_else(|| package_from_path(path))
}

/// First `package` declaration in `text`, normalized.
fn declared_package(text: &str) -> Option<String> {
    for raw in text.lines() {
        let line = raw.trim();
        let Some(rest) = line.strip_prefix("package ") else {
            continue;
        };
        let name = rest.split(';').next().unwrap_or(rest);
        let name = name.split("//").next().unwrap_or(name).trim();
        if !name.is_empty() {
            return Some(normalize(name));
        }
    }
    None
}

/// Guess a package from a source path such as
/// `src/main/java/com/app/Main.java`.
fn package_from_path(path: &str) -> String {
    let unified = path.replace('\\', "/");
    let mut segments: Vec<&str> = unified.split('/').filter(|s| !s.is_empty()).collect();
    let file = segments.pop().unwrap_or("");

    // Everything before `java`/`kotlin` is build layout (`src/main/...`), not
    // part of the package; without a language root, drop the common roots.
    if let Some(root) = segments
        .iter()
        .rposition(|s| *s == "java" || *s == "kotlin")
    {
        segments = segments[root + 1..].to_vec();
    } else {
        segments.retain(|s| {
            !matches!(*s, "src" | "main" | "test" | "androidTest" | "resources") && !s.contains(':')
        });
    }

    if segments.is_empty() {
        // Default package: label by file stem so entries stay distinguishable.
        return file.split('.').next().unwrap_or("").to_string();
    }
    segments.join(".")
}

/// Sorted, deduped adjacency list over the packages present in `graph`.
fn adjacency(graph: &[(String, Vec<String>)]) -> BTreeMap<&str, Vec<&str>> {
    let mut map: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (package, imports) in graph {
        let entry = map.entry(package.as_str()).or_default();
        for import in imports {
            entry.insert(import.as_str());
        }
    }
    map.into_iter()
        .map(|(package, imports)| (package, imports.into_iter().collect()))
        .collect()
}

/// Depth-first search for cycles through `start`.
fn walk(
    start: &str,
    node: &str,
    adjacency: &BTreeMap<&str, Vec<&str>>,
    path: &mut Vec<String>,
    on_path: &mut HashSet<String>,
    found: &mut Vec<Vec<String>>,
) {
    if found.len() >= MAX_CYCLES {
        return;
    }
    let Some(neighbors) = adjacency.get(node) else {
        return;
    };

    for &next in neighbors {
        if next == start {
            // `path` already holds the members; the start is not repeated.
            found.push(path.clone());
            if found.len() >= MAX_CYCLES {
                return;
            }
        } else if next > start && !on_path.contains(next) && adjacency.contains_key(next) {
            // Only walk through nodes larger than the start: each cycle is
            // then found exactly once, from its smallest member.
            path.push(next.to_string());
            on_path.insert(next.to_string());
            walk(start, next, adjacency, path, on_path, found);
            on_path.remove(next);
            path.pop();
            if found.len() >= MAX_CYCLES {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(from: &str, to: &str) -> (String, Vec<String>) {
        (from.to_string(), vec![to.to_string()])
    }

    #[test]
    fn parse_imports_keeps_package_root() {
        let text = "\
package com.app;
import com.app.foo.Bar;
import com.app.foo.*;
import static com.app.foo.Bar.method;
import static com.app.foo.Bar.*;
import java.util.List; // comment
";
        assert_eq!(
            parse_imports(text),
            vec![
                Import {
                    path: "com.app.foo".into(),
                    line: 2
                },
                Import {
                    path: "com.app.foo".into(),
                    line: 3
                },
                Import {
                    path: "com.app.foo".into(),
                    line: 4
                },
                Import {
                    path: "com.app.foo".into(),
                    line: 5
                },
                Import {
                    path: "java.util".into(),
                    line: 6
                },
            ]
        );
    }

    #[test]
    fn normalize_strips_wildcard() {
        assert_eq!(normalize(" com.app.foo.* "), "com.app.foo");
        assert_eq!(normalize("com.app.foo"), "com.app.foo");
    }

    #[test]
    fn graph_from_two_files() {
        let a = "package com.app\nimport com.lib.Util;\nimport com.lib.*;\n";
        let b = "package com.lib\nimport java.util.List;\n";
        let files = vec![("A.kt".to_string(), a), ("B.kt".to_string(), b)];

        assert_eq!(
            graph(&files),
            vec![
                ("com.app".to_string(), vec!["com.lib".to_string()]),
                ("com.lib".to_string(), vec!["java.util".to_string()]),
            ]
        );
    }

    #[test]
    fn package_falls_back_to_path() {
        let files = vec![(
            "src/main/java/com/app/Main.java".to_string(),
            "import com.lib.Util;\n",
        )];

        assert_eq!(
            graph(&files),
            vec![("com.app".to_string(), vec!["com.lib".to_string()])]
        );
    }

    #[test]
    fn two_node_cycle_is_detected() {
        let deps = vec![edge("a", "b"), edge("b", "a")];

        assert_eq!(cycles(&deps), vec![vec!["a".to_string(), "b".to_string()]]);
        assert_eq!(
            has_cycle(&deps),
            Some(vec!["a".to_string(), "b".to_string()])
        );
    }

    #[test]
    fn acyclic_graph_has_no_cycle() {
        let deps = vec![edge("a", "b"), edge("b", "c")];

        assert!(cycles(&deps).is_empty());
        assert_eq!(has_cycle(&deps), None);
    }

    #[test]
    fn self_cycle_is_detected() {
        let deps = vec![edge("a", "a")];

        assert_eq!(cycles(&deps), vec![vec!["a".to_string()]]);
        assert_eq!(has_cycle(&deps), Some(vec!["a".to_string()]));
    }

    #[test]
    fn cycle_starts_at_smallest_member() {
        // "c" is listed first so the answer cannot depend on input order.
        let deps = vec![edge("c", "a"), edge("a", "b"), edge("b", "c")];

        assert_eq!(
            cycles(&deps),
            vec![vec!["a".to_string(), "b".to_string(), "c".to_string()]]
        );
    }

    #[test]
    fn summary_counts_packages_edges_and_cycles() {
        let deps = vec![edge("a", "b"), edge("b", "a"), edge("c", "a")];

        assert_eq!(summary(&deps), "3 package(s), 3 edge(s), 1 cycle(s)");
    }

    #[test]
    fn empty_graph_has_no_cycles() {
        let deps: Vec<(String, Vec<String>)> = Vec::new();

        assert!(cycles(&deps).is_empty());
        assert_eq!(has_cycle(&deps), None);
        assert_eq!(summary(&deps), "0 package(s), 0 edge(s), 0 cycle(s)");
    }
}
