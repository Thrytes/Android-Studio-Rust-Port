//! Compose compiler metrics: classify the types and functions listed in a
//! `*-composables.txt` report.
//!
//! When metrics are enabled the Compose compiler writes a report next to the
//! build output (`build/compose_metrics/<variant>-composables.txt`). Each
//! declaration starts with markers, then the declaration kind and its name:
//!
//! ```text
//! stable class User {
//! unstable class Screen {
//! restartable fun Home(
//! skippable fun Row(
//! ```
//!
//! The report is a line walk rather than a structured file: names repeat (a
//! nested declaration is printed under each enclosing one), and a function can
//! carry more than one marker (`restartable skippable fun`). Parsing therefore
//! keeps the first classification seen for a name and sorts by name.

use std::collections::BTreeMap;

/// Markers the compiler prints before a declaration.
const CLASSIFICATIONS: [&str; 4] = ["stable", "unstable", "restartable", "skippable"];

/// Parse a composables report into `(name, classification)` pairs.
///
/// Accepted lines:
///
/// ```text
/// stable class User {
/// unstable class Screen {
/// restartable fun Home(
/// skippable fun Row(
/// ```
///
/// Other lines (properties, imports, blank lines) are ignored. The result is
/// sorted by name; when a name appears more than once its first
/// classification is kept.
pub fn parse(text: &str) -> Vec<(String, String)> {
    let mut by_name: BTreeMap<String, String> = BTreeMap::new();
    for line in text.lines() {
        let Some((name, classification)) = parse_line(line) else {
            continue;
        };
        // A name can be reported once per enclosing declaration: the first
        // classification is the one the compiler computed for the declaration.
        by_name
            .entry(name)
            .or_insert_with(|| classification.to_string());
    }
    by_name.into_iter().collect()
}

/// Classification of one type or function, or `None` when it is not listed.
pub fn stability_of<'a>(entries: &'a [(String, String)], ty: &str) -> Option<&'a str> {
    entries
        .iter()
        .find(|(name, _)| name == ty)
        .map(|(_, classification)| classification.as_str())
}

/// Names classified `unstable`, in report order (sorted by name).
///
/// Unstable types are the ones Compose cannot skip: their equality cannot be
/// trusted, so every read of them invalidates the composable.
pub fn unstable<'a>(entries: &'a [(String, String)]) -> Vec<&'a str> {
    entries
        .iter()
        .filter(|(_, classification)| classification == "unstable")
        .map(|(name, _)| name.as_str())
        .collect()
}

/// Names classified `skippable`, in report order (sorted by name).
pub fn skippable<'a>(entries: &'a [(String, String)]) -> Vec<&'a str> {
    entries
        .iter()
        .filter(|(_, classification)| classification == "skippable")
        .map(|(name, _)| name.as_str())
        .collect()
}

/// One-line overview: `12 composable(s): 8 stable, 4 unstable`.
///
/// The total is every parsed entry; `restartable` and `skippable` functions
/// still count as composables even though they are not in either breakdown.
pub fn summary(entries: &[(String, String)]) -> String {
    let stable = entries
        .iter()
        .filter(|(_, classification)| classification == "stable")
        .count();
    let unstable = entries
        .iter()
        .filter(|(_, classification)| classification == "unstable")
        .count();
    format!(
        "{} composable(s): {} stable, {} unstable",
        entries.len(),
        stable,
        unstable
    )
}

/// Path of the composables report for one Gradle module and variant.
///
/// Always forward-slashed, even when the module name arrives with Windows
/// separators or a trailing separator.
pub fn module_report_path(module: &str, variant: &str) -> String {
    let module = module.replace('\\', "/");
    let module = module.trim_end_matches('/');
    format!("{module}/build/compose_metrics/{variant}-composables.txt")
}

/// Parse one report line into `(name, classification)`.
///
/// Returns `None` for property lines (`stable val name: String`) and any other
/// line without a `class` or `fun` declaration.
fn parse_line(line: &str) -> Option<(String, String)> {
    let mut tokens = line.split_whitespace();
    let classification = tokens.next()?;
    if !CLASSIFICATIONS.contains(&classification) {
        return None;
    }

    // A function can be marked twice (`restartable skippable fun`), so scan
    // forward to the declaration keyword instead of assuming it comes next.
    let mut name = None;
    while let Some(token) = tokens.next() {
        if token == "class" || token == "fun" {
            name = tokens.next();
            break;
        }
    }
    // The report closes a declaration with `{` or `(`; the name ends before it.
    let name = name?.trim_end_matches(['{', '(']);
    if name.is_empty() {
        return None;
    }
    Some((name.to_string(), classification.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, classification)| (name.to_string(), classification.to_string()))
            .collect()
    }

    #[test]
    fn parses_stable_class() {
        assert_eq!(
            parse("stable class User {"),
            entries(&[("User", "stable")])
        );
    }

    #[test]
    fn parses_unstable_class() {
        assert_eq!(
            parse("unstable class Screen {"),
            entries(&[("Screen", "unstable")])
        );
    }

    #[test]
    fn parses_restartable_and_skippable_fun() {
        let text = "restartable fun Home(\nskippable fun Row(";
        assert_eq!(
            parse(text),
            entries(&[("Home", "restartable"), ("Row", "skippable")])
        );
    }

    #[test]
    fn sorts_by_name_and_keeps_first_classification() {
        let text = "unstable class Zed {\nstable class Alpha {\nunstable class Zed {";
        assert_eq!(
            parse(text),
            entries(&[("Alpha", "stable"), ("Zed", "unstable")])
        );
    }

    #[test]
    fn stability_of_finds_and_misses() {
        let list = entries(&[("User", "stable"), ("Screen", "unstable")]);
        assert_eq!(stability_of(&list, "User"), Some("stable"));
        assert_eq!(stability_of(&list, "Screen"), Some("unstable"));
        assert_eq!(stability_of(&list, "Missing"), None);
    }

    #[test]
    fn unstable_lists_only_unstable_names() {
        let list = entries(&[
            ("User", "stable"),
            ("Screen", "unstable"),
            ("Row", "skippable"),
        ]);
        assert_eq!(unstable(&list), vec!["Screen"]);
    }

    #[test]
    fn skippable_lists_only_skippable_names() {
        let list = entries(&[
            ("User", "stable"),
            ("Home", "restartable"),
            ("Row", "skippable"),
        ]);
        assert_eq!(skippable(&list), vec!["Row"]);
    }

    #[test]
    fn summary_counts_categories() {
        let list = entries(&[
            ("A", "stable"),
            ("B", "stable"),
            ("C", "unstable"),
            ("D", "skippable"),
        ]);
        assert_eq!(summary(&list), "4 composable(s): 2 stable, 1 unstable");
    }

    #[test]
    fn module_report_path_is_forward_slashed() {
        assert_eq!(
            module_report_path("app", "debug"),
            "app/build/compose_metrics/debug-composables.txt"
        );
        assert_eq!(
            module_report_path("feature\\home\\", "release"),
            "feature/home/build/compose_metrics/release-composables.txt"
        );
    }

    #[test]
    fn empty_input_stays_empty() {
        assert!(parse("").is_empty());
        assert!(parse("stable val name: String\n\nimport androidx.compose").is_empty());
        assert!(unstable(&[]).is_empty());
        assert!(skippable(&[]).is_empty());
        assert_eq!(summary(&[]), "0 composable(s): 0 stable, 0 unstable");
    }
}
