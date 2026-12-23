//! JUnit platform engine selection for mixed Jupiter/Vintage test suites.
//!
//! Gradle prints discovered tests one per line, either bracketed
//! (`[jupiter] com.app.NewTest`) or plain (`jupiter com.app.NewTest`), and the
//! same test can appear under several tasks. This module turns that text into a
//! sorted, deduplicated list and answers what a run configuration needs: which
//! engines are present, which tests belong to the selected engine, and which
//! `includeEngines` snippet to put in the build file.

/// One test as reported by the JUnit platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovered {
    /// Engine that owns the test: `jupiter` or `vintage`.
    pub engine: String,
    /// Fully qualified test name, e.g. `com.app.NewTest`.
    pub test: String,
}

/// Canonical engine names, in the order the JUnit platform usually reports.
const ENGINES: [&str; 2] = ["jupiter", "vintage"];

/// Match an engine token, ignoring case, and return its canonical spelling.
///
/// Tool output casing is not stable (`Jupiter` shows up in some Gradle logs),
/// but everything downstream keys on the lowercase name.
fn known_engine(token: &str) -> Option<&'static str> {
    ENGINES
        .iter()
        .copied()
        .find(|engine| engine.eq_ignore_ascii_case(token))
}

/// Parse discovered-test lines, sorted by engine then test, duplicates removed.
///
/// Accepts `[engine] test` and `engine test`; blank lines, `#` comments,
/// unknown engines and lines without a test name are skipped.
pub fn parse(text: &str) -> Vec<Discovered> {
    let mut found = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // Bracketed lines close the engine with `]`; plain lines separate on
        // the first whitespace. Everything after the separator is the test.
        let (engine, test) = match line.strip_prefix('[') {
            Some(rest) => match rest.split_once(']') {
                Some(pair) => pair,
                None => continue,
            },
            None => match line.split_once(char::is_whitespace) {
                Some(pair) => pair,
                None => continue,
            },
        };
        let test = test.trim();
        if test.is_empty() {
            continue;
        }
        if let Some(engine) = known_engine(engine.trim()) {
            found.push(Discovered {
                engine: engine.to_string(),
                test: test.to_string(),
            });
        }
    }
    // Sorting by engine then test puts equal entries next to each other, so a
    // single `dedup` removes repeats from overlapping Gradle tasks.
    found.sort_by(|a, b| a.engine.cmp(&b.engine).then_with(|| a.test.cmp(&b.test)));
    found.dedup();
    found
}

/// Tests owned by `engine`, in their original sorted order.
pub fn select<'a>(discovered: &'a [Discovered], engine: &str) -> Vec<&'a Discovered> {
    discovered
        .iter()
        .filter(|entry| entry.engine.eq_ignore_ascii_case(engine))
        .collect()
}

