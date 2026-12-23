//! Language injections inside Kotlin string literals.
//!
//! Kotlin code often embeds another language in a string: SQL in a query
//! constant, JSON in a raw string. An editor that knows which language a string
//! holds can offer highlighting and completion inside it, while the host string
//! itself stays untouched. This module detects those fragments, tokenises the
//! SQL ones and maps token ranges back to host coordinates.
//!
//! Every offset here is a character offset, not a byte offset: text before the
//! string may contain non-ASCII characters, and byte offsets would drift.

/// A language fragment embedded in a Kotlin string literal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Injection {
    /// Detected language: `"sql"` or `"json"`.
    pub language: String,
    /// Character offset of the first fragment character (inside the quotes).
    pub start: usize,
    /// Character offset just past the last fragment character.
    pub end: usize,
}

/// SQL words recognised by the tokenizer and by injection detection.
static SQL_KEYWORDS: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "INSERT",
    "INTO",
    "VALUES",
    "UPDATE",
    "SET",
    "DELETE",
    "CREATE",
    "ALTER",
    "DROP",
    "TABLE",
    "INDEX",
    "VIEW",
    "DATABASE",
    "AND",
    "OR",
    "NOT",
    "NULL",
    "IS",
    "IN",
    "LIKE",
    "BETWEEN",
    "EXISTS",
    "JOIN",
    "LEFT",
    "RIGHT",
    "INNER",
    "OUTER",
    "CROSS",
    "ON",
    "AS",
    "GROUP",
    "BY",
    "ORDER",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "UNION",
    "ALL",
    "DISTINCT",
    "CASE",
    "WHEN",
    "THEN",
    "ELSE",
    "END",
    "PRIMARY",
    "KEY",
    "FOREIGN",
    "REFERENCES",
    "UNIQUE",
    "CHECK",
    "DEFAULT",
    "ASC",
    "DESC",
    "WITH",
    "RETURNING",
    "REPLACE",
    "TRUNCATE",
    "GRANT",
    "REVOKE",
    "COMMIT",
    "ROLLBACK",
    "BEGIN",
    "TRANSACTION",
    "TRUE",
    "FALSE",
];

/// Find language injections in Kotlin source.
///
/// Triple-quoted strings are classified by their first non-whitespace content:
/// a SQL keyword selects SQL, `{` or `[` selects JSON. Single-line strings are
/// only injected when they contain a SQL keyword, which keeps ordinary prose
/// strings out of the result. The returned list is sorted by start offset.
pub fn detect(text: &str) -> Vec<Injection> {
    let chars: Vec<char> = text.chars().collect();
    let mut injections = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        // Comments and char literals are Kotlin syntax, not string content; a
        // quoted SQL snippet inside them must not become an injection.
        if chars[i] == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(chars.len());
            continue;
        }
        if chars[i] == '\'' {
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' {
                    i = (i + 2).min(chars.len());
                } else if chars[i] == '\'' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if chars[i] != '"' {
            i += 1;
            continue;
        }

        if chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
            // Raw string: content runs to the next triple quote.
            let start = i + 3;
            let mut end = chars.len();
            let mut next = start;
            while next + 2 < chars.len() {
                if chars[next] == '"' && chars[next + 1] == '"' && chars[next + 2] == '"' {
                    end = next;
                    break;
                }
                next += 1;
            }
            if let Some(language) = classify(&chars[start..end]) {
                injections.push(Injection {
                    language: language.to_string(),
                    start,
                    end,
                });
            }
            i = if end < chars.len() {
                end + 3
            } else {
                chars.len()
            };
        } else {
            // Single-line string: a backslash escapes the next character.
            let start = i + 1;
            let mut end = start;
            while end < chars.len() {
                match chars[end] {
                    '\\' => end = (end + 2).min(chars.len()),
                    '"' => break,
                    _ => end += 1,
                }
            }
            let content: String = chars[start..end].iter().collect();
            if contains_sql_keyword(&content) {
                injections.push(Injection {
                    language: "sql".to_string(),
                    start,
                    end,
                });
            }
            i = if end < chars.len() {
                end + 1
            } else {
                chars.len()
            };
        }
    }

    injections.sort_by_key(|injection| injection.start);
    injections
}

/// Tokenise a SQL fragment as `(kind, text)` pairs.
///
/// Kinds are `keyword`, `number`, `string`, `identifier` and `operator`.
/// Whitespace is skipped; every other character becomes an operator token.
pub fn sql_tokens(fragment: &str) -> Vec<(String, String)> {
    tokenize(fragment)
        .into_iter()
        .map(|token| (token.kind.to_string(), token.text))
        .collect()
}

/// Slice the injected fragment out of `text`, or `""` when the offsets do not
/// describe a valid character range.
pub fn fragment<'a>(text: &'a str, injection: &Injection) -> &'a str {
    match (
        byte_offset(text, injection.start),
        byte_offset(text, injection.end),
    ) {
        (Some(start), Some(end)) if start <= end => &text[start..end],
        _ => "",
    }
}

