//! Compare two APK entry listings and explain where a build's size changed.
//!
//! An APK is a ZIP archive, so both builds can be reduced to their entry names
//! plus uncompressed and compressed sizes. Matching entries by path turns a
//! pair of opaque archives into added, removed and changed rows. Everything is
//! std only and compiles on its own (`rustc --test src/apkcompare.rs`).

use std::collections::{BTreeMap, BTreeSet};

/// One file inside an APK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub compressed: u64,
}

/// Binary unit labels in ascending order; the index is the power of 1024.
const UNITS: [&str; 7] = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];

/// One binary unit step.
const STEP: u64 = 1024;

/// Parse a size such as `1.2 MB`, `12 KB`, `800 B` or a bare byte count.
///
/// Units are binary (1024) and case-insensitive. The decimal part is scaled
/// with integer arithmetic and rounded half up, so `1.2 MB` lands on a byte
/// instead of a float approximation.
pub fn parse_size(value: &str) -> Option<u64> {
    let text = value.trim();
    if text.is_empty() {
        return None;
    }

    // The number is digits plus at most one dot; the rest is the unit token.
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
    let denominator = 10u128.checked_pow(frac_digits.len() as u32)?;
    let scaled = combined.checked_mul(multiplier as u128)?;
    // Half up keeps a typed size as close as possible to the intended byte.
    let rounded = scaled.checked_add(denominator / 2)? / denominator;
    u64::try_from(rounded).ok()
}

/// The byte multiplier for a unit token, or `None` if it is unknown.
fn unit_multiplier(unit: &str) -> Option<u64> {
    let upper = unit.to_ascii_uppercase();
    let exponent = match upper.as_str() {
        "" | "B" | "BYTE" | "BYTES" => 0,
        "K" | "KB" | "KIB" => 1,
        "M" | "MB" | "MIB" => 2,
        "G" | "GB" | "GIB" => 3,
        "T" | "TB" | "TIB" => 4,
        "P" | "PB" | "PIB" => 5,
        "E" | "EB" | "EIB" => 6,
        _ => return None,
    };
    Some(1u64 << (10 * exponent))
}

/// Parse an entry listing.
///
/// Each non-empty line is either `path  size  [compressed]` or
/// `size  [compressed]  path`. A repeated path keeps its first position but
/// the last line's values win, because a later listing row is the newer one.
pub fn parse_listing(text: &str) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let Some(entry) = parse_line(&tokens) else {
            continue;
        };
        match entries.iter_mut().find(|kept| kept.path == entry.path) {
            Some(kept) => *kept = entry,
            None => entries.push(entry),
        }
    }
    entries
}

/// Parse one listing line after it has been split into whitespace tokens.
fn parse_line(tokens: &[&str]) -> Option<Entry> {
    // Size first: `12 KB  path` or `12 KB  900 KB  path`.
    if let Some((used, size)) = size_prefix(tokens) {
        let (rest, compressed) = match size_prefix(&tokens[used..]) {
            Some((more, compressed)) => (used + more, compressed),
            None => (used, 0),
        };
        let path = tokens[rest..].join(" ");
        if path.is_empty() {
            return None;
        }
        return Some(Entry {
            path,
            size,
            compressed,
        });
    }

    // Path first: `path  1.2 MB  900 KB`. Read sizes from the end so a path
    // containing spaces stays intact.
    let (last_start, last_size) = size_suffix(tokens)?;
    let (first_start, first_size) = match size_suffix(&tokens[..last_start]) {
        Some((start, size)) => (start, size),
        None => (last_start, last_size),
    };
    let path = tokens[..first_start].join(" ");
    if path.is_empty() {
        return None;
    }
    let (size, compressed) = if first_start == last_start {
        // Only one size was listed; compressed size is unknown.
        (last_size, 0)
    } else {
        (first_size, last_size)
    };
    Some(Entry {
        path,
        size,
        compressed,
    })
}

