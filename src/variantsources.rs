//! Android source-set classification and variant-aware file selection.
//!
//! A Gradle module keeps Kotlin under `src/<sourceSet>/...`: `main` holds the
//! shared code, a build type (`debug`, `release`) or a flavor (`free`) overlays
//! it, and a combined set (`freeDebug`) overlays both. Resolving a call means
//! walking the sets for the active variant in precedence order and taking the
//! first definition, not the file that happens to sort first on disk.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/variantsources.rs`).

use std::collections::{BTreeSet, HashMap};

/// One Android source set a Kotlin file can belong to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceSet {
    Main,
    Debug,
    Release,
    /// A product flavor, e.g. `free`.
    Flavor(String),
    /// A non-standard build type, e.g. `staging`.
    BuildType(String),
    Test,
    AndroidTest,
    /// A set that is not one dimension, e.g. the combined `freeDebug`.
    Other(String),
}

/// Classify a file path into its source set.
///
/// `root` is the module directory (`app`); `path` may be project-relative or
/// absolute and may use `/` or `\`. The `src` segment closest to the module is
/// preferred, but any `.../src/<set>/...` segment is accepted because callers
/// also pass paths already relative to the module. Returns `None` when the path
/// is not inside a source set.
pub fn classify(root: &str, path: &str) -> Option<SourceSet> {
    let root = segments(root).last().copied();
    source_location(path, root).map(|(set, _)| set)
}

/// Overlay rank for a source set: higher wins when two sets define one path.
///
/// A combined flavor+build-type set is the most specific (4), then a build type
/// (3), a flavor (2), `main` (1), and tests (0). Tests sit last because they are
/// only active while running tests, where they override everything else.
pub fn precedence(set: &SourceSet) -> u8 {
    match set {
        SourceSet::Other(_) => 4,
        SourceSet::Debug | SourceSet::Release | SourceSet::BuildType(_) => 3,
        SourceSet::Flavor(_) => 2,
        SourceSet::Main => 1,
        SourceSet::Test | SourceSet::AndroidTest => 0,
    }
}

/// Files visible in `variant`, one copy per relative path.
///
/// Keeps `main` plus the variant's build type and flavors, drops test sets, and
/// resolves duplicates (same path after the `src/<set>` prefix) by precedence.
/// The result is ordered by precedence descending, then path, so a resolver can
/// take the first match.
pub fn active_files<'a>(files: &'a [(String, String)], variant: &str) -> Vec<&'a (String, String)> {
    let words = variant_words(variant);
    // The key is the path inside the source set: `main/Foo.kt` and
    // `debug/Foo.kt` are two versions of one file, not two files.
    let mut best: HashMap<String, (&'a (String, String), u8)> = HashMap::new();
    for file in files {
        let Some((set, relative)) = source_location(&file.0, None) else {
            continue;
        };
        if matches!(set, SourceSet::Test | SourceSet::AndroidTest) {
            continue;
        }
        if !matches_variant(&set, variant, &words) {
            continue;
        }
        let rank = precedence(&set);
        match best.get(&relative) {
            // A lower or equal copy never replaces the one already kept.
            Some((_, kept)) if *kept >= rank => {}
            _ => {
                best.insert(relative, (file, rank));
            }
        }
    }
    let mut active: Vec<(&'a (String, String), u8)> = best.into_values().collect();
    active.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| (a.0).0.cmp(&(b.0).0)));
    active.into_iter().map(|(file, _)| file).collect()
}

/// Original paths that lost to a higher-precedence copy in `variant`.
///
/// Only files that belong to the variant are considered: a `release` file is
/// not shadowed while resolving `debug`, it is simply inactive. A unique file
/// is inactive too, so it is not reported; the path must exist in another set
/// with a strictly higher rank.
pub fn shadowed(files: &[(String, String)], variant: &str) -> Vec<String> {
    let words = variant_words(variant);
    let mut ranks: HashMap<String, u8> = HashMap::new();
    let mut parsed: Vec<Option<(String, u8)>> = Vec::with_capacity(files.len());
    for (path, _) in files {
        let entry = match source_location(path, None) {
            Some((set, relative))
                if !matches!(set, SourceSet::Test | SourceSet::AndroidTest)
                    && matches_variant(&set, variant, &words) =>
            {
                let rank = precedence(&set);
                ranks
                    .entry(relative.clone())
                    .and_modify(|best| *best = (*best).max(rank))
                    .or_insert(rank);
                Some((relative, rank))
            }
            _ => None,
        };
        parsed.push(entry);
    }
    files
        .iter()
        .zip(parsed)
        .filter_map(|(file, entry)| {
            let (relative, rank) = entry?;
            // Strictly higher: equal-precedence sets do not shadow each other,
            // the first one just wins the tie in `active_files`.
            ranks
                .get(&relative)
                .is_some_and(|best| *best > rank)
                .then(|| file.0.clone())
        })
        .collect()
}

