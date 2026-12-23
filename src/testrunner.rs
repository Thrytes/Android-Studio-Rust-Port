//! Test-runner results for the Tests tool window, fed by JUnit XML reports
//! and Gradle's per-test console output.
//!
//! Both sources are written by other tools while a build is running, so a
//! report can be truncated or malformed. The parsers consume as much as they
//! can and never panic: incomplete tags are dropped and invalid numbers are
//! treated as absent.

/// Outcome of one test case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestStatus {
    Passed,
    Failed,
    Skipped,
    Errored,
}

/// One executed test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestCase {
    pub class: String,
    pub name: String,
    pub status: TestStatus,
    pub duration_ms: Option<u64>,
    pub message: Option<String>,
}

/// One `<testsuite>` from a JUnit report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestSuite {
    pub name: String,
    pub cases: Vec<TestCase>,
}

/// Counts and total time for a set of cases.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    pub errored: usize,
    pub total_duration_ms: u64,
}

/// Parse a JUnit XML report into its suites.
///
/// `<failure>`, `<error>` and `<skipped>` children set a case's status and
/// message, attribute order and quote style do not matter, and a case outside
/// any `<testsuite>` goes into an unnamed suite. A truncated document keeps
/// everything that was complete before the cut.
pub fn parse_junit_xml(xml: &str) -> Vec<TestSuite> {
    let mut suites: Vec<TestSuite> = Vec::new();
    let mut open_suites: Vec<usize> = Vec::new();
    let mut open_case: Option<(usize, usize)> = None;
    let mut in_message = false;
    let mut pos = 0;

    while pos < xml.len() {
        let Some(offset) = xml[pos..].find('<') else {
            break;
        };
        let text = &xml[pos..pos + offset];
        pos += offset;
        if in_message {
            append_message(&mut suites, open_case, text);
        }

        let rest = &xml[pos..];
        if rest.starts_with("<!--") {
            let Some(end) = rest.find("-->") else { break };
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let Some(end) = rest.find("]]>") else { break };
            if in_message {
                append_message(&mut suites, open_case, &rest[9..end]);
            }
            pos += end + 3;
            continue;
        }
        let Some(end) = find_tag_end(rest) else { break };
        let raw = &rest[..end];
        pos += end;

        if let Some(body) = raw
            .strip_prefix("</")
            .and_then(|body| body.strip_suffix('>'))
        {
            match tag_name(body) {
                "testsuite" => {
                    open_suites.pop();
                }
                "testcase" => open_case = None,
                "failure" | "error" | "skipped" => in_message = false,
                _ => {}
            }
            continue;
        }

        let Some(body) = raw
            .strip_prefix('<')
            .and_then(|body| body.strip_suffix('>'))
        else {
            continue;
        };
        let self_closing = body.trim_end().ends_with('/');
        let content = if self_closing {
            body.trim_end().strip_suffix('/').unwrap_or(body)
        } else {
            body
        };
        let name = tag_name(content);
        if name.is_empty() {
            continue;
        }

        match name {
            "testsuite" => {
                let index = suites.len();
                suites.push(TestSuite {
                    name: attr_value(content, "name")
                        .map(decode_entities)
                        .unwrap_or_default(),
                    cases: Vec::new(),
                });
                if !self_closing {
                    open_suites.push(index);
                }
            }
            "testcase" => {
                let case = push_case(&mut suites, &open_suites, content);
                if !self_closing {
                    open_case = Some(case);
                }
            }
            "failure" | "error" | "skipped" => {
                mark_case(&mut suites, open_case, name, content);
                in_message = !self_closing;
            }
            _ => {}
        }
    }

    suites
}

/// Parse Gradle's per-test console lines, such as
/// `com.example.FooTest > testBar PASSED`.
///
/// Only lines ending in a known status word are kept; task headers, stack
/// traces and build summaries are ignored. A nested test keeps its ` > `
/// separators inside the name.
pub fn parse_gradle_test_output(text: &str) -> Vec<TestCase> {
    let mut cases = Vec::new();
    for line in text.lines() {
        let Some((head, status)) = split_status(line.trim()) else {
            continue;
        };
        let (class, name) = match head.split_once(" > ") {
            Some((class, name)) => (class.trim(), name.trim()),
            None => ("", head.trim()),
        };
        if name.is_empty() {
            continue;
        }
        cases.push(TestCase {
            class: class.to_string(),
            name: name.to_string(),
            status,
            duration_ms: None,
            message: None,
        });
    }
    cases
}