/// Read one size from the start of `tokens`; returns the tokens consumed.
fn size_prefix(tokens: &[&str]) -> Option<(usize, u64)> {
    if tokens.len() >= 2 {
        if let Some(size) = parse_size(&format!("{} {}", tokens[0], tokens[1])) {
            return Some((2, size));
        }
    }
    parse_size(tokens.first()?).map(|size| (1, size))
}

/// Read one size from the end of `tokens`; returns where it starts.
fn size_suffix(tokens: &[&str]) -> Option<(usize, u64)> {
    let len = tokens.len();
    if len >= 2 {
        if let Some(size) = parse_size(&format!("{} {}", tokens[len - 2], tokens[len - 1])) {
            return Some((len - 2, size));
        }
    }
    parse_size(tokens.last()?).map(|size| (len - 1, size))
}

/// Size and compressed-size deltas for every path in either build.
///
/// Added rows count up from zero, removed rows count down to zero. Unchanged
/// paths stay in the result with zero deltas. Rows are ordered by the absolute
/// size delta, largest first, then by path so equal changes are deterministic.
pub fn compare(old: &[Entry], new: &[Entry]) -> Vec<(String, i64, i64)> {
    let mut old_by_path: BTreeMap<&str, &Entry> = BTreeMap::new();
    let mut new_by_path: BTreeMap<&str, &Entry> = BTreeMap::new();
    for entry in old {
        old_by_path.insert(entry.path.as_str(), entry);
    }
    for entry in new {
        new_by_path.insert(entry.path.as_str(), entry);
    }

    let mut paths: BTreeSet<&str> = BTreeSet::new();
    paths.extend(old_by_path.keys().copied());
    paths.extend(new_by_path.keys().copied());

    let mut rows: Vec<(String, i64, i64)> = paths
        .into_iter()
        .map(|path| {
            let old_entry = old_by_path.get(path).copied();
            let new_entry = new_by_path.get(path).copied();
            let old_size = old_entry.map_or(0, |entry| entry.size);
            let old_compressed = old_entry.map_or(0, |entry| entry.compressed);
            let new_size = new_entry.map_or(0, |entry| entry.size);
            let new_compressed = new_entry.map_or(0, |entry| entry.compressed);
            (
                path.to_string(),
                delta(new_size, old_size),
                delta(new_compressed, old_compressed),
            )
        })
        .collect();

    rows.sort_by(|left, right| {
        right
            .1
            .unsigned_abs()
            .cmp(&left.1.unsigned_abs())
            .then_with(|| left.0.cmp(&right.0))
    });
    rows
}

/// `new - old` clamped to `i64`, because entry sizes are `u64`.
fn delta(new: u64, old: u64) -> i64 {
    let difference = new as i128 - old as i128;
    difference.clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

/// One comparison of two builds ready for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// Every path with its size and compressed-size deltas, largest first.
    pub rows: Vec<(String, i64, i64)>,
    /// Rows whose uncompressed size actually changed.
    pub changed: usize,
    /// Paths only in the new build.
    pub added: usize,
    /// Paths only in the old build.
    pub removed: usize,
    /// `summary` of the two builds.
    pub summary: String,
}

/// Compare two listings and count what changed.
pub fn report(old: &[Entry], new: &[Entry]) -> Report {
    let rows = compare(old, new);
    Report {
        changed: rows.iter().filter(|(_, size, _)| *size != 0).count(),
        added: added(old, new).len(),
        removed: removed(old, new).len(),
        summary: summary(old, new),
        rows,
    }
}

/// New entries whose path did not exist in `old`, in listing order.
pub fn added<'a>(old: &[Entry], new: &'a [Entry]) -> Vec<&'a Entry> {
    let old_paths: BTreeSet<&str> = old.iter().map(|entry| entry.path.as_str()).collect();
    new.iter()
        .filter(|entry| !old_paths.contains(entry.path.as_str()))
        .collect()
}

/// Old entries whose path is gone from `new`, in listing order.
pub fn removed<'a>(old: &'a [Entry], new: &[Entry]) -> Vec<&'a Entry> {
    let new_paths: BTreeSet<&str> = new.iter().map(|entry| entry.path.as_str()).collect();
    old.iter()
        .filter(|entry| !new_paths.contains(entry.path.as_str()))
        .collect()
}