/// Map an offset inside the fragment to the matching host offset.
///
/// The end boundary is a valid position, matching how a cursor can sit just
/// after the last fragment character.
pub fn host_offset(injection: &Injection, fragment_offset: usize) -> Option<usize> {
    if injection.start > injection.end {
        return None;
    }
    if fragment_offset <= injection.end - injection.start {
        Some(injection.start + fragment_offset)
    } else {
        None
    }
}

/// Token ranges of every injection, in host coordinates.
pub fn highlight_ranges(text: &str) -> Vec<(usize, usize, String)> {
    let mut ranges = Vec::new();
    for injection in detect(text) {
        for token in tokenize(fragment(text, &injection)) {
            ranges.push((
                injection.start + token.start,
                injection.start + token.end,
                token.kind.to_string(),
            ));
        }
    }
    ranges
}

/// One-line description such as `2 injection(s): 1 sql, 1 json`.
pub fn summary(injections: &[Injection]) -> String {
    let sql = injections
        .iter()
        .filter(|injection| injection.language == "sql")
        .count();
    let json = injections
        .iter()
        .filter(|injection| injection.language == "json")
        .count();
    format!(
        "{} injection(s): {} sql, {} json",
        injections.len(),
        sql,
        json
    )
}

/// Classify raw-string content: SQL keyword first, then JSON delimiters.
fn classify(chars: &[char]) -> Option<&'static str> {
    let mut start = 0;
    while start < chars.len() && chars[start].is_whitespace() {
        start += 1;
    }
    match chars.get(start) {
        Some('{') | Some('[') => Some("json"),
        _ => {
            let text: String = chars[start..].iter().collect();
            if starts_with_sql_keyword(&text) {
                Some("sql")
            } else {
                None
            }
        }
    }
}

fn starts_with_sql_keyword(text: &str) -> bool {
    let text = text.trim_start();
    SQL_KEYWORDS.iter().any(|keyword| {
        text.get(..keyword.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(keyword))
            && text
                .get(keyword.len()..)
                .and_then(|rest| rest.chars().next())
                .is_none_or(|c| !is_word_char(c))
    })
}

/// True when `text` contains a SQL keyword followed by whitespace.
fn contains_sql_keyword(text: &str) -> bool {
    let mut rest = text;
    while let Some(position) = rest.find(|c: char| c.is_alphabetic()) {
        rest = &rest[position..];
        let end = rest.find(|c: char| !is_word_char(c)).unwrap_or(rest.len());
        let word = &rest[..end];
        if is_sql_keyword(word)
            && rest[end..]
                .chars()
                .next()
                .is_some_and(|c| c.is_whitespace())
        {
            return true;
        }
        rest = &rest[end..];
    }
    false
}

