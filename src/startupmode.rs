//! Startup measurement modes: cold, hot and warm.
//!
//! A startup measurement is one `am start -W` run tagged with the mode it was
//! taken in. Cold runs force-stop the app first, hot and warm runs reuse the
//! running process, so the mode decides which launch arguments are used and
//! must be retained on every recorded measurement:
//!
//! ```text
//! startup=420.5 mode=cold
//! ```
//!
//! The same module parses the `ThisTime`/`TotalTime` lines that `am start -W`
//! prints, and summarizes a set of records for the startup tool window.

/// Parse a measurement mode: `cold`, `hot` or `warm`, case-insensitive.
///
/// Surrounding whitespace is ignored; anything else is not a mode.
pub fn parse(text: &str) -> Option<String> {
    let mode = text.trim().to_ascii_lowercase();
    match mode.as_str() {
        "cold" | "hot" | "warm" => Some(mode),
        _ => None,
    }
}

/// Launch arguments for `am start -W` in the given mode.
///
/// A cold run must force-stop the app (`-S`) so it starts from scratch; hot and
/// warm runs measure an already-running process and only need `-W` to wait for
/// the result. Unknown modes get no arguments rather than a guessed mode.
pub fn measure_args(mode: &str) -> Vec<String> {
    match parse(mode).as_deref() {
        Some("cold") => vec!["-W".to_owned(), "-S".to_owned()],
        Some("hot") | Some("warm") => vec!["-W".to_owned()],
        _ => Vec::new(),
    }
}

/// Record one measurement as `startup=<ms> mode=<mode>`.
///
/// The mode is canonicalized so the same run recorded as `Cold` or ` cold `
/// groups with every other cold measurement.
pub fn record(mode: &str, ms: f64) -> String {
    let mode = parse(mode).unwrap_or_else(|| mode.trim().to_owned());
    format!("startup={} mode={}", format_ms(ms), mode)
}

/// Parse a line produced by [`record`].
///
/// Tokens are scanned instead of split positionally so extra fields around the
/// pair do not break an otherwise valid record. A missing or non-numeric
/// measurement, or an unknown mode, is rejected rather than guessed.
pub fn parse_record(text: &str) -> Option<(String, f64)> {
    let mut mode = None;
    let mut ms = None;
    for token in text.split_whitespace() {
        if let Some(value) = token.strip_prefix("startup=") {
            ms = value.parse::<f64>().ok().filter(|value| value.is_finite());
        } else if let Some(value) = token.strip_prefix("mode=") {
            mode = parse(value);
        }
    }
    Some((mode?, ms?))
}

/// Parse `ThisTime:`/`TotalTime:` from `am start -W` output.
///
/// TotalTime covers the whole launch while ThisTime only covers the last
/// activity, so TotalTime wins when both are present. The label says which
/// line was used: `("total", 500.0)` or `("this", 420.0)`.
pub fn parse_this_time(output: &str) -> Option<(String, f64)> {
    let mut this_time = None;
    let mut total_time = None;
    for line in output.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("TotalTime:") {
            total_time = parse_ms(value);
        } else if let Some(value) = line.strip_prefix("ThisTime:") {
            this_time = parse_ms(value);
        }
    }
    if let Some(ms) = total_time {
        Some(("total".to_owned(), ms))
    } else {
        this_time.map(|ms| ("this".to_owned(), ms))
    }
}

/// One-line summary of all measurements, sorted by mode.
///
/// Sorting makes the line stable no matter the order the runs finished in:
/// `3 measurement(s): cold 500.0, hot 120.0, warm 300.0`.
pub fn summary(records: &[(String, f64)]) -> String {
    let mut sorted: Vec<&(String, f64)> = records.iter().collect();
    sorted.sort_by(|left, right| left.0.cmp(&right.0));

    let mut text = format!("{} measurement(s):", sorted.len());
    for (index, (mode, ms)) in sorted.iter().enumerate() {
        text.push_str(if index == 0 { " " } else { ", " });
        text.push_str(mode);
        text.push(' ');
        text.push_str(&format_ms(*ms));
    }
    text
}

/// Milliseconds with at least one decimal.
///
/// Whole-millisecond values are common, and a bare `500` in a record or summary
/// reads like a count instead of a duration. Non-finite values are left alone.
fn format_ms(ms: f64) -> String {
    let text = format!("{ms}");
    if !ms.is_finite() || text.contains('.') {
        text
    } else {
        format!("{text}.0")
    }
}

/// Parse the milliseconds after a timing label.
///
/// `am start -W` prints bare numbers, but wrappers sometimes append the unit,
/// so the first token is used and a trailing `ms` is dropped.
fn parse_ms(text: &str) -> Option<f64> {
    let token = text.split_whitespace().next()?;
    let token = token.trim_end_matches("ms");
    token.parse::<f64>().ok().filter(|ms| ms.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_modes_case_insensitively() {
        assert_eq!(parse("cold").as_deref(), Some("cold"));
        assert_eq!(parse(" HOT ").as_deref(), Some("hot"));
        assert_eq!(parse("Warm").as_deref(), Some("warm"));
        assert_eq!(parse("coldish"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn measure_args_follow_the_mode() {
        assert_eq!(measure_args("cold"), vec!["-W", "-S"]);
        assert_eq!(measure_args("hot"), vec!["-W"]);
        assert_eq!(measure_args("warm"), vec!["-W"]);
        assert!(measure_args("unknown").is_empty());
    }

    #[test]
    fn records_mode_with_the_measurement() {
        assert_eq!(record("cold", 420.5), "startup=420.5 mode=cold");
        assert_eq!(record("HOT", 120.0), "startup=120.0 mode=hot");
    }

    #[test]
    fn parses_records_and_rejects_malformed_lines() {
        assert_eq!(
            parse_record("startup=420.5 mode=cold"),
            Some(("cold".to_owned(), 420.5))
        );
        assert_eq!(parse_record("startup=abc mode=cold"), None);
        assert_eq!(parse_record("startup=420.5"), None);
        assert_eq!(parse_record("mode=cold"), None);
        assert_eq!(parse_record("startup=420.5 mode=sideways"), None);
    }

    #[test]
    fn prefers_total_time_over_this_time() {
        let output = "Starting: Intent\nThisTime: 420\nTotalTime: 500\nWaitTime: 520";
        assert_eq!(parse_this_time(output), Some(("total".to_owned(), 500.0)));
        assert_eq!(
            parse_this_time("ThisTime: 420"),
            Some(("this".to_owned(), 420.0))
        );
        assert_eq!(parse_this_time("WaitTime: 520"), None);
    }

    #[test]
    fn summarizes_sorted_by_mode() {
        let records = vec![
            ("warm".to_owned(), 300.0),
            ("cold".to_owned(), 500.0),
            ("hot".to_owned(), 120.0),
        ];
        assert_eq!(
            summary(&records),
            "3 measurement(s): cold 500.0, hot 120.0, warm 300.0"
        );
    }

    #[test]
    fn empty_inputs_are_empty() {
        assert_eq!(summary(&[]), "0 measurement(s):");
        assert_eq!(parse_record(""), None);
        assert_eq!(parse_this_time(""), None);
        assert!(measure_args("").is_empty());
    }
}
