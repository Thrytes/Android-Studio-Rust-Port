//! Offline database inspection over a saved snapshot.
//!
//! A snapshot outlives the device connection: [`parse_snapshot`] records the
//! tables and row counts found in the saved SQL text, and [`query`] runs a
//! small read-only subset against that same text without reopening the
//! database. The SQL scanner is deliberately forgiving - it skips comments,
//! keeps quoted text opaque, and refuses anything that is not a single
//! `SELECT` or `PRAGMA`.
//!
//! This module is self-contained (std only) and never refers to the rest of
//! the crate, so it can be compiled and tested as its own crate root:
//! `rustc --edition 2021 --test src/offlinesnapshot.rs`.

use std::collections::BTreeMap;

/// A saved database snapshot.
///
/// `tables` is sorted by table name and stores the number of `INSERT INTO`
/// statements seen for each table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub path: String,
    pub tables: Vec<(String, u64)>,
}

/// Read table names and row counts out of a saved SQL snapshot.
///
/// Tables come from `CREATE TABLE` and counts from `INSERT INTO`
/// occurrences. A table that only appears in an insert is still kept: the
/// snapshot should not hide data just because its schema statement was lost.
pub fn parse_snapshot(path: &str, text: &str) -> Snapshot {
    let tokens = lex(text);
    let mut tables: BTreeMap<String, u64> = BTreeMap::new();
    let mut index = 0;

    while index < tokens.len() {
        if is_word(tokens.get(index), "CREATE") && is_word(tokens.get(index + 1), "TABLE") {
            let mut next = index + 2;
            if is_word(tokens.get(next), "IF")
                && is_word(tokens.get(next + 1), "NOT")
                && is_word(tokens.get(next + 2), "EXISTS")
            {
                next += 3;
            }
            if let Some((name, _)) = table_ref(&tokens, next) {
                tables.entry(name).or_insert(0);
            }
        } else if is_word(tokens.get(index), "INSERT") && is_word(tokens.get(index + 1), "INTO")
        {
            if let Some((name, _)) = table_ref(&tokens, index + 2) {
                *tables.entry(name).or_insert(0) += 1;
            }
        }
        index += 1;
    }

    Snapshot {
        path: path.to_owned(),
        tables: tables.into_iter().collect(),
    }
}

/// Row count recorded for `table`, or `None` when the snapshot has no such table.
pub fn table_rows(snapshot: &Snapshot, table: &str) -> Option<u64> {
    snapshot
        .tables
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(table))
        .map(|(_, rows)| *rows)
}

/// True when `sql` is one statement starting with `SELECT` or `PRAGMA`.
///
/// A second statement is rejected even when it also looks harmless: the query
/// console must not be able to smuggle a write in after a read.
pub fn read_only(sql: &str) -> bool {
    // Leading semicolons are empty statements, not a reason to reject the query.
    let trimmed = sql.trim_start_matches(|ch: char| ch.is_whitespace() || ch == ';');
    let tokens = lex(trimmed);
    let keyword = match tokens.first() {
        Some(Token::Word(word)) => word,
        _ => return false,
    };
    if !matches!(keyword.to_ascii_uppercase().as_str(), "SELECT" | "PRAGMA") {
        return false;
    }

    let mut after_semicolon = false;
    for token in &tokens {
        if matches!(token, Token::Symbol(';')) {
            after_semicolon = true;
        } else if after_semicolon {
            return false;
        }
    }
    true
}

