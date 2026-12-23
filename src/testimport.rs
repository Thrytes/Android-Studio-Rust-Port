//! Reopening an exported JUnit run without executing the tests again.
//!
//! After a device disconnects or the build directory is cleaned, the saved
//! report is the only evidence left. Importing it must therefore not need
//! Gradle: this scanner follows the `<testsuite>`/`<testcase>` skeleton and
//! keeps whatever it has seen, so a truncated export still yields the cases
//! that completed. Attribute order and quote style do not matter.

use std::collections::{HashMap, HashSet};

/// One test method from an imported report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Case {
    pub class: String,
    pub method: String,
    /// `"passed"`, `"failed"` or `"skipped"`.
    pub outcome: String,
}

/// A report file plus every case it contained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedRun {
    pub path: String,
    pub cases: Vec<Case>,
}

/// Parse a JUnit XML export into a run.
///
/// `class` comes from the enclosing `<testsuite name>` (or a testcase
/// `classname` when the exporter provides one). A `<failure>` or `<error>`
/// marks the case failed, `<skipped>` marks it skipped, and anything else is
/// passed. `None` means the document held no testcases at all.
pub fn parse_junit(path: &str, xml: &str) -> Option<ImportedRun> {
    let mut cases: Vec<Case> = Vec::new();
    let mut suite = String::new();
    let mut current: Option<usize> = None;
    let mut pos = 0;

    while let Some(offset) = xml[pos..].find('<') {
        pos += offset;
        let rest = &xml[pos..];

        // Comments, CDATA and declarations carry no test structure.
        let skip = if rest.starts_with("<!--") {
            rest.find("-->").map(|end| end + 3)
        } else if rest.starts_with("<![CDATA[") {
            rest.find("]]>").map(|end| end + 3)
        } else if rest.starts_with("<?") {
            rest.find("?>").map(|end| end + 2)
        } else if rest.starts_with("<!") {
            rest.find('>').map(|end| end + 1)
        } else {
            None
        };
        if let Some(skip) = skip {
            pos += skip;
            continue;
        }

        // A truncated final tag ends the scan, not the cases already read.
        let Some(end) = tag_end(rest) else { break };
        let tag = &rest[..end];
        pos += end;

        let body = &tag[1..tag.len() - 1];
        if let Some(closing) = body.strip_prefix('/') {
            if element_name(closing) == "testcase" {
                current = None;
            }
            continue;
        }

        let self_closing = body.trim_end().ends_with('/');
        match element_name(body) {
            "testsuite" => {
                suite = attr_value(body, "name")
                    .map(decode_entities)
                    .unwrap_or_default();
            }
            "testcase" => {
                let method = attr_value(body, "name")
                    .map(decode_entities)
                    .unwrap_or_default();
                // Gradle usually repeats the class on the case; the suite name
                // is the fallback for exporters that only write it once.
                let class = attr_value(body, "classname")
                    .map(decode_entities)
                    .unwrap_or_else(|| suite.clone());
                cases.push(Case {
                    class,
                    method,
                    outcome: "passed".to_string(),
                });
                current = if self_closing {
                    None
                } else {
                    Some(cases.len() - 1)
                };
            }
            "failure" | "error" => {
                if let Some(index) = current {
                    cases[index].outcome = "failed".to_string();
                }
            }
            "skipped" => {
                if let Some(index) = current {
                    // A failure is more specific than a skip, whatever the
                    // tag order in the report.
                    if cases[index].outcome != "failed" {
                        cases[index].outcome = "skipped".to_string();
                    }
                }
            }
            _ => {}
        }
    }

    if cases.is_empty() {
        None
    } else {
        Some(ImportedRun {
            path: path.to_string(),
            cases,
        })
    }
}

/// Failed cases in report order.
pub fn failures(run: &ImportedRun) -> Vec<&Case> {
    run.cases
        .iter()
        .filter(|case| case.outcome == "failed")
        .collect()
}

