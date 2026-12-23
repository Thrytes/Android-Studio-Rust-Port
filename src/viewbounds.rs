//! Inspect view bounds for one selected live view (RS-276).
//!
//! The layout inspector receives a view's measured rectangle in whichever
//! syntax the source tool printed: uiautomator dumps use `[l,t][r,b]`,
//! `dumpsys` window frames use `(l, t - r, b)`, and adb helpers often pass a
//! bare `l,t,r,b` list. This module normalises all three into one [`Bounds`]
//! and derives the size, centre, dp dimensions and clipping the inspector
//! panel shows.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// A measured view rectangle in pixels.
///
/// Android reports bounds as left/top/right/bottom edges, with right and
/// bottom exclusive. Fields are kept exactly as reported, even when inverted
/// (`right < left`); the measuring helpers clamp instead of panicking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Parse a bounds string in any of the supported formats.
///
/// `[0,0][1080,2400]`, `(0, 0 - 1080, 2400)` and `0,0,1080,2400` all produce
/// the same rectangle; whitespace is ignored. Exactly four integers must be
/// present and each must fit in an `i32`, otherwise `None` is returned so the
/// caller can show the raw text instead of a wrong size.
pub fn parse(text: &str) -> Option<Bounds> {
    let [left, top, right, bottom] = numbers(text)?;
    Some(Bounds {
        left,
        top,
        right,
        bottom,
    })
}

/// Horizontal span in pixels, clamped at zero for inverted bounds.
///
/// `saturating_sub` keeps an extreme report (`i32::MIN` to `i32::MAX`) from
/// overflowing; the `max(0)` turns an inverted span into zero.
pub fn width(bounds: &Bounds) -> i32 {
    bounds.right.saturating_sub(bounds.left).max(0)
}

/// Vertical span in pixels, clamped at zero for inverted bounds.
pub fn height(bounds: &Bounds) -> i32 {
    bounds.bottom.saturating_sub(bounds.top).max(0)
}

/// Middle of the measured area, in pixels.
///
/// An inverted rectangle has no span, so its centre sits on the origin edge.
pub fn center(bounds: &Bounds) -> (i32, i32) {
    (
        bounds.left.saturating_add(width(bounds) / 2),
        bounds.top.saturating_add(height(bounds) / 2),
    )
}

/// The rectangle in dp as `(x, y, width, height)`, rounded to one decimal.
///
/// A density that is zero, negative or not finite is not a real display; it
/// falls back to 1x so the result stays finite and never flips sign.
pub fn dp(bounds: &Bounds, density: f32) -> (f32, f32, f32, f32) {
    let density = if density.is_finite() && density > 0.0 {
        density
    } else {
        1.0
    };
    (
        round1(bounds.left as f32 / density),
        round1(bounds.top as f32 / density),
        round1(width(bounds) as f32 / density),
        round1(height(bounds) as f32 / density),
    )
}

/// Whether the two rectangles share at least one pixel.
///
/// Edges are compared strictly, matching Android's `Rect.intersects`: a
/// rectangle that only touches another's edge shares no area, and an inverted
/// rectangle is empty and therefore never intersects.
pub fn intersects(a: &Bounds, b: &Bounds) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// One-line label for the inspector, e.g. `1080x2400 at (0,0)`.
pub fn describe(bounds: &Bounds) -> String {
    format!(
        "{}x{} at ({},{})",
        width(bounds),
        height(bounds),
        bounds.left,
        bounds.top
    )
}

/// `bounds` intersected with `parent`, always inside the parent.
///
/// A view can report a rectangle larger than the window it lives in, so each
/// edge is clamped to the parent. When the result has no area (no overlap at
/// all, or only a shared edge) it collapses to an empty rectangle at the
/// parent's origin, so the caller never sees a rectangle outside the parent.
pub fn clipped(bounds: &Bounds, parent: &Bounds) -> Bounds {
    let left = bounds.left.max(parent.left);
    let top = bounds.top.max(parent.top);
    let right = bounds.right.min(parent.right);
    let bottom = bounds.bottom.min(parent.bottom);
    if right <= left || bottom <= top {
        return Bounds {
            left: parent.left,
            top: parent.top,
            right: parent.left,
            bottom: parent.top,
        };
    }
    Bounds {
        left,
        top,
        right,
        bottom,
    }
}

