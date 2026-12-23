//! Column (rectangular) selection and paste.
//!
//! A rectangular selection covers the same column range on every line between
//! two line numbers, regardless of what each individual line contains. Lines
//! and columns are 0-based, and the column range is half-open
//! (`start_col..end_col`), so `rectangle_width` is simply the span and an empty
//! selection has width 0.
//!
//! Columns count characters, not bytes, so multi-byte text does not shift the
//! rectangle. Short lines behave as if padded with spaces to the rectangle
//! width: that is what the editor draws and what paste must preserve.

/// A rectangular selection: lines `start_line..=end_line` (inclusive) and
/// columns `start_col..end_col` (half-open, in characters).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub start_line: usize,
    pub end_line: usize,
    pub start_col: usize,
    pub end_col: usize,
}

/// Order the selection: line and column minimums become the starts.
///
/// A drag can end above or left of where it began, so every entry point
/// normalizes first instead of trusting the caller's direction.
pub fn normalize(selection: &Selection) -> Selection {
    Selection {
        start_line: selection.start_line.min(selection.end_line),
        end_line: selection.start_line.max(selection.end_line),
        start_col: selection.start_col.min(selection.end_col),
        end_col: selection.start_col.max(selection.end_col),
    }
}

/// Number of columns the rectangle spans.
pub fn rectangle_width(selection: &Selection) -> usize {
    let selection = normalize(selection);
    selection.end_col - selection.start_col
}

/// Characters `start..start + width` of `chars`, padded with spaces when the
/// line is shorter (or missing entirely).
fn slice_padded(chars: &[char], start: usize, width: usize) -> String {
    let mut out = String::with_capacity(width);
    for i in start..start + width {
        out.push(chars.get(i).copied().unwrap_or(' '));
    }
    out
}

/// The rectangular region as one string per selected row.
///
/// Every result has exactly the rectangle width: short lines are padded and
/// lines past the end of the document are full padding, so callers never have
/// to special-case ragged input.
pub fn extract(lines: &[String], selection: &Selection) -> Vec<String> {
    let selection = normalize(selection);
    let width = selection.end_col - selection.start_col;
    (selection.start_line..=selection.end_line)
        .map(|line| match lines.get(line) {
            Some(text) => slice_padded(
                &text.chars().collect::<Vec<_>>(),
                selection.start_col,
                width,
            ),
            None => " ".repeat(width),
        })
        .collect()
}

/// Replace the rectangle in every selected row with the clipboard lines.
///
/// Each row gets exactly one clipboard line, padded or truncated to the
/// rectangle width; when the clipboard is shorter than the selection the last
/// line repeats, matching how editors paste a small block over a tall
/// selection. Rows past the end of the document are appended, and short
/// document lines are padded to the rectangle first so the columns stay put.
pub fn rectangular_paste(
    lines: &[String],
    selection: &Selection,
    clipboard_lines: &[String],
) -> Vec<String> {
    let selection = normalize(selection);
    let width = selection.end_col - selection.start_col;
    let mut out = lines.to_vec();

    // Appending first keeps every row of the rectangle addressable; a gap
    // before the selection becomes empty lines, which paste then pads.
    while out.len() <= selection.end_line {
        out.push(String::new());
    }

    for offset in 0..=(selection.end_line - selection.start_line) {
        let row = selection.start_line + offset;
        let replacement = match clipboard_lines.len() {
            0 => "",
            count => &clipboard_lines[offset.min(count - 1)],
        };

        let source: Vec<char> = out[row].chars().collect();
        let prefix = slice_padded(&source, 0, selection.start_col);
        let suffix: String = source.iter().skip(selection.start_col + width).collect();

        let mut pasted: Vec<char> = replacement.chars().take(width).collect();
        pasted.resize(width, ' ');

        let mut row_text = prefix;
        row_text.extend(pasted);
        row_text.push_str(&suffix);
        out[row] = row_text;
    }

    out
}

/// Status-bar label such as `3 row(s) x 12 column(s)`.
///
/// Rows are clipped to the document: a selection left over after a deletion
/// must not claim rows that no longer exist. Columns are not clipped because
/// the rectangle is meaningful past the end of a short line.
pub fn summary(selection: &Selection, lines: &[String]) -> String {
    let selection = normalize(selection);
    let width = selection.end_col - selection.start_col;
    let rows = if selection.start_line >= lines.len() {
        0
    } else {
        selection.end_line.min(lines.len() - 1) - selection.start_line + 1
    };
    format!("{rows} row(s) x {width} column(s)")
}

