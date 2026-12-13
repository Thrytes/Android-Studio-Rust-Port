//! Android Lint reports for the Problems view.
//!
//! Gradle writes `lint-results.xml` under `build/reports/` with an `<issues>`
//! root and one `<issue>` child per finding. Each issue carries the rule id,
//! severity, message and optional metadata; the primary source position lives
//! in a nested `<location>` and the long-form help text in a nested
//! `<explanation>`.
//!
//! The parser is deliberately lenient: a report can be read while a build is
//! still writing it, so malformed or truncated input is consumed as far as
//! possible instead of being rejected wholesale. Attribute order and quote
//! style do not matter, and XML entities are decoded.

use std::path::PathBuf;

/// How serious a lint issue is, from most to least serious.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LintSeverity {
    /// The build is broken by this issue.
    Fatal,
    /// A definite problem.
    Error,
    /// Probably a problem.
    Warning,
    /// Informational only.
    Information,
    /// Deliberately suppressed.
    Ignore,
}

impl LintSeverity {
    /// Every severity in report order.
    const ALL: [LintSeverity; 5] = [
        LintSeverity::Fatal,
        LintSeverity::Error,
        LintSeverity::Warning,
        LintSeverity::Information,
        LintSeverity::Ignore,
    ];

    /// Position in [`LintSeverity::ALL`]; lower is more serious.
    fn index(self) -> usize {
        match self {
            LintSeverity::Fatal => 0,
            LintSeverity::Error => 1,
            LintSeverity::Warning => 2,
            LintSeverity::Information => 3,
            LintSeverity::Ignore => 4,
        }
    }

    /// True when `self` is at least as serious as `minimum`.
    fn meets(self, minimum: LintSeverity) -> bool {
        self.index() <= minimum.index()
    }

    /// Map the report's severity text; unknown values count as warnings.
    fn from_name(name: &str) -> LintSeverity {
        match name.trim().to_ascii_lowercase().as_str() {
            "fatal" => LintSeverity::Fatal,
            "error" => LintSeverity::Error,
            "information" | "informational" | "info" => LintSeverity::Information,
            "ignore" | "ignored" => LintSeverity::Ignore,
            _ => LintSeverity::Warning,
        }
    }
}

/// One issue from a lint report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintIssue {
    /// Rule id such as `GradleDependency`.
    pub id: String,
    /// How serious the issue is.
    pub severity: LintSeverity,
    /// Human-readable problem description.
    pub message: String,
    /// Lint category such as `Correctness`.
    pub category: Option<String>,
    /// Lint priority, 1 (low) to 10 (high).
    pub priority: Option<u8>,
    /// File the issue was found in.
    pub file: Option<PathBuf>,
    /// 1-based line number.
    pub line: Option<u32>,
    /// 1-based column number.
    pub column: Option<u32>,
    /// Long-form help text.
    pub explanation: Option<String>,
}

