//! WebP conversion planning for image assets.
//!
//! This models the Android Studio "Convert to WebP" flow: decide which images
//! are eligible, estimate the converted size, and preview the change before a
//! file is replaced. There is no WebP encoder in this environment, so nothing
//! here writes a `.webp` file; the sizes are estimates and the actual encoding
//! step stays out of scope. Callers may show the plan and the savings, but
//! must not claim a conversion happened.
//!
//! Everything is std only and free of crate references, so the file compiles
//! and tests on its own as a crate root.

/// Binary unit step, matching how Android tooling labels file sizes.
const KB: u64 = 1024;
/// One megabyte in binary units.
const MB: u64 = KB * 1024;

/// One planned conversion: the source path and both sizes in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversion {
    pub path: String,
    pub original: u64,
    pub webp: u64,
}

/// Whether `path` is an image this tool would convert.
///
/// Only PNG and JPEG sources are eligible; already-WebP assets are left alone
/// because re-encoding them is a quality decision, not a size win. The
/// extension check is case-insensitive, and an empty file has nothing to
/// convert.
pub fn eligible(path: &str, size: u64) -> bool {
    if size == 0 {
        return false;
    }
    let Some((_, extension)) = path.rsplit_once('.') else {
        return false;
    };
    extension.eq_ignore_ascii_case("png")
        || extension.eq_ignore_ascii_case("jpg")
        || extension.eq_ignore_ascii_case("jpeg")
}

/// Estimated WebP size in bytes for an `original`-byte image.
///
/// Lossy WebP usually lands near 60% of the source and lossless near 85%;
/// these are planning numbers, not encoder output. Values round half up and
/// never reach zero, because a valid image container is at least one byte.
pub fn estimate(original: u64, lossless: bool) -> u64 {
    let percent: u128 = if lossless { 85 } else { 60 };
    // u128 keeps `original * percent` exact for every u64 input.
    let scaled = (original as u128 * percent + 50) / 100;
    scaled.clamp(1, u64::MAX as u128) as u64
}

/// Conversion plan for `paths`, sorted by path.
///
/// Ineligible entries are dropped rather than reported, because the caller is
/// about to convert everything in the plan. Sizes come from [`estimate`].
pub fn plan(paths: &[(String, u64)], lossless: bool) -> Vec<Conversion> {
    let mut planned: Vec<Conversion> = paths
        .iter()
        .filter(|(path, size)| eligible(path, *size))
        .map(|(path, size)| Conversion {
            path: path.clone(),
            original: *size,
            webp: estimate(*size, lossless),
        })
        .collect();
    // Sort after collecting so input order does not leak into the preview list.
    planned.sort_by(|a, b| a.path.cmp(&b.path));
    planned
}

/// Total original and estimated WebP bytes across `conversions`.
pub fn compare(conversions: &[Conversion]) -> (u64, u64) {
    conversions
        .iter()
        .fold((0, 0), |(original, webp), conversion| {
            (
                original.saturating_add(conversion.original),
                webp.saturating_add(conversion.webp),
            )
        })
}

/// Fraction of the original bytes saved, rounded to two decimals.
///
/// A zero-byte original has no meaningful ratio, so it reports 0.0. The result
/// is never negative: a conversion that grew the file saved nothing.
pub fn savings_ratio(original: u64, webp: u64) -> f32 {
    if original == 0 {
        return 0.0;
    }
    // f64 first keeps the division accurate for large byte counts; the API
    // only needs f32 precision.
    let ratio = (original.saturating_sub(webp) as f64 / original as f64 * 100.0).round() / 100.0;
    ratio as f32
}

/// One-line plan total, e.g. `3 file(s): 1.2 MB -> 720 KB (40% saved)`.
pub fn summary(conversions: &[Conversion]) -> String {
    let (original, webp) = compare(conversions);
    format!(
        "{} file(s): {} -> {} ({}% saved)",
        conversions.len(),
        compact_size(original),
        compact_size(webp),
        percent_saved(original, webp)
    )
}

/// Render a byte count as `B`, `KB` or `MB` with one decimal for scaled units.
///
/// Bytes stay whole. Units are binary (1024), like the rest of the IDE, and
/// sizes at or above a megabyte stay in MB because that is the largest unit
/// this label contract mentions.
pub fn format_size(bytes: u64) -> String {
    if bytes < KB {
        return format!("{bytes} B");
    }
    let (unit_size, unit) = if bytes < MB { (KB, "KB") } else { (MB, "MB") };
    // Integer tenths, rounded half up, so huge counts cannot lose precision.
    let tenths = (bytes as u128 * 10 + unit_size as u128 / 2) / unit_size as u128;
    format!("{}.{} {unit}", tenths / 10, tenths % 10)
}

/// `format_size` without a trailing `.0`, for the one-line summary.
///
/// `720.0 KB` reads as noise inside a sentence; the decimal only earns its
/// place when it carries information.
fn compact_size(bytes: u64) -> String {
    let text = format_size(bytes);
    match text.split_once(' ') {
        Some((number, unit)) => match number.strip_suffix(".0") {
            Some(whole) => format!("{whole} {unit}"),
            None => text,
        },
        None => text,
    }
}

