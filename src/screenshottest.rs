//! Compose preview screenshot tests: compare a rendered preview against its
//! approved reference image and report the differences.
//!
//! Foundation for the screenshot test surface (catalog item RS-149). There is
//! no renderer and no PNG decoder here: the reference and the actual image
//! arrive as raw RGBA byte buffers (4 bytes per pixel), so a comparison is a
//! plain byte walk. The approved reference lives at
//! `src/test/screenshots/<preview>.png`; when it does not exist yet the run
//! records a new reference instead of failing.

/// Result of comparing one rendered preview against its approved reference.
#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    /// True when no pixel changed.
    pub identical: bool,
    /// Number of pixels with at least one channel beyond the tolerance.
    pub changed_pixels: usize,
    /// Number of pixels in the image (`buffer length / 4`).
    pub total_pixels: usize,
    /// `changed_pixels / total_pixels`, rounded to four decimals.
    pub changed_ratio: f32,
    /// Largest absolute difference of any single channel.
    pub max_delta: u8,
}

/// Compare two RGBA buffers.
///
/// Returns `None` when the buffers differ in length or are not whole pixels
/// (a multiple of 4 bytes). A pixel counts as changed when any channel differs
/// from the reference by more than `tolerance`; the tolerance absorbs small
/// renderer noise (anti-aliasing, colour rounding). `max_delta` ignores the
/// tolerance and always reports the largest channel difference.
pub fn compare(reference: &[u8], actual: &[u8], tolerance: u8) -> Option<Comparison> {
    if reference.len() != actual.len() || !reference.len().is_multiple_of(4) {
        return None;
    }

    let total_pixels = reference.len() / 4;
    let mut changed_pixels = 0;
    let mut max_delta = 0;

    for (reference_pixel, actual_pixel) in reference
        .as_chunks::<4>()
        .0
        .iter()
        .zip(actual.as_chunks::<4>().0)
    {
        let mut changed = false;
        for (reference_channel, actual_channel) in reference_pixel.iter().zip(actual_pixel) {
            let delta = reference_channel.abs_diff(*actual_channel);
            max_delta = max_delta.max(delta);
            if delta > tolerance {
                changed = true;
            }
        }
        if changed {
            changed_pixels += 1;
        }
    }

    // An empty image is trivially identical; keep the ratio at zero instead
    // of dividing by zero.
    let changed_ratio = if total_pixels == 0 {
        0.0
    } else {
        round4(changed_pixels as f32 / total_pixels as f32)
    };

    Some(Comparison {
        identical: changed_pixels == 0,
        changed_pixels,
        total_pixels,
        changed_ratio,
        max_delta,
    })
}

/// Path of the approved reference image for a preview name.
///
/// The name is sanitized so it is a safe file name on every platform:
/// anything that is not an ASCII letter or digit becomes `_`
/// (`Main Screen` -> `Main_Screen`).
pub fn approved_path(preview: &str) -> String {
    let mut name = String::with_capacity(preview.len());
    for character in preview.chars() {
        if character.is_ascii_alphanumeric() {
            name.push(character);
        } else {
            name.push('_');
        }
    }
    format!("src/test/screenshots/{name}.png")
}

/// True when the approved reference is missing, so this run records one
/// instead of comparing against it.
pub fn is_new_reference(approved_exists: bool) -> bool {
    !approved_exists
}

/// One-line report for a preview, ending in `PASS` or `FAIL`.
///
/// The verdict is PASS when the images are identical or the changed ratio is
/// below 0.1% (`0.001`), which keeps a handful of anti-aliased pixels from
/// failing a build. The percentage is shown with one decimal.
pub fn report(preview: &str, comparison: &Comparison) -> String {
    let verdict = if comparison.identical || comparison.changed_ratio < 0.001 {
        "PASS"
    } else {
        "FAIL"
    };
    format!(
        "{}: {} changed pixels ({:.1}%) - {}",
        preview,
        comparison.changed_pixels,
        comparison.changed_ratio * 100.0,
        verdict
    )
}

/// Visual diff of two RGBA buffers, one line per pixel row.
///
/// `width` is the image width in pixels. Each character is one pixel: `.` when
/// the pixel matches exactly, `x` when any channel differs. The last row may
/// be shorter than `width` when the buffer does not hold a whole number of
/// rows. Returns an empty vector when `width` is zero or the buffers cannot be
/// read as whole pixels.
pub fn diff_rows(reference: &[u8], actual: &[u8], width: u32) -> Vec<String> {
    if width == 0 || reference.len() != actual.len() || !reference.len().is_multiple_of(4) {
        return Vec::new();
    }

    let width = width as usize;
    let total_pixels = reference.len() / 4;
    let mut rows = Vec::new();
    let mut row = String::new();

    for index in 0..total_pixels {
        let offset = index * 4;
        let same = reference[offset..offset + 4] == actual[offset..offset + 4];
        row.push(if same { '.' } else { 'x' });
        // Flush on a full row or at the end so a partial last row is kept.
        if row.len() == width || index + 1 == total_pixels {
            rows.push(std::mem::take(&mut row));
        }
    }

    rows
}

