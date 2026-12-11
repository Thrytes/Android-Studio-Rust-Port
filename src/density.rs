//! dp/px conversion for the layout editor and preview.
//!
//! Layout properties are authored in density-independent pixels, while the
//! preview canvas and hit testing work in physical pixels. These helpers keep
//! that conversion in one place. Densities are dots per inch; 160 dpi is
//! Android's baseline, where one dp equals one px.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Android's baseline density: one dp is one physical pixel here.
const BASELINE_DPI: f32 = 160.0;

/// Convert density-independent pixels to physical pixels at `density_dpi`.
pub fn dp_to_px(dp: f32, density_dpi: u32) -> f32 {
    dp * density_dpi as f32 / BASELINE_DPI
}

/// Convert physical pixels to density-independent pixels at `density_dpi`.
pub fn px_to_dp(px: f32, density_dpi: u32) -> f32 {
    px * BASELINE_DPI / density_dpi as f32
}

/// Android density bucket name for `density_dpi`.
///
/// Buckets are inclusive at their upper bound: 160 dpi is still mdpi, 240 is
/// still hdpi, and so on. Anything above 480 is xxxhdpi.
pub fn bucket(density_dpi: u32) -> &'static str {
    if density_dpi <= 120 {
        "ldpi"
    } else if density_dpi <= 160 {
        "mdpi"
    } else if density_dpi <= 240 {
        "hdpi"
    } else if density_dpi <= 320 {
        "xhdpi"
    } else if density_dpi <= 480 {
        "xxhdpi"
    } else {
        "xxxhdpi"
    }
}

/// Density scale factor: physical pixels per dp.
pub fn scale(density_dpi: u32) -> f32 {
    density_dpi as f32 / BASELINE_DPI
}

/// Parse an Android dimension into physical pixels.
///
/// `dp` and `sp` are converted with the screen density; `sp` uses the same
/// density because this editor has no separate font-scale setting. `px` and a
/// bare number are already physical pixels. Negative values are allowed.
/// Unknown suffixes and malformed numbers return `None`.
pub fn parse_dimension(text: &str, density_dpi: u32) -> Option<f32> {
    let text = text.trim();
    if let Some(number) = text.strip_suffix("dp") {
        return parse_number(number).map(|value| dp_to_px(value, density_dpi));
    }
    if let Some(number) = text.strip_suffix("px") {
        return parse_number(number);
    }
    if let Some(number) = text.strip_suffix("sp") {
        return parse_number(number).map(|value| dp_to_px(value, density_dpi));
    }
    parse_number(text)
}

/// Parse a finite `f32`, rejecting empty strings and non-finite values.
fn parse_number(text: &str) -> Option<f32> {
    let value: f32 = text.parse().ok()?;
    if value.is_finite() {
        Some(value)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 0.0001,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn converts_at_common_densities() {
        assert_close(dp_to_px(16.0, 160), 16.0);
        assert_close(dp_to_px(16.0, 320), 32.0);
        assert_close(dp_to_px(16.0, 420), 42.0);

        assert_close(px_to_dp(16.0, 160), 16.0);
        assert_close(px_to_dp(32.0, 320), 16.0);
        assert_close(px_to_dp(42.0, 420), 16.0);

        assert_close(scale(160), 1.0);
        assert_close(scale(320), 2.0);
        assert_close(scale(420), 2.625);
    }

    #[test]
    fn round_trips_both_directions() {
        for density in [160, 320, 420] {
            for value in [0.0, 1.0, 16.0, -8.5, 123.25] {
                assert_close(px_to_dp(dp_to_px(value, density), density), value);
                assert_close(dp_to_px(px_to_dp(value, density), density), value);
            }
        }
    }

    #[test]
    fn names_buckets_including_boundaries() {
        assert_eq!(bucket(0), "ldpi");
        assert_eq!(bucket(120), "ldpi");
        assert_eq!(bucket(121), "mdpi");
        assert_eq!(bucket(160), "mdpi");
        assert_eq!(bucket(161), "hdpi");
        assert_eq!(bucket(240), "hdpi");
        assert_eq!(bucket(241), "xhdpi");
        assert_eq!(bucket(320), "xhdpi");
        assert_eq!(bucket(321), "xxhdpi");
        assert_eq!(bucket(480), "xxhdpi");
        assert_eq!(bucket(481), "xxxhdpi");
    }

    #[test]
    fn parses_each_suffix_and_bare_numbers() {
        assert_close(parse_dimension("16dp", 320).unwrap(), 32.0);
        assert_close(parse_dimension("16px", 320).unwrap(), 16.0);
        assert_close(parse_dimension("16sp", 320).unwrap(), 32.0);
        assert_close(parse_dimension("16", 320).unwrap(), 16.0);

        assert_close(parse_dimension("-8dp", 320).unwrap(), -16.0);
        assert_close(parse_dimension("2.5px", 320).unwrap(), 2.5);
        assert_close(parse_dimension(" 12dp ", 160).unwrap(), 12.0);
        assert_close(parse_dimension("-4", 320).unwrap(), -4.0);
    }

    #[test]
    fn rejects_invalid_dimensions() {
        assert_eq!(parse_dimension("", 320), None);
        assert_eq!(parse_dimension("dp", 320), None);
        assert_eq!(parse_dimension("abc", 320), None);
        assert_eq!(parse_dimension("16dip", 320), None);
        assert_eq!(parse_dimension("16pt", 320), None);
        assert_eq!(parse_dimension("16dpfoo", 320), None);
        assert_eq!(parse_dimension("NaN", 320), None);
        assert_eq!(parse_dimension("inf", 320), None);
    }
}
