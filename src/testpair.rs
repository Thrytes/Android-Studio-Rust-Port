//! Pairing of test classes with the production classes they exercise.
//!
//! "Go to test" and "go to declaration" are one navigation problem seen from
//! two sides: `FooTest` points at `Foo`, and `Foo` points back at every test
//! class that exists for it. Android projects spread those classes over
//! `src/test`, `src/androidTest` and `src/main`, so pairing has to understand
//! source sets as well as the `Test`/`Tests` name suffix.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/testpair.rs`). Input paths may use `/` or `\`;
//! returned paths always use `/`.

use std::collections::BTreeSet;

/// Normalize Windows separators so every comparison uses one form.
fn normalize(path: &str) -> String {
    path.replace('\\', "/")
}

/// Last path segment (`app/src/FooTest.kt` -> `FooTest.kt`).
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Everything before the last separator, or `""` for a bare file name.
fn dir_name(path: &str) -> &str {
    match path.rfind(['/', '\\']) {
        Some(index) => &path[..index],
        None => "",
    }
}

/// Split `FooTest.kt` into (`FooTest`, `.kt`).
fn stem_and_suffix(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(index) => (&name[..index], &name[index..]),
        None => (name, ""),
    }
}

/// Does the file name use a conventional test class name?
fn has_test_suffix(name: &str) -> bool {
    name.ends_with("Test.kt") || name.ends_with("Test.java") || name.ends_with("Tests.kt")
}

/// Index of the source-set segment for `src/test` or `src/androidTest`.
fn test_source_index(path: &str) -> Option<usize> {
    let parts: Vec<&str> = path.split('/').collect();
    (1..parts.len()).find(|&index| {
        parts[index - 1].eq_ignore_ascii_case("src")
            && (parts[index].eq_ignore_ascii_case("test")
                || parts[index].eq_ignore_ascii_case("androidTest"))
    })
}

/// Index of the `main` source-set segment.
fn main_source_index(path: &str) -> Option<usize> {
    let parts: Vec<&str> = path.split('/').collect();
    (1..parts.len()).find(|&index| {
        parts[index - 1].eq_ignore_ascii_case("src") && parts[index].eq_ignore_ascii_case("main")
    })
}

/// Replace one segment while keeping the rest of the path untouched.
fn replace_segment(path: &str, index: usize, value: &str) -> String {
    let mut parts: Vec<&str> = path.split('/').collect();
    parts[index] = value;
    parts.join("/")
}

/// Remove one trailing `Test`/`Tests` from a class stem.
fn strip_test_suffix(stem: &str) -> Option<&str> {
    // `Tests` is the longer form, so try it before `Test`.
    for suffix in ["Tests", "Test"] {
        if let Some(rest) = stem.strip_suffix(suffix) {
            // `Test.kt` alone would leave an empty class name.
            if !rest.is_empty() {
                return Some(rest);
            }
        }
    }
    None
}

/// Join a directory and a file name without a stray separator.
fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// Is `path` a test class?
///
/// True inside `src/test`/`src/androidTest`, and also for a file whose name
/// ends in `Test.kt`, `Test.java` or `Tests.kt` when tests sit next to
/// production code. Helper classes in a test source set count too: they are
/// tests even without the suffix.
pub fn is_test(path: &str) -> bool {
    let path = normalize(path);
    test_source_index(&path).is_some() || has_test_suffix(file_name(&path))
}

/// The production class a test class exercises.
///
/// Swaps the test source set for `main` and removes one `Test`/`Tests` suffix
/// from the file stem: `app/src/test/java/com/app/FooTest.kt` becomes
/// `app/src/main/java/com/app/Foo.kt`. Returns `None` when the path is not a
/// test or its stem has no test suffix to remove.
pub fn production_for(test_path: &str) -> Option<String> {
    if !is_test(test_path) {
        return None;
    }
    let path = normalize(test_path);
    let (stem, suffix) = stem_and_suffix(file_name(&path));
    let production_name = format!("{}{suffix}", strip_test_suffix(stem)?);
    let dir = dir_name(&path);
    let dir = match test_source_index(&path) {
        Some(index) => replace_segment(dir, index, "main"),
        None => dir.to_string(),
    };
    Some(join(&dir, &production_name))
}

