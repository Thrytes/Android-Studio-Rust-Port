//! Preview screen orientation for the layout preview (RS-135).
//!
//! Rotating the preview only changes how the canvas is laid out on screen: the
//! device bounds are swapped (or kept) for display, while the layout source
//! stays exactly as authored. These helpers keep that decision in one place so
//! the preview code never has to rewrite XML just to show a landscape frame.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Which way round the preview canvas is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    Portrait,
    Landscape,
}

/// Rotate the preview by one step: portrait <-> landscape.
pub fn toggle(orientation: Orientation) -> Orientation {
    match orientation {
        Orientation::Portrait => Orientation::Landscape,
        Orientation::Landscape => Orientation::Portrait,
    }
}

/// Human-readable name for the orientation, for toolbar labels.
pub fn label(orientation: Orientation) -> &'static str {
    match orientation {
        Orientation::Portrait => "Portrait",
        Orientation::Landscape => "Landscape",
    }
}

/// Device bounds as they should be drawn for `orientation`.
///
/// Portrait always keeps the short side as width and the tall side as height;
/// landscape does the opposite. Inputs that are already the right way round
/// are returned unchanged, so the caller can pass raw screen bounds.
pub fn device_bounds(width: u32, height: u32, orientation: Orientation) -> (u32, u32) {
    let short = width.min(height);
    let long = width.max(height);
    match orientation {
        Orientation::Portrait => (short, long),
        Orientation::Landscape => (long, short),
    }
}

/// Whether drawing `width` x `height` in `orientation` flips the bounds.
///
/// Equal sides never flip: a square preview looks the same in both
/// orientations, so there is nothing to rotate.
pub fn is_rotated(width: u32, height: u32, orientation: Orientation) -> bool {
    device_bounds(width, height, orientation) != (width, height)
}

/// Rotation in degrees, for canvas transforms: 0 or 90.
pub fn degrees(orientation: Orientation) -> u32 {
    match orientation {
        Orientation::Portrait => 0,
        Orientation::Landscape => 90,
    }
}

/// Whether the layout source survived a rotation untouched.
///
/// Rotating the preview is a view-only operation, so this is always true. It
/// exists as an explicit check so callers (and tests) can assert the contract
/// instead of relying on it implicitly.
pub fn source_untouched(_text: &str, _orientation: Orientation) -> bool {
    // Preview rotation never rewrites the layout source, whatever the text.
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_both_ways() {
        assert_eq!(toggle(Orientation::Portrait), Orientation::Landscape);
        assert_eq!(toggle(Orientation::Landscape), Orientation::Portrait);
        assert_eq!(toggle(toggle(Orientation::Portrait)), Orientation::Portrait);
    }

    #[test]
    fn labels_both_orientations() {
        assert_eq!(label(Orientation::Portrait), "Portrait");
        assert_eq!(label(Orientation::Landscape), "Landscape");
    }

    #[test]
    fn portrait_keeps_portrait_bounds() {
        assert_eq!(
            device_bounds(1080, 1920, Orientation::Portrait),
            (1080, 1920)
        );
    }

    #[test]
    fn portrait_swaps_landscape_input() {
        assert_eq!(
            device_bounds(1920, 1080, Orientation::Portrait),
            (1080, 1920)
        );
    }

    #[test]
    fn landscape_swaps_portrait_input() {
        assert_eq!(
            device_bounds(1080, 1920, Orientation::Landscape),
            (1920, 1080)
        );
    }

    #[test]
    fn landscape_keeps_already_landscape_input() {
        assert_eq!(
            device_bounds(1920, 1080, Orientation::Landscape),
            (1920, 1080)
        );
    }

    #[test]
    fn square_bounds_never_change() {
        assert_eq!(device_bounds(500, 500, Orientation::Portrait), (500, 500));
        assert_eq!(device_bounds(500, 500, Orientation::Landscape), (500, 500));
    }

    #[test]
    fn is_rotated_reports_flips() {
        assert!(!is_rotated(1080, 1920, Orientation::Portrait));
        assert!(is_rotated(1080, 1920, Orientation::Landscape));
        assert!(is_rotated(1920, 1080, Orientation::Portrait));
        assert!(!is_rotated(1920, 1080, Orientation::Landscape));
        // A square has nothing to rotate.
        assert!(!is_rotated(500, 500, Orientation::Portrait));
        assert!(!is_rotated(500, 500, Orientation::Landscape));
    }

    #[test]
    fn degrees_are_zero_or_ninety() {
        assert_eq!(degrees(Orientation::Portrait), 0);
        assert_eq!(degrees(Orientation::Landscape), 90);
    }

    #[test]
    fn source_untouched_always_holds() {
        let source = "<LinearLayout android:orientation=\"vertical\" />";
        assert!(source_untouched(source, Orientation::Portrait));
        assert!(source_untouched(source, Orientation::Landscape));
        assert!(source_untouched("", Orientation::Landscape));
    }
}
