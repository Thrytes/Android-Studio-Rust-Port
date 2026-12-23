//! Backward dependency analysis (parity item RS-443).
//!
//! Starting at a library package, lists the production packages that reference
//! it and the source edges behind each reference. Every `import` line becomes
//! one edge from the file's package to the imported package, so a caller can
//! show a short summary and the exact `path:line` that justifies it.
//!
//! Parsing is line based and string only; lines are 1-based. It uses only
//! `std`, so it compiles and tests as its own crate root.

/// One import edge: `from` imports `to` at `path:line`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub path: String,
    pub line: usize,
}

/// Every import in `files` as an edge, sorted by (from, to, path, line).
///
/// A file without a package declaration is skipped: there is no package to
/// attribute its imports to. A wildcard import (`a.b.*`) points at `a.b`; a
/// plain import drops the last segment, which names the type or member.
pub fn edges(files: &[(String, &str)]) -> Vec<Edge> {
    let mut found = Vec::new();
    for (path, content) in files {
        let Some(from) = package_of(content) else {
            continue;
        };
        for (index, line) in content.lines().enumerate() {
            if let Some(to) = imported_package(line) {
                found.push(Edge {
                    from: from.clone(),
                    to,
                    path: path.clone(),
                    // `enumerate` is 0-based; editors and the API are 1-based.
                    line: index + 1,
                });
            }
        }
    }
    found.sort_by(|a, b| {
        a.from
            .cmp(&b.from)
            .then_with(|| a.to.cmp(&b.to))
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.line.cmp(&b.line))
    });
    found
}

/// Whether `path` belongs to production sources.
///
/// Unit and instrumentation test trees are excluded. Paths are normalized to
/// `/` first so Windows and Unix separators behave the same.
pub fn production(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    !normalized.contains("/src/test/") && !normalized.contains("/src/androidTest/")
}

/// Production edges that point at `library` or one of its subpackages.
///
/// Only one edge survives per referencing package, so the result reads as a
/// package list. Edges are sorted before deduplication to keep the surviving
/// edge deterministic instead of depending on the caller's file order.
pub fn referencers<'a>(edges: &'a [Edge], library: &str) -> Vec<&'a Edge> {
    let mut found: Vec<&Edge> = edges
        .iter()
        .filter(|edge| covers(&edge.to, library) && production(&edge.path))
        .collect();
    found.sort_by(|a, b| {
        a.from
            .cmp(&b.from)
            .then_with(|| a.to.cmp(&b.to))
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.line.cmp(&b.line))
    });
    found.dedup_by(|a, b| a.from == b.from);
    found
}

/// Packages that reach `library` through any chain of imports.
///
/// The walk goes backwards from the library and reports packages in first-seen
/// order. A `seen` set stops cycles, and the library itself is never reported.
pub fn transitive(edges: &[Edge], library: &str) -> Vec<String> {
    let mut seen = vec![library.to_string()];
    let mut result = Vec::new();
    let mut next = 0;
    while next < seen.len() {
        // Clone so the loop below can grow `seen` while scanning the edges.
        let target = seen[next].clone();
        next += 1;
        for edge in edges {
            // Test trees are not production callers; `referencers` filters
            // them too, so both views agree on what is production.
            if !production(&edge.path) {
                continue;
            }
            if covers(&edge.to, &target) && !seen.iter().any(|package| package == &edge.from) {
                seen.push(edge.from.clone());
                if edge.from != library {
                    result.push(edge.from.clone());
                }
            }
        }
    }
    result
}

/// One-line report for a referencer list.
pub fn summary(referencers: &[&Edge]) -> String {
    format!("{} package(s) reference the library", referencers.len())
}

/// Package declared by `text`, or `None` for the default package.
fn package_of(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let code = line.trim();
        let rest = code.strip_prefix("package")?;
        // Reject `packageName`; only a real `package` keyword counts.
        if !rest.starts_with(|c: char| c.is_whitespace()) {
            return None;
        }
        let name = rest
            .trim_start()
            .split(|c: char| c == ';' || c.is_whitespace())
            .next()
            .unwrap_or("");
        non_empty(name)
    })
}

/// Package named by an `import` line, or `None` when the line is not an import.
fn imported_package(line: &str) -> Option<String> {
    let code = line.trim();
    let rest = code.strip_prefix("import")?;
    // Reject `important`; the keyword must be followed by whitespace.
    if !rest.starts_with(|c: char| c.is_whitespace()) {
        return None;
    }
    let mut rest = rest.trim_start();
    // Java static imports name a member, so the type before it stays the target.
    if let Some(after) = rest.strip_prefix("static") {
        if after.starts_with(|c: char| c.is_whitespace()) {
            rest = after.trim_start();
        }
    }
    // Stop at the terminator or at a Kotlin alias (`import a.B as C`).
    let path = rest
        .split(|c: char| c == ';' || c.is_whitespace())
        .next()
        .unwrap_or("");
    if let Some(wildcard) = path.strip_suffix(".*") {
        return non_empty(wildcard);
    }
    // The last segment names the imported type or member; the rest is the
    // package. A nested class is therefore attributed to its outer class, the
    // best package-level answer a line-based parser can give.
    path.rsplit_once('.')
        .and_then(|(package, _)| non_empty(package))
}

