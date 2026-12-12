//! Compressed versus raw sizes for APK entries.
//!
//! An APK is a ZIP archive, so the number an entry contributes to the APK is
//! its compressed size, not the size of the file once extracted. Showing both
//! columns explains the difference: a large asset that is already compressed
//! (PNG, JPG, `.so` with embedded compression) is usually *stored* and saves
//! nothing, while text and dex entries shrink a lot.
//!
//! Everything here is std only. Sizes are binary units (1024), matching the
//! rest of the Android tooling, and malformed input is skipped instead of
//! panicking.

use std::collections::HashSet;

/// Unit labels in ascending order; the index is the power of 1024.
const UNITS: [&str; 7] = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];

/// One binary unit step.
const STEP: f64 = 1024.0;

/// One entry's raw (uncompressed) and APK (compressed) contribution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SizeRow {
    pub path: String,
    pub raw: u64,
    pub compressed: u64,
}

/// Parse lines of `path raw compressed`.
///
/// A size may be a bare byte count (`1024`) or a number with a binary unit
/// (`1.2 MB`, `800 KB`). The path is everything before the last two size
/// fields, so paths containing spaces still work. Malformed lines are skipped
/// and a repeated path keeps its first row.
pub fn parse(text: &str) -> Vec<SizeRow> {
    let mut rows = Vec::new();
    let mut seen = HashSet::new();

    for line in text.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 3 {
            continue;
        }

        // Read sizes from the right: the path is whatever remains and may
        // itself contain spaces.
        let Some((compressed, compressed_start)) = size_at_end(&tokens) else {
            continue;
        };
        let Some((raw, raw_start)) = size_at_end(&tokens[..compressed_start]) else {
            continue;
        };
        if raw_start == 0 {
            continue;
        }

        let path = tokens[..raw_start].join(" ");
        if path.is_empty() || !seen.insert(path.clone()) {
            continue;
        }
        rows.push(SizeRow {
            path,
            raw,
            compressed,
        });
    }

    rows
}

/// Parse the size at the end of `tokens`, returning it with the index where it
/// starts. Two tokens are tried first so `1.2 MB` is read as one size.
fn size_at_end(tokens: &[&str]) -> Option<(u64, usize)> {
    if tokens.len() >= 2 {
        let paired = format!("{} {}", tokens[tokens.len() - 2], tokens[tokens.len() - 1]);
        if let Some(size) = parse_size(&paired) {
            return Some((size, tokens.len() - 2));
        }
    }
    let size = parse_size(tokens.last()?)?;
    Some((size, tokens.len() - 1))
}

/// Parse a size such as `1.2 MB`, `800 KB` or `1024` into bytes.
///
/// Units are binary (1 KB = 1024 B) and case-insensitive. Decimal values are
/// scaled with integer math and rounded half up, so `1.2 MB` lands on a whole
/// byte instead of drifting through `f64`.
pub fn parse_size(value: &str) -> Option<u64> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }

    // The numeric part is digits plus at most one dot; the rest is the unit.
    let number_end = value
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(number_end);
    let multiplier = unit_multiplier(unit.trim())?;

    let (int_digits, frac_digits) = match number.split_once('.') {
        Some((int, frac)) => (int, frac),
        None => (number, ""),
    };
    if int_digits.is_empty() || !int_digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    // A second dot lands in `frac` and fails this check.
    if !frac_digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if number.contains('.') && frac_digits.is_empty() {
        return None;
    }

    let mut combined: u128 = 0;
    for digit in int_digits.chars().chain(frac_digits.chars()) {
        combined = combined
            .checked_mul(10)?
            .checked_add((digit as u8 - b'0') as u128)?;
    }
    let denominator = 10u128.checked_pow(u32::try_from(frac_digits.len()).ok()?)?;
    let scaled = combined.checked_mul(multiplier as u128)?;
    let rounded = scaled.checked_add(denominator / 2)? / denominator;
    u64::try_from(rounded).ok()
}

