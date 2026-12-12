//! Reference-image overlay for the layout inspector.
//!
//! The overlay draws a reference screenshot at an adjustable opacity, offset
//! and scale over the rendered layout, then reports which pixels still
//! disagree. Everything here is pure, so the GUI can call it every frame and
//! the tests can drive it without a window.

/// The reference image and how it is drawn over the inspected layout.
#[derive(Clone, Debug, PartialEq)]
pub struct Overlay {
    pub image: String,
    pub opacity: f32,
    pub offset: (f32, f32),
    pub scale: f32,
}

/// Parse the inspector's textual overlay settings.
///
/// Entries are `key = value` pairs separated by `;` or newlines, so the same
/// text can come from a single-line field or a multi-line config block:
///
/// `image = ref.png; opacity = 0.5; offset = 4,8; scale = 1.0`
///
/// Unknown keys and malformed values are ignored instead of failing the whole
/// parse; every option falls back to its default independently.
pub fn parse(text: &str) -> Overlay {
    let mut overlay = Overlay {
        image: String::new(),
        opacity: 0.5,
        offset: (0.0, 0.0),
        scale: 1.0,
    };

    for entry in text.split(|c| c == ';' || c == '\n') {
        let Some((key, value)) = entry.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "image" => overlay.image = value.to_string(),
            "opacity" => {
                if let Ok(opacity) = value.parse() {
                    overlay.opacity = opacity;
                }
            }
            "offset" => overlay.offset = parse_offset(value),
            "scale" => {
                if let Ok(scale) = value.parse() {
                    overlay.scale = scale;
                }
            }
            _ => {}
        }
    }

    overlay
}

fn parse_offset(value: &str) -> (f32, f32) {
    let mut parts = value.split(',');
    let x = parts.next().and_then(|part| part.trim().parse().ok());
    let y = parts.next().and_then(|part| part.trim().parse().ok());
    (x.unwrap_or(0.0), y.unwrap_or(0.0))
}

/// Clamp an opacity to the drawable 0..=1 range.
///
/// NaN would poison later blends, so it collapses to fully transparent.
pub fn clamp_opacity(value: f32) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 1.0)
    }
}

