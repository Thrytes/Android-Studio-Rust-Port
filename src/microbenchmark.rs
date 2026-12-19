//! Microbenchmark execution results for AndroidX Benchmark (catalog RS-622).
//!
//! A microbenchmark is an on-device JUnit test that runs one small piece of
//! code many times through `androidx.benchmark`. Every measured metric is
//! reported with its raw per-iteration samples, and the IDE receives that
//! stream as text. This module turns the stream into a model: it groups the
//! samples per benchmark method, counts the iterations and summarizes each
//! metric in the unit its name implies.
//!
//! # Line format
//!
//! ```text
//! <Class>#<method> <metric>: <sample>[, <sample>]...
//! ```
//!
//! - `<Class>` is the class declaring the benchmark, qualified or not
//!   (`com.example.StringBenchmark` or `StringBenchmark`). It must be one
//!   word.
//! - `#` separates the class from the benchmark method.
//! - `<metric>` is the measure name, e.g. `timeNs`, `allocationCount` or
//!   `frameDurationCpuMs`. It must be one word too.
//! - The samples after `:` are the per-iteration values, separated by commas,
//!   whitespace, or both. Repeated lines for one metric append their samples
//!   in arrival order.
//!
//! ```text
//! com.example.StringBenchmark#concat timeNs: 152.25, 149.0, 151.5
//! com.example.StringBenchmark#concat allocationCount: 0 0 1
//! com.example.ListBenchmark#contains timeNs: 810.0 800.0
//! ```
//!
//! Blank lines are ignored. A line that does not fit the shape is skipped,
//! and a sample that is not a finite number is dropped on its own, so a partly
//! damaged line still contributes its good values. Nothing here panics on
//! malformed input.
//!
//! # Measurement units
//!
//! The unit is derived from the metric name (see
//! [`MeasurementUnit::for_metric`]): `...Ns` is a nanosecond time, `...Ms` a
//! millisecond time, `allocationCount` a number of allocations, `...Bytes` a
//! byte count, and everything else a plain count. Formatting scales a time to
//! ns, µs, ms or s and a byte count to B, KiB, MiB or GiB.

/// The measurement unit implied by a metric name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeasurementUnit {
    /// Wall-clock time in nanoseconds (`timeNs`).
    Nanoseconds,
    /// Wall-clock time in milliseconds (`frameDurationCpuMs`, `startupTimingMs`).
    Milliseconds,
    /// Number of allocations (`allocationCount`).
    Allocations,
    /// Byte count (`byteCount`, `memoryUsageBytes`).
    Bytes,
    /// Any other unitless count.
    Count,
}

impl MeasurementUnit {
    /// Infer the unit from a metric name.
    ///
    /// A name ending in `Ns` is [`MeasurementUnit::Nanoseconds`], one ending
    /// in `Ms` is [`MeasurementUnit::Milliseconds`], `allocationCount` is
    /// [`MeasurementUnit::Allocations`], a name ending in `Bytes` is
    /// [`MeasurementUnit::Bytes`], and anything else is
    /// [`MeasurementUnit::Count`].
    pub fn for_metric(metric: &str) -> MeasurementUnit {
        if metric.ends_with("Ns") {
            MeasurementUnit::Nanoseconds
        } else if metric.ends_with("Ms") {
            MeasurementUnit::Milliseconds
        } else if metric == "allocationCount" {
            MeasurementUnit::Allocations
        } else if metric.ends_with("Bytes") {
            MeasurementUnit::Bytes
        } else {
            MeasurementUnit::Count
        }
    }

