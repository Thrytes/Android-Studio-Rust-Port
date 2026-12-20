//! Resource shrinker report inspection for release builds.
//!
//! The AGP resource shrinker writes `resources.txt`, one line per resource,
//! with the path, the byte size and why the resource survived or was dropped.
//! The interesting case is a drawable that looks unused but is still in the
//! release APK: the reason column names the class or library that references
//! it, which is exactly what [`explain`] surfaces for a given path.

/// One line of a resource shrinker report.
#[derive(Debug, Clone)]
pub struct ShrinkEntry {
    pub path: String,
    pub size: u64,
    pub reason: String,
}

const KB: u64 = 1024;
const MB: u64 = KB * 1024;

/// Parse AGP `resources.txt` style lines.
///
/// Accepted forms are `path size reason...` (for example
/// `app/src/main/res/drawable/foo.png 1234 referenced from com.app.Main`)
/// and removal markers written as `- path size`. Sizes may carry a K or M
/// suffix. Lines without a path and a parsable size are skipped.
pub fn parse(text: &str) -> Vec<ShrinkEntry> {
    let mut entries = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        let mut fields = line.split_whitespace();
        let Some(first) = fields.next() else {
            continue;
        };

        // A leading dash marks a removed resource; the next field is the path.
        let (path, marked_removed) = if first == "-" {
            match fields.next() {
                Some(path) => (path, true),
                None => continue,
            }
        } else {
            (first, false)
        };

        let Some(size) = fields.next().and_then(parse_size) else {
            continue;
        };
        let reason = fields.collect::<Vec<_>>().join(" ");
        // Marker lines carry no reason text, so record the removal explicitly
        // and keep them in the removed bucket.
        let reason = if marked_removed {
            "removed".to_string()
        } else {
            reason
        };

        entries.push(ShrinkEntry {
            path: path.to_string(),
            size,
            reason,
        });
    }
    entries
}

/// Reason recorded for `path`, matching the full path or a suffix of it.
///
/// The suffix form lets a caller ask about `drawable/foo.png` without knowing
/// the module prefix of the report. Suffixes must end on a path boundary, so
/// `foo.png` never matches `myfoo.png`.
pub fn explain<'a>(entries: &'a [ShrinkEntry], path: &str) -> Option<&'a str> {
    let wanted = path.replace('\\', "/");
    entries
        .iter()
        .find(|entry| {
            suffix_at_boundary(&entry.path, &wanted) || suffix_at_boundary(&wanted, &entry.path)
        })
        .map(|entry| entry.reason.as_str())
}

/// Whether `short` is a whole trailing path of `long` (segment-aligned).
fn suffix_at_boundary(long: &str, short: &str) -> bool {
    long.strip_suffix(short)
        .map(|prefix| prefix.is_empty() || prefix.ends_with('/'))
        .unwrap_or(false)
}

/// Entries whose reason says they were referenced or kept.
pub fn kept(entries: &[ShrinkEntry]) -> Vec<&ShrinkEntry> {
    entries.iter().filter(|entry| is_kept(entry)).collect()
}

/// Entries whose reason says they were removed.
pub fn removed(entries: &[ShrinkEntry]) -> Vec<&ShrinkEntry> {
    entries.iter().filter(|entry| is_removed(entry)).collect()
}

/// `(kept bytes, removed bytes, all bytes)` across the report.
pub fn totals(entries: &[ShrinkEntry]) -> (u64, u64, u64) {
    let mut kept_bytes = 0;
    let mut removed_bytes = 0;
    let mut all_bytes = 0;
    for entry in entries {
        all_bytes += entry.size;
        if is_removed(entry) {
            removed_bytes += entry.size;
        } else if is_kept(entry) {
            kept_bytes += entry.size;
        }
    }
    (kept_bytes, removed_bytes, all_bytes)
}