/// Parse the contents of an Android Lint XML report.
///
/// Only `<issue>` elements matter; everything else in the document is
/// structure or metadata. Issues are returned in document order.
pub fn parse(xml: &str) -> Vec<LintIssue> {
    let mut issues = Vec::new();
    let mut current: Option<LintIssue> = None;
    let mut explanation: Option<String> = None;
    let mut pos = 0;

    while pos < xml.len() {
        let Some(offset) = xml[pos..].find('<') else {
            // Trailing text: only an open explanation is interested in it.
            if let Some(buffer) = explanation.as_mut() {
                buffer.push_str(&decode_entities(&xml[pos..]));
            }
            break;
        };

        if offset > 0 {
            let text = &xml[pos..pos + offset];
            if let Some(buffer) = explanation.as_mut() {
                buffer.push_str(&decode_entities(text));
            }
            pos += offset;
        }

        let rest = &xml[pos..];

        if rest.starts_with("<!--") {
            let Some(end) = rest.find("-->") else { break };
            pos += end + 3;
            continue;
        }
        if let Some(cdata) = rest.strip_prefix("<![CDATA[") {
            // CDATA is literal text: it is never entity-decoded and tags
            // inside it are not elements.
            let Some(end) = cdata.find("]]>") else {
                if let Some(buffer) = explanation.as_mut() {
                    buffer.push_str(cdata);
                }
                break;
            };
            if let Some(buffer) = explanation.as_mut() {
                buffer.push_str(&cdata[..end]);
            }
            pos += "<![CDATA[".len() + end + 3;
            continue;
        }
        if rest.starts_with("<?") {
            let Some(end) = rest.find("?>") else { break };
            pos += end + 2;
            continue;
        }
        if rest.starts_with("<!") {
            let Some(end) = find_doctype_end(rest) else { break };
            pos += end;
            continue;
        }

        let Some(end) = find_tag_end(rest) else { break };
        let raw = &rest[..end];
        pos += end;

        if let Some(body) = raw.strip_prefix("</").and_then(|body| body.strip_suffix('>')) {
            let name = tag_name(body);

            // Inside an explanation, only its own end tag (or the end of the
            // issue) is meaningful; nested markup is skipped but its text is
            // still collected.
            if explanation.is_some() {
                if name == "explanation" {
                    if let Some(issue) = current.as_mut() {
                        if issue.explanation.is_none() {
                            issue.explanation = take_explanation(&mut explanation);
                        }
                    } else {
                        explanation = None;
                    }
                } else if name == "issue" {
                    finish_issue(&mut issues, &mut current, &mut explanation);
                }
                continue;
            }

            if name == "issue" {
                finish_issue(&mut issues, &mut current, &mut explanation);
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

        // Markup nested inside an explanation is not an issue, location or a
        // second explanation; its text is handled by the text collector.
        if explanation.is_some() {
            continue;
        }

        match name {
            "issue" => {
                // A new issue while one is still open means the document is
                // truncated or malformed; keep what was read so far.
                if current.is_some() {
                    finish_issue(&mut issues, &mut current, &mut explanation);
                }
                let issue = issue_from_tag(content);
                if self_closing {
                    issues.push(issue);
                } else {
                    current = Some(issue);
                }
            }
            "location" => {
                if let Some(issue) = current.as_mut() {
                    // Only the first location is the primary one.
                    if issue.file.is_none() && issue.line.is_none() && issue.column.is_none() {
                        issue.file = attr_text(content, "file")
                            .filter(|file| !file.is_empty())
                            .map(PathBuf::from);
                        issue.line = attr_value(content, "line").and_then(parse_number);
                        issue.column = attr_value(content, "column").and_then(parse_number);
                    }
                }
            }
            "explanation" => {
                if current.is_some() && !self_closing {
                    explanation = Some(String::new());
                }
            }
            _ => {}
        }
    }

    // Truncated report: still yield the last issue if its start tag closed.
    finish_issue(&mut issues, &mut current, &mut explanation);

    issues
}

/// Group issues by severity, most serious first.
///
/// Every severity has an entry, even when its group is empty.
pub fn by_severity(issues: &[LintIssue]) -> Vec<(LintSeverity, Vec<&LintIssue>)> {
    let mut groups: Vec<(LintSeverity, Vec<&LintIssue>)> = LintSeverity::ALL
        .iter()
        .map(|&severity| (severity, Vec::new()))
        .collect();

    for issue in issues {
        groups[issue.severity.index()].1.push(issue);
    }

    groups
}

/// Count issues per severity, indexed in [`LintSeverity::ALL`] order.
pub fn counts(issues: &[LintIssue]) -> [usize; 5] {
    let mut counts = [0; 5];
    for issue in issues {
        counts[issue.severity.index()] += 1;
    }
    counts
}

/// Keep issues matching `id` (when given) and at least `min_severity`.
///
/// Document order is preserved.
pub fn filter<'a>(
    issues: &'a [LintIssue],
    id: Option<&str>,
    min_severity: LintSeverity,
) -> Vec<&'a LintIssue> {
    issues
        .iter()
        .filter(|issue| {
            issue.severity.meets(min_severity) && id.is_none_or(|wanted| issue.id == wanted)
        })
        .collect()
}

/// Build an issue from its start tag.
fn issue_from_tag(tag: &str) -> LintIssue {
    LintIssue {
        id: attr_text(tag, "id").unwrap_or_default(),
        severity: LintSeverity::from_name(attr_value(tag, "severity").unwrap_or("")),
        message: attr_text(tag, "message").unwrap_or_default(),
        category: attr_text(tag, "category").filter(|value| !value.is_empty()),
        priority: attr_value(tag, "priority").and_then(parse_number),
        file: None,
        line: None,
        column: None,
        explanation: None,
    }
}

