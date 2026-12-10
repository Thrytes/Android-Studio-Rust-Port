//! Human-readable byte sizes, the way Android Studio shows them.
//!
//! Android tooling reports files, APKs and memory in binary units (1024), so
//! that is what this module uses. `human` is for labels and details panes,
//! `short` for tight table columns, and `parse` is the inverse for size fields
//! the user can type. Everything is std only and never panics on bad input.

/// Unit suffixes in ascending order; the index is the power of 1024.
const UNITS: [&str; 7] = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];

/// One binary unit step.
const STEP: f64 = 1024.0;

/// Split `bytes` into a display value and a unit index.
fn scale(bytes: u64) -> (f64, usize) {
    let mut value = bytes as f64;
    let mut unit = 0;
    // Stop at the last unit so a huge input stays in EB instead of indexing out.
    while value >= STEP && unit < UNITS.len() - 1 {
        value /= STEP;
        unit += 1;
    }
    (value, unit)
}

/// Format the scaled number: one decimal below 10, integer at 10 and above.
///
/// The decimal is only worth showing while it is a significant digit; at 10+
/// it is noise. Bytes never get one - a fraction of a byte means nothing.
fn format_value(value: f64, unit: usize) -> String {
    if unit == 0 {
        format!("{}", value as u64)
    } else if value < 10.0 {
        format!("{:.1}", value)
    } else {
        format!("{:.0}", value)
    }
}

/// Long form with a space: `512 B`, `1.5 KB`, `12 MB`, `3.4 GB`.
pub fn human(bytes: u64) -> String {
    let (value, unit) = scale(bytes);
    format!("{} {}", format_value(value, unit), UNITS[unit])
}

/// Compact form for columns: `512B`, `1.5K`, `12M`, `3.4G`.
pub fn short(bytes: u64) -> String {
    let (value, unit) = scale(bytes);
    // Bytes keep the "B"; larger units use just their first letter.
    let suffix = if unit == 0 { "B" } else { &UNITS[unit][..1] };
    format!("{}{}", format_value(value, unit), suffix)
}

/// Parse `text` back into a byte count.
///
/// Accepts the long and compact units in any case with an optional space
/// (`1.5 MB`, `12M`, `512 B`, `2 gb`). Rejects negative numbers, unknown units
/// and anything that does not fit in a `u64`.
pub fn parse(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    // The numeric part is digits plus at most one dot; the rest is the unit.
    let number_end = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(number_end);
    let multiplier = unit_multiplier(unit.trim())?;

    let (int_digits, frac_digits) = match number.split_once('.') {
        Some((int, frac)) => (int, frac),
        None => (number, ""),
    };
    if int_digits.is_empty() || !int_digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    // A second dot lands in `frac` and fails the digit check below.
    if !frac_digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if number.contains('.') && frac_digits.is_empty() {
        return None;
    }

    // Scale the exact decimal with integer math instead of f64, so values such
    // as 1.5 MB land on the byte rather than near it.
    let mut combined: u128 = 0;
    for digit in int_digits.chars().chain(frac_digits.chars()) {
        combined = combined
            .checked_mul(10)?
            .checked_add((digit as u8 - b'0') as u128)?;
    }
    let denominator = 10u128.checked_pow(u32::try_from(frac_digits.len()).ok()?)?;
    let scaled = combined.checked_mul(multiplier as u128)?;
    // Round half up: a typed size should stay as close as possible to what was
    // meant even when it does not divide into whole bytes.
    let rounded = scaled.checked_add(denominator / 2)? / denominator;
    u64::try_from(rounded).ok()
}

/// The byte multiplier for a unit token, or `None` if it is unknown.
fn unit_multiplier(unit: &str) -> Option<u64> {
    let upper = unit.to_ascii_uppercase();
    // Long labels ("MB") and compact ones ("M") are both accepted, because
    // `human` and `short` each emit one of them.
    let exponent = match upper.as_str() {
        "B" | "BYTE" | "BYTES" => 0,
        "K" | "KB" => 1,
        "M" | "MB" => 2,
        "G" | "GB" => 3,
        "T" | "TB" => 4,
        "P" | "PB" => 5,
        "E" | "EB" => 6,
        _ => return None,
    };
    Some(1u64 << (10 * exponent))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;
    const TB: u64 = 1024 * GB;

    #[test]
    fn zero_and_bytes_have_no_decimal() {
        assert_eq!(human(0), "0 B");
        assert_eq!(human(512), "512 B");
        assert_eq!(human(1023), "1023 B");
        assert_eq!(short(0), "0B");
        assert_eq!(short(512), "512B");
    }

    #[test]
    fn exact_1024_boundaries_promote_one_unit() {
        assert_eq!(human(KB), "1.0 KB");
        assert_eq!(human(MB), "1.0 MB");
        assert_eq!(human(GB), "1.0 GB");
        assert_eq!(human(TB), "1.0 TB");
        assert_eq!(short(KB), "1.0K");
        assert_eq!(short(MB), "1.0M");
    }

    #[test]
    fn keeps_one_decimal_below_ten() {
        assert_eq!(human(1536), "1.5 KB");
        assert_eq!(human(5 * KB + 512), "5.5 KB");
        assert_eq!(short(1536), "1.5K");
    }

    #[test]
    fn rounds_to_integer_at_ten_and_above() {
        assert_eq!(human(10 * KB), "10 KB");
        assert_eq!(human(12 * MB), "12 MB");
        assert_eq!(human(9 * KB + 921), "9.9 KB");
        assert_eq!(short(12 * MB), "12M");
    }

    #[test]
    fn scales_through_gb_and_tb() {
        assert_eq!(human(3 * GB), "3.0 GB");
        assert_eq!(human(3 * GB + GB / 2), "3.5 GB");
        assert_eq!(short(3 * GB + GB / 2), "3.5G");
        assert_eq!(human(2 * TB), "2.0 TB");
        assert_eq!(short(2 * TB), "2.0T");
    }

    #[test]
    fn parse_accepts_long_and_short_units() {
        assert_eq!(parse("512 B"), Some(512));
        assert_eq!(parse("1.5 MB"), Some(1536 * KB));
        assert_eq!(parse("12M"), Some(12 * MB));
        assert_eq!(parse("2 gb"), Some(2 * GB));
        assert_eq!(parse("  3.5G  "), Some(3 * GB + GB / 2));
    }

    #[test]
    fn parse_round_trips_rendered_sizes() {
        for bytes in [0u64, 1, 512, KB, 1536, 5 * KB, 12 * MB, 3 * GB, 2 * TB] {
            assert_eq!(parse(&human(bytes)), Some(bytes), "human({bytes})");
            assert_eq!(parse(&short(bytes)), Some(bytes), "short({bytes})");
        }
    }

    #[test]
    fn parse_rejects_bad_input() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("   "), None);
        assert_eq!(parse("MB"), None);
        assert_eq!(parse("1"), None);
        assert_eq!(parse("-1 MB"), None);
        assert_eq!(parse("1 XB"), None);
        assert_eq!(parse("1.2.3 MB"), None);
        assert_eq!(parse("1e3 B"), None);
        // 16 EB is one byte past u64::MAX.
        assert_eq!(parse("16 EB"), None);
    }
}
