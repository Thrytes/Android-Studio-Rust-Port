//! UTF-8 boundary-safe slicing for byte-budgeted editor and log views.
//!
//! The editor and log views cap text by bytes, but `&str` slicing must land on
//! char boundaries. These helpers clamp an arbitrary byte index to the nearest
//! boundary and provide the two truncation policies used by those views.
//! Everything is std only and never panics on out-of-range indexes.

/// Largest char boundary at or before `byte_index`, clamped to `text.len()`.
pub fn floor_boundary(text: &str, byte_index: usize) -> usize {
    let mut index = byte_index.min(text.len());
    // A char is at most four bytes, so walking back is bounded. It also avoids
    // allocating or re-encoding the text just to find a boundary.
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// Smallest char boundary at or after `byte_index`, clamped to `text.len()`.
pub fn ceil_boundary(text: &str, byte_index: usize) -> usize {
    let mut index = byte_index.min(text.len());
    while index < text.len() && !text.is_char_boundary(index) {
        index += 1;
    }
    index
}

/// Prefix of `text` of at most `max_bytes`, ending on a char boundary.
pub fn truncate(text: &str, max_bytes: usize) -> &str {
    // Clamping inside `floor_boundary` handles budgets past the end, and a
    // zero budget naturally yields the empty prefix.
    &text[..floor_boundary(text, max_bytes)]
}

/// Shorten `text` to at most `max_chars` characters, appending `…` if cut.
///
/// The ellipsis counts toward the limit. `max_chars` 0 yields an empty string
/// and 1 yields just the ellipsis.
pub fn ellipsize(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    // Reserve one character for the ellipsis so the result never exceeds the
    // caller's budget.
    let mut result: String = text.chars().take(max_chars - 1).collect();
    result.push('…');
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_text_has_a_boundary_at_every_byte() {
        let text = "hello";
        for index in 0..=text.len() {
            assert_eq!(floor_boundary(text, index), index);
            assert_eq!(ceil_boundary(text, index), index);
        }
    }

    #[test]
    fn multibyte_chars_snap_to_their_edges() {
        let two_byte = "é";
        assert_eq!(floor_boundary(two_byte, 1), 0);
        assert_eq!(ceil_boundary(two_byte, 1), 2);
        assert_eq!(floor_boundary(two_byte, 2), 2);

        let three_byte = "中";
        for index in 1..3 {
            assert_eq!(floor_boundary(three_byte, index), 0);
            assert_eq!(ceil_boundary(three_byte, index), 3);
        }
        assert_eq!(floor_boundary(three_byte, 3), 3);

        let four_byte = "😀";
        for index in 1..4 {
            assert_eq!(floor_boundary(four_byte, index), 0);
            assert_eq!(ceil_boundary(four_byte, index), 4);
        }
        assert_eq!(floor_boundary(four_byte, 4), 4);
    }

    #[test]
    fn indexes_inside_chars_snap_outward() {
        let text = "aé中😀";
        let boundaries = [0, 1, 3, 6, 10];
        for pair in boundaries.windows(2) {
            let (start, end) = (pair[0], pair[1]);
            for index in (start + 1)..end {
                assert_eq!(floor_boundary(text, index), start, "floor at {index}");
                assert_eq!(ceil_boundary(text, index), end, "ceil at {index}");
            }
        }
    }

    #[test]
    fn indexes_past_the_end_clamp_to_len() {
        let text = "aé中😀";
        assert_eq!(floor_boundary(text, text.len() + 100), text.len());
        assert_eq!(ceil_boundary(text, text.len() + 100), text.len());
    }

    #[test]
    fn truncate_stops_before_partial_chars() {
        let text = "aé中😀";
        assert_eq!(truncate(text, 0), "");
        assert_eq!(truncate(text, 1), "a");
        assert_eq!(truncate(text, 2), "a");
        assert_eq!(truncate(text, 3), "aé");
        assert_eq!(truncate(text, 4), "aé");
        assert_eq!(truncate(text, 5), "aé");
        assert_eq!(truncate(text, 6), "aé中");
        assert_eq!(truncate(text, 9), "aé中");
        assert_eq!(truncate(text, 10), text);
        assert_eq!(truncate(text, usize::MAX), text);
    }

    #[test]
    fn ellipsize_counts_chars_and_includes_the_ellipsis() {
        let text = "aé中😀";
        assert_eq!(ellipsize(text, 0), "");
        assert_eq!(ellipsize(text, 1), "…");
        assert_eq!(ellipsize(text, 2), "a…");
        assert_eq!(ellipsize(text, 3), "aé…");
        assert_eq!(ellipsize(text, 4), text);
        assert_eq!(ellipsize(text, 5), text);

        for max_chars in 0..=6 {
            assert!(ellipsize(text, max_chars).chars().count() <= max_chars);
        }
    }
}