/// Run a supported read-only query against the saved snapshot text.
///
/// Supported forms are `SELECT * FROM <table>`, `SELECT COUNT(*) FROM
/// <table>`, and `SELECT <columns> FROM <table> WHERE <column> = '<value>'`.
/// Multi-column rows are returned pipe-separated, matching the inspector's
/// table text format. The snapshot decides whether a table exists, while the
/// rows themselves come from `text`.
pub fn query(text: &str, snapshot: &Snapshot, sql: &str) -> Result<Vec<String>, String> {
    if !read_only(sql) {
        return Err("query is not read-only".to_string());
    }

    let tokens = lex(sql);
    if !is_word(tokens.first(), "SELECT") {
        return Err("only SELECT queries are supported".to_string());
    }
    let from = find_keyword(&tokens, "FROM", 1)
        .ok_or_else(|| "query has no FROM clause".to_string())?;
    let (table, _) = table_ref(&tokens, from + 1)
        .ok_or_else(|| "query has no table name".to_string())?;
    if table_rows(snapshot, &table).is_none() {
        return Err(format!("table not found: {table}"));
    }

    let data = parse_table_data(text);
    let table_data = data
        .get(&table.to_ascii_lowercase())
        .cloned()
        .unwrap_or_default();

    let select = &tokens[1..from];
    let condition = match find_keyword(&tokens, "WHERE", from + 2) {
        Some(where_at) => Some(parse_condition(&tokens[where_at + 1..])?),
        None => None,
    };

    let mut filtered = Vec::new();
    for row in &table_data.rows {
        if let Some((column, value)) = &condition {
            let index = column_index(&table_data.columns, column)
                .ok_or_else(|| format!("column not found: {column}"))?;
            if row.get(index) != Some(value) {
                continue;
            }
        }
        filtered.push(row);
    }

    if is_count_star(select) {
        return Ok(vec![filtered.len().to_string()]);
    }

    let columns = select_columns(select, &table_data.columns)?;
    let mut out = Vec::new();
    for row in filtered {
        let mut cells = Vec::with_capacity(columns.len());
        for column in &columns {
            let index = column_index(&table_data.columns, column)
                .ok_or_else(|| format!("column not found: {column}"))?;
            cells.push(row.get(index).cloned().unwrap_or_default());
        }
        out.push(cells.join("|"));
    }
    Ok(out)
}

/// Shell command that copies one database out of an app's private storage.
pub fn command(serial: &str, package: &str, database: &str) -> String {
    format!("adb -s {serial} shell run-as {package} cat databases/{database}")
}

/// One-line table and row totals, e.g. `2 table(s), 40 row(s)`.
pub fn summary(snapshot: &Snapshot) -> String {
    let rows: u64 = snapshot.tables.iter().map(|(_, count)| *count).sum();
    format!("{} table(s), {} row(s)", snapshot.tables.len(), rows)
}

/// SQL text split into words, quoted values and punctuation.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    /// A bare word, number, or quoted identifier (quotes removed).
    Word(String),
    /// A single-quoted string literal (quotes removed).
    Literal(String),
    /// One punctuation character.
    Symbol(char),
}

/// Tokenize SQL while keeping comments and quoted text opaque.
fn lex(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0;

    while index < chars.len() {
        let current = chars[index];
        if current.is_whitespace() {
            index += 1;
        } else if current == '-' && chars.get(index + 1) == Some(&'-') {
            index += 2;
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
        } else if current == '/' && chars.get(index + 1) == Some(&'*') {
            index += 2;
            while index + 1 < chars.len()
                && !(chars[index] == '*' && chars[index + 1] == '/')
            {
                index += 1;
            }
            index = (index + 2).min(chars.len());
        } else if current == '\'' {
            let (value, next) = quoted(&chars, index, '\'');
            tokens.push(Token::Literal(value));
            index = next;
        } else if matches!(current, '"' | '`' | '[') {
            let close = if current == '[' { ']' } else { current };
            let (value, next) = quoted(&chars, index, close);
            tokens.push(Token::Word(value));
            index = next;
        } else if is_bare(current) {
            let start = index;
            while index < chars.len() && is_bare(chars[index]) {
                index += 1;
            }
            tokens.push(Token::Word(chars[start..index].iter().collect()));
        } else {
            tokens.push(Token::Symbol(current));
            index += 1;
        }
    }
    tokens
}

/// Read a quoted run, unescaping a doubled closing quote.
fn quoted(chars: &[char], start: usize, close: char) -> (String, usize) {
    let mut value = String::new();
    let mut index = start + 1;
    while index < chars.len() {
        if chars[index] == close {
            if chars.get(index + 1) == Some(&close) {
                value.push(close);
                index += 2;
            } else {
                index += 1;
                break;
            }
        } else {
            value.push(chars[index]);
            index += 1;
        }
    }
    (value, index)
}

