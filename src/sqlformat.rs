//! Read-only SQL formatting for the Database Inspector editor.
//!
//! The inspector never executes SQL, so this module only has to make a query
//! readable without changing what it means. A small lexer keeps string
//! literals, quoted identifiers and comments as opaque slices, and keyword
//! casing plus layout are decided over that token stream. Malformed SQL is
//! formatted as far as possible instead of panicking.

/// Keywords recognised for casing. Multi-word clauses are built from these.
static KEYWORDS: &[&str] = &[
    "ADD",
    "ALL",
    "ALTER",
    "AND",
    "AS",
    "ASC",
    "ATTACH",
    "AUTOINCREMENT",
    "BEGIN",
    "BETWEEN",
    "BY",
    "CASE",
    "CAST",
    "CHECK",
    "COLLATE",
    "COLUMN",
    "COMMIT",
    "CONFLICT",
    "CONSTRAINT",
    "CREATE",
    "CROSS",
    "CURRENT",
    "DATABASE",
    "DEFAULT",
    "DELETE",
    "DESC",
    "DETACH",
    "DISTINCT",
    "DO",
    "DROP",
    "ELSE",
    "END",
    "ESCAPE",
    "EXCEPT",
    "EXCLUDED",
    "EXISTS",
    "EXPLAIN",
    "FALSE",
    "FILTER",
    "FIRST",
    "FOLLOWING",
    "FOREIGN",
    "FROM",
    "FULL",
    "GLOB",
    "GROUP",
    "HAVING",
    "IF",
    "IN",
    "INDEX",
    "INNER",
    "INSERT",
    "INTERSECT",
    "INTO",
    "IS",
    "JOIN",
    "KEY",
    "LAST",
    "LEFT",
    "LIKE",
    "LIMIT",
    "MATCH",
    "NATURAL",
    "NOT",
    "NOTHING",
    "NULL",
    "OFFSET",
    "ON",
    "OR",
    "ORDER",
    "OUTER",
    "OVER",
    "PARTITION",
    "PRAGMA",
    "PRECEDING",
    "PRIMARY",
    "RANGE",
    "RECURSIVE",
    "REFERENCES",
    "REGEXP",
    "REPLACE",
    "RETURNING",
    "RIGHT",
    "ROLLBACK",
    "ROW",
    "ROWS",
    "SELECT",
    "SET",
    "TABLE",
    "TEMP",
    "TEMPORARY",
    "THEN",
    "TRANSACTION",
    "TRUE",
    "UNBOUNDED",
    "UNION",
    "UNIQUE",
    "UPDATE",
    "USING",
    "VACUUM",
    "VALUES",
    "VIEW",
    "WHEN",
    "WHERE",
    "WINDOW",
    "WITH",
];

/// Clause openers: each one starts a new output line.
static CLAUSES: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "GROUP BY",
    "HAVING",
    "ORDER BY",
    "LIMIT",
    "JOIN",
    "LEFT JOIN",
    "LEFT OUTER JOIN",
    "RIGHT JOIN",
    "RIGHT OUTER JOIN",
    "INNER JOIN",
    "CROSS JOIN",
    "ON",
    "INSERT INTO",
    "VALUES",
    "UPDATE",
    "SET",
    "DELETE FROM",
    "UNION ALL",
    "UNION",
];