/// Round a ratio to four decimals, the precision reported to users.
fn round4(value: f32) -> f32 {
    (value * 10_000.0).round() / 10_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_buffers_compare_equal() {
        let image = [10, 20, 30, 255, 40, 50, 60, 255];
        let comparison = compare(&image, &image, 0).unwrap();
        assert!(comparison.identical);
        assert_eq!(comparison.changed_pixels, 0);
        assert_eq!(comparison.total_pixels, 2);
        assert_eq!(comparison.changed_ratio, 0.0);
        assert_eq!(comparison.max_delta, 0);
    }

    #[test]
    fn one_changed_pixel_is_counted() {
        let reference = [0, 0, 0, 255, 10, 10, 10, 255];
        let actual = [0, 0, 0, 255, 10, 10, 99, 255];
        let comparison = compare(&reference, &actual, 0).unwrap();
        assert!(!comparison.identical);
        assert_eq!(comparison.changed_pixels, 1);
        assert_eq!(comparison.total_pixels, 2);
        assert_eq!(comparison.changed_ratio, 0.5);
        assert_eq!(comparison.max_delta, 89);
    }

    #[test]
    fn tolerance_suppresses_small_delta() {
        let reference = [100, 100, 100, 255];
        let actual = [105, 95, 100, 250];
        // Every channel moved by at most 5: tolerated at 5, flagged at 4.
        assert!(compare(&reference, &actual, 5).unwrap().identical);
        assert_eq!(compare(&reference, &actual, 4).unwrap().changed_pixels, 1);
    }

    #[test]
    fn different_lengths_are_rejected() {
        assert_eq!(
            compare(&[0, 0, 0, 255], &[0, 0, 0, 255, 1, 1, 1, 255], 0),
            None
        );
    }

    #[test]
    fn buffers_that_are_not_whole_pixels_are_rejected() {
        assert_eq!(compare(&[0, 0, 0], &[0, 0, 0], 0), None);
    }

    #[test]
    fn empty_buffers_are_identical() {
        let comparison = compare(&[], &[], 0).unwrap();
        assert!(comparison.identical);
        assert_eq!(comparison.total_pixels, 0);
        assert_eq!(comparison.changed_ratio, 0.0);
    }

    #[test]
    fn changed_ratio_is_rounded_to_four_decimals() {
        let reference = [0u8; 12];
        let mut actual = [0u8; 12];
        actual[0] = 255;
        let comparison = compare(&reference, &actual, 0).unwrap();
        assert_eq!(comparison.changed_pixels, 1);
        assert_eq!(comparison.total_pixels, 3);
        assert_eq!(comparison.changed_ratio, 0.3333);
    }

    #[test]
    fn max_delta_is_largest_channel_difference() {
        let reference = [0, 100, 200, 255];
        let actual = [10, 50, 255, 255];
        // Deltas are 10, 50, 55 and 0; the tolerance hides them all.
        let comparison = compare(&reference, &actual, 200).unwrap();
        assert_eq!(comparison.max_delta, 55);
        assert!(comparison.identical);
    }

    #[test]
    fn approved_path_sanitizes_preview_name() {
        assert_eq!(
            approved_path("Main Screen"),
            "src/test/screenshots/Main_Screen.png"
        );
        assert_eq!(
            approved_path("Detail/v2"),
            "src/test/screenshots/Detail_v2.png"
        );
        assert_eq!(
            approved_path("MainScreen"),
            "src/test/screenshots/MainScreen.png"
        );
    }

    #[test]
    fn missing_approved_reference_is_new() {
        assert!(is_new_reference(false));
        assert!(!is_new_reference(true));
    }

    #[test]
    fn report_marks_identical_images_as_pass() {
        let comparison = Comparison {
            identical: true,
            changed_pixels: 0,
            total_pixels: 100,
            changed_ratio: 0.0,
            max_delta: 0,
        };
        assert_eq!(
            report("MainScreen", &comparison),
            "MainScreen: 0 changed pixels (0.0%) - PASS"
        );
    }

    #[test]
    fn report_marks_noisy_image_as_fail() {
        let comparison = Comparison {
            identical: false,
            changed_pixels: 12,
            total_pixels: 12_000,
            changed_ratio: 0.001,
            max_delta: 40,
        };
        assert_eq!(
            report("MainScreen", &comparison),
            "MainScreen: 12 changed pixels (0.1%) - FAIL"
        );
    }

    #[test]
    fn report_passes_below_point_one_percent() {
        let comparison = Comparison {
            identical: false,
            changed_pixels: 1,
            total_pixels: 10_000,
            changed_ratio: 0.0001,
            max_delta: 3,
        };
        assert_eq!(
            report("MainScreen", &comparison),
            "MainScreen: 1 changed pixels (0.0%) - PASS"
        );
    }

    #[test]
    fn diff_rows_marks_changed_pixels() {
        // 3x2 image: the middle pixel of row 0 and the last pixel of row 1.
        let reference = [0u8; 24];
        let mut actual = [0u8; 24];
        actual[4] = 1;
        actual[20] = 1;
        assert_eq!(diff_rows(&reference, &actual, 3), vec![".x.", "..x"]);
    }

    #[test]
    fn diff_rows_keeps_a_partial_last_row() {
        // Two pixels with a width of three: one short row, not a panic.
        assert_eq!(diff_rows(&[0u8; 8], &[0u8; 8], 3), vec![".."]);
    }

    #[test]
    fn diff_rows_requires_valid_width_and_buffers() {
        assert!(diff_rows(&[0u8; 8], &[0u8; 8], 0).is_empty());
        assert!(diff_rows(&[0u8; 8], &[0u8; 4], 1).is_empty());
        assert!(diff_rows(&[0u8; 6], &[0u8; 6], 1).is_empty());
    }
}
