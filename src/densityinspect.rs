//! Density-specific bitmap inspection (parity item RS-531).
//!
//! A bitmap that ships once per density bucket should describe the same dp
//! size everywhere: a 48x48 icon in `drawable-hdpi` and a 96x96 icon in
//! `drawable-xxhdpi` are both 32 dp. This module converts each variant's pixel
//! size to its intended dp size and flags variants that drift more than one dp
//! from the first one.
//!
//! Everything is std only and free of crate references, so the file compiles
//! and tests on its own as a crate root.

/// Largest dp gap between variants that still counts as the intended size.
///
/// One dp absorbs rounding in the source bitmaps; anything larger is a real
/// mismatch worth showing to the developer.
const TOLERANCE_DP: f32 = 1.0;

/// Density scale for a resource folder such as `drawable-hdpi` or `mipmap-xxhdpi-v4`.
///
/// Every dash-separated segment is checked because the density qualifier is not
/// always first or last. `nodpi` and `anydpi` bitmaps are density-independent,
/// so they have no scale; unknown folders return `None` as well.
pub fn parse_density(folder: &str) -> Option<f32> {
    for segment in folder.split('-') {
        match segment.trim().to_ascii_lowercase().as_str() {
            "ldpi" => return Some(0.75),
            "mdpi" => return Some(1.0),
            "tvdpi" => return Some(1.33),
            "hdpi" => return Some(1.5),
            "xhdpi" => return Some(2.0),
            "xxhdpi" => return Some(3.0),
            "xxxhdpi" => return Some(4.0),
            // No density means no intended dp size to compare.
            "nodpi" | "anydpi" => return None,
            _ => {}
        }
    }
    None
}

/// Intended dp size of a pixel size at `scale`, rounded to one decimal.
///
/// A missing or non-positive scale cannot describe a size, so both axes report
/// `0.0` instead of dividing by zero.
pub fn dp_size(px: (u32, u32), scale: f32) -> (f32, f32) {
    if !scale.is_finite() || scale <= 0.0 {
        return (0.0, 0.0);
    }
    (round1(px.0 as f32 / scale), round1(px.1 as f32 / scale))
}

/// Intended dp size for every `(folder, pixel size)` variant.
///
/// Rows keep their folder name and order. A folder without a density keeps a
/// `0.0` size so the caller still sees the variant and a mixed set reports a
/// mismatch instead of silently passing.
pub fn intended_dp(variants: &[(String, (u32, u32))]) -> Vec<(String, (f32, f32))> {
    variants
        .iter()
        .map(|(folder, px)| {
            let scale = parse_density(folder).unwrap_or(0.0);
            (folder.clone(), dp_size(*px, scale))
        })
        .collect()
}

/// Whether every variant's dp size is within one dp of the first variant.
///
/// An empty set (or a single variant) has nothing to disagree with, so it is
/// consistent by definition.
pub fn consistent(variants: &[(String, (u32, u32))]) -> bool {
    let sizes = intended_dp(variants);
    let Some((_, first)) = sizes.first() else {
        return true;
    };
    sizes
        .iter()
        .all(|(_, size)| within_tolerance(*size, *first))
}

/// Side-by-side lines for two variants, plus a mismatch note when they differ.
///
/// Each line reads `hdpi: 48x48 px = 32.0x32.0 dp`. The note reports the larger
/// axis gap so one number covers both dimensions, and only appears when that
/// gap is more than one dp.
pub fn compare(a: (&str, (u32, u32)), b: (&str, (u32, u32))) -> Vec<String> {
    let size_a = dp_size(a.1, parse_density(a.0).unwrap_or(0.0));
    let size_b = dp_size(b.1, parse_density(b.0).unwrap_or(0.0));

    let mut lines = vec![
        line(a.0, a.1, size_a),
        line(b.0, b.1, size_b),
    ];

    let gap = round1(
        (size_a.0 - size_b.0)
            .abs()
            .max((size_a.1 - size_b.1).abs()),
    );
    if gap > TOLERANCE_DP {
        lines.push(format!("mismatch: {gap:.1} dp"));
    }
    lines
}

/// One-line overview, e.g. `2 variant(s), 1 mismatch`.
///
/// A mismatch is a variant whose dp size drifts more than one dp from the
/// first variant, so the count matches what [`consistent`] rejects.
pub fn summary(variants: &[(String, (u32, u32))]) -> String {
    let sizes = intended_dp(variants);
    let mismatches = match sizes.first() {
        Some((_, first)) => sizes
            .iter()
            .skip(1)
            .filter(|(_, size)| !within_tolerance(*size, *first))
            .count(),
        None => 0,
    };
    format!("{} variant(s), {} mismatch", variants.len(), mismatches)
}

/// One comparison line: `hdpi: 48x48 px = 32.0x32.0 dp`.
fn line(folder: &str, px: (u32, u32), dp: (f32, f32)) -> String {
    format!("{folder}: {}x{} px = {:.1}x{:.1} dp", px.0, px.1, dp.0, dp.1)
}