/// Count cases by status and add up their known durations.
pub fn summarize(cases: &[TestCase]) -> Summary {
    let mut summary = Summary::default();
    for case in cases {
        summary.total += 1;
        match case.status {
            TestStatus::Passed => summary.passed += 1,
            TestStatus::Failed => summary.failed += 1,
            TestStatus::Skipped => summary.skipped += 1,
            TestStatus::Errored => summary.errored += 1,
        }
        summary.total_duration_ms = summary
            .total_duration_ms
            .saturating_add(case.duration_ms.unwrap_or(0));
    }
    summary
}

/// The cases that failed or errored, in input order.
pub fn failed(cases: &[TestCase]) -> Vec<&TestCase> {
    cases
        .iter()
        .filter(|case| matches!(case.status, TestStatus::Failed | TestStatus::Errored))
        .collect()
}

/// Gradle unit-test task for one module and variant.
///
/// `:app` + `freeDebug` -> `:app:testFreeDebugUnitTest`, the task the wrapper
/// exposes for that variant. An empty module falls back to the task name
/// without a path, so a project without modules still gets a valid task.
pub fn unit_test_task(module: &str, variant: &str) -> String {
    let mut chars = variant.chars();
    let capitalized = match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    };
    let module = module.trim_end_matches(':');
    if module.is_empty() {
        format!("test{capitalized}UnitTest")
    } else {
        format!("{module}:test{capitalized}UnitTest")
    }
}

/// One test to run: a class, or one method of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestFilter {
    /// Fully qualified class name, e.g. `com.example.NoteTest`.
    pub class: String,
    /// Optional method name; without it the whole class runs.
    pub method: Option<String>,
}

impl TestFilter {
    /// The pattern Gradle's `--tests` option matches.
    pub fn pattern(&self) -> String {
        match &self.method {
            Some(method) if !method.is_empty() => format!("{}.{}", self.class, method),
            _ => self.class.clone(),
        }
    }
}

/// Extra wrapper arguments that restrict a run to one test.
///
/// The pattern is passed as one argument, so a class or method with dots is
/// never split by a shell.
pub fn test_filter_args(filter: &TestFilter) -> Vec<String> {
    vec!["--tests".to_string(), filter.pattern()]
}

/// Append a testcase to the innermost open suite and return where it landed.
fn push_case(suites: &mut Vec<TestSuite>, open_suites: &[usize], tag: &str) -> (usize, usize) {
    let case = TestCase {
        class: attr_value(tag, "classname")
            .map(decode_entities)
            .unwrap_or_default(),
        name: attr_value(tag, "name")
            .map(decode_entities)
            .unwrap_or_default(),
        status: TestStatus::Passed,
        duration_ms: attr_value(tag, "time").and_then(seconds_to_ms),
        message: None,
    };
    let suite = match open_suites.last() {
        Some(&index) if index < suites.len() => index,
        _ => {
            suites.push(TestSuite {
                name: String::new(),
                cases: Vec::new(),
            });
            suites.len() - 1
        }
    };
    let case_index = suites.get(suite).map_or(0, |suite| suite.cases.len());
    if let Some(suite) = suites.get_mut(suite) {
        suite.cases.push(case);
    }
    (suite, case_index)
}

/// Apply a `<failure>`, `<error>` or `<skipped>` child to the open case.
fn mark_case(suites: &mut [TestSuite], open_case: Option<(usize, usize)>, name: &str, tag: &str) {
    let Some((suite, case)) = open_case else {
        return;
    };
    let Some(target) = suites
        .get_mut(suite)
        .and_then(|suite| suite.cases.get_mut(case))
    else {
        return;
    };
    target.status = match name {
        "skipped" => TestStatus::Skipped,
        "error" => TestStatus::Errored,
        _ => TestStatus::Failed,
    };
    if target.message.is_none() {
        target.message = attr_value(tag, "message").map(decode_entities);
    }
}

