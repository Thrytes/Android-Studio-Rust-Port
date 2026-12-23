//! Device bug report collection: adb command, saved-report discovery and
//! `main.txt` indexing.
//!
//! A bug report is one zip pulled from the selected device. Inside it,
//! `main.txt` is a stream of sections opened by `------ NAME ------` headers
//! (often with the command that produced the body in parentheses) or by
//! `== NAME: value` headers. [`parse_index`] lists the section names,
//! [`section`] returns one body and [`summary`] gives a one-line size.
//!
//! Nothing here talks to a device: the caller runs [`command`] through adb,
//! then feeds the directory listing and the report text to these helpers.

use std::collections::BTreeSet;

/// The adb invocation that collects a bug report from one device.
///
/// `-s` pins the selected serial: with several devices attached adb would
/// otherwise refuse to guess which one to dump.
pub fn command(serial: &str) -> String {
    format!("adb -s {serial} bugreport")
}

/// Saved bug report zips from a directory listing, newest first.
///
/// Device names are timestamped (`bugreport-2024-01-01-120000.zip`), so a
/// plain descending sort is also newest-first. Entries are trimmed because
/// `adb shell ls` output may carry CRLF line endings.
pub fn zip_candidates(listing: &[String]) -> Vec<String> {
    let mut zips: Vec<String> = listing
        .iter()
        .map(|entry| entry.trim())
        .filter(|entry| entry.to_ascii_lowercase().ends_with(".zip"))
        .map(str::to_string)
        .collect();
    zips.sort_by(|a, b| b.cmp(a));
    // A duplicated listing line must not show up as two reports.
    zips.dedup();
    zips
}

/// Section names of a bug report text, deduped and sorted.
pub fn parse_index(text: &str) -> Vec<String> {
    let mut names = BTreeSet::new();
    for line in text.lines() {
        if let Some(name) = header_name(line) {
            names.insert(name.to_string());
        }
    }
    names.into_iter().collect()
}

/// Body of section `name`: the lines after its header, up to the next header.
///
/// Matching is ASCII case-insensitive and ignores the command in parentheses,
/// so `section(text, "system log")` finds `------ SYSTEM LOG (logcat ...) ------`.
/// The returned slice is the original text, including its trailing newline.
pub fn section<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let spans = line_spans(text);
    let header = spans.iter().position(
        |(_, _, line)| matches!(header_name(line), Some(found) if found.eq_ignore_ascii_case(name)),
    )?;
    let start = spans[header].1;
    let end = spans[header + 1..]
        .iter()
        .find(|(_, _, line)| header_name(line).is_some())
        .map(|(start, _, _)| *start)
        .unwrap_or(text.len());
    Some(&text[start..end])
}

/// Section name and 1-based line of each unique header, in report order.
///
/// A repeated section keeps its first occurrence, which is the one a jump
/// should land on.
pub fn index_with_lines(text: &str) -> Vec<(String, usize)> {
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for (number, line) in text.lines().enumerate() {
        if let Some(name) = header_name(line) {
            if seen.insert(name.to_string()) {
                result.push((name.to_string(), number + 1));
            }
        }
    }
    result
}

/// 1-based line of the first header matching `name`, case-insensitively.
pub fn section_line(text: &str, name: &str) -> Option<usize> {
    text.lines()
        .position(
            |line| matches!(header_name(line), Some(found) if found.eq_ignore_ascii_case(name)),
        )
        .map(|index| index + 1)
}

/// What the report viewer shows for `query`.
///
/// An empty query shows the summary and the index with line numbers; a
/// non-empty one shows the first matching section body, or a note naming the
/// missing section so the index stays discoverable.
pub fn view(text: &str, query: &str) -> String {
    let query = query.trim();
    if query.is_empty() {
        if text.trim().is_empty() {
            return "Empty bug report.".to_string();
        }
        let index: Vec<String> = index_with_lines(text)
            .into_iter()
            .map(|(name, line)| format!("{line:>6}  {name}"))
            .collect();
        return format!("{}:\n{}", summary(text), index.join("\n"));
    }
    match section(text, query) {
        Some(body) => body.to_string(),
        None => format!("No section named '{query}'."),
    }
}

