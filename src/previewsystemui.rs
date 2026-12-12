//! Preview system UI: system bar insets for the layout preview.
//!
//! Catalog item RS-159. `@Preview(showSystemUi = true)` asks the preview to
//! draw the status and navigation bars around the composable instead of
//! rendering it edge to edge. This module turns preview parameters into the
//! inset sizes a renderer subtracts from the device screen, so preview
//! content lands exactly where the running app would put it. Nothing is
//! drawn here: an [`Insets`] value only describes reserved space.

/// Height of the status bar in dp, matching the Android preview panel.
const STATUS_BAR_DP: f32 = 24.0;

/// Navigation bar height in portrait, where it spans the bottom edge.
const NAV_BAR_PORTRAIT_DP: f32 = 48.0;

/// Gesture navigation bar in landscape is shorter because it sits on the side.
const NAV_BAR_LANDSCAPE_DP: f32 = 42.0;

/// Space reserved by the system UI around preview content, in dp.
///
/// Defaults to all zeros (edge to edge), which is what a preview without
/// `showSystemUi` renders.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Insets {
    pub status_bar: f32,
    pub navigation_bar: f32,
    pub display_cutout: f32,
}

/// Whether the preview asked for system bars (`showSystemUi = true`).
///
/// Absent or any other value means no, because edge-to-edge is the preview
/// default and only the literal boolean enables the bars.
pub fn requested(params: &[(String, String)]) -> bool {
    param(params, "showSystemUi")
        .map(|value| value.trim().eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// The insets the preview must reserve for the system UI.
///
/// Without `showSystemUi` everything is zero. When requested, the status bar
/// is always present, the navigation bar depends on orientation, and a
/// display cutout comes from the optional `cutout` parameter in dp.
pub fn insets(params: &[(String, String)], orientation: &str) -> Insets {
    if !requested(params) {
        return Insets::default();
    }

    Insets {
        status_bar: STATUS_BAR_DP,
        navigation_bar: if is_landscape(orientation) {
            NAV_BAR_LANDSCAPE_DP
        } else {
            NAV_BAR_PORTRAIT_DP
        },
        display_cutout: param(params, "cutout")
            .and_then(parse_dp)
            .unwrap_or(0.0),
    }
}

/// The drawable size left for preview content after the bars are removed.
///
/// Insets only describe vertical thickness, so width is untouched and height
/// is reduced by the total, saturating at zero for screens smaller than the
/// bars. The total is rounded to whole pixels because bounds are in pixels.
pub fn content_bounds(bounds: (u32, u32), insets: &Insets) -> (u32, u32) {
    let reserved = total_height(insets).round() as u32;
    (bounds.0, bounds.1.saturating_sub(reserved))
}

/// Combined vertical space reserved by all insets, in dp.
pub fn total_height(insets: &Insets) -> f32 {
    insets.status_bar + insets.navigation_bar + insets.display_cutout
}

/// One-line summary for the preview header or an inspector.
pub fn describe(insets: &Insets) -> String {
    if total_height(insets) == 0.0 {
        return "system bars: hidden".to_string();
    }
    format!(
        "system bars: {} status, {} navigation, {} cutout",
        insets.status_bar, insets.navigation_bar, insets.display_cutout
    )
}

/// Value of the first parameter named `name`.
///
/// Names are matched exactly: preview parameters are camelCase annotation
/// keys, and a loose match could pick up an unrelated parameter.
fn param<'a>(params: &'a [(String, String)], name: &str) -> Option<&'a str> {
    params
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// Whether an orientation string describes a landscape surface.
///
/// `reverseLandscape` counts too, since both variants put the navigation bar
/// on the side and use the shorter gesture bar.
fn is_landscape(orientation: &str) -> bool {
    orientation
        .trim()
        .to_ascii_lowercase()
        .contains("landscape")
}

/// Parse a dp parameter such as `16`, `16dp` or `12.5`.
///
/// Negative, zero, non-finite and unparsable values are treated as absent: a
/// bad cutout parameter must never shift content off screen.
fn parse_dp(value: &str) -> Option<f32> {
    let trimmed = value.trim();
    let number = match trimmed.strip_suffix("dp").or_else(|| trimmed.strip_suffix("DP")) {
        Some(number) => number.trim(),
        None => trimmed,
    };
    let parsed = number.parse::<f32>().ok()?;
    if parsed.is_finite() && parsed > 0.0 {
        Some(parsed)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build parameters the way the preview parser hands them over.
    fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    fn shown() -> Vec<(String, String)> {
        params(&[("showSystemUi", "true")])
    }

    #[test]
    fn requested_when_show_system_ui_is_true() {
        assert!(requested(&shown()));
        assert!(requested(&params(&[("showSystemUi", " TRUE ")])));
    }

    #[test]
    fn not_requested_by_default_or_when_false() {
        assert!(!requested(&[]));
        assert!(!requested(&params(&[("showSystemUi", "false")])));
        assert!(!requested(&params(&[("showBackground", "true")])));
    }

    #[test]
    fn insets_are_zero_when_not_requested() {
        assert_eq!(insets(&[], "portrait"), Insets::default());
        assert_eq!(
            insets(&params(&[("showSystemUi", "false")]), "landscape"),
            Insets::default()
        );
    }

    #[test]
    fn portrait_reserves_status_and_navigation_bars() {
        let value = insets(&shown(), "portrait");
        assert_eq!(value.status_bar, 24.0);
        assert_eq!(value.navigation_bar, 48.0);
        assert_eq!(value.display_cutout, 0.0);
    }

    #[test]
    fn landscape_uses_the_shorter_navigation_bar() {
        let value = insets(&shown(), "landscape");
        assert_eq!(value.status_bar, 24.0);
        assert_eq!(value.navigation_bar, 42.0);
        assert_eq!(insets(&shown(), "reverseLandscape").navigation_bar, 42.0);
    }

    #[test]
    fn cutout_parameter_is_read_in_dp() {
        let with_cutout = params(&[("showSystemUi", "true"), ("cutout", "32")]);
        assert_eq!(insets(&with_cutout, "portrait").display_cutout, 32.0);
        assert_eq!(
            insets(&params(&[("showSystemUi", "true"), ("cutout", "12.5dp")]), "portrait")
                .display_cutout,
            12.5
        );
        // Bad values fall back to no cutout instead of a negative inset.
        for bad in ["wide", "-8", "0", "NaN"] {
            let list = params(&[("showSystemUi", "true"), ("cutout", bad)]);
            assert_eq!(insets(&list, "portrait").display_cutout, 0.0, "cutout {bad}");
        }
    }

    #[test]
    fn content_bounds_subtract_the_bars_from_the_height() {
        let value = insets(&shown(), "portrait");
        assert_eq!(content_bounds((1080, 2400), &value), (1080, 2328));
    }

    #[test]
    fn content_bounds_saturate_on_tiny_screens() {
        let value = insets(&shown(), "portrait");
        assert_eq!(content_bounds((320, 50), &value), (320, 0));
        assert_eq!(content_bounds((320, 72), &value), (320, 0));
        assert_eq!(content_bounds((320, 73), &value), (320, 1));
    }

    #[test]
    fn total_height_sums_every_inset() {
        let value = Insets {
            status_bar: 24.0,
            navigation_bar: 48.0,
            display_cutout: 16.0,
        };
        assert_eq!(total_height(&value), 88.0);
        assert_eq!(total_height(&Insets::default()), 0.0);
    }

    #[test]
    fn describe_hidden_when_everything_is_zero() {
        assert_eq!(describe(&Insets::default()), "system bars: hidden");
    }

    #[test]
    fn describe_lists_each_bar() {
        let value = Insets {
            status_bar: 24.0,
            navigation_bar: 48.0,
            display_cutout: 0.0,
        };
        assert_eq!(
            describe(&value),
            "system bars: 24 status, 48 navigation, 0 cutout"
        );
    }
}
