//! Test impact analysis: from per-test coverage, pick the tests a change touches.
//!
//! CI exports coverage as one line per test:
//! `test=com.app.A covered=src/Main.kt,src/Util.kt`.
//! [`parse`] turns that text into [`Coverage`] rows; [`affected`] and
//! [`impact`] answer "which tests should re-run"; [`uniquely_covered`] finds
//! the files only one test exercises, where a change has an exact owner.
//! Everything is plain `std` so the module also compiles on its own.

use std::collections::{BTreeMap, BTreeSet};

/// Files one test covered in a run.
///
/// `files` is kept sorted and deduplicated so callers can compare rows
/// directly instead of normalising them again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coverage {
    /// Fully qualified test name, for example `com.app.MainTest`.
    pub test: String,
    /// Source files the test touched, sorted and without duplicates.
    pub files: Vec<String>,
}

/// Parse a coverage export into rows sorted by test name.
///
/// Blank lines and `#` comments are ignored, as are lines without a non-empty
/// `test=` field: a half-written line must not produce a test nobody can run.
/// The `covered=` list is optional (a test that touched no file is kept), and
/// repeated entries are collapsed because a shard may report a file twice.
pub fn parse(text: &str) -> Vec<Coverage> {
    let mut rows = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        // Scan tokens instead of fixed positions so a reordered export still
        // parses; unknown tokens are ignored for forward compatibility.
        let mut test = None;
        let mut files = Vec::new();
        for field in line.split_whitespace() {
            if let Some(name) = field.strip_prefix("test=") {
                test = Some(name.to_owned());
            } else if let Some(list) = field.strip_prefix("covered=") {
                files.extend(
                    list.split(',')
                        .map(str::trim)
                        .filter(|file| !file.is_empty())
                        .map(str::to_owned),
                );
            }
        }

        let Some(test) = test.filter(|name| !name.is_empty()) else {
            continue;
        };
        files.sort();
        files.dedup();
        rows.push(Coverage { test, files });
    }
    rows.sort_by(|a, b| a.test.cmp(&b.test));
    rows
}

/// Tests covering at least one of the `changed` files, sorted and deduped.
///
/// This is the re-run set for a commit: a test is affected when any file it
/// touched appears in the change list.
pub fn affected(coverage: &[Coverage], changed: &[String]) -> Vec<String> {
    covering(coverage, |file| changed.iter().any(|entry| entry == file))
}

/// Files covered by exactly one test, sorted.
///
/// A change to one of these files has a single owner test, which makes them
/// the cheapest place to reason about impact.
pub fn uniquely_covered(coverage: &[Coverage]) -> Vec<String> {
    // Group tests per file; a file listed twice by the same test is still one
    // test, so the set has to be over test names, not over rows.
    let mut owners: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for row in coverage {
        for file in &row.files {
            owners.entry(file).or_default().insert(&row.test);
        }
    }
    owners
        .into_iter()
        .filter(|(_, tests)| tests.len() == 1)
        .map(|(file, _)| file.to_owned())
        .collect()
}

/// Tests that covered `changed`, sorted and deduped.
pub fn impact(coverage: &[Coverage], changed: &str) -> Vec<String> {
    covering(coverage, |file| file == changed)
}

/// One-line report: `3 test(s), 5 file(s), 2 affected by 1 change(s)`.
///
/// Counts are distinct: one test listed twice, or a file shared by two tests,
/// must not inflate the totals. The change count is distinct for the same
/// reason, so repeating a path in the change list does not read as two edits.
pub fn summary(coverage: &[Coverage], changed: &[String]) -> String {
    let tests: BTreeSet<&str> = coverage.iter().map(|row| row.test.as_str()).collect();
    let files: BTreeSet<&str> = coverage
        .iter()
        .flat_map(|row| row.files.iter().map(String::as_str))
        .collect();
    let changes: BTreeSet<&str> = changed.iter().map(String::as_str).collect();
    let affected = affected(coverage, changed).len();
    format!(
        "{} test(s), {} file(s), {} affected by {} change(s)",
        tests.len(),
        files.len(),
        affected,
        changes.len()
    )
}

