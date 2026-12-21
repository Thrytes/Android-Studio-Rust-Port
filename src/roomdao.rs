//! Room DAO query shortcuts for the Database Inspector.
//!
//! Room turns the `@Query` annotations on a DAO interface into generated
//! implementations. This module reads a DAO source file, keeps the supported
//! queries, and prepares one to run against the selected debug database: the
//! SQL is validated, its `:name` placeholders are listed and bound, and the
//! query is shown as a short `method: SQL (table)` shortcut.
//!
//! Everything is std only and self-contained, so the module compiles and
//! tests on its own as a crate root.

/// One supported `@Query` method found in a DAO source file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DaoQuery {
    /// Kotlin method name, e.g. `allUsers`.
    pub method: String,
    /// SQL text exactly as written in the annotation.
    pub sql: String,
    /// Lowercased SQL verb: `select`, `insert`, `update`, `delete` or another word.
    pub kind: String,
    /// First table named after FROM/INTO/UPDATE, when the SQL has one.
    pub table: Option<String>,
}

/// Collect the `@Query` methods of a DAO source file, deduped by method name.
///
/// The annotation literal may span lines and may be a Kotlin raw string
/// (`"""..."""`). A malformed annotation is skipped rather than stopping the
/// scan, and text without an annotation in front of it is ignored.
pub fn parse_dao(text: &str) -> Vec<DaoQuery> {
    let mut queries: Vec<DaoQuery> = Vec::new();
    let mut pos = 0;
    while let Some(found) = text[pos..].find("@Query") {
        let after_at = pos + found + "@Query".len();
        let Some((sql, after)) = read_annotation(text, after_at) else {
            // Malformed annotation: move past it so the scan always advances.
            pos = after_at;
            continue;
        };
        let Some((method, _)) = next_method(text, after) else {
            break;
        };
        let kind = kind_of(&sql);
        let table = table_of(&sql, &kind);
        let query = DaoQuery {
            method,
            sql,
            kind,
            table,
        };
        // The shortcut list is keyed by method name, so a repeated method
        // keeps its first query.
        if !queries
            .iter()
            .any(|existing| existing.method == query.method)
        {
            queries.push(query);
        }
        pos = after;
    }
    queries
}

/// One-line shortcut, e.g. `allUsers: SELECT * FROM users (users)`.
pub fn shortcut(query: &DaoQuery) -> String {
    format!(
        "{}: {} ({})",
        query.method,
        query.sql,
        query.table.as_deref().unwrap_or("?")
    )
}

/// Named `:placeholders` in first-appearance order, without duplicates.
///
/// Quoted text and `::` casts are skipped so only real bind parameters count.
pub fn params(sql: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut pos = 0;
    while pos < sql.len() {
        let c = match sql[pos..].chars().next() {
            Some(c) => c,
            None => break,
        };
        match c {
            '\'' | '"' | '`' => pos = skip_quoted(sql, pos, c),
            ':' => {
                let mut end = pos + 1;
                if sql[end..].starts_with(':') {
                    pos = end + 1;
                    continue;
                }
                while let Some(next) = sql[end..].chars().next() {
                    if next.is_alphanumeric() || next == '_' {
                        end += next.len_utf8();
                    } else {
                        break;
                    }
                }
                let name = &sql[pos + 1..end];
                if !name.is_empty() && !names.iter().any(|existing| existing == name) {
                    names.push(name.to_string());
                }
                pos = end;
            }
            _ => pos += c.len_utf8(),
        }
    }
    names
}

/// Replace known `:name` placeholders with bound values.
///
/// Numeric values stay bare; every other value becomes a quoted SQL string
/// with embedded quotes doubled. Unknown placeholders are left untouched, and
/// placeholders inside quoted text are not substituted.
pub fn bind(sql: &str, values: &[(String, String)]) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut pos = 0;
    while pos < sql.len() {
        let c = match sql[pos..].chars().next() {
            Some(c) => c,
            None => break,
        };
        match c {
            '\'' | '"' | '`' => {
                let end = skip_quoted(sql, pos, c);
                out.push_str(&sql[pos..end]);
                pos = end;
            }
            ':' => {
                let mut end = pos + 1;
                if sql[end..].starts_with(':') {
                    out.push_str("::");
                    pos = end + 1;
                    continue;
                }
                while let Some(next) = sql[end..].chars().next() {
                    if next.is_alphanumeric() || next == '_' {
                        end += next.len_utf8();
                    } else {
                        break;
                    }
                }
                let name = &sql[pos + 1..end];
                match values.iter().find(|(key, _)| key == name) {
                    Some((_, value)) => out.push_str(&literal(value)),
                    // Unknown placeholder: keep the original text so it can be
                    // filled in later.
                    None => out.push_str(&sql[pos..end]),
                }
                pos = end;
            }
            _ => {
                out.push(c);
                pos += c.len_utf8();
            }
        }
    }
    out
}

