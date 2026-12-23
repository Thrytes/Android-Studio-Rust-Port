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
        display_cutout: param(params, "cutout").and_then(parse_dp).unwrap_or(0.0),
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

/// Which system surface a [`Bar`] describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarKind {
    Status,
    Navigation,
    Cutout,
}

impl BarKind {
    /// Stable lowercase name for the inspector.
    pub fn label(self) -> &'static str {
        match self {
            BarKind::Status => "status",
            BarKind::Navigation => "navigation",
            BarKind::Cutout => "cutout",
        }
    }
}

/// One system-UI rectangle in dp, relative to the device screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    pub kind: BarKind,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Bar {
    /// Whether the rectangle lies inside a screen of `bounds` px.
    pub fn fits(self, bounds: (u32, u32)) -> bool {
        let (width, height) = (bounds.0 as f32, bounds.1 as f32);
        self.x >= 0.0
            && self.y >= 0.0
            && self.x + self.width <= width
            && self.y + self.height <= height
    }
}

/// The system bars a renderer must draw for this preview, in dp.
///
/// Empty when `showSystemUi` is not requested. The status bar spans the top;
/// the navigation bar is at the bottom in portrait and on the right in
/// landscape; a positive `cutout` parameter adds a top-center notch.
/// Rectangles are clamped to the screen so they never leave it.
pub fn bars(bounds: (u32, u32), params: &[(String, String)], orientation: &str) -> Vec<Bar> {
    if !requested(params) {
        return Vec::new();
    }
    let (screen_width, screen_height) = (bounds.0 as f32, bounds.1 as f32);
    let insets = insets(params, orientation);
    let mut out = vec![Bar {
        kind: BarKind::Status,
        x: 0.0,
        y: 0.0,
        width: screen_width,
        height: insets.status_bar.min(screen_height),
    }];
    if is_landscape(orientation) {
        out.push(Bar {
            kind: BarKind::Navigation,
            x: (screen_width - insets.navigation_bar).max(0.0),
            y: 0.0,
            width: insets.navigation_bar.min(screen_width),
            height: screen_height,
        });
    } else {
        out.push(Bar {
            kind: BarKind::Navigation,
            x: 0.0,
            y: (screen_height - insets.navigation_bar).max(0.0),
            width: screen_width,
            height: insets.navigation_bar.min(screen_height),
        });
    }
    if insets.display_cutout > 0.0 {
        let size = insets.display_cutout.min(screen_width).min(screen_height);
        out.push(Bar {
            kind: BarKind::Cutout,
            x: (screen_width - size) / 2.0,
            y: 0.0,
            width: size,
            height: size,
        });
    }
    out
}

/// Usable preview rectangle `(x, y, width, height)` in px after the bars.
///
/// Unlike [`content_bounds`], which only knows vertical thickness, this keeps
/// the landscape navigation bar on the side: it shortens the width there and
/// the height in portrait. Values saturate at zero on tiny screens.
pub fn content_area(
    bounds: (u32, u32),
    params: &[(String, String)],
    orientation: &str,
) -> (u32, u32, u32, u32) {
    let insets = insets(params, orientation);
    let top = (insets.status_bar + insets.display_cutout).round() as u32;
    let top = top.min(bounds.1);
    let navigation = (insets.navigation_bar.round() as u32).min(bounds.0);
    if is_landscape(orientation) {
        (
            0,
            top,
            bounds.0.saturating_sub(navigation),
            bounds.1.saturating_sub(top),
        )
    } else {
        (
            0,
            top,
            bounds.0,
            bounds
                .1
                .saturating_sub(top)
                .saturating_sub(insets.navigation_bar.round() as u32),
        )
    }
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
    let number = match trimmed
        .strip_suffix("dp")
        .or_else(|| trimmed.strip_suffix("DP"))
    {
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
            insets(
                &params(&[("showSystemUi", "true"), ("cutout", "12.5dp")]),
                "portrait"
            )
            .display_cutout,
            12.5
        );
        // Bad values fall back to no cutout instead of a negative inset.
        for bad in ["wide", "-8", "0", "NaN"] {
            let list = params(&[("showSystemUi", "true"), ("cutout", bad)]);
            assert_eq!(
                insets(&list, "portrait").display_cutout,
                0.0,
                "cutout {bad}"
            );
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

    #[test]
    fn bars_follow_the_request_and_the_orientation() {
        assert!(bars((1080, 2400), &[], "portrait").is_empty());

        let portrait = bars((1080, 2400), &shown(), "portrait");
        assert_eq!(portrait.len(), 2);
        assert_eq!(portrait[0].kind, BarKind::Status);
        assert_eq!((portrait[0].x, portrait[0].y), (0.0, 0.0));
        assert_eq!((portrait[0].width, portrait[0].height), (1080.0, 24.0));
        assert_eq!(portrait[1].kind, BarKind::Navigation);
        assert_eq!(portrait[1].y, 2400.0 - 48.0);
        assert_eq!(portrait[1].width, 1080.0);

        let landscape = bars((2400, 1080), &shown(), "landscape");
        assert_eq!(landscape[1].kind, BarKind::Navigation);
        assert_eq!(landscape[1].x, 2400.0 - 42.0);
        assert_eq!(landscape[1].height, 1080.0);
        assert!(landscape.iter().all(|bar| bar.fits((2400, 1080))));
        assert_eq!(BarKind::Navigation.label(), "navigation");
    }

    #[test]
    fn cutout_is_a_top_center_notch() {
        let with_cutout = params(&[("showSystemUi", "true"), ("cutout", "32")]);
        let list = bars((1080, 2400), &with_cutout, "portrait");
        let cutout = list
            .iter()
            .find(|bar| bar.kind == BarKind::Cutout)
            .expect("cutout bar");
        assert_eq!(
            (cutout.x, cutout.y, cutout.width, cutout.height),
            ((1080.0 - 32.0) / 2.0, 0.0, 32.0, 32.0)
        );
        assert!(cutout.fits((1080, 2400)));
        // A bad cutout value adds no bar.
        let bad = params(&[("showSystemUi", "true"), ("cutout", "-8")]);
        assert!(!bars((1080, 2400), &bad, "portrait")
            .iter()
            .any(|bar| bar.kind == BarKind::Cutout));
    }

    #[test]
    fn content_area_keeps_the_landscape_navigation_bar_on_the_side() {
        let portrait = content_area((1080, 2400), &shown(), "portrait");
        assert_eq!(portrait, (0, 24, 1080, 2400 - 24 - 48));
        // In portrait it agrees with the older vertical-only helper.
        let value = insets(&shown(), "portrait");
        assert_eq!(
            (portrait.2, portrait.3),
            content_bounds((1080, 2400), &value)
        );

        // Landscape shortens the width instead of the height.
        assert_eq!(
            content_area((2400, 1080), &shown(), "landscape"),
            (0, 24, 2400 - 42, 1080 - 24)
        );
        // No bars: the whole screen.
        assert_eq!(
            content_area((1080, 2400), &[], "portrait"),
            (0, 0, 1080, 2400)
        );
        // Tiny screens saturate at zero.
        assert_eq!(
            content_area((320, 50), &shown(), "portrait"),
            (0, 24, 320, 0)
        );
    }
}
