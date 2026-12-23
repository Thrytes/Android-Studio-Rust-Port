//! Selecting a time range on a trace and restricting statistics to it.
//!
//! The System Trace timeline lets the user drag out an interval and then shows
//! the summary for just that interval. Times are microseconds because that is
//! the unit the trace records and the timeline draws.
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

/// A closed interval `[start_us, end_us]` on the trace timeline.
///
/// The fields are public so the GUI can build a range straight from a drag. A
/// range may be inverted until [`normalize`] is applied; parsing keeps the
/// user's order so a backwards drag stays visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeRange {
    pub start_us: u64,
    pub end_us: u64,
}

/// One side of a range: a decimal value plus an optional unit suffix.
struct Quantity<'a> {
    /// All decimal digits with the dot removed, e.g. `125` for `12.5`.
    digits: u128,
    /// Digits after the dot, i.e. the exponent of the decimal denominator.
    frac_len: u32,
    unit: Option<&'a str>,
}

/// Split `text` into its decimal digits and optional unit.
fn parse_quantity(text: &str) -> Option<Quantity<'_>> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }

    // The number is digits plus at most one dot; everything after it is unit.
    let number_end = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(number_end);
    let unit = unit.trim();
    let unit = if unit.is_empty() { None } else { Some(unit) };

    let (int_digits, frac_digits) = match number.split_once('.') {
        Some((int, frac)) => (int, frac),
        None => (number, ""),
    };
    if int_digits.is_empty() || !int_digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    // A second dot lands in `frac` and fails this digit check.
    if !frac_digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if number.contains('.') && frac_digits.is_empty() {
        return None;
    }

    let mut digits: u128 = 0;
    for digit in int_digits.chars().chain(frac_digits.chars()) {
        digits = digits
            .checked_mul(10)?
            .checked_add((digit as u8 - b'0') as u128)?;
    }

    Some(Quantity {
        digits,
        frac_len: u32::try_from(frac_digits.len()).ok()?,
        unit,
    })
}

/// Convert a quantity in `unit` to whole microseconds.
///
/// Scaling happens exactly in `u128` and rounds half up, so `12.5 ms` lands on
/// 12500 us instead of a float near-miss.
fn quantity_us(quantity: &Quantity<'_>, unit: &str) -> Option<u64> {
    // Nanoseconds per unit keeps every supported unit an integer.
    let nanos_per_unit = match unit {
        "ns" => 1u128,
        "us" => 1_000,
        "ms" => 1_000_000,
        "s" => 1_000_000_000,
        _ => return None,
    };
    let denominator = 10u128.checked_pow(quantity.frac_len)?;
    // us = digits * scale / denominator / 1000, rounded half up.
    let numerator = quantity
        .digits
        .checked_mul(nanos_per_unit)?
        .checked_add(denominator.checked_mul(500)?)?;
    let divisor = denominator.checked_mul(1_000)?;
    u64::try_from(numerator / divisor).ok()
}

/// Parse a time range such as `12.5-30.0 ms`, `12500..30000 us` or `1s`.
///
/// A unit written once applies to both sides, so `12.5-30.0 ms` is a
/// millisecond range. A single value means `0..value`. A bare number is
/// microseconds, the unit used internally. Anything else is `None`.
pub fn parse(text: &str) -> Option<TimeRange> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }

    // Times cannot be negative, so `-` is always the range separator. `..` is
    // checked first because that is the trace viewer's own range notation.
    let (left, right) = match text.split_once("..") {
        Some((left, right)) => (left, Some(right)),
        None => match text.split_once('-') {
            Some((left, right)) => (left, Some(right)),
            None => (text, None),
        },
    };

    let left = parse_quantity(left)?;
    let Some(right) = right else {
        // A single value is the range from zero to that value.
        let unit = left.unit.unwrap_or("us");
        return Some(TimeRange {
            start_us: 0,
            end_us: quantity_us(&left, unit)?,
        });
    };
    let right = parse_quantity(right)?;

    // A unit written once applies to both sides: `12.5-30.0 ms`.
    let left_unit = left.unit.or(right.unit).unwrap_or("us");
    let right_unit = right.unit.or(left.unit).unwrap_or("us");

    Some(TimeRange {
        start_us: quantity_us(&left, left_unit)?,
        end_us: quantity_us(&right, right_unit)?,
    })
}

