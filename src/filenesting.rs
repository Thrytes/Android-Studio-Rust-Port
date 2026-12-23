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
use std::path::{Path, PathBuf};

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
        (&left.parent_suffix, &left.child_suffix).cmp(&(&right.parent_suffix, &right.child_suffix))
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

/// Serialize rules back to the text form accepted by [`parse`].
///
/// Used to keep a user-edited rule list in settings: parse, edit, write back.
pub fn rules_to_text(rules: &[Rule]) -> String {
    let mut text = String::new();
    for rule in rules {
        text.push_str(&rule.parent_suffix);
        text.push_str(" -> ");
        text.push_str(&rule.child_suffix);
        text.push('\n');
    }
    text
}

/// Lines of a user-edited rule text that [`parse`] would silently skip.
///
/// Returns `(1-based line number, reason)`. Blank lines and comments are valid,
/// so only a line that looks like a rule and cannot be used is reported. The
/// settings UI shows these next to the text field instead of dropping a typo.
pub fn invalid_lines(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        match line.split_once("->") {
            None => out.push((index + 1, "missing '->'".to_string())),
            Some((parent, child)) => {
                if parent.trim().is_empty() {
                    out.push((index + 1, "empty parent suffix".to_string()));
                } else if child.trim().is_empty() {
                    out.push((index + 1, "empty child suffix".to_string()));
                }
            }
        }
    }
    out
}

/// Nest files inside each of their own directories.
///
/// [`nest`] compares bare names, so two modules that both contain `Main.kt`
/// would be merged if the whole project were passed at once. This groups by
/// parent directory first: every input path appears exactly once, as a
/// top-level entry with its nested children or as a peer with none.
pub fn nest_paths(paths: &[PathBuf], rules: &[Rule]) -> Vec<(PathBuf, Vec<PathBuf>)> {
    let mut by_dir: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    for path in paths {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        by_dir.entry(dir).or_default().insert(name.to_string());
    }
    let mut out = Vec::new();
    for (dir, names) in by_dir {
        let names: Vec<String> = names.into_iter().collect();
        for (parent, children) in nest(&names, rules) {
            out.push((
                dir.join(parent),
                children.into_iter().map(|child| dir.join(child)).collect(),
            ));
        }
    }
    out
}

/// [`nest_paths`] with nesting either on or off; disabled shows every path as
/// a peer, which is the tree after the user unchecks file nesting.
pub fn apply_paths(
    paths: &[PathBuf],
    rules: &[Rule],
    enabled: bool,
) -> Vec<(PathBuf, Vec<PathBuf>)> {
    if enabled {
        return nest_paths(paths, rules);
    }
    let peers: BTreeSet<PathBuf> = paths.iter().cloned().collect();
    peers.into_iter().map(|path| (path, Vec::new())).collect()
}

/// One-line status such as `5 file(s) in 3 group(s), 2 nested`.
pub fn summary(groups: &[(String, Vec<String>)]) -> String {
    let nested: usize = groups.iter().map(|(_, children)| children.len()).sum();
    let total = groups.len() + nested;
    format!(
        "{total} file(s) in {} group(s), {nested} nested",
        groups.len()
    )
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
        let groups = nest(
            &files(&["Main.kt", "MainActivity.test.kt"]),
            &default_rules(),
        );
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
        let groups = apply(
            &files(&["Main.kt", "Main.test.kt"]),
            &default_rules(),
            false,
        );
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

    #[test]
    fn rules_round_trip_through_text() {
        let rules = parse(".xml -> .generated.xml\n.kt -> .test.kt");
        let text = rules_to_text(&rules);
        assert_eq!(parse(&text), rules);
        assert!(rules_to_text(&[]).is_empty());
    }

    #[test]
    fn invalid_lines_explains_bad_rules() {
        let bad = invalid_lines("# comment\n\n.kt -> .test.kt\nbroken\n -> .x\n.kt ->\n");
        assert_eq!(
            bad,
            vec![
                (4, "missing '->'".to_string()),
                (5, "empty parent suffix".to_string()),
                (6, "empty child suffix".to_string()),
            ]
        );
        assert!(invalid_lines(".kt -> .test.kt\n// note\n").is_empty());
    }

    #[test]
    fn same_name_in_two_directories_does_not_nest() {
        let paths: Vec<PathBuf> = [
            "app/src/Main.kt",
            "app/src/Main.test.kt",
            "lib/src/Main.kt",
            "lib/src/Main.test.kt",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        let groups = nest_paths(&paths, &default_rules());
        assert_eq!(groups.len(), 2);
        for (parent, children) in groups {
            assert!(parent.ends_with("Main.kt"), "{parent:?}");
            assert_eq!(children.len(), 1, "{parent:?}");
            assert_eq!(
                children[0].parent(),
                parent.parent(),
                "child must stay in its parent's directory"
            );
        }
    }

    #[test]
    fn nest_paths_keeps_every_path_once() {
        let paths: Vec<PathBuf> = ["src/Main.kt", "src/Main.test.kt", "src/Other.kt"]
            .iter()
            .map(PathBuf::from)
            .collect();
        let groups = nest_paths(&paths, &default_rules());
        let mut flattened: Vec<PathBuf> = Vec::new();
        for (parent, children) in groups {
            flattened.push(parent);
            flattened.extend(children);
        }
        flattened.sort();
        let mut expected = paths;
        expected.sort();
        assert_eq!(flattened, expected);
    }

    #[test]
    fn apply_paths_disabled_shows_peers() {
        let paths: Vec<PathBuf> = ["src/Main.kt", "src/Main.test.kt"]
            .iter()
            .map(PathBuf::from)
            .collect();
        let groups = apply_paths(&paths, &default_rules(), false);
        assert_eq!(groups.len(), 2);
        assert!(groups.iter().all(|(_, children)| children.is_empty()));
        let nested = apply_paths(&paths, &default_rules(), true);
        assert_eq!(nested.len(), 1);
        assert_eq!(nested[0].1.len(), 1);
    }
}