/// Close the open issue, attaching any explanation text still being read.
fn finish_issue(
    issues: &mut Vec<LintIssue>,
    current: &mut Option<LintIssue>,
    explanation: &mut Option<String>,
) {
    let Some(mut issue) = current.take() else {
        explanation.take();
        return;
    };

    if issue.explanation.is_none() {
        issue.explanation = take_explanation(explanation);
    } else {
        explanation.take();
    }
    issues.push(issue);
}

/// Trimmed explanation text, or `None` when nothing was written.
fn take_explanation(explanation: &mut Option<String>) -> Option<String> {
    let text = explanation.take()?;
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

/// Parse an integer attribute, ignoring surrounding whitespace.
fn parse_number<T: std::str::FromStr>(value: &str) -> Option<T> {
    value.trim().parse().ok()
}

/// Element name at the start of a tag body.
fn tag_name(body: &str) -> &str {
    let body = body.trim_start();
    let end = body
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(body.len());
    &body[..end]
}

/// Decoded value of `wanted`, ignoring attribute order and quote style.
fn attr_text(tag: &str, wanted: &str) -> Option<String> {
    attr_value(tag, wanted).map(decode_entities)
}

/// Raw value of `wanted`, ignoring attribute order and quote style.
fn attr_value<'a>(tag: &'a str, wanted: &str) -> Option<&'a str> {
    let mut rest = tag.trim_start();
    // Skip the element name; it is not an attribute.
    let name_end = rest
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(rest.len());
    rest = &rest[name_end..];

    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with('/') {
            return None;
        }

        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '=' || c == '/')
            .unwrap_or(rest.len());
        if name_end == 0 {
            // Malformed attribute; step over one character.
            rest = &rest[1..];
            continue;
        }
        let name = &rest[..name_end];
        rest = rest[name_end..].trim_start();

        let mut value = None;
        if let Some(after_eq) = rest.strip_prefix('=') {
            rest = after_eq.trim_start();
            match rest.chars().next() {
                Some(quote @ ('"' | '\'')) => {
                    let after = &rest[quote.len_utf8()..];
                    let Some(end) = after.find(quote) else { return None };
                    value = Some(&after[..end]);
                    rest = &after[end + quote.len_utf8()..];
                }
                Some(_) => {
                    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                    value = Some(&rest[..end]);
                    rest = &rest[end..];
                }
                None => return None,
            }
        }

        if name == wanted {
            return value;
        }
    }
}

/// Decode the five XML entities and numeric character references.
///
/// Unknown entities are left exactly as written.
fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }

    let mut decoded = String::with_capacity(text.len());
    let mut rest = text;

    while let Some(start) = rest.find('&') {
        decoded.push_str(&rest[..start]);
        let after = &rest[start + 1..];

        let entity = after
            .find(';')
            .and_then(|end| decode_entity(&after[..end]).map(|ch| (ch, end)));
        match entity {
            Some((ch, end)) => {
                decoded.push(ch);
                rest = &after[end + 1..];
            }
            None => {
                decoded.push('&');
                rest = after;
            }
        }
    }

    decoded.push_str(rest);
    decoded
}

/// One entity name (without `&` and `;`) to its character.
fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "lt" => Some('<'),
        "gt" => Some('>'),
        "amp" => Some('&'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let number = entity.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)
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

    const REPORT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<issues format="6" by="lint 8.1.0" type="baseline" client="gradle">
    <issue
        id="GradleDependency"
        severity="Warning"
        message="A newer version of androidx.core:core-ktx than 1.12.0 is available"
        category="Correctness"
        priority="4"
        summary="Obsolete Gradle Dependency">
        <location
            file="C:\src\app\build.gradle.kts"
            line="42"
            column="5"/>
        <explanation>This detector looks for usages of libraries that have a newer version.</explanation>
    </issue>
    <issue id="HardcodedText" severity="Error" message="Hardcoded string &quot;Hello&quot;, should use @string resource" category="Internationalization" priority="5">
        <location file="res/layout/activity_main.xml" line="12" column="9"/>
    </issue>
    <issue id="UnusedResources" severity="Information" message="The resource R.id.unused appears to be unused" category="Performance" priority="3">
        <location file="res/values/ids.xml" line="7"/>
        <explanation>The resource appears to be unused.</explanation>
    </issue>
    <issue id="NewApi" severity="Fatal" message="Call requires API level 34 (current min is 24)" priority="8">
        <location file="MainActivity.kt" line="88" column="17"/>
    </issue>
