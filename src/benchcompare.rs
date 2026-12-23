//! Compare two benchmark runs of the same metric.
//!
//! Runs arrive as one measurement per line:
//!
//! ```text
//! startupMs 420.5 ms device=Pixel_7
//! ```
//!
//! Each measurement keeps its metric, value, unit and device, so a comparison
//! can report both runs in their original units and call out a device change
//! instead of silently mixing two devices together.

/// One benchmark measurement from a run.
#[derive(Debug, Clone, PartialEq)]
pub struct Measurement {
    pub metric: String,
    pub value: f64,
    pub unit: String,
    pub device: String,
}

/// A growth above this fraction (5 percent) counts as a regression by default.
///
/// Benchmark runs are noisy; small movements are not worth flagging.
const DEFAULT_REGRESSION_THRESHOLD: f32 = 0.05;

/// Parse measurements from `text`, sorted by metric.
///
/// Each line is `<metric> <value> <unit> device=<device>`. Blank lines, lines
/// with a non-numeric or non-finite value, and lines without a device are
/// skipped rather than guessed at.
pub fn parse(text: &str) -> Vec<Measurement> {
    let mut measurements = Vec::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        // Split on the device marker so a device name may contain spaces.
        let Some((head, device)) = line.split_once("device=") else {
            continue;
        };
        let device = device.trim();
        if device.is_empty() {
            continue;
        }
        let mut fields = head.split_whitespace();
        let (Some(metric), Some(value), Some(unit)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Ok(value) = value.parse::<f64>() else {
            continue;
        };
        // Why: NaN never compares and would poison sorting and deltas.
        if !value.is_finite() {
            continue;
        }
        measurements.push(Measurement {
            metric: metric.to_string(),
            value,
            unit: unit.to_string(),
            device: device.to_string(),
        });
    }

    // Why: metric is the join key between runs, so a stable metric order makes
    // parsed output directly comparable. Device breaks ties deterministically.
    measurements.sort_by(|a, b| {
        a.metric
            .cmp(&b.metric)
            .then_with(|| a.device.cmp(&b.device))
    });
    measurements
}

/// Compare metrics present in both runs, sorted by metric.
///
/// A line reads `startupMs: 420.5 ms -> 450.0 ms (+7.0%) on Pixel_7`. Each side
/// keeps its own unit; when the devices differ both are shown and the line ends
/// with `(device changed)`.
pub fn compare(before: &[Measurement], after: &[Measurement]) -> Vec<String> {
    let mut lines: Vec<(String, String)> = Vec::new();
    let mut used = vec![false; after.len()];

    for old in before {
        let Some(index) = after
            .iter()
            .enumerate()
            .position(|(index, new)| !used[index] && new.metric == old.metric)
        else {
            continue;
        };
        used[index] = true;
        let new = &after[index];

        let device = if old.device == new.device {
            new.device.clone()
        } else {
            format!("{} -> {} (device changed)", old.device, new.device)
        };
        let line = format!(
            "{}: {} {} -> {} {} ({:+.1}%) on {}",
            old.metric,
            format_value(old.value),
            old.unit,
            format_value(new.value),
            new.unit,
            change_percent(old.value, new.value),
            device
        );
        lines.push((old.metric.clone(), line));
    }

    lines.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    lines.into_iter().map(|(_, line)| line).collect()
}

/// True when every device mentioned in either run is the same device.
///
/// Empty input has no devices to disagree about, so it is trivially true.
pub fn same_device(a: &[Measurement], b: &[Measurement]) -> bool {
    let mut devices = a.iter().chain(b).map(|m| m.device.as_str());
    match devices.next() {
        None => true,
        Some(first) => devices.all(|device| device == first),
    }
}

/// True when two measurements use the same unit.
pub fn unit_matches(a: &Measurement, b: &Measurement) -> bool {
    a.unit == b.unit
}

/// Metrics that grew by more than `threshold` (a fraction, e.g. `0.05` for 5%).
///
/// Only pairs with matching units are judged: a change from `ms` to `s` is a
/// unit change, not a performance regression.
pub fn regression(before: &[Measurement], after: &[Measurement], threshold: f32) -> Vec<String> {
    let limit = f64::from(threshold);
    let mut metrics = Vec::new();

    for old in before {
        let Some(new) = after
            .iter()
            .find(|new| new.metric == old.metric && unit_matches(old, new))
        else {
            continue;
        };
        if change_fraction(old.value, new.value) > limit {
            metrics.push(old.metric.clone());
        }
    }

    metrics.sort();
    metrics.dedup();
    metrics
}

/// One-line overview, e.g. `3 metric(s) compared, 1 regression(s)`.
pub fn summary(before: &[Measurement], after: &[Measurement]) -> String {
    format!(
        "{} metric(s) compared, {} regression(s)",
        compare(before, after).len(),
        regression(before, after, DEFAULT_REGRESSION_THRESHOLD).len()
    )
}

/// Relative change as a fraction; infinite growth from a zero baseline.
fn change_fraction(old: f64, new: f64) -> f64 {
    if old == 0.0 {
        if new > 0.0 {
            f64::INFINITY
        } else {
            0.0
        }
    } else {
        (new - old) / old
    }
}

/// Relative change in percent, matching [`change_fraction`].
fn change_percent(old: f64, new: f64) -> f64 {
    change_fraction(old, new) * 100.0
}

