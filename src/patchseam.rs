//! Nine-patch stretch seam lint.
//!
//! A nine-patch marks its stretchable area with black pixels on the top and
//! left border rows: top marks are horizontal stretch columns, left marks are
//! vertical stretch rows. Marks are individual pixels, so they are grouped
//! into contiguous inclusive runs first. A clean drawable has exactly one
//! contiguous stretch region per axis; several regions, or a malformed run,
//! make the seam uneven and the stretched image visibly warps.
//!
//! Everything is `std` only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Group `values` into consecutive inclusive runs.
///
/// The input is treated as a set of marked pixels: it is sorted and
/// de-duplicated first, so callers may pass marks in scan order (or any
/// order) and always get canonical, ascending ranges.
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

/// Whether the stretch marks do not form one clean region.
///
/// Even means at most one run and every run is a real span (`first <= last`).
/// More than one run splits the stretch across separate regions; a reversed
/// run is not a span at all. An empty list has nothing uneven in it yet --
/// `analyze` reports the missing region separately.
pub fn uneven(runs: &[(u32, u32)]) -> bool {
    runs.len() > 1 || runs.iter().any(|&(first, last)| first > last)
}

/// One human-readable line per stretch region, in run order.
///
/// Ranges are inclusive, matching the nine-patch marker model: the text
/// mirrors the `(first, last)` pair exactly so it can be compared with the
/// marked border pixels.
pub fn locate(runs: &[(u32, u32)]) -> Vec<String> {
    locate_axis(runs, "horizontal")
}

/// [`locate`] for one axis: top-row marks are x, left-column marks are y.
pub fn locate_axis(runs: &[(u32, u32)], axis: &str) -> Vec<String> {
    let coordinate = if axis.starts_with('v') { "y" } else { "x" };
    runs.iter()
        .map(|&(first, last)| format!("stretch region at {coordinate} {first}..{last}"))
        .collect()
}

/// Lint the top and left marker rows of a nine-patch.
///
/// Issues are reported in axis order (horizontal, then vertical), and an
/// axis with no marks is a distinct finding from an axis with several
/// regions. When both axes are clean the result is the single ok line.
pub fn analyze(top_marks: &[u32], left_marks: &[u32]) -> Vec<String> {
    let mut issues = Vec::new();
    check_axis(&runs(top_marks), "horizontal", &mut issues);
    check_axis(&runs(left_marks), "vertical", &mut issues);
    if issues.is_empty() {
        issues.push("stretch regions look even".to_string());
    }
    issues
}

/// One-line status for a list of issues: a count, or `ok` when there are none.
pub fn summary(issues: &[String]) -> String {
    if issues.is_empty() {
        "ok".to_string()
    } else {
        format!("{} issue(s)", issues.len())
    }
}

/// Lint one axis: missing region first, then a region count above one.
fn check_axis(regions: &[(u32, u32)], axis: &str, out: &mut Vec<String>) {
    if regions.is_empty() {
        out.push(format!("no {axis} stretch region"));
    } else if uneven(regions) {
        // `uneven` only splits on several regions here: the runs came from
        // `runs`, which never produces a reversed range.
        out.push(format!(
            "uneven {axis} stretch ({} region(s))",
            regions.len()
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_contiguous() {
        assert_eq!(runs(&[4]), vec![(4, 4)]);
        assert_eq!(runs(&[4, 5, 6, 7]), vec![(4, 7)]);
        // Duplicates and out-of-order input collapse to the same canonical runs.
        assert_eq!(runs(&[7, 4, 5, 4]), vec![(4, 5), (7, 7)]);
    }

    #[test]
    fn runs_two_runs() {
        assert_eq!(runs(&[2, 3, 7, 8]), vec![(2, 3), (7, 8)]);
        // A gap of one unmarked pixel still separates the runs.
        assert_eq!(runs(&[2, 3, 5, 6]), vec![(2, 3), (5, 6)]);
    }

    #[test]
    fn uneven_true() {
        assert!(uneven(&[(4, 8), (12, 16)]));
        // A reversed range is not a span at all.
        assert!(uneven(&[(16, 4)]));
    }

    #[test]
    fn uneven_false() {
        assert!(!uneven(&[]));
        assert!(!uneven(&[(4, 16)]));
        assert!(!uneven(&[(4, 4)]));
    }

    #[test]
    fn locate_formatting() {
        assert_eq!(locate(&[(4, 16)]), vec!["stretch region at x 4..16"]);
        assert_eq!(
            locate(&[(4, 8), (12, 16)]),
            vec![
                "stretch region at x 4..8",
                "stretch region at x 12..16",
            ]
        );
    }

    #[test]
    fn locates_the_vertical_axis_as_y() {
        assert_eq!(
            locate_axis(&[(4, 8)], "vertical"),
            vec!["stretch region at y 4..8"]
        );
        assert_eq!(
            locate_axis(&[(4, 8)], "horizontal"),
            vec!["stretch region at x 4..8"]
        );
    }

    #[test]
    fn analyze_even() {
        assert_eq!(
            analyze(&[4, 5, 6, 7], &[2, 3]),
            vec!["stretch regions look even"]
        );
    }

    #[test]
    fn analyze_uneven_horizontal() {
        // Top marks form two regions, left marks are one clean region.
        let issues = analyze(&[4, 5, 12, 13], &[2, 3]);
        assert_eq!(issues, vec!["uneven horizontal stretch (2 region(s))"]);
    }

    #[test]
    fn analyze_missing_vertical() {
        let issues = analyze(&[4, 5], &[]);
        assert_eq!(issues, vec!["no vertical stretch region"]);
    }

    #[test]
    fn analyze_both_very_uneven() {
        let issues = analyze(&[1, 2, 10, 11, 20, 21], &[3, 4, 9, 10]);
        assert_eq!(
            issues,
            vec![
                "uneven horizontal stretch (3 region(s))",
                "uneven vertical stretch (2 region(s))",
            ]
        );
    }

    #[test]
    fn summary_with_issues() {
        let issues = vec![
            "no horizontal stretch region".to_string(),
            "uneven vertical stretch (2 region(s))".to_string(),
        ];
        assert_eq!(summary(&issues), "2 issue(s)");
    }

    #[test]
    fn summary_ok() {
        assert_eq!(summary(&[]), "ok");
    }

    #[test]
    fn empty_inputs() {
        assert!(runs(&[]).is_empty());
        assert!(!uneven(&[]));
        assert!(locate(&[]).is_empty());
        assert_eq!(
            analyze(&[], &[]),
            vec![
                "no horizontal stretch region",
                "no vertical stretch region",
            ]
        );
        assert_eq!(summary(&[]), "ok");
    }
}