/// Total uncompressed size of every entry.
pub fn total(entries: &[Entry]) -> u64 {
    // Saturating: only hand-built entries can overflow, and a clamped total is
    // more useful in a size report than a panic.
    entries
        .iter()
        .fold(0u64, |sum, entry| sum.saturating_add(entry.size))
}

/// One-line APK size change: `APK grew 1.2 MB (+3.4%)`, `APK shrank ...` or
/// `APK unchanged`.
///
/// An empty old build has no baseline for a percentage. It is reported as a
/// 100% increase (or a 100% decrease in the other direction) instead of
/// dividing by zero.
pub fn summary(old: &[Entry], new: &[Entry]) -> String {
    let old_total = total(old);
    let new_total = total(new);
    if old_total == new_total {
        return "APK unchanged".to_string();
    }

    let difference = new_total.abs_diff(old_total);
    let percent = if old_total == 0 {
        100.0
    } else {
        difference as f64 / old_total as f64 * 100.0
    };
    if new_total > old_total {
        format!("APK grew {} (+{:.1}%)", human_size(difference), percent)
    } else {
        format!("APK shrank {} (-{:.1}%)", human_size(difference), percent)
    }
}

/// Human-readable binary size: `512 B`, `1.5 KB`, `12 MB`, `1.2 GB`.
fn human_size(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = 0;
    // Stop at the last unit so a huge input stays in EB instead of indexing out.
    while value >= STEP as f64 && unit < UNITS.len() - 1 {
        value /= STEP as f64;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value < 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;

    fn entry(path: &str, size: u64, compressed: u64) -> Entry {
        Entry {
            path: path.to_string(),
            size,
            compressed,
        }
    }

    #[test]
    fn parses_size_forms() {
        assert_eq!(parse_size("800 B"), Some(800));
        assert_eq!(parse_size("12 KB"), Some(12 * KB));
        assert_eq!(parse_size("1.2 MB"), Some(1_258_291));
        assert_eq!(parse_size("1024"), Some(1024));
        assert_eq!(parse_size("2 mb"), Some(2 * MB));
        assert_eq!(parse_size("1.5 KB"), Some(1536));
        assert_eq!(parse_size(""), None);
        assert_eq!(parse_size("nope"), None);
        assert_eq!(parse_size("-1 KB"), None);
        assert_eq!(parse_size("1.2.3 MB"), None);
    }

    #[test]
    fn parses_path_first_listing() {
        let entries =
            parse_listing("res/drawable/icon.png  1.2 MB  900 KB\nclasses.dex  12 KB  8 KB\n");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].path, "res/drawable/icon.png");
        assert_eq!(entries[0].size, 1_258_291);
        assert_eq!(entries[0].compressed, 900 * KB);
        assert_eq!(entries[1].path, "classes.dex");
        assert_eq!(entries[1].size, 12 * KB);
        assert_eq!(entries[1].compressed, 8 * KB);
    }

    #[test]
    fn parses_size_first_listing() {
        let entries = parse_listing("12 KB  AndroidManifest.xml\n2 MB  1.5 MB  classes.dex\n");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].path, "AndroidManifest.xml");
        assert_eq!(entries[0].size, 12 * KB);
        // A single size has no compressed figure.
        assert_eq!(entries[0].compressed, 0);
        assert_eq!(entries[1].path, "classes.dex");
        assert_eq!(entries[1].size, 2 * MB);
        assert_eq!(entries[1].compressed, MB + MB / 2);
    }

    #[test]
    fn listing_dedupes_by_path_keeping_the_last_values() {
        let entries = parse_listing("a.dex  1 KB  1 KB\nb.dex  2 KB  2 KB\na.dex  3 KB  3 KB\n");
        assert_eq!(entries.len(), 2);
        // The first position is kept, but the later row wins.
        assert_eq!(entries[0], entry("a.dex", 3 * KB, 3 * KB));
        assert_eq!(entries[1], entry("b.dex", 2 * KB, 2 * KB));
    }

    #[test]
    fn compare_reports_added_removed_and_changed_sorted() {
        let old = vec![
            entry("a.dex", 100, 50),
            entry("b.dex", 200, 100),
            entry("c.dex", 300, 150),
        ];
        let new = vec![
            entry("a.dex", 150, 60),
            entry("b.dex", 100, 90),
            entry("d.dex", 400, 200),
        ];
        assert_eq!(
            compare(&old, &new),
            vec![
                ("d.dex".to_string(), 400, 200),
                ("c.dex".to_string(), -300, -150),
                ("b.dex".to_string(), -100, -10),
                ("a.dex".to_string(), 50, 10),
            ]
        );
    }

    #[test]
    fn added_lists_only_new_paths() {
        let old = vec![entry("a", 1, 1), entry("b", 2, 2)];
        let new = vec![entry("b", 3, 3), entry("c", 4, 4), entry("d", 5, 5)];
        let paths: Vec<&str> = added(&old, &new)
            .iter()
            .map(|entry| entry.path.as_str())
            .collect();
        assert_eq!(paths, vec!["c", "d"]);
    }

    #[test]
    fn removed_lists_only_old_paths() {
        let old = vec![entry("a", 1, 1), entry("b", 2, 2), entry("c", 3, 3)];
        let new = vec![entry("b", 4, 4)];
        let paths: Vec<&str> = removed(&old, &new)
            .iter()
            .map(|entry| entry.path.as_str())
            .collect();
        assert_eq!(paths, vec!["a", "c"]);
    }

    #[test]
    fn total_sums_uncompressed_sizes() {
        let entries = vec![entry("a", 100, 10), entry("b", 250, 20)];
        assert_eq!(total(&entries), 350);
        assert_eq!(total(&[]), 0);
    }

    #[test]
    fn summary_reports_growth() {
        let old = vec![entry("a", 10 * MB, 10 * MB)];
        let new = vec![entry("a", 10 * MB + 1_258_291, 10 * MB + 1_258_291)];
        assert_eq!(summary(&old, &new), "APK grew 1.2 MB (+12.0%)");
    }

    #[test]
    fn summary_reports_no_change() {
        let old = vec![entry("a", 100, 50)];
        let new = vec![entry("b", 100, 50)];
        assert_eq!(summary(&old, &new), "APK unchanged");
        assert_eq!(summary(&[], &[]), "APK unchanged");
    }

    #[test]
    fn summary_handles_an_empty_old_build() {
        let new = vec![entry("a", 1_258_291, 900 * KB)];
        assert_eq!(summary(&[], &new), "APK grew 1.2 MB (+100.0%)");
    }

    #[test]
    fn summary_reports_shrinkage() {
        let old = vec![entry("a", 2000, 1000)];
        let new = vec![entry("a", 1000, 500)];
        assert_eq!(summary(&old, &new), "APK shrank 1000 B (-50.0%)");
    }

    #[test]
    fn report_counts_added_removed_and_changed() {
        let old = vec![
            entry("keep", 100, 10),
            entry("gone", 50, 5),
            entry("grow", 10, 1),
        ];
        let new = vec![
            entry("keep", 100, 10),
            entry("new", 70, 7),
            entry("grow", 90, 9),
        ];
        let report = report(&old, &new);
        assert_eq!(report.added, 1);
        assert_eq!(report.removed, 1);
        // grow, the removed entry and the added entry all changed size.
        assert_eq!(report.changed, 3);
        assert_eq!(report.rows.len(), 4);
        // Largest absolute change (grow, +80) comes first.
        assert_eq!(report.rows[0].0, "grow");
        assert_eq!(report.summary, summary(&old, &new));
    }

    #[test]
    fn report_of_identical_builds_is_empty() {
        let build = vec![entry("a", 100, 10), entry("b", 200, 20)];
        let report = report(&build, &build);
        assert_eq!(report.added, 0);
        assert_eq!(report.removed, 0);
        assert_eq!(report.changed, 0);
        assert_eq!(report.summary, "APK unchanged");
    }
}
