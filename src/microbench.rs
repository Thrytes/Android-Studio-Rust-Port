//! AndroidX microbenchmark output: parsing, formatting and comparison.
//!
//! `connectedAndroidTest` prints one line per benchmark with its iteration
//! count, median time and measurement unit. The IDE shows those medians in a
//! readable unit and flags entries that got slower between runs, so this
//! module owns the text work for that panel. Everything is std only and never
//! panics on bad input.

/// One benchmark line: name, iterations, median in nanoseconds and the unit
/// the runner reported the median in.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchmarkResult {
    pub name: String,
    pub iterations: u32,
    pub median_ns: f64,
    pub unit: String,
}

/// A 10 percent regression counts as slower in [`summary`].
const SUMMARY_THRESHOLD: f32 = 0.1;

/// Nanoseconds in one unit token, or `None` for an unknown unit.
fn unit_factor(unit: &str) -> Option<f64> {
    match unit {
        "ns" => Some(1.0),
        "us" | "µs" => Some(1_000.0),
        "ms" => Some(1_000_000.0),
        "s" => Some(1_000_000_000.0),
        _ => None,
    }
}

/// Parse benchmark lines, sorted by name.
///
/// Each line looks like `Benchmark: name iterations=10 median=1234.5 ns`.
/// Lines that do not start with `Benchmark:` or lack a name or median are
/// skipped; unknown `key=value` fields are ignored.
pub fn parse(text: &str) -> Vec<BenchmarkResult> {
    let mut results: Vec<BenchmarkResult> = text.lines().filter_map(parse_line).collect();
    results.sort_by(|a, b| a.name.cmp(&b.name));
    results
}

/// Parse one benchmark line, or `None` when it is not a benchmark record.
fn parse_line(line: &str) -> Option<BenchmarkResult> {
    let rest = line.trim().strip_prefix("Benchmark:")?;
    let tokens: Vec<&str> = rest.split_whitespace().collect();

    // The name runs until the first key=value pair, so names with spaces stay
    // intact instead of being cut at the first whitespace.
    let fields_start = tokens.iter().position(|token| token.contains('='))?;
    let name = tokens[..fields_start].join(" ");
    if name.is_empty() {
        return None;
    }

    let mut iterations = 0;
    let mut median = None;
    let mut index = fields_start;
    while index < tokens.len() {
        let token = tokens[index];
        index += 1;
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        match key {
            "iterations" => iterations = value.parse().ok()?,
            "median" => {
                let (number, glued) = median_parts(value)?;
                // The unit is either glued to the number (`1234.5ns`) or the
                // token right after it (`1234.5 ns`).
                let unit = if !glued.is_empty() {
                    glued.to_string()
                } else if let Some(next) =
                    tokens.get(index).filter(|next| unit_factor(next).is_some())
                {
                    index += 1;
                    (*next).to_string()
                } else {
                    "ns".to_string()
                };
                let factor = unit_factor(&unit).unwrap_or(1.0);
                median = Some((number * factor, unit));
            }
            _ => {}
        }
    }

    let (median_ns, unit) = median?;
    Some(BenchmarkResult {
        name,
        iterations,
        median_ns,
        unit,
    })
}

/// Split a median value into its number and an optional glued unit suffix.
///
/// The plain form is parsed first so scientific notation such as `1e3` keeps
/// working and is not mistaken for the unit `e3`.
fn median_parts(value: &str) -> Option<(f64, &str)> {
    if let Ok(number) = value.parse::<f64>() {
        return Some((number, ""));
    }
    let end = value.find(|c: char| c.is_ascii_alphabetic() || c == 'µ')?;
    let number = value[..end].parse().ok()?;
    Some((number, &value[end..]))
}

/// Format a nanosecond value with the largest readable unit.
///
/// Four-digit nanosecond values stay in `ns` because one decimal of a
/// microsecond is 100 ns - coarser than the jitter a microbenchmark measures.
/// Microseconds then run up to a millisecond.
pub fn format_ns(ns: f64) -> String {
    if ns < 10_000.0 {
        format!("{ns:.1} ns")
    } else if ns < 1_000_000.0 {
        format!("{:.1} us", ns / 1_000.0)
    } else {
        format!("{:.1} ms", ns / 1_000_000.0)
    }
}