/// Characters that stay together as one bare token.
fn is_bare(ch: char) -> bool {
    !ch.is_whitespace()
        && !matches!(
            ch,
            '(' | ')' | ',' | ';' | '=' | '*' | '.' | '\'' | '"' | '`' | '[' | ']'
        )
}

fn is_word(token: Option<&Token>, word: &str) -> bool {
    matches!(token, Some(Token::Word(text)) if text.eq_ignore_ascii_case(word))
}

fn word_at(tokens: &[Token], index: usize) -> Option<String> {
    match tokens.get(index) {
        Some(Token::Word(word)) => Some(word.clone()),
        _ => None,
    }
}

/// Table name at `index`, including a `schema.` prefix, plus the index after it.
fn table_ref(tokens: &[Token], index: usize) -> Option<(String, usize)> {
    let mut name = word_at(tokens, index)?;
    let mut next = index + 1;
    while matches!(tokens.get(next), Some(Token::Symbol('.'))) {
        match word_at(tokens, next + 1) {
            Some(segment) => {
                name = segment;
                next += 2;
            }
            None => break,
        }
    }
    Some((name, next))
}

fn find_keyword(tokens: &[Token], word: &str, start: usize) -> Option<usize> {
    (start..tokens.len()).find(|&index| is_word(tokens.get(index), word))
}

/// One table's columns and parsed rows.
#[derive(Debug, Clone, Default)]
struct TableData {
    columns: Vec<String>,
    rows: Vec<Vec<String>>,
}

/// Parse the schema and insert statements in a snapshot text.
///
/// Schema is read first so an insert without a column list can still be
/// assigned the declared column names.
fn parse_table_data(text: &str) -> BTreeMap<String, TableData> {
    let tokens = lex(text);
    let statements = split_statements(&tokens);
    let mut data: BTreeMap<String, TableData> = BTreeMap::new();

    for statement in &statements {
        parse_create(statement, &mut data);
    }
    for statement in &statements {
        parse_insert(statement, &mut data);
    }
    data
}

fn split_statements(tokens: &[Token]) -> Vec<&[Token]> {
    let mut statements = Vec::new();
    let mut start = 0;
    for (index, token) in tokens.iter().enumerate() {
        if matches!(token, Token::Symbol(';')) {
            statements.push(&tokens[start..index]);
            start = index + 1;
        }
    }
    statements.push(&tokens[start..]);
    statements.retain(|statement| !statement.is_empty());
    statements
}

fn parse_create(statement: &[Token], data: &mut BTreeMap<String, TableData>) {
    if !is_word(statement.first(), "CREATE") {
        return;
    }
    let mut index = 1;
    if is_word(statement.get(index), "TEMP") || is_word(statement.get(index), "TEMPORARY") {
        index += 1;
    }
    if !is_word(statement.get(index), "TABLE") {
        return;
    }
    index += 1;
    if is_word(statement.get(index), "IF")
        && is_word(statement.get(index + 1), "NOT")
        && is_word(statement.get(index + 2), "EXISTS")
    {
        index += 3;
    }
    let Some((name, after_name)) = table_ref(statement, index) else {
        return;
    };
    let Some(open) = (after_name..statement.len())
        .find(|&at| matches!(statement.get(at), Some(Token::Symbol('('))))
    else {
        return;
    };
    let Some(close) = matching_paren(statement, open) else {
        return;
    };
    let columns = parse_columns(&statement[open + 1..close]);
    if !columns.is_empty() {
        data.entry(name.to_ascii_lowercase()).or_default().columns = columns;
    }
}

fn parse_columns(tokens: &[Token]) -> Vec<String> {
    let mut columns = Vec::new();
    for part in split_top_level(tokens) {
        let Some(Token::Word(name)) = part.first() else {
            continue;
        };
        if is_constraint(name) {
            continue;
        }
        columns.push(name.clone());
    }
    columns
}

fn is_constraint(word: &str) -> bool {
    matches!(
        word.to_ascii_uppercase().as_str(),
        "CONSTRAINT" | "PRIMARY" | "UNIQUE" | "CHECK" | "FOREIGN"
    )
}

