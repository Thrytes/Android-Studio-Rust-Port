//! Bundle-size attribution across base and feature modules.
//!
//! Play Feature Delivery reports a bundle's bytes split by module, but the
//! numbers arrive in several shapes: a build log line (`base 1200000`), a
//! tool summary (`module 'base' size 1.2 MB`) or a hand-written table. This
//! module normalizes all of them into one list, merges repeated modules so a
//! module is never counted twice, and ranks them for the size inspector.
//! Everything is std only and bad input is skipped rather than panicking.

use std::collections::BTreeMap;

/// One module and the bytes attributed to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleSize {
    pub name: String,
    pub bytes: u64,
}

/// One binary unit step; Android tooling labels sizes in powers of 1024.
const STEP: u64 = 1024;

/// Parse a size token such as `1024`, `300 KB` or `1.2 MB` into bytes.
///
/// Units are binary (1 KB = 1024 B) and case-insensitive. A bare number is
/// bytes. Decimals are scaled with integer math so `1.2 MB` lands on the byte
/// instead of near it, and anything that does not fit in a `u64` is rejected.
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
    // Reject ".5", "1." and "1.2.3"; only a plain decimal is a size.
    if int_digits.is_empty() || !int_digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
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
    // Round half up: a displayed size should stay as close as possible to the
    // byte count it was rendered from.
    let rounded = scaled.checked_add(denominator / 2)? / denominator;
    u64::try_from(rounded).ok()
}

/// The byte multiplier for a unit token, or `None` if it is unknown.
fn unit_multiplier(unit: &str) -> Option<u64> {
    let exponent = match unit.to_ascii_uppercase().as_str() {
        "" | "B" | "BYTE" | "BYTES" => 0,
        "K" | "KB" => 1,
        "M" | "MB" => 2,
        "G" | "GB" => 3,
        "T" | "TB" => 4,
        "P" | "PB" => 5,
        _ => return None,
    };
    Some(1u64 << (10 * exponent))
}

/// Parse a multi-line size report, merging entries that name the same module.
///
/// Each non-empty line is either `name size` (`base 1200000`) or
/// `module 'name' size size` (`module 'base' size 1.2 MB`). Blank lines and
/// `#` comments are ignored, and lines that do not parse are skipped so one
/// bad row cannot hide the rest of the report. The result is sorted by name.
pub fn parse(text: &str) -> Vec<ModuleSize> {
    let mut merged: BTreeMap<String, u64> = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((name, bytes)) = parse_line(line) else {
            continue;
        };
        // A module can be reported by more than one tool; its bytes are one
        // total, so sum the parts. Saturating keeps a malformed report usable.
        let entry = merged.entry(name).or_insert(0);
        *entry = entry.saturating_add(bytes);
    }
    merged
        .into_iter()
        .map(|(name, bytes)| ModuleSize { name, bytes })
        .collect()
}

/// Parse one report line into a module name and its bytes.
fn parse_line(line: &str) -> Option<(String, u64)> {
    let first = line.split_whitespace().next()?;
    if first != "module" {
        let name = first.to_string();
        let size_text = line[first.len()..].trim();
        return parse_size(size_text).map(|bytes| (name, bytes));
    }

    // `module 'base' size 1.2 MB` - the name may be quoted because module
    // names can contain spaces, and `size` is a keyword, not part of the name.
    let rest = line[first.len()..].trim_start();
    let (name, rest) = split_name(rest)?;
    let size_text = rest.strip_prefix("size")?.trim_start();
    parse_size(size_text).map(|bytes| (name, bytes))
}

/// Split the name off the rest of a `module ...` line.
fn split_name(rest: &str) -> Option<(String, &str)> {
    if let Some(quote) = rest.chars().next().filter(|c| *c == '\'' || *c == '"') {
        let after = &rest[quote.len_utf8()..];
        let end = after.find(quote)?;
        let name = after[..end].to_string();
        return Some((name, after[end + quote.len_utf8()..].trim_start()));
    }
    let mut parts = rest.splitn(2, char::is_whitespace);
    let name = parts.next()?.to_string();
    Some((name, parts.next().unwrap_or("").trim_start()))
}

/// Total bytes across all entries, saturating instead of overflowing.
pub fn total(entries: &[ModuleSize]) -> u64 {
    entries
        .iter()
        .fold(0u64, |sum, entry| sum.saturating_add(entry.bytes))
}

/// The module with the most bytes, breaking ties by the smaller name.
pub fn largest(entries: &[ModuleSize]) -> Option<&ModuleSize> {
    // max_by keeps the last equal element, so the name comparison is reversed
    // to make the alphabetically first module win a tie.
    entries
        .iter()
        .max_by(|a, b| a.bytes.cmp(&b.bytes).then_with(|| b.name.cmp(&a.name)))
}

/// Attribute each module's share of the total as `(name, bytes, percent)`.
///
/// Rows are sorted by bytes descending, then name, which is the order the
/// size inspector shows: the biggest module first and stable ties.
pub fn attribute(entries: &[ModuleSize]) -> Vec<(String, u64, f32)> {
    let total = total(entries);
    let mut rows: Vec<(String, u64, f32)> = entries
        .iter()
        .map(|entry| {
            (
                entry.name.clone(),
                entry.bytes,
                percent_of(entry.bytes, total),
            )
        })
        .collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    rows
}

