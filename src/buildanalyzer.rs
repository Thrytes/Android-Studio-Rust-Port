//! Build Analyzer: where a Gradle build spends its time.
//!
//! Three inputs are supported: the console log Gradle already prints
//! (`> Task :app:compileDebugKotlin UP-TO-DATE`), a simple whitespace
//! separated profile dump, and the HTML report written by `gradle --profile`.
//! All become [`TaskTiming`] values in milliseconds; the helpers then answer
//! "what was slowest", "which module was slow" and "how did the build end"
//! without pulling in a timing library or an HTML parser.

use std::collections::BTreeMap;

/// One Gradle task and how long it took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskTiming {
    /// Full Gradle path, e.g. `:app:compileDebugKotlin`.
    pub name: String,
    /// Wall time in milliseconds; `0` when the output carried no duration.
    pub duration_ms: u64,
    /// One of `executed`, `up-to-date`, `from-cache`, `no-source`, `skipped`
    /// or `failed`.
    pub outcome: String,
}

/// Outcome markers Gradle prints after a task name. Ordered by priority so a
/// line carrying more than one marker resolves deterministically.
const OUTCOME_MARKERS: [(&str, &str); 5] = [
    ("FAILED", "failed"),
    ("SKIPPED", "skipped"),
    ("NO-SOURCE", "no-source"),
    ("FROM-CACHE", "from-cache"),
    ("UP-TO-DATE", "up-to-date"),
];

/// Canonical outcome names, in the order [`summary`] reports them.
const KNOWN_OUTCOMES: [&str; 6] = [
    "executed",
    "up-to-date",
    "from-cache",
    "no-source",
    "skipped",
    "failed",
];

/// Parse Gradle console output into one timing per `> Task` line.
///
/// A task line starts with `> Task <path>`. Markers on the same line (or a
/// marker-only line directly after it) override the default `executed`
/// outcome. Durations are optional: `123ms`, `1.234s` and `1m 5s` are all
/// recognised, including after `in` or `Total time:` fragments.
pub fn parse_build_output(text: &str) -> Vec<TaskTiming> {
    let mut timings = Vec::new();
    // Only the line right after a task may carry its outcome marker; Gradle
    // normally keeps it on the same line, but wrapped output exists.
    let mut accept_marker = false;

    for line in text.lines() {
        let trimmed = line.trim();

        if let Some(rest) = trimmed.strip_prefix("> Task ") {
            let Some(name) = rest.split_whitespace().next() else {
                continue;
            };
            let outcome = marker_outcome(rest).unwrap_or("executed");
            timings.push(TaskTiming {
                name: name.to_string(),
                duration_ms: find_duration(rest).unwrap_or(0),
                outcome: outcome.to_string(),
            });
            accept_marker = true;
        } else if accept_marker {
            if let Some(marker) = marker_only(trimmed) {
                if let Some(last) = timings.last_mut() {
                    if last.outcome == "executed" {
                        last.outcome = marker.to_string();
                    }
                }
            } else if !trimmed.is_empty() {
                accept_marker = false;
            }
        }
    }

    timings
}

/// Parse a simple profile dump: one task per line as
/// `<name> <duration> [outcome]`, whitespace separated.
///
/// Blank lines and `#` comments are ignored. The duration may span two
/// tokens (`1m 5s`), and the outcome defaults to `executed`. Gradle's HTML
/// profile report is recognised and handed to [`parse_profile_html`].
pub fn parse_profile(text: &str) -> Vec<TaskTiming> {
    let start = text.trim_start();
    let lower: String = start
        .chars()
        .take(14)
        .collect::<String>()
        .to_ascii_lowercase();
    if lower.starts_with("<!doctype html") || lower.starts_with("<html") {
        return parse_profile_html(text);
    }

    let mut timings = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 2 {
            continue;
        }

        // `1m 5s` is two tokens, so try the longest duration candidate first
        // and fall back to shorter spans when the longer one does not parse.
        let max_span = (tokens.len() - 1).min(2);
        let mut duration_ms = None;
        let mut consumed = 0;
        for span in (1..=max_span).rev() {
            if let Some(ms) = parse_duration(&tokens[1..=span].join(" ")) {
                duration_ms = Some(ms);
                consumed = span;
                break;
            }
        }
        let Some(duration_ms) = duration_ms else {
            continue;
        };

        let outcome = tokens
            .get(consumed + 1)
            .map(|token| canonical_outcome(token))
            .unwrap_or_else(|| "executed".to_string());
        timings.push(TaskTiming {
            name: tokens[0].to_string(),
            duration_ms,
            outcome,
        });
    }

    timings
}

