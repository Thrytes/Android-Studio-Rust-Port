//! Export inspection findings as machine-readable reports.
//!
//! The Problems view serves a human, but findings also leave the IDE: a CI job
//! archives them, a review bot reads them, a bug report attaches them. JSON
//! keeps every field for our own tools; SARIF is what static-analysis viewers
//! understand. Both writers preserve the path, rule id and severity verbatim
//! so a finding can be traced back to the file and rule that produced it.

/// One inspection finding, already resolved to a file and a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// File the finding points at, as reported by the inspection.
    pub path: String,
    /// 1-based line number inside `path`.
    pub line: usize,
    /// Inspection rule id, e.g. `HardcodedText`.
    pub id: String,
    /// Severity label: `error`, `warning`, `info` (others stay verbatim).
    pub severity: String,
    /// Human-readable explanation shown in the report.
    pub message: String,
}

/// Escape text for a JSON string literal.
///
/// Control characters are escaped numerically because a raw newline inside a
/// string would make the report unparsable for every consumer.
fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other if other < ' ' => out.push_str(&format!("\\u{:04x}", other as u32)),
            other => out.push(other),
        }
    }
    out
}

/// Render one finding as an indented JSON object.
fn json_object(finding: &Finding) -> String {
    format!(
        "  {{\n    \"path\": \"{}\",\n    \"line\": {},\n    \"id\": \"{}\",\n    \"severity\": \"{}\",\n    \"message\": \"{}\"\n  }}",
        json_escape(&finding.path),
        finding.line,
        json_escape(&finding.id),
        json_escape(&finding.severity),
        json_escape(&finding.message)
    )
}

/// Render findings as a JSON array with two-space indentation.
///
/// The shape is stable (one object per finding, keys in declaration order) so
/// [`roundtrip_json`] can read it back without a full JSON parser.
pub fn to_json(findings: &[Finding]) -> String {
    if findings.is_empty() {
        return String::from("[]");
    }
    let objects: Vec<String> = findings.iter().map(json_object).collect();
    format!("[\n{}\n]", objects.join(",\n"))
}

/// Map a severity to its SARIF result level.
///
/// SARIF has a fixed vocabulary; unknown severities become `none` instead of
/// being dropped or promoted to `error`.
pub fn level(severity: &str) -> &'static str {
    match severity {
        "error" => "error",
        "warning" => "warning",
        "info" => "note",
        _ => "none",
    }
}

/// Render one finding as a SARIF result object.
fn sarif_result(finding: &Finding) -> String {
    format!(
        "{{\"ruleId\":\"{}\",\"level\":\"{}\",\"message\":{{\"text\":\"{}\"}},\"locations\":[{{\"physicalLocation\":{{\"artifactLocation\":{{\"uri\":\"{}\"}},\"region\":{{\"startLine\":{}}}}}}}]}}",
        json_escape(&finding.id),
        level(&finding.severity),
        json_escape(&finding.message),
        json_escape(&finding.path),
        finding.line
    )
}

/// Render findings as a minimal SARIF 2.1.0 log.
///
/// Only the fields a viewer needs to list a result are emitted: the tool name,
/// the rule id, the level, the message and the file/line location. Keeping the
/// skeleton small avoids claiming data we do not have.
pub fn to_sarif(findings: &[Finding]) -> String {
    let results: Vec<String> = findings.iter().map(sarif_result).collect();
    format!(
        "{{\"version\":\"2.1.0\",\"runs\":[{{\"tool\":{{\"driver\":{{\"name\":\"Rust Studio\"}}}},\"results\":[{}]}}]}}",
        results.join(",")
    )
}

/// Export findings in the named format.
///
/// An unknown format is an error, not a silent fallback: a caller that asked
/// for `sarif` and received JSON would feed the wrong parser downstream.
pub fn export(findings: &[Finding], format: &str) -> Result<String, String> {
    match format {
        "json" => Ok(to_json(findings)),
        "sarif" => Ok(to_sarif(findings)),
        other => Err(format!("unknown export format: {other}")),
    }
}

/// Skip ASCII whitespace from `index`.
fn skip_space(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    index
}

