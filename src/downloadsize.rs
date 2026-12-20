//! Download-size estimates for an APK, kept separate from the exact bytes on disk.
//!
//! The APK Analyzer can only be exact about what it can measure: the file's
//! on-disk size and each ZIP entry's stored size. What a user will actually
//! download from a store is an estimate, because the store may recompress or
//! split the package. This module builds both numbers together and labels the
//! estimate with a `~` so the two are never confused.

/// One binary unit step, matching Android tooling's size labels.
const KB: u64 = 1024;
/// One binary megabyte.
const MB: u64 = 1024 * KB;

/// Exact on-disk bytes next to the estimated download bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeReport {
    pub on_disk: u64,
    pub estimated_download: u64,
}

/// Combine APK entries into an exact on-disk total and an estimated download.
///
/// Each tuple is `(path, size, compressed)`. The path is ignored here; the size
/// is the bytes that entry occupies in the APK. Compressed entries already carry
/// their compressed size, so they are used as-is. Stored entries would arrive
/// uncompressed, so the estimate applies the gzip-like ratio instead.
pub fn from_entries(entries: &[(String, u64, bool)]) -> SizeReport {
    let mut on_disk = 0u64;
    let mut estimated_download = 0u64;
    for (_, size, compressed) in entries {
        // Saturating: only hand-built entries can overflow, and a clamped total
        // is more useful in a size label than a panic.
        on_disk = on_disk.saturating_add(*size);
        let download = if *compressed {
            *size
        } else {
            seven_tenths(*size)
        };
        estimated_download = estimated_download.saturating_add(download);
    }
    SizeReport {
        on_disk,
        estimated_download,
    }
}

/// Estimate a download from an exact size and a compression ratio.
///
/// `compression` is the fraction of the original bytes that survives
/// compression (0.7 means a gzip-like 70%). It is clamped to 0.1..=1.0 so a bad
/// caller cannot produce a zero or larger-than-source estimate.
pub fn estimate(on_disk: u64, compression: f32) -> SizeReport {
    // NaN has no meaningful ratio; treat it as "no compression" rather than
    // letting the float-to-integer cast silently turn it into zero.
    let ratio = if compression.is_nan() {
        1.0
    } else {
        compression.clamp(0.1, 1.0)
    };
    let estimated_download = (on_disk as f64 * ratio as f64).round() as u64;
    SizeReport {
        on_disk,
        estimated_download,
    }
}

/// Exact bytes not expected to be downloaded, never negative.
pub fn difference(report: &SizeReport) -> u64 {
    report.on_disk.saturating_sub(report.estimated_download)
}

/// Combine two reports, e.g. the base APK and one split.
pub fn merge(left: &SizeReport, right: &SizeReport) -> SizeReport {
    SizeReport {
        on_disk: left.on_disk.saturating_add(right.on_disk),
        estimated_download: left
            .estimated_download
            .saturating_add(right.estimated_download),
    }
}

/// Whether the estimate is the same as the exact on-disk size.
pub fn is_exact(report: &SizeReport) -> bool {
    report.estimated_download == report.on_disk
}

/// Human label that keeps the estimate visibly separate from exact bytes.
pub fn label(report: &SizeReport) -> String {
    if is_exact(report) {
        format!("{} on disk (exact)", format_size(report.on_disk))
    } else {
        format!(
            "{} on disk, ~{} estimated download",
            format_size(report.on_disk),
            format_size(report.estimated_download)
        )
    }
}

/// Render a byte count as `B`, `KB` or `MB` with one decimal for scaled units.
///
/// Bytes stay whole: a fraction of a byte means nothing. Larger units use
/// integer tenths so rounding is half-up and independent of float formatting.
pub fn format_size(bytes: u64) -> String {
    if bytes < KB {
        return format!("{bytes} B");
    }
    let (unit_size, unit) = if bytes < MB {
        (KB, "KB")
    } else {
        // The catalog only asks for B/KB/MB; very large APKs stay in MB rather
        // than growing a unit the label contract does not mention.
        (MB, "MB")
    };
    let tenths = (bytes as u128 * 10 + unit_size as u128 / 2) / unit_size as u128;
    format!("{}.{} {unit}", tenths / 10, tenths % 10)
}

/// One-line comparison of the estimate against the exact APK size.
pub fn summary(report: &SizeReport) -> String {
    if is_exact(report) || report.on_disk == 0 {
        return "estimated: same as the APK".to_string();
    }
    let saved = report.on_disk.saturating_sub(report.estimated_download) as u128;
    // Round half up: 20.8% and 21.4% both read better as a whole percent.
    let percent = (saved * 100 + report.on_disk as u128 / 2) / report.on_disk as u128;
    format!("estimated: {percent}% smaller than the APK")
}

