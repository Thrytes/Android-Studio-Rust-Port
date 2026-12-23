//! Zoom-to-fit math for the layout preview canvas.
//!
//! The preview renders a device at some zoom factor inside a canvas. These
//! helpers compute the largest scale that keeps the whole device visible, the
//! top-left offset that centres it, and the labels shown in the zoom controls.
//! Keeping the arithmetic here (rather than in the egui widget tree) makes it
//! headless-testable.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Floor used by [`zoom_to_fit_label`]: never shrink below 10%.
const LABEL_MIN_ZOOM: f32 = 0.1;

/// Ceiling used by [`zoom_to_fit_label`]: never grow beyond 400%.
const LABEL_MAX_ZOOM: f32 = 4.0;

/// Largest scale that fits `content` inside `available`, clamped to `[min, max]`.
///
/// The limiting dimension wins: a wide canvas does not help when the content is
/// taller than the viewport, so the two ratios are combined with `min`.
/// Degenerate inputs (zero or negative size on either side) have no meaningful
/// ratio, so they fall back to `min` instead of producing `NaN`/infinity.
pub fn fit(available: (f32, f32), content: (f32, f32), min: f32, max: f32) -> f32 {
    let (avail_w, avail_h) = available;
    let (content_w, content_h) = content;
    if avail_w <= 0.0 || avail_h <= 0.0 || content_w <= 0.0 || content_h <= 0.0 {
        return min;
    }
    (avail_w / content_w)
        .min(avail_h / content_h)
        .clamp(min, max)
}

/// Top-left offset that centres `content` scaled by `scale` in `available`.
///
/// When the scaled content is larger than the canvas the ideal offset would be
/// negative; the canvas clips from the top-left, so the result is floored at
/// zero instead.
pub fn offset(available: (f32, f32), content: (f32, f32), scale: f32) -> (f32, f32) {
    let x = (available.0 - content.0 * scale) / 2.0;
    let y = (available.1 - content.1 * scale) / 2.0;
    (x.max(0.0), y.max(0.0))
}

/// Multiply `scale` by `factor` (a zoom step) and clamp to `[min, max]`.
pub fn zoom(scale: f32, factor: f32, min: f32, max: f32) -> f32 {
    (scale * factor).clamp(min, max)
}

/// Lowest IDE zoom the shortcut can reach (half size).
pub const MIN_UI_ZOOM: f32 = 0.5;

/// Highest IDE zoom the shortcut can reach (double size).
pub const MAX_UI_ZOOM: f32 = 2.0;

/// The configured size: 100%, what a reset returns to.
pub const UI_ZOOM_RESET: f32 = 1.0;

/// Zoom after a shortcut step: `delta` is added to the factor (0.1 per press).
///
/// Steps are clamped to [`MIN_UI_ZOOM`]..=[`MAX_UI_ZOOM`], so repeated presses
/// stop at the limits instead of overshooting.
pub fn step(scale: f32, delta: f32) -> f32 {
    zoom(scale, 1.0 + delta, MIN_UI_ZOOM, MAX_UI_ZOOM)
}

/// Human-readable zoom percentage, rounded to the nearest whole percent.
pub fn percent(scale: f32) -> String {
    format!("{}%", (scale * 100.0).round() as i32)
}

