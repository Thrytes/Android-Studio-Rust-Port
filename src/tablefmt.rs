//! Plain-text table formatting for terminal output and reports.
//!
//! The boxed form is meant for humans reading a monospace log or status pane;
//! the compact form is for narrow output where borders cost more than they
//! explain. Widths are measured in characters, which is exact for ASCII and
//! close enough for accented Latin text, but wide CJK glyphs occupy two
//! terminal cells each and will shift a border by one per glyph.
//!
//! Everything here is `std` only and never refers to the rest of the crate, so
//! the module can be compiled and tested on its own:
//! `rustc --edition 2021 --test src/tablefmt.rs`.

/// Approximate display width of `text`, measured in characters.
///
/// This counts Unicode scalar values: fine for ASCII and combining-free Latin
/// text, but wide glyphs (CJK, emoji) really take two terminal cells, so a
/// table containing them can be one column narrower than it looks.
pub fn width(text: &str) -> usize {
    text.chars().count()
}

/// Render a bordered ASCII table with a header row and any number of data rows.
///
/// Column widths are the widest cell, header included. Ragged rows are fitted
/// to the header count first (short rows padded with empty cells, extra cells
/// dropped) so the borders always line up with the header. The result always
/// ends with a newline.
pub fn render(headers: &[&str], rows: &[Vec<String>]) -> String {
    let columns = headers.len();
    let header_cells: Vec<String> = headers.iter().map(|header| header.to_string()).collect();
    // Fit before measuring: a short row would otherwise leave a hole in the
    // border, and a long one would draw cells the header never announced.
    let body: Vec<Vec<String>> = rows.iter().map(|row| fit(row, columns)).collect();

    let mut widths: Vec<usize> = header_cells.iter().map(|cell| width(cell)).collect();
    for row in &body {
        for (column, cell) in row.iter().enumerate() {
            widths[column] = widths[column].max(width(cell));
        }
    }

    let border = border_line(&widths);
    let mut out = String::new();
    out.push_str(&border);
    out.push_str(&row_line(&header_cells, &widths));
    out.push_str(&border);
    for row in &body {
        out.push_str(&row_line(row, &widths));
    }
    // With no data rows the separator above already closed the box; adding
    // another border would print `+---+` twice in a row.
    if !body.is_empty() {
        out.push_str(&border);
    }
    out
}

/// Render the same table without borders: header first, then one line per row.
///
/// Cells are joined with `" | "` as provided; compact output is for narrow
/// logs where alignment padding is not worth the width.
pub fn render_compact(headers: &[&str], rows: &[Vec<String>]) -> String {
    let mut out = headers.join(" | ");
    out.push('\n');
    for row in rows {
        out.push_str(&row.join(" | "));
        out.push('\n');
    }
    out
}

/// Pad or truncate `row` to exactly `columns` cells.
///
/// The box layout describes a rectangle; the header decides its width, so
/// extra cells are dropped rather than silently widening the table.
fn fit(row: &[String], columns: usize) -> Vec<String> {
    let mut cells = Vec::with_capacity(columns);
    for column in 0..columns {
        cells.push(row.get(column).cloned().unwrap_or_default());
    }
    cells
}

/// One `+---+` separator with a segment per column.
fn border_line(widths: &[usize]) -> String {
    let mut line = String::from("+");
    for width in widths {
        // One space of padding on each side of the cell.
        line.push_str(&"-".repeat(width + 2));
        line.push('+');
    }
    line.push('\n');
    line
}

/// One `| cell |` line, every cell left-aligned and padded to its column.
fn row_line(cells: &[String], widths: &[usize]) -> String {
    let mut line = String::from("|");
    for (cell, column_width) in cells.iter().zip(widths) {
        line.push(' ');
        line.push_str(cell);
        // Widths were measured from these cells, so the subtraction cannot
        // underflow; saturating keeps the helper harmless if reused elsewhere.
        line.push_str(&" ".repeat(column_width.saturating_sub(width(cell))));
        line.push_str(" |");
    }
    line.push('\n');
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_table() {
        let rows = vec![vec!["a".to_string(), "1".to_string()]];
        assert_eq!(
            render(&["name", "n"], &rows),
            "\
+------+---+
| name | n |
+------+---+
| a    | 1 |
+------+---+
"
        );
    }

    #[test]
    fn ragged_rows_are_fitted_to_the_header_count() {
        let rows = vec![
            vec!["1".to_string()],
            vec![
                "2".to_string(),
                "3".to_string(),
                "4".to_string(),
                "extra".to_string(),
            ],
        ];
        assert_eq!(
            render(&["a", "b", "c"], &rows),
            "\
+---+---+---+
| a | b | c |
+---+---+---+
| 1 |   |   |
| 2 | 3 | 4 |
+---+---+---+
"
        );
    }

    #[test]
    fn empty_rows_and_cells_keep_the_grid() {
        let rows = vec![Vec::new(), vec![String::new()]];
        assert_eq!(
            render(&["x"], &rows),
            "\
+---+
| x |
+---+
|   |
|   |
+---+
"
        );
    }

    #[test]
    fn unicode_text_is_measured_in_chars() {
        assert_eq!(width(""), 0);
        assert_eq!(width("héllo"), 5);
        // Approximate: three glyphs, but six terminal cells on a wide font.
        assert_eq!(width("日本語"), 3);
        let rows = vec![vec!["日本語".to_string()]];
        assert_eq!(
            render(&["k"], &rows),
            "\
+-----+
| k   |
+-----+
| 日本語 |
+-----+
"
        );
    }

    #[test]
    fn header_only_table_does_not_repeat_the_border() {
        assert_eq!(
            render(&["a", "bb"], &[]),
            "\
+---+----+
| a | bb |
+---+----+
"
        );
    }

    #[test]
    fn compact_form_joins_cells_without_borders() {
        let rows = vec![
            vec!["1".to_string(), "2".to_string()],
            vec!["3".to_string(), "4".to_string()],
        ];
        assert_eq!(render_compact(&["a", "b"], &rows), "a | b\n1 | 2\n3 | 4\n");
        assert_eq!(render_compact(&["a"], &[]), "a\n");
    }
}