/// Parse the HTML report written by `gradle --profile`.
///
/// The report is a set of tables: Summary, Configuration, Dependency
/// Resolution, Artifact Transforms and Task Execution. Two of them become
/// [`TaskTiming`] values:
///
/// - summary phases become `:phase:<label>` (outcome `phase`);
/// - task rows keep their Gradle path and result (`UP-TO-DATE`, ...).
///
/// The other tables describe the build rather than tasks, so they are
/// skipped; their time is already part of the summary phases. `(total)` rows
/// are dropped because they repeat the rows below them.
pub fn parse_profile_html(text: &str) -> Vec<TaskTiming> {
    let mut timings = Vec::new();
    let mut section = String::new();
    let mut cells: Vec<String> = Vec::new();
    let mut in_row = false;

    for line in text.lines() {
        let line = line.trim();
        if let Some(heading) = element_text(line, "h2") {
            section = heading;
            continue;
        }
        if in_row || line.starts_with("<tr") {
            if line.starts_with("<tr") {
                cells.clear();
                in_row = true;
            }
            cells.extend(cell_texts(line));
            if line.contains("</tr>") {
                push_report_row(&mut timings, &section, &cells);
                in_row = false;
                cells.clear();
            }
        }
    }

    timings
}

/// Every `<td>...</td>` cell on one line, markup stripped and entities decoded.
fn cell_texts(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut rest = line;

    while let Some(start) = rest.find("<td") {
        let after = &rest[start..];
        let Some(open_end) = after.find('>') else {
            break;
        };
        let inner = &after[open_end + 1..];
        let Some(close) = inner.find("</td>") else {
            break;
        };
        cells.push(unescape_html(&strip_tags(inner[..close].trim())));
        rest = &inner[close + "</td>".len()..];
    }

    cells
}

/// Turn one report-table row into a timing, labelled by its section.
fn push_report_row(timings: &mut Vec<TaskTiming>, section: &str, cells: &[String]) {
    if cells.len() < 2 {
        return;
    }
    let label = cells[0].trim();
    // `All projects` and friends aggregate the rows that follow them.
    if label.is_empty() || label.starts_with("All ") {
        return;
    }
    let result = cells.get(2).map(|cell| cell.trim()).unwrap_or("");
    if result == "(total)" {
        return;
    }
    let Some(duration_ms) = parse_duration(&cells[1]) else {
        return;
    };

    let (name, outcome) = match section {
        "Summary" => (format!(":phase:{label}"), "phase".to_string()),
        "Task Execution" => (
            label.to_string(),
            marker_outcome(result).unwrap_or("executed").to_string(),
        ),
        // Configuration, dependency-resolution and transform tables describe
        // the build itself, not tasks; the summary phases already account for
        // their time.
        _ => return,
    };

    timings.push(TaskTiming {
        name,
        duration_ms,
        outcome,
    });
}

/// Inner text of a line that is exactly one `<tag ...>...</tag>` element.
fn element_text(line: &str, tag: &str) -> Option<String> {
    let rest = line.strip_prefix('<')?.strip_prefix(tag)?;
    if !matches!(rest.chars().next(), Some('>' | ' ')) {
        return None;
    }
    let content = &rest[rest.find('>')? + 1..];
    let end = content.find(&format!("</{tag}>"))?;
    let inner = content[..end].trim();
    Some(unescape_html(&strip_tags(inner)))
}

/// Drop nested markup such as `<a href="...">:app</a>` from a table cell.
fn strip_tags(text: &str) -> String {
    let mut result = String::new();
    let mut depth = 0usize;
    for ch in text.chars() {
        match ch {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => result.push(ch),
            _ => {}
        }
    }
    result
}