    /// The short symbol shown next to a value: `ns`, `ms`, `alloc`, `B`, or
    /// an empty string for a plain count.
    pub fn symbol(self) -> &'static str {
        match self {
            MeasurementUnit::Nanoseconds => "ns",
            MeasurementUnit::Milliseconds => "ms",
            MeasurementUnit::Allocations => "alloc",
            MeasurementUnit::Bytes => "B",
            MeasurementUnit::Count => "",
        }
    }

    /// True for the two time units (`ns` and `ms`).
    pub fn is_time(self) -> bool {
        matches!(
            self,
            MeasurementUnit::Nanoseconds | MeasurementUnit::Milliseconds
        )
    }

    /// Format one value in this unit.
    ///
    /// Times are scaled to a readable unit (see [`format_time_ns`] and
    /// [`format_time_ms`]), byte counts to KiB/MiB/GiB, allocations and plain
    /// counts as whole numbers when possible. A non-finite value renders as
    /// `"--"`.
    pub fn format(self, value: f64) -> String {
        if !value.is_finite() {
            return "--".to_string();
        }
        match self {
            MeasurementUnit::Nanoseconds => format_time_ns(value),
            MeasurementUnit::Milliseconds => format_time_ms(value),
            MeasurementUnit::Allocations => format!("{value:.0} alloc"),
            MeasurementUnit::Bytes => format_bytes(value),
            MeasurementUnit::Count => format_count(value),
        }
    }
}

/// Format a nanosecond time, scaling it for readability.
///
/// Below one microsecond the value stays in `ns`, below one millisecond it
/// becomes `µs`, below one second `ms`, and anything larger `s`. Two decimals
/// are kept. A non-finite value renders as `"--"`.
pub fn format_time_ns(ns: f64) -> String {
    if !ns.is_finite() {
        return "--".to_string();
    }
    let abs = ns.abs();
    if abs < 1_000.0 {
        format!("{ns:.2} ns")
    } else if abs < 1_000_000.0 {
        format!("{:.2} µs", ns / 1_000.0)
    } else if abs < 1_000_000_000.0 {
        format!("{:.2} ms", ns / 1_000_000.0)
    } else {
        format!("{:.2} s", ns / 1_000_000_000.0)
    }
}

/// Format a millisecond time: below one second in `ms`, otherwise in `s`.
///
/// A non-finite value renders as `"--"`.
pub fn format_time_ms(ms: f64) -> String {
    if !ms.is_finite() {
        return "--".to_string();
    }
    if ms.abs() < 1_000.0 {
        format!("{ms:.2} ms")
    } else {
        format!("{:.2} s", ms / 1_000.0)
    }
}

/// One kibibyte, the step of the byte formatting.
const KIB: f64 = 1024.0;

/// Format a byte count: `B`, then `KiB`, `MiB` and `GiB` in binary steps.
///
/// A non-finite value renders as `"--"`.
pub fn format_bytes(bytes: f64) -> String {
    if !bytes.is_finite() {
        return "--".to_string();
    }
    let abs = bytes.abs();
    if abs < KIB {
        format!("{bytes:.0} B")
    } else if abs < KIB * KIB {
        format!("{:.1} KiB", bytes / KIB)
    } else if abs < KIB * KIB * KIB {
        format!("{:.1} MiB", bytes / (KIB * KIB))
    } else {
        format!("{:.1} GiB", bytes / (KIB * KIB * KIB))
    }
}

/// Format a plain count: whole numbers without decimals, fractions with two.
///
/// A non-finite value renders as `"--"`.
pub fn format_count(value: f64) -> String {
    if !value.is_finite() {
        return "--".to_string();
    }
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    }
}

/// Summary statistics of one metric's iteration samples.
#[derive(Debug, Clone, PartialEq)]
pub struct Stats {
    /// Number of finite samples (iterations).
    pub count: usize,
    /// Smallest sample.
    pub min: f64,
    /// Largest sample.
    pub max: f64,
    /// Arithmetic mean.
    pub mean: f64,
    /// Middle value: the odd middle sample, or the mean of the two middle
    /// samples for an even count.
    pub median: f64,
    /// Population standard deviation (divides by `count`).
    pub stddev: f64,
}

