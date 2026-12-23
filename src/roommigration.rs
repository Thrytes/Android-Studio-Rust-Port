//! Room schema migration testing for the Database Inspector.
//!
//! Room exports the schema of every database version as JSON. This module
//! reads two exported schemas - the one shipped with the app and the one the
//! migration should produce - and derives the migration fixture: which columns
//! are missing, which were dropped, and the helper calls a migration test needs.
//!
//! Everything here is `std` only and never refers to the rest of the crate, so
//! the module can be compiled and tested on its own:
//! `rustc --edition 2021 --test src/roommigration.rs`.

/// One exported Room schema: a version and its tables.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schema {
    /// Schema version, e.g. `2`.
    pub version: u32,
    /// Table name -> column names, in the order the export lists them.
    pub tables: Vec<(String, Vec<String>)>,
}

/// Parse an exported schema document.
///
/// The export is JSON, but only the `version` and `tables` keys matter here, so
/// a small scanner reads them instead of a full JSON parser: quoted keys are
/// matched, `tables` is read as an array of `{ "name": ..., "columns": [...] }`
/// objects, and everything else is skipped. Table and column order are kept as
/// written. Malformed input yields whatever could be understood.
pub fn parse_schema(text: &str) -> Schema {
    let mut schema = Schema {
        version: 0,
        tables: Vec::new(),
    };
    let mut pos = 0;
    while let Some((key, value_start)) = next_key(text, pos) {
        match key.as_str() {
            "version" => {
                if let Some((version, after)) = read_u32(text, value_start) {
                    schema.version = version;
                    pos = after;
                    continue;
                }
            }
            "tables" => {
                let (tables, after) = read_tables(text, value_start);
                schema.tables = tables;
                pos = after;
                continue;
            }
            _ => {}
        }
        // Unknown or malformed value: resume after the key so the scan advances.
        pos = value_start;
    }
    schema
}

/// Columns present in `to` but not in `from`, as `table.column`, sorted.
///
/// A table that only exists in `to` contributes all of its columns. The output
/// is the list of `ALTER TABLE ... ADD COLUMN` statements a migration owes.
pub fn missing_columns(from: &Schema, to: &Schema) -> Vec<String> {
    let mut missing = Vec::new();
    for (table, columns) in &to.tables {
        let existing = columns_of(from, table).unwrap_or(&[]);
        for column in columns {
            if !existing.iter().any(|known| known == column) {
                missing.push(format!("{table}.{column}"));
            }
        }
    }
    missing.sort();
    missing
}

/// Columns present in `from` but gone from `to`, as `table.column`, sorted.
///
/// A table removed between versions contributes all of its columns. Room
/// rejects destructive migrations without an explicit migration body, so this
/// list is what the fixture must account for.
pub fn extra_columns(from: &Schema, to: &Schema) -> Vec<String> {
    let mut extra = Vec::new();
    for (table, columns) in &from.tables {
        let remaining = columns_of(to, table).unwrap_or(&[]);
        for column in columns {
            if !remaining.iter().any(|known| known == column) {
                extra.push(format!("{table}.{column}"));
            }
        }
    }
    extra.sort();
    extra
}

/// Check that `to` is a later version than `from`.
///
/// A migration fixture only makes sense when the target version is newer;
/// equal versions mean no migration path exists.
pub fn validate(from: &Schema, to: &Schema) -> Result<(), String> {
    if to.version <= from.version {
        return Err(format!(
            "target version {} must be greater than source version {}",
            to.version, from.version
        ));
    }
    Ok(())
}

/// Lines for an instrumented Room migration test.
///
/// The first two lines open a test database at the source version and run the
/// migrations up to the target version. Every missing column then gets one
/// assertion line, so a failing test names the column a migration forgot.
pub fn test_plan(from: &Schema, to: &Schema) -> Vec<String> {
    let mut plan = vec![
        format!("helper.createDatabase(\"test.db\", {})", from.version),
        format!(
            "helper.runMigrationsAndValidate(\"test.db\", {})",
            to.version
        ),
    ];
    for column in missing_columns(from, to) {
        plan.push(format!("migration must add {column}"));
    }
    plan
}