/// Check that the statement starts with a supported SQL verb.
pub fn validate(sql: &str) -> Result<(), String> {
    let verb = first_word(sql);
    if verb.is_empty() {
        return Err("empty SQL statement".to_string());
    }
    if matches!(
        verb.to_ascii_uppercase().as_str(),
        "SELECT" | "INSERT" | "UPDATE" | "DELETE"
    ) {
        Ok(())
    } else {
        Err(format!("unsupported SQL verb: {verb}"))
    }
}

/// Whether running the query changes the database.
///
/// The Database Inspector's connection is read-only, so the shortcut list
/// must warn before a DAO `insert`/`update`/`delete` is offered.
pub fn mutates(query: &DaoQuery) -> bool {
    matches!(query.kind.as_str(), "insert" | "update" | "delete")
}

/// The values each placeholder currently has, in SQL order.
///
/// `None` marks a placeholder with no bound value yet, which the panel shows
/// as an empty field.
pub fn binding_rows(sql: &str, values: &[(String, String)]) -> Vec<(String, Option<String>)> {
    params(sql)
        .into_iter()
        .map(|name| {
            let value = values
                .iter()
                .find(|(key, _)| key == &name)
                .map(|(_, value)| value.clone());
            (name, value)
        })
        .collect()
}

/// Executable SQL for a query, or the reason it cannot run yet.
///
/// Validates the verb first, then requires a value for every placeholder:
/// sending `:name` to SQLite would fail at execution with a less useful error.
pub fn prepare(query: &DaoQuery, values: &[(String, String)]) -> Result<String, String> {
    validate(&query.sql)?;
    let missing: Vec<String> = binding_rows(&query.sql, values)
        .into_iter()
        .filter(|(_, value)| value.is_none())
        .map(|(name, _)| format!(":{name}"))
        .collect();
    if !missing.is_empty() {
        return Err(format!("missing value(s) for {}", missing.join(", ")));
    }
    Ok(bind(&query.sql, values))
}

/// Counts per kind, e.g. `3 DAO query(ies): 2 select, 1 insert`.
pub fn summary(queries: &[DaoQuery]) -> String {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for query in queries {
        match counts.iter_mut().find(|(kind, _)| *kind == query.kind) {
            Some((_, count)) => *count += 1,
            None => counts.push((query.kind.clone(), 1)),
        }
    }
    // A fixed order for the supported verbs keeps the summary stable; any
    // other kind follows in first-seen order.
    let rank = |kind: &str| {
        ["select", "insert", "update", "delete"]
            .iter()
            .position(|known| *known == kind)
            .unwrap_or(4)
    };
    counts.sort_by_key(|(kind, _)| rank(kind));
    let parts: Vec<String> = counts
        .iter()
        .map(|(kind, count)| format!("{count} {kind}"))
        .collect();
    if parts.is_empty() {
        "0 DAO query(ies)".to_string()
    } else {
        format!("{} DAO query(ies): {}", queries.len(), parts.join(", "))
    }
}

/// Read the SQL literal of a `@Query(...)` annotation starting just after the
/// `@Query` word. Returns the SQL and the offset just past the closing `)`.
fn read_annotation(text: &str, from: usize) -> Option<(String, usize)> {
    let mut pos = skip_ws(text, from);
    if !text[pos..].starts_with('(') {
        return None;
    }
    pos = skip_ws(text, pos + 1);
    // Kotlin raw string: no escapes, ends at the next triple quote.
    if text[pos..].starts_with("\"\"\"") {
        let start = pos + 3;
        let end = start + text[start..].find("\"\"\"")?;
        let close = end + 3 + text[end + 3..].find(')')? + 1;
        return Some((text[start..end].trim().to_string(), close));
    }
    if !text[pos..].starts_with('"') {
        return None;
    }
    let mut sql = String::new();
    let mut chars = text[pos + 1..].char_indices();
    while let Some((offset, c)) = chars.next() {
        match c {
            '"' => {
                let end = pos + 1 + offset + 1;
                let close = end + text[end..].find(')')? + 1;
                return Some((sql, close));
            }
            '\\' => {
                // Kotlin escapes inside the literal; a trailing backslash is
                // dropped rather than panicking.
                if let Some((_, escaped)) = chars.next() {
                    sql.push(match escaped {
                        'n' => '\n',
                        't' => '\t',
                        other => other,
                    });
                }
            }
            _ => sql.push(c),
        }
    }
    None
}

