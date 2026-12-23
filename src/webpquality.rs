//! WebP quality comparison for image assets (parity item RS-378).
//!
//! This models the Android Studio preview that lets a developer pick a WebP
//! quality level and compare the compressed size and SSIM against the source
//! image. There is no WebP encoder in this environment, so nothing here
//! encodes pixels: [`options`] returns heuristic rows and [`parse`] only reads
//! rows another tool produced. Callers may show the comparison, but must not
//! claim a file was actually compressed.
//!
//! Everything is std only and free of crate references, so the file compiles
//! and tests on its own as a crate root.

/// Binary unit step, matching how Android tooling labels file sizes.
const KB: u64 = 1024;
/// One megabyte in binary units.
const MB: u64 = KB * 1024;

/// SSIM floor used by [`summary`] when it picks the best option.
///
/// 0.95 is the usual point where a lossy preview still looks close to the
/// source; below it the size win stops being a free trade.
const SUMMARY_MIN_SSIM: f32 = 0.95;

/// Heuristic quality rows: quality, percent of the original size, and SSIM.
///
/// These approximate lossy WebP: lower quality spends more SSIM to save more
/// bytes. They are planning numbers, not encoder output.
const QUALITY_STEPS: [(u32, u64, f32); 3] = [(90, 75, 0.98), (75, 60, 0.96), (50, 40, 0.90)];

/// One quality level with its estimated size and similarity score.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QualityOption {
    pub quality: u32,
    pub size: u64,
    pub ssim: f32,
}

/// Parse quality rows such as `75 720KB 0.96`, sorted by quality descending.
///
/// Each line is `quality size ssim`. Malformed lines are skipped rather than
/// reported, because the caller only wants rows it can compare. Sizes are
/// binary units (`B`, `KB`, `MB`) and SSIM must lie in `0.0..=1.0`.
pub fn parse(text: &str) -> Vec<QualityOption> {
    let mut parsed: Vec<QualityOption> = text.lines().filter_map(parse_line).collect();
    // Highest quality first: the preview list starts at the best setting.
    parsed.sort_by_key(|a| std::cmp::Reverse(a.quality));
    parsed
}

/// One line of [`parse`] input, or `None` when it is malformed.
fn parse_line(line: &str) -> Option<QualityOption> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    if fields.len() != 3 {
        return None;
    }
    let quality = fields[0].parse::<u32>().ok()?;
    let size = parse_size(fields[1])?;
    let ssim = fields[2].parse::<f32>().ok()?;
    // SSIM is a similarity ratio; anything outside the range is a bad row.
    if !(0.0..=1.0).contains(&ssim) {
        return None;
    }
    Some(QualityOption {
        quality,
        size,
        ssim,
    })
}