/// Keep the first non-empty body text of a result element as the message.
fn append_message(suites: &mut [TestSuite], open_case: Option<(usize, usize)>, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    let Some((suite, case)) = open_case else {
        return;
    };
    let Some(target) = suites
        .get_mut(suite)
        .and_then(|suite| suite.cases.get_mut(case))
    else {
        return;
    };
    if target.message.is_none() {
        target.message = Some(decode_entities(text.trim()));
    }
}

/// Split `... PASSED` into the leading text and the status.
fn split_status(line: &str) -> Option<(&str, TestStatus)> {
    let (head, word) = line.rsplit_once(char::is_whitespace)?;
    let status = match word {
        "PASSED" => TestStatus::Passed,
        "FAILED" => TestStatus::Failed,
        "SKIPPED" => TestStatus::Skipped,
        "ERROR" | "ERRORED" => TestStatus::Errored,
        _ => return None,
    };
    Some((head.trim_end(), status))
}

/// JUnit `time` attributes are seconds; convert to whole milliseconds.
fn seconds_to_ms(value: &str) -> Option<u64> {
    let seconds: f64 = value.trim().parse().ok()?;
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    Some((seconds * 1000.0).round() as u64)
}

/// Element name at the start of a tag body.
fn tag_name(body: &str) -> &str {
    let body = body.trim_start();
    let end = body
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(body.len());
    &body[..end]
}

/// Value of `wanted`, ignoring attribute order and quote style.
fn attr_value<'a>(tag: &'a str, wanted: &str) -> Option<&'a str> {
    let mut rest = tag.trim_start();
    // Skip the element name; it is not an attribute.
    let name_end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
    rest = &rest[name_end..];

    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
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
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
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

