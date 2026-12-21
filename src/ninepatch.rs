//! Nine-patch editor: read the 1px marker border, map the nine regions and
//! check that an enlarged drawable keeps its content box.
//!
//! A nine-patch (`*.9.png`) reserves one transparent pixel of border on each
//! side. Black pixels in that border are markers, in image coordinates:
//!
//! | border side | meaning |
//! |---|---|
//! | top row | horizontal stretch segments |
//! | left column | vertical stretch segments |
//! | bottom row | horizontal content extent |
//! | right column | vertical content extent |
//!
//! Marker coordinates are shifted by the border: a black pixel at `x` on the
//! top row marks inner column `x - 1`. Stretch segments are stored as
//! inclusive ranges. The content box is `(left, top, right, bottom)` in
//! inner-image coordinates with an exclusive right/bottom edge, so it reads
//! like a Rust range and `left < right` / `top < bottom` are the natural
//! validity checks.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Stretch segments and content box read from a nine-patch border.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Regions {
    /// Stretchable columns as inclusive `(first, last)` inner-image ranges.
    pub stretch_x: Vec<(u32, u32)>,
    /// Stretchable rows as inclusive `(first, last)` inner-image ranges.
    pub stretch_y: Vec<(u32, u32)>,
    /// Content box `(left, top, right, bottom)` in inner-image coordinates.
    ///
    /// Right and bottom are exclusive. All zero when the border is unmarked.
    pub content: (u32, u32, u32, u32),
}

/// Group `values` into consecutive inclusive runs.
///
/// The input is treated as a set: it is sorted and de-duplicated first, so
/// callers may pass border pixels in scan order (or any order) and always get
/// canonical, ascending ranges.
pub fn runs(values: &[u32]) -> Vec<(u32, u32)> {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    sorted.dedup();

    let mut out: Vec<(u32, u32)> = Vec::new();
    for value in sorted {
        match out.last_mut() {
            // Extend the open run only when this value is exactly next to it.
            // `saturating_add` keeps a run ending at u32::MAX from overflowing.
            Some(last) if last.1.saturating_add(1) == value => last.1 = value,
            _ => out.push((value, value)),
        }
    }
    out
}

/// Read the marker border of a `width` x `height` nine-patch.
///
/// `black` lists black border pixels in image coordinates. Pixels off the
/// border are ignored, as are the four corners: a corner touches two edges at
/// once and `x - 1` would underflow there. An unmarked edge yields an empty
/// stretch list, and an unmarked content side stays zero.
pub fn parse_ninepatch(width: u32, height: u32, black: &[(u32, u32)]) -> Regions {
    // A nine-patch is at least 3x3: one border pixel per side plus one inner
    // pixel. Anything smaller has nowhere to put a marker offset.
    if width < 3 || height < 3 {
        return Regions::default();
    }

    let mut top = Vec::new();
    let mut left = Vec::new();
    let mut bottom = Vec::new();
    let mut right = Vec::new();

    for &(x, y) in black {
        if x >= width || y >= height {
            continue; // not part of this image
        }
        let on_top = y == 0;
        let on_bottom = y + 1 == height;
        let on_left = x == 0;
        let on_right = x + 1 == width;

        // See the doc comment: corners belong to no single edge.
        if (on_top || on_bottom) && (on_left || on_right) {
            continue;
        }

        if on_top {
            top.push(x);
        }
        if on_bottom {
            bottom.push(x);
        }
        if on_left {
            left.push(y);
        }
        if on_right {
            right.push(y);
        }
    }

    Regions {
        stretch_x: runs(&inner_offsets(&top)),
        stretch_y: runs(&inner_offsets(&left)),
        content: content_box(&bottom, &right),
    }
}

/// Render the inner image as ASCII rows.
///
/// One row per inner pixel row, one character per inner pixel column:
/// `C` for the content box, `S` for a column or row marked stretchable, and
/// `K` for the fixed corner and edge areas. The content box wins over `S` so
/// an editor can see where content sits inside the stretchable centre.
pub fn patch_map(width: u32, height: u32, regions: &Regions) -> Vec<String> {
    let inner_w = width.saturating_sub(2);
    let inner_h = height.saturating_sub(2);
    let (left, top, right, bottom) = regions.content;

    let mut rows = Vec::with_capacity(inner_h as usize);
    for y in 0..inner_h {
        let mut row = String::with_capacity(inner_w as usize);
        for x in 0..inner_w {
            let in_content = x >= left && x < right && y >= top && y < bottom;
            let stretchable = in_range(&regions.stretch_x, x) || in_range(&regions.stretch_y, y);
            row.push(if in_content {
                'C'
            } else if stretchable {
                'S'
            } else {
                'K'
            });
        }
        rows.push(row);
    }
    rows
}

