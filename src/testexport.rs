//! Test result export for reports that outlive the IDE session.
//!
//! Results are visible in the test tool window, but a report is often needed
//! after the session is gone: attached to a bug, uploaded to CI or read by a
//! reviewer who will not run the tests again. This module renders a run as
//! JUnit XML (understood by CI dashboards) or Markdown (readable in a review),
//! and summarizes the outcomes for a status line.
//!
//! Cases are `(class, method, outcome, duration_ms)` tuples. Outcomes are
//! compared case-insensitively so `Failed` from one test framework and
//! `failed` from another land in the same bucket.

/// Where and how an export should be produced.
///
/// Filled from a small `key=value` text form (see [`parse_options`]) so a run
/// configuration or command line can carry export settings without a parser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportOptions {
    /// Report format: `junit` or `markdown`.
    pub format: String,
    /// Whether passing cases are written to the report.
    pub include_passed: bool,
    /// Destination file for the report.
    pub path: String,
}

/// Parse export options from `key=value` pairs.
///
/// Pairs are separated by `;` or newlines, so the same text works as a single
/// command-line argument or as a small settings block. Unknown keys and
/// malformed values are ignored: exporting with defaults is better than not
/// exporting at all.
pub fn parse_options(text: &str) -> ExportOptions {
    let mut options = ExportOptions {
        format: String::from("junit"),
        include_passed: true,
        path: String::from("test-report.xml"),
    };
    for pair in text.split(|ch: char| ch == ';' || ch == '\n' || ch == '\r') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        if key.is_empty() || value.is_empty() {
            continue;
        }
        match key.to_ascii_lowercase().as_str() {
            "format" => options.format = value.to_ascii_lowercase(),
            "passed" | "include_passed" => {
                if let Some(flag) = parse_bool(value) {
                    options.include_passed = flag;
                }
            }
            "path" => options.path = String::from(value),
            _ => {}
        }
    }
    options
}

/// Parse the boolean spellings accepted in option text.
///
/// Returns `None` for anything else so the caller keeps its default instead of
/// guessing what an unknown word meant.
fn parse_bool(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Escape the five characters that are special in XML text and attributes.
///
/// `'` becomes `&#39;` rather than `&apos;` because the numeric reference is
/// also understood by older XML consumers.
pub fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// Compare an outcome case-insensitively: `Failed`, `FAILED` and `failed`
/// all count the same.
fn is_outcome(outcome: &str, expected: &str) -> bool {
    outcome.eq_ignore_ascii_case(expected)
}

/// Render milliseconds as JUnit seconds with two decimals: `120` -> `0.12`.
///
/// JUnit `time` attributes are seconds. Integer hundredths avoid platform
/// differences in float formatting; rounding to the nearest hundredth matches
/// what CI dashboards display. Saturating math keeps an absurd duration from
/// panicking in debug builds.
fn seconds(ms: u64) -> String {
    let hundredths = ms.saturating_add(5) / 10;
    format!("{}.{:02}", hundredths / 100, hundredths % 100)
}

/// Render a run as JUnit XML.
///
/// The header counts failures and skipped cases over the whole run. Each
/// testcase carries the class and method as attributes and its duration in
/// seconds; failed and skipped cases get the child element CI tools look for.
/// The document always ends with a newline so it can be concatenated safely.
pub fn junit_xml(run_name: &str, cases: &[(String, String, String, u64)]) -> String {
    let (_, failures, skipped) = totals(cases);
    let mut out = String::new();
    out.push_str(&format!(
        "<testsuite name=\"{}\" tests=\"{}\" failures=\"{failures}\" skipped=\"{skipped}\">\n",
        xml_escape(run_name),
        cases.len()
    ));
    for (class, method, outcome, duration_ms) in cases {
        let attributes = format!(
            "classname=\"{}\" name=\"{}\" time=\"{}\"",
            xml_escape(class),
            xml_escape(method),
            seconds(*duration_ms)
        );
        if is_outcome(outcome, "failed") {
            out.push_str(&format!(
                "  <testcase {attributes}>\n    <failure message=\"failed\"/>\n  </testcase>\n"
            ));
        } else if is_outcome(outcome, "skipped") {
            out.push_str(&format!(
                "  <testcase {attributes}>\n    <skipped/>\n  </testcase>\n"
            ));
        } else {
            out.push_str(&format!("  <testcase {attributes}/>\n"));
        }
    }
    out.push_str("</testsuite>\n");
    out
}

/// Make text safe inside one Markdown table cell.
///
/// A raw `|` would split the cell and a newline would end the row, so both are
/// rewritten instead of corrupting the table.
fn markdown_cell(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '|' => out.push_str("\\|"),
            '\n' | '\r' => out.push(' '),
            other => out.push(other),
        }
    }
    out
}

