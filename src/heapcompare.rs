//! Heap dump comparison: diff two per-class captures from the same fixture.
//!
//! A capture is the textual histogram Android tooling prints for a heap dump,
//! one `class instances bytes` row per line. Comparing a "before" and an
//! "after" capture of the same app state surfaces the type that keeps growing,
//! which is the usual leak suspect. Everything here is std only, works on
//! parsed totals, and treats captures as untrusted text: bad rows are skipped
//! rather than panicking.

use std::collections::{BTreeMap, BTreeSet};

/// One class row of a capture: instance count and total shallow size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassTotal {
    pub class: String,
    pub instances: u64,
    pub bytes: u64,
}

/// Parse a capture into per-class totals, sorted by class name.
///
/// Each non-empty, non-comment line is `class instances bytes`. Lines that do
/// not fit that shape are skipped, because a capture is often pasted from a
/// log and one malformed row should not discard the rest. Repeated rows for a
/// class are summed: comparison only makes sense on one total per class.
pub fn parse(text: &str) -> Vec<ClassTotal> {
    let mut totals: BTreeMap<String, ClassTotal> = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let (Some(class), Some(instances), Some(bytes), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let (Ok(instances), Ok(bytes)) = (instances.parse::<u64>(), bytes.parse::<u64>()) else {
            continue;
        };
        let entry = totals
            .entry(class.to_string())
            .or_insert_with(|| ClassTotal {
                class: class.to_string(),
                instances: 0,
                bytes: 0,
            });
        entry.instances = entry.instances.saturating_add(instances);
        entry.bytes = entry.bytes.saturating_add(bytes);
    }
    totals.into_values().collect()
}

/// Sum a capture per class, so duplicate rows and unsorted input both work.
fn totals_by_class(capture: &[ClassTotal]) -> BTreeMap<&str, (u64, u64)> {
    let mut totals: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    for row in capture {
        let entry = totals.entry(row.class.as_str()).or_insert((0, 0));
        entry.0 = entry.0.saturating_add(row.instances);
        entry.1 = entry.1.saturating_add(row.bytes);
    }
    totals
}

/// Exact `after - before` for one counter, clamped instead of wrapping.
///
/// The counters are `u64` but the delta is shown to a person, so it is widened
/// to `i128` and only clamped at the extremes of `i64`. A real heap never gets
/// near that, but a bogus capture must not wrap into a wrong sign.
fn delta(after: u64, before: u64) -> i64 {
    let value = i128::from(after) - i128::from(before);
    value.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

/// Diff two captures: `(class, instance delta, byte delta)` for every class in
/// either one, biggest byte growth first.
///
/// A class missing from one side counts from zero there, so it shows up with a
/// full positive (new) or negative (gone) delta. The class name breaks ties so
/// equal deltas keep a stable, readable order.
pub fn compare(before: &[ClassTotal], after: &[ClassTotal]) -> Vec<(String, i64, i64)> {
    let before_totals = totals_by_class(before);
    let after_totals = totals_by_class(after);
    let classes: BTreeSet<&str> = before_totals
        .keys()
        .chain(after_totals.keys())
        .copied()
        .collect();

    let mut rows: Vec<(String, i64, i64)> = classes
        .into_iter()
        .map(|class| {
            let (before_instances, before_bytes) =
                before_totals.get(class).copied().unwrap_or((0, 0));
            let (after_instances, after_bytes) = after_totals.get(class).copied().unwrap_or((0, 0));
            (
                class.to_string(),
                delta(after_instances, before_instances),
                delta(after_bytes, before_bytes),
            )
        })
        .collect();
    rows.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    rows
}

/// Classes whose byte total grew, alphabetical.
///
/// Only a positive byte delta counts: an unchanged or shrinking class is noise
/// for the leak question this answers.
pub fn growing(before: &[ClassTotal], after: &[ClassTotal]) -> Vec<String> {
    let mut classes: Vec<String> = compare(before, after)
        .into_iter()
        .filter(|(_, _, bytes)| *bytes > 0)
        .map(|(class, _, _)| class)
        .collect();
    classes.sort();
    classes
}

/// Binary unit suffixes, the same 1024 steps Android tooling uses.
const UNITS: [&str; 7] = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];

/// One binary unit step.
const STEP: f64 = 1024.0;

/// Split a byte magnitude into a display value and a unit index.
fn scale(bytes: u64) -> (f64, usize) {
    let mut value = bytes as f64;
    let mut unit = 0;
    // Stop at the last unit so a huge magnitude stays in EB instead of
    // indexing out.
    while value >= STEP && unit < UNITS.len() - 1 {
        value /= STEP;
        unit += 1;
    }
    (value, unit)
}

/// One decimal below 10, integer at 10 and above; bytes never get one.
fn format_value(value: f64, unit: usize) -> String {
    if unit == 0 {
        format!("{}", value as u64)
    } else if value < 10.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.0}")
    }
}

