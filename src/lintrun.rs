//! Android Lint execution: parsing lint's text and XML reports.
//!
//! Lint emits findings in two machine-readable shapes - the plain-text log and
//! the XML report - and both are normalised into [`LintIssue`] here so callers
//! can group, count and render findings without caring which format the lint
//! run produced.

use std::collections::HashMap;

/// One lint finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintIssue {
    pub id: String,
    /// Normalised severity: `"error"`, `"warning"` or `"info"`.
    pub severity: String,
    /// File the finding points at, or empty for project-wide checks.
    pub path: String,
    /// 1-based line number, or 0 when lint reported no location.
    pub line: usize,
    pub message: String,
}

/// Parse lint's plain-text output.
///
/// A finding is one unindented line shaped like
/// `path:line: Severity: message [IssueId]`; project-wide checks omit the
/// `path:line:` prefix. Lint indents the source excerpt below each finding, so
/// indented lines are continuations and are skipped.
pub fn parse_text(text: &str) -> Vec<LintIssue> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .filter(|line| !line.starts_with(' ') && !line.starts_with('\t'))
        .filter_map(parse_text_line)
        .collect()
}

/// Parse one unindented text line, if it is a finding.
fn parse_text_line(line: &str) -> Option<LintIssue> {
    let line = line.trim_end();
    // The id is the trailing bracket group; summary lines have none.
    let id_start = line.rfind('[')?;
    if !line.ends_with(']') || id_start + 1 >= line.len() {
        return None;
    }
    let id = &line[id_start + 1..line.len() - 1];
    if id.is_empty() || id.contains('[') || id.contains(']') {
        return None;
    }
    let head = line[..id_start].trim_end();

    // Split on ": " so a Windows drive letter ("C:\...") stays part of the path.
    let mut offset = 0;
    for part in head.split(": ") {
        if let Some(severity) = severity_label(part) {
            let location = head[..offset].trim_end();
            let location = location.strip_suffix(':').unwrap_or(location);
            let tail = &head[offset + part.len()..];
            let message = tail.strip_prefix(": ").unwrap_or(tail).trim().to_string();
            let (path, line_number) = split_location(location);
            return Some(LintIssue {
                id: id.to_string(),
                severity: severity.to_string(),
                path,
                line: line_number,
                message,
            });
        }
        offset += part.len() + ": ".len();
    }
    None
}

/// Split `path:line` into its parts.
///
/// Lint uses no path and line 0 for project-wide checks, so an empty location
/// stays `("", 0)`.
fn split_location(location: &str) -> (String, usize) {
    match location.rsplit_once(':') {
        Some((path, number)) if !path.is_empty() => match number.trim().parse::<usize>() {
            Ok(line) => (path.trim().to_string(), line),
            // Why: keep the path even when lint printed something unexpected.
            Err(_) => (location.trim().to_string(), 0),
        },
        _ => (String::new(), 0),
    }
}

/// Map the severity word lint prints in text output to the port's buckets.
fn severity_label(part: &str) -> Option<&'static str> {
    if part.eq_ignore_ascii_case("error") || part.eq_ignore_ascii_case("fatal") {
        Some("error")
    } else if part.eq_ignore_ascii_case("warning") {
        Some("warning")
    } else if part.eq_ignore_ascii_case("information") || part.eq_ignore_ascii_case("info") {
        Some("info")
    } else {
        None
    }
}

/// Normalise the `severity` attribute of an XML issue.
///
/// Lint can emit Fatal/Error/Warning/Information/Ignore; the port keeps three
/// buckets, with fatal treated as an error and anything unknown as info.
fn severity_name(raw: &str) -> &'static str {
    if raw.eq_ignore_ascii_case("fatal") || raw.eq_ignore_ascii_case("error") {
        "error"
    } else if raw.eq_ignore_ascii_case("warning") {
        "warning"
    } else {
        "info"
    }
}