/// Format `sql` as one clause per line, with SELECT column lists indented.
///
/// Whitespace is normalised, keywords are uppercased and a trailing
/// semicolon is guaranteed. Literals, quoted identifiers and comments keep
/// their exact text.
pub fn format(sql: &str) -> String {
    let tokens = lex(sql);
    if tokens.is_empty() {
        return String::new();
    }

    let mut writer = Writer::new();
    let mut depth = 0usize;
    let mut select_depth: Option<usize> = None;
    // Restores the enclosing SELECT list after a parenthesised subquery.
    let mut select_stack: Vec<Option<usize>> = Vec::new();

    let mut index = 0;
    while index < tokens.len() {
        let token = &tokens[index];
        match token.kind {
            Kind::Word => {
                if let Some(clause) = clause_at(&tokens, index) {
                    let words = clause.split(' ').count();
                    writer.begin_line(depth * 4);
                    writer.word(clause);
                    if clause == "SELECT" {
                        select_depth = Some(depth);
                        writer.begin_line((depth + 1) * 4);
                    } else if select_depth == Some(depth) {
                        select_depth = None;
                    }
                    index += words;
                    continue;
                }
                if is_keyword(token.text) {
                    writer.word(&token.text.to_ascii_uppercase());
                } else {
                    writer.word(token.text);
                }
            }
            Kind::Number | Kind::Text => writer.word(token.text),
            Kind::LineComment | Kind::BlockComment => {
                writer.begin_line(depth * 4);
                writer.word(token.text);
                writer.flush();
            }
            Kind::Symbol => match token.text {
                "," => {
                    writer.comma();
                    if select_depth == Some(depth) {
                        writer.begin_line((depth + 1) * 4);
                    } else {
                        writer.space();
                    }
                }
                ";" => writer.semicolon(),
                "(" => {
                    writer.open_paren();
                    select_stack.push(select_depth);
                    depth += 1;
                }
                ")" => {
                    writer.close_paren();
                    depth = depth.saturating_sub(1);
                    select_depth = select_stack.pop().unwrap_or(None);
                }
                "." | "::" | ":" => writer.tight(token.text),
                // `*` is both the wildcard and multiplication: spacing it like
                // a word keeps `count(*)` tight and `a * b` readable.
                "*" => writer.word(token.text),
                _ => writer.operator(token.text),
            },
        }
        index += 1;
    }

    writer.flush();
    let mut lines = writer.lines;
    ensure_terminator(&mut lines);
    lines.join("\n")
}

/// Uppercase keywords only, leaving layout and whitespace untouched.
pub fn upper_keywords(sql: &str) -> String {
    let tokens = lex(sql);
    let mut out = String::with_capacity(sql.len());
    let mut copied = 0;
    for token in &tokens {
        out.push_str(&sql[copied..token.start]);
        if token.kind == Kind::Word && is_keyword(token.text) {
            out.push_str(&token.text.to_ascii_uppercase());
        } else {
            out.push_str(token.text);
        }
        copied = token.start + token.text.len();
    }
    out.push_str(&sql[copied..]);
    out
}

/// Keywords understood by [`format`] and [`upper_keywords`].
pub fn keywords() -> &'static [&'static str] {
    KEYWORDS
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Word,
    Number,
    Text,
    Symbol,
    LineComment,
    BlockComment,
}

#[derive(Clone, Copy, Debug)]
struct Token<'a> {
    kind: Kind,
    /// Exact source text; the lexer never rewrites it.
    text: &'a str,
    /// Byte offset of `text`, used to copy the gaps between tokens.
    start: usize,
}

/// Split `sql` into tokens, keeping literals, identifiers and comments whole.
fn lex(sql: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut pos = 0;
    while pos < sql.len() {
        // `pos` always sits on a char boundary.
        let c = match sql[pos..].chars().next() {
            Some(c) => c,
            None => break,
        };
        if c.is_whitespace() {
            pos += c.len_utf8();
            continue;
        }

        let start = pos;
        let kind = if c == '\'' || c == '"' || c == '`' {
            pos = scan_quoted(sql, pos, c);
            Kind::Text
        } else if c == '[' {
            pos = scan_bracket(sql, pos);
            Kind::Text
        } else if c == '-' && sql[pos..].starts_with("--") {
            pos = sql[pos..].find('\n').map_or(sql.len(), |n| pos + n);
            Kind::LineComment
        } else if c == '/' && sql[pos..].starts_with("/*") {
            pos = match sql[pos + 2..].find("*/") {
                Some(n) => pos + 2 + n + 2,
                None => sql.len(),
            };
            Kind::BlockComment
        } else if is_word_start(c) {
            pos += c.len_utf8();
            while let Some(next) = sql[pos..].chars().next() {
                if is_word_char(next) {
                    pos += next.len_utf8();
                } else {
                    break;
                }
            }
            Kind::Word
        } else if c.is_ascii_digit() {
            pos += c.len_utf8();
            while let Some(next) = sql[pos..].chars().next() {
                if next.is_ascii_alphanumeric() || next == '.' || next == '_' {
                    pos += next.len_utf8();
                } else {
                    break;
                }
            }
            Kind::Number
        } else {
            // Keep two-character operators together so spacing decisions see
            // `<=` as one token instead of `<` followed by `=`.
            let mut len = c.len_utf8();
            if let Some(pair) = sql[pos..].get(..2) {
                if matches!(
                    pair,
                    "<=" | ">=" | "<>" | "!=" | "==" | "||" | "&&" | "::" | "->" | "=>"
                ) {
                    len = 2;
                }
            }
            pos += len;
            Kind::Symbol
        };
        tokens.push(Token {
            kind,
            text: &sql[start..pos],
            start,
        });
    }
    tokens
}