/// Fraction of `bounds` that is visible inside `parent`, in `0.0..=1.0`.
///
/// Zero for an empty or inverted rectangle, so a fully clipped view never
/// reports a NaN or a negative share.
pub fn visible_fraction(bounds: &Bounds, parent: &Bounds) -> f32 {
    let area = width(bounds) as i64 * height(bounds) as i64;
    if area <= 0 {
        return 0.0;
    }
    let visible = clipped(bounds, parent);
    let seen = width(&visible) as i64 * height(&visible) as i64;
    (seen as f32 / area as f32).clamp(0.0, 1.0)
}

/// Distance from each parent edge to `bounds` as `(left, top, right, bottom)`.
///
/// A view outside its parent reports the overshoot as a negative inset, and
/// saturating subtraction keeps extreme reports finite.
pub fn insets(bounds: &Bounds, parent: &Bounds) -> (i32, i32, i32, i32) {
    (
        bounds.left.saturating_sub(parent.left),
        bounds.top.saturating_sub(parent.top),
        parent.right.saturating_sub(bounds.right),
        parent.bottom.saturating_sub(bounds.bottom),
    )
}

/// Convert a dp rectangle `(x, y, width, height)` back to pixels.
///
/// The inverse of [`dp`] for display purposes; a nonsensical density falls
/// back to 1x exactly as it does there.
pub fn to_px(x: f32, y: f32, width: f32, height: f32, density: f32) -> Bounds {
    let density = if density.is_finite() && density > 0.0 {
        density
    } else {
        1.0
    };
    let px = |value: f32| (value * density).round() as i32;
    Bounds {
        left: px(x),
        top: px(y),
        right: px(x).saturating_add(px(width)),
        bottom: px(y).saturating_add(px(height)),
    }
}

/// Exactly four integers in `text`, in order.
///
/// Brackets, parentheses and commas are only separators, so one scanner
/// covers all three formats. A dash is ambiguous: a minus sign in
/// `[-10,...]` but a range separator in `(0, 0 - 1080, 2400)`. It counts as a
/// sign only when a digit follows and it starts a number; otherwise it is
/// skipped as a separator.
fn numbers(text: &str) -> Option<[i32; 4]> {
    let bytes = text.as_bytes();
    let mut found = [0; 4];
    let mut count = 0;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte == b'-' && !starts_number(bytes, at) {
            at += 1;
        } else if byte.is_ascii_digit() || byte == b'-' {
            let (value, next) = number(text, at)?;
            // A fifth number means this is not one rectangle.
            if count == found.len() {
                return None;
            }
            found[count] = value;
            count += 1;
            at = next;
        } else if matches!(
            byte,
            b' ' | b'\t' | b'\r' | b'\n' | b'[' | b']' | b'(' | b')' | b','
        ) {
            at += 1;
        } else {
            return None;
        }
    }
    if count == 4 {
        Some(found)
    } else {
        None
    }
}

/// Whether the dash at `at` opens a signed number rather than separating two.
fn starts_number(bytes: &[u8], at: usize) -> bool {
    let digit_follows = bytes.get(at + 1).is_some_and(|byte| byte.is_ascii_digit());
    let opens_number = match bytes[..at]
        .iter()
        .rev()
        .find(|byte| !byte.is_ascii_whitespace())
    {
        None => true,
        Some(byte) => matches!(*byte, b'[' | b'(' | b','),
    };
    digit_follows && opens_number
}