/// Print a value without losing its decimal point: `450.0`, not `450`.
fn format_value(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        format!("{value}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measurement(metric: &str, value: f64, unit: &str, device: &str) -> Measurement {
        Measurement {
            metric: metric.to_string(),
            value,
            unit: unit.to_string(),
            device: device.to_string(),
        }
    }

    #[test]
    fn parses_two_measurements_sorted_by_metric() {
        let parsed = parse("startupMs 420.5 ms device=Pixel_7\nframeMs 12 ms device=Pixel_7\n");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].metric, "frameMs");
        assert_eq!(parsed[0].value, 12.0);
        assert_eq!(parsed[0].unit, "ms");
        assert_eq!(parsed[0].device, "Pixel_7");
        assert_eq!(parsed[1].metric, "startupMs");
        assert_eq!(parsed[1].value, 420.5);
    }

    #[test]
    fn parse_skips_malformed_lines() {
        let parsed = parse("startupMs fast ms device=Pixel_7\nnoDevice 1 ms\nbad 1 ms device=\n");
        assert!(parsed.is_empty());
    }

    #[test]
    fn compares_one_improved_and_one_worse_metric() {
        let before = vec![
            measurement("startupMs", 420.5, "ms", "Pixel_7"),
            measurement("frameMs", 20.0, "ms", "Pixel_7"),
        ];
        let after = vec![
            measurement("frameMs", 16.0, "ms", "Pixel_7"),
            measurement("startupMs", 450.0, "ms", "Pixel_7"),
        ];
        assert_eq!(
            compare(&before, &after),
            vec![
                "frameMs: 20.0 ms -> 16.0 ms (-20.0%) on Pixel_7".to_string(),
                "startupMs: 420.5 ms -> 450.0 ms (+7.0%) on Pixel_7".to_string(),
            ]
        );
    }

    #[test]
    fn compare_notes_device_change() {
        let before = vec![measurement("startupMs", 100.0, "ms", "Pixel_7")];
        let after = vec![measurement("startupMs", 110.0, "ms", "Pixel_8")];
        assert_eq!(
            compare(&before, &after),
            vec![
                "startupMs: 100.0 ms -> 110.0 ms (+10.0%) on Pixel_7 -> Pixel_8 (device changed)"
                    .to_string()
            ]
        );
    }

    #[test]
    fn compare_keeps_each_side_unit() {
        let before = vec![measurement("startup", 1.5, "s", "Pixel_7")];
        let after = vec![measurement("startup", 1700.0, "ms", "Pixel_7")];
        assert_eq!(
            compare(&before, &after),
            vec!["startup: 1.5 s -> 1700.0 ms (+113233.3%) on Pixel_7".to_string()]
        );
    }

    #[test]
    fn same_device_is_true_only_when_all_devices_agree() {
        let pixel7 = measurement("a", 1.0, "ms", "Pixel_7");
        let other = measurement("a", 1.0, "ms", "Pixel_8");
        assert!(same_device(
            std::slice::from_ref(&pixel7),
            std::slice::from_ref(&pixel7)
        ));
        assert!(!same_device(
            std::slice::from_ref(&pixel7),
            std::slice::from_ref(&other)
        ));
        assert!(same_device(&[], &[]));
    }

    #[test]
    fn unit_matches_compares_unit_names() {
        let ms = measurement("a", 1.0, "ms", "Pixel_7");
        let also_ms = measurement("b", 2.0, "ms", "Pixel_7");
        let seconds = measurement("c", 3.0, "s", "Pixel_7");
        assert!(unit_matches(&ms, &also_ms));
        assert!(!unit_matches(&ms, &seconds));
    }

    #[test]
    fn regression_flags_growth_above_threshold() {
        let before = vec![
            measurement("a", 100.0, "ms", "Pixel_7"),
            measurement("b", 100.0, "ms", "Pixel_7"),
            measurement("c", 100.0, "ms", "Pixel_7"),
        ];
        let after = vec![
            measurement("a", 106.0, "ms", "Pixel_7"),
            measurement("b", 105.0, "ms", "Pixel_7"),
            measurement("c", 90.0, "ms", "Pixel_7"),
        ];
        assert_eq!(regression(&before, &after, 0.05), vec!["a".to_string()]);
    }

    #[test]
    fn regression_ignores_unit_changes() {
        let before = vec![measurement("a", 100.0, "ms", "Pixel_7")];
        let after = vec![measurement("a", 100.0, "s", "Pixel_7")];
        assert!(regression(&before, &after, 0.05).is_empty());
    }

    #[test]
    fn summary_counts_compared_metrics_and_regressions() {
        let before = vec![
            measurement("a", 100.0, "ms", "Pixel_7"),
            measurement("b", 50.0, "ms", "Pixel_7"),
            measurement("c", 10.0, "ms", "Pixel_7"),
        ];
        let after = vec![
            measurement("a", 110.0, "ms", "Pixel_7"),
            measurement("b", 45.0, "ms", "Pixel_7"),
            measurement("c", 10.0, "ms", "Pixel_7"),
        ];
        assert_eq!(
            summary(&before, &after),
            "3 metric(s) compared, 1 regression(s)"
        );
    }

    #[test]
    fn empty_input_is_handled() {
        assert!(parse("").is_empty());
        assert!(compare(&[], &[]).is_empty());
        assert!(regression(&[], &[], 0.05).is_empty());
        assert_eq!(summary(&[], &[]), "0 metric(s) compared, 0 regression(s)");
    }
}