/// One-line digest such as `12 resource(s): 9 kept (1.2 MB), 3 removed (300 KB)`.
pub fn summary(entries: &[ShrinkEntry]) -> String {
    let kept_entries = kept(entries);
    let removed_entries = removed(entries);
    let (kept_bytes, removed_bytes, _) = totals(entries);
    format!(
        "{} resource(s): {} kept ({}), {} removed ({})",
        entries.len(),
        kept_entries.len(),
        human_size(kept_bytes),
        removed_entries.len(),
        human_size(removed_bytes)
    )
}

fn is_kept(entry: &ShrinkEntry) -> bool {
    let reason = entry.reason.to_ascii_lowercase();
    reason.contains("referenced") || reason.contains("kept")
}

fn is_removed(entry: &ShrinkEntry) -> bool {
    entry.reason.to_ascii_lowercase().contains("removed")
}

/// Parse a byte count with an optional K/M suffix (`1234`, `1.5K`, `2M`).
fn parse_size(token: &str) -> Option<u64> {
    let token = token.trim();
    // Accept both `12K` and `12KB`; the B adds no information here.
    let token = token
        .strip_suffix('B')
        .or_else(|| token.strip_suffix('b'))
        .unwrap_or(token);

    let (number, multiplier) = match token.as_bytes().last() {
        Some(b'K') | Some(b'k') => (&token[..token.len() - 1], KB),
        Some(b'M') | Some(b'm') => (&token[..token.len() - 1], MB),
        _ => (token, 1),
    };

    let (whole, fraction) = match number.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (number, None),
    };
    if whole.is_empty() || !whole.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let whole: u64 = whole.parse().ok()?;
    let mut value = whole.checked_mul(multiplier)?;

    if let Some(fraction) = fraction {
        if fraction.is_empty() || !fraction.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let digits: u32 = fraction.len().try_into().ok()?;
        let part: u64 = fraction.parse().ok()?;
        let scale = 10u64.checked_pow(digits)?;
        // Round to the nearest byte instead of truncating 1.5K to 1535.
        let extra = part.checked_mul(multiplier)?.checked_add(scale / 2)? / scale;
        value = value.checked_add(extra)?;
    }
    Some(value)
}

/// Human-readable size with one decimal, trimmed when it is exact.
fn human_size(bytes: u64) -> String {
    if bytes >= MB {
        format!("{} MB", one_decimal(bytes, MB))
    } else if bytes >= KB {
        format!("{} KB", one_decimal(bytes, KB))
    } else {
        format!("{bytes} B")
    }
}