/// Whether `b` is more than `threshold` slower than `a`.
///
/// `threshold` is a fraction, so `0.1` means 10 percent. The comparison is
/// strict: a change of exactly the threshold is not flagged.
pub fn slower(a: &BenchmarkResult, b: &BenchmarkResult, threshold: f32) -> bool {
    let allowed = a.median_ns * (1.0 + f64::from(threshold));
    b.median_ns > allowed
}

/// Median of `samples`, averaging the middle pair for even counts.
///
/// Returns `0.0` for an empty slice. The input is not modified.
pub fn median_of(samples: &[f64]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        (sorted[middle - 1] + sorted[middle]) / 2.0
    } else {
        sorted[middle]
    }
}

/// Gradle command that runs one benchmark class on a connected device.
pub fn command(class: &str) -> String {
    format!(":benchmark:connectedAndroidTest --tests {class}")
}

/// One-line summary: total benchmarks and how many got slower.
///
/// Entries are compared in name order, each against the one before it, using
/// the same 10 percent threshold as the results panel.
pub fn summary(results: &[BenchmarkResult]) -> String {
    let mut sorted: Vec<&BenchmarkResult> = results.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let slower_count = sorted
        .windows(2)
        .filter(|pair| slower(pair[0], pair[1], SUMMARY_THRESHOLD))
        .count();
    format!("{} benchmark(s), {} slower", sorted.len(), slower_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(name: &str, median_ns: f64) -> BenchmarkResult {
        BenchmarkResult {
            name: name.to_string(),
            iterations: 1,
            median_ns,
            unit: "ns".to_string(),
        }
    }

    #[test]
    fn parse_sorts_by_name() {
        let text = "Benchmark: zeta iterations=20 median=2000.0 ns\n\
                    Benchmark: alpha iterations=10 median=1000.0 ns";
        let parsed = parse(text);
        assert_eq!(
            parsed.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            vec!["alpha", "zeta"]
        );
        assert_eq!(parsed[0].median_ns, 1000.0);
        assert_eq!(parsed[1].median_ns, 2000.0);
    }

    #[test]
    fn parse_keeps_iteration_count() {
        let parsed = parse("Benchmark: com.example.Foo.bench iterations=42 median=1234.5 ns");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].iterations, 42);
        assert_eq!(parsed[0].unit, "ns");
    }

    #[test]
    fn parse_ignores_empty_and_malformed_text() {
        assert!(parse("").is_empty());
        assert!(parse("   \n\n").is_empty());
        assert!(parse("not a benchmark line").is_empty());
        assert!(parse("Benchmark: missing-median iterations=3").is_empty());
    }

    #[test]
    fn formats_each_unit() {
        assert_eq!(format_ns(1234.5), "1234.5 ns");
        assert_eq!(format_ns(12_300.0), "12.3 us");
        assert_eq!(format_ns(1_200_000.0), "1.2 ms");
    }

    #[test]
    fn slower_compares_against_threshold() {
        let base = result("base", 1000.0);
        let ten = result("ten", 1100.0);
        let twenty = result("twenty", 1200.0);
        assert!(slower(&base, &twenty, 0.1));
        // Exactly 10 percent is not *more* than the threshold.
        assert!(!slower(&base, &ten, 0.1));
        assert!(!slower(&base, &twenty, 0.25));
        assert!(!slower(&twenty, &base, 0.1));
    }

    #[test]
    fn median_handles_odd_even_and_empty() {
        assert_eq!(median_of(&[3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median_of(&[4.0, 1.0, 3.0, 2.0]), 2.5);
        assert_eq!(median_of(&[]), 0.0);
    }

    #[test]
    fn command_targets_the_benchmark_module() {
        assert_eq!(
            command("com.example.BenchmarkTest"),
            ":benchmark:connectedAndroidTest --tests com.example.BenchmarkTest"
        );
    }

    #[test]
    fn summary_counts_consecutive_regressions_by_name() {
        let results = vec![
            result("charlie", 1300.0),
            result("alpha", 1000.0),
            result("bravo", 1300.0),
        ];
        // Sorted: alpha 1000 -> bravo 1300 (30 percent slower) -> charlie 1300.
        assert_eq!(summary(&results), "3 benchmark(s), 1 slower");
        assert_eq!(summary(&[]), "0 benchmark(s), 0 slower");
    }
}