/// A test class for a production class.
///
/// `app/src/main/java/com/app/Foo.kt` becomes
/// `app/src/test/java/com/app/FooTest.kt`. Android instrumented tests are not
/// generated here; they still pair through [`production_for`]. Returns `None`
/// when `production_path` is already a test.
pub fn test_for(production_path: &str) -> Option<String> {
    if is_test(production_path) {
        return None;
    }
    let path = normalize(production_path);
    let (stem, suffix) = stem_and_suffix(file_name(&path));
    let test_name = format!("{stem}Test{suffix}");
    let dir = dir_name(&path);
    let dir = match main_source_index(&path) {
        Some(index) => replace_segment(dir, index, "test"),
        None => dir.to_string(),
    };
    Some(join(&dir, &test_name))
}

/// All test/production pairs present in `files`, as `(test, production)`.
///
/// Both directions count: a test whose production file is listed, and a
/// production file whose generated test is listed. Duplicate paths and
/// duplicate pairs collapse, and the result is sorted.
pub fn pairs(files: &[String]) -> Vec<(String, String)> {
    let paths: BTreeSet<String> = files.iter().map(|file| normalize(file)).collect();
    let mut found = BTreeSet::new();
    for path in &paths {
        if is_test(path) {
            if let Some(production) = production_for(path) {
                if paths.contains(&production) {
                    found.insert((path.clone(), production));
                }
            }
        } else if let Some(test) = test_for(path) {
            if paths.contains(&test) {
                found.insert((test, path.clone()));
            }
        }
    }
    found.into_iter().collect()
}

/// Test files with no production counterpart in `files`, sorted.
pub fn unmatched(files: &[String]) -> Vec<String> {
    let paths: BTreeSet<String> = files.iter().map(|file| normalize(file)).collect();
    let mut missing = BTreeSet::new();
    for path in &paths {
        if !is_test(path) {
            continue;
        }
        if production_for(path).is_some_and(|production| paths.contains(&production)) {
            continue;
        }
        missing.insert(path.clone());
    }
    missing.into_iter().collect()
}