fn one_decimal(bytes: u64, unit: u64) -> String {
    let text = format!("{:.1}", bytes as f64 / unit as f64);
    // Keep exact multiples terse: `300 KB`, not `300.0 KB`.
    text.strip_suffix(".0").unwrap_or(&text).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, size: u64, reason: &str) -> ShrinkEntry {
        ShrinkEntry {
            path: path.to_string(),
            size,
            reason: reason.to_string(),
        }
    }

    #[test]
    fn parses_referenced_line() {
        let entries =
            parse("app/src/main/res/drawable/foo.png 1234 referenced from com.app.Main\n");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "app/src/main/res/drawable/foo.png");
        assert_eq!(entries[0].size, 1234);
        assert_eq!(entries[0].reason, "referenced from com.app.Main");
    }

    #[test]
    fn parses_removed_marker() {
        let entries = parse("- app/src/main/res/drawable/unused.png 800\n");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "app/src/main/res/drawable/unused.png");
        assert_eq!(entries[0].size, 800);
        assert_eq!(entries[0].reason, "removed");
    }

    #[test]
    fn parses_removed_suffix() {
        let entries = parse("app/src/main/res/drawable/gone.png 2K removed\n");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].size, 2 * KB);
        assert_eq!(entries[0].reason, "removed");
    }

    #[test]
    fn parses_size_suffixes() {
        let entries = parse(
            "a.png 1.5K referenced from com.app.Main\n\
             b.png 2M referenced from com.app.Main\n\
             c.png 512B referenced from com.app.Main\n\
             d.png 300 removed\n",
        );
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].size, 1536);
        assert_eq!(entries[1].size, 2 * MB);
        assert_eq!(entries[2].size, 512);
        assert_eq!(entries[3].size, 300);
    }

    #[test]
    fn skips_malformed_lines() {
        let entries = parse("\n# comment\nnot a resource line\nfoo.png nope referenced from X\n");
        assert!(entries.is_empty());
    }

    #[test]
    fn explains_by_full_path_and_suffix() {
        let entries = parse(
            "app/src/main/res/drawable/foo.png 1234 referenced from com.app.Main\n\
             - app/src/main/res/drawable/bar.png 800\n",
        );
        assert_eq!(
            explain(&entries, "app/src/main/res/drawable/foo.png"),
            Some("referenced from com.app.Main")
        );
        assert_eq!(
            explain(&entries, "drawable/foo.png"),
            Some("referenced from com.app.Main")
        );
        assert_eq!(explain(&entries, "drawable/bar.png"), Some("removed"));
    }

    #[test]
    fn explain_missing_path() {
        let entries = parse(
            "app/src/main/res/drawable/foo.png 1234 referenced from com.app.Main\n",
        );
        assert_eq!(explain(&entries, "drawable/missing.png"), None);
    }

    #[test]
    fn suffix_matches_only_whole_path_segments() {
        let entries = parse(
            "app/src/main/res/drawable/myfoo.png 100 referenced from com.app.Main\n\
             app/src/main/res/drawable/foo.png 200 referenced from com.app.Other\n",
        );
        // `foo.png` must not match `myfoo.png`.
        assert_eq!(
            explain(&entries, "foo.png"),
            Some("referenced from com.app.Other")
        );
        assert_eq!(
            explain(&entries, "drawable/myfoo.png"),
            Some("referenced from com.app.Main")
        );
    }

    #[test]
    fn keeps_only_referenced_entries() {
        let entries = parse(
            "a.png 100 referenced from com.app.Main\n\
             b.png 200 kept for com.app.Other\n\
             - c.png 300\n",
        );
        let kept_entries = kept(&entries);
        assert_eq!(kept_entries.len(), 2);
        assert_eq!(kept_entries[0].path, "a.png");
        assert_eq!(kept_entries[1].path, "b.png");
    }

    #[test]
    fn lists_removed_entries() {
        let entries = parse(
            "a.png 100 referenced from com.app.Main\n\
             - b.png 200\n\
             c.png 300 removed\n",
        );
        let removed_entries = removed(&entries);
        assert_eq!(removed_entries.len(), 2);
        assert_eq!(removed_entries[0].path, "b.png");
        assert_eq!(removed_entries[1].path, "c.png");
    }

    #[test]
    fn totals_kept_removed_and_all() {
        let entries = parse(
            "a.png 1K referenced from com.app.Main\n\
             b.png 2K referenced from com.app.Main\n\
             - c.png 300\n\
             d.png 500 removed\n",
        );
        assert_eq!(totals(&entries), (3 * KB, 800, 3 * KB + 800));
    }

    #[test]
    fn summary_counts_and_sizes() {
        let entries = parse(
            "a.png 1200K referenced from com.app.Main\n\
             - b.png 300K\n",
        );
        assert_eq!(
            summary(&entries),
            "2 resource(s): 1 kept (1.2 MB), 1 removed (300 KB)"
        );
    }

    #[test]
    fn empty_report() {
        let entries = parse("");
        assert!(entries.is_empty());
        assert!(kept(&entries).is_empty());
        assert!(removed(&entries).is_empty());
        assert_eq!(totals(&entries), (0, 0, 0));
        assert_eq!(
            summary(&entries),
            "0 resource(s): 0 kept (0 B), 0 removed (0 B)"
        );
        assert_eq!(explain(&entries, "anything"), None);
    }

    #[test]
    fn entry_helper_is_usable() {
        // Keep the helper honest: it mirrors the struct the API exposes.
        let one = entry("x.png", 1, "removed");
        assert_eq!(one.path, "x.png");
        assert_eq!(one.size, 1);
        assert_eq!(one.reason, "removed");
    }
}
