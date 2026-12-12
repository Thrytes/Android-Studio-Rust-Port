//! Run all tests in one package (parity item RS-231).
//!
//! The Test Runner can scope a run to a package instead of a whole variant:
//! discovery keeps only the test classes under it and Gradle receives a
//! `--tests com.app.foo.*` filter. Keeping the package rules here means the
//! tree, the run button and the summary line agree on what "this package"
//! means, including its subpackages.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/runpackage.rs`).

/// Package part of a fully qualified class: everything before the last dot.
///
/// A class without a package (`BarTest`) yields `""`; callers use that to
/// mean "the default package".
pub fn package_of(class: &str) -> String {
    match class.rsplit_once('.') {
        Some((package, _)) => package.to_string(),
        None => String::new(),
    }
}

/// Whether `class` lives in `package` or one of its subpackages.
///
/// An empty package means every class matches; that is what the "run all
/// tests" entry in the tree passes. Matching is on dot-separated segments, so
/// `com.app.foo` matches `com.app.foo.bar.X` but not the sibling
/// `com.app.foobar.X`.
pub fn matches_package(class: &str, package: &str) -> bool {
    if package.is_empty() {
        return true;
    }
    let class_package = package_of(class);
    class_package == package
        || class_package
            .strip_prefix(package)
            .is_some_and(|rest| rest.starts_with('.'))
}

/// Test classes under `package`, sorted and deduplicated.
///
/// The input comes from an index scan whose order is not stable, and the same
/// class can be listed once per source set; sorting and deduping makes the
/// tree and the Gradle invocation deterministic.
pub fn discover(classes: &[String], package: &str) -> Vec<String> {
    let mut found: Vec<String> = classes
        .iter()
        .filter(|class| matches_package(class, package))
        .cloned()
        .collect();
    found.sort();
    found.dedup();
    found
}

/// Uppercase the first character of a variant name (`debug` -> `Debug`).
///
/// Only the first character changes: AGP keeps the rest of a flavour name
/// (`freeDebug` -> `FreeDebug`) when it builds the task name.
fn capitalize(variant: &str) -> String {
    let mut chars = variant.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Arguments for running every test in `package` through Gradle.
///
/// The filter is `com.app.foo.*`; an empty package uses `*` so the same run
/// configuration shape can run the whole module. The module's leading colon is
/// Gradle's project-path marker, not part of the name, so it is trimmed when
/// the caller already supplied it.
pub fn gradle_args(package: &str, module: &str, variant: &str) -> Vec<String> {
    let filter = if package.is_empty() {
        "*".to_string()
    } else {
        format!("{package}.*")
    };
    vec![
        format!(
            ":{}:test{}UnitTest",
            module.trim_start_matches(':'),
            capitalize(variant)
        ),
        "--tests".to_string(),
        filter,
    ]
}

/// One-line description of a package run, e.g.
/// `7 test class(es) in com.app.foo`.
pub fn summary(classes: &[String], package: &str) -> String {
    let count = discover(classes, package).len();
    if package.is_empty() {
        format!("{count} test class(es) in all packages")
    } else {
        format!("{count} test class(es) in {package}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classes(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn package_of_qualified_class() {
        assert_eq!(package_of("com.app.foo.BarTest"), "com.app.foo");
    }

    #[test]
    fn package_of_class_without_package_is_empty() {
        assert_eq!(package_of("BarTest"), "");
    }

    #[test]
    fn matches_exact_package() {
        assert!(matches_package("com.app.foo.BarTest", "com.app.foo"));
    }

    #[test]
    fn matches_subpackage() {
        assert!(matches_package("com.app.foo.bar.X", "com.app.foo"));
    }

    #[test]
    fn does_not_match_sibling_package() {
        // `com.app.foobar` shares the prefix but is not a subpackage.
        assert!(!matches_package("com.app.foobar.X", "com.app.foo"));
        assert!(!matches_package("com.app.bar.X", "com.app.foo"));
    }

    #[test]
    fn empty_package_matches_all() {
        assert!(matches_package("com.app.foo.BarTest", ""));
        assert!(matches_package("BarTest", ""));
    }

    #[test]
    fn discover_sorts_and_dedupes() {
        let input = classes(&[
            "com.app.foo.BTest",
            "com.app.foo.ATest",
            "com.app.bar.CTest",
            "com.app.foo.BTest",
        ]);
        assert_eq!(
            discover(&input, "com.app.foo"),
            classes(&["com.app.foo.ATest", "com.app.foo.BTest"])
        );
    }

    #[test]
    fn gradle_args_for_package() {
        assert_eq!(
            gradle_args("com.app.foo", "app", "debug"),
            vec![":app:testDebugUnitTest", "--tests", "com.app.foo.*"]
        );
    }

    #[test]
    fn gradle_args_empty_package_uses_wildcard() {
        assert_eq!(
            gradle_args("", "app", "debug"),
            vec![":app:testDebugUnitTest", "--tests", "*"]
        );
    }

    #[test]
    fn summary_counts_matching_classes() {
        let input = classes(&[
            "com.app.foo.ATest",
            "com.app.foo.BTest",
            "com.app.bar.CTest",
        ]);
        assert_eq!(
            summary(&input, "com.app.foo"),
            "2 test class(es) in com.app.foo"
        );
    }
}