/// One-line totals: `12 case(s): 10 passed, 1 failed, 1 skipped`.
pub fn summary(run: &ImportedRun) -> String {
    let mut passed = 0;
    let mut failed = 0;
    let mut skipped = 0;
    for case in &run.cases {
        match case.outcome.as_str() {
            "passed" => passed += 1,
            "failed" => failed += 1,
            "skipped" => skipped += 1,
            _ => {}
        }
    }
    format!(
        "{} case(s): {passed} passed, {failed} failed, {skipped} skipped",
        run.cases.len()
    )
}

/// Combine runs into one view, deduplicated by `(class, method)`.
///
/// A failure is the strongest evidence about a test, so it wins no matter
/// which run it came from. Without a failure a skip beats a pass, because a
/// skipped test did not actually execute.
pub fn merge(runs: &[ImportedRun]) -> ImportedRun {
    let mut cases: Vec<Case> = Vec::new();
    let mut seen: HashMap<(String, String), usize> = HashMap::new();

    for run in runs {
        for case in &run.cases {
            let key = (case.class.clone(), case.method.clone());
            match seen.get(&key) {
                Some(&index) => {
                    if strength(&case.outcome) > strength(&cases[index].outcome) {
                        cases[index].outcome = case.outcome.clone();
                    }
                }
                None => {
                    seen.insert(key, cases.len());
                    cases.push(case.clone());
                }
            }
        }
    }

    ImportedRun {
        path: "merged".to_string(),
        cases,
    }
}

/// Outcome precedence when the same test appears in several runs.
fn strength(outcome: &str) -> u8 {
    match outcome {
        "failed" => 2,
        "skipped" => 1,
        _ => 0,
    }
}

/// How many cases still have their `class.method` identity in `current`.
pub fn still_present(run: &ImportedRun, current: &[String]) -> usize {
    let current: HashSet<&str> = current.iter().map(String::as_str).collect();
    run.cases
        .iter()
        .filter(|case| current.contains(identity(case).as_str()))
        .count()
}

/// Stable identity of a case: `class.method`.
pub fn identity(case: &Case) -> String {
    format!("{}.{}", case.class, case.method)
}

/// Identities of failed cases, in report order and unique.
pub fn failed_identities(run: &ImportedRun) -> Vec<String> {
    let mut identities: Vec<String> = Vec::new();
    for case in run.cases.iter().filter(|case| case.outcome == "failed") {
        let identity = identity(case);
        if !identities.contains(&identity) {
            identities.push(identity);
        }
    }
    identities
}

/// One row per `class.method`, keeping the strongest outcome.
///
/// An export can repeat a case after a retry; counting both would double the
/// summary, and keeping a later pass would hide the earlier failure.
pub fn dedupe(run: &ImportedRun) -> ImportedRun {
    let mut cases: Vec<Case> = Vec::new();
    for case in &run.cases {
        match cases
            .iter_mut()
            .find(|known| known.class == case.class && known.method == case.method)
        {
            Some(known) => {
                if strength(&case.outcome) > strength(&known.outcome) {
                    known.outcome = case.outcome.clone();
                }
            }
            None => cases.push(case.clone()),
        }
    }
    ImportedRun {
        path: run.path.clone(),
        cases,
    }
}

/// Parse each `(path, xml)` pair, skipping reports without test cases.
pub fn import_reports(reports: &[(String, String)]) -> Vec<ImportedRun> {
    reports
        .iter()
        .filter_map(|(path, xml)| parse_junit(path, xml))
        .collect()
}

/// Failed identities across runs, merged by identity, in first-seen order.
pub fn merged_failures(runs: &[ImportedRun]) -> Vec<String> {
    failed_identities(&merge(runs))
}

/// Element name at the start of a tag body, before attributes or `/`.
fn element_name(body: &str) -> &str {
    let body = body.trim_start();
    let end = body
        .find(|character: char| character.is_whitespace() || character == '/')
        .unwrap_or(body.len());
    &body[..end]
}