/// Length in characters of every extracted line.
///
/// Extract pads to the rectangle, so this is uniform today; it exists to spot
/// ragged blocks coming from elsewhere (for example a hand-built clipboard).
pub fn uneven_widths(extracted: &[String]) -> Vec<usize> {
    extracted.iter().map(|line| line.chars().count()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    fn selection(
        start_line: usize,
        start_col: usize,
        end_line: usize,
        end_col: usize,
    ) -> Selection {
        Selection {
            start_line,
            end_line,
            start_col,
            end_col,
        }
    }

    #[test]
    fn normalize_reversed_selection() {
        let reversed = selection(4, 9, 1, 3);
        assert_eq!(normalize(&reversed), selection(1, 3, 4, 9));
        let ordered = selection(1, 3, 4, 9);
        assert_eq!(normalize(&ordered), ordered);
    }

    #[test]
    fn width() {
        assert_eq!(rectangle_width(&selection(0, 4, 2, 16)), 12);
        // Reversed columns still measure the same span.
        assert_eq!(rectangle_width(&selection(0, 16, 0, 4)), 12);
        assert_eq!(rectangle_width(&selection(1, 5, 1, 5)), 0);
    }

    #[test]
    fn extract_two_rows_padded() {
        let doc = lines("abcdef\nab\nabcdef");
        let extracted = extract(&doc, &selection(0, 2, 1, 5));
        assert_eq!(extracted, vec!["cde", "   "]);
    }

    #[test]
    fn extract_missing_line() {
        let doc = lines("abcdef");
        let extracted = extract(&doc, &selection(1, 1, 2, 4));
        assert_eq!(extracted, vec!["   ", "   "]);
    }

    #[test]
    fn paste_three_unequal_lines() {
        let doc = lines("aaaaaaaa\naaaaaaaa\naaaaaaaa");
        let clipboard = lines("XY\nZ\n1234567");
        let pasted = rectangular_paste(&doc, &selection(0, 2, 2, 6), &clipboard);
        assert_eq!(pasted, vec!["aaXY  aa", "aaZ   aa", "aa1234aa"]);
        // Every row keeps its original width; only columns 2..6 changed.
        for (row, original) in pasted.iter().zip(&doc) {
            assert_eq!(row.chars().count(), original.chars().count());
        }
    }

    #[test]
    fn paste_repeats_last_clipboard_line() {
        let doc = lines("aaaa\naaaa\naaaa\naaaa");
        let clipboard = lines("1\n22");
        let pasted = rectangular_paste(&doc, &selection(0, 0, 3, 2), &clipboard);
        assert_eq!(pasted, vec!["1 aa", "22aa", "22aa", "22aa"]);
    }

    #[test]
    fn paste_appends_rows() {
        let doc = lines("abc");
        let clipboard = lines("XY\nZ");
        let pasted = rectangular_paste(&doc, &selection(0, 1, 2, 3), &clipboard);
        assert_eq!(pasted, vec!["aXY", " Z ", " Z "]);
    }

    #[test]
    fn short_doc_line_padded() {
        let doc = lines("ab");
        let pasted = rectangular_paste(&doc, &selection(0, 3, 0, 5), &lines("X"));
        assert_eq!(pasted, vec!["ab X "]);
    }

    #[test]
    fn summary_label() {
        let doc = lines("one\ntwo\nthree\nfour");
        assert_eq!(
            summary(&selection(0, 4, 2, 16), &doc),
            "3 row(s) x 12 column(s)"
        );
        // A stale selection is clipped to the rows that still exist.
        assert_eq!(
            summary(&selection(2, 0, 9, 3), &doc),
            "2 row(s) x 3 column(s)"
        );
    }

    #[test]
    fn uneven_widths_per_line() {
        let block = vec!["ab".to_string(), "abcd".to_string(), String::new()];
        assert_eq!(uneven_widths(&block), vec![2, 4, 0]);
    }

    #[test]
    fn empty() {
        let nothing = selection(0, 0, 0, 0);
        let empty: Vec<String> = Vec::new();
        assert_eq!(rectangle_width(&nothing), 0);
        assert_eq!(extract(&empty, &nothing), vec![String::new()]);
        assert_eq!(
            rectangular_paste(&empty, &nothing, &empty),
            vec![String::new()]
        );
        assert_eq!(summary(&nothing, &empty), "0 row(s) x 0 column(s)");
        assert_eq!(uneven_widths(&[]), Vec::<usize>::new());
    }

    #[test]
    fn columns_count_characters_not_bytes() {
        let doc = vec!["héllo".to_string()];
        // `é` is two bytes but one column, so columns 1..3 are `él`.
        assert_eq!(extract(&doc, &selection(0, 1, 0, 3)), vec!["él"]);
        let pasted = rectangular_paste(&doc, &selection(0, 1, 0, 3), &lines("ab"));
        assert_eq!(pasted, vec!["hablo"]);
    }
}