impl Stats {
    /// Compute the statistics over the finite samples, or `None` when there
    /// are none.
    ///
    /// Non-finite samples are ignored. The mean and variance are accumulated
    /// incrementally (Welford's method) so very large values do not overflow
    /// the running sum, and the median divides before adding so two huge
    /// middle samples cannot overflow either.
    pub fn from_samples(samples: &[f64]) -> Option<Stats> {
        let mut finite: Vec<f64> = Vec::with_capacity(samples.len());
        let mut count = 0usize;
        let mut mean = 0.0f64;
        let mut m2 = 0.0f64;
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        for &sample in samples {
            if !sample.is_finite() {
                continue;
            }
            finite.push(sample);
            count += 1;
            let delta = sample - mean;
            mean += delta / count as f64;
            m2 += delta * (sample - mean);
            if sample < min {
                min = sample;
            }
            if sample > max {
                max = sample;
            }
        }
        if count == 0 {
            return None;
        }
        let stddev = (m2 / count as f64).max(0.0).sqrt();
        finite.sort_by(|left, right| left.total_cmp(right));
        let median = if count % 2 == 1 {
            finite[count / 2]
        } else {
            finite[count / 2 - 1] / 2.0 + finite[count / 2] / 2.0
        };
        Some(Stats {
            count,
            min,
            max,
            mean,
            median,
            stddev,
        })
    }

    /// The coefficient of variation (`stddev / |mean|`), or `None` when the
    /// mean is zero.
    pub fn relative_deviation(&self) -> Option<f64> {
        if self.mean == 0.0 {
            None
        } else {
            Some(self.stddev / self.mean.abs())
        }
    }
}

/// One parsed metric line: who measured what, with which samples.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricLine {
    /// Class declaring the benchmark, as written in the line.
    pub class_name: String,
    /// Benchmark method.
    pub method: String,
    /// Metric name, e.g. `timeNs`.
    pub metric: String,
    /// Per-iteration samples, in the order they appeared.
    pub samples: Vec<f64>,
}

impl MetricLine {
    /// `Class#method`, the identity the line belongs to.
    pub fn benchmark(&self) -> String {
        format!("{}#{}", self.class_name, self.method)
    }

    /// The unit implied by the metric name.
    pub fn unit(&self) -> MeasurementUnit {
        MeasurementUnit::for_metric(&self.metric)
    }

    /// Number of samples on this line.
    pub fn iterations(&self) -> usize {
        self.samples.len()
    }
}

/// Parse one line of the benchmark output.
///
/// The accepted shape is documented on the module. Returns `None` for a blank
/// line, a line without `#` or `:`, an empty class, method or metric, a class
/// or metric containing whitespace, or a line whose samples are all missing or
/// non-finite. Never panics.
pub fn parse_line(line: &str) -> Option<MetricLine> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let hash = line.find('#')?;
    let class_name = line[..hash].trim();
    if class_name.is_empty() || class_name.chars().any(char::is_whitespace) {
        return None;
    }
    let after_hash = line[hash + 1..].trim_start();
    let method_end = after_hash
        .find(char::is_whitespace)
        .unwrap_or(after_hash.len());
    let method = &after_hash[..method_end];
    if method.is_empty() {
        return None;
    }
    let after_method = after_hash[method_end..].trim_start();
    let colon = after_method.find(':')?;
    let metric = after_method[..colon].trim();
    if metric.is_empty() || metric.chars().any(char::is_whitespace) {
        return None;
    }
    let samples = parse_samples(&after_method[colon + 1..]);
    if samples.is_empty() {
        return None;
    }
    Some(MetricLine {
        class_name: class_name.to_string(),
        method: method.to_string(),
        metric: metric.to_string(),
        samples,
    })
}

/// Read the samples after the colon: split on commas and whitespace, keep the
/// tokens that parse as finite numbers, drop everything else.
fn parse_samples(text: &str) -> Vec<f64> {
    text.split(|character: char| character == ',' || character.is_whitespace())
        .filter(|token| !token.is_empty())
        .filter_map(|token| token.parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .collect()
}

/// One metric of one benchmark with its per-iteration samples in arrival
/// order.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricResult {
    /// Metric name, e.g. `timeNs`.
    pub metric: String,
    /// Every sample reported for this metric, across repeated lines.
    pub samples: Vec<f64>,
}