/// Read one JSON string literal starting at `start`.
///
/// Only the escapes [`json_escape`] can produce are understood (plus the
/// common short forms), because this parser reads back our own reports, not
/// arbitrary JSON. Returns the decoded text and the index past the closing
/// quote.
fn read_string(text: &str, start: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut out = String::new();
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => return Some((out, index + 1)),
            b'\\' => {
                let escaped = *bytes.get(index + 1)?;
                index += 2;
                match escaped {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000c}'),
                    b'u' => {
                        let hex = text.get(index..index + 4)?;
                        let code = u32::from_str_radix(hex, 16).ok()?;
                        out.push(char::from_u32(code)?);
                        index += 4;
                    }
                    _ => return None,
                }
            }
            _ => {
                // Copy whole characters: `"` and `\` are ASCII, so scanning
                // by byte never splits a multi-byte character.
                let ch = text[index..].chars().next()?;
                out.push(ch);
                index += ch.len_utf8();
            }
        }
    }
    None
}

/// Find the next `"key": value` pair at or after `from`.
///
/// String values are decoded; other values are returned as raw text. Returns
/// the key, the value and the index just past the value.
fn next_pair(text: &str, from: usize) -> Option<(String, String, usize)> {
    let bytes = text.as_bytes();
    let mut index = from;
    while index < bytes.len() {
        if bytes[index] != b'"' {
            index += 1;
            continue;
        }
        let (key, after_key) = read_string(text, index)?;
        let mut cursor = skip_space(bytes, after_key);
        if bytes.get(cursor) != Some(&b':') {
            // A value string, not a key: keep scanning after it.
            index = after_key;
            continue;
        }
        cursor = skip_space(bytes, cursor + 1);
        if bytes.get(cursor) == Some(&b'"') {
            let (value, after_value) = read_string(text, cursor)?;
            return Some((key, value, after_value));
        }
        let start = cursor;
        while cursor < bytes.len()
            && !matches!(bytes[cursor], b',' | b'}' | b']')
            && !bytes[cursor].is_ascii_whitespace()
        {
            cursor += 1;
        }
        return Some((key, text[start..cursor].to_string(), cursor));
    }
    None
}

/// Parse the JSON produced by [`to_json`] back into findings.
///
/// The scanner is key-driven: `path` opens a finding and `message` completes
/// it, matching the order [`to_json`] writes. A truncated report therefore
/// drops its incomplete tail instead of returning a half-filled finding.
pub fn roundtrip_json(text: &str) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut current: Option<Finding> = None;
    let mut cursor = 0;
    while let Some((key, value, next)) = next_pair(text, cursor) {
        cursor = next;
        match key.as_str() {
            "path" => {
                current = Some(Finding {
                    path: value,
                    line: 0,
                    id: String::new(),
                    severity: String::new(),
                    message: String::new(),
                });
            }
            "line" => {
                if let Some(finding) = current.as_mut() {
                    finding.line = value.parse().unwrap_or(0);
                }
            }
            "id" => {
                if let Some(finding) = current.as_mut() {
                    finding.id = value;
                }
            }
            "severity" => {
                if let Some(finding) = current.as_mut() {
                    finding.severity = value;
                }
            }
            "message" => {
                if let Some(mut finding) = current.take() {
                    finding.message = value;
                    findings.push(finding);
                }
            }
            _ => {}
        }
    }
    findings
}