/// One-line migration summary, e.g. `v1 -> v2: 1 table(s), 1 missing column(s)`.
///
/// The table count comes from the target schema because that is what the
/// migration produces.
pub fn summary(from: &Schema, to: &Schema) -> String {
    format!(
        "v{} -> v{}: {} table(s), {} missing column(s)",
        from.version,
        to.version,
        to.tables.len(),
        missing_columns(from, to).len()
    )
}

/// Columns of one table, or `None` when the table is absent.
fn columns_of<'a>(schema: &'a Schema, table: &str) -> Option<&'a [String]> {
    schema
        .tables
        .iter()
        .find(|(name, _)| name == table)
        .map(|(_, columns)| columns.as_slice())
}

/// Find the next `"key":` pair at or after `from`, returning the key and the
/// position just past the colon.
fn next_key(text: &str, from: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let (key, after) = read_string(text, i)?;
            let j = skip_ws(bytes, after);
            if j < bytes.len() && bytes[j] == b':' {
                return Some((key, j + 1));
            }
            // A quoted value, not a key: keep looking after it.
            i = after;
        } else {
            i += 1;
        }
    }
    None
}

/// Read the `[...]` array of table objects at `from`.
fn read_tables(text: &str, from: usize) -> (Vec<(String, Vec<String>)>, usize) {
    let bytes = text.as_bytes();
    let mut i = skip_ws(bytes, from);
    let mut tables = Vec::new();
    if i >= bytes.len() || bytes[i] != b'[' {
        return (tables, i);
    }
    i += 1;
    loop {
        i = skip_ws(bytes, i);
        if i >= bytes.len() {
            break;
        }
        match bytes[i] {
            b']' => {
                i += 1;
                break;
            }
            b',' => i += 1,
            b'{' => {
                let (table, after) = read_table(text, i + 1);
                tables.push(table);
                i = after;
            }
            _ => i += 1,
        }
    }
    (tables, i)
}

/// Read one `{ "name": ..., "columns": [...] }` table object body.
fn read_table(text: &str, from: usize) -> ((String, Vec<String>), usize) {
    let bytes = text.as_bytes();
    let mut i = from;
    let mut name = String::new();
    let mut columns = Vec::new();
    while i < bytes.len() {
        i = skip_ws(bytes, i);
        if i >= bytes.len() {
            break;
        }
        match bytes[i] {
            b'}' => {
                i += 1;
                break;
            }
            b'"' => {
                let Some((key, after)) = read_string(text, i) else {
                    i += 1;
                    continue;
                };
                let mut j = skip_ws(bytes, after);
                if j < bytes.len() && bytes[j] == b':' {
                    j = skip_ws(bytes, j + 1);
                    match key.as_str() {
                        "name" => {
                            if let Some((value, end)) = read_string(text, j) {
                                name = value;
                                j = end;
                            }
                        }
                        "columns" => {
                            let (values, end) = read_string_array(text, j);
                            columns = values;
                            j = end;
                        }
                        _ => {}
                    }
                    i = j;
                } else {
                    i = after;
                }
            }
            _ => i += 1,
        }
    }
    ((name, columns), i)
}

/// Read a `[...]` array of strings at `from`.
fn read_string_array(text: &str, from: usize) -> (Vec<String>, usize) {
    let bytes = text.as_bytes();
    let mut i = skip_ws(bytes, from);
    let mut values = Vec::new();
    if i >= bytes.len() || bytes[i] != b'[' {
        return (values, i);
    }
    i += 1;
    loop {
        i = skip_ws(bytes, i);
        if i >= bytes.len() {
            break;
        }
        match bytes[i] {
            b']' => {
                i += 1;
                break;
            }
            b',' => i += 1,
            b'"' => match read_string(text, i) {
                Some((value, after)) => {
                    values.push(value);
                    i = after;
                }
                None => break,
            },
            _ => i += 1,
        }
    }
    (values, i)
}

