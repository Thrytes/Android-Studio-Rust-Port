//! Database schema browsing for the Database Inspector.
//!
//! A selected database arrives as its SQL dump. This module turns that text
//! into a small tree model - tables, their columns and indexes - so the
//! inspector can expand one table at a time without holding a live connection.
//! The parser is deliberately forgiving: it understands `CREATE TABLE` and
//! `CREATE INDEX` statements and ignores everything else.
//!
//! Everything here is `std` only and never refers to the rest of the crate, so
//! the module can be compiled and tested on its own:
//! `rustc --edition 2021 --test src/dbschema.rs`.

/// One column of a table, as declared in the schema dump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub ty: String,
    pub primary: bool,
}

/// One table with its columns in declaration order and its index names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub name: String,
    pub columns: Vec<Column>,
    pub indexes: Vec<String>,
}

/// Parse `CREATE TABLE` and `CREATE INDEX` statements out of a schema dump.
///
/// Table names are sorted case-insensitively, indexes are attached to the
/// table they name, and each table's indexes are sorted. Unknown statements,
/// constraints other than primary keys, and indexes for missing tables are
/// ignored. Malformed input yields whatever could be understood instead of
/// panicking.
pub fn parse_sql(text: &str) -> Vec<Table> {
    let tokens = lex(text);
    let mut tables = Vec::new();
    let mut indexes = Vec::new();

    for statement in statements(&tokens) {
        parse_statement(statement, &mut tables, &mut indexes);
    }

    // A dump can list indexes before the tables they belong to, so attach
    // them only after every statement has been seen.
    for (table_name, index_name) in indexes {
        if let Some(table) = tables
            .iter_mut()
            .find(|table| table.name.eq_ignore_ascii_case(&table_name))
        {
            table.indexes.push(index_name);
        }
    }

    for table in &mut tables {
        table.indexes.sort();
    }
    tables.sort_by(|left, right| {
        left.name
            .to_ascii_lowercase()
            .cmp(&right.name.to_ascii_lowercase())
            .then_with(|| left.name.cmp(&right.name))
    });
    tables
}

/// Flatten the schema into expandable tree rows as `(depth, label)`.
///
/// A table is depth 0; its columns and indexes are depth 1. Primary-key
/// columns carry a trailing `PK`, and index rows are prefixed with `index`.
pub fn tree(tables: &[Table]) -> Vec<(usize, String)> {
    let mut rows = Vec::new();
    for table in tables {
        rows.push((0, table.name.clone()));
        for column in &table.columns {
            let mut label = column.name.clone();
            if !column.ty.is_empty() {
                label.push(' ');
                label.push_str(&column.ty);
            }
            if column.primary {
                label.push_str(" PK");
            }
            rows.push((1, label));
        }
        for index in &table.indexes {
            rows.push((1, format!("index {index}")));
        }
    }
    rows
}

/// Find a table by name, ignoring ASCII case.
pub fn find<'a>(tables: &'a [Table], name: &str) -> Option<&'a Table> {
    tables
        .iter()
        .find(|table| table.name.eq_ignore_ascii_case(name))
}

/// Columns of the named table, or an empty vector when the table is missing.
pub fn columns_of<'a>(tables: &'a [Table], name: &str) -> Vec<&'a Column> {
    match find(tables, name) {
        Some(table) => table.columns.iter().collect(),
        None => Vec::new(),
    }
}

/// One-line counts for the schema header.
pub fn summary(tables: &[Table]) -> String {
    let columns: usize = tables.iter().map(|table| table.columns.len()).sum();
    let indexes: usize = tables.iter().map(|table| table.indexes.len()).sum();
    format!(
        "{} table(s), {} column(s), {} index(es)",
        tables.len(),
        columns,
        indexes
    )
}

/// Column names in declaration order.
pub fn column_names(table: &Table) -> Vec<String> {
    table
        .columns
        .iter()
        .map(|column| column.name.clone())
        .collect()
}

/// A SQL token. Quoted identifiers keep their content but lose the quotes.
#[derive(Debug, Clone)]
enum Token {
    Word(String),
    Symbol(char),
}

fn is_word(token: &Token, word: &str) -> bool {
    matches!(token, Token::Word(text) if text.eq_ignore_ascii_case(word))
}

fn is_symbol(token: &Token, symbol: char) -> bool {
    matches!(token, Token::Symbol(found) if *found == symbol)
}

