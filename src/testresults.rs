//! Test results tree for the Test Results tool window, fed by JUnit XML.
//!
//! Android unit and instrumentation runs write JUnit XML: one `<testsuite>`
//! per test class and one `<testcase>` per method. The view only needs the
//! class/method outcome, the assertion message and the first source frame of a
//! failure, so this parser keeps those fields and drops the rest of the report.
//! A report can be read while a run is still writing it, so malformed input is
//! consumed as far as possible instead of being rejected wholesale.

/// One test method outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseResult {
    pub class: String,
    pub method: String,
    /// `"passed"`, `"failed"` or `"skipped"`.
    pub outcome: String,
    pub duration_ms: u64,
    pub message: Option<String>,
    /// First source frame of the stack trace, as `(File.kt, line)`.
    pub frame: Option<(String, usize)>,
}

/// All cases of one test class, in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassNode {
    pub class: String,
    pub cases: Vec<CaseResult>,
}

/// Parse JUnit XML into one node per `<testsuite>`, in document order.
///
/// A testcase with a `<failure>` or `<error>` child is `"failed"`, one with
/// `<skipped/>` is `"skipped"`, and everything else is `"passed"`. The source
/// frame comes from the first stack line shaped like `(FooTest.kt:42)`.
pub fn parse_junit(xml: &str) -> Vec<ClassNode> {
    let mut nodes: Vec<ClassNode> = Vec::new();
    let mut suite: Option<usize> = None;
    let mut case: Option<usize> = None;
    let mut capture: Option<Capture<'_>> = None;
    let mut pos = 0;

    while pos < xml.len() {
        let Some(offset) = xml[pos..].find('<') else {
            if let Some(capture) = capture.as_mut() {
                capture.text.push_str(&xml[pos..]);
            }
            break;
        };
        if offset > 0 {
            if let Some(capture) = capture.as_mut() {
                capture.text.push_str(&xml[pos..pos + offset]);
            }
            pos += offset;
        }

        let rest = &xml[pos..];

        if rest.starts_with("<!--") {
            let Some(end) = rest.find("-->") else { break };
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let Some(end) = rest.find("]]>") else { break };
            if let Some(capture) = capture.as_mut() {
                capture.text.push_str(&rest["<![CDATA[".len()..end]);
            }
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<?") {
            let Some(end) = rest.find("?>") else { break };
            pos += end + 2;
            continue;
        }
        if rest.starts_with("<!") {
            let Some(end) = find_doctype_end(rest) else {
                break;
            };
            pos += end;
            continue;
        }

        let Some(end) = find_tag_end(rest) else { break };
        let raw = &rest[..end];
        pos += end;

        if let Some(body) = raw
            .strip_prefix("</")
            .and_then(|body| body.strip_suffix('>'))
        {
            let name = tag_name(body);
            finish_capture(&mut nodes, suite, case, &mut capture, name);
            if name == "testcase" {
                case = None;
            } else if name == "testsuite" {
                suite = None;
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
                case = None;
                suite = match attr_value(content, "name") {
                    Some(class) => {
                        nodes.push(ClassNode {
                            class: decode_entities(class),
                            cases: Vec::new(),
                        });
                        Some(nodes.len() - 1)
                    }
                    None => None,
                };
            }
            "testcase" => {
                if let Some(index) = suite {
                    if let Some(node) = nodes.get_mut(index) {
                        node.cases.push(CaseResult {
                            class: node.class.clone(),
                            method: attr_value(content, "name").unwrap_or("").to_string(),
                            outcome: "passed".to_string(),
                            duration_ms: attr_value(content, "time").map(duration_ms).unwrap_or(0),
                            message: None,
                            frame: None,
                        });
                        case = Some(node.cases.len() - 1);
                    }
                }
            }
            "failure" | "error" | "skipped" => {
                let message = attr_value(content, "message").map(decode_entities);
                if self_closing {
                    apply_failure(
                        &mut nodes,
                        suite,
                        case,
                        Capture {
                            kind: name,
                            message,
                            text: String::new(),
                        },
                    );
                } else {
                    capture = Some(Capture {
                        kind: name,
                        message,
                        text: String::new(),
                    });
                }
            }
            _ => {}
        }

        // A self-closing testcase never gets a closing tag to reset it.
        if self_closing && name == "testcase" {
            case = None;
        }
        if self_closing && name == "testsuite" {
            suite = None;
        }
    }

    // Truncated XML: keep what the unfinished element already carried.
    if let Some(capture) = capture.take() {
        apply_failure(&mut nodes, suite, case, capture);
    }

    nodes
}