/// Consume a quoted run, treating a doubled quote as an escaped quote.
fn scan_quoted(sql: &str, start: usize, quote: char) -> usize {
    let mut pos = start + quote.len_utf8();
    while let Some(c) = sql[pos..].chars().next() {
        pos += c.len_utf8();
        if c == quote {
            if sql[pos..].starts_with(quote) {
                pos += quote.len_utf8();
            } else {
                return pos;
            }
        }
    }
    sql.len()
}

/// Consume `[identifier]` (SQL Server style) up to the closing bracket.
fn scan_bracket(sql: &str, start: usize) -> usize {
    match sql[start + 1..].find(']') {
        Some(n) => start + 1 + n + 1,
        None => sql.len(),
    }
}

fn is_word_start(c: char) -> bool {
    c.is_alphabetic() || matches!(c, '_' | '$' | '@' | '#')
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '@' | '#')
}

fn is_keyword(word: &str) -> bool {
    KEYWORDS
        .iter()
        .any(|keyword| word.eq_ignore_ascii_case(keyword))
}

/// Longest clause phrase starting at `index`, if any.
fn clause_at(tokens: &[Token<'_>], index: usize) -> Option<&'static str> {
    let mut best: Option<&'static str> = None;
    for clause in CLAUSES {
        let mut matched = true;
        let mut words = 0;
        for word in clause.split(' ') {
            match tokens.get(index + words) {
                Some(token)
                    if token.kind == Kind::Word && token.text.eq_ignore_ascii_case(word) => {}
                _ => {
                    matched = false;
                    break;
                }
            }
            words += 1;
        }
        if matched && best.is_none_or(|current| words > current.split(' ').count()) {
            best = Some(clause);
        }
    }
    best
}

/// Guarantee the statement ends with a semicolon, skipping trailing comments.
fn ensure_terminator(lines: &mut [String]) {
    for line in lines.iter_mut().rev() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("--") || trimmed.starts_with("/*") {
            continue;
        }
        if !trimmed.ends_with(';') {
            line.push(';');
        }
        return;
    }
}

fn needs_space(line: &str) -> bool {
    match line.chars().last() {
        Some(c) => !c.is_whitespace() && !matches!(c, '(' | '.' | ':'),
        None => false,
    }
}

/// Line builder that owns indentation and spacing decisions.
struct Writer {
    lines: Vec<String>,
    current: String,
    pending_indent: usize,
    last_was_word: bool,
    last_word_is_keyword: bool,
}

impl Writer {
    fn new() -> Self {
        Self {
            lines: Vec::new(),
            current: String::new(),
            pending_indent: 0,
            last_was_word: false,
            last_word_is_keyword: false,
        }
    }

    /// Materialise a deferred indent before the first atom of a line.
    fn ensure_indent(&mut self) {
        if self.pending_indent > 0 && self.current.trim().is_empty() {
            self.current.clear();
            for _ in 0..self.pending_indent {
                self.current.push(' ');
            }
            self.pending_indent = 0;
        }
    }

    fn flush(&mut self) {
        let line = self.current.trim_end().to_string();
        if !line.trim().is_empty() {
            self.lines.push(line);
        }
        self.current.clear();
        self.pending_indent = 0;
        self.last_was_word = false;
        self.last_word_is_keyword = false;
    }

    /// Finish the current line and defer `indent` spaces for the next one.
    fn begin_line(&mut self, indent: usize) {
        self.flush();
        self.pending_indent = indent;
    }

    fn word(&mut self, text: &str) {
        self.ensure_indent();
        if needs_space(&self.current) {
            self.current.push(' ');
        }
        self.current.push_str(text);
        self.last_was_word = true;
        self.last_word_is_keyword = is_keyword(text);
    }

    fn open_paren(&mut self) {
        self.ensure_indent();
        // `count(` stays tight, while `IN (` and `WHERE (` keep a space.
        if needs_space(&self.current) && (self.last_word_is_keyword || !self.last_was_word) {
            self.current.push(' ');
        }
        self.current.push('(');
        self.last_was_word = false;
        self.last_word_is_keyword = false;
    }

    fn close_paren(&mut self) {
        self.ensure_indent();
        self.trim_end();
        self.current.push(')');
        self.last_was_word = false;
        self.last_word_is_keyword = false;
    }

    fn comma(&mut self) {
        self.ensure_indent();
        self.trim_end();
        self.current.push(',');
        self.last_was_word = false;
        self.last_word_is_keyword = false;
    }

    fn tight(&mut self, text: &str) {
        self.ensure_indent();
        self.trim_end();
        self.current.push_str(text);
        self.last_was_word = false;
        self.last_word_is_keyword = false;
    }

    fn operator(&mut self, text: &str) {
        self.ensure_indent();
        if !self.current.trim().is_empty() {
            self.trim_end();
            self.current.push(' ');
        }
        self.current.push_str(text);
        self.current.push(' ');
        self.last_was_word = false;
        self.last_word_is_keyword = false;
    }

    fn space(&mut self) {
        if !self.current.is_empty() && !self.current.ends_with(' ') {
            self.current.push(' ');
        }
    }

    fn trim_end(&mut self) {
        while self.current.ends_with(' ') {
            self.current.pop();
        }
    }

    fn semicolon(&mut self) {
        self.ensure_indent();
        self.trim_end();
        if !self.current.trim().is_empty() {
            self.current.push(';');
        }
        self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_simple_select() {
        assert_eq!(
            format("select id, name from users where id = 1"),
            "SELECT\n    id,\n    name\nFROM users\nWHERE id = 1;"
        );
    }

    #[test]
    fn keeps_and_inside_parenthesised_where() {
        assert_eq!(
            format("select * from t where (a = 1 and b = 2) or c = 3"),
            "SELECT\n    *\nFROM t\nWHERE (a = 1 AND b = 2) OR c = 3;"
        );
    }

    #[test]
    fn leaves_string_literals_alone() {
        let sql = "select 'select from' from t";
        assert_eq!(format(sql), "SELECT\n    'select from'\nFROM t;");
        assert!(upper_keywords(sql).contains("'select from'"));
    }

    #[test]
    fn normalises_multiline_input() {
        let sql = "select a,\n       b\n  from t\n where a=1";
        assert_eq!(format(sql), "SELECT\n    a,\n    b\nFROM t\nWHERE a = 1;");
    }

    #[test]
    fn format_is_idempotent() {
        let sql = "select a, count(*), (select max(x) from u where u.id = t.id) \
                   from t left join v on v.id = t.id \
                   where t.x in (1, 2) order by a desc limit 10";
        let once = format(sql);
        assert_eq!(format(&once), once);
    }

    #[test]
    fn keeps_double_quoted_identifiers() {
        let out = format("select \"from\" from t");
        assert_eq!(out, "SELECT\n    \"from\"\nFROM t;");
        assert!(!out.contains("\"FROM\""));
    }

    #[test]
    fn upper_keywords_only_changes_words() {
        assert_eq!(
            upper_keywords("select a from t where b = 'select'"),
            "SELECT a FROM t WHERE b = 'select'"
        );
    }

    #[test]
    fn exposes_keyword_table() {
        assert!(keywords().contains(&"SELECT"));
        assert!(keywords().contains(&"WHERE"));
    }
}
