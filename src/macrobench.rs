//! Macrobenchmark execution helpers for a release-like startup benchmark.
//!
//! A Macrobenchmark run is driven through Gradle's
//! `connectedBenchmarkReleaseAndroidTest` task, writes its measurements as
//! small JSON metric objects and leaves a Perfetto trace next to the test
//! output. This module builds the command line, locates the trace, and parses
//! and compares the metric JSON so the IDE can show a startup summary and
//! flag regressions.
//!
//! The JSON is a flat list of `{"name": ..., "value": ..., "unit": ...}`
//! objects, so a small hand-written scanner is enough; pulling in a JSON
//! crate for three fields would be far more machinery than the job needs.

use std::collections::BTreeMap;

/// One measured benchmark metric, e.g. `startupMs` = `420.5` `ms`.
#[derive(Clone, Debug, PartialEq)]
pub struct Metric {
    /// Metric name as written by the benchmark, e.g. `startupMs`.
    pub name: String,
    /// Measured value.
    pub value: f64,
    /// Unit of `value`, e.g. `ms`.
    pub unit: String,
}

/// Parse metric objects out of benchmark JSON.
///
/// The scanner looks for the `name`, `value` and `unit` fields of every
/// object and ignores everything else, so surrounding context or wrapper
/// objects do not matter. A repeated name keeps its last occurrence (a retried
/// benchmark re-reports the same metric), and the result is sorted by name for
/// stable display. Malformed input simply yields the metrics read so far.
pub fn parse_metrics(json: &str) -> Vec<Metric> {
    let mut by_name: BTreeMap<String, Metric> = BTreeMap::new();
    let mut name: Option<String> = None;
    let mut value = 0.0;
    let mut unit = String::new();
    let bytes = json.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                // Each object is a fresh metric; fields may come in any order.
                name = None;
                value = 0.0;
                unit.clear();
                i += 1;
            }
            b'}' => {
                if let Some(metric_name) = name.take() {
                    // Insert last so a later duplicate wins.
                    by_name.insert(
                        metric_name.clone(),
                        Metric {
                            name: metric_name,
                            value,
                            unit: std::mem::take(&mut unit),
                        },
                    );
                }
                i += 1;
            }
            b'"' => {
                let Some((key, next)) = read_string(json, i) else {
                    break;
                };
                i = next;
                let colon = skip_ws(bytes, i);
                if bytes.get(colon) != Some(&b':') {
                    continue;
                }
                let start = skip_ws(bytes, colon + 1);
                match key.as_str() {
                    "name" => {
                        if let Some((text, next)) = read_string(json, start) {
                            name = Some(text);
                            i = next;
                        } else {
                            i = start;
                        }
                    }
                    "unit" => {
                        if let Some((text, next)) = read_string(json, start) {
                            unit = text;
                            i = next;
                        } else {
                            i = start;
                        }
                    }
                    "value" => {
                        if bytes.get(start) == Some(&b'"') {
                            // Some exporters quote numbers; accept both forms.
                            if let Some((text, next)) = read_string(json, start) {
                                value = text.parse().unwrap_or(0.0);
                                i = next;
                            } else {
                                i = start;
                            }
                        } else {
                            let (number, next) = read_number(json, start);
                            value = number;
                            i = next;
                        }
                    }
                    // Unknown fields (context, benchmark name, ...) are skipped
                    // by leaving the value for the main loop to walk over.
                    _ => i = start,
                }
            }
            _ => i += 1,
        }
    }

    by_name.into_values().collect()
}

/// One-line startup summary: `startup 420.5 ms (median), 500.0 ms (p90)`.
///
/// `startupMs` is the primary startup metric; when the tool reports only a
/// `median` instead, that value stands in for it. `p90` is shown separately.
/// Missing metrics are printed as `?`.
pub fn startup_summary(metrics: &[Metric]) -> String {
    let find = |name: &str| metrics.iter().find(|metric| metric.name == name);
    let startup = find("startupMs").or_else(|| find("median"));
    let p90 = find("p90");
    format!(
        "startup {} (median), {} (p90)",
        show_metric(startup),
        show_metric(p90)
    )
}

/// Gradle command that runs one Macrobenchmark test on a connected device.
pub fn command(class: &str, test: &str) -> String {
    format!(
        ":app:connectedBenchmarkReleaseAndroidTest -P android.testInstrumentationRunnerArguments.class={class}#{test}"
    )
}

