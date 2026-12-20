//! Export a selected database result set as CSV, TSV or JSON.
//!
//! The Database Inspector shows one result table at a time; exporting it lets
//! the rows leave the IDE as text another tool can read. CSV is the RFC 4180
//! form spreadsheets expect, TSV is for clipboard-style paste into a grid, and
//! JSON keeps the column names with every row.
//!
//! This module is `std` only and never refers to the rest of the crate, so it
//! can be compiled and tested as its own crate root:
//! `rustc --edition 2021 --test src/queryexport.rs`.

/// One selected result set: column names plus the row cells.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResultSet {
    /// Column names, in display order.
    pub columns: Vec<String>,
    /// Data rows. Rows may be shorter or longer than `columns`.
    pub rows: Vec<Vec<String>>,
}

/// Parse pipe-separated table text.
///
/// The first line is the header (`id|name`) and every following line is a row.
/// Short rows are padded with empty cells so a column lookup is total; extra
/// cells are kept instead of silently losing data.
pub fn parse_table(text: &str) -> ResultSet {
    let mut lines = text.lines();
    let columns = lines.next().map(split_row).unwrap_or_default();
    let mut rows: Vec<Vec<String>> = lines.map(split_row).collect();

    for row in &mut rows {
        if row.len() < columns.len() {
            row.resize(columns.len(), String::new());
        }
    }

    ResultSet { columns, rows }
}

/// Split one pipe-separated line into cells.
fn split_row(line: &str) -> Vec<String> {
    line.split('|').map(str::to_string).collect()
}

/// Render a result set as RFC 4180 CSV with CRLF record endings.
///
/// The header is always the first record. A cell containing a comma, quote,
/// CR or LF is quoted, and an embedded quote is doubled.
pub fn to_csv(set: &ResultSet) -> String {
    let mut out = String::new();
    push_csv_record(&mut out, &set.columns);
    for row in &set.rows {
        push_csv_record(&mut out, row);
    }
    out
}

/// Append one CSV record, including its CRLF terminator.
fn push_csv_record(out: &mut String, cells: &[String]) {
    for (index, cell) in cells.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        push_csv_cell(out, cell);
    }
    out.push_str("\r\n");
}

/// Append one CSV cell, quoting only when the text would otherwise change meaning.
fn push_csv_cell(out: &mut String, cell: &str) {
    let needs_quotes = cell.contains(',')
        || cell.contains('"')
        || cell.contains('\n')
        || cell.contains('\r');

    if !needs_quotes {
        out.push_str(cell);
        return;
    }

    out.push('"');
    for ch in cell.chars() {
        if ch == '"' {
            // RFC 4180 escapes a quote inside a quoted field by doubling it.
            out.push('"');
        }
        out.push(ch);
    }
    out.push('"');
}

/// Render a result set as tab-separated text.
///
/// Fields are separated by tabs and records by LF. A newline inside a cell is
/// escaped as the two characters `\n` so one row stays on one line; CRLF and a
/// lone CR are treated as one newline too.
pub fn to_tsv(set: &ResultSet) -> String {
    let mut out = String::new();
    push_tsv_record(&mut out, &set.columns);
    for row in &set.rows {
        push_tsv_record(&mut out, row);
    }
    out
}

/// Append one TSV record, including its LF terminator.
fn push_tsv_record(out: &mut String, cells: &[String]) {
    for (index, cell) in cells.iter().enumerate() {
        if index > 0 {
            out.push('\t');
        }
        push_tsv_cell(out, cell);
    }
    out.push('\n');
}

/// Append one TSV cell with embedded newlines escaped.
fn push_tsv_cell(out: &mut String, cell: &str) {
    let mut chars = cell.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                // CRLF is one newline, not an empty line between them.
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str("\\n");
            }
            '\n' => out.push_str("\\n"),
            _ => out.push(ch),
        }
    }
}