/// Signed, human-readable delta: `+4.0 KB`, `-512 B`, `0 B`.
pub fn format_delta(delta: i64) -> String {
    // `unsigned_abs` keeps i64::MIN from overflowing the negation.
    let magnitude = delta.unsigned_abs();
    if magnitude == 0 {
        return "0 B".to_string();
    }
    let (value, unit) = scale(magnitude);
    let sign = if delta > 0 { '+' } else { '-' };
    format!("{sign}{} {}", format_value(value, unit), UNITS[unit])
}

/// One-line verdict: growing class count and how much they added.
///
/// The total is the sum of the positive deltas, not the net heap change: it is
/// read next to the growing count, and shrinking classes should not hide what
/// grew.
pub fn summary(before: &[ClassTotal], after: &[ClassTotal]) -> String {
    let rows = compare(before, after);
    let mut growing_count = 0usize;
    let mut total = 0i64;
    for (_, _, bytes) in &rows {
        if *bytes > 0 {
            growing_count += 1;
            total = total.saturating_add(*bytes);
        }
    }
    format!(
        "{growing_count} growing type(s), {} total",
        format_delta(total)
    )
}

/// Same-fixture guard: both captures must hold at least one class.
///
/// Comparing against an empty capture would report every class as new or gone,
/// which is never a real heap diff - it means one dump failed to load.
pub fn comparable(a: &[ClassTotal], b: &[ClassTotal]) -> bool {
    !a.is_empty() && !b.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Same fixture, before and after: A and C grow by 4 KB each, B is stable.
    const BEFORE: &str = "\
com.app.B 2 2048
com.app.A 10 4096
";

    const AFTER: &str = "\
com.app.C 1 4096
com.app.A 14 8192
com.app.B 2 2048
";

    fn class(name: &str, instances: u64, bytes: u64) -> ClassTotal {
        ClassTotal {
            class: name.to_string(),
            instances,
            bytes,
        }
    }

    #[test]
    fn parse_sorts_by_class_and_skips_bad_rows() {
        let text = "\
# capture
com.app.B 2 2048

com.app.A 10 4096
not a row
com.app.D nope 1
com.app.E 3
com.app.F 1 2 3
";
        assert_eq!(
            parse(text),
            vec![class("com.app.A", 10, 4096), class("com.app.B", 2, 2048)]
        );
    }

    #[test]
    fn parse_sums_repeated_rows_for_one_class() {
        assert_eq!(
            parse("com.app.A 1 100\ncom.app.A 2 200\n"),
            vec![class("com.app.A", 3, 300)]
        );
    }

    #[test]
    fn compare_reports_deltas_sorted_by_byte_growth() {
        assert_eq!(
            compare(&parse(BEFORE), &parse(AFTER)),
            vec![
                ("com.app.A".to_string(), 4, 4096),
                ("com.app.C".to_string(), 1, 4096),
                ("com.app.B".to_string(), 0, 0),
            ]
        );
    }

    #[test]
    fn class_only_in_after_counts_from_zero() {
        let before = vec![class("com.app.A", 1, 100)];
        let after = vec![class("com.app.A", 1, 100), class("com.app.New", 2, 300)];
        assert_eq!(
            compare(&before, &after)[0],
            ("com.app.New".to_string(), 2, 300)
        );
        // A class that disappeared goes negative instead of being dropped.
        assert_eq!(
            compare(&after, &before).last(),
            Some(&("com.app.New".to_string(), -2, -300))
        );
    }

    #[test]
    fn growing_keeps_only_positive_byte_deltas() {
        assert_eq!(
            growing(&parse(BEFORE), &parse(AFTER)),
            vec!["com.app.A".to_string(), "com.app.C".to_string()]
        );
        assert!(growing(&parse(AFTER), &parse(BEFORE)).is_empty());
    }

    #[test]
    fn format_delta_is_signed_and_human_readable() {
        assert_eq!(format_delta(4096), "+4.0 KB");
        assert_eq!(format_delta(1536), "+1.5 KB");
        assert_eq!(format_delta(10 * 1024), "+10 KB");
        assert_eq!(format_delta(-512), "-512 B");
        assert_eq!(format_delta(-2048), "-2.0 KB");
        assert_eq!(format_delta(0), "0 B");
        // i64::MIN must not overflow when negated.
        assert_eq!(format_delta(i64::MIN), "-8.0 EB");
    }

    #[test]
    fn summary_counts_growing_types_and_their_total() {
        assert_eq!(
            summary(&parse(BEFORE), &parse(AFTER)),
            "2 growing type(s), +8.0 KB total"
        );
        assert_eq!(summary(&[], &[]), "0 growing type(s), 0 B total");
    }

    #[test]
    fn comparable_requires_both_captures() {
        let before = parse(BEFORE);
        let after = parse(AFTER);
        assert!(comparable(&before, &after));
        assert!(!comparable(&before, &[]));
        assert!(!comparable(&[], &after));
        assert!(!comparable(&[], &[]));
    }

    #[test]
    fn empty_captures_produce_empty_diffs() {
        assert!(parse("").is_empty());
        assert!(parse("   \n\n").is_empty());
        assert!(compare(&[], &[]).is_empty());
        assert!(growing(&[], &[]).is_empty());
    }
}