/// First whole-word occurrence of `symbol` in the active files.
///
/// Returns the original path and the 1-based line number. Files are visited in
/// `active_files` order, so a variant-specific definition wins over `main`.
pub fn resolve_symbol<'a>(
    files: &'a [(String, String)],
    variant: &str,
    symbol: &str,
) -> Option<(&'a str, usize)> {
    if symbol.is_empty() {
        return None;
    }
    for file in active_files(files, variant) {
        for (index, line) in file.1.lines().enumerate() {
            if contains_word(line, symbol) {
                return Some((file.0.as_str(), index + 1));
            }
        }
    }
    None
}

/// Kotlin analysis inputs for one build variant.
///
/// The Kotlin server resolves calls against the source roots and dependency
/// jars of the active variant, so both lists must be swapped together when the
/// variant changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalysisClasspath {
    pub variant: String,
    pub source_roots: Vec<String>,
    pub dependency_jars: Vec<String>,
}

/// Build the analysis classpath for `variant`.
///
/// Both lists are sorted and deduplicated so equality and refresh checks are
/// stable regardless of the order Gradle reports them in.
pub fn from_variant(
    variant: &str,
    source_roots: &[String],
    dependency_jars: &[String],
) -> AnalysisClasspath {
    AnalysisClasspath {
        variant: variant.to_string(),
        source_roots: sorted_unique(source_roots),
        dependency_jars: sorted_unique(dependency_jars),
    }
}

/// Human-readable delta between two analysis classpaths, sorted.
///
/// Source roots and jars are compared as sets: `+` marks an entry only in
/// `new`, `-` an entry only in `old`, and `~` a variant switch. An unchanged
/// classpath produces no entries.
pub fn refresh(old: &AnalysisClasspath, new: &AnalysisClasspath) -> Vec<String> {
    let mut changes = BTreeSet::new();
    for item in set_difference(&new.source_roots, &old.source_roots)
        .into_iter()
        .chain(set_difference(&new.dependency_jars, &old.dependency_jars))
    {
        changes.insert(format!("+ {item}"));
    }
    for item in set_difference(&old.source_roots, &new.source_roots)
        .into_iter()
        .chain(set_difference(&old.dependency_jars, &new.dependency_jars))
    {
        changes.insert(format!("- {item}"));
    }
    if old.variant != new.variant {
        changes.insert(format!("~ variant {} -> {}", old.variant, new.variant));
    }
    changes.into_iter().collect()
}

/// Does switching from `old` to `new` require restarting the Kotlin server?
///
/// A different variant swaps the compiler classpath, which the server cannot
/// hot-apply; a pure classpath edit within one variant can be refreshed.
pub fn needs_restart(old: &AnalysisClasspath, new: &AnalysisClasspath) -> bool {
    old.variant != new.variant
}

/// One-line description, e.g. `debug: 4 source root(s), 12 jar(s)`.
pub fn summary(classpath: &AnalysisClasspath) -> String {
    format!(
        "{}: {} source root(s), {} jar(s)",
        classpath.variant,
        classpath.source_roots.len(),
        classpath.dependency_jars.len()
    )
}

/// Copy, sort and deduplicate a classpath list.
fn sorted_unique(values: &[String]) -> Vec<String> {
    let mut sorted = values.to_vec();
    sorted.sort();
    sorted.dedup();
    sorted
}

/// Entries of `left` that are not in `right`, sorted and deduplicated.
fn set_difference(left: &[String], right: &[String]) -> Vec<String> {
    let right: BTreeSet<&str> = right.iter().map(String::as_str).collect();
    let mut difference: Vec<String> = left
        .iter()
        .filter(|item| !right.contains(item.as_str()))
        .cloned()
        .collect();
    difference.sort();
    difference.dedup();
    difference
}

/// Split a path on both separators, dropping empty and `.` segments.
fn segments(path: &str) -> Vec<&str> {
    path.split(['/', '\\'])
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect()
}