/// Render a result set as a pretty JSON array of objects.
///
/// Each object maps a column name to that row's cell, and short rows get an
/// empty string for the missing cells. Containers use two-space indentation.
pub fn to_json(set: &ResultSet) -> String {
    if set.rows.is_empty() {
        return String::from("[]");
    }

    let mut out = String::from("[\n");
    for (row_index, row) in set.rows.iter().enumerate() {
        if row_index > 0 {
            out.push_str(",\n");
        }
        out.push_str("  {");
        if set.columns.is_empty() {
            out.push('}');
            continue;
        }

        out.push('\n');
        for (column_index, column) in set.columns.iter().enumerate() {
            if column_index > 0 {
                out.push_str(",\n");
            }
            let value = row.get(column_index).map(String::as_str).unwrap_or("");
            out.push_str("    \"");
            out.push_str(&json_escape(column));
            out.push_str("\": \"");
            out.push_str(&json_escape(value));
            out.push('"');
        }
        out.push_str("\n  }");
    }
    out.push_str("\n]");
    out
}

/// Escape `text` for a JSON string body.
///
/// Quotes, backslashes and the named controls get their short escapes; every
/// other character below `U+0020` becomes `\u00XX`, as the JSON grammar
/// requires. Valid UTF-8 above that range is kept as is.
fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            _ => out.push(ch),
        }
    }
    out
}

/// Export a result set in the named format: `"csv"`, `"tsv"` or `"json"`.
pub fn export(set: &ResultSet, format: &str) -> Result<String, String> {
    match format {
        "csv" => Ok(to_csv(set)),
        "tsv" => Ok(to_tsv(set)),
        "json" => Ok(to_json(set)),
        _ => Err(format!("unknown export format: {format}")),
    }
}

/// Format named by a file extension, if it is one this module writes.
pub fn format_for_path(path: &str) -> Option<&'static str> {
    let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
    match extension.as_str() {
        "csv" => Some("csv"),
        "tsv" | "tab" => Some("tsv"),
        "json" => Some("json"),
        _ => None,
    }
}

/// Export `set` to `path`, using the format its extension names.
///
/// `save` receives the rendered text (a real file in the IDE, a buffer in a
/// test). Returns the format used. An unknown extension is refused before
/// anything is rendered, so a `.json` file never silently receives CSV.
pub fn save(
    set: &ResultSet,
    path: &str,
    mut save: impl FnMut(&str) -> Result<(), String>,
) -> Result<&'static str, String> {
    let format = format_for_path(path)
        .ok_or_else(|| format!("unknown export format for {path}"))?;
    let text = export(set, format)?;
    save(&text)?;
    Ok(format)
}

/// One-line size description: `3 row(s) x 2 column(s)`.
pub fn summary(set: &ResultSet) -> String {
    format!(
        "{} row(s) x {} column(s)",
        set.rows.len(),
        set.columns.len()
    )
}