/// The byte multiplier for a unit token, or `None` when it is unknown.
fn unit_multiplier(unit: &str) -> Option<u64> {
    let upper = unit.to_ascii_uppercase();
    let exponent = match upper.as_str() {
        // A bare number has no unit and means bytes.
        "" | "B" | "BYTE" | "BYTES" => 0,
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

/// Compressed / raw, rounded to two decimals.
///
/// A zero raw size has no meaningful ratio, so it reports 1.0: the entry did
/// not shrink.
pub fn ratio(row: &SizeRow) -> f32 {
    if row.raw == 0 {
        return 1.0;
    }
    let ratio = row.compressed as f32 / row.raw as f32;
    (ratio * 100.0).round() / 100.0
}

/// Bytes removed from the APK by compressing this entry.
pub fn savings(row: &SizeRow) -> u64 {
    row.raw.saturating_sub(row.compressed)
}

/// Whether the entry got no compression gain and is stored as-is.
pub fn is_stored(row: &SizeRow) -> bool {
    row.compressed >= row.raw
}

/// One-line explanation of an entry's two sizes.
///
/// Saved entries show the percentage removed; stored entries say so instead,
/// because a 0% saving is less clear than "stored".
pub fn explain(row: &SizeRow) -> String {
    if is_stored(row) {
        return format!(
            "{}: {} raw -> {} in the APK (stored)",
            row.path,
            human(row.raw),
            human(row.compressed)
        );
    }
    format!(
        "{}: {} raw -> {} in the APK ({}% saved)",
        row.path,
        human(row.raw),
        human(row.compressed),
        percent_saved(row.raw, row.compressed)
    )
}

/// Rows ordered by savings, largest first, with the path breaking ties.
pub fn sort_by_savings(rows: &[SizeRow]) -> Vec<&SizeRow> {
    let mut sorted: Vec<&SizeRow> = rows.iter().collect();
    sorted.sort_by(|a, b| {
        savings(b)
            .cmp(&savings(a))
            .then_with(|| a.path.cmp(&b.path))
    });
    sorted
}

/// Sum of raw and compressed sizes across `rows`.
pub fn totals(rows: &[SizeRow]) -> (u64, u64) {
    rows.iter().fold((0, 0), |(raw, compressed), row| {
        (
            raw.saturating_add(row.raw),
            compressed.saturating_add(row.compressed),
        )
    })
}

/// One-line total for the size columns.
pub fn summary(rows: &[SizeRow]) -> String {
    let (raw, compressed) = totals(rows);
    format!(
        "{} entr(ies): {} raw, {} in the APK ({}% saved)",
        rows.len(),
        human(raw),
        human(compressed),
        percent_saved(raw, compressed)
    )
}

/// Percentage of `raw` removed by compression, rounded to a whole number.
fn percent_saved(raw: u64, compressed: u64) -> u64 {
    if raw == 0 {
        return 0;
    }
    // Work in u128 so the multiplication cannot overflow on huge totals.
    let saved = raw.saturating_sub(compressed) as u128;
    let percent = (saved * 100 + raw as u128 / 2) / raw as u128;
    percent.min(100) as u64
}

/// Human-readable binary size, e.g. `512 B`, `1.5 KB`, `12 MB`.
fn human(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= STEP && unit < UNITS.len() - 1 {
        value /= STEP;
        unit += 1;
    }

    // Bytes are whole; larger units keep one decimal only while it is
    // significant, matching how the rest of the IDE labels sizes.
    let number = if unit == 0 {
        format!("{}", value as u64)
    } else if value < 10.0 {
        format!("{:.1}", value)
    } else {
        format!("{:.0}", value)
    };
    format!("{} {}", number, UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;

    fn row(path: &str, raw: u64, compressed: u64) -> SizeRow {
        SizeRow {
            path: path.to_string(),
            raw,
            compressed,
        }
    }

    #[test]
    fn parse_size_accepts_units() {
        assert_eq!(parse_size("800 KB"), Some(800 * KB));
        assert_eq!(parse_size("1.2 MB"), Some(1_258_291));
        assert_eq!(parse_size("2 mb"), Some(2 * MB));
        assert_eq!(parse_size("1.5 GB"), Some(3 * 512 * MB));
    }

    #[test]
    fn parse_size_accepts_bare_number() {
        assert_eq!(parse_size("1024"), Some(1024));
        assert_eq!(parse_size("0"), Some(0));
    }

    #[test]
    fn parse_size_rejects_malformed() {
        assert_eq!(parse_size(""), None);
        assert_eq!(parse_size("MB"), None);
        assert_eq!(parse_size("1 XB"), None);
        assert_eq!(parse_size("-1 MB"), None);
        assert_eq!(parse_size("1.2.3 MB"), None);
        assert_eq!(parse_size("1."), None);
    }

    #[test]
    fn parse_reads_units_and_bare_numbers() {
        let rows = parse("lib/x.so 1.2 MB 800 KB\nres/a.png 2048 1024\n");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].path, "lib/x.so");
        assert_eq!(rows[0].raw, 1_258_291);
        assert_eq!(rows[0].compressed, 800 * KB);
        assert_eq!(rows[1].path, "res/a.png");
        assert_eq!(rows[1].raw, 2048);
        assert_eq!(rows[1].compressed, 1024);
    }

    #[test]
    fn parse_skips_malformed_lines() {
        let rows = parse("good 1024 512\nmissing size\nbad 1 XB 2 MB\n1 MB 2 MB\n");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, "good");
    }

    #[test]
    fn parse_dedupes_by_path_keeping_first() {
        let rows = parse("a 2 MB 1 MB\na 4 MB 1 MB\nb 1 MB 1 MB\n");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].raw, 2 * MB);
        assert_eq!(rows[1].path, "b");
    }

    #[test]
    fn ratio_is_compressed_over_raw() {
        assert_eq!(ratio(&row("a", 2 * MB, MB)), 0.5);
        assert_eq!(ratio(&row("a", 3 * MB, 2 * MB)), 0.67);
    }

    #[test]
    fn ratio_with_zero_raw_is_one() {
        assert_eq!(ratio(&row("a", 0, 0)), 1.0);
        assert_eq!(ratio(&row("a", 0, 10)), 1.0);
    }

    #[test]
    fn savings_is_saturating() {
        assert_eq!(savings(&row("a", 2 * MB, MB)), MB);
        assert_eq!(savings(&row("a", MB, 2 * MB)), 0);
    }

    #[test]
    fn is_stored_when_no_gain() {
        assert!(is_stored(&row("a", MB, MB)));
        assert!(is_stored(&row("a", MB, 2 * MB)));
        assert!(!is_stored(&row("a", 2 * MB, MB)));
    }

    #[test]
    fn explain_saved_entry() {
        let row = row("lib/x.so", 2 * MB, 1_258_291);
        assert_eq!(
            explain(&row),
            "lib/x.so: 2.0 MB raw -> 1.2 MB in the APK (40% saved)"
        );
    }

    #[test]
    fn explain_stored_entry() {
        let row = row("res/icon.png", MB, MB);
        assert_eq!(
            explain(&row),
            "res/icon.png: 1.0 MB raw -> 1.0 MB in the APK (stored)"
        );
    }

    #[test]
    fn sort_by_savings_desc_then_path() {
        let rows = [
            row("c", 100, 100),
            row("b", 300, 100),
            row("a", 200, 100),
        ];
        let paths: Vec<&str> = sort_by_savings(&rows)
            .iter()
            .map(|row| row.path.as_str())
            .collect();
        assert_eq!(paths, ["b", "a", "c"]);
    }

    #[test]
    fn totals_sums_both_columns() {
        let rows = [row("a", 2 * MB, MB), row("b", MB, KB)];
        assert_eq!(totals(&rows), (3 * MB, MB + KB));
    }

    #[test]
    fn summary_reports_counts_and_percentage() {
        let rows = [
            row("a", 2 * MB, MB),
            row("b", 2 * MB, MB),
            row("c", MB, MB),
        ];
        assert_eq!(
            summary(&rows),
            "3 entr(ies): 5.0 MB raw, 3.0 MB in the APK (40% saved)"
        );
    }

    #[test]
    fn empty_input_has_empty_totals() {
        assert!(parse("").is_empty());
        assert_eq!(totals(&[]), (0, 0));
        assert_eq!(summary(&[]), "0 entr(ies): 0 B raw, 0 B in the APK (0% saved)");
    }
}
