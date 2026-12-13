//! Benchmark compilation modes for the startup benchmark.
//!
//! Each benchmark run picks one compilation mode and records the startup
//! metric together with that mode, so results from different modes can be
//! compared later without re-running the benchmark.

/// Compilation mode used for a startup benchmark run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Cold build with no incremental state.
    Full,
    /// Warm build reusing incremental state.
    Warm,
    /// Build with profiling enabled.
    Profile,
}

impl Mode {
    /// Lowercase name used in recorded results and summaries.
    fn name(self) -> &'static str {
        match self {
            Mode::Full => "full",
            Mode::Warm => "warm",
            Mode::Profile => "profile",
        }
    }

    /// Compiler flag that selects this mode for the benchmark.
    fn flag(self) -> &'static str {
        match self {
            // Full mode runs the cold path; there is no "--full" flag.
            Mode::Full => "--cold",
            Mode::Warm => "--warm",
            Mode::Profile => "--profile",
        }
    }
}

/// Parse a mode name, case-insensitively: `"full"`, `"warm"` or `"profile"`.
pub fn parse_mode(text: &str) -> Option<Mode> {
    match text.trim().to_ascii_lowercase().as_str() {
        "full" => Some(Mode::Full),
        "warm" => Some(Mode::Warm),
        "profile" => Some(Mode::Profile),
        _ => None,
    }
}

/// Benchmark arguments for `mode`.
///
/// Only the mode flag is passed; iteration count is a benchmark default, not
/// part of the mode selection.
pub fn args(mode: Mode) -> Vec<String> {
    vec![mode.flag().to_string()]
}

/// Format a metric with at least one decimal so whole numbers still read as
/// measurements (`500.0`, not `500`).
fn metric_text(metric: f64) -> String {
    let mut text = metric.to_string();
    if !text.contains('.') && text.chars().all(|c| c.is_ascii_digit() || c == '-') {
        text.push_str(".0");
    }
    text
}

/// Recorded result line for one benchmark run, e.g. `startupMs=420.5 mode=warm`.
pub fn record(mode: Mode, metric: f64) -> String {
    format!("startupMs={} mode={}", metric_text(metric), mode.name())
}

/// Parse a recorded result line back into its mode and startup metric.
pub fn parse_result(text: &str) -> Option<(Mode, f64)> {
    let mut metric = None;
    let mut mode = None;
    for token in text.split_whitespace() {
        if let Some(value) = token.strip_prefix("startupMs=") {
            metric = Some(value.parse::<f64>().ok()?);
        } else if let Some(value) = token.strip_prefix("mode=") {
            mode = Some(parse_mode(value)?);
        }
    }
    Some((mode?, metric?))
}

/// One-line summary of several results, sorted by startup metric.
pub fn summary(results: &[(Mode, f64)]) -> String {
    let mut sorted = results.to_vec();
    // Benchmarks are compared by startup time; total_cmp keeps the order
    // deterministic even if a broken run reports NaN.
    sorted.sort_by(|a, b| a.1.total_cmp(&b.1));
    let entries: Vec<String> = sorted
        .iter()
        .map(|(mode, metric)| format!("{} {}", mode.name(), metric_text(*metric)))
        .collect();
    if entries.is_empty() {
        return "0 result(s):".to_string();
    }
    format!("{} result(s): {}", entries.len(), entries.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mode_names_case_insensitively() {
        assert_eq!(parse_mode("full"), Some(Mode::Full));
        assert_eq!(parse_mode("WARM"), Some(Mode::Warm));
        assert_eq!(parse_mode("Profile"), Some(Mode::Profile));
    }

    #[test]
    fn rejects_unknown_modes() {
        for text in ["", "fast", "cold", "warm-ish"] {
            assert_eq!(parse_mode(text), None, "{text:?}");
        }
    }

    #[test]
    fn args_select_mode_flag() {
        assert_eq!(args(Mode::Full), vec!["--cold"]);
        assert_eq!(args(Mode::Warm), vec!["--warm"]);
        assert_eq!(args(Mode::Profile), vec!["--profile"]);
    }

    #[test]
    fn records_metric_and_mode() {
        assert_eq!(record(Mode::Warm, 420.5), "startupMs=420.5 mode=warm");
        assert_eq!(record(Mode::Full, 500.0), "startupMs=500.0 mode=full");
    }

    #[test]
    fn parses_recorded_result() {
        assert_eq!(
            parse_result("startupMs=420.5 mode=warm"),
            Some((Mode::Warm, 420.5))
        );
        // Token order does not matter; the recorded format is just convenient.
        assert_eq!(
            parse_result("mode=profile startupMs=450"),
            Some((Mode::Profile, 450.0))
        );
    }

    #[test]
    fn rejects_malformed_results() {
        for text in [
            "",
            "startupMs=420.5",
            "mode=warm",
            "startupMs=fast mode=warm",
            "startupMs=420.5 mode=turbo",
        ] {
            assert_eq!(parse_result(text), None, "{text:?}");
        }
    }

    #[test]
    fn summary_sorts_by_metric() {
        let results = [
            (Mode::Warm, 420.5),
            (Mode::Full, 500.0),
            (Mode::Profile, 450.0),
        ];
        assert_eq!(
            summary(&results),
            "3 result(s): warm 420.5, profile 450.0, full 500.0"
        );
    }

    #[test]
    fn summary_handles_no_results() {
        assert_eq!(summary(&[]), "0 result(s):");
    }
}