/// Parse lint's XML report.
///
/// Only the first `<location>` of an issue is kept: lint may list several
/// places for one finding, but the port shows one row per issue.
pub fn parse_xml(xml: &str) -> Vec<LintIssue> {
    let mut issues = Vec::new();
    let mut rest = xml;
    while let Some(start) = find_element(rest, "issue") {
        let element = &rest[start..];
        let tag_end = match element.find('>') {
            Some(end) => end,
            None => break,
        };
        let tag = &element["<issue".len()..tag_end];
        let attrs = parse_attrs(tag);
        let self_closing = tag.trim_end().ends_with('/');
        let after_tag = &element[tag_end + 1..];
        let (body, next) = if self_closing {
            ("", after_tag)
        } else if let Some(end) = after_tag.find("</issue>") {
            (&after_tag[..end], &after_tag[end + "</issue>".len()..])
        } else {
            // Malformed report: treat the remainder as the body and stop.
            (after_tag, "")
        };

        let mut path = String::new();
        let mut line: usize = 0;
        if let Some(location_start) = find_element(body, "location") {
            let location = &body[location_start..];
            if let Some(location_end) = location.find('>') {
                let location_attrs = parse_attrs(&location["<location".len()..location_end]);
                path = decode_entities(&attr_value(&location_attrs, "file").unwrap_or_default());
                line = attr_value(&location_attrs, "line")
                    .and_then(|value| value.trim().parse().ok())
                    .unwrap_or(0);
            }
        }

        issues.push(LintIssue {
            id: attr_value(&attrs, "id").unwrap_or_default(),
            severity: severity_name(&attr_value(&attrs, "severity").unwrap_or_default())
                .to_string(),
            path,
            line,
            message: decode_entities(&attr_value(&attrs, "message").unwrap_or_default()),
        });
        rest = next;
    }
    issues
}

/// Find `<name` only where the element name ends cleanly, so `<issues>` does
/// not match `<issue`.
fn find_element(haystack: &str, name: &str) -> Option<usize> {
    let needle = format!("<{name}");
    let mut from = 0;
    while let Some(relative) = haystack[from..].find(&needle) {
        let index = from + relative;
        let after = haystack[index + needle.len()..].chars().next();
        if matches!(
            after,
            Some(' ') | Some('\t') | Some('\r') | Some('\n') | Some('>') | Some('/')
        ) {
            return Some(index);
        }
        from = index + needle.len();
    }
    None
}

/// Parse the attributes inside an opening tag into name/value pairs.
fn parse_attrs(tag: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let mut index = 0;
    while index < tag.len() {
        // Skip spaces and the slash that closes a self-closing tag.
        while index < tag.len()
            && (tag.as_bytes()[index].is_ascii_whitespace() || tag.as_bytes()[index] == b'/')
        {
            index += 1;
        }
        let name_start = index;
        while index < tag.len() {
            let byte = tag.as_bytes()[index];
            if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':' | b'.') {
                index += 1;
            } else {
                break;
            }
        }
        if name_start == index {
            // Why: an unexpected byte would otherwise spin here forever.
            break;
        }
        let name = &tag[name_start..index];
        while index < tag.len() && tag.as_bytes()[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= tag.len() || tag.as_bytes()[index] != b'=' {
            continue;
        }
        index += 1;
        while index < tag.len() && tag.as_bytes()[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= tag.len() {
            break;
        }
        let quote = tag.as_bytes()[index];
        if quote != b'"' && quote != b'\'' {
            continue;
        }
        index += 1;
        let value_start = index;
        while index < tag.len() && tag.as_bytes()[index] != quote {
            index += 1;
        }
        let value = &tag[value_start..index];
        if index < tag.len() {
            index += 1;
        }
        attrs.push((name.to_string(), value.to_string()));
    }
    attrs
}

/// Look up one attribute by name.
fn attr_value(attrs: &[(String, String)], name: &str) -> Option<String> {
    attrs
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.clone())
}

