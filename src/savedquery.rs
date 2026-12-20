//! Saved SQL queries for the database tool window.
//!
//! A saved query is a named snippet such as
//! `recent-users = SELECT * FROM users`. The database tool lets the user run
//! one again after reconnecting to another fixture database, so the same text
//! must be parsed, checked for bind parameters, and matched against the tables
//! the newly selected database actually has. Everything here is plain string
//! work and runs without a live database connection.

/// A named SQL snippet from the saved-query list.
pub struct SavedQuery {
    pub name: String,
    pub sql: String,
}

/// Parse `name = sql` lines into saved queries, sorted by name.
///
/// Blank lines and lines without both a name and SQL are ignored, so comments
/// and half-written entries do not produce unrunnable queries.
pub fn parse(text: &str) -> Vec<SavedQuery> {
    let mut queries: Vec<SavedQuery> = text
        .lines()
        .filter_map(|line| {
            // Split on the first `=` only: SQL may itself contain `=`, as in
            // `WHERE id = 1`.
            let (name, sql) = line.split_once('=')?;
            let name = name.trim();
            let sql = sql.trim();
            if name.is_empty() || sql.is_empty() {
                return None;
            }
            Some(SavedQuery {
                name: name.to_string(),
                sql: sql.to_string(),
            })
        })
        .collect();
    // The tool window lists queries alphabetically, independent of file order.
    queries.sort_by(|a, b| a.name.cmp(&b.name));
    queries
}

/// True when `sql` contains no bind placeholders.
///
/// Recognises `?`, `:name` and `$1` style parameters. A colon followed by a
/// digit is left alone because it may be a time literal such as `12:30`.
pub fn parameter_free(sql: &str) -> bool {
    let bytes = sql.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        match byte {
            b'?' => return false,
            b':' => {
                if let Some(next) = bytes.get(index + 1) {
                    if next.is_ascii_alphabetic() || *next == b'_' {
                        return false;
                    }
                }
            }
            b'$' => {
                if let Some(next) = bytes.get(index + 1) {
                    if next.is_ascii_digit() {
                        return false;
                    }
                }
            }
            _ => {}
        }
    }
    true
}

/// The table named after `FROM`, if the SQL has one.
fn from_table(sql: &str) -> Option<&str> {
    let mut tokens = sql.split_whitespace();
    while let Some(token) = tokens.next() {
        if token.eq_ignore_ascii_case("from") {
            return tokens.next().map(|table| {
                // Trim punctuation that hugs the table name, e.g. `users;` or
                // `(users)`.
                table.trim_matches(|c: char| {
                    matches!(c, ';' | ',' | '(' | ')' | '"' | '\'' | '`')
                })
            });
        }
    }
    None
}

/// Run `query` against `database`, whose tables and row counts are `tables`.
///
/// Parameterised queries are rejected because there is no UI to bind values
/// here, and a table the database does not contain fails instead of silently
/// returning nothing. Row counts are the fixture's precomputed totals.
pub fn run(query: &SavedQuery, database: &str, tables: &[(String, u64)]) -> Result<String, String> {
    if !parameter_free(&query.sql) {
        return Err(format!("query '{}' has parameters", query.name));
    }
    let table = from_table(&query.sql)
        .ok_or_else(|| format!("query '{}' has no FROM table", query.name))?;
    // SQL table names are case-insensitive, so match them that way.
    let rows = tables
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(table))
        .map(|(_, rows)| *rows)
        .ok_or_else(|| format!("unknown table '{}'", table))?;
    Ok(format!(
        "{} on {}: {} row(s)",
        query.name, database, rows
    ))
}

/// Message shown after reconnecting, e.g. `reconnected to test.db`.
pub fn reconnect(database: &str) -> String {
    format!("reconnected to {}", database)
}

/// The fixture database currently selected in the database tool.
///
/// `generation` advances on every reconnect, so a result produced against a
/// previous connection can be recognised and dropped instead of being shown
/// beside the newly selected database's tables.
pub struct Database {
    pub name: String,
    pub tables: Vec<(String, u64)>,
    pub generation: u64,
}

impl Database {
    /// Select `name` with its tables; the first connection is generation 0.
    pub fn new(name: &str, tables: &[(String, u64)]) -> Self {
        Self {
            name: name.to_string(),
            tables: tables.to_vec(),
            generation: 0,
        }
    }

    /// Reconnect to another fixture database and return the status message.
    ///
    /// The table list is replaced and the generation advances, so anything
    /// derived from the old connection is stale from this point on.
    pub fn reconnect(&mut self, name: &str, tables: &[(String, u64)]) -> String {
        self.name = name.to_string();
        self.tables = tables.to_vec();
        self.generation += 1;
        reconnect(name)
    }
}

/// Output of one saved-query run, tagged with the connection that produced it.
#[derive(Debug)]
pub struct RunResult {
    pub generation: u64,
    pub text: String,
}

/// Run `query` again against the currently selected database.
///
/// The query text is unchanged; only the connection is new. A parameterised
/// query or a table the new database does not have is rejected by [`run`].
pub fn rerun(query: &SavedQuery, database: &Database) -> Result<RunResult, String> {
    let text = run(query, &database.name, &database.tables)?;
    Ok(RunResult {
        generation: database.generation,
        text,
    })
}

/// True when `result` came from the connection that is selected now.
///
/// A late result from a previous connection must be ignored, even when its
/// query text is identical.
pub fn is_current(result: &RunResult, database: &Database) -> bool {
    result.generation == database.generation
}

