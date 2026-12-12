//! File nesting rules for the project tree.
//!
//! Android Studio's file nesting collapses related files under one parent:
//! `Main.test.kt` under `Main.kt`, `layout.generated.xml` under `layout.xml`,
//! `build.gradle.kts` under `build.gradle`. A rule is a pair of suffixes
//! (`.kt -> .test.kt`); a child's name is its parent's stem with the child
//! suffix appended.
//!
//! This module is deliberately standalone: it uses only `std`, so it can also
//! be compiled as its own crate root, and malformed rule lines are skipped
//! rather than panicking.

use std::collections::{BTreeMap, BTreeSet};

/// One nesting rule: files ending in `parent_suffix` may contain files ending
/// in `child_suffix`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    /// Suffix of the visible parent file, for example `.kt`.
    pub parent_suffix: String,
    /// Suffix of the nested child file, for example `.test.kt`.
    pub child_suffix: String,
}

/// Parse nesting rules, one per line as `.kt -> .test.kt`.
///
/// Blank lines and comments (`#` or `//`) are skipped. The result is sorted
/// and deduplicated so the same suffix pair is never applied twice.
pub fn parse(text: &str) -> Vec<Rule> {
    let mut rules: Vec<Rule> = text.lines().filter_map(parse_line).collect();
    rules.sort_by(|left, right| {
        (&left.parent_suffix, &left.child_suffix)
            .cmp(&(&right.parent_suffix, &right.child_suffix))
    });
    rules.dedup();
    rules
}

/// Parse one rule line; `None` for blanks, comments and lines without `->`.
fn parse_line(line: &str) -> Option<Rule> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
        return None;
    }
    let (parent, child) = line.split_once("->")?;
    let parent = parent.trim();
    let child = child.trim();
    // A half-written rule would match every file, so require both sides.
    if parent.is_empty() || child.is_empty() {
        return None;
    }
    Some(Rule {
        parent_suffix: parent.to_string(),
        child_suffix: child.to_string(),
    })
}

/// Rules Android Studio enables by default for Kotlin, XML and Gradle files.
pub fn default_rules() -> Vec<Rule> {
    parse(".gradle -> .gradle.kts\n.kt -> .test.kt\n.xml -> .generated.xml")
}

/// Group `files` by the nesting `rules`.
///
/// Returns one entry per top-level file with its children sorted. A file
/// claimed as a child is not repeated as a top-level entry; files that match
/// no rule stay visible with an empty child list so the tree never loses a
/// file. Rules are one level deep: a nested child does not nest its own
/// children.
pub fn nest(files: &[String], rules: &[Rule]) -> Vec<(String, Vec<String>)> {
    let names: BTreeSet<String> = files.iter().cloned().collect();

    // Shortest names first. A child is longer than its parent (the child
    // suffix is appended to the parent stem), so a parent claims its children
    // before those children are considered as parents themselves. The stable
    // sort keeps alphabetical order within one length, making the outcome
    // independent of the order the tree hands files over.
    let mut ordered: Vec<&str> = names.iter().map(String::as_str).collect();
    ordered.sort_by_key(|name| name.len());

    let mut claimed: BTreeSet<String> = BTreeSet::new();
    let mut children_of: BTreeMap<&str, Vec<String>> = BTreeMap::new();

    for &file in &ordered {
        if claimed.contains(file) {
            continue;
        }
        let mut children: Vec<String> = Vec::new();
        for rule in rules {
            let Some(stem) = file.strip_suffix(rule.parent_suffix.as_str()) else {
                continue;
            };
            let child = format!("{stem}{}", rule.child_suffix);
            // The child must be exactly stem + child suffix. A bare prefix
            // test would let Main.kt swallow MainActivity.test.kt.
            if child == file
                || !names.contains(child.as_str())
                || claimed.contains(&child)
                || children.contains(&child)
            {
                continue;
            }
            children.push(child);
        }
        children.sort();
        for child in &children {
            claimed.insert(child.clone());
        }
        if !children.is_empty() {
            children_of.insert(file, children);
        }
    }

    names
        .iter()
        .filter(|name| !claimed.contains(*name))
        .map(|name| {
            let children = children_of.get(name.as_str()).cloned().unwrap_or_default();
            (name.clone(), children)
        })
        .collect()
}

