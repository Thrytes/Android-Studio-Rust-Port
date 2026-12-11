//! CSV/TSV table view for the editor.
//!
//! Delimited text is parsed with RFC 4180 quoting: `"..."` protects delimiters
//! and line breaks, and `""` inside a quoted field is one literal quote. Both
//! CRLF and LF records are accepted. Malformed quoting is kept as data instead
//! of failing the file, because an editor must still show text that a
//! spreadsheet would reject.

/// Header row plus the data rows of a delimited text file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Parse `text` with `delimiter`, treating the first record as the header.
///
/// Short data rows are padded to the header width so every column lookup is
/// total; long rows keep their extra cells instead of losing user data.
pub fn parse(text: &str, delimiter: char) -> Table {
    let mut records = parse_records(text, delimiter);
    let headers = if records.is_empty() {
        Vec::new()
    } else {
        // Parsing already produced owned rows; taking the first avoids a clone.
        records.remove(0)
    };

    let mut rows = records;
    for row in &mut rows {
        if row.len() < headers.len() {
            row.resize(headers.len(), String::new());
        }
    }

    Table { headers, rows }
}

/// Parse comma-separated text.
pub fn parse_csv(text: &str) -> Table {
    parse(text, ',')
}

/// Return one column by header name, ignoring case.
///
/// `None` means the header does not exist. An existing header with no data rows
/// returns `Some(empty)`, which distinguishes an empty column from no column.
pub fn column<'a>(table: &'a Table, name: &str) -> Option<Vec<&'a str>> {
    let wanted = name.to_lowercase();
    let index = table
        .headers
        .iter()
        .position(|header| header.to_lowercase() == wanted)?;
    Some(
        table
            .rows
            .iter()
            .filter_map(|row| row.get(index).map(|cell| cell.as_str()))
            .collect(),
    )
}

/// Render `table` back to delimited text, quoting only fields that need it.
pub fn to_text(table: &Table, delimiter: char) -> String {
    let mut text = String::new();
    write_record(&mut text, &table.headers, delimiter);
    for row in &table.rows {
        text.push('\n');
        write_record(&mut text, row, delimiter);
    }
    text
}

/// Parser state for one field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldState {
    /// At the start of a field; a quote here opens a quoted field.
    Start,
    /// In an unquoted field.
    Plain,
    /// Inside `"..."`.
    Quoted,
    /// Just saw the closing quote.
    AfterQuote,
}

/// Split `text` into records, preserving quoted delimiters and newlines.
///
/// The scanner walks `char`s rather than byte offsets, so a quoted field with
/// non-ASCII text can never be split in the middle of a code point.
fn parse_records(text: &str, delimiter: char) -> Vec<Vec<String>> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut state = FieldState::Start;
    let mut characters = text.chars().peekable();

    while let Some(character) = characters.next() {
        match state {
            FieldState::Quoted => {
                if character == '"' {
                    if characters.peek() == Some(&'"') {
                        // Two quotes inside a quoted field stand for one literal quote.
                        characters.next();
                        field.push('"');
                    } else {
                        state = FieldState::AfterQuote;
                    }
                } else {
                    // Delimiters and line breaks are data while quoted.
                    field.push(character);
                }
            }
            FieldState::Start | FieldState::Plain | FieldState::AfterQuote => {
                if character == delimiter {
                    record.push(std::mem::take(&mut field));
                    state = FieldState::Start;
                } else if character == '\n' || character == '\r' {
                    // CRLF is one terminator; a lone CR is accepted as well.
                    if character == '\r' && characters.peek() == Some(&'\n') {
                        characters.next();
                    }
                    record.push(std::mem::take(&mut field));
                    records.push(std::mem::take(&mut record));
                    state = FieldState::Start;
                } else if character == '"' && state == FieldState::Start {
                    state = FieldState::Quoted;
                } else {
                    // Lenient on malformed quoting: a quote in an unquoted field,
                    // or text after a closing quote, stays part of the cell.
                    field.push(character);
                    state = FieldState::Plain;
                }
            }
        }
    }

    // A final newline already committed its record. Only finish a record that
    // has content, so an empty file stays an empty table.
    if state != FieldState::Start || !record.is_empty() || !field.is_empty() {
        record.push(field);
        records.push(record);
    }

    records
}