/// Decode the entities Gradle emits in task and project names.
fn unescape_html(text: &str) -> String {
    text.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// The `limit` slowest tasks, longest first and then by name.
pub fn slowest(timings: &[TaskTiming], limit: usize) -> Vec<&TaskTiming> {
    let mut ordered: Vec<&TaskTiming> = timings.iter().collect();
    ordered.sort_by(|a, b| {
        b.duration_ms
            .cmp(&a.duration_ms)
            .then_with(|| a.name.cmp(&b.name))
    });
    ordered.truncate(limit);
    ordered
}

/// Total duration per module (first path segment), slowest module first.
///
/// `:app:compileDebugKotlin` belongs to `app`; a single-segment path such as
/// `:clean` belongs to `root`.
pub fn by_module(timings: &[TaskTiming]) -> Vec<(String, u64)> {
    let mut totals: BTreeMap<String, u64> = BTreeMap::new();
    for timing in timings.iter().filter(|t| t.outcome != "phase") {
        let module = module_of(&timing.name).to_string();
        *totals.entry(module).or_insert(0) += timing.duration_ms;
    }

    let mut modules: Vec<(String, u64)> = totals.into_iter().collect();
    modules.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    modules
}

/// One-line digest, e.g.
/// `12 tasks: 8 executed, 3 up-to-date, 1 failed; 4.2s total`.
pub fn summary(timings: &[TaskTiming]) -> String {
    // An HTML profile carries Gradle's own total; phases overlap the details,
    // so summing every row would count the same time twice.
    let total_ms: u64 = timings
        .iter()
        .find(|t| t.name == ":phase:Total Build Time")
        .map(|t| t.duration_ms)
        .unwrap_or_else(|| timings.iter().map(|t| t.duration_ms).sum());

    let mut counts = Vec::new();
    for outcome in KNOWN_OUTCOMES {
        let count = timings.iter().filter(|t| t.outcome == outcome).count();
        if count > 0 {
            counts.push(format!("{count} {outcome}"));
        }
    }

    let task_count = timings.iter().filter(|t| t.outcome != "phase").count();
    let mut result = format!("{task_count} tasks");
    if !counts.is_empty() {
        result.push_str(": ");
        result.push_str(&counts.join(", "));
    }
    result.push_str("; ");
    result.push_str(&format_duration(total_ms));
    result.push_str(" total");
    result
}

/// Parse one standalone duration: `123ms`, `1.234s`, `1m 5s` or `2m`.
///
/// The whole text must be a duration; trailing words make it `None` so a
/// caller can tell `1m 5s` from an arbitrary line that merely starts with it.
pub fn parse_duration(text: &str) -> Option<u64> {
    let text = text.trim();
    let (ms, consumed) = parse_duration_prefix(text)?;
    if text[consumed..].trim().is_empty() {
        Some(ms)
    } else {
        None
    }
}

/// Parse a duration at the start of `text`, returning milliseconds and the
/// number of bytes consumed.
fn parse_duration_prefix(text: &str) -> Option<(u64, usize)> {
    let (value, number_len) = parse_number(text)?;
    let rest = &text[number_len..];

    // `ms` must be checked before `m`, otherwise `123ms` reads as minutes.
    if rest.starts_with("ms") {
        return Some((value.round() as u64, number_len + 2));
    }

    if let Some(after) = rest.strip_prefix('m') {
        let mut total = value * 60_000.0;
        let mut consumed = number_len + 1;

        // Minutes may be followed by seconds: `1m 5s` or `1m5s`.
        let trimmed = after.trim_start();
        let whitespace = after.len() - trimmed.len();
        if let Some((seconds, seconds_len)) = parse_seconds(trimmed) {
            total += seconds;
            consumed += whitespace + seconds_len;
        }
        return Some((total.round() as u64, consumed));
    }

    if rest.starts_with('s') {
        return Some(((value * 1000.0).round() as u64, number_len + 1));
    }

    None
}

/// Parse an optional `5s` / `5.5s` seconds component.
fn parse_seconds(text: &str) -> Option<(f64, usize)> {
    let (value, number_len) = parse_number(text)?;
    if text[number_len..].starts_with('s') {
        Some((value * 1000.0, number_len + 1))
    } else {
        None
    }
}

/// Parse a leading decimal number, returning its value and byte length.
fn parse_number(text: &str) -> Option<(f64, usize)> {
    let bytes = text.as_bytes();
    let mut end = 0;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    if end == 0 {
        return None;
    }

    // Only consume a dot when at least one digit follows it.
    if end < bytes.len() && bytes[end] == b'.' {
        let mut fraction = end + 1;
        while fraction < bytes.len() && bytes[fraction].is_ascii_digit() {
            fraction += 1;
        }
        if fraction > end + 1 {
            end = fraction;
        }
    }

    let value = text[..end].parse().ok()?;
    Some((value, end))
}

/// Find the first duration in a line, skipping digits embedded in names.
fn find_duration(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    for index in 0..bytes.len() {
        if !bytes[index].is_ascii_digit() {
            continue;
        }
        // `:app:test2s` must not read as two seconds.
        if index > 0 {
            let previous = bytes[index - 1];
            if previous.is_ascii_alphanumeric() || previous == b'_' || previous == b'.' {
                continue;
            }
        }
        if let Some((ms, _)) = parse_duration_prefix(&text[index..]) {
            return Some(ms);
        }
    }
    None
}

/// Split a line into uppercase tokens, dropping surrounding punctuation.
fn marker_tokens(line: &str) -> Vec<String> {
    line.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '[' | ']' | ',' | ';'))
        .map(|token| {
            token
                .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                .to_ascii_uppercase()
        })
        .filter(|token| !token.is_empty())
        .collect()
}

