//! Parameterized test reporting for the Test Runner.
//!
//! One JUnit `<testcase>` is one result, even when several cases share a base
//! method (`testFoo[0]`, `testFoo[1]`, `testFoo(param=1)`). Keeping the full
//! display name per entry lets the runner show every case separately instead of
//! collapsing them onto the method name, which would hide which iteration
//! failed.

/// One `<testcase>` from a JUnit report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MethodResult {
    /// Base method name, without the `[...]` or `(...)` parameter suffix.
    pub method: String,
    /// Full name as written by the test framework, suffix included.
    pub display: String,
    /// `"passed"`, `"failed"` or `"skipped"`.
    pub outcome: String,
}

const PASSED: &str = "passed";
const FAILED: &str = "failed";
const SKIPPED: &str = "skipped";

/// Parse Gradle/JUnit XML into one result per `<testcase>`.
///
/// The scan is tolerant like the rest of the report pipeline: a truncated tag or
/// a case without a closing tag keeps the cases that were already complete.
/// Attributes may be quoted with `"` or `'` and appear in any order.
pub fn parse_junit(xml: &str) -> Vec<MethodResult> {
    let mut results = Vec::new();
    let mut rest = xml;
    while let Some(start) = next_testcase(rest) {
        let after = &rest[start + "<testcase".len()..];
        let Some(tag_end) = start_tag_end(after) else {
            break;
        };
        let tag = &after[..tag_end];
        let after_tag = &after[tag_end + 1..];
        let self_closing = tag.trim_end().ends_with('/');
        let Some(display) = attribute(tag, "name") else {
            rest = after_tag;
            continue;
        };
        let (body, next) = if self_closing {
            ("", after_tag)
        } else {
            match after_tag.find("</testcase>") {
                Some(end) => (&after_tag[..end], &after_tag[end + "</testcase>".len()..]),
                // A report can be read while Gradle is still writing it.
                None => (after_tag, ""),
            }
        };
        results.push(MethodResult {
            method: base_method(&display).to_string(),
            display,
            outcome: outcome(body).to_string(),
        });
        rest = next;
    }
    results
}

/// Group results by base method.
///
/// Methods keep first-seen order and cases keep input order, so the UI can list
/// a method's iterations in the order the runner executed them.
pub fn group(results: &[MethodResult]) -> Vec<(String, Vec<&MethodResult>)> {
    let mut groups: Vec<(String, Vec<&MethodResult>)> = Vec::new();
    for result in results {
        // Linear scan is fine: one group per method and reports are small.
        if let Some((_, cases)) = groups
            .iter_mut()
            .find(|(method, _)| method == &result.method)
        {
            cases.push(result);
        } else {
            groups.push((result.method.clone(), vec![result]));
        }
    }
    groups
}

/// One line per method: `testFoo: 3 case(s), 1 failed`.
///
/// Methods are sorted so the summary is stable regardless of execution order.
pub fn summary(results: &[MethodResult]) -> String {
    let mut groups = group(results);
    groups.sort_by(|left, right| left.0.cmp(&right.0));
    let mut lines: Vec<String> = Vec::new();
    for (method, cases) in groups {
        let failed = cases
            .iter()
            .filter(|case| case.outcome == FAILED)
            .count();
        lines.push(format!("{method}: {} case(s), {failed} failed", cases.len()));
    }
    lines.join("\n")
}

/// Failed cases in report order.
pub fn failures(results: &[MethodResult]) -> Vec<&MethodResult> {
    results
        .iter()
        .filter(|result| result.outcome == FAILED)
        .collect()
}

/// True when no two results share a display name.
///
/// Duplicates mean the runner reported the same iteration twice, which would
/// double-count it in the summary.
pub fn distinct_display_names(results: &[MethodResult]) -> bool {
    let mut seen: Vec<&str> = Vec::new();
    for result in results {
        if seen.contains(&result.display.as_str()) {
            return false;
        }
        seen.push(&result.display);
    }
    true
}

/// Base method: the display name before `[` or `(`.
fn base_method(display: &str) -> &str {
    let end = display
        .find(|character| character == '[' || character == '(')
        .unwrap_or(display.len());
    display[..end].trim_end()
}

/// Outcome from a case body.
///
/// `<failure>` and `<error>` both mean the case did not pass; `<skipped>` is
/// written explicitly by JUnit.
fn outcome(body: &str) -> &'static str {
    if body.contains("<failure") || body.contains("<error") {
        FAILED
    } else if body.contains("<skipped") {
        SKIPPED
    } else {
        PASSED
    }
}

/// Byte offset of the next real `<testcase` tag, skipping `<testcases>`-like
/// prefixes.
fn next_testcase(xml: &str) -> Option<usize> {
    let mut from = 0;
    loop {
        let at = from + xml[from..].find("<testcase")?;
        let next = xml[at + "<testcase".len()..].chars().next();
        if matches!(next, Some(character) if character.is_whitespace() || character == '>' || character == '/')
        {
            return Some(at);
        }
        from = at + "<testcase".len();
    }
}