/// Write one record without a trailing newline.
fn write_record(out: &mut String, fields: &[String], delimiter: char) {
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            out.push(delimiter);
        }
        write_field(out, field, delimiter, fields.len() == 1);
    }
}

/// Write one field, quoting only when the text would otherwise change meaning.
fn write_field(out: &mut String, field: &str, delimiter: char, sole_field: bool) {
    // A single empty field would render as an empty line, which parses as no
    // record at end of file; quoting it keeps the round trip lossless.
    let needs_quotes = field.contains(delimiter)
        || field.contains('"')
        || field.contains('\n')
        || field.contains('\r')
        || (sole_field && field.is_empty());

    if !needs_quotes {
        out.push_str(field);
        return;
    }

    out.push('"');
    for character in field.chars() {
        if character == '"' {
            out.push('"');
        }
        out.push(character);
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parses_a_simple_table() {
        let table = parse_csv("name,age\nAlice,30\nBob,25\n");
        assert_eq!(table.headers, strings(&["name", "age"]));
        assert_eq!(
            table.rows,
            vec![strings(&["Alice", "30"]), strings(&["Bob", "25"])]
        );
    }

    #[test]
    fn quoted_cells_keep_delimiters() {
        let table = parse_csv("name,note\nAlice,\"hello, world\"");
        assert_eq!(table.rows[0], strings(&["Alice", "hello, world"]));
    }

    #[test]
    fn quoted_cells_keep_newlines() {
        let table = parse_csv("id,text\r\n1,\"line one\r\nline two\"\r\n2,plain\r\n");
        assert_eq!(
            table.rows,
            vec![
                strings(&["1", "line one\r\nline two"]),
                strings(&["2", "plain"]),
            ]
        );
    }

    #[test]
    fn doubled_quotes_become_one_quote() {
        let table = parse_csv("a,b\n1,\"say \"\"hi\"\"\"");
        assert_eq!(table.rows[0], strings(&["1", "say \"hi\""]));
    }

    #[test]
    fn ragged_rows_are_padded_or_kept() {
        let table = parse_csv("a,b,c\n1,2\n3,4,5,6");
        assert_eq!(
            table.rows,
            vec![
                strings(&["1", "2", ""]),
                strings(&["3", "4", "5", "6"]),
            ]
        );
    }

    #[test]
    fn columns_are_found_case_insensitively() {
        let table = parse_csv("Name,Age\nAlice,30\nBob,25");
        assert_eq!(column(&table, "name"), Some(vec!["Alice", "Bob"]));
        assert_eq!(column(&table, "AGE"), Some(vec!["30", "25"]));
        assert_eq!(column(&table, "missing"), None);
    }

    #[test]
    fn round_trip_quotes_only_where_needed() {
        let table = Table {
            headers: strings(&["plain", "comma,field", "quote\"field", "line\nfield"]),
            rows: vec![
                strings(&["1", "a,b", "say \"hi\"", "one\ntwo"]),
                strings(&["", "trailing,", "\"", ""]),
            ],
        };

        let text = to_text(&table, ',');
        assert_eq!(parse_csv(&text), table);
        assert!(text.contains("\"comma,field\""));
        assert!(text.contains("\"say \"\"hi\"\"\""));
    }

    #[test]
    fn parses_tabs_and_handles_empty_input() {
        let table = parse("a\tb\n1\t2", '\t');
        assert_eq!(table.headers, strings(&["a", "b"]));
        assert_eq!(table.rows, vec![strings(&["1", "2"])]);
        assert_eq!(
            parse_csv(""),
            Table {
                headers: Vec::new(),
                rows: Vec::new(),
            }
        );
    }

    #[test]
    fn malformed_quotes_are_kept_as_data() {
        let table = parse_csv("a,b\n\"unterminated,2\n3,4\"");
        assert_eq!(table.headers, strings(&["a", "b"]));
        assert_eq!(
            table.rows,
            vec![strings(&["unterminated,2\n3,4", ""])]
        );
    }
}