impl MetricResult {
    /// The unit implied by the metric name.
    pub fn unit(&self) -> MeasurementUnit {
        MeasurementUnit::for_metric(&self.metric)
    }

    /// Number of samples - the effective iteration count of this metric.
    pub fn iterations(&self) -> usize {
        self.samples.len()
    }

    /// Summary statistics, or `None` without samples.
    pub fn stats(&self) -> Option<Stats> {
        Stats::from_samples(&self.samples)
    }

    /// The median sample, or `None` without samples.
    pub fn median(&self) -> Option<f64> {
        self.stats().map(|stats| stats.median)
    }

    /// The median rendered with its unit, or `None` without samples.
    pub fn formatted_median(&self) -> Option<String> {
        self.median().map(|median| self.unit().format(median))
    }

    /// True when the run is too noisy to trust: at least three samples and a
    /// coefficient of variation above 10 percent.
    pub fn is_noisy(&self) -> bool {
        match self.stats() {
            Some(stats) if stats.count >= 3 => stats
                .relative_deviation()
                .map_or(false, |deviation| deviation > 0.10),
            _ => false,
        }
    }
}

/// All metrics reported for one benchmark method.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchmarkResult {
    /// Class declaring the benchmark.
    pub class_name: String,
    /// Benchmark method.
    pub method: String,
    /// Metrics in first-seen order.
    pub metrics: Vec<MetricResult>,
}

impl BenchmarkResult {
    /// `Class#method`, as shown in the results tree.
    pub fn display_name(&self) -> String {
        format!("{}#{}", self.class_name, self.method)
    }

    /// Find one metric by name.
    pub fn metric(&self, metric: &str) -> Option<&MetricResult> {
        self.metrics.iter().find(|entry| entry.metric == metric)
    }

    /// Total samples across every metric.
    pub fn total_iterations(&self) -> usize {
        self.metrics.iter().map(MetricResult::iterations).sum()
    }
}

/// The result of parsing a whole output stream.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParseReport {
    /// Benchmarks in first-seen order, each with its metrics in first-seen
    /// order.
    pub benchmarks: Vec<BenchmarkResult>,
    /// Every line handed to the parser, blank ones included.
    pub lines_read: usize,
    /// Non-blank lines that did not fit the format.
    pub lines_skipped: usize,
}

impl ParseReport {
    /// Total samples across every metric - the effective iteration count of
    /// the run.
    pub fn iterations(&self) -> usize {
        self.benchmarks
            .iter()
            .map(BenchmarkResult::total_iterations)
            .sum()
    }

    /// True when no benchmark line was recognized.
    pub fn is_empty(&self) -> bool {
        self.benchmarks.is_empty()
    }

    /// Find a benchmark by class and method.
    pub fn benchmark(&self, class_name: &str, method: &str) -> Option<&BenchmarkResult> {
        self.benchmarks
            .iter()
            .find(|entry| entry.class_name == class_name && entry.method == method)
    }
}

/// Parse a whole output stream into benchmarks and metrics.
///
/// Blank lines are read but not counted as skipped, and damaged lines are
/// counted in [`ParseReport::lines_skipped`] instead of aborting the parse.
/// Repeated benchmark identities are merged, and repeated metric lines append
/// their samples. Never panics.
pub fn parse_report(text: &str) -> ParseReport {
    let mut report = ParseReport::default();
    for line in text.lines() {
        report.lines_read += 1;
        let Some(parsed) = parse_line(line) else {
            if !line.trim().is_empty() {
                report.lines_skipped += 1;
            }
            continue;
        };
        let benchmark = benchmark_mut(&mut report.benchmarks, &parsed.class_name, &parsed.method);
        let metric = metric_mut(benchmark, &parsed.metric);
        metric.samples.extend(parsed.samples);
    }
    report
}

