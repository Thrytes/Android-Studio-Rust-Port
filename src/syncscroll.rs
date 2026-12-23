//! Synchronised scrolling for the two sides of a diff pane.
//!
//! The sides of a diff rarely have the same length: an insertion on one side
//! leaves the other side with fewer lines. Scrolling both panes by the same
//! offset would drift apart, so equal line runs are located first and used as
//! anchors. A scroll offset between two anchors is interpolated, which keeps
//! corresponding hunks next to each other while the panes scroll.
//!
//! All line offsets are 0-based indexes into the line slices.

/// Table cells allowed before [`align`] falls back to the greedy matcher.
///
/// The LCS table is one `u32` per cell, so this cap is roughly 32 MiB. Normal
/// diff panes stay far below it, and a pathological pair of huge files still
/// gets anchors instead of an allocation failure.
const MAX_TABLE_CELLS: usize = 8 * 1024 * 1024;

/// One pair of 0-based line anchors, one per side of the diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Align {
    pub left: usize,
    pub right: usize,
}

/// Anchor the start of every equal line run between `left` and `right`.
///
/// Only the first line of a run becomes an anchor: the remaining lines of the
/// run map one-to-one by offset, so extra anchors would add nothing. The
/// result is sorted because the matching pairs are found in increasing order.
pub fn align(left: &[String], right: &[String]) -> Vec<Align> {
    let mut anchors = Vec::new();
    let mut previous: Option<(usize, usize)> = None;

    for (l, r) in matching_pairs(left, right) {
        // A pair continues the run only when both sides advanced by one.
        let continues = matches!(previous, Some((pl, pr)) if pl + 1 == l && pr + 1 == r);
        if !continues {
            anchors.push(Align { left: l, right: r });
        }
        previous = Some((l, r));
    }
    anchors
}

/// Map a line offset from one side to the other side of the diff.
///
/// The offset is clamped to the first and last anchor, and between two anchors
/// it is linearly interpolated. Without any anchor there is no correspondence
/// to use, so the offset is returned unchanged.
pub fn map_scroll(alignment: &[Align], from: usize, from_is_left: bool) -> usize {
    let Some(first) = alignment.first() else {
        return from;
    };

    // Read anchors in (from side, to side) order. Anchors from `align`
    // increase on both sides, so this mapping is monotonic.
    let pair = |anchor: &Align| {
        if from_is_left {
            (anchor.left, anchor.right)
        } else {
            (anchor.right, anchor.left)
        }
    };

    let (first_from, first_to) = pair(first);
    if from <= first_from {
        return first_to;
    }

    for window in alignment.windows(2) {
        let (a_from, a_to) = pair(&window[0]);
        let (b_from, b_to) = pair(&window[1]);
        if from <= b_from {
            let span = b_from - a_from;
            if span == 0 {
                return b_to;
            }
            // Interpolate in u128 so a huge offset cannot overflow the
            // multiply. Integer division floors, keeping the result inside
            // the anchor pair.
            let offset = from - a_from;
            let distance = (b_to.abs_diff(a_to) as u128 * offset as u128 / span as u128) as usize;
            return if b_to >= a_to {
                a_to + distance
            } else {
                a_to - distance
            };
        }
    }

    // Past the last anchor: clamp to its mapped line.
    pair(alignment.last().expect("checked non-empty")).1
}

/// Lines visible in a pane starting at `top` with `height` rows.
///
/// Both bounds are clamped, so a stale scroll offset cannot panic after the
/// document shrinks or the pane is resized.
pub fn visible(lines: &[String], top: usize, height: usize) -> Vec<&String> {
    let start = top.min(lines.len());
    let end = start.saturating_add(height).min(lines.len());
    lines[start..end].iter().collect()
}

/// Map a whole window `[top, top + height)` to the other side.
///
/// Both ends are mapped through [`map_scroll`] and returned in order, so a
/// pane with more lines on one side still yields a valid `(start, end)` range.
pub fn map_window(
    alignment: &[Align],
    top: usize,
    height: usize,
    from_is_left: bool,
) -> (usize, usize) {
    let start = map_scroll(alignment, top, from_is_left);
    let end = map_scroll(alignment, top.saturating_add(height), from_is_left);
    if start <= end {
        (start, end)
    } else {
        (end, start)
    }
}