/// Round `bytes * 0.7` using integer math, so huge entries do not lose precision.
fn seven_tenths(bytes: u64) -> u64 {
    let rounded = (bytes as u128 * 7 + 5) / 10;
    rounded.min(u64::MAX as u128) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_MB: u64 = 1024 * 1024;

    fn entry(path: &str, size: u64, compressed: bool) -> (String, u64, bool) {
        (path.to_string(), size, compressed)
    }

    #[test]
    fn from_entries_mixes_compressed_and_stored_entries() {
        let entries = [
            entry("res/drawable/icon.png", 1_000_000, true),
            entry("classes.dex", 2_000_000, false),
            entry("lib/arm64/libapp.so", 500_000, true),
        ];
        let report = from_entries(&entries);
        assert_eq!(report.on_disk, 3_500_000);
        // 1_000_000 + round(2_000_000 * 0.7) + 500_000
        assert_eq!(report.estimated_download, 2_900_000);
    }

    #[test]
    fn from_entries_all_stored_applies_the_ratio_to_every_entry() {
        let entries = [
            entry("a.bin", 1_000_000, false),
            entry("b.bin", 2_000_000, false),
        ];
        let report = from_entries(&entries);
        assert_eq!(report.on_disk, 3_000_000);
        assert_eq!(report.estimated_download, 2_100_000);
    }

    #[test]
    fn from_entries_empty_is_zero_and_exact() {
        let report = from_entries(&[]);
        assert_eq!(
            report,
            SizeReport {
                on_disk: 0,
                estimated_download: 0
            }
        );
        assert!(is_exact(&report));
    }

    #[test]
    fn estimate_applies_the_ratio() {
        let report = estimate(10 * TEST_MB, 0.5);
        assert_eq!(report.on_disk, 10 * TEST_MB);
        assert_eq!(report.estimated_download, 5 * TEST_MB);
    }

    #[test]
    fn estimate_clamps_a_low_ratio() {
        let report = estimate(1000, 0.0);
        assert_eq!(report.estimated_download, 100);
    }

    #[test]
    fn estimate_clamps_a_high_ratio() {
        let report = estimate(1000, 2.0);
        assert_eq!(report.estimated_download, 1000);
    }

    #[test]
    fn is_exact_is_true_when_the_estimate_matches() {
        assert!(is_exact(&estimate(1000, 1.0)));
    }

    #[test]
    fn is_exact_is_false_when_the_estimate_differs() {
        assert!(!is_exact(&estimate(1000, 0.5)));
    }

    #[test]
    fn label_marks_an_estimate_with_a_tilde() {
        let report = SizeReport {
            on_disk: 13_000_000,
            estimated_download: 10_300_000,
        };
        assert_eq!(
            label(&report),
            "12.4 MB on disk, ~9.8 MB estimated download"
        );
    }

    #[test]
    fn label_says_exact_when_there_is_nothing_to_estimate() {
        let report = SizeReport {
            on_disk: 13_000_000,
            estimated_download: 13_000_000,
        };
        assert_eq!(label(&report), "12.4 MB on disk (exact)");
    }

    #[test]
    fn format_size_uses_binary_units() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1024), "1.0 KB");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(TEST_MB), "1.0 MB");
        assert_eq!(format_size(13_000_000), "12.4 MB");
    }

    #[test]
    fn summary_reports_the_smaller_percentage() {
        let report = SizeReport {
            on_disk: 13_000_000,
            estimated_download: 10_300_000,
        };
        assert_eq!(summary(&report), "estimated: 21% smaller than the APK");
    }

    #[test]
    fn summary_reports_same_when_nothing_is_saved() {
        let report = SizeReport {
            on_disk: 13_000_000,
            estimated_download: 13_000_000,
        };
        assert_eq!(summary(&report), "estimated: same as the APK");
    }

    #[test]
    fn difference_and_merge_handle_splits() {
        let base = SizeReport {
            on_disk: 1_000,
            estimated_download: 700,
        };
        let split = SizeReport {
            on_disk: 500,
            estimated_download: 900,
        };
        assert_eq!(difference(&base), 300);
        // Never negative when the estimate is larger.
        assert_eq!(difference(&split), 0);
        assert_eq!(
            merge(&base, &split),
            SizeReport {
                on_disk: 1_500,
                estimated_download: 1_600
            }
        );
    }
}