/// Locate `src/<set>` and return the set plus the path after it.
///
/// `root` (the module directory name) disambiguates when the path contains
/// more than one `src`; without a match the first usable `src` wins.
fn source_location(path: &str, root: Option<&str>) -> Option<(SourceSet, String)> {
    let parts = segments(path);
    let mut fallback = None;
    for index in 0..parts.len().saturating_sub(1) {
        if !parts[index].eq_ignore_ascii_case("src") {
            continue;
        }
        let name = parts[index + 1];
        // A file directly under `src` is not in a source set.
        if name.contains('.') {
            continue;
        }
        let set = classify_set(name);
        let relative = parts[index + 2..].join("/");
        let under_root =
            root.is_some_and(|root| index > 0 && parts[index - 1].eq_ignore_ascii_case(root));
        if under_root {
            return Some((set, relative));
        }
        if fallback.is_none() {
            fallback = Some((set, relative));
        }
    }
    fallback
}

/// Map a source-set directory name to its kind.
fn classify_set(name: &str) -> SourceSet {
    // Android names are case-sensitive, but Windows paths can arrive with any
    // casing; compare case-insensitively and keep the original in the payload.
    if name.eq_ignore_ascii_case("main") {
        return SourceSet::Main;
    }
    if name.eq_ignore_ascii_case("debug") {
        return SourceSet::Debug;
    }
    if name.eq_ignore_ascii_case("release") {
        return SourceSet::Release;
    }
    if name.eq_ignore_ascii_case("test") {
        return SourceSet::Test;
    }
    if name.eq_ignore_ascii_case("androidTest") {
        return SourceSet::AndroidTest;
    }
    // `freeDebug` is a flavor prefix plus a capitalized build type. A flavor
    // literally named `debug` stays a flavor because the suffix must leave a
    // non-empty prefix.
    if ends_with_build_type(name) {
        SourceSet::Other(name.to_string())
    } else {
        SourceSet::Flavor(name.to_string())
    }
}

/// Does `name` end in a standard build type with a flavor prefix before it?
fn ends_with_build_type(name: &str) -> bool {
    ["Debug", "Release"]
        .iter()
        .any(|build_type| name.len() > build_type.len() && name.ends_with(build_type))
}

/// Split a camel-case variant into lowercase words: `freeDebug` -> `free`, `debug`.
fn variant_words(variant: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    for ch in variant.chars() {
        if ch.is_uppercase() && !current.is_empty() {
            words.push(current.to_ascii_lowercase());
            current.clear();
        }
        current.push(ch);
    }
    if !current.is_empty() {
        words.push(current.to_ascii_lowercase());
    }
    words
}

/// Is `set` part of `variant`?
///
/// Build types match the last variant word, flavors any word (a variant can
/// combine several flavor dimensions), and a combined set must match exactly.
fn matches_variant(set: &SourceSet, variant: &str, words: &[String]) -> bool {
    let variant = variant.to_ascii_lowercase();
    match set {
        SourceSet::Main => true,
        SourceSet::Debug => variant == "debug" || words.last().is_some_and(|word| word == "debug"),
        SourceSet::Release => {
            variant == "release" || words.last().is_some_and(|word| word == "release")
        }
        SourceSet::BuildType(name) => {
            let name = name.to_ascii_lowercase();
            variant == name || words.last().is_some_and(|word| *word == name)
        }
        SourceSet::Flavor(name) => {
            let name = name.to_ascii_lowercase();
            variant == name || words.contains(&name)
        }
        SourceSet::Other(name) => variant == name.to_ascii_lowercase(),
        SourceSet::Test | SourceSet::AndroidTest => false,
    }
}