fn is_sql_keyword(word: &str) -> bool {
    SQL_KEYWORDS
        .iter()
        .any(|keyword| word.eq_ignore_ascii_case(keyword))
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

/// Convert a character offset to a byte offset, accepting the end position.
fn byte_offset(text: &str, char_offset: usize) -> Option<usize> {
    if char_offset == 0 {
        return Some(0);
    }
    let mut seen = 0;
    for (byte, _) in text.char_indices() {
        if seen == char_offset {
            return Some(byte);
        }
        seen += 1;
    }
    if seen == char_offset {
        Some(text.len())
    } else {
        None
    }
}

struct Token {
    kind: &'static str,
    text: String,
    /// Character offsets inside the tokenised fragment.
    start: usize,
    end: usize,
}

/// Split a SQL fragment into tokens, keeping string literals whole.
fn tokenize(fragment: &str) -> Vec<Token> {
    let chars: Vec<char> = fragment.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        let kind = if chars[i] == '\'' {
            i += 1;
            while i < chars.len() {
                if chars[i] == '\'' {
                    // A doubled quote is an escaped quote inside the literal.
                    if chars.get(i + 1) == Some(&'\'') {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            "string"
        } else if chars[i].is_ascii_digit() {
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '.' | '_'))
            {
                i += 1;
            }
            "number"
        } else if chars[i].is_alphabetic() || chars[i] == '_' {
            i += 1;
            while i < chars.len() && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '$')) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if is_sql_keyword(&word) {
                "keyword"
            } else {
                "identifier"
            }
        } else {
            // Keep common two-character operators together so a range covers
            // `<=` as one token instead of `<` and `=`.
            i += 1;
            if i < chars.len() {
                let pair: String = chars[i - 1..=i].iter().collect();
                if matches!(
                    pair.as_str(),
                    "<=" | ">=" | "<>" | "!=" | "==" | "||" | "&&" | "::" | "->" | "=>"
                ) {
                    i += 1;
                }
            }
            "operator"
        };

        tokens.push(Token {
            kind,
            text: chars[start..i].iter().collect(),
            start,
            end: i,
        });
    }

    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_triple_quoted_sql() {
        let text = "val query = \"\"\"\n    SELECT id FROM users\n\"\"\"";
        let found = detect(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].language, "sql");
        assert_eq!(fragment(text, &found[0]), "\n    SELECT id FROM users\n");
    }

    #[test]
    fn detects_json() {
        let text = "val body = \"\"\"{\"name\": \"Ada\"}\"\"\"";
        let found = detect(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].language, "json");
        assert_eq!(fragment(text, &found[0]), "{\"name\": \"Ada\"}");
    }

    #[test]
    fn detects_single_line_sql() {
        let text = "val sql = \"SELECT id FROM users\"";
        let found = detect(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].language, "sql");
        assert_eq!(fragment(text, &found[0]), "SELECT id FROM users");
    }

    #[test]
    fn ignores_plain_strings() {
        let text = "val a = \"hello\"\nval b = \"\"\"plain text\"\"\"\nval c = \"SELECTED\"";
        assert!(detect(text).is_empty());
    }

    #[test]
    fn detects_are_sorted_by_start() {
        let text = "\"SELECT 1\" + \"\"\"INSERT INTO t VALUES (1)\"\"\"";
        let found = detect(text);
        assert_eq!(found.len(), 2);
        assert!(found[0].start < found[1].start);
        assert_eq!(found[0].language, "sql");
        assert_eq!(found[1].language, "sql");
    }

    #[test]
    fn slices_fragment_with_character_offsets() {
        // The non-ASCII `é` makes byte and character offsets differ.
        let text = "val é = \"\"\"SELECT 1\"\"\"";
        let found = detect(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].start, 11);
        assert_eq!(fragment(text, &found[0]), "SELECT 1");
        assert_eq!(
            fragment(
                text,
                &Injection {
                    language: "sql".to_string(),
                    start: 999,
                    end: 1000,
                }
            ),
            ""
        );
    }

    #[test]
    fn maps_host_offsets_inside_and_outside() {
        let text = "val q = \"\"\"SELECT 1\"\"\"";
        let found = detect(text);
        let injection = &found[0];
        assert_eq!(host_offset(injection, 0), Some(injection.start));
        assert_eq!(host_offset(injection, 3), Some(injection.start + 3));
        assert_eq!(
            host_offset(injection, injection.end - injection.start),
            Some(injection.end)
        );
        assert_eq!(
            host_offset(injection, injection.end - injection.start + 1),
            None
        );
    }

    #[test]
    fn tokenises_sql_kinds() {
        let tokens = sql_tokens("SELECT id, count(*) FROM t WHERE x = 'a' AND n = 42");
        assert!(tokens.contains(&("keyword".to_string(), "SELECT".to_string())));
        assert!(tokens.contains(&("identifier".to_string(), "id".to_string())));
        assert!(tokens.contains(&("operator".to_string(), ",".to_string())));
        assert!(tokens.contains(&("operator".to_string(), "(".to_string())));
        assert!(tokens.contains(&("keyword".to_string(), "FROM".to_string())));
        assert!(tokens.contains(&("keyword".to_string(), "WHERE".to_string())));
        assert!(tokens.contains(&("string".to_string(), "'a'".to_string())));
        assert!(tokens.contains(&("keyword".to_string(), "AND".to_string())));
        assert!(tokens.contains(&("number".to_string(), "42".to_string())));
        assert_eq!(tokens[0], ("keyword".to_string(), "SELECT".to_string()));
    }

    #[test]
    fn highlights_token_ranges_in_host_coordinates() {
        let text = "val q = \"\"\"SELECT id FROM t\"\"\"";
        assert_eq!(
            highlight_ranges(text),
            vec![
                (11, 17, "keyword".to_string()),
                (18, 20, "identifier".to_string()),
                (21, 25, "keyword".to_string()),
                (26, 27, "identifier".to_string()),
            ]
        );
    }

    #[test]
    fn summarises_injections() {
        let text = "\"SELECT 1\" + \"\"\"{\"a\": 1}\"\"\"";
        let found = detect(text);
        assert_eq!(found.len(), 2);
        assert_eq!(summary(&found), "2 injection(s): 1 sql, 1 json");
    }

    #[test]
    fn handles_empty_input() {
        assert!(detect("").is_empty());
        assert!(sql_tokens("").is_empty());
        assert!(highlight_ranges("").is_empty());
        assert_eq!(summary(&[]), "0 injection(s): 0 sql, 0 json");
        let empty = Injection {
            language: "sql".to_string(),
            start: 0,
            end: 0,
        };
        assert_eq!(fragment("", &empty), "");
        assert_eq!(host_offset(&empty, 0), Some(0));
    }
}