/// Tests with at least one file for which `hit` is true, sorted and deduped.
///
/// Shared by [`affected`] and [`impact`] so both report the same order and
/// collapse a test that covers several matching files to one entry.
fn covering(coverage: &[Coverage], hit: impl Fn(&str) -> bool) -> Vec<String> {
    let mut tests = BTreeSet::new();
    for row in coverage {
        if row.files.iter().any(|file| hit(file)) {
            tests.insert(row.test.clone());
        }
    }
    tests.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
test=com.app.MainTest covered=src/Main.kt,src/Util.kt
test=com.app.UtilTest covered=src/Util.kt
test=com.app.OtherTest covered=src/Other.kt
";

    fn sample() -> Vec<Coverage> {
        parse(SAMPLE)
    }

    /// Change lists are `&[String]`; this keeps tests readable.
    fn changed(files: &[&str]) -> Vec<String> {
        files.iter().map(|file| (*file).to_owned()).collect()
    }

    #[test]
    fn parse_sorts_tests_and_files() {
        let text = "\
# shard 1
test=com.app.B covered=src/Z.kt,src/A.kt,src/A.kt
test=com.app.A covered=src/M.kt
not a coverage line
";
        let rows = parse(text);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].test, "com.app.A");
        assert_eq!(rows[0].files, vec!["src/M.kt"]);
        // Sorted and deduplicated even though the input was neither.
        assert_eq!(rows[1].test, "com.app.B");
        assert_eq!(rows[1].files, vec!["src/A.kt", "src/Z.kt"]);
    }

    #[test]
    fn affected_lists_tests_for_changed_files() {
        let coverage = sample();
        assert_eq!(
            affected(&coverage, &changed(&["src/Util.kt"])),
            vec!["com.app.MainTest", "com.app.UtilTest"]
        );
        // Two changed files with overlapping coverage still list each test once.
        assert_eq!(
            affected(
                &coverage,
                &changed(&["src/Main.kt", "src/Other.kt", "src/Main.kt"])
            ),
            vec!["com.app.MainTest", "com.app.OtherTest"]
        );
    }

    #[test]
    fn affected_is_empty_when_nothing_changed_is_covered() {
        let coverage = sample();
        assert!(affected(&coverage, &changed(&["src/Missing.kt"])).is_empty());
        assert!(affected(&coverage, &[]).is_empty());
    }

    #[test]
    fn uniquely_covered_keeps_single_owner_files() {
        // src/Util.kt has two owners; the other two files have one each.
        assert_eq!(
            uniquely_covered(&sample()),
            vec!["src/Main.kt", "src/Other.kt"]
        );
    }

    #[test]
    fn impact_lists_tests_for_one_file() {
        let coverage = sample();
        assert_eq!(impact(&coverage, "src/Main.kt"), vec!["com.app.MainTest"]);
        assert_eq!(
            impact(&coverage, "src/Util.kt"),
            vec!["com.app.MainTest", "com.app.UtilTest"]
        );
        assert!(impact(&coverage, "src/Missing.kt").is_empty());
    }

    #[test]
    fn summary_counts_distinct_values() {
        let coverage = sample();
        assert_eq!(
            summary(&coverage, &changed(&["src/Util.kt", "src/Main.kt"])),
            "3 test(s), 3 file(s), 2 affected by 2 change(s)"
        );
        // A repeated path is one change, not two.
        assert_eq!(
            summary(&coverage, &changed(&["src/Util.kt", "src/Util.kt"])),
            "3 test(s), 3 file(s), 2 affected by 1 change(s)"
        );
    }

    #[test]
    fn empty_input_is_empty_everywhere() {
        let empty: Vec<Coverage> = Vec::new();
        assert!(parse("").is_empty());
        assert!(affected(&empty, &changed(&["src/A.kt"])).is_empty());
        assert!(uniquely_covered(&empty).is_empty());
        assert!(impact(&empty, "src/A.kt").is_empty());
        assert_eq!(
            summary(&empty, &[]),
            "0 test(s), 0 file(s), 0 affected by 0 change(s)"
        );
    }
}