/// Check that every region fits inside a `width` x `height` image.
///
/// Stretch ranges must be ordered and inside the inner image. The content box
/// must be non-empty, ordered `left < right` / `top < bottom`, and inside the
/// inner image as well. The error text is meant for the editor's status line.
pub fn validate(regions: &Regions, width: u32, height: u32) -> Result<(), String> {
    if width < 3 || height < 3 {
        return Err(format!(
            "image {width}x{height} has no inner area below the 1px border"
        ));
    }
    let inner_w = width - 2;
    let inner_h = height - 2;

    check_ranges(&regions.stretch_x, inner_w, "stretch_x")?;
    check_ranges(&regions.stretch_y, inner_h, "stretch_y")?;

    let (left, top, right, bottom) = regions.content;
    if left >= right {
        return Err(format!("content left {left} must be before right {right}"));
    }
    if top >= bottom {
        return Err(format!("content top {top} must be before bottom {bottom}"));
    }
    if right > inner_w || bottom > inner_h {
        return Err(format!(
            "content ({left}, {top}, {right}, {bottom}) exceeds inner image {inner_w}x{inner_h}"
        ));
    }
    Ok(())
}

/// Whether an enlarged copy keeps the original content insets.
///
/// Stretch segments may grow with the image, but the content box must stay
/// put or the drawable's padding changes and the corners were not preserved.
pub fn corner_preserved(original: &Regions, enlarged: &Regions) -> bool {
    original.content == enlarged.content
}

/// Shift border coordinates by the 1px border: marker `n` covers inner `n - 1`.
///
/// Only called with non-corner markers, so `n >= 1` and this cannot underflow.
fn inner_offsets(markers: &[u32]) -> Vec<u32> {
    markers.iter().map(|marker| marker - 1).collect()
}

/// Content box from the bottom-row and right-column markers.
///
/// A marker at `n` covers inner pixel `n - 1`, so the first marker is the
/// left/top edge and the last marker is the exclusive right/bottom edge. An
/// unmarked side leaves that axis empty at zero.
fn content_box(bottom: &[u32], right: &[u32]) -> (u32, u32, u32, u32) {
    let (left, right_edge) = match (bottom.iter().min(), bottom.iter().max()) {
        (Some(&first), Some(&last)) => (first - 1, last),
        _ => (0, 0),
    };
    let (top, bottom_edge) = match (right.iter().min(), right.iter().max()) {
        (Some(&first), Some(&last)) => (first - 1, last),
        _ => (0, 0),
    };
    (left, top, right_edge, bottom_edge)
}

/// Parse `WxH x,y x,y ...` marker input, as used by the editor's border field.
///
/// The first token is the image size; every other token is one black border
/// pixel in image coordinates. Returns `None` on a malformed token.
/// Image size plus the black border pixels.
pub type ParsedMarkers = (u32, u32, Vec<(u32, u32)>);

pub fn parse_markers(text: &str) -> Option<ParsedMarkers> {
    let mut parts = text.split_whitespace();
    let (width, height) = parts.next()?.split_once('x')?;
    let width: u32 = width.parse().ok()?;
    let height: u32 = height.parse().ok()?;
    let mut black = Vec::new();
    for part in parts {
        let (x, y) = part.split_once(',')?;
        black.push((x.parse().ok()?, y.parse().ok()?));
    }
    Some((width, height, black))
}

/// Whether `value` falls in any inclusive range.
fn in_range(ranges: &[(u32, u32)], value: u32) -> bool {
    ranges
        .iter()
        .any(|&(first, last)| value >= first && value <= last)
}