/// Perfetto trace written next to the connected test output of `module`.
pub fn trace_path(module: &str, test: &str) -> String {
    // The IDE and Gradle both accept forward slashes on Windows, and the
    // trace is often pasted into other tools that expect them.
    let module = module.replace('\\', "/");
    let test = test.replace('\\', "/");
    format!("{module}/build/outputs/connected_android_test_additional_output/{test}.trace")
}

/// Metrics that grew by more than 5 percent, as `name: old -> new (+x%)`.
///
/// Only metrics present on both sides can be compared; a metric that first
/// appears in `after` has no baseline and is skipped. The output is sorted by
/// metric name so two runs always line up.
pub fn compare(before: &[Metric], after: &[Metric]) -> Vec<String> {
    let mut regressions = Vec::new();
    for old in before {
        let Some(new) = after.iter().find(|metric| metric.name == old.name) else {
            continue;
        };
        // A zero baseline cannot express a percentage; treat it as no data.
        if old.value == 0.0 {
            continue;
        }
        let percent = (new.value - old.value) / old.value * 100.0;
        if percent > 5.0 {
            regressions.push(format!(
                "{}: {:.1} -> {:.1} (+{:.1}%)",
                old.name, old.value, new.value, percent
            ));
        }
    }
    regressions.sort();
    regressions
}

/// Count of measured metrics: `3 metric(s) measured`.
pub fn summary(metrics: &[Metric]) -> String {
    format!("{} metric(s) measured", metrics.len())
}

/// Render a metric value and unit, or `?` when the metric is missing.
fn show_metric(metric: Option<&Metric>) -> String {
    match metric {
        Some(metric) if metric.unit.is_empty() => format!("{:.1}", metric.value),
        Some(metric) => format!("{:.1} {}", metric.value, metric.unit),
        None => "?".to_string(),
    }
}

/// Read one double-quoted JSON string starting at `start`.
fn read_string(text: &str, start: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut out = String::new();
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => return Some((out, i + 1)),
            b'\\' => {
                i += 1;
                let escape = *bytes.get(i)?;
                match escape {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000c}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let hex = text.get(i + 1..i + 5)?;
                        let code = u32::from_str_radix(hex, 16).ok()?;
                        out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                        i += 4;
                    }
                    other => out.push(other as char),
                }
                i += 1;
            }
            _ => {
                // Copy a whole UTF-8 character so names keep their text.
                let ch = text[i..].chars().next()?;
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    None
}

/// Read a JSON number starting at `start`; returns the value and end index.
fn read_number(text: &str, start: usize) -> (f64, usize) {
    let bytes = text.as_bytes();
    let mut i = start;
    if bytes.get(i) == Some(&b'-') {
        i += 1;
    }
    let digits = i;
    while matches!(bytes.get(i), Some(b'0'..=b'9')) {
        i += 1;
    }
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        while matches!(bytes.get(i), Some(b'0'..=b'9')) {
            i += 1;
        }
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        while matches!(bytes.get(i), Some(b'0'..=b'9')) {
            i += 1;
        }
    }
    if i == digits {
        return (0.0, start);
    }
    (text[start..i].parse().unwrap_or(0.0), i)
}