/// Count cells whose text is empty.
pub fn null_cells(set: &ResultSet) -> usize {
    set.rows
        .iter()
        .flat_map(|row| row.iter())
        .filter(|cell| cell.is_empty())
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn sample() -> ResultSet {
        ResultSet {
            columns: strings(&["id", "name"]),
            rows: vec![
                strings(&["1", "Alice"]),
                strings(&["2", "Bob"]),
                strings(&["3", ""]),
            ],
        }
    }

    #[test]
    fn parses_a_pipe_table() {
        let set = parse_table("id|name\n1|Alice\n2|Bob");
        assert_eq!(set.columns, strings(&["id", "name"]));
        assert_eq!(
            set.rows,
            vec![strings(&["1", "Alice"]), strings(&["2", "Bob"])]
        );
    }

    #[test]
    fn ragged_rows_are_padded_and_extra_cells_kept() {
        let set = parse_table("id|name|note\n1\n2|Bob|ok|extra");
        assert_eq!(set.rows[0], strings(&["1", "", ""]));
        assert_eq!(set.rows[1], strings(&["2", "Bob", "ok", "extra"]));
    }

    #[test]
    fn csv_quotes_commas_quotes_and_newlines() {
        let set = ResultSet {
            columns: strings(&["id", "note"]),
            rows: vec![
                strings(&["1", "a,b"]),
                strings(&["2", "say \"hi\""]),
                strings(&["3", "line one\nline two"]),
                strings(&["4", "plain"]),
            ],
        };
        assert_eq!(
            to_csv(&set),
            "id,note\r\n\
             1,\"a,b\"\r\n\
             2,\"say \"\"hi\"\"\"\r\n\
             3,\"line one\nline two\"\r\n\
             4,plain\r\n"
        );
    }

    #[test]
    fn tsv_escapes_newlines_inside_cells() {
        let set = ResultSet {
            columns: strings(&["id", "text"]),
            rows: vec![
                strings(&["1", "one\ntwo"]),
                strings(&["2", "three\r\nfour"]),
            ],
        };
        assert_eq!(to_tsv(&set), "id\ttext\n1\tone\\ntwo\n2\tthree\\nfour\n");
    }

    #[test]
    fn json_is_pretty_and_escaped() {
        let set = ResultSet {
            columns: strings(&["id", "text"]),
            rows: vec![strings(&["1", "quote \" and \\ and \n"])],
        };
        assert_eq!(
            to_json(&set),
            concat!(
                "[\n",
                "  {\n",
                "    \"id\": \"1\",\n",
                "    \"text\": \"quote \\\" and \\\\ and \\n\"\n",
                "  }\n",
                "]"
            )
        );
    }

    #[test]
    fn exports_csv_by_name() {
        let set = sample();
        assert_eq!(export(&set, "csv"), Ok(to_csv(&set)));
    }

    #[test]
    fn export_rejects_an_unknown_format() {
        let error = export(&sample(), "xml").unwrap_err();
        assert!(error.contains("xml"));
        assert!(error.contains("unknown"));
    }

    #[test]
    fn summarizes_rows_and_columns() {
        assert_eq!(summary(&sample()), "3 row(s) x 2 column(s)");
    }

    #[test]
    fn counts_empty_cells() {
        let set = ResultSet {
            columns: strings(&["a", "b"]),
            rows: vec![strings(&["", "x", ""]), strings(&["y", ""])],
        };
        assert_eq!(null_cells(&set), 3);
    }

    #[test]
    fn empty_rows_still_export_the_header() {
        let set = ResultSet {
            columns: strings(&["id", "name"]),
            rows: Vec::new(),
        };
        assert_eq!(to_csv(&set), "id,name\r\n");
        assert_eq!(to_tsv(&set), "id\tname\n");
        assert_eq!(to_json(&set), "[]");
        assert_eq!(summary(&set), "0 row(s) x 2 column(s)");
        assert_eq!(null_cells(&set), 0);
    }

    #[test]
    fn format_follows_the_extension() {
        assert_eq!(format_for_path("out.csv"), Some("csv"));
        assert_eq!(format_for_path("OUT.TSV"), Some("tsv"));
        assert_eq!(format_for_path("dir/report.tab"), Some("tsv"));
        assert_eq!(format_for_path("report.json"), Some("json"));
        assert_eq!(format_for_path("report.xml"), None);
        assert_eq!(format_for_path("no-extension"), None);
        assert_eq!(format_for_path(""), None);
    }

    #[test]
    fn save_renders_the_format_the_path_names() {
        let set = sample();
        let mut saved = String::new();
        let format = save(&set, "out.json", |text| {
            saved = text.to_string();
            Ok(())
        })
        .unwrap();
        assert_eq!(format, "json");
        assert_eq!(saved, to_json(&set));

        // An unknown extension writes nothing.
        let mut written = false;
        assert!(save(&set, "out.xml", |_| {
            written = true;
            Ok(())
        })
        .is_err());
        assert!(!written);

        // A writer error is propagated.
        assert_eq!(
            save(&set, "out.csv", |_| Err("disk full".to_string())),
            Err("disk full".to_string())
        );
    }
}
