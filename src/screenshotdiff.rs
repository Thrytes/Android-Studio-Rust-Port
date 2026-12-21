//! Screenshot comparison: diff two raw RGBA buffers.
//!
//! `capture.rs` stores PNG screenshots; this module compares the decoded
//! pixels. Decoding is deliberately out of scope: callers hand in raw RGBA
//! (`width * height * 4` bytes, row-major, no padding between rows) and get
//! back a numeric report, a tinted diff image, or a list of changed regions.
//!
//! Everything here is std-only and bad input is an `Err`, never a panic:
//! mismatched dimensions, buffers whose length disagrees with the dimensions,
//! and a zero-sized region grid are all rejected.

/// One image to compare: raw, row-major RGBA pixels.
///
/// `rgba.len()` must be exactly `width * height * 4`; the comparison
/// functions check this and return an error otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageData<'a> {
    /// Image width in pixels.
    pub width: usize,
    /// Image height in pixels.
    pub height: usize,
    /// `width * height * 4` bytes: R, G, B, A per pixel, row by row.
    pub rgba: &'a [u8],
}

/// What changed between two images.
#[derive(Debug, Clone, PartialEq)]
pub struct DiffReport {
    /// Pixels where at least one channel changed by more than the tolerance.
    pub differing_pixels: usize,
    /// `width * height` of the compared images.
    pub total_pixels: usize,
    /// `differing_pixels / total_pixels`, or 0.0 for a zero-sized image.
    pub ratio: f64,
    /// `(x, y, width, height)` around every differing pixel, or `None`.
    pub bounding_box: Option<(usize, usize, usize, usize)>,
    /// Largest absolute per-channel difference seen, over all pixels.
    pub max_channel_delta: u8,
}

/// How much of the expected image's brightness survives in the diff view.
const DIM_DIVISOR: u32 = 3;

/// Red added on top of the dimmed gray to highlight a differing pixel.
const DIFF_RED_BOOST: u8 = 170;

/// Check that both images agree on dimensions and carry a full RGBA buffer.
///
/// Returns the pixel count on success.
fn validate(expected: ImageData, actual: ImageData) -> Result<usize, String> {
    if expected.width != actual.width || expected.height != actual.height {
        return Err(format!(
            "Image dimensions differ: expected {}x{}, actual {}x{}",
            expected.width, expected.height, actual.width, actual.height
        ));
    }
    let pixels = expected
        .width
        .checked_mul(expected.height)
        .ok_or_else(|| {
            format!(
                "Image dimensions are too large: {}x{}",
                expected.width, expected.height
            )
        })?;
    let needed = pixels.checked_mul(4).ok_or_else(|| {
        format!(
            "Image dimensions are too large: {}x{}",
            expected.width, expected.height
        )
    })?;
    for (label, image) in [("Expected", expected), ("Actual", actual)] {
        if image.rgba.len() != needed {
            return Err(format!(
                "{label} buffer has {} bytes, but {}x{} RGBA needs {needed}",
                image.rgba.len(),
                image.width,
                image.height
            ));
        }
    }
    Ok(pixels)
}

/// Largest absolute difference across the channels of one pixel pair.
fn pixel_delta(expected: &[u8], actual: &[u8]) -> u8 {
    expected
        .iter()
        .zip(actual)
        .map(|(e, a)| e.abs_diff(*a))
        .max()
        .unwrap_or(0)
}

/// Perceptual gray of an RGB pixel, dimmed so red highlights stand out.
fn dimmed_gray(pixel: &[u8]) -> u8 {
    // Rec. 601 weights in 8-bit fixed point (77 + 150 + 29 = 256).
    let luma = (77 * pixel[0] as u32 + 150 * pixel[1] as u32 + 29 * pixel[2] as u32) >> 8;
    (luma / DIM_DIVISOR) as u8
}

/// Ceiling division that cannot overflow (`cell` is at least 1).
fn ceil_div(value: usize, cell: usize) -> usize {
    value / cell + usize::from(!value.is_multiple_of(cell))
}