/// First `fun name` after `from`, returning the name and where it ends.
fn next_method(text: &str, from: usize) -> Option<(String, usize)> {
    let mut pos = from;
    loop {
        let found = pos + text[pos..].find("fun")?;
        let after_keyword = found + "fun".len();
        // `fun` must be its own word, otherwise `function` would match.
        if text[after_keyword..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace)
        {
            let name_start = skip_ws(text, after_keyword);
            let mut name_end = name_start;
            while let Some(c) = text[name_end..].chars().next() {
                if c.is_alphanumeric() || c == '_' {
                    name_end += c.len_utf8();
                } else {
                    break;
                }
            }
            if name_end > name_start {
                return Some((text[name_start..name_end].to_string(), name_end));
            }
        }
        pos = after_keyword;
    }
}

/// Advance `pos` past whitespace.
fn skip_ws(text: &str, mut pos: usize) -> usize {
    while let Some(c) = text[pos..].chars().next() {
        if c.is_whitespace() {
            pos += c.len_utf8();
        } else {
            break;
        }
    }
    pos
}

/// Just past the quoted run starting at `pos`, treating a doubled quote as an
/// escaped quote inside the literal.
fn skip_quoted(text: &str, mut pos: usize, quote: char) -> usize {
    pos += quote.len_utf8();
    while let Some(c) = text[pos..].chars().next() {
        pos += c.len_utf8();
        if c == quote {
            if text[pos..].starts_with(quote) {
                pos += quote.len_utf8();
            } else {
                return pos;
            }
        }
    }
    pos
}

/// Lowercased SQL verb used as the query kind.
fn kind_of(sql: &str) -> String {
    let verb = first_word(sql);
    if verb.is_empty() {
        "other".to_string()
    } else {
        verb.to_ascii_lowercase()
    }
}

/// Leading alphabetic word of `sql`, without whitespace.
fn first_word(sql: &str) -> &str {
    let trimmed = sql.trim_start();
    let end = trimmed
        .find(|c: char| !c.is_alphabetic())
        .unwrap_or(trimmed.len());
    &trimmed[..end]
}

/// First table named by the statement, chosen by verb.
fn table_of(sql: &str, kind: &str) -> Option<String> {
    match kind {
        "insert" => after_keyword(sql, "INTO").or_else(|| after_keyword(sql, "FROM")),
        "update" => after_keyword(sql, "UPDATE"),
        _ => after_keyword(sql, "FROM"),
    }
}