/// One-line size of a report text, e.g. `5 section(s), 1200 line(s)`.
///
/// Every header counts as one section, so a repeated section name counts
/// again; the line count is the whole text.
pub fn summary(text: &str) -> String {
    let mut sections = 0;
    let mut lines = 0;
    for line in text.lines() {
        lines += 1;
        if header_name(line).is_some() {
            sections += 1;
        }
    }
    format!("{sections} section(s), {lines} line(s)")
}

/// Byte spans of each line: `(start, end including the newline, text)`.
fn line_spans(text: &str) -> Vec<(usize, usize, &str)> {
    let mut spans = Vec::new();
    let mut start = 0;
    for chunk in text.split_inclusive('\n') {
        let end = start + chunk.len();
        // CRLF input is common on Windows; the header parser should not see `\r`.
        let line = chunk.trim_end_matches('\n').trim_end_matches('\r');
        spans.push((start, end, line));
        start = end;
    }
    spans
}

/// Section name of a header line, or `None` for body text and separators.
fn header_name(line: &str) -> Option<&str> {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix("------") {
        // Bug reports close the dash header with the same six dashes.
        return base_name(rest.strip_suffix("------")?);
    }
    // `== dumpstate: 2024-...` and `== BOARD ==`. Column separators are runs
    // of `=` without a following space, so they never match.
    let rest = line.strip_prefix("== ")?;
    let rest = rest.strip_suffix("==").unwrap_or(rest);
    // Only `dumpstate` is the section name; the timestamp after `:` is value.
    base_name(rest.split(':').next().unwrap_or(rest))
}