/// Put a range in ascending order.
///
/// A drag from right to left produces a backwards range; every predicate
/// below normalizes, so callers do not have to.
pub fn normalize(range: &TimeRange) -> TimeRange {
    if range.start_us <= range.end_us {
        *range
    } else {
        TimeRange {
            start_us: range.end_us,
            end_us: range.start_us,
        }
    }
}

/// True when `timestamp_us` lies inside `range`, endpoints included.
pub fn contains(range: &TimeRange, timestamp_us: u64) -> bool {
    let range = normalize(range);
    range.start_us <= timestamp_us && timestamp_us <= range.end_us
}

/// The shared part of two ranges, or `None` when they are disjoint.
///
/// Ranges are closed, so ranges that merely touch at one timestamp overlap in
/// that timestamp.
pub fn overlap(a: &TimeRange, b: &TimeRange) -> Option<TimeRange> {
    let a = normalize(a);
    let b = normalize(b);
    let start_us = a.start_us.max(b.start_us);
    let end_us = a.end_us.min(b.end_us);
    (start_us <= end_us).then_some(TimeRange { start_us, end_us })
}

/// Length of a range in microseconds.
pub fn duration_us(range: &TimeRange) -> u64 {
    let range = normalize(range);
    range.end_us - range.start_us
}

/// Human-readable range, e.g. `12.5 ms - 30.0 ms`.
pub fn display(range: &TimeRange) -> String {
    format!(
        "{} - {}",
        format_us(range.start_us),
        format_us(range.end_us)
    )
}

/// Format one microsecond value with the largest unit that keeps it readable.
fn format_us(us: u64) -> String {
    if us >= 1_000_000 {
        format!("{:.1} s", us as f64 / 1_000_000.0)
    } else if us >= 1_000 {
        format!("{:.1} ms", us as f64 / 1_000.0)
    } else {
        format!("{:.1} us", us as f64)
    }
}

/// One named trace slice, in microseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slice {
    pub name: String,
    pub start_us: u64,
    pub end_us: u64,
}

/// Keep only the slices that overlap `range`, clipped to it and sorted.
///
/// Clipping matters for the summary: a slice that starts before the selected
/// interval should contribute only the part inside it.
pub fn restrict(slices: &[Slice], range: &TimeRange) -> Vec<Slice> {
    let range = normalize(range);
    let mut kept: Vec<Slice> = slices
        .iter()
        .filter_map(|slice| {
            let start_us = slice.start_us.max(range.start_us);
            let end_us = slice.end_us.min(range.end_us);
            // Closed intervals: a slice that touches the range still overlaps.
            (start_us <= end_us).then(|| Slice {
                name: slice.name.clone(),
                start_us,
                end_us,
            })
        })
        .collect();
    // Sort by start; the end breaks ties so the order is deterministic.
    kept.sort_by_key(|slice| (slice.start_us, slice.end_us));
    kept
}