/// Value of `wanted`, ignoring attribute order and quote style.
fn attr_value<'a>(tag: &'a str, wanted: &str) -> Option<&'a str> {
    let mut rest = tag.trim_start();
    // Skip the element name; it is not an attribute.
    let name_end = rest
        .find(|character: char| character.is_whitespace() || character == '/')
        .unwrap_or(rest.len());
    rest = &rest[name_end..];

    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with('/') {
            return None;
        }

        let eq = rest.find('=')?;
        let name = rest[..eq].trim();
        rest = rest[eq + 1..].trim_start();

        let value;
        match rest.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let after = &rest[quote.len_utf8()..];
                let end = after.find(quote)?;
                value = &after[..end];
                rest = &after[end + quote.len_utf8()..];
            }
            Some(_) => {
                let end = rest
                    .find(|character: char| character.is_whitespace())
                    .unwrap_or(rest.len());
                value = &rest[..end];
                rest = &rest[end..];
            }
            None => return None,
        }

        if name == wanted {
            return Some(value);
        }
    }
}

/// Decode the five XML entities plus numeric character references.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;

    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        match after
            .find(';')
            .and_then(|semi| entity_char(&after[..semi]).map(|character| (character, semi)))
        {
            Some((character, semi)) => {
                out.push(character);
                rest = &after[semi + 1..];
            }
            None => {
                // Unknown or unterminated entity: keep the ampersand.
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity_char(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            if let Some(hex) = entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
            {
                return u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
            }
            entity
                .strip_prefix('#')
                .and_then(|decimal| decimal.parse::<u32>().ok())
                .and_then(char::from_u32)
        }
    }
}