/// Render cases as a Markdown table with durations in milliseconds.
///
/// Markdown is the format for pasting into a review or issue, so the time
/// column stays in the unit test runners report rather than JUnit seconds.
pub fn markdown(cases: &[(String, String, String, u64)]) -> String {
    let mut out = String::from("| Class | Test | Outcome | Time |\n| --- | --- | --- | --- |\n");
    for (class, method, outcome, duration_ms) in cases {
        out.push_str(&format!(
            "| {} | {} | {} | {} ms |\n",
            markdown_cell(class),
            markdown_cell(method),
            markdown_cell(outcome),
            duration_ms
        ));
    }
    out
}

/// Render the report selected by `options`.
///
/// Passed cases are dropped when `include_passed` is false, which keeps a
/// long green run readable. An unknown format falls back to JUnit because
/// every CI consumer understands it, and a typo in `format` should not lose
/// the report.
pub fn export(
    options: &ExportOptions,
    run_name: &str,
    cases: &[(String, String, String, u64)],
) -> String {
    let included: Vec<_> = cases
        .iter()
        .filter(|case| options.include_passed || !is_outcome(&case.2, "passed"))
        .cloned()
        .collect();
    if options.format.eq_ignore_ascii_case("markdown") {
        markdown(&included)
    } else {
        junit_xml(run_name, &included)
    }
}

/// One-line outcome count: `12 case(s): 10 passed, 1 failed, 1 skipped`.
///
/// Unknown outcomes still count toward the total, so the numbers never hide a
/// case the runner reported.
pub fn summary(cases: &[(String, String, String, u64)]) -> String {
    let (passed, failed, skipped) = totals(cases);
    format!(
        "{} case(s): {passed} passed, {failed} failed, {skipped} skipped",
        cases.len()
    )
}

/// Passed, failed and skipped counts. Unknown outcomes count only in the total.
pub fn totals(cases: &[(String, String, String, u64)]) -> (usize, usize, usize) {
    let count = |expected: &str| {
        cases
            .iter()
            .filter(|case| is_outcome(&case.2, expected))
            .count()
    };
    (count("passed"), count("failed"), count("skipped"))
}