/// One-line overview of the saved-query list.
///
/// Example: `2 query(ies): recent-users, slow-query`. The odd `query(ies)` is
/// deliberate: it avoids guessing a plural form for an arbitrary count.
pub fn summary(queries: &[SavedQuery]) -> String {
    if queries.is_empty() {
        return "0 query(ies)".to_string();
    }
    let names: Vec<&str> = queries
        .iter()
        .map(|query| query.name.as_str())
        .collect();
    format!("{} query(ies): {}", names.len(), names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(name: &str, sql: &str) -> SavedQuery {
        SavedQuery {
            name: name.to_string(),
            sql: sql.to_string(),
        }
    }

    fn tables(entries: &[(&str, u64)]) -> Vec<(String, u64)> {
        entries
            .iter()
            .map(|(name, rows)| (name.to_string(), *rows))
            .collect()
    }

    #[test]
    fn parse_two_sorted_by_name() {
        let text = "slow-query = SELECT * FROM orders\nrecent-users = SELECT * FROM users\n";
        let parsed = parse(text);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "recent-users");
        assert_eq!(parsed[0].sql, "SELECT * FROM users");
        assert_eq!(parsed[1].name, "slow-query");
        assert_eq!(parsed[1].sql, "SELECT * FROM orders");
    }

    #[test]
    fn parse_skips_empty_sql() {
        let text = "empty =\nbroken line\nusers = SELECT * FROM users\n";
        let parsed = parse(text);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "users");
    }

    #[test]
    fn parameter_free_accepts_plain_sql() {
        assert!(parameter_free("SELECT * FROM users"));
        assert!(parameter_free("SELECT * FROM logs WHERE at > '12:30'"));
        assert!(parameter_free(""));
    }

    #[test]
    fn parameter_free_rejects_each_placeholder() {
        assert!(!parameter_free("SELECT * FROM users WHERE id = ?"));
        assert!(!parameter_free("SELECT * FROM users WHERE name = :name"));
        assert!(!parameter_free("SELECT * FROM users WHERE id = $1"));
    }

    #[test]
    fn run_returns_row_count_for_known_table() {
        let saved = query("recent-users", "SELECT * FROM users");
        let result = run(&saved, "test.db", &tables(&[("users", 3)]));
        assert_eq!(result, Ok("recent-users on test.db: 3 row(s)".to_string()));
    }

    #[test]
    fn run_rejects_unknown_table() {
        let saved = query("recent-users", "SELECT * FROM missing");
        let result = run(&saved, "test.db", &tables(&[("users", 3)]));
        assert!(result.is_err());
    }

    #[test]
    fn run_rejects_parameterized_query() {
        let saved = query("by-id", "SELECT * FROM users WHERE id = ?");
        let result = run(&saved, "test.db", &tables(&[("users", 3)]));
        assert!(result.is_err());
    }

    #[test]
    fn reconnect_names_new_database() {
        assert_eq!(reconnect("test.db"), "reconnected to test.db");
    }

    #[test]
    fn rerun_after_reconnect_uses_the_new_database() {
        let saved = query("recent-users", "SELECT * FROM users");
        let mut database = Database::new("old.db", &tables(&[("users", 1)]));
        let first = rerun(&saved, &database).unwrap();
        assert_eq!(first.text, "recent-users on old.db: 1 row(s)");
        assert!(is_current(&first, &database));

        assert_eq!(
            database.reconnect("new.db", &tables(&[("users", 7)])),
            "reconnected to new.db"
        );
        let second = rerun(&saved, &database).unwrap();
        assert_eq!(second.text, "recent-users on new.db: 7 row(s)");
        // The first result belongs to the old connection and must not be shown.
        assert!(!is_current(&first, &database));
        assert!(is_current(&second, &database));
    }

    #[test]
    fn rerun_rejects_a_table_the_new_database_lacks() {
        let saved = query("orders", "SELECT * FROM orders");
        let mut database = Database::new("old.db", &tables(&[("orders", 2)]));
        assert!(rerun(&saved, &database).is_ok());

        database.reconnect("new.db", &tables(&[("users", 7)]));
        assert_eq!(
            rerun(&saved, &database).unwrap_err(),
            "unknown table 'orders'"
        );
    }

    #[test]
    fn rerun_refuses_a_parameterized_query() {
        let saved = query("by-id", "SELECT * FROM users WHERE id = ?");
        let database = Database::new("test.db", &tables(&[("users", 3)]));
        assert_eq!(
            rerun(&saved, &database).unwrap_err(),
            "query 'by-id' has parameters"
        );
    }

    #[test]
    fn reconnecting_back_restores_a_usable_selection() {
        let saved = query("users", "SELECT * FROM users");
        let mut database = Database::new("a.db", &tables(&[("users", 1)]));
        let from_a = rerun(&saved, &database).unwrap();

        database.reconnect("b.db", &tables(&[("users", 2)]));
        // Switching back to a.db is another reconnect, not the old generation:
        // the result captured before b.db must still be treated as stale.
        database.reconnect("a.db", &tables(&[("users", 1)]));
        let again = rerun(&saved, &database).unwrap();
        assert_eq!(again.text, "users on a.db: 1 row(s)");
        assert!(!is_current(&from_a, &database));
        assert!(is_current(&again, &database));
    }

    #[test]
    fn summary_lists_names() {
        let queries = vec![
            query("recent-users", "SELECT * FROM users"),
            query("slow-query", "SELECT * FROM orders"),
        ];
        assert_eq!(summary(&queries), "2 query(ies): recent-users, slow-query");
        assert_eq!(summary(&[]), "0 query(ies)");
    }

    #[test]
    fn empty_text_parses_to_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n\t\n").is_empty());
    }
}