/// The first anchor at or after `from` on its side, else the last anchor.
pub fn nearest_anchor(alignment: &[Align], from: usize, from_is_left: bool) -> Option<Align> {
    let position = |anchor: &Align| {
        if from_is_left {
            anchor.left
        } else {
            anchor.right
        }
    };
    alignment
        .iter()
        .find(|anchor| position(anchor) >= from)
        .or_else(|| alignment.last())
        .copied()
}

/// The window each pane shows for the same scroll position.
///
/// The left pane starts at `top`; the right pane shows the mapped window, so
/// corresponding hunks stay next to each other even when the sides have
/// different lengths.
pub fn aligned_visible<'a>(
    left: &'a [String],
    right: &'a [String],
    alignment: &[Align],
    top: usize,
    height: usize,
) -> (Vec<&'a String>, Vec<&'a String>) {
    let (right_top, right_bottom) = map_window(alignment, top, height, true);
    (
        visible(left, top, height),
        visible(
            right,
            right_top,
            right_bottom.saturating_sub(right_top).max(height),
        ),
    )
}

/// One-line description of the alignment, e.g. `3 aligned hunk(s)`.
pub fn summary(alignment: &[Align]) -> String {
    format!("{} aligned hunk(s)", alignment.len())
}

/// Matched line pairs, choosing the matcher by input size.
///
/// The exact LCS table is quadratic in memory, so oversized inputs use the
/// greedy matcher rather than risking an allocation failure in the editor.
fn matching_pairs(left: &[String], right: &[String]) -> Vec<(usize, usize)> {
    match left.len().checked_mul(right.len()) {
        Some(cells) if cells <= MAX_TABLE_CELLS => lcs_pairs(left, right),
        _ => greedy_pairs(left, right),
    }
}