/// Zoom-control label for the fit state, e.g. `Fit: 62% (360x640 in 800x500)`.
///
/// The first percentage is the scale [`fit`] would choose; the parenthesised
/// part shows the content size followed by the canvas size so the user can see
/// which dimension is limiting.
pub fn zoom_to_fit_label(available: (f32, f32), content: (f32, f32)) -> String {
    let scale = fit(available, content, LABEL_MIN_ZOOM, LABEL_MAX_ZOOM);
    format!(
        "Fit: {} ({:.0}x{:.0} in {:.0}x{:.0})",
        percent(scale),
        content.0,
        content.1,
        available.0,
        available.1
    )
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
    fn fit_is_width_limited_on_a_wide_canvas() {
        // 400 wide content in an 800 wide canvas caps at 2x even though the
        // short height would allow 5x.
        assert_close(fit((800.0, 500.0), (400.0, 100.0), 0.1, 4.0), 2.0);
    }

    #[test]
    fn fit_is_height_limited_on_a_tall_canvas() {
        // 1000 tall content in a 500 tall canvas caps at 0.5x even though the
        // width would allow 4x.
        assert_close(fit((800.0, 500.0), (200.0, 1000.0), 0.1, 4.0), 0.5);
    }

    #[test]
    fn fit_clamps_to_max() {
        // A tiny device would fit at 100x, but the zoom ceiling wins.
        assert_close(fit((1000.0, 1000.0), (10.0, 10.0), 0.1, 4.0), 4.0);
    }

    #[test]
    fn fit_clamps_to_min() {
        // A huge device would fit at 0.01x, but the zoom floor wins.
        assert_close(fit((10.0, 10.0), (1000.0, 1000.0), 0.1, 4.0), 0.1);
    }

    #[test]
    fn fit_returns_min_for_degenerate_sizes() {
        assert_close(fit((800.0, 500.0), (0.0, 640.0), 0.1, 4.0), 0.1);
        assert_close(fit((800.0, 500.0), (360.0, 0.0), 0.1, 4.0), 0.1);
        assert_close(fit((0.0, 500.0), (360.0, 640.0), 0.1, 4.0), 0.1);
        assert_close(fit((800.0, 0.0), (360.0, 640.0), 0.1, 4.0), 0.1);
    }

    #[test]
    fn offset_centres_scaled_content() {
        assert_eq!(offset((800.0, 500.0), (400.0, 200.0), 1.0), (200.0, 150.0));
        // Scaling shrinks the content, so the margins grow.
        assert_eq!(offset((800.0, 500.0), (400.0, 200.0), 0.5), (300.0, 200.0));
    }

    #[test]
    fn offset_is_never_negative() {
        // Scaled content wider/taller than the canvas: clip from the top-left.
        assert_eq!(offset((100.0, 100.0), (400.0, 200.0), 1.0), (0.0, 0.0));
    }

    #[test]
    fn zoom_multiplies_and_clamps() {
        assert_close(zoom(1.0, 2.0, 0.1, 4.0), 2.0);
        assert_close(zoom(3.0, 2.0, 0.1, 4.0), 4.0);
        assert_close(zoom(0.2, 0.1, 0.1, 4.0), 0.1);
        assert_close(zoom(1.0, 0.5, 0.1, 4.0), 0.5);
    }

    #[test]
    fn percent_rounds_to_whole_numbers() {
        assert_eq!(percent(1.0), "100%");
        assert_eq!(percent(1.25), "125%");
        assert_eq!(percent(0.617), "62%");
        assert_eq!(percent(0.784), "78%");
    }

    #[test]
    fn label_reports_fit_and_sizes() {
        // min(800/360, 500/640) = 0.78125 -> 78%.
        assert_eq!(
            zoom_to_fit_label((800.0, 500.0), (360.0, 640.0)),
            "Fit: 78% (360x640 in 800x500)"
        );
        // Degenerate content falls back to the label floor.
        assert_eq!(
            zoom_to_fit_label((800.0, 500.0), (0.0, 640.0)),
            "Fit: 10% (0x640 in 800x500)"
        );
    }

    #[test]
    fn step_zooms_in_and_out_with_limits() {
        assert_close(step(1.0, 0.1), 1.1);
        assert_close(step(1.0, -0.1), 0.9);
        // Repeated presses stop at the limits.
        assert_close(step(1.95, 0.1), MAX_UI_ZOOM);
        assert_close(step(0.55, -0.1), MIN_UI_ZOOM);
    }

    #[test]
    fn reset_returns_to_the_configured_size() {
        assert_eq!(UI_ZOOM_RESET, 1.0);
        // A step stays near the configured size; the reset is exact.
        assert_close(step(UI_ZOOM_RESET, 0.1), 1.1);
        assert_close(UI_ZOOM_RESET, 1.0);
    }
}