/// One-line severity count for a status bar or report header.
///
/// The total is the raw finding count, so a severity outside the three named
/// buckets is still visible in the total even though it has no own bucket.
pub fn summary(findings: &[Finding]) -> String {
    let count = |severity: &str| {
        findings
            .iter()
            .filter(|finding| finding.severity == severity)
            .count()
    };
    format!(
        "{} finding(s): {} error, {} warning, {} info",
        findings.len(),
        count("error"),
        count("warning"),
        count("info")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(path: &str, line: usize, id: &str, severity: &str, message: &str) -> Finding {
        Finding {
            path: String::from(path),
            line,
            id: String::from(id),
            severity: String::from(severity),
            message: String::from(message),
        }
    }

    fn sample() -> Vec<Finding> {
        vec![
            finding(
                "app/src/MainActivity.kt",
                12,
                "HardcodedText",
                "warning",
                "Hardcoded string \"Hello\"",
            ),
            finding(
                "app/src/MainActivity.kt",
                40,
                "UnusedResources",
                "warning",
                "Unused resource",
            ),
            finding(
                "app/src/Sync.kt",
                7,
                "NewApi",
                "error",
                "Call requires API 33",
            ),
            finding(
                "app/src/Theme.kt",
                3,
                "ObsoleteSdkInt",
                "warning",
                "Obsolete check",
            ),
            finding(
                "app/res/values/strings.xml",
                1,
                "TypographyQuotes",
                "info",
                "Use typographic quotes",
            ),
        ]
    }

    #[test]
    fn json_writes_fields_and_escapes() {
        let text = to_json(&[finding(
            "app\\src\\Main.kt",
            12,
            "HardcodedText",
            "warning",
            "Say \"hi\"\nnow",
        )]);
        assert!(text.contains("\"path\": \"app\\\\src\\\\Main.kt\""));
        assert!(text.contains("\"line\": 12"));
        assert!(text.contains("\"id\": \"HardcodedText\""));
        assert!(text.contains("\"severity\": \"warning\""));
        assert!(text.contains("\"message\": \"Say \\\"hi\\\"\\nnow\""));
    }

    #[test]
    fn json_uses_two_space_indent() {
        let text = to_json(&[finding("A.kt", 1, "Id", "info", "m")]);
        let expected = "[\n  {\n    \"path\": \"A.kt\",\n    \"line\": 1,\n    \"id\": \"Id\",\n    \"severity\": \"info\",\n    \"message\": \"m\"\n  }\n]";
        assert_eq!(text, expected);
    }

    #[test]
    fn empty_json_is_empty_array() {
        assert_eq!(to_json(&[]), "[]");
    }

    #[test]
    fn sarif_has_version_and_results() {
        let text = to_sarif(&sample());
        assert!(text.starts_with("{\"version\":\"2.1.0\",\"runs\":["));
        assert!(text.contains("\"tool\":{\"driver\":{\"name\":\"Rust Studio\"}}"));
        assert!(text.contains("\"ruleId\":\"NewApi\""));
        assert!(text.contains("\"level\":\"error\""));
        assert!(text.contains("\"uri\":\"app/src/Sync.kt\""));
        assert!(text.contains("\"startLine\":7"));
        assert_eq!(text.matches("\"ruleId\"").count(), 5);
    }

    #[test]
    fn sarif_writes_the_full_skeleton() {
        let text = to_sarif(&[finding("A.kt", 7, "NewApi", "error", "Call")]);
        let expected = concat!(
            r#"{"version":"2.1.0","runs":[{"tool":{"driver":{"name":"Rust Studio"}},"results":["#,
            r#"{"ruleId":"NewApi","level":"error","message":{"text":"Call"},"locations":"#,
            r#"[{"physicalLocation":{"artifactLocation":{"uri":"A.kt"},"region":{"startLine":7}}}]}"#,
            r#"]}]}"#
        );
        assert_eq!(text, expected);
    }

    #[test]
    fn sarif_without_findings_has_empty_results() {
        assert!(to_sarif(&[]).contains("\"results\":[]"));
    }

    #[test]
    fn export_selects_the_format() {
        let findings = sample();
        assert_eq!(export(&findings, "json"), Ok(to_json(&findings)));
        assert_eq!(export(&findings, "sarif"), Ok(to_sarif(&findings)));
    }

    #[test]
    fn export_rejects_unknown_format() {
        assert!(export(&sample(), "xml").is_err());
        assert!(export(&[], "").is_err());
    }

    #[test]
    fn roundtrip_returns_the_original_findings() {
        let findings = sample();
        assert_eq!(roundtrip_json(&to_json(&findings)), findings);
        assert!(roundtrip_json("[]").is_empty());
    }

    #[test]
    fn roundtrip_restores_escaped_text() {
        let findings = vec![finding("a\"b\\c.kt", 4, "Id", "error", "line\nbreak\ttab")];
        assert_eq!(roundtrip_json(&to_json(&findings)), findings);
    }

    #[test]
    fn level_maps_severities() {
        assert_eq!(level("error"), "error");
        assert_eq!(level("warning"), "warning");
        assert_eq!(level("info"), "note");
        assert_eq!(level("fatal"), "none");
        assert_eq!(level(""), "none");
    }

    #[test]
    fn summary_counts_severities() {
        assert_eq!(
            summary(&sample()),
            "5 finding(s): 1 error, 3 warning, 1 info"
        );
        assert_eq!(summary(&[]), "0 finding(s): 0 error, 0 warning, 0 info");
    }
}