/// Trim a raw header and drop a trailing `(command)` note.
fn base_name(raw: &str) -> Option<&str> {
    let name = raw.split(" (").next().unwrap_or(raw).trim();
    // A line of dashes/equals is a visual separator, not a named section.
    if name.is_empty() || name.chars().all(|c| matches!(c, '-' | '=' | ' ' | '\t')) {
        return None;
    }
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small `main.txt` with both header forms and a repeated section.
    fn sample_report() -> &'static str {
        concat!(
            "========================================================\n",
            "== dumpstate: 2024-01-01 12:00:00\n",
            "========================================================\n",
            "------ SYSTEM LOG (logcat -v threadtime -d *:v) ------\n",
            "01-01 12:00:00.000 I/ActivityManager: start\n",
            "01-01 12:00:01.000 E/AndroidRuntime: boom\n",
            "------ MEMORY INFO (/proc/meminfo) ------\n",
            "MemTotal: 1000 kB\n",
            "\n",
            "------ SYSTEM LOG (logcat -v threadtime -d *:v) ------\n",
            "duplicate header\n",
        )
    }

    #[test]
    fn command_targets_the_selected_device() {
        assert_eq!(command("emulator-5554"), "adb -s emulator-5554 bugreport");
        assert_eq!(command("R58M123ABC"), "adb -s R58M123ABC bugreport");
    }

    #[test]
    fn zip_candidates_are_newest_first() {
        let listing = vec![
            "bugreport-2023-12-31-235959.zip".to_string(),
            "bugreport-2024-01-01-120000.zip".to_string(),
            "not-a-report.txt".to_string(),
            "bugreport-2024-01-02-000000.zip\r".to_string(),
        ];
        assert_eq!(
            zip_candidates(&listing),
            vec![
                "bugreport-2024-01-02-000000.zip".to_string(),
                "bugreport-2024-01-01-120000.zip".to_string(),
                "bugreport-2023-12-31-235959.zip".to_string(),
            ]
        );
        assert!(zip_candidates(&[]).is_empty());
    }

    #[test]
    fn parse_index_reads_both_header_forms() {
        let text = "------ SYSTEM LOG ------\nbody\n== dumpstate: 2024-01-01\nbody\n";
        assert_eq!(
            parse_index(text),
            vec!["SYSTEM LOG".to_string(), "dumpstate".to_string()]
        );
    }

    #[test]
    fn parse_index_dedupes_repeated_sections() {
        let index = parse_index(sample_report());
        assert_eq!(
            index,
            vec![
                "MEMORY INFO".to_string(),
                "SYSTEM LOG".to_string(),
                "dumpstate".to_string(),
            ]
        );
        assert_eq!(
            index
                .iter()
                .filter(|name| name.as_str() == "SYSTEM LOG")
                .count(),
            1
        );
    }

    #[test]
    fn section_returns_a_body_and_misses_unknown_names() {
        assert_eq!(
            section(sample_report(), "SYSTEM LOG"),
            Some(
                "01-01 12:00:00.000 I/ActivityManager: start\n\
                 01-01 12:00:01.000 E/AndroidRuntime: boom\n"
            )
        );
        // The parenthesised command is not part of the name, and matching is
        // case-insensitive.
        assert_eq!(
            section(sample_report(), "memory info"),
            Some("MemTotal: 1000 kB\n\n")
        );
        assert_eq!(section(sample_report(), "NOT A SECTION"), None);
    }

    #[test]
    fn last_section_runs_to_the_end() {
        let report = "------ A ------\nfirst\n------ B ------\nsecond\nthird\n";
        assert_eq!(section(report, "B"), Some("second\nthird\n"));
        // A header at the very end has an empty body.
        assert_eq!(section("------ A ------\n", "A"), Some(""));
    }

    #[test]
    fn summary_counts_headers_and_lines() {
        let report = "------ A ------\nline\n== dumpstate: 1\nline2\nline3\n";
        assert_eq!(summary(report), "2 section(s), 5 line(s)");
    }

    #[test]
    fn empty_input_has_no_sections() {
        assert!(parse_index("").is_empty());
        assert_eq!(section("", "ANY"), None);
        assert_eq!(summary(""), "0 section(s), 0 line(s)");
        assert!(zip_candidates(&[]).is_empty());
    }

    #[test]
    fn index_with_lines_keeps_first_occurrence_in_order() {
        let index = index_with_lines(sample_report());
        assert_eq!(
            index,
            vec![
                ("dumpstate".to_string(), 2),
                ("SYSTEM LOG".to_string(), 4),
                ("MEMORY INFO".to_string(), 7),
            ]
        );
        // The repeated SYSTEM LOG header is not listed twice.
        assert_eq!(
            index
                .iter()
                .filter(|(name, _)| name == "SYSTEM LOG")
                .count(),
            1
        );
        assert!(index_with_lines("").is_empty());
    }

    #[test]
    fn section_line_finds_the_first_header() {
        assert_eq!(section_line(sample_report(), "memory info"), Some(7));
        assert_eq!(section_line(sample_report(), "SYSTEM LOG"), Some(4));
        assert_eq!(section_line(sample_report(), "missing"), None);
        assert_eq!(section_line("", "any"), None);
    }

    #[test]
    fn view_without_a_query_shows_the_index() {
        let text = view(sample_report(), "");
        assert!(text.starts_with("4 section(s), 11 line(s):"));
        assert!(text.contains("     4  SYSTEM LOG"));
        // Empty report is named instead of showing an empty index.
        assert_eq!(view("  \n", ""), "Empty bug report.");
    }

    #[test]
    fn view_with_a_query_shows_the_body_or_a_note() {
        assert_eq!(
            view(sample_report(), "MEMORY INFO"),
            "MemTotal: 1000 kB\n\n"
        );
        assert_eq!(view(sample_report(), "NOPE"), "No section named 'NOPE'.");
    }
}
