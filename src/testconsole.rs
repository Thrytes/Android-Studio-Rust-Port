//! Per-test console output for the Test Results window.
//!
//! A test run prints one interleaved stream, but a developer debugging a
//! failure only wants the lines of the failing test. Runners expose identity in
//! a few shapes: a `[testA] text` prefix, a `Started: testA` header, or a
//! Gradle-style `Class > testA` path. This module extracts that identity and
//! nothing more: a line without identity stays unattributed instead of
//! inheriting the previous test, because parallel runners interleave output and
//! inheritance would silently mislabel it.

use std::collections::BTreeMap;

/// One console line, tagged with the test it belongs to when the runner said so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputLine {
    /// Owning test, or `None` when the runner supplied no identity.
    pub test: Option<String>,
    /// The line itself, with a `[test]` marker removed when it was a prefix.
    pub text: String,
}

/// Tag each line with its test, dropping pure header lines.
///
/// `[testA] text` keeps `text`; `Started: testA` is a header and vanishes; a
/// known test name as a whole word in a `A > B` path tags the whole line.
/// Every other line keeps `None`; output is never inherited from the test above.
pub fn attribute(lines: &[String], known_tests: &[String]) -> Vec<OutputLine> {
    let mut out = Vec::new();

    for raw in lines {
        let line = raw.trim_start();

        // A Started header names the test but carries no output of its own.
        if line.starts_with("Started: ") {
            continue;
        }

        if let Some((test, text)) = bracket_header(line) {
            // `[testA] ` alone is just a header; only real output is kept.
            if !text.is_empty() {
                out.push(OutputLine {
                    test: Some(test.to_string()),
                    text: text.to_string(),
                });
            }
            continue;
        }

        // Gradle prints `Class > method STATUS`; only such path lines are
        // searched so a bare known name in ordinary prose is not a match.
        let test = if line.contains(" > ") {
            match_known(line, known_tests).map(str::to_string)
        } else {
            None
        };
        out.push(OutputLine {
            test,
            text: raw.clone(),
        });
    }

    out
}

/// Output lines attributed to `test`, in console order.
pub fn attributed_to<'a>(lines: &'a [OutputLine], test: &str) -> Vec<&'a str> {
    lines
        .iter()
        .filter(|line| line.test.as_deref() == Some(test))
        .map(|line| line.text.as_str())
        .collect()
}

/// Attributed lines grouped per test, sorted by test name.
pub fn per_test(lines: &[OutputLine]) -> Vec<(String, Vec<String>)> {
    // BTreeMap gives the sorted order the tree view expects for free.
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in lines {
        if let Some(test) = &line.test {
            groups
                .entry(test.clone())
                .or_default()
                .push(line.text.clone());
        }
    }
    groups.into_iter().collect()
}

/// Number of lines the runner left without a test identity.
pub fn unattributed(lines: &[OutputLine]) -> usize {
    lines.iter().filter(|line| line.test.is_none()).count()
}

/// Split `(test, chunk)` fragments into lines, tagging every line with its test.
///
/// `str::lines` also drops the `\r` of Windows line endings, so console output
/// captured on Windows merges cleanly.
pub fn merge_output(fragments: &[(String, String)]) -> Vec<OutputLine> {
    let mut out = Vec::new();
    for (test, chunk) in fragments {
        for text in chunk.lines() {
            out.push(OutputLine {
                test: Some(test.clone()),
                text: text.to_string(),
            });
        }
    }
    out
}

/// One-line overview, e.g. `2 test(s): 5 line(s), 3 unattributed`.
pub fn summary(lines: &[OutputLine]) -> String {
    format!(
        "{} test(s): {} line(s), {} unattributed",
        per_test(lines).len(),
        lines.len(),
        unattributed(lines)
    )
}

/// Split `[name] rest` into name and rest; `None` without a complete marker.
fn bracket_header(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix('[')?;
    let end = rest.find(']')?;
    let name = &rest[..end];
    if name.is_empty() {
        return None;
    }
    // The space is required: `[x]y` is prose, not a test marker.
    let text = rest[end + 1..].strip_prefix(' ')?;
    Some((name, text))
}

/// Longest known test name that occurs as a whole word in `line`.
///
/// Longest wins so a short name cannot shadow a longer test that contains it.
fn match_known<'a>(line: &str, known: &'a [String]) -> Option<&'a str> {
    let mut best: Option<&str> = None;
    for test in known {
        if test.is_empty() || !contains_word(line, test) {
            continue;
        }
        if best.map_or(true, |current| test.len() > current.len()) {
            best = Some(test);
        }
    }
    best
}

