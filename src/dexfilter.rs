//! DEX package filter for the Class tree (RS-335).
//!
//! A DEX class listing is flat: one fully qualified class per line with its
//! method count (`com.app.Main 12`). This module parses that listing, narrows
//! it to an application namespace at a package-segment boundary and renders
//! the result as a package tree.

use std::collections::{BTreeMap, BTreeSet};

/// One class from a DEX listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassNode {
    pub name: String,
    pub methods: usize,
}

/// Parse lines of `class method-count` pairs into sorted, deduplicated nodes.
///
/// Blank lines and lines without a numeric method count are ignored. When a
/// class is listed more than once, the largest count is kept.
pub fn parse(text: &str) -> Vec<ClassNode> {
    // BTreeMap keeps the result sorted by class name and collapses repeats.
    let mut by_name: BTreeMap<String, usize> = BTreeMap::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let name = match fields.next() {
            Some(name) => name,
            None => continue,
        };
        let methods = match fields.next().and_then(|count| count.parse::<usize>().ok()) {
            Some(methods) => methods,
            None => continue,
        };
        // A class can be listed by several dex files; keep the largest count
        // so the tree never under-reports its methods.
        by_name
            .entry(name.to_string())
            .and_modify(|known| *known = (*known).max(methods))
            .or_insert(methods);
    }
    by_name
        .into_iter()
        .map(|(name, methods)| ClassNode { name, methods })
        .collect()
}

/// Classes inside `namespace`, matched at a package-segment boundary.
///
/// `com.app` selects `com.app.Main` and `com.app.ui.X` but not
/// `com.application.Y`. An empty namespace selects everything. Surrounding
/// dots are ignored, so `com.app.` means `com.app`.
pub fn filter<'a>(classes: &'a [ClassNode], namespace: &str) -> Vec<&'a ClassNode> {
    let namespace = namespace.trim_matches('.');
    if namespace.is_empty() {
        return classes.iter().collect();
    }
    classes
        .iter()
        .filter(|class| {
            class.name == namespace
                || class
                    .name
                    .strip_prefix(namespace)
                    .map_or(false, |rest| rest.starts_with('.'))
        })
        .collect()
}

/// One namespace's filtered class tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// Namespace after trimming dots; empty means everything.
    pub namespace: String,
    /// Classes inside the namespace.
    pub classes: usize,
    /// Methods summed over those classes.
    pub methods: usize,
    /// `tree` rows of the selected classes.
    pub rows: Vec<(usize, String)>,
}

/// Narrow `classes` to `namespace` and render its tree.
pub fn view(classes: &[ClassNode], namespace: &str) -> View {
    let selected = filter(classes, namespace);
    let owned: Vec<ClassNode> = selected.iter().map(|class| (*class).clone()).collect();
    View {
        namespace: namespace.trim_matches('.').to_string(),
        classes: selected.len(),
        methods: selected.iter().map(|class| class.methods).sum(),
        rows: tree(&owned),
    }
}

/// Package tree rows as `(depth, label)`, indented two spaces per level.
///
/// Every package gets a row, with its classes listed under it and sorted by
/// name. A class in the default package sits at depth 0.
pub fn tree(classes: &[ClassNode]) -> Vec<(usize, String)> {
    let mut packages: BTreeSet<String> = BTreeSet::new();
    let mut members: BTreeMap<String, Vec<&ClassNode>> = BTreeMap::new();

    for class in classes {
        let package = package_of(&class.name).unwrap_or("");
        members
            .entry(package.to_string())
            .or_default()
            .push(class);

        // Every ancestor gets a row too, so a lone `com.app.ui.X` still
        // shows `com` and `com.app`.
        let mut prefix = String::new();
        for segment in package.split('.').filter(|segment| !segment.is_empty()) {
            if !prefix.is_empty() {
                prefix.push('.');
            }
            prefix.push_str(segment);
            packages.insert(prefix.clone());
        }
    }

    for list in members.values_mut() {
        list.sort_by(|a, b| a.name.cmp(&b.name));
    }

    let mut rows = Vec::new();
    // Default-package classes have no package row to hang under.
    if let Some(list) = members.get("") {
        for class in list {
            rows.push((
                0,
                format!("{} ({})", simple_name(&class.name), class.methods),
            ));
        }
    }
    for package in &packages {
        // A package with n segments is drawn at depth n - 1; its classes
        // follow one level deeper.
        let depth = package.matches('.').count();
        rows.push((
            depth,
            format!(
                "{}{}",
                "  ".repeat(depth),
                package.rsplit('.').next().unwrap_or(package)
            ),
        ));
        if let Some(list) = members.get(package) {
            for class in list {
                rows.push((
                    depth + 1,
                    format!(
                        "{}{} ({})",
                        "  ".repeat(depth + 1),
                        simple_name(&class.name),
                        class.methods
                    ),
                ));
            }
        }
    }
    rows
}

/// Unique package paths of `classes`, sorted.
///
/// Classes in the default package contribute no package path.
pub fn packages(classes: &[ClassNode]) -> Vec<String> {
    let mut found: BTreeSet<&str> = BTreeSet::new();
    for class in classes {
        if let Some(package) = package_of(&class.name) {
            found.insert(package);
        }
    }
    found.into_iter().map(str::to_string).collect()
}