/// First outcome marker anywhere on a line.
fn marker_outcome(line: &str) -> Option<&'static str> {
    let tokens = marker_tokens(line);
    OUTCOME_MARKERS
        .iter()
        .find(|(marker, _)| tokens.iter().any(|token| token == marker))
        .map(|(_, outcome)| *outcome)
}

/// Outcome marker when the whole line is nothing but markers.
fn marker_only(line: &str) -> Option<&'static str> {
    let tokens = marker_tokens(line);
    if tokens.is_empty() {
        return None;
    }
    if !tokens
        .iter()
        .all(|token| OUTCOME_MARKERS.iter().any(|(marker, _)| token == marker))
    {
        return None;
    }
    OUTCOME_MARKERS
        .iter()
        .find(|(marker, _)| tokens.iter().any(|token| token == marker))
        .map(|(_, outcome)| *outcome)
}

/// Module of a Gradle path: first segment, or `root` for `:clean`.
fn module_of(name: &str) -> &str {
    let path = name.strip_prefix(':').unwrap_or(name);
    let mut segments = path.split(':');
    let first = segments.next().unwrap_or("");
    if segments.next().is_some() {
        first
    } else {
        "root"
    }
}

/// Normalise a profile outcome token to its canonical lowercase name.
fn canonical_outcome(token: &str) -> String {
    let lower = token.to_ascii_lowercase();
    if KNOWN_OUTCOMES.contains(&lower.as_str()) {
        lower
    } else {
        "executed".to_string()
    }
}