/// Compare two images pixel by pixel.
///
/// A pixel differs when any channel - alpha included - changes by more than
/// `tolerance`. `max_channel_delta` is reported over every pixel, not only the
/// differing ones, so a small wobble below the tolerance is still visible.
pub fn compare(expected: ImageData, actual: ImageData, tolerance: u8) -> Result<DiffReport, String> {
    let total_pixels = validate(expected, actual)?;

    let mut differing_pixels = 0usize;
    let mut max_channel_delta = 0u8;
    let mut min_x = usize::MAX;
    let mut min_y = usize::MAX;
    let mut max_x = 0usize;
    let mut max_y = 0usize;

    for y in 0..expected.height {
        for x in 0..expected.width {
            let offset = (y * expected.width + x) * 4;
            let delta = pixel_delta(
                &expected.rgba[offset..offset + 4],
                &actual.rgba[offset..offset + 4],
            );
            max_channel_delta = max_channel_delta.max(delta);
            if delta <= tolerance {
                continue;
            }
            differing_pixels += 1;
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    }

    let bounding_box = if differing_pixels == 0 {
        None
    } else {
        Some((min_x, min_y, max_x - min_x + 1, max_y - min_y + 1))
    };
    let ratio = if total_pixels == 0 {
        0.0
    } else {
        differing_pixels as f64 / total_pixels as f64
    };

    Ok(DiffReport {
        differing_pixels,
        total_pixels,
        ratio,
        bounding_box,
        max_channel_delta,
    })
}

/// Render a visual diff with the same size as the input images.
///
/// The expected image is reduced to dimmed grayscale; pixels that differ
/// beyond `tolerance` get red added on top so they stand out. Every output
/// pixel is opaque (alpha 255) so the result can be displayed as-is.
pub fn diff_image(
    expected: ImageData,
    actual: ImageData,
    tolerance: u8,
) -> Result<Vec<u8>, String> {
    validate(expected, actual)?;

    let mut output = Vec::with_capacity(expected.rgba.len());
    for (expected_px, actual_px) in expected
        .rgba
        .as_chunks::<4>().0.iter()
        .zip(actual.rgba.as_chunks::<4>().0)
    {
        let gray = dimmed_gray(expected_px);
        let pixel = if pixel_delta(expected_px, actual_px) > tolerance {
            [gray.saturating_add(DIFF_RED_BOOST), gray, gray, 255]
        } else {
            [gray, gray, gray, 255]
        };
        output.extend_from_slice(&pixel);
    }
    Ok(output)
}

/// Locate the changed areas on a `cell`-pixel grid.
///
/// Each returned rectangle is `(x, y, width, height)` in pixels, aligned to
/// the grid and clipped to the image. Cells containing differences are merged
/// greedily: a rectangle grows right while the row is dirty, then down while
/// the whole run stays dirty, so a solid block becomes a single rectangle.
/// Rectangles come out in row-major order of their top-left cell.
pub fn regions(
    expected: ImageData,
    actual: ImageData,
    tolerance: u8,
    cell: usize,
) -> Result<Vec<(usize, usize, usize, usize)>, String> {
    if cell == 0 {
        return Err("Cell size must be at least 1 pixel".to_string());
    }
    validate(expected, actual)?;

    let cols = ceil_div(expected.width, cell);
    let rows = ceil_div(expected.height, cell);
    let mut dirty = vec![false; cols * rows];
    for y in 0..expected.height {
        for x in 0..expected.width {
            let offset = (y * expected.width + x) * 4;
            let delta = pixel_delta(
                &expected.rgba[offset..offset + 4],
                &actual.rgba[offset..offset + 4],
            );
            if delta > tolerance {
                dirty[(y / cell) * cols + x / cell] = true;
            }
        }
    }

    let mut visited = vec![false; cols * rows];
    let mut rectangles = Vec::new();
    for row in 0..rows {
        for col in 0..cols {
            if !dirty[row * cols + col] || visited[row * cols + col] {
                continue;
            }
            // Grow right along the row.
            let mut width_cells = 1;
            while col + width_cells < cols && dirty[row * cols + col + width_cells] {
                width_cells += 1;
            }
            // Grow down while the whole run is dirty and unclaimed.
            let mut height_cells = 1;
            'grow: while row + height_cells < rows {
                for c in col..col + width_cells {
                    let index = (row + height_cells) * cols + c;
                    if !dirty[index] || visited[index] {
                        break 'grow;
                    }
                }
                height_cells += 1;
            }
            for r in row..row + height_cells {
                for c in col..col + width_cells {
                    visited[r * cols + c] = true;
                }
            }
            let x = col * cell;
            let y = row * cell;
            let width = ((col + width_cells) * cell).min(expected.width) - x;
            let height = ((row + height_cells) * cell).min(expected.height) - y;
            rectangles.push((x, y, width, height));
        }
    }
    Ok(rectangles)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A solid `width` x `height` image filled with `pixel`.
    fn solid(width: usize, height: usize, pixel: [u8; 4]) -> Vec<u8> {
        pixel
            .iter()
            .copied()
            .cycle()
            .take(width * height * 4)
            .collect()
    }

    /// Overwrite the pixel at (`x`, `y`).
    fn set_pixel(buffer: &mut [u8], width: usize, x: usize, y: usize, pixel: [u8; 4]) {
        let offset = (y * width + x) * 4;
        buffer[offset..offset + 4].copy_from_slice(&pixel);
    }

    fn image(width: usize, height: usize, rgba: &[u8]) -> ImageData<'_> {
        ImageData {
            width,
            height,
            rgba,
        }
    }

    #[test]
    fn identical_images_are_equal() {
        let buffer = solid(4, 3, [12, 34, 56, 255]);
        let report = compare(image(4, 3, &buffer), image(4, 3, &buffer), 0).unwrap();
        assert_eq!(report.differing_pixels, 0);
        assert_eq!(report.total_pixels, 12);
        assert_eq!(report.ratio, 0.0);
        assert_eq!(report.bounding_box, None);
        assert_eq!(report.max_channel_delta, 0);
    }

    #[test]
    fn single_changed_pixel_gets_a_bounding_box() {
        let expected = solid(5, 4, [10, 10, 10, 255]);
        let mut actual = expected.clone();
        set_pixel(&mut actual, 5, 2, 1, [60, 10, 10, 255]);
        let report = compare(image(5, 4, &expected), image(5, 4, &actual), 0).unwrap();
        assert_eq!(report.differing_pixels, 1);
        assert_eq!(report.total_pixels, 20);
        assert!((report.ratio - 0.05).abs() < 1e-9);
        assert_eq!(report.bounding_box, Some((2, 1, 1, 1)));
        assert_eq!(report.max_channel_delta, 50);
    }

    #[test]
    fn bounding_box_spans_every_differing_pixel() {
        let expected = solid(6, 5, [0, 0, 0, 255]);
        let mut actual = expected.clone();
        set_pixel(&mut actual, 6, 4, 3, [0, 9, 0, 255]);
        set_pixel(&mut actual, 6, 1, 0, [9, 0, 0, 255]);
        set_pixel(&mut actual, 6, 2, 2, [0, 0, 9, 255]);
        let report = compare(image(6, 5, &expected), image(6, 5, &actual), 0).unwrap();
        assert_eq!(report.differing_pixels, 3);
        assert_eq!(report.bounding_box, Some((1, 0, 4, 4)));
    }

    #[test]
    fn tolerance_absorbs_channel_deltas_up_to_its_value() {
        let expected = solid(2, 1, [100, 100, 100, 255]);
        let mut actual = expected.clone();
        set_pixel(&mut actual, 2, 0, 0, [110, 90, 100, 255]); // deltas 10, 10, 0, 0
        let at_tolerance = compare(image(2, 1, &expected), image(2, 1, &actual), 10).unwrap();
        assert_eq!(at_tolerance.differing_pixels, 0);
        let below_tolerance = compare(image(2, 1, &expected), image(2, 1, &actual), 9).unwrap();
        assert_eq!(below_tolerance.differing_pixels, 1);
    }

    #[test]
    fn max_channel_delta_is_the_largest_single_channel_difference() {
        let expected = solid(1, 1, [100, 100, 100, 255]);
        let actual = [105, 140, 98, 255]; // deltas 5, 40, 2, 0
        let report = compare(image(1, 1, &expected), image(1, 1, &actual), 50).unwrap();
        assert_eq!(report.max_channel_delta, 40);
        // All channels are within tolerance, so the pixel is not counted.
        assert_eq!(report.differing_pixels, 0);
    }

    #[test]
    fn alpha_changes_count_as_differences() {
        let expected = solid(1, 1, [0, 0, 0, 255]);
        let actual = [0, 0, 0, 200];
        let report = compare(image(1, 1, &expected), image(1, 1, &actual), 0).unwrap();
        assert_eq!(report.differing_pixels, 1);
        assert_eq!(report.max_channel_delta, 55);
    }

    #[test]
    fn dimension_mismatch_is_an_error() {
        let buffer = solid(2, 2, [0, 0, 0, 255]);
        let err = compare(image(2, 2, &buffer), image(2, 1, &buffer), 0).unwrap_err();
        assert!(err.contains("dimensions"), "unexpected error: {err}");
    }

    #[test]
    fn wrong_buffer_length_is_an_error() {
        let short = [0u8; 15]; // 2x2 RGBA needs 16 bytes
        let full = solid(2, 2, [0, 0, 0, 255]);
        let err = compare(image(2, 2, &short), image(2, 2, &full), 0).unwrap_err();
        assert!(err.contains("16"), "unexpected error: {err}");
        let err = compare(image(2, 2, &full), image(2, 2, &short), 0).unwrap_err();
        assert!(err.contains("Actual"), "unexpected error: {err}");
        assert!(diff_image(image(2, 2, &short), image(2, 2, &full), 0).is_err());
        assert!(regions(image(2, 2, &short), image(2, 2, &full), 0, 1).is_err());
    }

    #[test]
    fn diff_image_tints_changed_pixels_red_and_dims_the_rest() {
        let expected = solid(2, 1, [200, 200, 200, 255]);
        let mut actual = expected.clone();
        set_pixel(&mut actual, 2, 0, 0, [255, 200, 200, 255]); // red +55
        let diff = diff_image(image(2, 1, &expected), image(2, 1, &actual), 0).unwrap();
        assert_eq!(diff.len(), expected.len());

        // Changed pixel: red channel boosted above the gray level.
        assert_eq!(diff[3], 255);
        assert!(diff[0] > diff[1], "expected red tint, got {diff:?}");
        assert_eq!(diff[1], diff[2]);

        // Unchanged pixel: dimmed gray, still opaque.
        assert_eq!(diff[7], 255);
        assert_eq!(diff[4], diff[5]);
        assert_eq!(diff[5], diff[6]);
        assert!(diff[4] < 200, "expected dimming, got {}", diff[4]);
    }

    #[test]
    fn diff_image_uses_the_tolerance() {
        let expected = solid(1, 1, [100, 100, 100, 255]);
        let actual = [110, 100, 100, 255];
        let within = diff_image(image(1, 1, &expected), image(1, 1, &actual), 10).unwrap();
        assert_eq!(within[0], within[1]); // within tolerance: gray
        let over = diff_image(image(1, 1, &expected), image(1, 1, &actual), 9).unwrap();
        assert!(over[0] > over[1]); // over tolerance: red
    }

    #[test]
    fn regions_merges_a_2x2_block_into_one_rectangle() {
        let expected = solid(8, 8, [0, 0, 0, 255]);
        let mut actual = expected.clone();
        for (x, y) in [(2, 3), (3, 3), (2, 4), (3, 4)] {
            set_pixel(&mut actual, 8, x, y, [255, 0, 0, 255]);
        }
        let rects = regions(image(8, 8, &expected), image(8, 8, &actual), 0, 1).unwrap();
        assert_eq!(rects, vec![(2, 3, 2, 2)]);
    }

    #[test]
    fn regions_merges_cells_vertically() {
        let expected = solid(8, 8, [0, 0, 0, 255]);
        let mut actual = expected.clone();
        // Two dirty pixels land in vertically adjacent 2x2 cells.
        set_pixel(&mut actual, 8, 2, 3, [255, 0, 0, 255]);
        set_pixel(&mut actual, 8, 2, 4, [255, 0, 0, 255]);
        let rects = regions(image(8, 8, &expected), image(8, 8, &actual), 0, 2).unwrap();
        assert_eq!(rects, vec![(2, 2, 2, 4)]);
    }

    #[test]
    fn regions_keeps_separate_rectangles_in_row_major_order() {
        let expected = solid(6, 3, [0, 0, 0, 255]);
        let mut actual = expected.clone();
        set_pixel(&mut actual, 6, 4, 0, [255, 0, 0, 255]);
        set_pixel(&mut actual, 6, 1, 2, [255, 0, 0, 255]);
        set_pixel(&mut actual, 6, 2, 2, [255, 0, 0, 255]);
        let rects = regions(image(6, 3, &expected), image(6, 3, &actual), 0, 1).unwrap();
        assert_eq!(rects, vec![(4, 0, 1, 1), (1, 2, 2, 1)]);
    }

    #[test]
    fn regions_clips_edge_cells_to_the_image() {
        let expected = solid(5, 3, [0, 0, 0, 255]);
        let mut actual = expected.clone();
        set_pixel(&mut actual, 5, 4, 2, [255, 0, 0, 255]);
        let rects = regions(image(5, 3, &expected), image(5, 3, &actual), 0, 2).unwrap();
        assert_eq!(rects, vec![(4, 2, 1, 1)]);
    }

    #[test]
    fn regions_collapses_a_fully_different_image_to_one_rectangle() {
        let expected = solid(5, 5, [0, 0, 0, 255]);
        let actual = solid(5, 5, [255, 255, 255, 255]);
        let rects = regions(image(5, 5, &expected), image(5, 5, &actual), 0, 2).unwrap();
        assert_eq!(rects, vec![(0, 0, 5, 5)]);
    }

    #[test]
    fn regions_rejects_a_zero_cell() {
        let buffer = solid(1, 1, [0, 0, 0, 255]);
        let err = regions(image(1, 1, &buffer), image(1, 1, &buffer), 0, 0).unwrap_err();
        assert!(err.contains("Cell"), "unexpected error: {err}");
    }

    #[test]
    fn one_by_one_image() {
        let expected = [10, 20, 30, 255];
        let actual = [10, 20, 40, 255];
        let report = compare(image(1, 1, &expected), image(1, 1, &actual), 0).unwrap();
        assert_eq!(report.total_pixels, 1);
        assert_eq!(report.differing_pixels, 1);
        assert_eq!(report.ratio, 1.0);
        assert_eq!(report.bounding_box, Some((0, 0, 1, 1)));
        assert_eq!(report.max_channel_delta, 10);

        let same = compare(image(1, 1, &expected), image(1, 1, &expected), 0).unwrap();
        assert_eq!(same.bounding_box, None);

        let rects = regions(image(1, 1, &expected), image(1, 1, &actual), 0, 1).unwrap();
        assert_eq!(rects, vec![(0, 0, 1, 1)]);
        assert_eq!(
            diff_image(image(1, 1, &expected), image(1, 1, &actual), 0)
                .unwrap()
                .len(),
            4
        );
    }

    #[test]
    fn zero_sized_images_are_handled() {
        let empty: [u8; 0] = [];
        let report = compare(image(0, 0, &empty), image(0, 0, &empty), 0).unwrap();
        assert_eq!(report.total_pixels, 0);
        assert_eq!(report.ratio, 0.0);
        assert_eq!(report.bounding_box, None);
        assert!(regions(image(0, 0, &empty), image(0, 0, &empty), 0, 4)
            .unwrap()
            .is_empty());
        assert!(diff_image(image(0, 0, &empty), image(0, 0, &empty), 0)
            .unwrap()
            .is_empty());
    }
}