/// Longest common subsequence as matched index pairs.
///
/// The table stores the LCS length of every suffix, filled backwards so each
/// cell can read its right and below neighbours. The forward walk then follows
/// the same choices, preferring the left side on ties for determinism.
fn lcs_pairs(left: &[String], right: &[String]) -> Vec<(usize, usize)> {
    let width = right.len() + 1;
    let mut table = vec![0u32; (left.len() + 1) * width];

    for i in (0..left.len()).rev() {
        for j in (0..right.len()).rev() {
            table[i * width + j] = if left[i] == right[j] {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }

    let mut pairs = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < left.len() && j < right.len() {
        if left[i] == right[j] {
            pairs.push((i, j));
            i += 1;
            j += 1;
        } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

/// Greedy line matching for inputs too large for the LCS table.
///
/// Each left line is matched against the next equal right line, never looking
/// back. That is not always the longest matching, but it needs no table and
/// keeps the anchors monotonic.
fn greedy_pairs(left: &[String], right: &[String]) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    let mut next = 0;
    for (i, line) in left.iter().enumerate() {
        if let Some(offset) = right[next..].iter().position(|other| other == line) {
            pairs.push((i, next + offset));
            next += offset + 1;
        }
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn align_keeps_one_anchor_per_equal_run() {
        let left = lines("a\nb\nc\nd");
        let right = lines("a\nx\nc\nd");
        assert_eq!(
            align(&left, &right),
            vec![Align { left: 0, right: 0 }, Align { left: 2, right: 2 }]
        );
    }

    #[test]
    fn align_groups_consecutive_matches() {
        let left = lines("a\nb\nc");
        let right = lines("a\nx\ny\nb\nc");
        assert_eq!(
            align(&left, &right),
            vec![Align { left: 0, right: 0 }, Align { left: 1, right: 3 }]
        );
    }

    #[test]
    fn align_without_common_lines_is_empty() {
        assert!(align(&lines("a\nb"), &lines("c\nd")).is_empty());
    }

    #[test]
    fn map_left_to_right() {
        let alignment = [
            Align { left: 0, right: 0 },
            Align {
                left: 10,
                right: 20,
            },
        ];
        assert_eq!(map_scroll(&alignment, 10, true), 20);
    }

    #[test]
    fn map_right_to_left() {
        let alignment = [
            Align { left: 0, right: 0 },
            Align {
                left: 10,
                right: 20,
            },
        ];
        assert_eq!(map_scroll(&alignment, 20, false), 10);
    }

    #[test]
    fn map_between_anchors_interpolates() {
        let alignment = [
            Align { left: 0, right: 0 },
            Align {
                left: 10,
                right: 20,
            },
        ];
        assert_eq!(map_scroll(&alignment, 5, true), 10);
        assert_eq!(map_scroll(&alignment, 5, false), 2);
        // A non-multiple offset floors instead of overshooting.
        assert_eq!(map_scroll(&alignment, 3, true), 6);
    }

    #[test]
    fn map_clamps_outside_the_anchors() {
        let alignment = [
            Align { left: 5, right: 7 },
            Align {
                left: 10,
                right: 20,
            },
        ];
        assert_eq!(map_scroll(&alignment, 0, true), 7);
        assert_eq!(map_scroll(&alignment, 99, true), 20);
        assert_eq!(map_scroll(&alignment, 99, false), 10);
    }

    #[test]
    fn visible_returns_the_window() {
        let data = lines("a\nb\nc\nd\ne");
        assert_eq!(visible(&data, 1, 2), vec![&data[1], &data[2]]);
    }

    #[test]
    fn visible_clamps_at_the_end() {
        let data = lines("a\nb\nc");
        assert_eq!(visible(&data, 2, 10), vec![&data[2]]);
        assert!(visible(&data, 10, 5).is_empty());
        assert!(visible(&data, 0, 0).is_empty());
    }

    #[test]
    fn summary_counts_anchors() {
        let alignment = [
            Align { left: 0, right: 0 },
            Align { left: 2, right: 3 },
            Align { left: 5, right: 5 },
        ];
        assert_eq!(summary(&alignment), "3 aligned hunk(s)");
    }

    #[test]
    fn empty_inputs() {
        assert!(align(&[], &[]).is_empty());
        assert_eq!(summary(&[]), "0 aligned hunk(s)");
        assert!(visible(&[], 0, 10).is_empty());
        assert_eq!(map_scroll(&[], 7, true), 7);
    }

    #[test]
    fn map_window_maps_both_ends() {
        let alignment = [
            Align { left: 0, right: 0 },
            Align {
                left: 10,
                right: 20,
            },
        ];
        assert_eq!(map_window(&alignment, 5, 2, true), (10, 14));
    }

    #[test]
    fn map_window_from_the_right_side() {
        let alignment = [
            Align { left: 0, right: 0 },
            Align {
                left: 10,
                right: 20,
            },
        ];
        assert_eq!(map_window(&alignment, 10, 2, false), (5, 6));
    }

    #[test]
    fn map_window_clamps_past_the_anchors() {
        let alignment = [
            Align { left: 0, right: 0 },
            Align {
                left: 10,
                right: 20,
            },
        ];
        assert_eq!(map_window(&alignment, 99, 5, true), (20, 20));
        assert_eq!(map_window(&[], 7, 3, true), (7, 10));
    }

    #[test]
    fn nearest_anchor_prefers_the_next() {
        let alignment = [
            Align { left: 0, right: 0 },
            Align { left: 5, right: 7 },
            Align {
                left: 10,
                right: 20,
            },
        ];
        assert_eq!(
            nearest_anchor(&alignment, 6, true),
            Some(Align {
                left: 10,
                right: 20
            })
        );
        assert_eq!(
            nearest_anchor(&alignment, 5, true),
            Some(Align { left: 5, right: 7 })
        );
        assert_eq!(
            nearest_anchor(&alignment, 8, false),
            Some(Align {
                left: 10,
                right: 20
            })
        );
    }

    #[test]
    fn nearest_anchor_past_the_end_is_the_last() {
        let alignment = [Align { left: 0, right: 0 }, Align { left: 5, right: 7 }];
        assert_eq!(
            nearest_anchor(&alignment, 99, true),
            Some(Align { left: 5, right: 7 })
        );
        assert_eq!(nearest_anchor(&[], 0, true), None);
    }

    #[test]
    fn aligned_visible_pairs_the_panes() {
        let left = lines("a\nb\nc\nd\ne");
        let right = lines("a\nb\nX\nc\nd\ne");
        let alignment = align(&left, &right);
        let (left_window, right_window) = aligned_visible(&left, &right, &alignment, 2, 2);
        assert_eq!(left_window, vec![&left[2], &left[3]]);
        // The extra right line shifts the same content down by one.
        assert_eq!(right_window, vec![&right[3], &right[4]]);
    }
}