/// Render the report and hand it to `save`, returning the written path.
///
/// The module stays free of file IO: the caller passes a writer (a real file
/// in the IDE, a temporary buffer in a test). An empty path is refused before
/// anything is rendered, because the report could not be reopened.
pub fn export_to(
    options: &ExportOptions,
    run_name: &str,
    cases: &[(String, String, String, u64)],
    mut save: impl FnMut(&str, &str) -> Result<(), String>,
) -> Result<String, String> {
    if options.path.trim().is_empty() {
        return Err("export path is empty".to_string());
    }
    let report = export(options, run_name, cases);
    save(&options.path, &report)?;
    Ok(options.path.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(class: &str, method: &str, outcome: &str, ms: u64) -> (String, String, String, u64) {
        (
            String::from(class),
            String::from(method),
            String::from(outcome),
            ms,
        )
    }

    fn sample() -> Vec<(String, String, String, u64)> {
        vec![
            case(
                "com.example.LoginTest",
                "acceptsValidPassword",
                "passed",
                120,
            ),
            case(
                "com.example.LoginTest",
                "rejectsEmptyPassword",
                "failed",
                1234,
            ),
            case("com.example.SyncTest", "skipsWithoutNetwork", "skipped", 5),
        ]
    }

    #[test]
    fn parses_all_options() {
        let options = parse_options("format = junit; passed = false; path = build/report.xml");
        assert_eq!(options.format, "junit");
        assert!(!options.include_passed);
        assert_eq!(options.path, "build/report.xml");
    }

    #[test]
    fn defaults_when_text_is_empty() {
        let options = parse_options("");
        assert_eq!(options.format, "junit");
        assert!(options.include_passed);
        assert_eq!(options.path, "test-report.xml");
    }

    #[test]
    fn partial_options_keep_defaults_and_accept_newlines() {
        let options = parse_options("format=markdown\nunknown=value\npassed=maybe");
        assert_eq!(options.format, "markdown");
        assert!(options.include_passed);
        assert_eq!(options.path, "test-report.xml");
    }

    #[test]
    fn escapes_xml_special_characters() {
        assert_eq!(xml_escape("&<>\"'"), "&amp;&lt;&gt;&quot;&#39;");
        assert_eq!(xml_escape("plain text"), "plain text");
    }

    #[test]
    fn junit_header_counts_outcomes() {
        let xml = junit_xml("Login run", &sample());
        assert!(xml.starts_with(
            "<testsuite name=\"Login run\" tests=\"3\" failures=\"1\" skipped=\"1\">\n"
        ));
        assert!(xml.ends_with("</testsuite>\n"));
    }

    #[test]
    fn junit_marks_failed_and_skipped_cases() {
        let xml = junit_xml("run", &sample());
        assert!(xml.contains(
            "  <testcase classname=\"com.example.LoginTest\" name=\"rejectsEmptyPassword\" time=\"1.23\">\n    <failure message=\"failed\"/>\n  </testcase>\n"
        ));
        assert!(xml.contains(
            "  <testcase classname=\"com.example.SyncTest\" name=\"skipsWithoutNetwork\" time=\"0.01\">\n    <skipped/>\n  </testcase>\n"
        ));
        assert!(xml.contains(
            "  <testcase classname=\"com.example.LoginTest\" name=\"acceptsValidPassword\" time=\"0.12\"/>\n"
        ));
    }

    #[test]
    fn formats_durations_as_seconds() {
        assert_eq!(seconds(0), "0.00");
        assert_eq!(seconds(120), "0.12");
        assert_eq!(seconds(1234), "1.23");
        // Rounds up across the second boundary instead of printing 0.99.
        assert_eq!(seconds(999), "1.00");
    }

    #[test]
    fn renders_markdown_table() {
        let text = markdown(&sample());
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("| Class | Test | Outcome | Time |"));
        assert_eq!(lines.next(), Some("| --- | --- | --- | --- |"));
        assert_eq!(
            lines.next(),
            Some("| com.example.LoginTest | acceptsValidPassword | passed | 120 ms |")
        );
        assert_eq!(
            lines.next(),
            Some("| com.example.LoginTest | rejectsEmptyPassword | failed | 1234 ms |")
        );
        assert_eq!(
            lines.next(),
            Some("| com.example.SyncTest | skipsWithoutNetwork | skipped | 5 ms |")
        );
        assert_eq!(lines.next(), None);
    }

    #[test]
    fn export_drops_passed_cases_when_excluded() {
        let options = ExportOptions {
            format: String::from("junit"),
            include_passed: false,
            path: String::from("out.xml"),
        };
        let xml = export(&options, "run", &sample());
        assert!(!xml.contains("acceptsValidPassword"));
        assert!(xml.contains("rejectsEmptyPassword"));
        assert!(xml.contains("skipsWithoutNetwork"));
        assert!(xml.contains("tests=\"2\""));
    }

    #[test]
    fn unknown_format_falls_back_to_junit() {
        let options = ExportOptions {
            format: String::from("html"),
            include_passed: true,
            path: String::from("out.html"),
        };
        let text = export(&options, "run", &sample());
        assert!(text.starts_with("<testsuite "));
        assert!(text.ends_with("</testsuite>\n"));
    }

    #[test]
    fn summarizes_outcomes() {
        assert_eq!(
            summary(&sample()),
            "3 case(s): 1 passed, 1 failed, 1 skipped"
        );
        assert_eq!(summary(&[]), "0 case(s): 0 passed, 0 failed, 0 skipped");
    }

    #[test]
    fn totals_count_known_outcomes_case_insensitively() {
        let cases = vec![
            case("A", "a", "PASSED", 1),
            case("A", "b", "failed", 2),
            case("A", "c", "Skipped", 3),
            case("A", "d", "unknown", 4),
        ];
        assert_eq!(totals(&cases), (1, 1, 1));
        assert_eq!(totals(&[]), (0, 0, 0));
    }

    #[test]
    fn export_to_saves_the_rendered_report() {
        let options = ExportOptions {
            format: String::from("markdown"),
            include_passed: true,
            path: String::from("report.md"),
        };
        let mut saved: Option<(String, String)> = None;
        let path = export_to(&options, "run", &sample(), |path, text| {
            saved = Some((path.to_string(), text.to_string()));
            Ok(())
        })
        .unwrap();
        assert_eq!(path, "report.md");
        let (saved_path, text) = saved.unwrap();
        assert_eq!(saved_path, "report.md");
        assert!(text.starts_with("| Class | Test | Outcome | Time |"));

        // A writer error is propagated, and an empty path is refused first.
        let error = export_to(&options, "run", &sample(), |_, _| Err("disk full".to_string()));
        assert_eq!(error, Err("disk full".to_string()));
        let no_path = ExportOptions {
            path: String::new(),
            ..options
        };
        assert!(export_to(&no_path, "run", &sample(), |_, _| Ok(())).is_err());
    }
}