/// `text` as a `String`, or `None` when it is empty.
fn non_empty(text: &str) -> Option<String> {
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

/// Whether `candidate` is `target` itself or one of its subpackages.
fn covers(candidate: &str, target: &str) -> bool {
    candidate == target
        || candidate
            .strip_prefix(target)
            .is_some_and(|rest| rest.starts_with('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(from: &str, to: &str, path: &str, line: usize) -> Edge {
        Edge {
            from: from.to_string(),
            to: to.to_string(),
            path: path.to_string(),
            line,
        }
    }

    #[test]
    fn edges_are_one_per_import_and_sorted() {
        let files = vec![
            (
                "app/src/main/java/com/b/B.kt".to_string(),
                "package com.b\n\nimport com.a.A\nimport com.z.Z;\n",
            ),
            (
                "app/src/main/java/com/a/A.kt".to_string(),
                "package com.a\nimport com.b.B\n",
            ),
        ];
        let found = edges(&files);
        let keys: Vec<(&str, &str, &str, usize)> = found
            .iter()
            .map(|e| (e.from.as_str(), e.to.as_str(), e.path.as_str(), e.line))
            .collect();
        assert_eq!(
            keys,
            vec![
                ("com.a", "com.b", "app/src/main/java/com/a/A.kt", 2),
                ("com.b", "com.a", "app/src/main/java/com/b/B.kt", 3),
                ("com.b", "com.z", "app/src/main/java/com/b/B.kt", 4),
            ]
        );
    }

    #[test]
    fn wildcard_and_aliased_imports_resolve_to_packages() {
        let files = vec![(
            "app/src/main/java/com/a/A.kt".to_string(),
            "package com.a\nimport com.lib.*\nimport com.other.O as Alias\n",
        )];
        let found = edges(&files);
        let targets: Vec<&str> = found.iter().map(|e| e.to.as_str()).collect();
        assert_eq!(targets, vec!["com.lib", "com.other"]);
    }

    #[test]
    fn production_paths() {
        assert!(production("app/src/main/java/com/example/Foo.kt"));
        assert!(production("app\\src\\main\\java\\com\\example\\Foo.kt"));
        assert!(!production("app/src/test/java/com/example/FooTest.kt"));
        assert!(!production(
            "app\\src\\test\\java\\com\\example\\FooTest.kt"
        ));
        assert!(!production(
            "app/src/androidTest/java/com/example/FooTest.kt"
        ));
    }

    #[test]
    fn referencers_dedupe_by_package() {
        let edges = vec![
            edge("com.a", "com.lib", "app/src/main/java/com/a/A.kt", 3),
            edge("com.a", "com.lib", "app/src/main/java/com/a/B.kt", 7),
            edge("com.b", "com.lib", "app/src/main/java/com/b/C.kt", 4),
        ];
        let found = referencers(&edges, "com.lib");
        let from: Vec<&str> = found.iter().map(|e| e.from.as_str()).collect();
        assert_eq!(from, vec!["com.a", "com.b"]);
        // The first edge in sorted order survives deduplication.
        assert_eq!(found[0].path, "app/src/main/java/com/a/A.kt");
    }

    #[test]
    fn subpackage_matches_but_test_sources_do_not() {
        let edges = vec![
            edge(
                "com.app",
                "com.lib.internal",
                "app/src/main/java/com/app/A.kt",
                2,
            ),
            edge("com.test", "com.lib", "app/src/test/java/com/test/T.kt", 2),
            edge(
                "com.other",
                "com.library",
                "app/src/main/java/com/other/O.kt",
                2,
            ),
        ];
        let found = referencers(&edges, "com.lib");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].from, "com.app");
    }

    #[test]
    fn transitive_follows_two_hops() {
        let edges = vec![
            edge(
                "com.app",
                "com.feature",
                "app/src/main/java/com/app/A.kt",
                1,
            ),
            edge(
                "com.feature",
                "com.lib",
                "app/src/main/java/com/feature/F.kt",
                1,
            ),
        ];
        assert_eq!(
            transitive(&edges, "com.lib"),
            vec!["com.feature", "com.app"]
        );
    }

    #[test]
    fn transitive_terminates_on_cycles() {
        let edges = vec![
            edge("com.a", "com.b", "p", 1),
            edge("com.b", "com.a", "p", 1),
            edge("com.a", "com.lib", "p", 1),
        ];
        assert_eq!(transitive(&edges, "com.lib"), vec!["com.a", "com.b"]);
    }

    #[test]
    fn transitive_skips_test_sources() {
        let edges = vec![
            edge("com.app", "com.lib", "app/src/main/java/com/app/A.kt", 1),
            edge("com.test", "com.lib", "app/src/test/java/com/test/T.kt", 1),
        ];
        assert_eq!(transitive(&edges, "com.lib"), vec!["com.app"]);
    }

    #[test]
    fn summary_counts_packages() {
        let edges = vec![
            edge("com.a", "com.lib", "app/src/main/java/com/a/A.kt", 1),
            edge("com.b", "com.lib", "app/src/main/java/com/b/B.kt", 1),
            edge("com.c", "com.lib", "app/src/main/java/com/c/C.kt", 1),
        ];
        let found = referencers(&edges, "com.lib");
        assert_eq!(summary(&found), "3 package(s) reference the library");
    }

    #[test]
    fn empty_inputs_stay_empty() {
        assert!(edges(&[]).is_empty());
        assert!(referencers(&[], "com.lib").is_empty());
        assert!(transitive(&[], "com.lib").is_empty());
        assert_eq!(summary(&[]), "0 package(s) reference the library");
    }
}