/// Compact human duration: `123ms`, `4.2s`, `1m 5s`, `2m`.
fn format_duration(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        if ms.is_multiple_of(1000) {
            format!("{}s", ms / 1000)
        } else {
            format!("{:.1}s", ms as f64 / 1000.0)
        }
    } else {
        let minutes = ms / 60_000;
        let seconds = (ms % 60_000) / 1000;
        if seconds == 0 {
            format!("{minutes}m")
        } else {
            format!("{minutes}m {seconds}s")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timing(name: &str, duration_ms: u64, outcome: &str) -> TaskTiming {
        TaskTiming {
            name: name.to_string(),
            duration_ms,
            outcome: outcome.to_string(),
        }
    }

    #[test]
    fn task_lines_keep_names_and_outcomes() {
        let text = "\
> Task :app:preBuild UP-TO-DATE
> Task :app:compileDebugKotlin
> Task :app:mergeDebugResources FROM-CACHE
> Task :app:generateDebugSources NO-SOURCE
> Task :app:lintDebug SKIPPED
> Task :app:packageDebug FAILED
";
        let timings = parse_build_output(text);
        let outcomes: Vec<&str> = timings.iter().map(|t| t.outcome.as_str()).collect();
        assert_eq!(
            outcomes,
            [
                "up-to-date",
                "executed",
                "from-cache",
                "no-source",
                "skipped",
                "failed"
            ]
        );
        assert_eq!(timings[1].name, ":app:compileDebugKotlin");
    }

    #[test]
    fn marker_on_the_following_line_updates_the_task() {
        let text = "\
> Task :app:compileDebugKotlin
UP-TO-DATE
> Task :app:mergeDebugResources
FROM-CACHE
> Task :app:lintDebug
> Task :app:packageDebug
FAILED
";
        let timings = parse_build_output(text);
        let outcomes: Vec<&str> = timings.iter().map(|t| t.outcome.as_str()).collect();
        assert_eq!(outcomes, ["up-to-date", "from-cache", "executed", "failed"]);
    }

    #[test]
    fn task_lines_read_every_duration_form() {
        let text = "\
> Task :app:a 123ms
> Task :app:b 1.234s
> Task :app:c 1m 5s
> Task :app:d in 2m
> Task :app:e Total time: 500ms
> Task :app:testV2 250ms
> Task :app:f
";
        let durations: Vec<u64> = parse_build_output(text)
            .iter()
            .map(|t| t.duration_ms)
            .collect();
        assert_eq!(durations, [123, 1234, 65_000, 120_000, 500, 250, 0]);
    }

    #[test]
    fn profile_lines_parse_name_duration_and_outcome() {
        let text = "\
# generated profile
:app:mergeDebugResources  1.234s  executed
:app:compileDebugKotlin 500ms
:app:lintDebug 1m 5s skipped

:clean 2m UP-TO-DATE
";
        let timings = parse_profile(text);
        assert_eq!(timings.len(), 4);
        assert_eq!(
            timings[0],
            timing(":app:mergeDebugResources", 1234, "executed")
        );
        assert_eq!(
            timings[1],
            timing(":app:compileDebugKotlin", 500, "executed")
        );
        assert_eq!(timings[2], timing(":app:lintDebug", 65_000, "skipped"));
        assert_eq!(timings[3], timing(":clean", 120_000, "up-to-date"));
    }

    #[test]
    fn slowest_sorts_by_duration_then_name_and_caps() {
        let timings = vec![
            timing(":app:beta", 100, "executed"),
            timing(":app:alpha", 300, "executed"),
            timing(":app:gamma", 100, "executed"),
            timing(":lib:delta", 50, "executed"),
        ];
        let names: Vec<&str> = slowest(&timings, 2)
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(names, [":app:alpha", ":app:beta"]);
        assert!(slowest(&timings, 0).is_empty());
        assert_eq!(slowest(&timings, 10).len(), 4);
    }

    #[test]
    fn modules_sum_durations_and_sort_descending() {
        let timings = vec![
            timing(":app:compileDebugKotlin", 100, "executed"),
            timing(":app:mergeDebugResources", 200, "executed"),
            timing(":lib:compile", 500, "executed"),
            timing(":clean", 50, "executed"),
        ];
        assert_eq!(
            by_module(&timings),
            [
                ("lib".to_string(), 500),
                ("app".to_string(), 300),
                ("root".to_string(), 50),
            ]
        );
    }

    #[test]
    fn summary_counts_outcomes_and_total_time() {
        let timings = vec![
            timing(":app:a", 1000, "executed"),
            timing(":app:b", 2000, "executed"),
            timing(":app:c", 500, "up-to-date"),
            timing(":app:d", 700, "failed"),
        ];
        assert_eq!(
            summary(&timings),
            "4 tasks: 2 executed, 1 up-to-date, 1 failed; 4.2s total"
        );
    }

    #[test]
    fn failed_task_is_reported_as_failed() {
        let timings = parse_build_output("> Task :app:packageDebug FAILED");
        assert_eq!(timings.len(), 1);
        assert_eq!(timings[0].outcome, "failed");
        assert_eq!(summary(&timings), "1 tasks: 1 failed; 0ms total");
    }

    #[test]
    fn empty_input_yields_empty_results() {
        assert!(parse_build_output("").is_empty());
        assert!(parse_profile("").is_empty());
        assert!(slowest(&[], 3).is_empty());
        assert!(by_module(&[]).is_empty());
        assert_eq!(summary(&[]), "0 tasks; 0ms total");
    }

    #[test]
    fn durations_parse_to_milliseconds() {
        assert_eq!(parse_duration("123ms"), Some(123));
        assert_eq!(parse_duration("1.234s"), Some(1234));
        assert_eq!(parse_duration("1m 5s"), Some(65_000));
        assert_eq!(parse_duration("2m"), Some(120_000));
        assert_eq!(parse_duration("1m5s"), Some(65_000));
        assert_eq!(parse_duration(" 500ms "), Some(500));
    }

    #[test]
    fn malformed_durations_are_rejected() {
        assert_eq!(parse_duration(""), None);
        assert_eq!(parse_duration("soon"), None);
        assert_eq!(parse_duration("12"), None);
        assert_eq!(parse_duration("1x"), None);
        assert_eq!(parse_duration("1m 5"), None);
    }

    /// Trimmed copy of a real Gradle 9.5 profile report (`gradle --profile`).
    const HTML_PROFILE: &str = r#"<!DOCTYPE html>
<html><body>
<div class="tab" id="tab0">
<h2>Summary</h2>
<table>
<thead><tr><th>Description</th><th class="numeric">Duration</th></tr></thead>
<tr><td>Total Build Time</td><td class="numeric">14.220s</td></tr>
<tr><td>Startup</td><td class="numeric">8.203s</td></tr>
<tr><td>Configuring Projects</td><td class="numeric">3.511s</td></tr>
</table>
</div>
<div class="tab" id="tab1">
<h2>Configuration</h2>
<table>
<tr><td>All projects</td><td class="numeric">3.511s</td></tr>
<tr><td>:app</td><td class="numeric">3.308s</td></tr>
<tr><td>:</td><td class="numeric">0.203s</td></tr>
</table>
</div>
<div class="tab" id="tab4">
<h2>Task Execution</h2>
<table>
<tr><td>:</td><td class="numeric">0.025s</td><td>(total)</td></tr>
<tr><td class="indentPath">:help</td><td class="numeric">0.025s</td><td></td></tr>
<tr><td>:app:compileDebugKotlin</td><td class="numeric">1.5s</td><td>UP-TO-DATE</td></tr>
<tr><td>:app</td><td class="numeric">0s</td><td>(total)</td></tr>
</table>
</div>
</body></html>"#;

    #[test]
    fn html_profile_reports_phases_projects_and_tasks() {
        let timings = parse_profile_html(HTML_PROFILE);
        let names: Vec<&str> = timings.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            [
                ":phase:Total Build Time",
                ":phase:Startup",
                ":phase:Configuring Projects",
                ":help",
                ":app:compileDebugKotlin",
            ]
        );
        let durations: Vec<u64> = timings.iter().map(|t| t.duration_ms).collect();
        assert_eq!(durations, [14_220, 8_203, 3_511, 25, 1500]);
        assert_eq!(timings[0].outcome, "phase");
        assert_eq!(timings[3].outcome, "executed");
        assert_eq!(timings[4].outcome, "up-to-date");
    }

    #[test]
    fn parse_profile_dispatches_html_reports() {
        assert_eq!(
            parse_profile(HTML_PROFILE),
            parse_profile_html(HTML_PROFILE)
        );
    }

    #[test]
    fn html_summary_uses_gradle_total_and_counts_tasks_only() {
        let timings = parse_profile_html(HTML_PROFILE);
        assert_eq!(
            summary(&timings),
            "2 tasks: 1 executed, 1 up-to-date; 14.2s total"
        );
    }

    #[test]
    fn html_module_view_skips_build_phases() {
        let timings = parse_profile_html(HTML_PROFILE);
        assert_eq!(
            by_module(&timings),
            [("app".to_string(), 1_500), ("root".to_string(), 25)]
        );
    }

    #[test]
    fn html_without_report_rows_yields_nothing() {
        assert!(parse_profile_html("<html><body><h2>Summary</h2></body></html>").is_empty());
        assert!(parse_profile_html("").is_empty());
    }
}