/// Find the closing `>` of a tag, ignoring `>` inside quoted attributes.
fn find_tag_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote = None;

    for (index, &byte) in bytes.iter().enumerate().skip(1) {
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

/// Expand the five predefined XML entities, leaving unknown ones as written.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        rest = &rest[index..];
        let mut matched = false;
        for (entity, ch) in [
            ("&amp;", '&'),
            ("&lt;", '<'),
            ("&gt;", '>'),
            ("&quot;", '"'),
            ("&apos;", '\''),
        ] {
            if let Some(after) = rest.strip_prefix(entity) {
                out.push(ch);
                rest = after;
                matched = true;
                break;
            }
        }
        if !matched {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const JUNIT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="com.example.FooTest" tests="4" failures="1" errors="1" skipped="1" time="1.712">
    <testcase classname="com.example.FooTest" name="testPass" time="0.012"/>
    <testcase name="testFail" classname="com.example.FooTest" time="0.2">
      <failure message="expected 1 but was 2">at FooTest.kt:12</failure>
    </testcase>
    <testcase classname="com.example.FooTest" name="testSkip">
      <skipped message="not supported yet"/>
    </testcase>
    <testcase classname="com.example.FooTest" name="testError" time="1.5">
      <error message="boom">at FooTest.kt:99</error>
    </testcase>
  </testsuite>
</testsuites>"#;

    fn case(name: &str, status: TestStatus, duration_ms: Option<u64>) -> TestCase {
        TestCase {
            class: String::from("com.example.FooTest"),
            name: name.to_string(),
            status,
            duration_ms,
            message: None,
        }
    }

    #[test]
    fn junit_reads_suites_and_case_children() {
        let suites = parse_junit_xml(JUNIT);

        assert_eq!(suites.len(), 1);
        assert_eq!(suites[0].name, "com.example.FooTest");
        let cases = &suites[0].cases;
        assert_eq!(cases.len(), 4);

        assert_eq!(cases[0].class, "com.example.FooTest");
        assert_eq!(cases[0].name, "testPass");
        assert_eq!(cases[0].status, TestStatus::Passed);
        assert_eq!(cases[0].duration_ms, Some(12));

        assert_eq!(cases[1].status, TestStatus::Failed);
        assert_eq!(cases[1].duration_ms, Some(200));
        assert_eq!(cases[1].message.as_deref(), Some("expected 1 but was 2"));

        assert_eq!(cases[2].status, TestStatus::Skipped);
        assert_eq!(cases[2].duration_ms, None);
        assert_eq!(cases[2].message.as_deref(), Some("not supported yet"));

        assert_eq!(cases[3].status, TestStatus::Errored);
        assert_eq!(cases[3].duration_ms, Some(1500));
        assert_eq!(cases[3].message.as_deref(), Some("boom"));
    }

    #[test]
    fn junit_attribute_order_and_quotes_do_not_matter() {
        let xml = r#"<testsuite name='Single suite'>
            <testcase time='0.5' name='testA' classname='pkg.A'/>
        </testsuite>"#;

        let suites = parse_junit_xml(xml);

        assert_eq!(suites[0].name, "Single suite");
        assert_eq!(suites[0].cases[0].name, "testA");
        assert_eq!(suites[0].cases[0].class, "pkg.A");
        assert_eq!(suites[0].cases[0].duration_ms, Some(500));
    }

    #[test]
    fn junit_keeps_multiple_suites_and_orphans() {
        let xml = "<testsuite name='A'><testcase name='a1'/></testsuite>\
                   <testsuite name='B'><testcase name='b1'/></testsuite>";
        let suites = parse_junit_xml(xml);

        assert_eq!(suites.len(), 2);
        assert_eq!(suites[0].name, "A");
        assert_eq!(suites[0].cases[0].name, "a1");
        assert_eq!(suites[1].name, "B");
        assert_eq!(suites[1].cases[0].name, "b1");

        let orphan = parse_junit_xml("<testcase name='orphan'/>");
        assert_eq!(orphan.len(), 1);
        assert_eq!(orphan[0].name, "");
        assert_eq!(orphan[0].cases[0].name, "orphan");
    }

    #[test]
    fn junit_unicode_and_entity_messages() {
        let xml = r#"<testsuite name="Тесты ✓">
            <testcase classname="Класс" name="тест">
                <failure message="Ожидалось 1 &amp; получено 2 ✓">at К.kt:1</failure>
            </testcase>
            <testcase classname="K" name="body">
                <failure>assertion &lt;failed&gt; ✓</failure>
            </testcase>
        </testsuite>"#;

        let suites = parse_junit_xml(xml);
        let cases = &suites[0].cases;

        assert_eq!(suites[0].name, "Тесты ✓");
        assert_eq!(cases[0].name, "тест");
        assert_eq!(
            cases[0].message.as_deref(),
            Some("Ожидалось 1 & получено 2 ✓")
        );
        assert_eq!(cases[1].message.as_deref(), Some("assertion <failed> ✓"));
    }

    #[test]
    fn junit_malformed_input_does_not_panic() {
        let inputs = [
            "",
            "<testsuite",
            "<testsuite name=\"x\"><testcase name=\"a\"><failure message=\"unclosed",
            "</testcase></testsuite>>",
            "not xml at all < > </ >",
            "<testsuite name='X'><testcase name='ok'/><testcase name='cut",
            "<testcase><failure><error><skipped></testcase>",
            "<!-- <testcase name=\"hidden\"> -->",
            "<testcase name='x'><![CDATA[ unterminated",
        ];
        for input in inputs {
            // The contract is only that partial input is consumed without a
            // panic; individual fields of malformed input are unspecified.
            let _ = parse_junit_xml(input);
        }

        // A truncated document keeps the cases that were complete.
        let suites = parse_junit_xml("<testsuite name='Ok'><testcase name='a'/><testcase name='b'");
        assert_eq!(suites.len(), 1);
        assert_eq!(suites[0].cases.len(), 1);
        assert_eq!(suites[0].cases[0].name, "a");
    }

    #[test]
    fn gradle_reads_test_lines() {
        let text = "\
> Task :app:testDebugUnitTest

com.example.FooTest > testPass PASSED
com.example.FooTest > testFail FAILED
com.example.FooTest > testSkip SKIPPED
com.example.OuterTest > nested > deeper PASSED
plainMethod PASSED

com.example.FooTest > testPass FAILED
  java.lang.AssertionError at FooTest.kt:12
BUILD FAILED in 5s";

        let cases = parse_gradle_test_output(text);

        assert_eq!(cases.len(), 6);
        assert_eq!(cases[0].class, "com.example.FooTest");
        assert_eq!(cases[0].name, "testPass");
        assert_eq!(cases[0].status, TestStatus::Passed);
        assert_eq!(cases[1].status, TestStatus::Failed);
        assert_eq!(cases[2].status, TestStatus::Skipped);
        assert_eq!(cases[3].class, "com.example.OuterTest");
        assert_eq!(cases[3].name, "nested > deeper");
        assert_eq!(cases[4].class, "");
        assert_eq!(cases[4].name, "plainMethod");
        assert_eq!(cases[5].status, TestStatus::Failed);
        assert!(cases.iter().all(|case| case.duration_ms.is_none()));
    }

    #[test]
    fn gradle_handles_crlf_and_unicode() {
        let text = "com.example.Тест > метод PASSED\r\ncom.example.FooTest > testBaz FAILED\r\n";
        let cases = parse_gradle_test_output(text);

        assert_eq!(cases.len(), 2);
        assert_eq!(cases[0].class, "com.example.Тест");
        assert_eq!(cases[0].name, "метод");
        assert_eq!(cases[1].status, TestStatus::Failed);
    }

    #[test]
    fn empty_input_yields_empty_results() {
        assert!(parse_junit_xml("").is_empty());
        assert!(parse_gradle_test_output("").is_empty());
        assert_eq!(summarize(&[]), Summary::default());
        assert!(failed(&[]).is_empty());
    }

    #[test]
    fn summary_counts_statuses_and_duration() {
        let cases = vec![
            case("a", TestStatus::Passed, Some(10)),
            case("b", TestStatus::Failed, Some(20)),
            case("c", TestStatus::Skipped, None),
            case("d", TestStatus::Errored, Some(5)),
        ];

        let summary = summarize(&cases);

        assert_eq!(summary.total, 4);
        assert_eq!(summary.passed, 1);
        assert_eq!(summary.failed, 1);
        assert_eq!(summary.skipped, 1);
        assert_eq!(summary.errored, 1);
        assert_eq!(summary.total_duration_ms, 35);
    }

    #[test]
    fn summary_duration_saturates() {
        let cases = vec![
            case("a", TestStatus::Passed, Some(u64::MAX)),
            case("b", TestStatus::Failed, Some(1)),
        ];
        assert_eq!(summarize(&cases).total_duration_ms, u64::MAX);
    }

    #[test]
    fn failed_keeps_failures_and_errors() {
        let cases = vec![
            case("pass", TestStatus::Passed, None),
            case("fail", TestStatus::Failed, None),
            case("skip", TestStatus::Skipped, None),
            case("error", TestStatus::Errored, None),
        ];

        let names: Vec<&str> = failed(&cases)
            .iter()
            .map(|case| case.name.as_str())
            .collect();

        assert_eq!(names, ["fail", "error"]);
    }

    #[test]
    fn unit_test_task_uses_the_module_path_and_variant() {
        assert_eq!(
            unit_test_task(":app", "freeDebug"),
            ":app:testFreeDebugUnitTest"
        );
        assert_eq!(unit_test_task(":app:", "debug"), ":app:testDebugUnitTest");
        assert_eq!(unit_test_task("", "debug"), "testDebugUnitTest");
        assert_eq!(unit_test_task(":app", ""), ":app:testUnitTest");
    }

    #[test]
    fn test_filter_args_name_a_class_or_one_method() {
        let class = TestFilter {
            class: "com.example.NoteTest".to_string(),
            method: None,
        };
        assert_eq!(class.pattern(), "com.example.NoteTest");
        assert_eq!(
            test_filter_args(&class),
            vec!["--tests".to_string(), "com.example.NoteTest".to_string()]
        );

        let method = TestFilter {
            class: "com.example.NoteTest".to_string(),
            method: Some("noteFails".to_string()),
        };
        assert_eq!(method.pattern(), "com.example.NoteTest.noteFails");

        let empty_method = TestFilter {
            class: "com.example.NoteTest".to_string(),
            method: Some(String::new()),
        };
        assert_eq!(empty_method.pattern(), "com.example.NoteTest");
    }
}