/// Blend `rendered` at `opacity` over `reference` (straight-alpha source-over).
///
/// Both inputs are non-premultiplied RGBA; the opacity scales the rendered
/// alpha, which is what the inspector slider does. The output stays
/// non-premultiplied, and a fully transparent result is reported as zero.
pub fn blend(
    reference: (u8, u8, u8, u8),
    rendered: (u8, u8, u8, u8),
    opacity: f32,
) -> (u8, u8, u8, u8) {
    let opacity = clamp_opacity(opacity);
    let src_alpha = rendered.3 as f32 / 255.0 * opacity;
    let dst_alpha = reference.3 as f32 / 255.0;
    let out_alpha = src_alpha + dst_alpha * (1.0 - src_alpha);

    if out_alpha <= 0.0 {
        return (0, 0, 0, 0);
    }

    // Un-premultiply after the weighted sum so translucent inputs keep their
    // hue instead of drifting toward black.
    let channel = |src: u8, dst: u8| -> u8 {
        let value = (src as f32 * src_alpha + dst as f32 * dst_alpha * (1.0 - src_alpha))
            / out_alpha;
        value.round().clamp(0.0, 255.0) as u8
    };

    (
        channel(rendered.0, reference.0),
        channel(rendered.1, reference.1),
        channel(rendered.2, reference.2),
        (out_alpha * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

/// Pixel indices where the blended result differs from the reference.
///
/// Buffers are RGBA. A pixel counts when any channel moves by more than
/// `threshold`, which keeps anti-aliasing noise out of the report. When the
/// buffers have different lengths only the common prefix is compared, since
/// the shorter capture simply has no data for the rest.
pub fn mismatch_at(reference: &[u8], rendered: &[u8], opacity: f32, threshold: u8) -> Vec<usize> {
    let pixels = reference.len().min(rendered.len()) / 4;
    let mut mismatches = Vec::new();

    for pixel in 0..pixels {
        let start = pixel * 4;
        let reference_px = pixel_at(reference, start);
        let rendered_px = pixel_at(rendered, start);
        let blended = blend(reference_px, rendered_px, opacity);

        let differs = [
            (blended.0, reference_px.0),
            (blended.1, reference_px.1),
            (blended.2, reference_px.2),
            (blended.3, reference_px.3),
        ]
        .into_iter()
        .any(|(left, right)| left.abs_diff(right) > threshold);

        if differs {
            mismatches.push(pixel);
        }
    }

    mismatches
}

fn pixel_at(buffer: &[u8], start: usize) -> (u8, u8, u8, u8) {
    (
        buffer[start],
        buffer[start + 1],
        buffer[start + 2],
        buffer[start + 3],
    )
}

/// One-line mismatch summary, e.g. `12 of 100 pixel(s) differ (12.0%)`.
///
/// The comparison is made at full opacity because the summary describes how
/// far the rendered layout is from the reference, independent of the slider
/// setting currently used to eyeball it.
pub fn summarize(reference: &[u8], rendered: &[u8], threshold: u8) -> String {
    let total = reference.len().min(rendered.len()) / 4;
    let differing = mismatch_at(reference, rendered, 1.0, threshold).len();
    let percent = if total == 0 {
        0.0
    } else {
        differing as f32 * 100.0 / total as f32
    };
    format!("{differing} of {total} pixel(s) differ ({percent:.1}%)")
}

/// Turn the overlay placement into an egui `(x, y, width, height)` rect.
///
/// The offset is where the image's top-left corner lands, so it stays in
/// screen units; the scale only grows the image itself.
pub fn to_egui_rect(offset: (f32, f32), scale: f32, size: (f32, f32)) -> (f32, f32, f32, f32) {
    (offset.0, offset.1, size.0 * scale, size.1 * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_options() {
        let overlay = parse("image = ref.png; opacity = 0.25; offset = 4,8; scale = 2.0");
        assert_eq!(overlay.image, "ref.png");
        assert_eq!(overlay.opacity, 0.25);
        assert_eq!(overlay.offset, (4.0, 8.0));
        assert_eq!(overlay.scale, 2.0);

        // Newline separation and extra whitespace must behave the same.
        let overlay = parse("image = ref.png\nopacity = 0.25\noffset = 4, 8\nscale = 2.0");
        assert_eq!(overlay.image, "ref.png");
        assert_eq!(overlay.opacity, 0.25);
        assert_eq!(overlay.offset, (4.0, 8.0));
        assert_eq!(overlay.scale, 2.0);
    }

    #[test]
    fn parse_uses_defaults_when_options_are_missing() {
        let overlay = parse("");
        assert_eq!(overlay.image, "");
        assert_eq!(overlay.opacity, 0.5);
        assert_eq!(overlay.offset, (0.0, 0.0));
        assert_eq!(overlay.scale, 1.0);

        // Only the given option changes; the rest keep their defaults.
        let overlay = parse("image = ref.png");
        assert_eq!(overlay.image, "ref.png");
        assert_eq!(overlay.opacity, 0.5);
        assert_eq!(overlay.offset, (0.0, 0.0));
        assert_eq!(overlay.scale, 1.0);
    }

    #[test]
    fn clamps_opacity_to_unit_range() {
        assert_eq!(clamp_opacity(-0.5), 0.0);
        assert_eq!(clamp_opacity(0.0), 0.0);
        assert_eq!(clamp_opacity(0.5), 0.5);
        assert_eq!(clamp_opacity(1.0), 1.0);
        assert_eq!(clamp_opacity(2.5), 1.0);
        assert_eq!(clamp_opacity(f32::NAN), 0.0);
    }

    #[test]
    fn blend_half_opacity_mixes_evenly() {
        let blended = blend((0, 0, 0, 255), (255, 255, 255, 255), 0.5);
        assert_eq!(blended, (128, 128, 128, 255));
    }

    #[test]
    fn blend_fully_opaque_returns_the_rendered_pixel() {
        let rendered = (10, 20, 30, 255);
        assert_eq!(blend((200, 100, 50, 255), rendered, 1.0), rendered);
    }

    #[test]
    fn mismatch_is_empty_for_identical_buffers() {
        let pixels = [10, 20, 30, 255, 40, 50, 60, 255];
        assert!(mismatch_at(&pixels, &pixels, 1.0, 0).is_empty());
    }

    #[test]
    fn mismatch_reports_changed_pixels() {
        let reference = [0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255];
        let rendered = [
            0, 0, 0, 255, // unchanged
            255, 0, 0, 255, // red-only change
            0, 0, 0, 255, // unchanged
        ];
        assert_eq!(mismatch_at(&reference, &rendered, 1.0, 0), vec![1]);

        // A change below the threshold is tolerated.
        let rendered = [5, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255];
        assert!(mismatch_at(&reference, &rendered, 1.0, 10).is_empty());
    }

    #[test]
    fn mismatch_compares_only_the_common_prefix() {
        let reference = [0, 0, 0, 255, 0, 0, 0, 255];
        let rendered = [0, 0, 0, 255];
        assert!(mismatch_at(&reference, &rendered, 1.0, 0).is_empty());

        // The shared pixel still counts when it differs.
        let rendered = [255, 0, 0, 255];
        assert_eq!(mismatch_at(&reference, &rendered, 1.0, 0), vec![0]);

        // Extra bytes in the longer buffer are ignored, not counted as pixels.
        let reference = [0, 0, 0, 255];
        let rendered = [0, 0, 0, 255, 255, 255, 255];
        assert!(mismatch_at(&reference, &rendered, 1.0, 0).is_empty());
    }

    #[test]
    fn summarize_reports_counts_and_percentage() {
        let reference: Vec<u8> = (0..100).flat_map(|_| [0u8, 0, 0, 255]).collect();
        let mut rendered = reference.clone();
        for pixel in 0..12 {
            rendered[pixel * 4] = 255;
        }

        assert_eq!(
            summarize(&reference, &rendered, 0),
            "12 of 100 pixel(s) differ (12.0%)"
        );
        assert_eq!(
            summarize(&reference, &reference, 0),
            "0 of 100 pixel(s) differ (0.0%)"
        );
    }

    #[test]
    fn converts_to_a_scaled_egui_rect() {
        assert_eq!(
            to_egui_rect((4.0, 8.0), 2.0, (100.0, 50.0)),
            (4.0, 8.0, 200.0, 100.0)
        );
        assert_eq!(
            to_egui_rect((0.0, 0.0), 1.0, (320.0, 240.0)),
            (0.0, 0.0, 320.0, 240.0)
        );
    }
}
