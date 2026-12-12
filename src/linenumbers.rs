//! Editor line-number gutter: visibility preference, gutter width, labels
//! and the visible line range.
//!
//! All line numbers are 1-based, matching the editor gutter, compiler
//! diagnostics and caret positions. The gutter is pure presentation: hiding
//! the numbers only changes what is drawn, never how the caret moves, so the
//! caret helpers here keep working from the same 1-based line model whether
//! the gutter is shown or not.

/// Gutter display preferences, copied around freely because the editor
/// re-reads them for every frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prefs {
    /// Draw the number column at all.
    pub show_line_numbers: bool,
    /// Show the distance from the caret instead of absolute numbers.
    pub relative: bool,
    /// Mark the caret's own line with a `>` prefix.
    pub highlight_current: bool,
}

/// Flip only the visibility preference.
///
/// The other flags are carried over untouched: toggling the gutter off and on
/// again must not silently reset relative numbering or the caret highlight.
pub fn toggle(prefs: &Prefs) -> Prefs {
    Prefs {
        show_line_numbers: !prefs.show_line_numbers,
        ..*prefs
    }
}

/// Pixel width of the gutter for `digits` digits.
///
/// At least one digit is reserved so the gutter keeps a stable width on an
/// empty file (and never collapses to just the padding). The 8 pixels are the
/// left/right breathing room around the numbers.
pub fn gutter_width(digits: usize, per_digit: f32) -> f32 {
    digits.max(1) as f32 * per_digit + 8.0
}

/// Text shown in the gutter for `line`, given the caret's line.
///
/// Absolute numbering prints the line number. Relative numbering prints the
/// distance to the caret line, except on the caret line itself, which always
/// shows its absolute number - a zero there would be useless. `>` marks the
/// caret line when the highlight preference is on, independent of numbering
/// mode, so the marker survives switching between absolute and relative.
pub fn gutter_label(line: usize, caret_line: usize, prefs: &Prefs) -> String {
    let number = if prefs.relative && line != caret_line {
        line.abs_diff(caret_line)
    } else {
        line
    };
    if prefs.highlight_current && line == caret_line {
        format!(">{number}")
    } else {
        number.to_string()
    }
}

/// 1-based line numbers visible in a viewport.
///
/// `scroll_top` is the zero-based index of the first visible line, as kept by
/// the scroll state, and `height` is the number of rows the viewport can show.
/// The range is clamped to `total` so scrolling past the end of the document
/// yields an empty list instead of phantom lines.
pub fn visible_lines(total: usize, scroll_top: usize, height: usize) -> Vec<usize> {
    let start = scroll_top + 1;
    let end = (scroll_top + height).min(total);
    if start > end {
        return Vec::new();
    }
    (start..=end).collect()
}

/// 1-based line containing the character at `caret_offset`.
///
/// The offset counts characters, not bytes: the editor caret is positioned in
/// characters, and byte offsets would land inside multi-byte text. An offset
/// past the end of the text resolves to the last line, and an empty text is
/// always line 1.
pub fn caret_line(caret_offset: usize, text: &str) -> usize {
    1 + text
        .chars()
        .take(caret_offset)
        .filter(|&ch| ch == '\n')
        .count()
}

/// Short human-readable state, for status bars and preference summaries.
pub fn summary(prefs: &Prefs) -> String {
    if !prefs.show_line_numbers {
        "line numbers off".to_string()
    } else if prefs.relative {
        "line numbers on (relative)".to_string()
    } else {
        "line numbers on".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefs() -> Prefs {
        Prefs {
            show_line_numbers: true,
            relative: false,
            highlight_current: false,
        }
    }

    #[test]
    fn toggle_flips_only_visibility() {
        let base = Prefs {
            show_line_numbers: true,
            relative: true,
            highlight_current: true,
        };
        let off = toggle(&base);
        assert!(!off.show_line_numbers);
        // The other preferences must survive the round trip.
        assert!(off.relative);
        assert!(off.highlight_current);
        assert_eq!(toggle(&off), base);
    }

    #[test]
    fn gutter_width_scales_with_digits() {
        assert_eq!(gutter_width(3, 8.0), 32.0);
        assert_eq!(gutter_width(5, 7.5), 45.5);
    }

    #[test]
    fn gutter_width_keeps_one_digit_minimum() {
        // Zero digits still reserves one digit plus the padding.
        assert_eq!(gutter_width(0, 10.0), 18.0);
        assert_eq!(gutter_width(1, 10.0), 18.0);
    }

    #[test]
    fn gutter_label_absolute() {
        let p = prefs();
        assert_eq!(gutter_label(1, 1, &p), "1");
        assert_eq!(gutter_label(7, 3, &p), "7");
    }

    #[test]
    fn gutter_label_relative_distances() {
        let p = Prefs {
            relative: true,
            ..prefs()
        };
        // The caret line keeps its absolute number...
        assert_eq!(gutter_label(5, 5, &p), "5");
        // ...while the neighbours show the distance in both directions.
        assert_eq!(gutter_label(2, 5, &p), "3");
        assert_eq!(gutter_label(9, 5, &p), "4");
    }

    #[test]
    fn gutter_label_highlights_caret_line() {
        let p = Prefs {
            highlight_current: true,
            ..prefs()
        };
        assert_eq!(gutter_label(4, 4, &p), ">4");
        assert_eq!(gutter_label(3, 4, &p), "3");

        // The marker composes with relative numbering.
        let rel = Prefs {
            relative: true,
            ..p
        };
        assert_eq!(gutter_label(4, 4, &rel), ">4");
        assert_eq!(gutter_label(7, 4, &rel), "3");
    }

    #[test]
    fn visible_lines_covers_viewport() {
        assert_eq!(visible_lines(10, 0, 3), vec![1, 2, 3]);
        assert_eq!(visible_lines(10, 4, 2), vec![5, 6]);
    }

    #[test]
    fn visible_lines_clamps_to_total() {
        assert_eq!(visible_lines(10, 8, 5), vec![9, 10]);
        // Scrolled fully past the document: nothing to draw.
        assert_eq!(visible_lines(10, 10, 5), Vec::<usize>::new());
        assert_eq!(visible_lines(0, 0, 5), Vec::<usize>::new());
        assert_eq!(visible_lines(10, 0, 0), Vec::<usize>::new());
    }

    #[test]
    fn caret_line_from_char_offset() {
        let text = "abc\ndef\nghi";
        assert_eq!(caret_line(0, text), 1);
        // Offset 4 is the first character of the second line.
        assert_eq!(caret_line(4, text), 2);
        assert_eq!(caret_line(8, text), 3);
        // Past the end resolves to the last line.
        assert_eq!(caret_line(100, text), 3);
    }

    #[test]
    fn caret_line_counts_chars_not_bytes() {
        // 'é' is one character but two bytes; offset 2 is the 'x' on line 2.
        let text = "é\nx";
        assert_eq!(caret_line(1, text), 1);
        assert_eq!(caret_line(2, text), 2);
    }

    #[test]
    fn summary_shows_state() {
        assert_eq!(summary(&prefs()), "line numbers on");
        assert_eq!(
            summary(&Prefs {
                relative: true,
                ..prefs()
            }),
            "line numbers on (relative)"
        );
        assert_eq!(
            summary(&Prefs {
                show_line_numbers: false,
                relative: true,
                highlight_current: true,
            }),
            "line numbers off"
        );
    }

    #[test]
    fn empty_text_is_line_one() {
        assert_eq!(caret_line(0, ""), 1);
        assert_eq!(caret_line(5, ""), 1);
    }
}