/// One-line count for a status bar: `10 file(s), 4 pair(s), 2 unmatched test(s)`.
pub fn summary(files: &[String]) -> String {
    format!(
        "{} file(s), {} pair(s), {} unmatched test(s)",
        files.len(),
        pairs(files).len(),
        unmatched(files).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(items: &[&str]) -> Vec<String> {
        items.iter().map(|path| path.to_string()).collect()
    }

    #[test]
    fn is_test_detects_source_sets() {
        assert!(is_test("app/src/test/java/com/app/FooHelper.kt"));
        assert!(is_test(
            "app/src/androidTest/java/com/app/FooInstrumented.kt"
        ));
        // Windows checkouts can arrive with different casing.
        assert!(is_test(
            "app/src/AndroidTest/java/com/app/FooInstrumented.kt"
        ));
    }

    #[test]
    fn is_test_detects_name_suffix() {
        assert!(is_test("app/src/main/java/com/app/FooTest.kt"));
        assert!(is_test("app/src/main/java/com/app/FooTest.java"));
        assert!(is_test("app/src/main/java/com/app/FooTests.kt"));
    }

    #[test]
    fn is_test_rejects_other_paths() {
        assert!(!is_test("app/src/main/java/com/app/Foo.kt"));
        assert!(!is_test("app/src/main/java/com/app/FooTests.java"));
        assert!(!is_test("README.md"));
    }

    #[test]
    fn production_for_test_path() {
        assert_eq!(
            production_for("app/src/test/java/com/app/FooTest.kt"),
            Some("app/src/main/java/com/app/Foo.kt".to_string())
        );
    }

    #[test]
    fn production_for_android_test_path() {
        assert_eq!(
            production_for("app/src/androidTest/java/com/app/FooTest.kt"),
            Some("app/src/main/java/com/app/Foo.kt".to_string())
        );
    }

    #[test]
    fn production_for_strips_tests_suffix() {
        assert_eq!(
            production_for("app/src/test/java/com/app/FooTests.kt"),
            Some("app/src/main/java/com/app/Foo.kt".to_string())
        );
    }

    #[test]
    fn production_for_non_test_is_none() {
        assert_eq!(production_for("app/src/main/java/com/app/Foo.kt"), None);
    }

    #[test]
    fn production_for_test_without_suffix_is_none() {
        // A helper in a test source set is a test but has no subject class.
        assert_eq!(
            production_for("app/src/test/java/com/app/FooHelper.kt"),
            None
        );
    }

    #[test]
    fn test_for_production_path() {
        assert_eq!(
            test_for("app/src/main/java/com/app/Foo.kt"),
            Some("app/src/test/java/com/app/FooTest.kt".to_string())
        );
    }

    #[test]
    fn test_for_keeps_extension() {
        assert_eq!(
            test_for("app/src/main/java/com/app/Foo.java"),
            Some("app/src/test/java/com/app/FooTest.java".to_string())
        );
    }

    #[test]
    fn test_for_test_path_is_none() {
        assert_eq!(test_for("app/src/test/java/com/app/FooTest.kt"), None);
        assert_eq!(
            test_for("app/src/androidTest/java/com/app/FooTest.kt"),
            None
        );
    }

    #[test]
    fn pairs_match_from_both_directions() {
        let files = paths(&[
            "app/src/main/java/com/app/Foo.kt",
            "app/src/test/java/com/app/FooTest.kt",
            "app/src/main/java/com/app/Bar.kt",
            "app/src/test/java/com/app/BarTest.kt",
        ]);
        assert_eq!(
            pairs(&files),
            vec![
                (
                    "app/src/test/java/com/app/BarTest.kt".to_string(),
                    "app/src/main/java/com/app/Bar.kt".to_string()
                ),
                (
                    "app/src/test/java/com/app/FooTest.kt".to_string(),
                    "app/src/main/java/com/app/Foo.kt".to_string()
                ),
            ]
        );
    }

    #[test]
    fn pairs_include_android_test_and_dedupe() {
        let files = paths(&[
            "app/src/main/java/com/app/Foo.kt",
            "app/src/test/java/com/app/FooTest.kt",
            "app/src/androidTest/java/com/app/FooTest.kt",
            // Duplicate input must not duplicate the pair.
            "app/src/test/java/com/app/FooTest.kt",
        ]);
        assert_eq!(
            pairs(&files),
            vec![
                (
                    "app/src/androidTest/java/com/app/FooTest.kt".to_string(),
                    "app/src/main/java/com/app/Foo.kt".to_string()
                ),
                (
                    "app/src/test/java/com/app/FooTest.kt".to_string(),
                    "app/src/main/java/com/app/Foo.kt".to_string()
                ),
            ]
        );
    }

    #[test]
    fn pairs_require_both_files() {
        let files = paths(&[
            "app/src/main/java/com/app/Foo.kt",
            "app/src/test/java/com/app/BarTest.kt",
        ]);
        assert!(pairs(&files).is_empty());
    }

    #[test]
    fn unmatched_lists_tests_without_production() {
        let files = paths(&[
            "app/src/main/java/com/app/Foo.kt",
            "app/src/test/java/com/app/FooTest.kt",
            "app/src/test/java/com/app/OrphanTest.kt",
            "app/src/test/java/com/app/Helper.kt",
        ]);
        assert_eq!(
            unmatched(&files),
            vec![
                "app/src/test/java/com/app/Helper.kt".to_string(),
                "app/src/test/java/com/app/OrphanTest.kt".to_string(),
            ]
        );
    }

    #[test]
    fn summary_counts_files_pairs_and_unmatched() {
        let files = paths(&[
            "app/src/main/java/com/app/Foo.kt",
            "app/src/test/java/com/app/FooTest.kt",
            "app/src/test/java/com/app/OrphanTest.kt",
        ]);
        assert_eq!(summary(&files), "3 file(s), 1 pair(s), 1 unmatched test(s)");
    }

    #[test]
    fn empty_input() {
        let empty: Vec<String> = Vec::new();
        assert!(pairs(&empty).is_empty());
        assert!(unmatched(&empty).is_empty());
        assert_eq!(summary(&empty), "0 file(s), 0 pair(s), 0 unmatched test(s)");
    }

    #[test]
    fn windows_separators_are_normalized() {
        assert_eq!(
            production_for(r"app\src\test\java\com\app\FooTest.kt"),
            Some("app/src/main/java/com/app/Foo.kt".to_string())
        );
        assert_eq!(
            test_for(r"app\src\main\java\com\app\Foo.kt"),
            Some("app/src/test/java/com/app/FooTest.kt".to_string())
        );
    }
}