/// Find or create the benchmark with this identity.
fn benchmark_mut<'a>(
    benchmarks: &'a mut Vec<BenchmarkResult>,
    class_name: &str,
    method: &str,
) -> &'a mut BenchmarkResult {
    let existing = benchmarks
        .iter()
        .position(|entry| entry.class_name == class_name && entry.method == method);
    let index = match existing {
        Some(index) => index,
        None => {
            benchmarks.push(BenchmarkResult {
                class_name: class_name.to_string(),
                method: method.to_string(),
                metrics: Vec::new(),
            });
            benchmarks.len() - 1
        }
    };
    &mut benchmarks[index]
}

/// Find or create the metric with this name inside one benchmark.
fn metric_mut<'a>(benchmark: &'a mut BenchmarkResult, metric: &str) -> &'a mut MetricResult {
    let existing = benchmark
        .metrics
        .iter()
        .position(|entry| entry.metric == metric);
    let index = match existing {
        Some(index) => index,
        None => {
            benchmark.metrics.push(MetricResult {
                metric: metric.to_string(),
                samples: Vec::new(),
            });
            benchmark.metrics.len() - 1
        }
    };
    &mut benchmark.metrics[index]
}

/// Render the results as one line per metric:
///
/// ```text
/// com.example.StringBenchmark#concat timeNs: 151.50 ns (median of 3 iterations)
/// ```
///
/// The median is shown in the metric's own unit. A metric without samples is
/// skipped; an empty input yields an empty string.
pub fn summarize(benchmarks: &[BenchmarkResult]) -> String {
    let mut lines = Vec::new();
    for benchmark in benchmarks {
        for metric in &benchmark.metrics {
            let Some(stats) = metric.stats() else {
                continue;
            };
            lines.push(format!(
                "{} {}: {} (median of {} iterations)",
                benchmark.display_name(),
                metric.metric,
                metric.unit().format(stats.median),
                stats.count
            ));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(left: f64, right: f64) {
        assert!(
            (left - right).abs() < 1e-9,
            "expected {right}, got {left}"
        );
    }

    fn report_text() -> &'static str {
        "com.example.StringBenchmark#concat timeNs: 152.25, 149.0, 151.5\n\
         com.example.StringBenchmark#concat allocationCount: 0 0 1\n\
         com.example.ListBenchmark#contains timeNs: 810.0 800.0\n"
    }

    #[test]
    fn parse_line_keeps_identity_metric_and_samples() {
        let line =
            parse_line("com.example.StringBenchmark#concat timeNs: 152.25, 149.0, 151.5").unwrap();
        assert_eq!(line.class_name, "com.example.StringBenchmark");
        assert_eq!(line.method, "concat");
        assert_eq!(line.metric, "timeNs");
        assert_eq!(line.samples, vec![152.25, 149.0, 151.5]);
        assert_eq!(line.benchmark(), "com.example.StringBenchmark#concat");
        assert_eq!(line.unit(), MeasurementUnit::Nanoseconds);
        assert_eq!(line.iterations(), 3);
    }

    #[test]
    fn parse_line_accepts_comma_and_whitespace_separators() {
        let line = parse_line("  Bench#run   timeNs: 1,2  3 , 4  ").unwrap();
        assert_eq!(line.samples, vec![1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn parse_line_rejects_malformed_lines() {
        let lines = [
            "",
            "   ",
            "no separator at all",
            "Bench#run",
            "Bench#run timeNs",
            "Bench#run timeNs:",
            "Bench#run timeNs: ,, ",
            "#run timeNs: 1",
            "Bench# timeNs: 1",
            "Bench#run : 1",
            "Bench#run timeNs: NaN",
            "Bench#run timeNs: inf",
            "Bench#run timeNs: not-a-number",
            "Bench run timeNs: 1",
            "com.Foo Bar#run timeNs: 1",
            "Bench#run time Ns: 1",
        ];
        for line in lines {
            assert_eq!(parse_line(line), None, "expected None for {line:?}");
        }
    }

    #[test]
    fn parse_line_drops_non_finite_samples_individually() {
        let line = parse_line("Bench#run timeNs: 1.0, NaN, inf, 2.0, -inf, 1e999").unwrap();
        assert_eq!(line.samples, vec![1.0, 2.0]);
    }

    #[test]
    fn every_prefix_of_a_line_is_handled_without_panicking() {
        let line = "com.example.Bench#run timeNs: 1.5, 2.5";
        for end in 0..=line.len() {
            if line.is_char_boundary(end) {
                let _ = parse_line(&line[..end]);
            }
        }
    }

    #[test]
    fn unicode_garbage_never_panics() {
        for line in [
            "价格#测试 时间: 1, 2",
            "Bench#run µs: 1",
            "🎉#🎉 timeNs: 3",
            "Bench#run timeNs: ٣",
        ] {
            let _ = parse_line(line);
        }
    }

    #[test]
    fn parse_report_groups_metrics_under_their_benchmark() {
        let report = parse_report(report_text());
        assert_eq!(report.benchmarks.len(), 2);
        assert_eq!(
            report.benchmarks[0].display_name(),
            "com.example.StringBenchmark#concat"
        );
        assert_eq!(report.benchmarks[0].metrics.len(), 2);
        assert_eq!(report.benchmarks[0].metrics[0].metric, "timeNs");
        assert_eq!(
            report.benchmarks[1].display_name(),
            "com.example.ListBenchmark#contains"
        );
        assert_eq!(report.lines_read, 3);
        assert_eq!(report.lines_skipped, 0);
    }

    #[test]
    fn repeated_metric_lines_append_samples_in_order() {
        let report = parse_report("Bench#run timeNs: 3\nBench#run timeNs: 1, 2\n");
        assert_eq!(report.benchmarks.len(), 1);
        assert_eq!(report.benchmarks[0].metrics.len(), 1);
        assert_eq!(report.benchmarks[0].metrics[0].samples, vec![3.0, 1.0, 2.0]);
        assert_eq!(report.benchmarks[0].metrics[0].iterations(), 3);
    }

    #[test]
    fn parse_report_counts_blank_and_skipped_lines_separately() {
        let report =
            parse_report("Bench#run timeNs: 1\n\ngarbage\n   \nBench#run timeNs: 2\n");
        assert_eq!(report.lines_read, 5);
        assert_eq!(report.lines_skipped, 1);
        assert_eq!(report.iterations(), 2);
    }

    #[test]
    fn empty_report_has_nothing() {
        let report = parse_report("");
        assert!(report.is_empty());
        assert_eq!(report.lines_read, 0);
        assert_eq!(report.lines_skipped, 0);
        assert_eq!(report.iterations(), 0);
        assert_eq!(summarize(&report.benchmarks), "");
    }

    #[test]
    fn benchmarks_with_the_same_method_but_different_classes_stay_separate() {
        let report = parse_report("a.One#run timeNs: 1\nb.Two#run timeNs: 2\n");
        assert_eq!(report.benchmarks.len(), 2);
        assert_eq!(report.benchmarks[0].class_name, "a.One");
        assert_eq!(report.benchmarks[1].class_name, "b.Two");
        assert!(report.benchmark("a.One", "run").is_some());
        assert!(report.benchmark("c.Three", "run").is_none());
    }

    #[test]
    fn stats_of_odd_and_even_sample_counts() {
        let odd = Stats::from_samples(&[3.0, 1.0, 2.0]).unwrap();
        assert_eq!(odd.count, 3);
        assert_eq!(odd.median, 2.0);
        close(odd.mean, 2.0);
        assert_eq!(odd.min, 1.0);
        assert_eq!(odd.max, 3.0);

        let even = Stats::from_samples(&[4.0, 1.0, 3.0, 2.0]).unwrap();
        assert_eq!(even.count, 4);
        close(even.median, 2.5);
        close(even.mean, 2.5);
        close(even.stddev * even.stddev, 1.25);
    }

    #[test]
    fn stats_need_at_least_one_finite_sample() {
        assert_eq!(Stats::from_samples(&[]), None);
        assert_eq!(Stats::from_samples(&[f64::NAN, f64::INFINITY]), None);
    }

    #[test]
    fn stats_ignore_non_finite_samples() {
        let stats = Stats::from_samples(&[1.0, f64::NAN, 3.0, f64::INFINITY]).unwrap();
        assert_eq!(stats.count, 2);
        close(stats.mean, 2.0);
        close(stats.median, 2.0);
    }

    #[test]
    fn stats_survive_huge_values() {
        let stats = Stats::from_samples(&[f64::MAX, f64::MAX]).unwrap();
        assert!(stats.median.is_finite());
        assert!(stats.mean.is_finite());
        assert_eq!(stats.min, f64::MAX);
        assert_eq!(stats.max, f64::MAX);
    }

    #[test]
    fn relative_deviation_is_none_for_a_zero_mean() {
        let stats = Stats::from_samples(&[-1.0, 1.0]).unwrap();
        assert_eq!(stats.mean, 0.0);
        assert_eq!(stats.relative_deviation(), None);
        let other = Stats::from_samples(&[1.0, 3.0]).unwrap();
        close(other.relative_deviation().unwrap(), 0.5);
    }

    #[test]
    fn units_come_from_metric_names() {
        assert_eq!(
            MeasurementUnit::for_metric("timeNs"),
            MeasurementUnit::Nanoseconds
        );
        assert_eq!(
            MeasurementUnit::for_metric("frameDurationCpuMs"),
            MeasurementUnit::Milliseconds
        );
        assert_eq!(
            MeasurementUnit::for_metric("allocationCount"),
            MeasurementUnit::Allocations
        );
        assert_eq!(
            MeasurementUnit::for_metric("memoryUsageBytes"),
            MeasurementUnit::Bytes
        );
        assert_eq!(MeasurementUnit::for_metric("score"), MeasurementUnit::Count);
        assert_eq!(MeasurementUnit::Nanoseconds.symbol(), "ns");
        assert_eq!(MeasurementUnit::Count.symbol(), "");
        assert!(MeasurementUnit::Nanoseconds.is_time());
        assert!(MeasurementUnit::Milliseconds.is_time());
        assert!(!MeasurementUnit::Allocations.is_time());
    }

    #[test]
    fn time_formatting_scales_the_unit() {
        assert_eq!(format_time_ns(999.0), "999.00 ns");
        assert_eq!(format_time_ns(1_500.0), "1.50 µs");
        assert_eq!(format_time_ns(2_000_000.0), "2.00 ms");
        assert_eq!(format_time_ns(2_500_000_000.0), "2.50 s");
        assert_eq!(format_time_ms(12.5), "12.50 ms");
        assert_eq!(format_time_ms(1_500.0), "1.50 s");
        assert_eq!(MeasurementUnit::Nanoseconds.format(1_500.0), "1.50 µs");
        assert_eq!(MeasurementUnit::Milliseconds.format(12.5), "12.50 ms");
    }

    #[test]
    fn byte_formatting_scales_to_binary_units() {
        assert_eq!(format_bytes(512.0), "512 B");
        assert_eq!(format_bytes(2_048.0), "2.0 KiB");
        assert_eq!(format_bytes(3.0 * 1024.0 * 1024.0), "3.0 MiB");
        assert_eq!(format_bytes(2.0 * 1024.0 * 1024.0 * 1024.0), "2.0 GiB");
    }

    #[test]
    fn counts_render_as_whole_numbers_when_possible() {
        assert_eq!(format_count(42.0), "42");
        assert_eq!(format_count(42.5), "42.50");
        assert_eq!(MeasurementUnit::Allocations.format(3.0), "3 alloc");
        assert_eq!(MeasurementUnit::Count.format(42.0), "42");
    }

    #[test]
    fn non_finite_values_render_as_dash() {
        for unit in [
            MeasurementUnit::Nanoseconds,
            MeasurementUnit::Milliseconds,
            MeasurementUnit::Allocations,
            MeasurementUnit::Bytes,
            MeasurementUnit::Count,
        ] {
            assert_eq!(unit.format(f64::NAN), "--");
            assert_eq!(unit.format(f64::INFINITY), "--");
        }
        assert_eq!(format_time_ns(f64::NAN), "--");
        assert_eq!(format_time_ms(f64::INFINITY), "--");
        assert_eq!(format_bytes(f64::INFINITY), "--");
        assert_eq!(format_count(f64::NAN), "--");
    }

    #[test]
    fn noisy_metrics_need_three_samples_and_a_wide_spread() {
        let stable = MetricResult {
            metric: "timeNs".to_string(),
            samples: vec![100.0, 100.0, 100.0],
        };
        assert!(!stable.is_noisy());
        let noisy = MetricResult {
            metric: "timeNs".to_string(),
            samples: vec![100.0, 1.0, 200.0],
        };
        assert!(noisy.is_noisy());
        let short = MetricResult {
            metric: "timeNs".to_string(),
            samples: vec![1.0, 1000.0],
        };
        assert!(!short.is_noisy());
        let empty = MetricResult {
            metric: "timeNs".to_string(),
            samples: Vec::new(),
        };
        assert!(!empty.is_noisy());
        assert_eq!(empty.stats(), None);
        assert_eq!(empty.formatted_median(), None);
    }

    #[test]
    fn summarize_reports_each_metric_with_its_unit() {
        let report = parse_report(report_text());
        let text = summarize(&report.benchmarks);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(
            lines[0],
            "com.example.StringBenchmark#concat timeNs: 151.50 ns (median of 3 iterations)"
        );
        assert_eq!(
            lines[1],
            "com.example.StringBenchmark#concat allocationCount: 0 alloc (median of 3 iterations)"
        );
        assert_eq!(
            lines[2],
            "com.example.ListBenchmark#contains timeNs: 805.00 ns (median of 2 iterations)"
        );
    }

    #[test]
    fn iterations_count_every_sample() {
        let report = parse_report(report_text());
        assert_eq!(report.benchmarks[0].metrics[0].iterations(), 3);
        assert_eq!(report.benchmarks[0].total_iterations(), 6);
        assert_eq!(report.iterations(), 8);
    }

    #[test]
    fn metric_lookup_finds_by_name() {
        let report = parse_report(report_text());
        let benchmark = &report.benchmarks[0];
        assert!(benchmark.metric("allocationCount").is_some());
        assert!(benchmark.metric("missing").is_none());
        assert_eq!(
            benchmark.metric("timeNs").unwrap().median(),
            Some(151.5)
        );
    }

    #[test]
    fn crlf_lines_parse() {
        let report = parse_report("Bench#run timeNs: 1, 2\r\nBench#run timeNs: 3\r\n");
        assert_eq!(report.iterations(), 3);
        assert_eq!(report.lines_skipped, 0);
    }

    #[test]
    fn negative_samples_are_kept_and_summarized() {
        let metric = MetricResult {
            metric: "deltaMs".to_string(),
            samples: vec![-5.0, -1.0, -3.0],
        };
        let stats = metric.stats().unwrap();
        assert_eq!(stats.min, -5.0);
        assert_eq!(stats.median, -3.0);
        assert_eq!(metric.unit(), MeasurementUnit::Milliseconds);
        assert_eq!(metric.formatted_median(), Some("-3.00 ms".to_string()));
    }

    #[test]
    fn duplicate_samples_are_preserved() {
        let report = parse_report("Bench#run timeNs: 5, 5, 5\n");
        assert_eq!(report.benchmarks[0].metrics[0].samples, vec![5.0, 5.0, 5.0]);
        assert_eq!(report.benchmarks[0].metrics[0].stats().unwrap().stddev, 0.0);
    }
}