/// Read the signed integer at `at` and return it with the index after it.
fn number(text: &str, at: usize) -> Option<(i32, usize)> {
    let bytes = text.as_bytes();
    let mut end = at;
    if bytes.get(end) == Some(&b'-') {
        end += 1;
    }
    let digits_start = end;
    while bytes.get(end).is_some_and(|byte| byte.is_ascii_digit()) {
        end += 1;
    }
    if end == digits_start {
        return None;
    }
    // Parsing the slice (rather than accumulating) makes overflow a clean
    // `None` instead of a wrap-around.
    let value = text[at..end].parse().ok()?;
    Some((value, end))
}

/// Round to one decimal place for display.
fn round1(value: f32) -> f32 {
    (value * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(left: i32, top: i32, right: i32, bottom: i32) -> Bounds {
        Bounds {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn parse_accepts_uiautomator_brackets() {
        assert_eq!(parse("[0,0][1080,2400]"), Some(bounds(0, 0, 1080, 2400)));
        assert_eq!(parse(" [10, 20] [30, 40] "), Some(bounds(10, 20, 30, 40)));
        assert_eq!(
            parse("[-10,-20][1080,2400]"),
            Some(bounds(-10, -20, 1080, 2400))
        );
    }

    #[test]
    fn parse_accepts_dumpsys_parens() {
        assert_eq!(parse("(0, 0 - 1080, 2400)"), Some(bounds(0, 0, 1080, 2400)));
        assert_eq!(parse("(0,0-1080,2400)"), Some(bounds(0, 0, 1080, 2400)));
        // Negative coordinates keep their sign; the range dash is skipped.
        assert_eq!(
            parse("(-10, -20 - 1070, 2380)"),
            Some(bounds(-10, -20, 1070, 2380))
        );
    }

    #[test]
    fn parse_accepts_bare_comma_list() {
        assert_eq!(parse("0,0,1080,2400"), Some(bounds(0, 0, 1080, 2400)));
        assert_eq!(
            parse(" 0 , 0 , 1080 , 2400 "),
            Some(bounds(0, 0, 1080, 2400))
        );
    }

    #[test]
    fn parse_rejects_invalid_text() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("[0,0][1080]"), None);
        assert_eq!(parse("[0,0][1080,abc]"), None);
        assert_eq!(parse("(0, 0 - 1080)"), None);
        assert_eq!(parse("0,0,1080,2400,5"), None);
        assert_eq!(parse("99999999999,0,1,2"), None);
    }

    #[test]
    fn width_and_height_measure_the_span() {
        let b = bounds(10, 20, 110, 220);
        assert_eq!(width(&b), 100);
        assert_eq!(height(&b), 200);
    }

    #[test]
    fn inverted_bounds_clamp_to_zero() {
        let b = bounds(100, 200, 10, 20);
        assert_eq!(width(&b), 0);
        assert_eq!(height(&b), 0);
        // Extreme values saturate instead of overflowing.
        let extreme = bounds(i32::MIN, i32::MIN, i32::MAX, i32::MAX);
        assert_eq!(width(&extreme), i32::MAX);
        assert_eq!(height(&extreme), i32::MAX);
    }

    #[test]
    fn center_is_the_middle_of_the_measured_area() {
        assert_eq!(center(&bounds(0, 0, 1080, 2400)), (540, 1200));
        assert_eq!(center(&bounds(10, 20, 20, 40)), (15, 30));
        // An inverted rectangle has no span, so it centres on its origin.
        assert_eq!(center(&bounds(100, 200, 10, 20)), (100, 200));
    }

    #[test]
    fn dp_divides_by_density_and_rounds_to_one_decimal() {
        // 420 dpi is density 2.625: 1080 px -> 411.4 dp, 2400 px -> 914.3 dp.
        assert_eq!(
            dp(&bounds(0, 0, 1080, 2400), 2.625),
            (0.0, 0.0, 411.4, 914.3)
        );
        assert_eq!(dp(&bounds(10, 20, 30, 60), 2.0), (5.0, 10.0, 10.0, 20.0));
        // 100 / 3 rounds to one decimal instead of trailing digits.
        assert_eq!(dp(&bounds(0, 0, 100, 100), 3.0), (0.0, 0.0, 33.3, 33.3));
        // A nonsensical density falls back to 1x instead of dividing by zero.
        assert_eq!(dp(&bounds(1, 2, 3, 4), 0.0), (1.0, 2.0, 2.0, 2.0));
    }

    #[test]
    fn intersects_detects_overlap() {
        let a = bounds(0, 0, 100, 100);
        assert!(intersects(&a, &bounds(50, 50, 150, 150)));
        assert!(intersects(&a, &bounds(0, 0, 100, 100)));
        assert!(intersects(&a, &bounds(-50, -50, 10, 10)));
    }

    #[test]
    fn intersects_rejects_disjoint_and_touching_rectangles() {
        let a = bounds(0, 0, 100, 100);
        // A shared edge has no area.
        assert!(!intersects(&a, &bounds(100, 0, 200, 100)));
        assert!(!intersects(&a, &bounds(200, 200, 300, 300)));
        // An empty rectangle never overlaps anything.
        assert!(!intersects(&a, &bounds(0, 0, 0, 0)));
    }

    #[test]
    fn describe_reports_size_and_origin() {
        assert_eq!(describe(&bounds(0, 0, 1080, 2400)), "1080x2400 at (0,0)");
        assert_eq!(describe(&bounds(-5, 10, 95, 60)), "100x50 at (-5,10)");
    }

    #[test]
    fn clipped_intersects_with_the_parent() {
        let parent = bounds(0, 0, 100, 200);
        assert_eq!(
            clipped(&bounds(10, 20, 120, 240), &parent),
            bounds(10, 20, 100, 200)
        );
        assert_eq!(
            clipped(&bounds(10, 20, 30, 40), &parent),
            bounds(10, 20, 30, 40)
        );
    }

    #[test]
    fn clipped_collapses_empty_overlap_to_parent_origin() {
        let parent = bounds(0, 0, 100, 200);
        assert_eq!(
            clipped(&bounds(300, 300, 400, 400), &parent),
            bounds(0, 0, 0, 0)
        );
        // Touching the parent edge is still an empty intersection.
        assert_eq!(
            clipped(&bounds(100, 0, 200, 100), &parent),
            bounds(0, 0, 0, 0)
        );
    }

    #[test]
    fn visible_fraction_measures_the_clipped_share() {
        let parent = bounds(0, 0, 100, 100);
        assert_eq!(visible_fraction(&bounds(10, 10, 20, 20), &parent), 1.0);
        // Half of the view is outside the parent.
        assert_eq!(visible_fraction(&bounds(50, 0, 150, 100), &parent), 0.5);
        // Completely outside, and an empty view, are zero.
        assert_eq!(visible_fraction(&bounds(200, 200, 300, 300), &parent), 0.0);
        assert_eq!(visible_fraction(&bounds(10, 10, 10, 10), &parent), 0.0);
    }

    #[test]
    fn insets_measure_each_edge() {
        let parent = bounds(0, 0, 100, 200);
        assert_eq!(insets(&bounds(10, 20, 90, 180), &parent), (10, 20, 10, 20));
        assert_eq!(insets(&parent, &parent), (0, 0, 0, 0));
        // Outside the parent reports the overshoot as negative.
        assert_eq!(
            insets(&bounds(-5, 10, 110, 190), &parent),
            (-5, 10, -10, 10)
        );
    }

    #[test]
    fn dp_round_trips_through_pixels() {
        let original = bounds(0, 10, 108, 240);
        let (x, y, width, height) = dp(&original, 2.0);
        assert_eq!(to_px(x, y, width, height, 2.0), original);
        // A nonsensical density behaves like 1x.
        assert_eq!(to_px(1.0, 2.0, 3.0, 4.0, 0.0), bounds(1, 2, 4, 6));
    }
}