/// Flattened tree rows as `(depth, label)`: a class at depth 0 and each of its
/// cases at depth 1, ready for the tree widget.
pub fn tree(nodes: &[ClassNode]) -> Vec<(usize, String)> {
    let mut rows = Vec::new();
    for node in nodes {
        rows.push((0, node.class.clone()));
        for case in &node.cases {
            rows.push((
                1,
                format!(
                    "{} - {} ({} ms)",
                    case.method, case.outcome, case.duration_ms
                ),
            ));
        }
    }
    rows
}

/// Failed cases across all classes, in document order.
pub fn failures(nodes: &[ClassNode]) -> Vec<&CaseResult> {
    nodes
        .iter()
        .flat_map(|node| node.cases.iter())
        .filter(|case| case.outcome == "failed")
        .collect()
}

/// One-line outcome count, e.g. `12 tests: 10 passed, 1 failed, 1 skipped`.
pub fn summary(nodes: &[ClassNode]) -> String {
    let mut total = 0;
    let mut passed = 0;
    let mut failed = 0;
    let mut skipped = 0;

    for case in nodes.iter().flat_map(|node| node.cases.iter()) {
        total += 1;
        match case.outcome.as_str() {
            "passed" => passed += 1,
            "failed" => failed += 1,
            "skipped" => skipped += 1,
            _ => {}
        }
    }

    format!("{total} tests: {passed} passed, {failed} failed, {skipped} skipped")
}

/// Source frame recorded for a case, if its stack trace had one.
pub fn source_frame(case: &CaseResult) -> Option<(String, usize)> {
    case.frame.clone()
}

/// A failure-like element whose body is still being collected.
struct Capture<'a> {
    kind: &'a str,
    message: Option<String>,
    text: String,
}

/// Attach a finished capture to its case.
fn apply_failure(
    nodes: &mut [ClassNode],
    suite: Option<usize>,
    case: Option<usize>,
    capture: Capture<'_>,
) {
    let Some(case) = case_mut(nodes, suite, case) else {
        return;
    };

    if capture.kind == "skipped" {
        case.outcome = "skipped".to_string();
    } else {
        case.outcome = "failed".to_string();
    }
    if case.message.is_none() {
        case.message = capture.message.or_else(|| first_line(&capture.text));
    }
    if case.frame.is_none() {
        case.frame = parse_frame(&capture.text);
    }
}

/// Only finish the capture when its own element closes; nested tags keep it.
fn finish_capture(
    nodes: &mut [ClassNode],
    suite: Option<usize>,
    case: Option<usize>,
    capture: &mut Option<Capture<'_>>,
    closing: &str,
) {
    let Some(held) = capture.take() else { return };
    if held.kind != closing {
        *capture = Some(held);
        return;
    }
    apply_failure(nodes, suite, case, held);
}

fn case_mut(
    nodes: &mut [ClassNode],
    suite: Option<usize>,
    case: Option<usize>,
) -> Option<&mut CaseResult> {
    let node = nodes.get_mut(suite?)?;
    node.cases.get_mut(case?)
}

/// `time` is seconds in JUnit XML; the view shows milliseconds.
fn duration_ms(value: &str) -> u64 {
    let seconds: f64 = value.trim().parse().unwrap_or(0.0);
    // Casting a float to u64 saturates, so NaN and negatives become zero.
    if !seconds.is_finite() || seconds <= 0.0 {
        return 0;
    }
    (seconds * 1000.0).round() as u64
}

