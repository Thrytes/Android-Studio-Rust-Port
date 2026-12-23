//! Approved database cell edits.
//!
//! The Database Inspector is read-only: it pulls a snapshot and shows a grid.
//! Writing a value back needs three guarded steps, and this module is the
//! transport-free part of them: parse the edit the user approved, validate it
//! against the live schema, render the one UPDATE statement, and verify what
//! the app reads afterwards.
//!
//! Edit lines are `table|rowid|column|old|new`. A literal `|` or `\` inside a
//! value is escaped as `\|` or `\\`, so text values may contain the separator.

use std::collections::BTreeSet;

/// One approved change of one cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellEdit {
    pub table: String,
    pub rowid: i64,
    pub column: String,
    pub old: String,
    pub new: String,
}

/// Parse every well-formed edit line in `text`, in order.
///
/// A line needs exactly five fields; blank lines and `#` comments are skipped,
/// and a line with a bad rowid or an empty table/column is dropped rather than
/// producing a half-usable edit.
pub fn parse(text: &str) -> Vec<CellEdit> {
    let mut edits = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(fields) = split_fields(line) else {
            continue;
        };
        let table = fields[0].trim();
        let column = fields[2].trim();
        if table.is_empty() || column.is_empty() {
            continue;
        }
        let Ok(rowid) = fields[1].trim().parse() else {
            continue;
        };
        edits.push(CellEdit {
            table: table.to_string(),
            rowid,
            column: column.to_string(),
            old: fields[3].clone(),
            new: fields[4].clone(),
        });
    }
    edits
}

/// Split on unescaped `|`, returning exactly five fields.
///
/// Values keep their spaces: a cell may legitimately start or end with one.
/// An unknown escape keeps the backslash, so a Windows path or a regexp in a
/// value survives unchanged.
fn split_fields(line: &str) -> Option<Vec<String>> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => match chars.next() {
                Some('|') => current.push('|'),
                Some('\\') => current.push('\\'),
                Some(other) => {
                    current.push('\\');
                    current.push(other);
                }
                None => current.push('\\'),
            },
            '|' => fields.push(std::mem::take(&mut current)),
            _ => current.push(ch),
        }
    }
    fields.push(current);
    if fields.len() == 5 {
        Some(fields)
    } else {
        None
    }
}

/// Check `edit` against the live schema before it is sent to the device.
///
/// The schema is `(table, columns)` pairs. A table or column that is not in it
/// may have been dropped since the grid was read, and a non-positive rowid
/// cannot identify a row, so all three are rejected instead of producing an
/// UPDATE that silently matches nothing.
pub fn validate(edit: &CellEdit, schema: &[(String, Vec<String>)]) -> Result<(), String> {
    let Some((_, columns)) = schema.iter().find(|(table, _)| table == &edit.table) else {
        return Err(format!("unknown table '{}'", edit.table));
    };
    if !columns.iter().any(|column| column == &edit.column) {
        return Err(format!(
            "unknown column '{}' in table '{}'",
            edit.column, edit.table
        ));
    }
    if edit.rowid <= 0 {
        return Err(format!("rowid must be positive, got {}", edit.rowid));
    }
    Ok(())
}

/// The single UPDATE statement for `edit`.
///
/// Identifiers are double-quoted and values single-quoted with the quote
/// doubled, which is how SQLite escapes them; `rowid` is an integer, so it is
/// formatted directly. The caller still has to [`validate`] the edit first.
pub fn sql(edit: &CellEdit) -> String {
    format!(
        "UPDATE {} SET {} = {} WHERE rowid = {};",
        quote_identifier(&edit.table),
        quote_identifier(&edit.column),
        quote_value(&edit.new),
        edit.rowid
    )
}

fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn quote_value(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// Whether a read-back cell shows the edit.
///
/// `observed` is the single value queried from the running app after the
/// UPDATE. Surrounding whitespace is ignored because query output pads and
/// terminates rows; the value itself must match - case, inner spaces and all -
/// or the app did not observe the change.
pub fn verify(observed: &str, edit: &CellEdit) -> bool {
    observed.trim() == edit.new.trim()
}

/// One-line overview, e.g. `3 edit(s) across 2 table(s)`.
pub fn summary(edits: &[CellEdit]) -> String {
    let tables: BTreeSet<&str> = edits.iter().map(|edit| edit.table.as_str()).collect();
    format!("{} edit(s) across {} table(s)", edits.len(), tables.len())
}

/// One edit per cell, keeping the last approved value.
///
/// The grid can queue two changes for the same cell (the user corrected the
/// value before applying); the last one is what should be sent.
pub fn dedupe(edits: &[CellEdit]) -> Vec<CellEdit> {
    let mut unique: Vec<CellEdit> = Vec::new();
    for edit in edits {
        match unique.iter_mut().find(|known| {
            known.table == edit.table && known.rowid == edit.rowid && known.column == edit.column
        }) {
            Some(known) => *known = edit.clone(),
            None => unique.push(edit.clone()),
        }
    }
    unique
}

/// Statements for one atomic batch, or the first validation error.
///
/// Every edit is validated before any statement is produced, so a batch with
/// one stale cell writes nothing. The edits run in one transaction; an edit
/// whose old and new values are equal is skipped because it cannot change
/// anything. An all-skipped batch is an error, not an empty transaction.
pub fn plan(edits: &[CellEdit], schema: &[(String, Vec<String>)]) -> Result<Vec<String>, String> {
    let mut statements = Vec::new();
    for edit in dedupe(edits) {
        validate(&edit, schema)?;
        if edit.old == edit.new {
            continue;
        }
        statements.push(sql(&edit));
    }
    if statements.is_empty() {
        return Err("no changes to apply".to_string());
    }
    let mut batch = vec!["BEGIN;".to_string()];
    batch.extend(statements);
    batch.push("COMMIT;".to_string());
    Ok(batch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(table: &str, rowid: i64, column: &str, old: &str, new: &str) -> CellEdit {
        CellEdit {
            table: table.to_string(),
            rowid,
            column: column.to_string(),
            old: old.to_string(),
            new: new.to_string(),
        }
    }

    fn schema() -> Vec<(String, Vec<String>)> {
        vec![(
            "notes".to_string(),
            vec!["title".to_string(), "body".to_string()],
        )]
    }

    #[test]
    fn parse_basic() {
        let edits = parse("notes|1|title|old|new\n");
        assert_eq!(edits, vec![edit("notes", 1, "title", "old", "new")]);
    }

    #[test]
    fn parse_escapes_and_spaces() {
        let edits = parse("notes|2|body|a\\|b| spaced\\n");
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].old, "a|b");
        // Unknown escapes keep the backslash and the character.
        assert_eq!(edits[0].new, " spaced\\n");
    }

    #[test]
    fn parse_skips_malformed() {
        let text = "# comment\nbroken\nnotes|x|title|a|b\n|3|title|a|b\nnotes|4||a|b\n\n";
        assert!(parse(text).is_empty());
    }

    #[test]
    fn validate_accepts_known_cell() {
        assert_eq!(
            validate(&edit("notes", 1, "title", "a", "b"), &schema()),
            Ok(())
        );
    }

    #[test]
    fn validate_rejects_unknown_table() {
        let error = validate(&edit("other", 1, "title", "a", "b"), &schema()).unwrap_err();
        assert!(error.contains("unknown table 'other'"), "{error}");
    }

    #[test]
    fn validate_rejects_unknown_column() {
        let error = validate(&edit("notes", 1, "missing", "a", "b"), &schema()).unwrap_err();
        assert!(error.contains("unknown column 'missing'"), "{error}");
    }

    #[test]
    fn validate_rejects_non_positive_rowid() {
        let error = validate(&edit("notes", 0, "title", "a", "b"), &schema()).unwrap_err();
        assert!(error.contains("rowid must be positive"), "{error}");
    }

    #[test]
    fn sql_escapes_identifiers_and_values() {
        let statement = sql(&edit("my\"table", 5, "col", "old", "O'Brien"));
        assert_eq!(
            statement,
            "UPDATE \"my\"\"table\" SET \"col\" = 'O''Brien' WHERE rowid = 5;"
        );
    }

    #[test]
    fn verify_compares_read_back_value() {
        let change = edit("notes", 1, "title", "old", "new");
        assert!(verify("new\n", &change));
        assert!(verify("  new  ", &change));
        assert!(!verify("old", &change));
        assert!(!verify("New", &change));
    }

    #[test]
    fn summary_counts_tables() {
        let edits = vec![
            edit("notes", 1, "title", "a", "b"),
            edit("notes", 2, "body", "c", "d"),
            edit("users", 1, "name", "e", "f"),
        ];
        assert_eq!(summary(&edits), "3 edit(s) across 2 table(s)");
        assert_eq!(summary(&[]), "0 edit(s) across 0 table(s)");
    }

    #[test]
    fn dedupe_keeps_the_last_value_per_cell() {
        let edits = vec![
            edit("notes", 1, "title", "a", "b"),
            edit("notes", 2, "body", "c", "d"),
            edit("notes", 1, "title", "a", "corrected"),
        ];
        assert_eq!(
            dedupe(&edits),
            vec![
                edit("notes", 1, "title", "a", "corrected"),
                edit("notes", 2, "body", "c", "d"),
            ]
        );
    }

    #[test]
    fn plan_wraps_the_batch_in_one_transaction() {
        let edits = vec![
            edit("notes", 1, "title", "a", "b"),
            edit("notes", 2, "body", "c", "d"),
        ];
        assert_eq!(
            plan(&edits, &schema()).unwrap(),
            vec![
                "BEGIN;".to_string(),
                "UPDATE \"notes\" SET \"title\" = 'b' WHERE rowid = 1;".to_string(),
                "UPDATE \"notes\" SET \"body\" = 'd' WHERE rowid = 2;".to_string(),
                "COMMIT;".to_string(),
            ]
        );
    }

    #[test]
    fn plan_refuses_before_writing_when_one_cell_is_stale() {
        let edits = vec![
            edit("notes", 1, "title", "a", "b"),
            edit("gone", 1, "title", "a", "b"),
        ];
        assert!(plan(&edits, &schema()).is_err());
    }

    #[test]
    fn plan_skips_no_ops_and_empty_batches() {
        let same = vec![edit("notes", 1, "title", "a", "a")];
        assert_eq!(
            plan(&same, &schema()),
            Err("no changes to apply".to_string())
        );
        assert!(plan(&[], &schema()).is_err());

        let mixed = vec![
            edit("notes", 1, "title", "a", "a"),
            edit("notes", 2, "body", "c", "d"),
        ];
        let batch = plan(&mixed, &schema()).unwrap();
        assert_eq!(batch.len(), 3); // BEGIN, one UPDATE, COMMIT
    }
}