</issues>"#;

    #[test]
    fn parses_a_realistic_report() {
        let issues = parse(REPORT);

        assert_eq!(issues.len(), 4);

        assert_eq!(issues[0].id, "GradleDependency");
        assert_eq!(issues[0].severity, LintSeverity::Warning);
        assert_eq!(issues[0].category.as_deref(), Some("Correctness"));
        assert_eq!(issues[0].priority, Some(4));
        assert_eq!(
            issues[0].file,
            Some(PathBuf::from(r"C:\src\app\build.gradle.kts"))
        );
        assert_eq!(issues[0].line, Some(42));
        assert_eq!(issues[0].column, Some(5));
        assert!(issues[0]
            .explanation
            .as_deref()
            .unwrap()
            .starts_with("This detector looks"));

        assert_eq!(issues[1].severity, LintSeverity::Error);
        assert_eq!(
            issues[1].message,
            r#"Hardcoded string "Hello", should use @string resource"#
        );
        assert_eq!(issues[1].line, Some(12));
        assert_eq!(issues[1].column, Some(9));

        assert_eq!(issues[2].severity, LintSeverity::Information);
        assert_eq!(issues[2].column, None);
        assert_eq!(
            issues[2].explanation.as_deref(),
            Some("The resource appears to be unused.")
        );

        assert_eq!(issues[3].severity, LintSeverity::Fatal);
        assert_eq!(issues[3].category, None);
        assert_eq!(issues[3].file, Some(PathBuf::from("MainActivity.kt")));
    }

    #[test]
    fn missing_location_leaves_position_empty() {
        let issues = parse(
            r#"<issues>
                <issue id="NoPlace" severity="Warning" message="no position">
                    <explanation>help text</explanation>
                </issue>
                <issue id="SelfClosed" severity="Error" message="also none"/>
            </issues>"#,
        );

        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].file, None);
        assert_eq!(issues[0].line, None);
        assert_eq!(issues[0].column, None);
        assert_eq!(issues[0].explanation.as_deref(), Some("help text"));
        assert_eq!(issues[1].file, None);
        assert_eq!(issues[1].explanation, None);
    }

    #[test]
    fn unknown_severity_falls_back_to_warning() {
        let issues = parse(
            r#"<issues>
                <issue id="Mystery" severity="Bogus" message="m"/>
                <issue id="Missing" message="m"/>
                <issue id="Lower" severity="error" message="m"/>
                <issue id="Info" severity="informational" message="m"/>
            </issues>"#,
        );

        assert_eq!(issues[0].severity, LintSeverity::Warning);
        assert_eq!(issues[1].severity, LintSeverity::Warning);
        assert_eq!(issues[2].severity, LintSeverity::Error);
        assert_eq!(issues[3].severity, LintSeverity::Information);
    }

    #[test]
    fn decodes_entities_in_attributes_and_explanation() {
        let issues = parse(
            r#"<issues>
                <issue id="Entity" severity="Error" message="Use &lt;string&gt; &amp; &#64; here" category="A &amp; B">
                    <location file="a&amp;b.xml" line="1"/>
                    <explanation>Text with &lt;b&gt;bold&lt;/b&gt; and &#x1F600;.</explanation>
                </issue>
            </issues>"#,
        );

        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].message, "Use <string> & @ here");
        assert_eq!(issues[0].category.as_deref(), Some("A & B"));
        assert_eq!(issues[0].file, Some(PathBuf::from("a&b.xml")));
        assert_eq!(
            issues[0].explanation.as_deref(),
            Some("Text with <b>bold</b> and \u{1F600}.")
        );
    }

    #[test]
    fn attribute_order_and_quote_style_do_not_matter() {
        let issues = parse(
            r#"<issues>
                <issue priority='2' message='m &amp; n' severity='Error' id='Order'>
                    <location column='7' line='9' file='a b.kt'/>
                </issue>
            </issues>"#,
        );

        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].id, "Order");
        assert_eq!(issues[0].severity, LintSeverity::Error);
        assert_eq!(issues[0].message, "m & n");
        assert_eq!(issues[0].priority, Some(2));
        assert_eq!(issues[0].file, Some(PathBuf::from("a b.kt")));
        assert_eq!(issues[0].line, Some(9));
        assert_eq!(issues[0].column, Some(7));
    }

    #[test]
    fn first_location_is_the_primary_one() {
        let issues = parse(
            r#"<issues>
                <issue id="TwoPlaces" severity="Error" message="m">
                    <location file="first.kt" line="1" column="2"/>
                    <location file="second.kt" line="10"/>
                </issue>
            </issues>"#,
        );

        assert_eq!(issues[0].file, Some(PathBuf::from("first.kt")));
        assert_eq!(issues[0].line, Some(1));
        assert_eq!(issues[0].column, Some(2));
    }

    #[test]
    fn empty_and_malformed_input_is_consumed_leniently() {
        assert!(parse("").is_empty());
        assert!(parse("plain text, no tags").is_empty());
        assert!(parse("<issues>").is_empty());
        assert!(parse("<issues></issues>").is_empty());
        assert!(parse("<not-a-report/>").is_empty());

        // Truncated mid-tag: the complete issue before the cut survives.
        let truncated = parse(
            r#"<issues>
                <issue id="A" severity="Error" message="m"/>
                <issue id="B" severity="Error" message="m"#,
        );
        assert_eq!(truncated.len(), 1);
        assert_eq!(truncated[0].id, "A");

        // Unclosed issue: still yielded at end of input.
        let unclosed = parse(
            r#"<issues><issue id="A" severity="Error" message="m"></issues>"#,
        );
        assert_eq!(unclosed.len(), 1);
        assert_eq!(unclosed[0].id, "A");

        // Malformed attributes: the readable ones still count.
        let malformed = parse(r#"<issues><issue severity="Error" message="m"/></issues>"#);
        assert_eq!(malformed.len(), 1);
        assert_eq!(malformed[0].id, "");
        assert_eq!(malformed[0].severity, LintSeverity::Error);

        // Invalid numbers are treated as absent.
        let bad_numbers = parse(
            r#"<issues><issue id="N" severity="Error" message="m" priority="300">
                <location file="x.kt" line="abc" column="-1"/>
            </issue></issues>"#,
        );
        assert_eq!(bad_numbers[0].priority, None);
        assert_eq!(bad_numbers[0].line, None);
        assert_eq!(bad_numbers[0].column, None);
    }

    #[test]
    fn filters_by_id_and_minimum_severity() {
        let issues = parse(
            r#"<issues>
                <issue id="F" severity="Fatal" message="f"/>
                <issue id="E" severity="Error" message="e"/>
                <issue id="W" severity="Warning" message="w"/>
                <issue id="I" severity="Information" message="i"/>
                <issue id="N" severity="Ignore" message="n"/>
            </issues>"#,
        );

        fn ids(kept: Vec<&LintIssue>) -> Vec<&str> {
            kept.iter().map(|issue| issue.id.as_str()).collect()
        }

        assert_eq!(
            ids(filter(&issues, None, LintSeverity::Warning)),
            ["F", "E", "W"]
        );
        assert_eq!(ids(filter(&issues, None, LintSeverity::Fatal)), ["F"]);
        assert_eq!(
            ids(filter(&issues, None, LintSeverity::Ignore)),
            ["F", "E", "W", "I", "N"]
        );
        assert_eq!(
            ids(filter(&issues, Some("W"), LintSeverity::Ignore)),
            ["W"]
        );
        assert!(filter(&issues, Some("W"), LintSeverity::Error).is_empty());
        assert!(filter(&issues, Some("missing"), LintSeverity::Fatal).is_empty());
    }

    #[test]
    fn counts_and_grouping_cover_every_severity() {
        let issues = parse(
            r#"<issues>
                <issue id="F" severity="Fatal" message="f"/>
                <issue id="E" severity="Error" message="e"/>
                <issue id="W" severity="Warning" message="w"/>
                <issue id="I" severity="Information" message="i"/>
                <issue id="N" severity="Ignore" message="n"/>
            </issues>"#,
        );

        assert_eq!(counts(&issues), [1, 1, 1, 1, 1]);

        let groups = by_severity(&issues);
        assert_eq!(groups.len(), 5);
        assert_eq!(groups[0].0, LintSeverity::Fatal);
        assert_eq!(groups[0].1[0].id, "F");
        assert_eq!(groups[2].0, LintSeverity::Warning);
        assert_eq!(groups[2].1[0].id, "W");
        assert_eq!(groups[4].0, LintSeverity::Ignore);
        assert_eq!(groups[4].1[0].id, "N");

        let empty: Vec<LintIssue> = Vec::new();
        assert_eq!(counts(&empty), [0; 5]);
        assert!(by_severity(&empty).iter().all(|(_, group)| group.is_empty()));
    }
}