/// Parse a size token like `512B`, `720KB` or `1.2MB` into bytes.
fn parse_size(token: &str) -> Option<u64> {
    let unit_start = token
        .find(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(token.len());
    let (number, unit) = token.split_at(unit_start);
    if number.is_empty() {
        return None;
    }
    // At most one decimal point; `f64` rejects any other bad digit sequence.
    if number.matches('.').count() > 1 {
        return None;
    }
    let multiplier: f64 = match unit.to_ascii_uppercase().as_str() {
        "" | "B" => 1.0,
        "KB" => KB as f64,
        "MB" => MB as f64,
        _ => return None,
    };
    let value = number.parse::<f64>().ok()? * multiplier;
    if !value.is_finite() || value < 0.0 || value > u64::MAX as f64 {
        return None;
    }
    Some(value.round() as u64)
}

/// Estimated size for `original` bytes at `percent` of the source.
fn scaled_size(original: u64, percent: u64) -> u64 {
    // u128 keeps the multiplication exact for every u64 input; round half up.
    let scaled = (original as u128 * percent as u128 + 50) / 100;
    scaled.min(u64::MAX as u128) as u64
}

/// Heuristic quality rows for an `original`-byte image.
///
/// Returns qualities 90, 75 and 50: size shrinks as quality drops while SSIM
/// follows. No encoder runs, so these are estimates for the comparison view.
pub fn options(original: u64) -> Vec<QualityOption> {
    QUALITY_STEPS
        .iter()
        .map(|&(quality, percent, ssim)| QualityOption {
            quality,
            size: scaled_size(original, percent),
            ssim,
        })
        .collect()
}

/// Smallest option whose SSIM is at least `min_ssim`.
///
/// Ties on size prefer the higher SSIM, so equal bytes never buy less quality.
pub fn best(options: &[QualityOption], min_ssim: f32) -> Option<&QualityOption> {
    options
        .iter()
        .filter(|option| option.ssim >= min_ssim)
        .min_by(|a, b| a.size.cmp(&b.size).then(b.ssim.total_cmp(&a.ssim)))
}

/// One-line comparison of a `source` and a `compressed` option.
///
/// The ratio is the share of the source bytes saved; a compressed file that
/// grew reports 0% rather than a negative saving.
pub fn compare(source: &QualityOption, compressed: &QualityOption) -> String {
    format!(
        "q{}: {} vs {} ({}% smaller, ssim {:.2})",
        compressed.quality,
        compact_size(compressed.size),
        compact_size(source.size),
        percent_smaller(source.size, compressed.size),
        compressed.ssim
    )
}

/// Whole percentage of `source` bytes saved by `compressed`, capped at 100.
fn percent_smaller(source: u64, compressed: u64) -> u64 {
    if source == 0 {
        return 0;
    }
    // u128 keeps the multiplication exact for huge byte counts.
    let saved = source.saturating_sub(compressed) as u128;
    let percent = (saved * 100 + source as u128 / 2) / source as u128;
    percent.min(100) as u64
}

/// Render a byte count as `B`, `KB` or `MB`, one decimal for scaled units.
///
/// Bytes stay whole. Units are binary (1024) and sizes at or above a megabyte
/// stay in MB, matching the rest of the IDE's labels.
pub fn format_size(bytes: u64) -> String {
    if bytes < KB {
        return format!("{bytes} B");
    }
    let (unit_size, unit) = if bytes < MB { (KB, "KB") } else { (MB, "MB") };
    // Integer tenths, rounded half up, so huge counts cannot lose precision.
    let tenths = (bytes as u128 * 10 + unit_size as u128 / 2) / unit_size as u128;
    format!("{}.{} {unit}", tenths / 10, tenths % 10)
}

/// [`format_size`] without a trailing `.0`, for one-line labels.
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

/// One-line overview, e.g. `3 option(s), best q75 (720 KB)`.
///
/// "Best" is the smallest option that still meets [`SUMMARY_MIN_SSIM`]; when
/// nothing meets it the line says so instead of naming a lossy row.
pub fn summary(options: &[QualityOption]) -> String {
    match best(options, SUMMARY_MIN_SSIM) {
        Some(option) => format!(
            "{} option(s), best q{} ({})",
            options.len(),
            option.quality,
            compact_size(option.size)
        ),
        None => format!(
            "{} option(s), no option meets ssim {SUMMARY_MIN_SSIM:.2}",
            options.len()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(quality: u32, size: u64, ssim: f32) -> QualityOption {
        QualityOption {
            quality,
            size,
            ssim,
        }
    }

    #[test]
    fn parse_sorts_two_rows_by_quality_descending() {
        let text = "50 1.2MB 0.90\n90 900KB 0.98";
        assert_eq!(
            parse(text),
            vec![option(90, 921_600, 0.98), option(50, 1_258_291, 0.90)]
        );
    }

    #[test]
    fn parse_skips_malformed_lines() {
        let text =
            "75 720KB\nabc 1MB 0.9\n75 720XB 0.96\n75 720KB 1.5\n75 720KB nope\n80 1MB 0.95\n";
        assert_eq!(parse(text), vec![option(80, 1_048_576, 0.95)]);
    }

    #[test]
    fn options_shrink_size_as_quality_drops() {
        let rows = options(1_228_800);
        assert_eq!(
            rows.iter().map(|row| row.quality).collect::<Vec<_>>(),
            vec![90, 75, 50]
        );
        assert_eq!(
            rows.iter().map(|row| row.size).collect::<Vec<_>>(),
            vec![921_600, 737_280, 491_520]
        );
        // Both size and SSIM fall monotonically with quality.
        for pair in rows.windows(2) {
            assert!(pair[0].size > pair[1].size);
            assert!(pair[0].ssim > pair[1].ssim);
        }
    }

    #[test]
    fn best_picks_smallest_size_meeting_the_floor() {
        let rows = options(1_228_800);
        let chosen = best(&rows, 0.95).expect("q75 meets 0.95");
        assert_eq!(chosen.quality, 75);
        assert_eq!(chosen.size, 737_280);
    }

    #[test]
    fn best_is_none_when_no_option_meets_the_floor() {
        let rows = options(1_228_800);
        assert_eq!(best(&rows, 0.99), None);
    }

    #[test]
    fn compare_reports_sizes_and_saved_ratio() {
        let source = option(90, 1_228_800, 0.98);
        let compressed = option(75, 737_280, 0.96);
        assert_eq!(
            compare(&source, &compressed),
            "q75: 720 KB vs 1.2 MB (40% smaller, ssim 0.96)"
        );
    }

    #[test]
    fn format_size_uses_binary_units_and_one_decimal() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(KB), "1.0 KB");
        assert_eq!(format_size(KB + KB / 2), "1.5 KB");
        assert_eq!(format_size(MB), "1.0 MB");
        assert_eq!(format_size(MB + MB / 2), "1.5 MB");
    }

    #[test]
    fn summary_names_the_best_option() {
        assert_eq!(
            summary(&options(1_228_800)),
            "3 option(s), best q75 (720 KB)"
        );
    }

    #[test]
    fn empty_input_yields_empty_results() {
        assert!(parse("").is_empty());
        assert!(options(0).iter().all(|row| row.size == 0));
        assert_eq!(best(&[], 0.0), None);
        assert_eq!(summary(&[]), "0 option(s), no option meets ssim 0.95");
    }
}