/// One-line digest for the selected range, e.g.
/// `2 slice(s) in 12.5 ms - 30.0 ms, 17.5 ms total`.
pub fn summary(slices: &[Slice], range: &TimeRange) -> String {
    let range = normalize(range);
    let kept = restrict(slices, &range);
    // Saturating: only hand-built slices can overflow, and a clamped total is
    // better than a panic in the trace panel.
    let total: u64 = kept.iter().fold(0u64, |total, slice| {
        total.saturating_add(slice.end_us - slice.start_us)
    });
    format!(
        "{} slice(s) in {}, {} total",
        kept.len(),
        display(&range),
        format_us(total)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(start_us: u64, end_us: u64) -> TimeRange {
        TimeRange { start_us, end_us }
    }

    fn slice(name: &str, start_us: u64, end_us: u64) -> Slice {
        Slice {
            name: name.to_string(),
            start_us,
            end_us,
        }
    }

    #[test]
    fn parses_millisecond_range() {
        assert_eq!(parse("12.5-30.0 ms"), Some(range(12_500, 30_000)));
        assert_eq!(parse("12.5 - 30.0ms"), Some(range(12_500, 30_000)));
    }

    #[test]
    fn parses_microsecond_range_with_dots() {
        assert_eq!(parse("12500..30000 us"), Some(range(12_500, 30_000)));
        assert_eq!(parse("12500 .. 30000us"), Some(range(12_500, 30_000)));
    }

    #[test]
    fn parses_seconds_on_both_sides() {
        assert_eq!(parse("0.5s - 2s"), Some(range(500_000, 2_000_000)));
        assert_eq!(parse("0.5s-2s"), Some(range(500_000, 2_000_000)));
    }

    #[test]
    fn parses_mixed_units() {
        assert_eq!(parse("1ms-2s"), Some(range(1_000, 2_000_000)));
    }

    #[test]
    fn single_value_starts_at_zero() {
        assert_eq!(parse("1s"), Some(range(0, 1_000_000)));
        assert_eq!(parse("250 us"), Some(range(0, 250)));
        // A bare number is microseconds, the module's internal unit.
        assert_eq!(parse("42"), Some(range(0, 42)));
    }

    #[test]
    fn parses_nanoseconds_rounded_to_microseconds() {
        assert_eq!(parse("1500ns"), Some(range(0, 2)));
    }

    #[test]
    fn garbage_is_none() {
        for text in [
            "",
            "   ",
            "abc",
            "ms",
            "12 ms extra",
            "1.2.3 ms",
            "1s-",
            "-1s",
            "1..2.3.4 ms",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn normalize_swaps_inverted_ranges() {
        assert_eq!(normalize(&range(30, 10)), range(10, 30));
        assert_eq!(normalize(&range(10, 30)), range(10, 30));
    }

    #[test]
    fn contains_includes_both_bounds() {
        let r = range(100, 200);
        assert!(contains(&r, 100));
        assert!(contains(&r, 150));
        assert!(contains(&r, 200));
        assert!(!contains(&r, 99));
        assert!(!contains(&r, 201));
    }

    #[test]
    fn overlap_clips_and_disjoint_is_none() {
        assert_eq!(
            overlap(&range(0, 100), &range(50, 150)),
            Some(range(50, 100))
        );
        assert_eq!(
            overlap(&range(0, 100), &range(100, 200)),
            Some(range(100, 100))
        );
        assert_eq!(overlap(&range(0, 100), &range(101, 200)), None);
        assert_eq!(overlap(&range(0, 100), &range(200, 150)), None);
    }

    #[test]
    fn duration_is_the_span_length() {
        assert_eq!(duration_us(&range(12_500, 30_000)), 17_500);
        assert_eq!(duration_us(&range(30_000, 12_500)), 17_500);
        assert_eq!(duration_us(&range(5, 5)), 0);
    }

    #[test]
    fn displays_both_ends_in_a_readable_unit() {
        assert_eq!(display(&range(12_500, 30_000)), "12.5 ms - 30.0 ms");
        assert_eq!(display(&range(0, 2_000_000)), "0.0 us - 2.0 s");
        assert_eq!(display(&range(500, 1_500)), "500.0 us - 1.5 ms");
    }

    #[test]
    fn restrict_keeps_overlapping_slices_clipped_and_sorted() {
        let slices = [
            slice("late", 25_000, 40_000),
            slice("outside", 40_000, 50_000),
            slice("early", 0, 20_000),
        ];
        let kept = restrict(&slices, &range(12_500, 30_000));
        assert_eq!(
            kept,
            vec![
                slice("early", 12_500, 20_000),
                slice("late", 25_000, 30_000)
            ]
        );
    }

    #[test]
    fn restrict_empty_when_nothing_overlaps() {
        let slices = [slice("before", 0, 100), slice("after", 400, 500)];
        assert!(restrict(&slices, &range(200, 300)).is_empty());
        assert!(restrict(&[], &range(200, 300)).is_empty());
    }

    #[test]
    fn summary_counts_and_totals_the_restricted_slices() {
        let slices = [
            slice("a", 12_500, 20_000),
            slice("b", 25_000, 30_000),
            slice("c", 40_000, 50_000),
        ];
        assert_eq!(
            summary(&slices, &range(12_500, 30_000)),
            "2 slice(s) in 12.5 ms - 30.0 ms, 12.5 ms total"
        );
    }

    #[test]
    fn summary_matches_the_catalog_example() {
        let slices = [slice("a", 12_500, 20_000), slice("b", 20_000, 30_000)];
        assert_eq!(
            summary(&slices, &range(12_500, 30_000)),
            "2 slice(s) in 12.5 ms - 30.0 ms, 17.5 ms total"
        );
    }
}