/// Split SQL into words and punctuation while keeping quoted text and
/// comments opaque, so a comma or semicolon inside them is never a separator.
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
            let mut value = String::new();
            index += 1;
            while index < chars.len() {
                if chars[index] == '\'' {
                    if chars.get(index + 1) == Some(&'\'') {
                        value.push('\'');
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
            // Keep the quotes so a literal never looks like a keyword.
            tokens.push(Token::Word(format!("'{value}'")));
        } else if current == '"' || current == '`' || current == '[' {
            let close = if current == '[' { ']' } else { current };
            let mut value = String::new();
            index += 1;
            while index < chars.len() {
                if chars[index] == close {
                    if close != ']' && chars.get(index + 1) == Some(&close) {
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
            tokens.push(Token::Word(value));
        } else if current.is_alphanumeric() || current == '_' || current == '$' {
            let start = index;
            while index < chars.len()
                && (chars[index].is_alphanumeric()
                    || chars[index] == '_'
                    || chars[index] == '$')
            {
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

/// Slice a token stream into statements at top-level semicolons.
fn statements(tokens: &[Token]) -> Vec<&[Token]> {
    let mut result = Vec::new();
    let mut start = 0;
    for (index, token) in tokens.iter().enumerate() {
        if is_symbol(token, ';') {
            if index > start {
                result.push(&tokens[start..index]);
            }
            start = index + 1;
        }
    }
    if start < tokens.len() {
        result.push(&tokens[start..]);
    }
    result
}

fn parse_statement(
    tokens: &[Token],
    tables: &mut Vec<Table>,
    indexes: &mut Vec<(String, String)>,
) {
    let mut index = 0;
    if !tokens
        .get(index)
        .is_some_and(|token| is_word(token, "CREATE"))
    {
        return;
    }
    index += 1;

    // `CREATE TEMP TABLE` and `CREATE TEMPORARY TABLE` are common in dumps.
    if tokens
        .get(index)
        .is_some_and(|token| is_word(token, "TEMP") || is_word(token, "TEMPORARY"))
    {
        index += 1;
    }
    if tokens
        .get(index)
        .is_some_and(|token| is_word(token, "UNIQUE"))
    {
        index += 1;
    }

    if tokens
        .get(index)
        .is_some_and(|token| is_word(token, "TABLE"))
    {
        parse_table(tokens, index + 1, tables);
    } else if tokens
        .get(index)
        .is_some_and(|token| is_word(token, "INDEX"))
    {
        parse_index(tokens, index + 1, indexes);
    }
}

fn skip_if_not_exists(tokens: &[Token], index: &mut usize) {
    if tokens.get(*index).is_some_and(|token| is_word(token, "IF"))
        && tokens
            .get(*index + 1)
            .is_some_and(|token| is_word(token, "NOT"))
        && tokens
            .get(*index + 2)
            .is_some_and(|token| is_word(token, "EXISTS"))
    {
        *index += 3;
    }
}

/// Read a possibly schema-qualified name and keep its last component.
fn read_name(tokens: &[Token], index: &mut usize) -> Option<String> {
    let mut name = match tokens.get(*index) {
        Some(Token::Word(text)) => {
            *index += 1;
            text.clone()
        }
        _ => return None,
    };
    while tokens
        .get(*index)
        .is_some_and(|token| is_symbol(token, '.'))
    {
        match tokens.get(*index + 1) {
            Some(Token::Word(text)) => {
                name = text.clone();
                *index += 2;
            }
            _ => break,
        }
    }
    Some(name)
}

fn parse_table(tokens: &[Token], mut index: usize, tables: &mut Vec<Table>) {
    skip_if_not_exists(tokens, &mut index);
    let Some(name) = read_name(tokens, &mut index) else {
        return;
    };
    if !tokens
        .get(index)
        .is_some_and(|token| is_symbol(token, '('))
    {
        return;
    }
    let Some(close) = matching_paren(tokens, index) else {
        return;
    };

    let mut columns = Vec::new();
    let mut primary_columns: Vec<String> = Vec::new();
    for item in split_top_level(&tokens[index + 1..close], ',') {
        if item.is_empty() {
            continue;
        }
        if is_table_constraint(item) {
            primary_columns.extend(primary_key_columns(item));
            continue;
        }

        let column_name = match &item[0] {
            Token::Word(text) => text.clone(),
            Token::Symbol(_) => continue,
        };
        let rest = &item[1..];
        columns.push(Column {
            name: column_name,
            ty: type_text(rest),
            primary: has_primary_key(rest),
        });
    }

    // A table-level `PRIMARY KEY (...)` constraint marks columns declared
    // earlier in the same statement.
    for column in &mut columns {
        if primary_columns
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&column.name))
        {
            column.primary = true;
        }
    }

    tables.push(Table {
        name,
        columns,
        indexes: Vec::new(),
    });
}

fn parse_index(
    tokens: &[Token],
    mut index: usize,
    indexes: &mut Vec<(String, String)>,
) {
    skip_if_not_exists(tokens, &mut index);
    let Some(index_name) = read_name(tokens, &mut index) else {
        return;
    };
    if !tokens
        .get(index)
        .is_some_and(|token| is_word(token, "ON"))
    {
        return;
    }
    index += 1;
    let Some(table_name) = read_name(tokens, &mut index) else {
        return;
    };
    indexes.push((table_name, index_name));
}

/// Index of the `)` matching the `(` at `open`.
fn matching_paren(tokens: &[Token], open: usize) -> Option<usize> {
    if !tokens
        .get(open)
        .is_some_and(|token| is_symbol(token, '('))
    {
        return None;
    }
    let mut depth: usize = 0;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        if is_symbol(token, '(') {
            depth += 1;
        } else if is_symbol(token, ')') {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

/// Split at commas that are not nested inside parentheses.
fn split_top_level(tokens: &[Token], separator: char) -> Vec<&[Token]> {
    let mut result = Vec::new();
    let mut depth: usize = 0;
    let mut start = 0;
    for (index, token) in tokens.iter().enumerate() {
        if is_symbol(token, '(') {
            depth += 1;
        } else if is_symbol(token, ')') {
            depth = depth.saturating_sub(1);
        } else if depth == 0 && is_symbol(token, separator) {
            result.push(&tokens[start..index]);
            start = index + 1;
        }
    }
    result.push(&tokens[start..]);
    result
}

fn is_table_constraint(tokens: &[Token]) -> bool {
    let Some(Token::Word(first)) = tokens.first() else {
        return false;
    };
    matches!(
        first.to_ascii_uppercase().as_str(),
        "CONSTRAINT"
            | "PRIMARY"
            | "FOREIGN"
            | "UNIQUE"
            | "CHECK"
            | "KEY"
            | "INDEX"
            | "EXCLUDE"
    )
}

/// Column names listed by a `PRIMARY KEY (...)` constraint.
fn primary_key_columns(tokens: &[Token]) -> Vec<String> {
    let mut result = Vec::new();
    let mut index = 0;
    while index + 1 < tokens.len() {
        if is_word(&tokens[index], "PRIMARY") && is_word(&tokens[index + 1], "KEY") {
            index += 2;
            while index < tokens.len() && !is_symbol(&tokens[index], '(') {
                index += 1;
            }
            if let Some(close) = matching_paren(tokens, index) {
                for part in split_top_level(&tokens[index + 1..close], ',') {
                    if let Some(Token::Word(name)) = part.first() {
                        result.push(name.clone());
                    }
                }
            }
            break;
        }
        index += 1;
    }
    result
}

fn has_primary_key(tokens: &[Token]) -> bool {
    let mut depth: usize = 0;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Token::Symbol('(') => depth += 1,
            Token::Symbol(')') => depth = depth.saturating_sub(1),
            Token::Word(text) if depth == 0 && text.eq_ignore_ascii_case("PRIMARY") => {
                if tokens
                    .get(index + 1)
                    .is_some_and(|next| is_word(next, "KEY"))
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn is_constraint_word(word: &str) -> bool {
    matches!(
        word,
        "PRIMARY"
            | "NOT"
            | "NULL"
            | "UNIQUE"
            | "CHECK"
            | "DEFAULT"
            | "REFERENCES"
            | "COLLATE"
            | "GENERATED"
            | "AUTOINCREMENT"
            | "CONSTRAINT"
            | "AS"
            | "KEY"
    )
}

/// Rebuild a column type from its tokens, stopping at the first constraint.
fn type_text(tokens: &[Token]) -> String {
    let mut result = String::new();
    let mut depth: usize = 0;
    for token in tokens {
        match token {
            Token::Word(text) => {
                if depth == 0 && is_constraint_word(&text.to_ascii_uppercase()) {
                    break;
                }
                append_word(&mut result, text);
            }
            Token::Symbol('(') => {
                trim_end(&mut result);
                result.push('(');
                depth += 1;
            }
            Token::Symbol(')') => {
                trim_end(&mut result);
                result.push(')');
                depth = depth.saturating_sub(1);
            }
            Token::Symbol(',') => {
                trim_end(&mut result);
                result.push_str(", ");
            }
            Token::Symbol('.') => {
                trim_end(&mut result);
                result.push('.');
            }
            Token::Symbol(other) => append_word(&mut result, &other.to_string()),
        }
    }
    result.trim().to_string()
}

fn append_word(result: &mut String, word: &str) {
    if !result.is_empty() && !matches!(result.chars().last(), Some('(' | '.' | ' ')) {
        result.push(' ');
    }
    result.push_str(word);
}

fn trim_end(result: &mut String) {
    while result.ends_with(' ') {
        result.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tables() -> Vec<Table> {
        parse_sql(
            "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL);\
             CREATE INDEX idx_users_name ON users(name);",
        )
    }

    #[test]
    fn parses_one_table() {
        let tables = parse_sql(
            "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL);",
        );
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].name, "users");
        assert_eq!(tables[0].columns.len(), 2);
        assert_eq!(tables[0].columns[0].name, "id");
        assert_eq!(tables[0].columns[0].ty, "INTEGER");
        assert!(tables[0].columns[0].primary);
        assert_eq!(tables[0].columns[1].name, "name");
        assert_eq!(tables[0].columns[1].ty, "TEXT");
        assert!(!tables[0].columns[1].primary);
        assert!(tables[0].indexes.is_empty());
    }

    #[test]
    fn parses_two_tables_sorted() {
        let tables = parse_sql(
            "CREATE TABLE users (id INTEGER);\
             CREATE TABLE accounts (id INTEGER);",
        );
        assert_eq!(tables.len(), 2);
        assert_eq!(tables[0].name, "accounts");
        assert_eq!(tables[1].name, "users");
    }

    #[test]
    fn attaches_index_to_table() {
        // Index before table: dumps are not required to be ordered.
        let tables = parse_sql(
            "CREATE INDEX z_users_name ON users(name);\
             CREATE INDEX a_users_id ON users(id);\
             CREATE TABLE users (id INTEGER, name TEXT);",
        );
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].indexes, vec!["a_users_id", "z_users_name"]);
    }

    #[test]
    fn marks_primary_key_flag() {
        let tables = parse_sql(
            "CREATE TABLE members (id INTEGER, email TEXT, PRIMARY KEY (id, email));",
        );
        assert!(tables[0].columns[0].primary);
        assert!(tables[0].columns[1].primary);

        let tables = parse_sql("CREATE TABLE tags (id INTEGER, label TEXT);");
        assert!(!tables[0].columns[0].primary);
    }

    #[test]
    fn builds_tree_rows() {
        let tables = sample_tables();
        assert_eq!(
            tree(&tables),
            vec![
                (0, "users".to_string()),
                (1, "id INTEGER PK".to_string()),
                (1, "name TEXT".to_string()),
                (1, "index idx_users_name".to_string()),
            ]
        );
    }

    #[test]
    fn finds_case_insensitively_and_reports_missing() {
        let tables = sample_tables();
        assert_eq!(find(&tables, "USERS").map(|table| table.name.as_str()), Some("users"));
        assert!(find(&tables, "missing").is_none());
    }

    #[test]
    fn lists_columns_of_table() {
        let tables = sample_tables();
        let names: Vec<&str> = columns_of(&tables, "Users")
            .iter()
            .map(|column| column.name.as_str())
            .collect();
        assert_eq!(names, vec!["id", "name"]);
        assert!(columns_of(&tables, "missing").is_empty());
    }

    #[test]
    fn summarises_counts() {
        let tables = parse_sql(
            "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT, email TEXT);\
             CREATE TABLE orders (id INTEGER PRIMARY KEY, user_id INTEGER, total REAL, created TEXT);\
             CREATE INDEX idx_users_name ON users(name);",
        );
        assert_eq!(summary(&tables), "2 table(s), 7 column(s), 1 index(es)");
    }

    #[test]
    fn returns_column_names() {
        let tables = sample_tables();
        assert_eq!(
            column_names(&tables[0]),
            vec!["id".to_string(), "name".to_string()]
        );
    }

    #[test]
    fn handles_empty_input() {
        let tables = parse_sql("");
        assert!(tables.is_empty());
        assert!(tree(&tables).is_empty());
        assert!(find(&tables, "users").is_none());
        assert!(columns_of(&tables, "users").is_empty());
        assert_eq!(summary(&tables), "0 table(s), 0 column(s), 0 index(es)");
    }
}