/// Does `haystack` contain `needle` with non-identifier characters around it?
fn contains_word(haystack: &str, needle: &str) -> bool {
    let mut from = 0;
    while let Some(offset) = haystack[from..].find(needle) {
        let start = from + offset;
        let end = start + needle.len();
        let before = haystack[..start].chars().next_back();
        let after = haystack[end..].chars().next();
        if before.is_none_or(|c| !is_word_char(c)) && after.is_none_or(|c| !is_word_char(c)) {
            return true;
        }
        // Advance one character, not one byte, to stay on a char boundary.
        from = start + haystack[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// Characters that continue a Kotlin identifier.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, body: &str) -> (String, String) {
        (path.to_string(), body.to_string())
    }

    #[test]
    fn classifies_main() {
        assert_eq!(
            classify("app", "app/src/main/java/com/example/Main.kt"),
            Some(SourceSet::Main)
        );
    }

    #[test]
    fn classifies_debug_and_release() {
        assert_eq!(
            classify("app", "app/src/debug/java/com/example/Main.kt"),
            Some(SourceSet::Debug)
        );
        assert_eq!(
            classify("app", "app/src/release/java/com/example/Main.kt"),
            Some(SourceSet::Release)
        );
    }

    #[test]
    fn classifies_flavor_and_combined() {
        assert_eq!(
            classify("app", "app/src/free/java/com/example/Main.kt"),
            Some(SourceSet::Flavor("free".to_string()))
        );
        assert_eq!(
            classify("app", "app/src/freeDebug/java/com/example/Main.kt"),
            Some(SourceSet::Other("freeDebug".to_string()))
        );
    }

    #[test]
    fn classifies_test_sets() {
        assert_eq!(
            classify("app", "app/src/test/java/com/example/MainTest.kt"),
            Some(SourceSet::Test)
        );
        assert_eq!(
            classify(
                "app",
                "app/src/androidTest/java/com/example/MainInstrumentedTest.kt"
            ),
            Some(SourceSet::AndroidTest)
        );
    }

    #[test]
    fn classifies_windows_backslash_paths() {
        assert_eq!(
            classify("app", r"app\src\main\java\com\example\Main.kt"),
            Some(SourceSet::Main)
        );
        assert_eq!(
            classify(
                "app",
                r"D:\PROJECTS\DEMO\app\src\freeDebug\java\com\example\Main.kt"
            ),
            Some(SourceSet::Other("freeDebug".to_string()))
        );
    }

    #[test]
    fn classifies_module_relative_path() {
        assert_eq!(
            classify("app", "src/main/java/com/example/Main.kt"),
            Some(SourceSet::Main)
        );
    }

    #[test]
    fn unknown_path_is_none() {
        assert_eq!(classify("app", "app/java/com/example/Main.kt"), None);
        assert_eq!(classify("app", "README.md"), None);
        assert_eq!(classify("app", "app/src"), None);
        assert_eq!(classify("app", "app/src/Main.kt"), None);
        assert_eq!(classify("app", ""), None);
    }

    #[test]
    fn precedence_orders_specific_to_shared() {
        assert_eq!(precedence(&SourceSet::Other("freeDebug".to_string())), 4);
        assert_eq!(precedence(&SourceSet::Debug), 3);
        assert_eq!(precedence(&SourceSet::Release), 3);
        assert_eq!(precedence(&SourceSet::BuildType("staging".to_string())), 3);
        assert_eq!(precedence(&SourceSet::Flavor("free".to_string())), 2);
        assert_eq!(precedence(&SourceSet::Main), 1);
        assert_eq!(precedence(&SourceSet::Test), 0);
        assert_eq!(precedence(&SourceSet::AndroidTest), 0);
    }

    #[test]
    fn active_files_drops_lower_precedence_duplicate() {
        let files = vec![
            file("app/src/main/java/com/example/Foo.kt", "fun foo() {}\n"),
            file(
                "app/src/debug/java/com/example/Foo.kt",
                "fun foo() { debug() }\n",
            ),
            file("app/src/main/java/com/example/Bar.kt", "class Bar\n"),
        ];
        let active = active_files(&files, "debug");
        let paths: Vec<&str> = active.iter().map(|entry| entry.0.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "app/src/debug/java/com/example/Foo.kt",
                "app/src/main/java/com/example/Bar.kt",
            ]
        );
    }

    #[test]
    fn active_files_excludes_tests() {
        let files = vec![
            file("app/src/main/java/com/example/Foo.kt", "fun foo() {}\n"),
            file(
                "app/src/test/java/com/example/FooTest.kt",
                "class FooTest\n",
            ),
        ];
        let active = active_files(&files, "debug");
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].0, "app/src/main/java/com/example/Foo.kt");
    }

    #[test]
    fn shadowed_reports_the_lost_copy() {
        let files = vec![
            file("app/src/main/java/com/example/Foo.kt", "fun foo() {}\n"),
            file(
                "app/src/debug/java/com/example/Foo.kt",
                "fun foo() { debug() }\n",
            ),
            file("app/src/main/java/com/example/Bar.kt", "class Bar\n"),
        ];
        assert_eq!(
            shadowed(&files, "debug"),
            vec!["app/src/main/java/com/example/Foo.kt"]
        );
    }

    #[test]
    fn resolve_symbol_prefers_variant_specific_copy() {
        let files = vec![
            file(
                "app/src/main/java/com/example/Foo.kt",
                "// shared\nfun foo() {}\n",
            ),
            file(
                "app/src/debug/java/com/example/Foo.kt",
                "// debug\nfun foo() { debug() }\n",
            ),
        ];
        assert_eq!(
            resolve_symbol(&files, "debug", "foo"),
            Some(("app/src/debug/java/com/example/Foo.kt", 2))
        );
        assert_eq!(
            resolve_symbol(&files, "release", "foo"),
            Some(("app/src/main/java/com/example/Foo.kt", 2))
        );
    }

    #[test]
    fn resolve_symbol_requires_a_whole_word() {
        let files = vec![file(
            "app/src/main/java/com/example/Foo.kt",
            "class Foobar\nval x = my_foo\nfun foo() {}\n",
        )];
        assert_eq!(
            resolve_symbol(&files, "debug", "foo"),
            Some(("app/src/main/java/com/example/Foo.kt", 3))
        );
        assert_eq!(resolve_symbol(&files, "debug", "bar"), None);
    }

    #[test]
    fn classpath_from_variant_sorts_and_dedupes() {
        let roots = vec![
            "app/src/debug".to_string(),
            "app/src/main".to_string(),
            "app/src/debug".to_string(),
        ];
        let jars = vec![
            "z.jar".to_string(),
            "a.jar".to_string(),
            "z.jar".to_string(),
        ];
        let classpath = from_variant("debug", &roots, &jars);
        assert_eq!(classpath.variant, "debug");
        assert_eq!(
            classpath.source_roots,
            vec!["app/src/debug".to_string(), "app/src/main".to_string()]
        );
        assert_eq!(
            classpath.dependency_jars,
            vec!["a.jar".to_string(), "z.jar".to_string()]
        );
    }

    #[test]
    fn refresh_reports_additions_and_removals_sorted() {
        let old = from_variant(
            "debug",
            &["app/src/main".to_string(), "app/src/debug".to_string()],
            &["b.jar".to_string(), "a.jar".to_string()],
        );
        let new = from_variant(
            "debug",
            &["app/src/main".to_string(), "app/src/release".to_string()],
            &["a.jar".to_string(), "c.jar".to_string()],
        );
        assert_eq!(
            refresh(&old, &new),
            vec![
                "+ app/src/release".to_string(),
                "+ c.jar".to_string(),
                "- app/src/debug".to_string(),
                "- b.jar".to_string(),
            ]
        );
    }

    #[test]
    fn refresh_marks_variant_switch_and_is_empty_when_unchanged() {
        let old = from_variant("debug", &[], &[]);
        let new = from_variant("release", &[], &[]);
        assert_eq!(refresh(&old, &new), vec!["~ variant debug -> release"]);
        assert!(refresh(&old, &old).is_empty());
    }

    #[test]
    fn refresh_compares_source_roots_and_jars_as_sets() {
        let old = AnalysisClasspath {
            variant: "debug".to_string(),
            source_roots: vec!["b".to_string(), "a".to_string(), "a".to_string()],
            dependency_jars: vec!["z.jar".to_string(), "y.jar".to_string()],
        };
        let new = from_variant(
            "debug",
            &["a".to_string(), "b".to_string()],
            &["y.jar".to_string(), "z.jar".to_string()],
        );
        assert!(refresh(&old, &new).is_empty());
    }

    #[test]
    fn restart_is_required_only_when_the_variant_changes() {
        let old = from_variant("debug", &["app/src/main".to_string()], &[]);
        let same_variant = from_variant(
            "debug",
            &["app/src/main".to_string()],
            &["new.jar".to_string()],
        );
        let other_variant = from_variant("release", &["app/src/main".to_string()], &[]);
        assert!(!needs_restart(&old, &same_variant));
        assert!(needs_restart(&old, &other_variant));
    }

    #[test]
    fn summary_counts_roots_and_jars() {
        let roots: Vec<String> = (0..4).map(|index| format!("root{index}")).collect();
        let jars: Vec<String> = (0..12).map(|index| format!("jar{index}.jar")).collect();
        let classpath = from_variant("debug", &roots, &jars);
        assert_eq!(summary(&classpath), "debug: 4 source root(s), 12 jar(s)");
    }
}