fn matching_paren(tokens: &[Token], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match token {
            Token::Symbol('(') => depth += 1,
            Token::Symbol(')') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_insert(statement: &[Token], data: &mut BTreeMap<String, TableData>) {
    if !is_word(statement.first(), "INSERT") {
        return;
    }
    let Some(into) = find_keyword(statement, "INTO", 1) else {
        return;
    };
    let Some((name, mut index)) = table_ref(statement, into + 1) else {
        return;
    };

    let mut insert_columns = None;
    if matches!(statement.get(index), Some(Token::Symbol('('))) {
        let Some(close) = matching_paren(statement, index) else {
            return;
        };
        insert_columns = Some(parse_columns(&statement[index + 1..close]));
        index = close + 1;
    }

    let Some(values) = find_keyword(statement, "VALUES", index) else {
        return;
    };
    let mut tuples = Vec::new();
    index = values + 1;
    while index < statement.len() {
        if !matches!(statement.get(index), Some(Token::Symbol('('))) {
            index += 1;
            continue;
        }
        let Some(close) = matching_paren(statement, index) else {
            break;
        };
        let tuple = split_top_level(&statement[index + 1..close])
            .into_iter()
            .map(value_text)
            .collect();
        tuples.push(tuple);
        index = close + 1;
        if matches!(statement.get(index), Some(Token::Symbol(','))) {
            index += 1;
        } else {
            break;
        }
    }

    let table = data.entry(name.to_ascii_lowercase()).or_default();
    for tuple in tuples {
        add_row(table, insert_columns.as_deref(), tuple);
    }
}

/// Place one inserted tuple into the table's column order.
fn add_row(table: &mut TableData, insert_columns: Option<&[String]>, values: Vec<String>) {
    if let Some(columns) = insert_columns {
        if table.columns.is_empty() {
            table.columns = columns.to_vec();
        } else {
            for column in columns {
                if column_index(&table.columns, column).is_none() {
                    table.columns.push(column.clone());
                }
            }
        }
        let mut row = vec![String::new(); table.columns.len()];
        for (column, value) in columns.iter().zip(values) {
            if let Some(index) = column_index(&table.columns, column) {
                row[index] = value;
            }
        }
        table.rows.push(row);
    } else {
        if table.columns.len() < values.len() {
            for index in table.columns.len()..values.len() {
                table.columns.push(format!("column{}", index + 1));
            }
        }
        let mut row = values;
        row.resize(table.columns.len(), String::new());
        table.rows.push(row);
    }
}

fn value_text(tokens: &[Token]) -> String {
    let mut out = String::new();
    for token in tokens {
        match token {
            Token::Word(text) | Token::Literal(text) => out.push_str(text),
            Token::Symbol(ch) => out.push(*ch),
        }
    }
    out
}

fn split_top_level(tokens: &[Token]) -> Vec<&[Token]> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Token::Symbol('(') => depth += 1,
            Token::Symbol(')') => depth = depth.saturating_sub(1),
            Token::Symbol(',') if depth == 0 => {
                parts.push(&tokens[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&tokens[start..]);
    parts.retain(|part| !part.is_empty());
    parts
}

fn column_index(columns: &[String], name: &str) -> Option<usize> {
    columns
        .iter()
        .position(|column| column.eq_ignore_ascii_case(name))
}

fn is_count_star(select: &[Token]) -> bool {
    let mut tokens = select
        .iter()
        .filter(|token| !matches!(token, Token::Symbol(';')));
    matches!(tokens.next(), Some(Token::Word(word)) if word.eq_ignore_ascii_case("COUNT"))
        && matches!(tokens.next(), Some(Token::Symbol('(')))
        && matches!(tokens.next(), Some(Token::Symbol('*')))
        && matches!(tokens.next(), Some(Token::Symbol(')')))
        && tokens.next().is_none()
}

fn select_columns(select: &[Token], all: &[String]) -> Result<Vec<String>, String> {
    let mut columns = Vec::new();
    for part in split_top_level(select) {
        if part.len() == 1 && matches!(part[0], Token::Symbol('*')) {
            columns.extend(all.iter().cloned());
            continue;
        }
        let name = part
            .iter()
            .rev()
            .find_map(|token| match token {
                Token::Word(word) => Some(word.clone()),
                _ => None,
            })
            .ok_or_else(|| "unsupported SELECT expression".to_string())?;
        columns.push(name);
    }
    Ok(columns)
}

fn parse_condition(tokens: &[Token]) -> Result<(String, String), String> {
    let equals = tokens
        .iter()
        .position(|token| matches!(token, Token::Symbol('=')))
        .ok_or_else(|| "WHERE needs an = comparison".to_string())?;
    let column = tokens[..equals]
        .iter()
        .rev()
        .find_map(|token| match token {
            Token::Word(word) => Some(word.clone()),
            _ => None,
        })
        .ok_or_else(|| "WHERE needs a column".to_string())?;
    let rest = &tokens[equals + 1..];
    let end = rest
        .iter()
        .position(|token| {
            matches!(token, Token::Symbol(';'))
                || is_word(Some(token), "AND")
                || is_word(Some(token), "OR")
                || is_word(Some(token), "ORDER")
                || is_word(Some(token), "LIMIT")
        })
        .unwrap_or(rest.len());
    if end == 0 {
        return Err("WHERE needs a value".to_string());
    }
    Ok((column, value_text(&rest[..end])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> &'static str {
        "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);\n\
         INSERT INTO users VALUES (1, 'Ada');\n\
         INSERT INTO users VALUES (2, 'Bob');\n\
         CREATE TABLE notes (id INTEGER, body TEXT);\n\
         INSERT INTO notes VALUES (1, 'hello');\n"
    }

    fn snapshot() -> Snapshot {
        parse_snapshot("app.db", sample())
    }

    #[test]
    fn parse_two_tables_sorted() {
        let snapshot = snapshot();
        let names: Vec<&str> = snapshot
            .tables
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(names, vec!["notes", "users"]);
    }

    #[test]
    fn row_count_comes_from_inserts() {
        assert_eq!(table_rows(&snapshot(), "users"), Some(2));
    }

    #[test]
    fn table_rows_found_and_missing() {
        let snapshot = snapshot();
        assert_eq!(table_rows(&snapshot, "notes"), Some(1));
        assert_eq!(table_rows(&snapshot, "missing"), None);
    }

    #[test]
    fn read_only_accepts_select_and_pragma_only() {
        assert!(read_only("SELECT * FROM users"));
        assert!(read_only("  pragma table_info(users);"));
        assert!(!read_only("DELETE FROM users"));
        assert!(!read_only("SELECT 1; DROP TABLE users"));
        assert!(!read_only(""));
    }

    #[test]
    fn query_count() {
        let rows = query(sample(), &snapshot(), "SELECT COUNT(*) FROM users").unwrap();
        assert_eq!(rows, vec!["2"]);
    }

    #[test]
    fn query_where() {
        let rows = query(
            sample(),
            &snapshot(),
            "SELECT name FROM users WHERE id = '2'",
        )
        .unwrap();
        assert_eq!(rows, vec!["Bob"]);
    }

    #[test]
    fn query_star_is_pipe_separated() {
        let rows = query(sample(), &snapshot(), "SELECT * FROM users").unwrap();
        assert_eq!(rows, vec!["1|Ada", "2|Bob"]);
    }

    #[test]
    fn query_missing_table_is_an_error() {
        assert!(query(sample(), &snapshot(), "SELECT * FROM missing").is_err());
    }

    #[test]
    fn query_non_readonly_is_an_error() {
        assert!(query(sample(), &snapshot(), "DELETE FROM users").is_err());
    }

    #[test]
    fn command_copies_the_database() {
        assert_eq!(
            command("emulator-5554", "com.example.notes", "notes.db"),
            "adb -s emulator-5554 shell run-as com.example.notes cat databases/notes.db"
        );
    }

    #[test]
    fn summary_counts_tables_and_rows() {
        let snapshot = Snapshot {
            path: "app.db".to_string(),
            tables: vec![
                ("notes".to_string(), 20),
                ("users".to_string(), 20),
            ],
        };
        assert_eq!(summary(&snapshot), "2 table(s), 40 row(s)");
    }

    #[test]
    fn empty_text_has_no_tables() {
        let snapshot = parse_snapshot("empty.db", "");
        assert_eq!(snapshot.path, "empty.db");
        assert!(snapshot.tables.is_empty());
        assert_eq!(summary(&snapshot), "0 table(s), 0 row(s)");
    }
}