/// Index of the next non-whitespace byte.
fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while matches!(bytes.get(i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metric(name: &str, value: f64, unit: &str) -> Metric {
        Metric {
            name: name.to_string(),
            value,
            unit: unit.to_string(),
        }
    }

    #[test]
    fn parses_two_metrics_sorted_by_name() {
        let json = r#"[
            {"name":"p90","value":500,"unit":"ms"},
            {"name":"startupMs","value":420.5,"unit":"ms"}
        ]"#;
        let metrics = parse_metrics(json);

        assert_eq!(metrics.len(), 2);
        assert_eq!(metrics[0], metric("p90", 500.0, "ms"));
        assert_eq!(metrics[1], metric("startupMs", 420.5, "ms"));
    }

    #[test]
    fn parses_fields_in_any_order_and_ignores_other_keys() {
        let json = r#"{"unit":"ms","benchmark":"startup","value":12.5,"name":"startupMs"}"#;
        assert_eq!(parse_metrics(json), vec![metric("startupMs", 12.5, "ms")]);
    }

    #[test]
    fn duplicate_metric_keeps_the_last_value() {
        let json = r#"[
            {"name":"startupMs","value":400,"unit":"ms"},
            {"name":"frameMs","value":8,"unit":"ms"},
            {"name":"startupMs","value":450,"unit":"ms"}
        ]"#;
        let metrics = parse_metrics(json);

        assert_eq!(metrics.len(), 2);
        assert_eq!(metrics[0], metric("frameMs", 8.0, "ms"));
        assert_eq!(metrics[1], metric("startupMs", 450.0, "ms"));
    }

    #[test]
    fn empty_json_has_no_metrics() {
        assert!(parse_metrics("").is_empty());
        assert!(parse_metrics("[]").is_empty());
        assert!(parse_metrics("{}").is_empty());
        assert!(parse_metrics("not json").is_empty());
    }

    #[test]
    fn startup_summary_with_startup_and_p90() {
        let metrics = vec![
            metric("startupMs", 420.5, "ms"),
            metric("p90", 500.0, "ms"),
        ];
        assert_eq!(
            startup_summary(&metrics),
            "startup 420.5 ms (median), 500.0 ms (p90)"
        );
    }

    #[test]
    fn startup_summary_uses_median_when_startup_is_missing() {
        let metrics = vec![metric("median", 420.5, "ms"), metric("p90", 500.0, "ms")];
        assert_eq!(
            startup_summary(&metrics),
            "startup 420.5 ms (median), 500.0 ms (p90)"
        );
    }

    #[test]
    fn startup_summary_with_missing_metrics() {
        assert_eq!(
            startup_summary(&[metric("startupMs", 420.5, "ms")]),
            "startup 420.5 ms (median), ? (p90)"
        );
        assert_eq!(
            startup_summary(&[metric("p90", 500.0, "ms")]),
            "startup ? (median), 500.0 ms (p90)"
        );
        assert_eq!(startup_summary(&[]), "startup ? (median), ? (p90)");
    }

    #[test]
    fn command_names_the_benchmark_task_and_test() {
        assert_eq!(
            command("com.example.StartupBenchmark", "startup"),
            ":app:connectedBenchmarkReleaseAndroidTest -P android.testInstrumentationRunnerArguments.class=com.example.StartupBenchmark#startup"
        );
    }

    #[test]
    fn trace_path_uses_forward_slashes() {
        assert_eq!(
            trace_path("app", "com.example.StartupBenchmark_startup"),
            "app/build/outputs/connected_android_test_additional_output/com.example.StartupBenchmark_startup.trace"
        );
        assert_eq!(
            trace_path(r"app\bench", r"Startup#startup"),
            "app/bench/build/outputs/connected_android_test_additional_output/Startup#startup.trace"
        );
    }

    #[test]
    fn compare_reports_regressions_sorted() {
        let before = vec![
            metric("startupMs", 400.0, "ms"),
            metric("frameMs", 100.0, "ms"),
        ];
        let after = vec![
            metric("startupMs", 450.0, "ms"),
            metric("frameMs", 130.0, "ms"),
        ];
        assert_eq!(
            compare(&before, &after),
            vec![
                "frameMs: 100.0 -> 130.0 (+30.0%)".to_string(),
                "startupMs: 400.0 -> 450.0 (+12.5%)".to_string(),
            ]
        );
    }

    #[test]
    fn compare_ignores_small_changes_and_improvements() {
        let before = vec![metric("startupMs", 400.0, "ms")];
        // +2.5 percent is inside the noise threshold.
        assert!(compare(&before, &[metric("startupMs", 410.0, "ms")]).is_empty());
        // Exactly +5 percent is not "more than 5".
        assert!(compare(&before, &[metric("startupMs", 420.0, "ms")]).is_empty());
        // Faster is not a regression.
        assert!(compare(&before, &[metric("startupMs", 300.0, "ms")]).is_empty());
    }

    #[test]
    fn compare_skips_new_and_missing_metrics() {
        let before = vec![metric("startupMs", 400.0, "ms")];
        let after = vec![
            metric("startupMs", 450.0, "ms"),
            metric("newMetric", 10.0, "ms"),
        ];
        assert_eq!(
            compare(&before, &after),
            vec!["startupMs: 400.0 -> 450.0 (+12.5%)".to_string()]
        );
        // The reverse direction has no growth and a metric only in `before`.
        assert!(compare(&after, &before).is_empty());
    }

    #[test]
    fn summary_counts_metrics() {
        assert_eq!(summary(&[]), "0 metric(s) measured");
        assert_eq!(
            summary(&[
                metric("startupMs", 420.5, "ms"),
                metric("p90", 500.0, "ms"),
                metric("frameMs", 8.0, "ms"),
            ]),
            "3 metric(s) measured"
        );
    }
}