/// Identifier following `keyword` (case-insensitively) as a whole word.
fn after_keyword(sql: &str, keyword: &str) -> Option<String> {
    let upper = sql.to_ascii_uppercase();
    let mut from = 0;
    while let Some(found) = upper[from..].find(keyword) {
        let start = from + found;
        let end = start + keyword.len();
        // Whole-word match only: FROM must not fire inside "performance".
        let before_ok = start == 0 || !is_ident(upper[..start].chars().next_back().unwrap());
        let after_ok = end == upper.len() || !is_ident(upper[end..].chars().next().unwrap());
        if before_ok && after_ok {
            let rest = sql[end..].trim_start();
            let token: String = rest
                .chars()
                .take_while(|c| !c.is_whitespace() && !matches!(c, ';' | ',' | '(' | ')'))
                .collect();
            let table = token.trim_matches(|c| matches!(c, '`' | '"' | '\'' | '[' | ']'));
            if table.is_empty() {
                return None;
            }
            return Some(table.to_string());
        }
        from = end;
    }
    None
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// SQL literal for a bound value: numbers stay bare, strings are quoted.
fn literal(value: &str) -> String {
    if value.trim().parse::<f64>().is_ok() {
        value.to_string()
    } else {
        format!("'{}'", value.replace('\'', "''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAO: &str = r#"
@Dao
interface UserDao {
    @Query("SELECT * FROM users")
    fun allUsers(): List<User>

    @Query("INSERT INTO users (name) VALUES (:name)")
    fun insert(user: User)
}
"#;

    #[test]
    fn parses_one_query() {
        let queries = parse_dao("@Query(\"SELECT * FROM users\")\nfun allUsers(): List<User>");
        assert_eq!(queries.len(), 1);
        assert_eq!(queries[0].method, "allUsers");
        assert_eq!(queries[0].sql, "SELECT * FROM users");
        assert_eq!(queries[0].kind, "select");
        assert_eq!(queries[0].table.as_deref(), Some("users"));
    }

    #[test]
    fn parses_two_methods() {
        let queries = parse_dao(DAO);
        assert_eq!(queries.len(), 2);
        assert_eq!(queries[0].method, "allUsers");
        assert_eq!(queries[1].method, "insert");
        assert_eq!(queries[1].kind, "insert");
        assert_eq!(queries[1].sql, "INSERT INTO users (name) VALUES (:name)");
    }

    #[test]
    fn extracts_tables_per_verb() {
        let queries = parse_dao(
            "@Query(\"UPDATE `users` SET name = :name\")\nfun rename()\n\
             @Query(\"DELETE FROM users WHERE id = :id\")\nfun remove()\n\
             @Query(\"INSERT INTO logs (id) VALUES (:id)\")\nfun write()",
        );
        assert_eq!(queries[0].table.as_deref(), Some("users"));
        assert_eq!(queries[1].table.as_deref(), Some("users"));
        assert_eq!(queries[2].table.as_deref(), Some("logs"));
    }

    #[test]
    fn params_are_ordered_and_deduped() {
        assert_eq!(
            params("SELECT * FROM t WHERE a = :a AND b = :b AND a = :a"),
            vec!["a", "b"]
        );
        assert!(params("SELECT ':' AS x, \"::\" FROM t").is_empty());
    }

    #[test]
    fn binds_numbers_and_quotes_strings() {
        let values = vec![
            ("id".to_string(), "42".to_string()),
            ("name".to_string(), "Ada".to_string()),
        ];
        assert_eq!(
            bind("SELECT * FROM t WHERE id = :id AND name = :name", &values),
            "SELECT * FROM t WHERE id = 42 AND name = 'Ada'"
        );
    }

    #[test]
    fn bind_keeps_unknown_placeholders() {
        assert_eq!(
            bind(
                "SELECT :known, :missing",
                &[("known".to_string(), "1".to_string())]
            ),
            "SELECT 1, :missing"
        );
    }

    #[test]
    fn validate_accepts_the_four_verbs() {
        assert!(validate("SELECT 1").is_ok());
        assert!(validate("insert into t values (1)").is_ok());
        assert!(validate("Update t set x = 1").is_ok());
        assert!(validate("DELETE FROM t").is_ok());
    }

    #[test]
    fn validate_rejects_other_statements() {
        assert!(validate("PRAGMA table_info(users)").is_err());
        assert!(validate("").is_err());
    }

    #[test]
    fn summary_counts_kinds() {
        let queries = parse_dao(
            "@Query(\"SELECT * FROM a\")\nfun one()\n\
             @Query(\"SELECT * FROM b\")\nfun two()\n\
             @Query(\"INSERT INTO c VALUES (1)\")\nfun three()",
        );
        assert_eq!(summary(&queries), "3 DAO query(ies): 2 select, 1 insert");
        assert_eq!(summary(&[]), "0 DAO query(ies)");
    }

    #[test]
    fn parse_dedupes_by_method() {
        let queries = parse_dao(
            "@Query(\"SELECT * FROM a\")\nfun same()\n\
             @Query(\"SELECT * FROM b\")\nfun same()",
        );
        assert_eq!(queries.len(), 1);
        assert_eq!(queries[0].sql, "SELECT * FROM a");
    }

    #[test]
    fn shortcut_names_method_sql_and_table() {
        let query = DaoQuery {
            method: "allUsers".to_string(),
            sql: "SELECT * FROM users".to_string(),
            kind: "select".to_string(),
            table: Some("users".to_string()),
        };
        assert_eq!(shortcut(&query), "allUsers: SELECT * FROM users (users)");
    }

    #[test]
    fn only_write_kinds_mutate() {
        let queries = parse_dao(DAO);
        assert!(!mutates(&queries[0]));
        assert!(mutates(&queries[1]));
    }

    #[test]
    fn binding_rows_follow_the_sql() {
        let values = vec![("id".to_string(), "42".to_string())];
        assert_eq!(
            binding_rows("WHERE id = :id AND name = :name", &values),
            vec![
                ("id".to_string(), Some("42".to_string())),
                ("name".to_string(), None),
            ]
        );
    }

    #[test]
    fn prepare_requires_every_placeholder() {
        let query = DaoQuery {
            method: "find".to_string(),
            sql: "SELECT * FROM users WHERE id = :id AND name = :name".to_string(),
            kind: "select".to_string(),
            table: Some("users".to_string()),
        };
        assert_eq!(
            prepare(&query, &[("id".to_string(), "42".to_string())]),
            Err("missing value(s) for :name".to_string())
        );
        assert_eq!(
            prepare(
                &query,
                &[
                    ("id".to_string(), "42".to_string()),
                    ("name".to_string(), "Ada".to_string())
                ]
            )
            .unwrap(),
            "SELECT * FROM users WHERE id = 42 AND name = 'Ada'"
        );
    }

    #[test]
    fn prepare_rejects_unsupported_sql() {
        let query = DaoQuery {
            method: "raw".to_string(),
            sql: "PRAGMA table_info(users)".to_string(),
            kind: "pragma".to_string(),
            table: None,
        };
        assert!(prepare(&query, &[]).is_err());
    }
}