/// Engine names present in the list, unique and sorted.
pub fn engines(discovered: &[Discovered]) -> Vec<String> {
    let mut names: Vec<String> = discovered
        .iter()
        .map(|entry| entry.engine.clone())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Gradle snippet that restricts a test task to one engine.
pub fn gradle_snippet(engine: &str) -> String {
    format!("tasks.test {{ useJUnitPlatform {{ includeEngines(\"{engine}\") }} }}")
}

/// Whether the list spans more than one engine.
///
/// A mixed list means a single run cannot cover everything, so the IDE has to
/// pick an engine (or run the test task twice).
pub fn mixed(discovered: &[Discovered]) -> bool {
    match discovered.first() {
        Some(first) => discovered.iter().any(|entry| entry.engine != first.engine),
        None => false,
    }
}

/// One-line count: `5 test(s): 3 jupiter, 2 vintage`.
pub fn summary(discovered: &[Discovered]) -> String {
    if discovered.is_empty() {
        return "0 test(s)".to_string();
    }
    let counts: Vec<String> = engines(discovered)
        .into_iter()
        .map(|engine| {
            let count = discovered
                .iter()
                .filter(|entry| entry.engine == engine)
                .count();
            format!("{count} {engine}")
        })
        .collect();
    format!("{} test(s): {}", discovered.len(), counts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mixed fixture: both engines, both line shapes, one duplicate.
    const MIXED: &str = "\
[jupiter] com.app.NewTest
[vintage] com.app.OldTest
jupiter com.app.OtherTest
[jupiter] com.app.NewTest
";

    fn discovered(engine: &str, test: &str) -> Discovered {
        Discovered {
            engine: engine.to_string(),
            test: test.to_string(),
        }
    }

    #[test]
    fn parse_reads_bracketed_lines() {
        let parsed = parse("[jupiter] com.app.NewTest\n[vintage] com.app.OldTest");
        assert_eq!(
            parsed,
            vec![
                discovered("jupiter", "com.app.NewTest"),
                discovered("vintage", "com.app.OldTest"),
            ]
        );
    }

    #[test]
    fn parse_reads_plain_lines() {
        let parsed = parse(
            "vintage com.app.OldTest\njupiter com.app.NewTest\n# comment\nunknown com.app.X\njunk",
        );
        assert_eq!(
            parsed,
            vec![
                discovered("jupiter", "com.app.NewTest"),
                discovered("vintage", "com.app.OldTest"),
            ]
        );
    }

    #[test]
    fn parse_sorts_and_dedupes() {
        let parsed =
            parse("vintage com.app.B\njupiter com.app.B\njupiter com.app.A\njupiter com.app.B");
        assert_eq!(
            parsed,
            vec![
                discovered("jupiter", "com.app.A"),
                discovered("jupiter", "com.app.B"),
                discovered("vintage", "com.app.B"),
            ]
        );
    }

    #[test]
    fn select_keeps_only_jupiter() {
        let all = parse(MIXED);
        let names: Vec<&str> = select(&all, "jupiter")
            .iter()
            .map(|entry| entry.test.as_str())
            .collect();
        assert_eq!(names, ["com.app.NewTest", "com.app.OtherTest"]);
    }

    #[test]
    fn select_keeps_only_vintage() {
        let all = parse(MIXED);
        let names: Vec<&str> = select(&all, "vintage")
            .iter()
            .map(|entry| entry.test.as_str())
            .collect();
        assert_eq!(names, ["com.app.OldTest"]);
    }

    #[test]
    fn engines_are_unique_and_sorted() {
        let all = parse(MIXED);
        assert_eq!(engines(&all), ["jupiter", "vintage"]);
        assert!(engines(&[]).is_empty());
    }

    #[test]
    fn gradle_snippet_includes_engine() {
        assert_eq!(
            gradle_snippet("jupiter"),
            "tasks.test { useJUnitPlatform { includeEngines(\"jupiter\") } }"
        );
        assert_eq!(
            gradle_snippet("vintage"),
            "tasks.test { useJUnitPlatform { includeEngines(\"vintage\") } }"
        );
    }

    #[test]
    fn mixed_needs_more_than_one_engine() {
        assert!(mixed(&parse(MIXED)));
        assert!(!mixed(&parse("[jupiter] com.app.NewTest")));
        assert!(!mixed(&[]));
    }

    #[test]
    fn summary_counts_each_engine() {
        let text = "\
[jupiter] com.app.A
[jupiter] com.app.B
[jupiter] com.app.C
[vintage] com.app.D
[vintage] com.app.E
";
        assert_eq!(summary(&parse(text)), "5 test(s): 3 jupiter, 2 vintage");
    }

    #[test]
    fn empty_input_is_harmless() {
        let all = parse("");
        assert!(all.is_empty());
        assert!(engines(&all).is_empty());
        assert!(select(&all, "jupiter").is_empty());
        assert!(!mixed(&all));
        assert_eq!(summary(&all), "0 test(s)");
    }
}