/// The tree grouping with nesting either on or off.
///
/// Disabled rules show every file as a peer with no children, which is what
/// the user sees after unchecking file nesting in the project view settings.
pub fn apply(files: &[String], rules: &[Rule], enabled: bool) -> Vec<(String, Vec<String>)> {
    if enabled {
        return nest(files, rules);
    }
    let names: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    names
        .into_iter()
        .map(|name| (name.to_string(), Vec::new()))
        .collect()
}

/// One-line status such as `5 file(s) in 3 group(s), 2 nested`.
pub fn summary(groups: &[(String, Vec<String>)]) -> String {
    let nested: usize = groups.iter().map(|(_, children)| children.len()).sum();
    let total = groups.len() + nested;
    format!("{total} file(s) in {} group(s), {nested} nested", groups.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn parse_rule() {
        let rules = parse(".kt -> .test.kt");
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].parent_suffix, ".kt");
        assert_eq!(rules[0].child_suffix, ".test.kt");
    }

    #[test]
    fn parse_skips_comments_and_blanks() {
        let rules = parse("# Kotlin tests\n\n  .kt -> .test.kt  \n// XML\n.xml -> .generated.xml");
        assert_eq!(rules.len(), 2);
    }

    #[test]
    fn parse_dedupe() {
        let rules = parse(".kt -> .test.kt\n.kt -> .test.kt\n.xml -> .generated.xml");
        assert_eq!(rules.len(), 2);
        // Sorted by parent suffix, so the Kotlin rule comes first.
        assert_eq!(rules[0].parent_suffix, ".kt");
        assert_eq!(rules[1].parent_suffix, ".xml");
    }

    #[test]
    fn default_rules_non_empty() {
        let rules = default_rules();
        assert!(!rules.is_empty());
        for (parent, child) in [
            (".kt", ".test.kt"),
            (".xml", ".generated.xml"),
            (".gradle", ".gradle.kts"),
        ] {
            assert!(rules
                .iter()
                .any(|rule| rule.parent_suffix == parent && rule.child_suffix == child));
        }
    }

    #[test]
    fn nest_one_pair() {
        let groups = nest(&files(&["Main.kt", "Main.test.kt"]), &default_rules());
        assert_eq!(
            groups,
            vec![("Main.kt".to_string(), vec!["Main.test.kt".to_string()])]
        );
    }

    #[test]
    fn nest_two_parents_sorted() {
        let groups = nest(
            &files(&["B.kt", "B.test.kt", "A.kt", "A.test.kt"]),
            &default_rules(),
        );
        assert_eq!(
            groups,
            vec![
                ("A.kt".to_string(), vec!["A.test.kt".to_string()]),
                ("B.kt".to_string(), vec!["B.test.kt".to_string()]),
            ]
        );
    }

    #[test]
    fn nest_requires_exact_stem() {
        let groups = nest(&files(&["Main.kt", "MainActivity.test.kt"]), &default_rules());
        assert_eq!(
            groups,
            vec![
                ("Main.kt".to_string(), vec![]),
                ("MainActivity.test.kt".to_string(), vec![]),
            ]
        );
    }

    #[test]
    fn apply_disabled_peers() {
        let groups = apply(&files(&["Main.kt", "Main.test.kt"]), &default_rules(), false);
        assert_eq!(
            groups,
            vec![
                ("Main.kt".to_string(), vec![]),
                ("Main.test.kt".to_string(), vec![]),
            ]
        );
    }

    #[test]
    fn apply_enabled() {
        let groups = apply(&files(&["Main.kt", "Main.test.kt"]), &default_rules(), true);
        assert_eq!(
            groups,
            vec![("Main.kt".to_string(), vec!["Main.test.kt".to_string()])]
        );
    }

    #[test]
    fn summary_counts_files_groups_and_nested() {
        let groups = vec![
            (
                "A.kt".to_string(),
                vec!["A.mock.kt".to_string(), "A.test.kt".to_string()],
            ),
            ("B.xml".to_string(), vec![]),
            ("C.gradle".to_string(), vec![]),
        ];
        assert_eq!(summary(&groups), "5 file(s) in 3 group(s), 2 nested");
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert!(default_rules().len() >= 3);
        assert!(nest(&[], &default_rules()).is_empty());
        assert!(apply(&[], &default_rules(), true).is_empty());
        assert!(apply(&[], &default_rules(), false).is_empty());
        assert_eq!(summary(&[]), "0 file(s) in 0 group(s), 0 nested");
    }
}