/// One-line report: module count, total size and the largest module's share.
pub fn summary(entries: &[ModuleSize]) -> String {
    let total = total(entries);
    match largest(entries) {
        Some(largest) => format!(
            "{} module(s), {} total, largest {} ({:.1}%)",
            entries.len(),
            format_size(total),
            largest.name,
            percent_of(largest.bytes, total)
        ),
        None => format!("0 module(s), {} total, no largest", format_size(total)),
    }
}

/// A module's share of the total in percent, rounded to one decimal.
fn percent_of(bytes: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    // Compute tenths of a percent with integer math, then convert once, so
    // rounding is half-up and the f32 matches the printed summary.
    let tenths = (bytes as u128 * 1000 + total as u128 / 2) / total as u128;
    tenths as f32 / 10.0
}

/// Render bytes with binary units: `512 B`, `1.5 KB`, `2.0 MB`.
fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 7] = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];
    if bytes < STEP {
        return format!("{} B", bytes);
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    // Stop at the last unit so a huge input stays in EB instead of indexing out.
    while value >= STEP as f64 && unit < UNITS.len() - 1 {
        value /= STEP as f64;
        unit += 1;
    }
    format!("{:.1} {}", value, UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;

    fn module(name: &str, bytes: u64) -> ModuleSize {
        ModuleSize {
            name: name.to_string(),
            bytes,
        }
    }

    #[test]
    fn parse_size_accepts_bare_numbers_and_binary_units() {
        assert_eq!(parse_size("1024"), Some(1024));
        assert_eq!(parse_size("300 KB"), Some(300 * KB));
        assert_eq!(parse_size("1.2 MB"), Some(1_258_291));
        assert_eq!(parse_size("2 gb"), Some(2 * 1024 * MB));
        assert_eq!(parse_size("  512 B  "), Some(512));
    }

    #[test]
    fn parse_size_rejects_bad_input() {
        assert_eq!(parse_size(""), None);
        assert_eq!(parse_size("MB"), None);
        assert_eq!(parse_size("-1 MB"), None);
        assert_eq!(parse_size("1 XB"), None);
        assert_eq!(parse_size("1.2.3 MB"), None);
        assert_eq!(parse_size("1. MB"), None);
        assert_eq!(parse_size("16 EB"), None);
    }

    #[test]
    fn parse_reads_name_and_size_lines() {
        let entries = parse("base 1200000\nfeature-a 300000\n");
        assert_eq!(
            entries,
            vec![module("base", 1_200_000), module("feature-a", 300_000)]
        );
    }

    #[test]
    fn parse_reads_module_form() {
        let entries = parse("module 'base' size 1.2 MB");
        assert_eq!(entries, vec![module("base", 1_258_291)]);
    }

    #[test]
    fn parse_merges_duplicate_modules() {
        let entries = parse("base 100\nmodule 'base' size 1 KB\nfeature-a 50");
        assert_eq!(
            entries,
            vec![module("base", 100 + KB), module("feature-a", 50)]
        );
    }

    #[test]
    fn parse_sorts_by_name_and_skips_junk() {
        let entries = parse("# report\nz 1\n\nnot a size\na 2\nm 3\n");
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, vec!["a", "m", "z"]);
    }

    #[test]
    fn attribute_sorts_by_bytes_then_name() {
        let entries = [module("base", 100), module("big", 300), module("mid", 200)];
        let rows = attribute(&entries);
        let names: Vec<&str> = rows.iter().map(|row| row.0.as_str()).collect();
        assert_eq!(names, vec!["big", "mid", "base"]);
    }

    #[test]
    fn attribute_reports_percent_of_total() {
        let entries = [module("base", 600), module("feature-a", 400)];
        let rows = attribute(&entries);
        assert_eq!(rows[0], ("base".to_string(), 600, 60.0));
        assert_eq!(rows[1], ("feature-a".to_string(), 400, 40.0));
    }

    #[test]
    fn attribute_empty_has_no_rows() {
        assert!(attribute(&[]).is_empty());
    }

    #[test]
    fn largest_picks_the_biggest_and_breaks_ties_by_name() {
        let entries = [module("base", 600), module("feature-a", 400)];
        assert_eq!(
            largest(&entries).map(|entry| entry.name.as_str()),
            Some("base")
        );
        let tied = [module("z", 10), module("a", 10)];
        assert_eq!(largest(&tied).map(|entry| entry.name.as_str()), Some("a"));
        assert_eq!(largest(&[]), None);
    }

    #[test]
    fn total_sums_every_module() {
        assert_eq!(
            total(&[module("base", 600), module("feature-a", 400)]),
            1000
        );
        assert_eq!(total(&[]), 0);
    }

    #[test]
    fn summary_names_count_total_and_largest_share() {
        // 1_258_291 + 500_000 + 338_861 = 2 MB, and base is 60% of it.
        let entries = [
            module("base", 1_258_291),
            module("feature-a", 500_000),
            module("feature-b", 338_861),
        ];
        assert_eq!(
            summary(&entries),
            "3 module(s), 2.0 MB total, largest base (60.0%)"
        );
    }

    #[test]
    fn summary_handles_empty_input() {
        assert_eq!(summary(&[]), "0 module(s), 0 B total, no largest");
    }
}