/// First stack line that carries a `(File.kt:42)` frame.
fn parse_frame(text: &str) -> Option<(String, usize)> {
    for line in text.lines() {
        let line = line.trim();
        let Some(open) = line.rfind('(') else {
            continue;
        };
        let Some(close) = line[open..].rfind(')') else {
            continue;
        };
        let inner = &line[open + 1..open + close];
        // rsplit keeps a drive letter or package path in the file part.
        let Some((file, number)) = inner.rsplit_once(':') else {
            continue;
        };
        let Ok(number) = number.trim().parse::<usize>() else {
            continue;
        };
        let file = file.trim();
        if file.is_empty() {
            continue;
        }
        return Some((file.to_string(), number));
    }
    None
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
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

/// Decode the XML entities that can appear in messages and names.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;

    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let Some(end) = rest.find(';') else { break };

        match entity_char(&rest[1..end]) {
            Some(ch) => {
                out.push(ch);
                rest = &rest[end + 1..];
            }
            None => {
                // Not an entity: keep the ampersand and keep looking after it.
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity_char(entity: &str) -> Option<char> {
    match entity {
        "lt" => return Some('<'),
        "gt" => return Some('>'),
        "amp" => return Some('&'),
        "quot" => return Some('"'),
        "apos" => return Some('\''),
        _ => {}
    }

    let number = entity.strip_prefix('#')?;
    let value = match number
        .strip_prefix('x')
        .or_else(|| number.strip_prefix('X'))
    {
        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
        None => number.parse().ok()?,
    };
    char::from_u32(value)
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

/// Find the end of `<!...>`, allowing a DOCTYPE internal subset to contain `>`.
fn find_doctype_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote = None;
    let mut brackets = 0usize;

    for (index, &byte) in bytes.iter().enumerate().skip(2) {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'[' => brackets += 1,
                b']' => brackets = brackets.saturating_sub(1),
                b'>' if brackets == 0 => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_CASES: &str = r#"<testsuite name="com.app.FooTest">
        <testcase name="testPass" time="0.12"/>
        <testcase name="testFail" time="0.5">
            <failure message="expected:&lt;1&gt; but was:&lt;2&gt;">java.lang.AssertionError
                at com.app.FooTest.testFail(FooTest.kt:42)
                at org.junit.runner.JUnitCore.run(JUnitCore.java:137)
            </failure>
        </testcase>
    </testsuite>"#;

    #[test]
    fn parses_two_cases_one_failed_with_frame() {
        let nodes = parse_junit(TWO_CASES);

        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].class, "com.app.FooTest");
        let cases = &nodes[0].cases;
        assert_eq!(cases.len(), 2);

        assert_eq!(cases[0].method, "testPass");
        assert_eq!(cases[0].outcome, "passed");
        assert_eq!(cases[0].duration_ms, 120);
        assert_eq!(source_frame(&cases[0]), None);

        assert_eq!(cases[1].method, "testFail");
        assert_eq!(cases[1].outcome, "failed");
        assert_eq!(
            cases[1].message.as_deref(),
            Some("expected:<1> but was:<2>")
        );
        assert_eq!(
            source_frame(&cases[1]),
            Some(("FooTest.kt".to_string(), 42))
        );
    }

    #[test]
    fn groups_cases_by_testsuite() {
        let xml = r#"<testsuites>
            <testsuite name="com.app.FirstTest">
                <testcase name="a"/>
            </testsuite>
            <testsuite name="com.app.SecondTest">
                <testcase name="b"/>
                <testcase name="c"/>
            </testsuite>
        </testsuites>"#;

        let nodes = parse_junit(xml);

        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].class, "com.app.FirstTest");
        assert_eq!(nodes[0].cases.len(), 1);
        assert_eq!(nodes[1].class, "com.app.SecondTest");
        assert_eq!(nodes[1].cases.len(), 2);
    }

    #[test]
    fn skipped_cases_are_not_failures() {
        let xml = r#"<testsuite name="S">
            <testcase name="ignored"><skipped/></testcase>
            <testcase name="assumption"><skipped message="no device"/></testcase>
        </testsuite>"#;

        let nodes = parse_junit(xml);

        assert_eq!(nodes[0].cases[0].outcome, "skipped");
        assert_eq!(nodes[0].cases[1].outcome, "skipped");
        assert!(failures(&nodes).is_empty());
    }

    #[test]
    fn tree_flattens_class_then_cases() {
        let nodes = parse_junit(TWO_CASES);

        assert_eq!(
            tree(&nodes),
            vec![
                (0, "com.app.FooTest".to_string()),
                (1, "testPass - passed (120 ms)".to_string()),
                (1, "testFail - failed (500 ms)".to_string()),
            ]
        );
    }

    #[test]
    fn failures_only_returns_failed_cases() {
        let xml = r#"<testsuite name="S">
            <testcase name="ok"/>
            <testcase name="boom"><failure message="broken"/></testcase>
            <testcase name="ignored"><skipped/></testcase>
        </testsuite>"#;

        let nodes = parse_junit(xml);
        let failed = failures(&nodes);

        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].class, "S");
        assert_eq!(failed[0].method, "boom");
    }

    #[test]
    fn summary_counts_outcomes() {
        let xml = r#"<testsuite name="S">
            <testcase name="a"/>
            <testcase name="b"/>
            <testcase name="c"/>
            <testcase name="d"><failure message="bad"/></testcase>
            <testcase name="e"><skipped/></testcase>
        </testsuite>"#;

        let nodes = parse_junit(xml);

        assert_eq!(summary(&nodes), "5 tests: 3 passed, 1 failed, 1 skipped");
    }

    #[test]
    fn duration_is_converted_from_seconds() {
        assert_eq!(duration_ms("0.12"), 120);
        assert_eq!(duration_ms("1.5"), 1500);
        assert_eq!(duration_ms("2"), 2000);
        assert_eq!(duration_ms("nope"), 0);
    }

    #[test]
    fn failure_without_stack_line_has_no_frame() {
        let xml = r#"<testsuite name="S">
            <testcase name="boom"><failure message="assertion failed"/></testcase>
        </testsuite>"#;

        let nodes = parse_junit(xml);
        let case = &nodes[0].cases[0];

        assert_eq!(case.outcome, "failed");
        assert_eq!(case.frame, None);
        assert_eq!(source_frame(case), None);
    }
}