/// One-line count of the classes and packages selected by `namespace`.
///
/// With an empty namespace the ` in ...` suffix is dropped.
pub fn summary(classes: &[ClassNode], namespace: &str) -> String {
    let namespace = namespace.trim_matches('.');
    let selected = filter(classes, namespace);
    let mut found: BTreeSet<&str> = BTreeSet::new();
    for class in &selected {
        if let Some(package) = package_of(&class.name) {
            found.insert(package);
        }
    }
    let counts = format!("{} class(es), {} package(s)", selected.len(), found.len());
    if namespace.is_empty() {
        counts
    } else {
        format!("{counts} in {namespace}")
    }
}

/// Package part of a class name (`com.app` for `com.app.Main`).
fn package_of(name: &str) -> Option<&str> {
    name.rsplit_once('.').map(|(package, _)| package)
}

/// Last dotted segment of a class name (`Main` for `com.app.Main`).
fn simple_name(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<ClassNode> {
        parse(
            "\
com.app.ui.Button 4
com.app.Main 12
com.other.Util 3
com.application.Y 2
",
        )
    }

    #[test]
    fn parse_sorts_by_name() {
        let classes = parse("com.z.Z 1\ncom.a.A 2\n");

        let names: Vec<&str> = classes.iter().map(|class| class.name.as_str()).collect();
        assert_eq!(names, vec!["com.a.A", "com.z.Z"]);
        assert_eq!(classes[0].methods, 2);
    }

    #[test]
    fn parse_dedupes_keeping_largest_count() {
        let classes = parse("com.app.Main 12\ncom.app.Main 15\ncom.app.Main 3\n");

        assert_eq!(classes.len(), 1);
        assert_eq!(classes[0].name, "com.app.Main");
        assert_eq!(classes[0].methods, 15);
    }

    #[test]
    fn parse_skips_malformed_lines() {
        let classes = parse("com.app.Main\n\ncom.app.UI x\ncom.app.Real 7\n");

        assert_eq!(classes.len(), 1);
        assert_eq!(classes[0].name, "com.app.Real");
    }

    #[test]
    fn filter_matches_namespace_and_children() {
        let classes = sample();

        let names: Vec<&str> = filter(&classes, "com.app")
            .iter()
            .map(|class| class.name.as_str())
            .collect();
        assert_eq!(names, vec!["com.app.Main", "com.app.ui.Button"]);
    }

    #[test]
    fn filter_respects_segment_boundary() {
        let classes = sample();

        let names: Vec<&str> = filter(&classes, "com.app")
            .iter()
            .map(|class| class.name.as_str())
            .collect();
        assert!(!names.contains(&"com.application.Y"));
    }

    #[test]
    fn empty_namespace_returns_all() {
        let classes = sample();

        assert_eq!(filter(&classes, "").len(), classes.len());
    }

    #[test]
    fn tree_rows_carry_package_depth() {
        let classes = parse("com.app.ui.Button 4\ncom.app.Main 12\ncom.other.Util 3\n");

        let rows = tree(&classes);
        let expected = vec![
            (0, "com".to_string()),
            (1, "  app".to_string()),
            (2, "    Main (12)".to_string()),
            (2, "    ui".to_string()),
            (3, "      Button (4)".to_string()),
            (1, "  other".to_string()),
            (2, "    Util (3)".to_string()),
        ];
        assert_eq!(rows, expected);
    }

    #[test]
    fn packages_are_unique_and_sorted() {
        let classes = parse("com.app.ui.X 1\ncom.app.Main 2\ncom.app.ui.Y 3\n");

        assert_eq!(packages(&classes), vec!["com.app", "com.app.ui"]);
    }

    #[test]
    fn summary_counts_filtered_classes_and_packages() {
        let classes = parse("com.app.Main 1\ncom.app.ui.X 2\ncom.app.ui.Y 3\ncom.other.Z 4\n");

        assert_eq!(
            summary(&classes, "com.app"),
            "3 class(es), 2 package(s) in com.app"
        );
    }

    #[test]
    fn empty_input() {
        let classes = parse("");

        assert!(classes.is_empty());
        assert!(tree(&classes).is_empty());
        assert!(packages(&classes).is_empty());
        assert_eq!(
            summary(&classes, "com.app"),
            "0 class(es), 0 package(s) in com.app"
        );
    }

    #[test]
    fn view_narrows_and_counts_the_namespace() {
        let classes = parse(
            "com.app.Main 12\ncom.app.ui.Screen 7\ncom.application.Other 5\ncom.other.X 3\n",
        );
        let narrowed = view(&classes, "com.app.");
        assert_eq!(narrowed.namespace, "com.app");
        assert_eq!(narrowed.classes, 2);
        assert_eq!(narrowed.methods, 19);
        assert!(narrowed.rows.iter().any(|(_, row)| row.trim() == "ui"));
        assert!(!narrowed.rows.iter().any(|(_, row)| row.contains("Other")));
    }

    #[test]
    fn empty_view_is_everything_or_nothing() {
        let classes = parse("com.app.Main 12\n");
        let all = view(&classes, "");
        assert_eq!(all.classes, 1);
        assert_eq!(all.methods, 12);
        let none = view(&classes, "org.none");
        assert_eq!(none.classes, 0);
        assert_eq!(none.methods, 0);
        assert!(none.rows.is_empty());
    }
}