/// Shared bounds check for one stretch axis.
fn check_ranges(ranges: &[(u32, u32)], limit: u32, name: &str) -> Result<(), String> {
    for &(first, last) in ranges {
        if first > last {
            return Err(format!("{name} range ({first}, {last}) is reversed"));
        }
        if last >= limit {
            return Err(format!(
                "{name} range ({first}, {last}) exceeds inner size {limit}"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_one_run() {
        assert_eq!(runs(&[4]), vec![(4, 4)]);
        assert_eq!(runs(&[2, 3, 4]), vec![(2, 4)]);
    }

    #[test]
    fn runs_two_runs() {
        assert_eq!(runs(&[2, 3, 7, 8]), vec![(2, 3), (7, 8)]);
        // Duplicates and out-of-order input collapse to the same canonical runs.
        assert_eq!(runs(&[8, 2, 3, 2]), vec![(2, 3), (8, 8)]);
        assert!(runs(&[]).is_empty());
    }

    #[test]
    fn parse_top_stretch() {
        // Black at x = 2..=4 on the top row marks inner columns 1..=3.
        // The interior pixel is not a marker.
        let regions = parse_ninepatch(9, 9, &[(2, 0), (3, 0), (4, 0), (5, 5)]);
        assert_eq!(regions.stretch_x, vec![(1, 3)]);
        assert!(regions.stretch_y.is_empty());
        assert_eq!(regions.content, (0, 0, 0, 0));
    }

    #[test]
    fn parse_left_stretch() {
        // Black at y = 3..=4 on the left column marks inner rows 2..=3.
        let regions = parse_ninepatch(9, 9, &[(0, 3), (0, 4)]);
        assert_eq!(regions.stretch_y, vec![(2, 3)]);
        assert!(regions.stretch_x.is_empty());
    }

    #[test]
    fn parse_content() {
        // Bottom row x = 3..=4 covers inner x 2..=3 -> (2, _, 4, _).
        // Right column y = 2..=3 covers inner y 1..=2 -> (_, 1, _, 3).
        let regions = parse_ninepatch(9, 9, &[(3, 8), (4, 8), (8, 2), (8, 3)]);
        assert_eq!(regions.content, (2, 1, 4, 3));
        assert!(regions.stretch_x.is_empty());
        assert!(regions.stretch_y.is_empty());
    }

    #[test]
    fn parse_unmarked_border_is_empty() {
        assert_eq!(parse_ninepatch(9, 9, &[]), Regions::default());
        // Interior pixels and the ambiguous corner pixels are not markers.
        assert_eq!(parse_ninepatch(9, 9, &[(4, 4)]), Regions::default());
        assert_eq!(
            parse_ninepatch(9, 9, &[(0, 0), (8, 0), (0, 8), (8, 8)]),
            Regions::default()
        );
    }

    #[test]
    fn patch_map_marks_corners_stretch_and_content() {
        let regions = Regions {
            stretch_x: vec![(1, 3)],
            stretch_y: vec![(1, 3)],
            content: (1, 1, 4, 4),
        };
        // 7x7 image -> 5x5 inner map: fixed corners, stretch cross, content centre.
        assert_eq!(
            patch_map(7, 7, &regions),
            vec!["KSSSK", "SCCCS", "SCCCS", "SCCCS", "KSSSK"]
        );
    }

    #[test]
    fn validate_accepts_regions_inside_the_image() {
        let regions = Regions {
            stretch_x: vec![(1, 3)],
            stretch_y: vec![(0, 4)],
            content: (1, 1, 4, 4),
        };
        assert_eq!(validate(&regions, 7, 7), Ok(()));
    }

    #[test]
    fn validate_rejects_out_of_bounds_regions() {
        // Stretch range ending on the inner edge (inner width is 5).
        let stretch = Regions {
            stretch_x: vec![(0, 5)],
            ..Regions::default()
        };
        assert!(validate(&stretch, 7, 7).is_err());

        // Content box wider than the inner image.
        let content = Regions {
            content: (0, 0, 6, 4),
            ..Regions::default()
        };
        assert!(validate(&content, 7, 7).is_err());

        // An unmarked content box is empty, not a valid range.
        assert!(validate(&Regions::default(), 7, 7).is_err());

        // Too small to have an inner image at all.
        assert!(validate(&Regions::default(), 2, 9).is_err());
    }

    #[test]
    fn corner_preserved_when_content_insets_match() {
        let original = Regions {
            stretch_x: vec![(2, 3)],
            stretch_y: vec![(2, 3)],
            content: (2, 2, 6, 6),
        };
        // Enlarging only widens the stretch segments; padding stays put.
        let enlarged = Regions {
            stretch_x: vec![(2, 6)],
            stretch_y: vec![(2, 6)],
            content: (2, 2, 6, 6),
        };
        assert!(corner_preserved(&original, &enlarged));

        // A content box that moved means the corners were not preserved.
        let shifted = Regions {
            content: (3, 2, 7, 6),
            ..enlarged.clone()
        };
        assert!(!corner_preserved(&original, &shifted));
    }

    #[test]
    fn parses_marker_input() {
        assert_eq!(
            parse_markers("9x9 2,0 3,0 0,3"),
            Some((9, 9, vec![(2, 0), (3, 0), (0, 3)]))
        );
        assert_eq!(parse_markers("9x9"), Some((9, 9, Vec::new())));
        assert_eq!(parse_markers(""), None);
        assert_eq!(parse_markers("9 2,0"), None);
        assert_eq!(parse_markers("9x9 2"), None);
        assert_eq!(parse_markers("9x9 a,b"), None);
        assert_eq!(parse_markers("9x9 2,0 3"), None);
    }
}