/// Decode the XML entities lint can put into attribute values.
fn decode_entities(value: &str) -> String {
    let mut decoded = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(amp) = rest.find('&') {
        decoded.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let semi = match after.find(';') {
            Some(index) => index,
            None => {
                // Why: a bare ampersand is legal text, keep it and move on.
                decoded.push('&');
                rest = after;
                continue;
            }
        };
        let entity = &after[..semi];
        let replacement = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity.strip_prefix('#').and_then(|number| {
                let code = if let Some(hex) = number
                    .strip_prefix('x')
                    .or_else(|| number.strip_prefix('X'))
                {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    number.parse::<u32>().ok()
                };
                code.and_then(char::from_u32)
            }),
        };
        match replacement {
            Some(character) => decoded.push(character),
            None => {
                // Unknown entity: preserve it verbatim.
                decoded.push('&');
                decoded.push_str(entity);
                decoded.push(';');
            }
        }
        rest = &after[semi + 1..];
    }
    decoded.push_str(rest);
    decoded
}

/// Group issues by severity, most severe first. Empty groups are dropped.
pub fn by_severity(issues: &[LintIssue]) -> Vec<(String, Vec<&LintIssue>)> {
    const GROUPS: [(&str, &str); 3] = [
        ("error", "Error"),
        ("warning", "Warning"),
        ("info", "Information"),
    ];
    let mut grouped = Vec::new();
    for (severity, label) in GROUPS {
        let bucket: Vec<&LintIssue> = issues
            .iter()
            .filter(|issue| issue.severity.eq_ignore_ascii_case(severity))
            .collect();
        if !bucket.is_empty() {
            grouped.push((label.to_string(), bucket));
        }
    }
    grouped
}

/// Unique issue ids, sorted.
pub fn ids(issues: &[LintIssue]) -> Vec<String> {
    let mut ids: Vec<String> = issues.iter().map(|issue| issue.id.clone()).collect();
    ids.sort();
    ids.dedup();
    ids
}

/// Issue counts per id, highest count first and ties broken by id.
pub fn counts_by_id(issues: &[LintIssue]) -> Vec<(String, usize)> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for issue in issues {
        *counts.entry(issue.id.as_str()).or_insert(0) += 1;
    }
    let mut counts: Vec<(String, usize)> = counts
        .into_iter()
        .map(|(id, count)| (id.to_string(), count))
        .collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    counts
}

/// One-line summary shaped like `12 issue(s): 3 error, 8 warning, 1 info`.
pub fn summary(issues: &[LintIssue]) -> String {
    let count = |severity: &str| {
        issues
            .iter()
            .filter(|issue| issue.severity.eq_ignore_ascii_case(severity))
            .count()
    };
    format!(
        "{} issue(s): {} error, {} warning, {} info",
        issues.len(),
        count("error"),
        count("warning"),
        count("info")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(id: &str, severity: &str) -> LintIssue {
        LintIssue {
            id: id.to_string(),
            severity: severity.to_string(),
            path: String::new(),
            line: 0,
            message: String::new(),
        }
    }

    #[test]
    fn parses_text_with_path_and_id() {
        let issues =
            parse_text("app/src/main/res/layout/a.xml:12: Error: Hardcoded text [HardcodedText]\n");
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].id, "HardcodedText");
        assert_eq!(issues[0].severity, "error");
        assert_eq!(issues[0].path, "app/src/main/res/layout/a.xml");
        assert_eq!(issues[0].line, 12);
        assert_eq!(issues[0].message, "Hardcoded text");
    }

    #[test]
    fn parses_text_without_path() {
        let issues = parse_text("Warning: Unused resource [UnusedResources]\n");
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].id, "UnusedResources");
        assert_eq!(issues[0].severity, "warning");
        assert_eq!(issues[0].path, "");
        assert_eq!(issues[0].line, 0);
    }

    #[test]
    fn ignores_indented_and_summary_lines() {
        let text = concat!(
            "app/a.xml:3: Warning: Hardcoded text [HardcodedText]\n",
            "    <TextView android:text=\"Hi\"/>\n",
            "1 errors, 1 warnings\n",
        );
        let issues = parse_text(text);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].line, 3);
    }

    #[test]
    fn parses_xml_report() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<issues format="6" by="lint 8.0">
  <issue id="HardcodedText" severity="Error" message="Hardcoded text &quot;Hi&quot;" category="Correctness">
    <location file="app/src/main/res/layout/a.xml" line="12" column="5"/>
  </issue>