/// Whether two dp sizes agree on both axes within [`TOLERANCE_DP`].
///
/// Sizes are already one-decimal, so rounding the gap first only removes float
/// noise and keeps a displayed `1.0` from counting as "more than 1".
fn within_tolerance(a: (f32, f32), b: (f32, f32)) -> bool {
    round1((a.0 - b.0).abs()) <= TOLERANCE_DP && round1((a.1 - b.1).abs()) <= TOLERANCE_DP
}

/// Round to one decimal, the precision the inspector displays.
fn round1(value: f32) -> f32 {
    (value * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variant(folder: &str, width: u32, height: u32) -> (String, (u32, u32)) {
        (folder.to_string(), (width, height))
    }

    #[test]
    fn parses_known_densities_and_rejects_density_independent_ones() {
        assert_eq!(parse_density("ldpi"), Some(0.75));
        assert_eq!(parse_density("mdpi"), Some(1.0));
        assert_eq!(parse_density("tvdpi"), Some(1.33));
        assert_eq!(parse_density("hdpi"), Some(1.5));
        assert_eq!(parse_density("xhdpi"), Some(2.0));
        assert_eq!(parse_density("xxhdpi"), Some(3.0));
        assert_eq!(parse_density("xxxhdpi"), Some(4.0));
        assert_eq!(parse_density("drawable-hdpi"), Some(1.5));
        assert_eq!(parse_density("mipmap-xxhdpi-v4"), Some(3.0));
        assert_eq!(parse_density("HDPI"), Some(1.5));
        assert_eq!(parse_density("drawable-nodpi"), None);
        assert_eq!(parse_density("drawable-anydpi-v26"), None);
        assert_eq!(parse_density("drawable"), None);
    }

    #[test]
    fn dp_size_divides_pixels_by_scale() {
        assert_eq!(dp_size((48, 48), 1.5), (32.0, 32.0));
        assert_eq!(dp_size((96, 72), 3.0), (32.0, 24.0));
        // Non-round results are kept at one decimal.
        assert_eq!(dp_size((45, 1), 2.0), (22.5, 0.5));
    }

    #[test]
    fn dp_size_is_zero_without_a_positive_scale() {
        assert_eq!(dp_size((48, 48), 0.0), (0.0, 0.0));
        assert_eq!(dp_size((48, 48), -2.0), (0.0, 0.0));
        assert_eq!(dp_size((48, 48), f32::NAN), (0.0, 0.0));
    }

    #[test]
    fn intended_dp_maps_two_variants() {
        let variants = vec![
            variant("drawable-hdpi", 48, 48),
            variant("drawable-xhdpi", 64, 64),
        ];
        assert_eq!(
            intended_dp(&variants),
            vec![
                ("drawable-hdpi".to_string(), (32.0, 32.0)),
                ("drawable-xhdpi".to_string(), (32.0, 32.0)),
            ]
        );
    }

    #[test]
    fn consistent_compares_every_variant_with_the_first() {
        assert!(consistent(&[]));
        assert!(consistent(&[variant("hdpi", 48, 48)]));
        assert!(consistent(&[
            variant("hdpi", 48, 48),
            variant("xhdpi", 64, 64),
            variant("xxhdpi", 96, 96),
        ]));
        // A 48 px mdpi bitmap is 48 dp against the 32 dp hdpi baseline.
        assert!(!consistent(&[
            variant("hdpi", 48, 48),
            variant("mdpi", 48, 48),
        ]));
    }

    #[test]
    fn compare_prints_both_variants_and_a_mismatch_note() {
        assert_eq!(
            compare(("hdpi", (48, 48)), ("xhdpi", (64, 64))),
            vec![
                "hdpi: 48x48 px = 32.0x32.0 dp".to_string(),
                "xhdpi: 64x64 px = 32.0x32.0 dp".to_string(),
            ]
        );
        assert_eq!(
            compare(("hdpi", (48, 48)), ("xhdpi", (48, 48))),
            vec![
                "hdpi: 48x48 px = 32.0x32.0 dp".to_string(),
                "xhdpi: 48x48 px = 24.0x24.0 dp".to_string(),
                "mismatch: 8.0 dp".to_string(),
            ]
        );
        // Exactly one dp apart is still within tolerance: no note.
        assert_eq!(
            compare(("hdpi", (48, 48)), ("xhdpi", (66, 66))),
            vec![
                "hdpi: 48x48 px = 32.0x32.0 dp".to_string(),
                "xhdpi: 66x66 px = 33.0x33.0 dp".to_string(),
            ]
        );
    }

    #[test]
    fn summary_counts_variants_and_mismatches() {
        assert_eq!(
            summary(&[
                variant("hdpi", 48, 48),
                variant("xhdpi", 64, 64),
            ]),
            "2 variant(s), 0 mismatch"
        );
        assert_eq!(
            summary(&[
                variant("hdpi", 48, 48),
                variant("xhdpi", 48, 48),
            ]),
            "2 variant(s), 1 mismatch"
        );
    }

    #[test]
    fn empty_input_has_nothing_to_inspect() {
        assert!(intended_dp(&[]).is_empty());
        assert!(consistent(&[]));
        assert_eq!(summary(&[]), "0 variant(s), 0 mismatch");
    }
}