/// Offset of the `>` that closes a start tag, ignoring `>` inside quoted values.
fn start_tag_end(text: &str) -> Option<usize> {
    let mut quote = None;
    for (index, character) in text.char_indices() {
        match quote {
            Some(open) => {
                if character == open {
                    quote = None;
                }
            }
            None => match character {
                '"' | '\'' => quote = Some(character),
                '>' => return Some(index),
                _ => {}
            },
        }
    }
    None
}

/// Value of `key` in a start-tag body.
///
/// Attribute order and quote style vary between JUnit writers, and `name` is a
/// suffix of `classname`, so the tag is scanned token by token instead of split.
fn attribute(tag: &str, key: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let name_start = at;
        while at < bytes.len() && bytes[at] != b'=' && !bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let name = &tag[name_start..at];
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if at >= bytes.len() || bytes[at] != b'=' {
            continue;
        }
        at += 1;
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if at >= bytes.len() {
            return None;
        }
        let (value, next) = if bytes[at] == b'"' || bytes[at] == b'\'' {
            let quote = bytes[at];
            let value_start = at + 1;
            let value_end = value_start + tag[value_start..].find(quote as char)?;
            (&tag[value_start..value_end], value_end + 1)
        } else {
            let value_start = at;
            let mut value_end = at;
            while value_end < bytes.len() && !bytes[value_end].is_ascii_whitespace() {
                value_end += 1;
            }
            (&tag[value_start..value_end], value_end)
        };
        if name == key {
            return Some(value.to_string());
        }
        at = next;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuite name="ParamTest" tests="6">
  <testcase classname="ParamTest" name="testFoo[0]" time="0.01"/>
  <testcase name="testFoo[1]" time="0.02">
    <failure message="expected true">java.lang.AssertionError</failure>
  </testcase>
  <testcase name="testFoo[2]" time="0.03"/>
  <testcase name='testBar(param=1)' time='0.04'/>
  <testcase name="testBar(param=2)" time="0.05">
    <skipped/>
  </testcase>
  <testcase name="plainTest" time="0.06"/>
</testsuite>"#;

    #[test]
    fn parses_one_entry_per_parameterized_case() {
        let results = parse_junit(SAMPLE);
        assert_eq!(results.len(), 6);
        let foo: Vec<&MethodResult> = results
            .iter()
            .filter(|result| result.method == "testFoo")
            .collect();
        assert_eq!(foo.len(), 3);
        assert_eq!(foo[0].display, "testFoo[0]");
        assert_eq!(foo[1].display, "testFoo[1]");
        assert_eq!(foo[2].display, "testFoo[2]");
        assert_eq!(foo[1].outcome, "failed");
    }

    #[test]
    fn base_method_stops_at_bracket_and_paren() {
        let results = parse_junit(SAMPLE);
        let bracket = results
            .iter()
            .find(|result| result.display == "testFoo[0]")
            .expect("bracket case");
        assert_eq!(bracket.method, "testFoo");
        let paren = results
            .iter()
            .find(|result| result.display == "testBar(param=1)")
            .expect("paren case");
        assert_eq!(paren.method, "testBar");
    }

    #[test]
    fn group_keeps_first_seen_methods_and_input_order() {
        let results = parse_junit(SAMPLE);
        let groups = group(&results);
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].0, "testFoo");
        assert_eq!(groups[0].1.len(), 3);
        assert_eq!(groups[0].1[2].display, "testFoo[2]");
        assert_eq!(groups[1].0, "testBar");
        assert_eq!(groups[1].1.len(), 2);
        assert_eq!(groups[1].1[1].outcome, "skipped");
        assert_eq!(groups[2].0, "plainTest");
        assert_eq!(groups[2].1.len(), 1);
    }

    #[test]
    fn summary_sorts_methods_and_counts_failures() {
        let results = parse_junit(SAMPLE);
        assert_eq!(
            summary(&results),
            "plainTest: 1 case(s), 0 failed\ntestBar: 2 case(s), 0 failed\ntestFoo: 3 case(s), 1 failed"
        );
    }

    #[test]
    fn failures_lists_only_failed_cases() {
        let results = parse_junit(SAMPLE);
        let failed = failures(&results);
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].display, "testFoo[1]");
        assert_eq!(failed[0].method, "testFoo");
    }

    #[test]
    fn duplicate_display_names_are_not_distinct() {
        let duplicated = vec![
            MethodResult {
                method: "testFoo".to_string(),
                display: "testFoo[0]".to_string(),
                outcome: PASSED.to_string(),
            },
            MethodResult {
                method: "testFoo".to_string(),
                display: "testFoo[0]".to_string(),
                outcome: FAILED.to_string(),
            },
        ];
        assert!(!distinct_display_names(&duplicated));
    }

    #[test]
    fn parameterized_display_names_are_distinct() {
        let results = parse_junit(SAMPLE);
        assert!(distinct_display_names(&results));
    }

    #[test]
    fn non_parameterized_method_keeps_plain_name() {
        let results = parse_junit(SAMPLE);
        let plain = results
            .iter()
            .find(|result| result.display == "plainTest")
            .expect("plain case");
        assert_eq!(plain.method, "plainTest");
        assert_eq!(plain.outcome, "passed");
    }
}