</issues>"#;
        let issues = parse_xml(xml);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].id, "HardcodedText");
        assert_eq!(issues[0].severity, "error");
        assert_eq!(issues[0].path, "app/src/main/res/layout/a.xml");
        assert_eq!(issues[0].line, 12);
        assert_eq!(issues[0].message, "Hardcoded text \"Hi\"");
    }

    #[test]
    fn maps_severities_to_three_buckets() {
        let xml = r#"<issues>
            <issue id="A" severity="Fatal" message="fatal"><location file="a.kt" line="1"/></issue>
            <issue id="B" severity="Error" message="error"><location file="b.kt" line="2"/></issue>
            <issue id="C" severity="Warning" message="warning"><location file="c.kt" line="3"/></issue>
            <issue id="D" severity="Information" message="info"><location file="d.kt" line="4"/></issue>
        </issues>"#;
        let parsed = parse_xml(xml);
        let severities: Vec<&str> = parsed.iter().map(|issue| issue.severity.as_str()).collect();
        assert_eq!(severities, vec!["error", "error", "warning", "info"]);
        assert_eq!(
            parse_text("Information: Something [SomeId]")[0].severity,
            "info"
        );
    }

    #[test]
    fn groups_by_severity_in_order() {
        let issues = vec![
            issue("W", "warning"),
            issue("I", "info"),
            issue("E", "error"),
            issue("E2", "error"),
        ];
        let groups = by_severity(&issues);
        let labels: Vec<&str> = groups.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels, vec!["Error", "Warning", "Information"]);
        assert_eq!(groups[0].1.len(), 2);
        let ids: Vec<&str> = groups[0].1.iter().map(|issue| issue.id.as_str()).collect();
        assert_eq!(ids, vec!["E", "E2"]);
    }

    #[test]
    fn ids_are_unique_and_sorted() {
        let issues = vec![
            issue("B", "error"),
            issue("A", "warning"),
            issue("B", "info"),
        ];
        assert_eq!(ids(&issues), vec!["A".to_string(), "B".to_string()]);
    }

    #[test]
    fn counts_sort_by_count_then_id() {
        let issues = vec![
            issue("B", "error"),
            issue("A", "warning"),
            issue("B", "info"),
            issue("C", "error"),
            issue("A", "error"),
            issue("B", "warning"),
        ];
        assert_eq!(
            counts_by_id(&issues),
            vec![
                ("B".to_string(), 3),
                ("A".to_string(), 2),
                ("C".to_string(), 1),
            ]
        );
    }

    #[test]
    fn summarizes_issue_counts() {
        let mut issues = Vec::new();
        for _ in 0..3 {
            issues.push(issue("E", "error"));
        }
        for _ in 0..8 {
            issues.push(issue("W", "warning"));
        }
        issues.push(issue("I", "info"));
        assert_eq!(summary(&issues), "12 issue(s): 3 error, 8 warning, 1 info");
    }

    #[test]
    fn empty_inputs_produce_empty_results() {
        assert!(parse_text("").is_empty());
        assert!(parse_xml("").is_empty());
        assert!(by_severity(&[]).is_empty());
        assert!(ids(&[]).is_empty());
        assert!(counts_by_id(&[]).is_empty());
        assert_eq!(summary(&[]), "0 issue(s): 0 error, 0 warning, 0 info");
    }
}