/// Whole percentage saved, rounded half up and capped at 100.
fn percent_saved(original: u64, webp: u64) -> u64 {
    if original == 0 {
        return 0;
    }
    // Work in u128 so the multiplication cannot overflow on huge totals.
    let saved = original.saturating_sub(webp) as u128;
    let percent = (saved * 100 + original as u128 / 2) / original as u128;
    percent.min(100) as u64
}

/// Preview lines for one conversion: path, both sizes and the savings ratio.
///
/// The caller shows these before replacing the source file, so the ratio is
/// the same value [`savings_ratio`] reports rather than a compression factor.
pub fn preview_lines(conversion: &Conversion) -> Vec<String> {
    vec![
        conversion.path.clone(),
        format!("original: {}", format_size(conversion.original)),
        format!("estimated: {}", format_size(conversion.webp)),
        format!(
            "ratio: {:.2}",
            savings_ratio(conversion.original, conversion.webp)
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversion(path: &str, original: u64, webp: u64) -> Conversion {
        Conversion {
            path: path.to_string(),
            original,
            webp,
        }
    }

    #[test]
    fn eligible_accepts_png_and_jpeg_case_insensitively() {
        for path in [
            "icon.png",
            "ICON.PNG",
            "photo.jpg",
            "photo.JpEg",
            "res/drawable/real.jpeg",
        ] {
            assert!(eligible(path, 1), "{path}");
        }
    }

    #[test]
    fn eligible_rejects_other_extensions_and_empty_files() {
        for path in [
            "anim.gif",
            "icon.webp",
            "notes.txt",
            "no_extension",
            "v1.2/icon",
        ] {
            assert!(!eligible(path, 10), "{path}");
        }
        assert!(!eligible("icon.png", 0));
    }

    #[test]
    fn estimate_uses_lossy_and_lossless_ratios() {
        assert_eq!(estimate(1000, false), 600);
        assert_eq!(estimate(1000, true), 850);
        assert_eq!(estimate(200, false), 120);
        assert_eq!(estimate(200, true), 170);
        // Round half up to the nearest byte.
        assert_eq!(estimate(3, false), 2);
        assert_eq!(estimate(3, true), 3);
        // Tiny inputs keep the one-byte floor.
        assert_eq!(estimate(1, false), 1);
        assert_eq!(estimate(1, true), 1);
    }

    #[test]
    fn plan_keeps_eligible_files_sorted_by_path() {
        let paths = vec![
            ("res/b.png".to_string(), 1000),
            ("res/skip.gif".to_string(), 500),
            ("res/a.jpg".to_string(), 2000),
            ("res/empty.png".to_string(), 0),
            ("res/c.jpeg".to_string(), 1000),
        ];
        assert_eq!(
            plan(&paths, false),
            vec![
                conversion("res/a.jpg", 2000, 1200),
                conversion("res/b.png", 1000, 600),
                conversion("res/c.jpeg", 1000, 600),
            ]
        );
    }

    #[test]
    fn plan_honours_the_lossless_estimate() {
        let planned = plan(&[("icon.png".to_string(), 1000)], true);
        assert_eq!(planned, vec![conversion("icon.png", 1000, 850)]);
    }

    #[test]
    fn compare_sums_both_sides() {
        let conversions = vec![
            conversion("a.png", 1000, 600),
            conversion("b.jpg", 2000, 1200),
        ];
        assert_eq!(compare(&conversions), (3000, 1800));
    }

    #[test]
    fn savings_ratio_rounds_to_two_decimals() {
        assert_eq!(savings_ratio(1000, 600), 0.4);
        assert_eq!(savings_ratio(1000, 333), 0.67);
        assert_eq!(savings_ratio(1000, 1000), 0.0);
        // A conversion that grew the file has no savings.
        assert_eq!(savings_ratio(100, 200), 0.0);
    }

    #[test]
    fn savings_ratio_of_empty_original_is_zero() {
        assert_eq!(savings_ratio(0, 100), 0.0);
    }

    #[test]
    fn summary_reports_count_sizes_and_saved_percent() {
        let conversions = vec![
            conversion("a.png", 409_600, 245_760),
            conversion("b.jpg", 409_600, 245_760),
            conversion("c.jpeg", 409_600, 245_760),
        ];
        assert_eq!(
            summary(&conversions),
            "3 file(s): 1.2 MB -> 720 KB (40% saved)"
        );
    }

    #[test]
    fn format_size_uses_binary_units_and_one_decimal() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(KB), "1.0 KB");
        assert_eq!(format_size(KB + KB / 2), "1.5 KB");
        assert_eq!(format_size(10 * KB), "10.0 KB");
        assert_eq!(format_size(MB), "1.0 MB");
        assert_eq!(format_size(MB + MB / 2), "1.5 MB");
        assert_eq!(format_size(13_000_000), "12.4 MB");
    }

    #[test]
    fn preview_lines_show_path_sizes_and_ratio() {
        let planned = conversion("res/drawable/icon.png", 1000, 600);
        assert_eq!(
            preview_lines(&planned),
            vec![
                "res/drawable/icon.png",
                "original: 1000 B",
                "estimated: 600 B",
                "ratio: 0.40",
            ]
        );
    }

    #[test]
    fn empty_input_has_an_empty_plan_and_zero_totals() {
        assert!(plan(&[], false).is_empty());
        assert_eq!(compare(&[]), (0, 0));
        assert_eq!(summary(&[]), "0 file(s): 0 B -> 0 B (0% saved)");
        assert_eq!(savings_ratio(0, 0), 0.0);
    }
}