/// Find the closing `>` of a tag, ignoring `>` inside quoted attributes.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote = None;

    for (index, byte) in text.bytes().enumerate().skip(1) {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'>' => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuite name="com.app.FooTest">
  <testcase name="testPasses"/>
  <testcase name="testFails">
    <failure message="expected true">java.lang.AssertionError: expected true</failure>
  </testcase>
</testsuite>"#;

    fn case(class: &str, method: &str, outcome: &str) -> Case {
        Case {
            class: class.to_string(),
            method: method.to_string(),
            outcome: outcome.to_string(),
        }
    }

    fn run(path: &str, cases: Vec<Case>) -> ImportedRun {
        ImportedRun {
            path: path.to_string(),
            cases,
        }
    }

    #[test]
    fn parses_two_cases_with_one_failure() {
        let imported = parse_junit("build/test-results.xml", SAMPLE).expect("report");
        assert_eq!(imported.path, "build/test-results.xml");
        assert_eq!(imported.cases.len(), 2);
        assert_eq!(imported.cases[0].class, "com.app.FooTest");
        assert_eq!(imported.cases[0].method, "testPasses");
        assert_eq!(imported.cases[0].outcome, "passed");
        assert_eq!(imported.cases[1].method, "testFails");
        assert_eq!(imported.cases[1].outcome, "failed");
    }

    #[test]
    fn skipped_tag_marks_the_case_skipped() {
        let imported = parse_junit(
            "run.xml",
            r#"<testsuite name="A"><testcase name="b"><skipped/></testcase></testsuite>"#,
        )
        .expect("report");
        assert_eq!(imported.cases[0].outcome, "skipped");
    }

    #[test]
    fn error_tag_also_marks_failed() {
        let imported = parse_junit(
            "run.xml",
            r#"<testsuite name="A"><testcase name="b"><error/></testcase></testsuite>"#,
        )
        .expect("report");
        assert_eq!(imported.cases[0].outcome, "failed");
    }

    #[test]
    fn no_testcases_imports_nothing() {
        assert!(parse_junit("empty.xml", r#"<testsuite name="A"></testsuite>"#).is_none());
        assert!(parse_junit("blank.xml", "").is_none());
    }

    #[test]
    fn failures_keeps_only_failed_cases() {
        let imported = parse_junit("run.xml", SAMPLE).expect("report");
        let failed = failures(&imported);
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].method, "testFails");
    }

    #[test]
    fn summary_counts_each_outcome() {
        let imported = run(
            "run.xml",
            vec![
                case("A", "a", "passed"),
                case("A", "b", "passed"),
                case("A", "c", "failed"),
                case("A", "d", "skipped"),
            ],
        );
        assert_eq!(
            summary(&imported),
            "4 case(s): 2 passed, 1 failed, 1 skipped"
        );
    }

    #[test]
    fn merge_keeps_failed_over_passed() {
        let first = run("first.xml", vec![case("A", "a", "passed")]);
        let second = run("second.xml", vec![case("A", "a", "failed")]);
        let merged = merge(&[first, second]);
        assert_eq!(merged.path, "merged");
        assert_eq!(merged.cases.len(), 1);
        assert_eq!(merged.cases[0].outcome, "failed");
    }

    #[test]
    fn merge_dedupes_the_same_identity() {
        let first = run(
            "first.xml",
            vec![case("A", "a", "passed"), case("A", "b", "skipped")],
        );
        let second = run(
            "second.xml",
            vec![case("A", "a", "skipped"), case("A", "b", "passed")],
        );
        let merged = merge(&[first, second]);
        assert_eq!(merged.cases.len(), 2);
        // Order follows the first run; a skip beats a pass without a failure.
        assert_eq!(merged.cases[0].outcome, "skipped");
        assert_eq!(merged.cases[1].outcome, "skipped");
    }

    #[test]
    fn still_present_counts_matching_identities() {
        let imported = run(
            "run.xml",
            vec![
                case("com.app.FooTest", "testA", "passed"),
                case("com.app.FooTest", "testB", "failed"),
                case("com.app.BarTest", "testC", "skipped"),
            ],
        );
        let current = vec![
            "com.app.FooTest.testA".to_string(),
            "com.app.BarTest.testC".to_string(),
        ];
        assert_eq!(still_present(&imported, &current), 2);
    }

    #[test]
    fn still_present_with_empty_current_is_zero() {
        let imported = run("run.xml", vec![case("A", "a", "passed")]);
        assert_eq!(still_present(&imported, &[]), 0);
    }

    #[test]
    fn dedupe_keeps_the_worst_outcome_per_identity() {
        let duplicated = run(
            "run.xml",
            vec![
                case("A", "a", "passed"),
                case("A", "a", "failed"),
                case("A", "a", "skipped"),
                case("A", "b", "skipped"),
                case("A", "b", "passed"),
            ],
        );
        let unique = dedupe(&duplicated);
        assert_eq!(unique.path, "run.xml");
        assert_eq!(unique.cases.len(), 2);
        // A retry cannot hide the first failure, and a skip beats a pass.
        assert_eq!(unique.cases[0].outcome, "failed");
        assert_eq!(unique.cases[1].outcome, "skipped");
    }

    #[test]
    fn failed_identities_are_unique_and_ordered() {
        let imported = run(
            "run.xml",
            vec![
                case("A", "b", "failed"),
                case("A", "a", "passed"),
                case("A", "b", "failed"),
            ],
        );
        assert_eq!(failed_identities(&imported), ["A.b"]);
    }

    #[test]
    fn import_reports_skips_empty_documents() {
        let runs = import_reports(&[
            ("a.xml".to_string(), SAMPLE.to_string()),
            (
                "empty.xml".to_string(),
                "<testsuite name=\"A\"/>".to_string(),
            ),
            (
                "b.xml".to_string(),
                "<testsuite name=\"B\"><testcase name=\"x\"/></testsuite>".to_string(),
            ),
        ]);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].path, "a.xml");
        assert_eq!(runs[1].cases.len(), 1);
    }

    #[test]
    fn merged_failures_span_runs_once() {
        let first = run("first.xml", vec![case("A", "a", "passed")]);
        let second = run(
            "second.xml",
            vec![case("A", "a", "failed"), case("B", "b", "failed")],
        );
        assert_eq!(merged_failures(&[first, second]), ["A.a", "B.b"]);
        assert!(merged_failures(&[]).is_empty());
    }
}
