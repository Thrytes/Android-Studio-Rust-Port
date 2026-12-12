//! Flatten a package hierarchy into sibling rows.
//!
//! The package tree nests deep namespaces (`com.app.ui.home` under
//! `com.app.ui`). Flattening keeps every package a sibling row while
//! `full_name` preserves the fully qualified name, so the UI can show a
//! short leaf label and still address the real package.

use std::collections::{BTreeMap, BTreeSet};

/// One flattened package row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Short label shown in the list (the leaf segment).
    pub display: String,
    /// Fully qualified package name, kept for lookups and grouping.
    pub full_name: String,
}

/// Flatten packages into one entry per package, sorted by full name.
///
/// Display is only the leaf segment; the full name rides along so two deep
/// packages such as `com.app.ui.home` and `com.app.ui.settings` render as
/// siblings `home` / `settings` without losing their identity.
pub fn flatten(packages: &[String]) -> Vec<Entry> {
    let mut entries: Vec<Entry> = packages
        .iter()
        .map(|package| Entry {
            display: leaf(package).to_string(),
            full_name: package.clone(),
        })
        .collect();
    entries.sort_by(|a, b| a.full_name.cmp(&b.full_name));
    entries
}

/// Parent package: everything before the last dot, or `""` for a root name.
pub fn parent_of(package: &str) -> String {
    match package.rfind('.') {
        Some(dot) => package[..dot].to_string(),
        None => String::new(),
    }
}

/// Leaf segment: everything after the last dot, or the whole name.
pub fn leaf(package: &str) -> &str {
    match package.rfind('.') {
        Some(dot) => &package[dot + 1..],
        None => package,
    }
}

/// Other packages sharing `package`'s parent, sorted.
pub fn siblings(packages: &[String], package: &str) -> Vec<String> {
    let parent = parent_of(package);
    let mut result: Vec<String> = packages
        .iter()
        .filter(|other| other.as_str() != package && parent_of(other) == parent)
        .cloned()
        .collect();
    result.sort();
    result
}

/// Group packages by parent: parent to sorted leaf names, parents sorted.
pub fn group(packages: &[String]) -> Vec<(String, Vec<String>)> {
    // A BTreeMap keeps parents ordered while leaves accumulate per parent.
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for package in packages {
        groups
            .entry(parent_of(package))
            .or_default()
            .push(leaf(package).to_string());
    }
    groups
        .into_iter()
        .map(|(parent, mut leaves)| {
            leaves.sort();
            (parent, leaves)
        })
        .collect()
}

/// Short status line: `4 package(s) in 2 group(s)`.
pub fn summary(entries: &[Entry]) -> String {
    // Groups are distinct parents; the set dedupes siblings for the count.
    let groups: BTreeSet<String> = entries
        .iter()
        .map(|entry| parent_of(&entry.full_name))
        .collect();
    format!("{} package(s) in {} group(s)", entries.len(), groups.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packages(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn flatten_keeps_leaf_display_and_full_name() {
        let entries = flatten(&packages(&["com.app.ui.settings", "com.app.ui.home"]));
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].display, "home");
        assert_eq!(entries[0].full_name, "com.app.ui.home");
        assert_eq!(entries[1].display, "settings");
        assert_eq!(entries[1].full_name, "com.app.ui.settings");
    }

    #[test]
    fn parent_of_strips_leaf() {
        assert_eq!(parent_of("com.app.ui.home"), "com.app.ui");
        assert_eq!(parent_of("home"), "");
        assert_eq!(parent_of("com"), "");
    }

    #[test]
    fn leaf_keeps_last_segment() {
        assert_eq!(leaf("com.app.ui.home"), "home");
        assert_eq!(leaf("home"), "home");
    }

    #[test]
    fn siblings_share_parent() {
        let all = packages(&["com.app.ui.home", "com.app.ui.settings", "com.app.data"]);
        assert_eq!(
            siblings(&all, "com.app.ui.home"),
            vec!["com.app.ui.settings"]
        );
    }

    #[test]
    fn siblings_none_for_only_child() {
        let all = packages(&["com.app.ui.home", "com.app.data"]);
        assert!(siblings(&all, "com.app.ui.home").is_empty());
    }

    #[test]
    fn group_collects_leaves_by_parent() {
        let all = packages(&["com.app.ui.settings", "com.app.ui.home", "com.app.data"]);
        assert_eq!(
            group(&all),
            vec![
                ("com.app".to_string(), vec!["data".to_string()]),
                (
                    "com.app.ui".to_string(),
                    vec!["home".to_string(), "settings".to_string()],
                ),
            ]
        );
    }

    #[test]
    fn summary_counts_packages_and_groups() {
        let entries = flatten(&packages(&[
            "com.app.ui.home",
            "com.app.ui.settings",
            "com.app.data",
            "org.other",
        ]));
        assert_eq!(summary(&entries), "4 package(s) in 3 group(s)");
    }

    #[test]
    fn empty_input_is_empty_output() {
        assert!(flatten(&[]).is_empty());
        assert!(siblings(&[], "com.app.ui.home").is_empty());
        assert!(group(&[]).is_empty());
        assert_eq!(summary(&[]), "0 package(s) in 0 group(s)");
    }
}