/// Whether `needle` occurs in `haystack` with non-identifier neighbours.
fn contains_word(haystack: &str, needle: &str) -> bool {
    let mut from = 0;
    while let Some(offset) = haystack[from..].find(needle) {
        let start = from + offset;
        let end = start + needle.len();
        let before = haystack[..start].chars().next_back();
        let after = haystack[end..].chars().next();
        if !is_word_char(before) && !is_word_char(after) {
            return true;
        }
        // Step one char past this candidate; a later overlapping one may fit.
        from = start + haystack[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn is_word_char(ch: Option<char>) -> bool {
    matches!(ch, Some(c) if c.is_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(raw: &[&str]) -> Vec<String> {
        raw.iter().map(|line| line.to_string()).collect()
    }

    #[test]
    fn attributes_bracket_header_and_strips_marker() {
        let input = lines(&["[testA] assertion failed", "no identity here"]);
        let out = attribute(&input, &[]);

        assert_eq!(out[0].test.as_deref(), Some("testA"));
        assert_eq!(out[0].text, "assertion failed");
        assert_eq!(out[1].test, None);
        assert_eq!(out[1].text, "no identity here");
    }

    #[test]
    fn started_header_is_dropped_without_inheritance() {
        let input = lines(&["Started: testA", "plain output"]);
        let out = attribute(&input, &[]);

        assert_eq!(out.len(), 1);
        assert_eq!(out[0].test, None);
        assert_eq!(out[0].text, "plain output");
    }

    #[test]
    fn attributes_known_test_word_in_path() {
        let input = lines(&[
            "com.example.FooTest > runsFast FAILED",
            "com.example.FooTest > other PASSED",
        ]);
        let known = lines(&["runsFast", "other"]);
        let out = attribute(&input, &known);

        assert_eq!(out[0].test.as_deref(), Some("runsFast"));
        assert_eq!(out[0].text, "com.example.FooTest > runsFast FAILED");
        assert_eq!(out[1].test.as_deref(), Some("other"));
    }

    #[test]
    fn known_test_must_be_a_whole_word() {
        let input = lines(&["com.example.FooTest > runsFastest PASSED"]);
        let out = attribute(&input, &lines(&["runsFast"]));

        assert_eq!(out[0].test, None);
    }

    #[test]
    fn empty_bracket_header_is_dropped() {
        assert!(attribute(&lines(&["[testA] "]), &[]).is_empty());
    }

    #[test]
    fn unattributed_output_does_not_inherit_previous_test() {
        let input = lines(&["[testA] first", "orphan line", "[testB] second"]);
        let out = attribute(&input, &[]);

        assert_eq!(out[0].test.as_deref(), Some("testA"));
        assert_eq!(out[1].test, None);
        assert_eq!(out[2].test.as_deref(), Some("testB"));
    }

    #[test]
    fn attributed_to_returns_only_that_test_in_order() {
        let out = attribute(&lines(&["[a] one", "[b] two", "[a] three"]), &[]);

        assert_eq!(attributed_to(&out, "a"), vec!["one", "three"]);
        assert!(attributed_to(&out, "missing").is_empty());
    }

    #[test]
    fn per_test_groups_and_sorts_by_test() {
        let out = attribute(&lines(&["[b] two", "orphan", "[a] one", "[b] again"]), &[]);

        assert_eq!(
            per_test(&out),
            vec![
                ("a".to_string(), lines(&["one"])),
                ("b".to_string(), lines(&["two", "again"])),
            ]
        );
    }

    #[test]
    fn unattributed_counts_only_untagged_lines() {
        let out = attribute(&lines(&["[a] one", "orphan", "another"]), &[]);

        assert_eq!(unattributed(&out), 2);
    }

    #[test]
    fn merge_output_tags_every_line_of_each_fragment() {
        let fragments = vec![
            ("a".to_string(), "one\ntwo".to_string()),
            ("b".to_string(), "three\n".to_string()),
        ];
        let out = merge_output(&fragments);

        assert_eq!(out.len(), 3);
        assert_eq!(
            out[0],
            OutputLine {
                test: Some("a".to_string()),
                text: "one".to_string(),
            }
        );
        assert_eq!(out[1].text, "two");
        assert_eq!(out[2].test.as_deref(), Some("b"));
        assert_eq!(out[2].text, "three");
    }

    #[test]
    fn summary_counts_tests_lines_and_unattributed() {
        let out = attribute(&lines(&["[b] one", "orphan", "[a] two", "orphan"]), &[]);

        assert_eq!(summary(&out), "2 test(s): 4 line(s), 2 unattributed");
    }
}