/// Read one quoted string at `from`, decoding the common escapes.
///
/// `\uXXXX` escapes are kept as their visible characters; Room schema names
/// are plain ASCII, so that is enough for this scanner.
fn read_string(text: &str, from: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    let mut i = skip_ws(bytes, from);
    if i >= bytes.len() || bytes[i] != b'"' {
        return None;
    }
    i += 1;
    let mut out = String::new();
    while i < bytes.len() {
        let c = text[i..].chars().next()?;
        match c {
            '"' => return Some((out, i + 1)),
            '\\' => {
                i += 1;
                let escaped = text[i..].chars().next()?;
                match escaped {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    other => out.push(other),
                }
                i += escaped.len_utf8();
            }
            other => {
                out.push(other);
                i += other.len_utf8();
            }
        }
    }
    None
}

/// Read an unsigned decimal number at `from`.
fn read_u32(text: &str, from: usize) -> Option<(u32, usize)> {
    let bytes = text.as_bytes();
    let start = skip_ws(bytes, from);
    let mut end = start;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    if end == start {
        return None;
    }
    text[start..end].parse().ok().map(|value| (value, end))
}

/// Skip ASCII whitespace starting at `from`.
fn skip_ws(bytes: &[u8], from: usize) -> usize {
    let mut i = from;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(name: &str, columns: &[&str]) -> (String, Vec<String>) {
        (
            name.to_string(),
            columns.iter().map(|column| column.to_string()).collect(),
        )
    }

    fn users_v1() -> Schema {
        Schema {
            version: 1,
            tables: vec![table("users", &["id", "name"])],
        }
    }

    fn users_v2() -> Schema {
        Schema {
            version: 2,
            tables: vec![table("users", &["id", "name", "updated_at"])],
        }
    }

    #[test]
    fn parses_two_tables_in_order() {
        let text = r#"{
            "version": 2,
            "tables": [
                { "name": "users", "columns": ["id", "name"] },
                { "name": "posts", "columns": ["id", "user_id", "title"] }
            ]
        }"#;
        let schema = parse_schema(text);
        assert_eq!(schema.version, 2);
        assert_eq!(
            schema.tables,
            vec![
                table("users", &["id", "name"]),
                table("posts", &["id", "user_id", "title"]),
            ]
        );
    }

    #[test]
    fn missing_columns_lists_added_columns() {
        assert_eq!(
            missing_columns(&users_v1(), &users_v2()),
            vec!["users.updated_at".to_string()]
        );
    }

    #[test]
    fn extra_columns_lists_removed_columns() {
        assert_eq!(
            extra_columns(&users_v2(), &users_v1()),
            vec!["users.updated_at".to_string()]
        );
    }

    #[test]
    fn validate_accepts_newer_version() {
        assert_eq!(validate(&users_v1(), &users_v2()), Ok(()));
    }

    #[test]
    fn validate_rejects_same_version() {
        let error = validate(&users_v2(), &users_v2()).unwrap_err();
        assert!(error.contains("must be greater"), "{error}");
    }

    #[test]
    fn test_plan_has_helper_calls_and_column_lines() {
        assert_eq!(
            test_plan(&users_v1(), &users_v2()),
            vec![
                "helper.createDatabase(\"test.db\", 1)".to_string(),
                "helper.runMigrationsAndValidate(\"test.db\", 2)".to_string(),
                "migration must add users.updated_at".to_string(),
            ]
        );
    }

    #[test]
    fn summary_counts_tables_and_missing_columns() {
        assert_eq!(
            summary(&users_v1(), &users_v2()),
            "v1 -> v2: 1 table(s), 1 missing column(s)"
        );
    }

    #[test]
    fn empty_schema_parses_and_compares_clean() {
        let empty = parse_schema("");
        assert_eq!(empty.version, 0);
        assert!(empty.tables.is_empty());
        assert!(missing_columns(&empty, &empty).is_empty());
        assert!(extra_columns(&empty, &empty).is_empty());
        assert_eq!(
            summary(&empty, &empty),
            "v0 -> v0: 0 table(s), 0 missing column(s)"
        );
    }
}
