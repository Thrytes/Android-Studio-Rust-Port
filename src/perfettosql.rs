//! Perfetto SQL query console.
//!
//! Traces captured by the profiler are shown as a slice table
//! (`name|ts|dur|track`) and the user narrows it with a compact SQL subset.
//! Only `WHERE`, `ORDER BY` and `LIMIT` are interpreted; every other word is
//! skipped, so a statement copied from the full Perfetto console
//! (`SELECT * FROM slice WHERE ...`) still runs against the part this module
//! understands.
//!
//! Grammar (clauses in any order, keywords case-insensitive):
//!
//! - `WHERE <field> <op> <value>`: fields `name`, `ts`, `dur`, `track`;
//!   operators `=`, `!=`, `<>`, `>`, `>=`, `<`, `<=`; a single-quoted string
//!   for `name` (a doubled quote is one quote) and a decimal number for the
//!   numeric fields.
//! - `ORDER BY <field> [ASC|DESC]`
//! - `LIMIT <n>`
//!
//! Malformed clauses are ignored rather than rejected: this is a console
//! for exploring a trace, so a half-typed query must never panic.

use std::cmp::Ordering;

/// One row of the trace slice table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slice {
    /// Slice name as reported by Perfetto.
    pub name: String,
    /// Begin timestamp, in microseconds.
    pub ts: u64,
    /// Duration in microseconds.
    pub dur: u64,
    /// Track the slice was recorded on.
    pub track: u32,
}

/// Parse the `name|ts|dur|track` table shown next to the trace.
///
/// Blank lines and malformed rows (wrong field count, unparsable numbers,
/// including the `name|ts|dur|track` header) are skipped so a pasted table
/// with a header or a truncated tail still yields every good slice.
pub fn parse_table(text: &str) -> Vec<Slice> {
    let mut slices = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split('|').collect();
        if parts.len() != 4 {
            continue;
        }
        let (ts, dur, track) = match (
            parts[1].trim().parse::<u64>(),
            parts[2].trim().parse::<u64>(),
            parts[3].trim().parse::<u32>(),
        ) {
            (Ok(ts), Ok(dur), Ok(track)) => (ts, dur, track),
            _ => continue,
        };
        slices.push(Slice {
            name: parts[0].trim().to_string(),
            ts,
            dur,
            track,
        });
    }
    slices
}

/// Run the supported SQL subset over `slices`.
///
/// An empty (or whitespace-only) query returns everything. Matching rows are
/// cloned so the caller can keep the original table around for the next
/// query.
pub fn run_query(slices: &[Slice], query: &str) -> Vec<Slice> {
    let parsed = parse(query);
    let mut rows: Vec<Slice> = slices
        .iter()
        .filter(|slice| {
            parsed
                .query
                .conditions
                .iter()
                .all(|condition| condition.matches(slice))
        })
        .cloned()
        .collect();
    if let Some(order) = &parsed.query.order {
        // Stable sort: equal keys keep their trace order.
        rows.sort_by(|left, right| order.compare(left, right));
    }
    if let Some(limit) = parsed.query.limit {
        rows.truncate(limit);
    }
    rows
}

/// Find the slice with exactly this name and duration.
///
/// Used to check that a known instrumented section (for example
/// `"Frame"` at 16_666 us) is present in a captured trace.
pub fn match_section<'a>(slices: &'a [Slice], name: &str, dur: u64) -> Option<&'a Slice> {
    slices
        .iter()
        .find(|slice| slice.name == name && slice.dur == dur)
}

/// Quote-safe form of `value` for a SQL string literal.
pub fn sql_escape(value: &str) -> String {
    value.replace('\'', "''")
}

/// One-line description of a slice table, for the console status bar.
pub fn summary(slices: &[Slice]) -> String {
    let total = slices
        .iter()
        .fold(0u64, |total, slice| total.saturating_add(slice.dur));
    format!("{} slice(s), {} us total", slices.len(), total)
}

/// List the clauses a query was understood to contain, in query order.
///
/// Shows the user what the console actually ran, which matters because
/// unrecognised text is silently skipped: `["where name", "limit 5"]`.
pub fn explain(query: &str) -> Vec<String> {
    parse(query).explain
}

/// A token of the query language.
enum Token {
    Word(String),
    Text(String),
    Number(u64),
    Symbol(String),
}

/// Split a query into words, string literals, numbers and operator symbols.
fn tokenize(query: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = query.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        match c {
            '\'' => {
                // A doubled quote inside the literal is one literal quote,
                // the same rule as SQL and as `sql_escape`.
                let mut value = String::new();
                while let Some(next) = chars.next() {
                    if next == '\'' {
                        if chars.peek() == Some(&'\'') {
                            chars.next();
                            value.push('\'');
                        } else {
                            break;
                        }
                    } else {
                        value.push(next);
                    }
                }
                tokens.push(Token::Text(value));
            }
            _ if c.is_ascii_digit() => {
                let mut number = u64::from(c.to_digit(10).unwrap_or(0));
                while let Some(digit) = chars.peek().and_then(|next| next.to_digit(10)) {
                    // Saturate instead of overflowing on a huge literal.
                    number = number.saturating_mul(10).saturating_add(u64::from(digit));
                    chars.next();
                }
                tokens.push(Token::Number(number));
            }
            _ if c.is_alphabetic() || c == '_' => {
                let mut word = String::new();
                word.push(c);
                while let Some(next) = chars.peek() {
                    if next.is_alphanumeric() || *next == '_' {
                        word.push(*next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                tokens.push(Token::Word(word));
            }
            '>' | '<' | '=' | '!' => {
                // Keep two-character operators together so `>=` is one token.
                let mut symbol = c.to_string();
                if let Some(next) = chars.peek() {
                    if *next == '=' || (c == '<' && *next == '>') {
                        symbol.push(*next);
                        chars.next();
                    }
                }
                tokens.push(Token::Symbol(symbol));
            }
            _ => tokens.push(Token::Symbol(c.to_string())),
        }
    }
    tokens
}

/// A column the console can filter and sort on.
#[derive(Clone, Copy)]
enum Field {
    Name,
    Ts,
    Dur,
    Track,
}

impl Field {
    /// Field name as written in a query and in `explain`.
    fn label(self) -> &'static str {
        match self {
            Field::Name => "name",
            Field::Ts => "ts",
            Field::Dur => "dur",
            Field::Track => "track",
        }
    }

    /// Compare this column of two slices.
    fn compare(self, left: &Slice, right: &Slice) -> Ordering {
        match self {
            Field::Name => left.name.cmp(&right.name),
            Field::Ts => left.ts.cmp(&right.ts),
            Field::Dur => left.dur.cmp(&right.dur),
            Field::Track => left.track.cmp(&right.track),
        }
    }
}

/// Resolve a word to a field, case-insensitively.
fn parse_field(token: &Token) -> Option<Field> {
    let word = match token {
        Token::Word(word) => word,
        _ => return None,
    };
    if word.eq_ignore_ascii_case("name") {
        Some(Field::Name)
    } else if word.eq_ignore_ascii_case("ts") {
        Some(Field::Ts)
    } else if word.eq_ignore_ascii_case("dur") {
        Some(Field::Dur)
    } else if word.eq_ignore_ascii_case("track") {
        Some(Field::Track)
    } else {
        None
    }
}

/// Comparison operator of a `WHERE` clause.
#[derive(Clone, Copy)]
enum Op {
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
}

impl Op {
    fn parse(symbol: &str) -> Option<Op> {
        match symbol {
            "=" => Some(Op::Eq),
            "!=" | "<>" => Some(Op::Ne),
            ">" => Some(Op::Gt),
            ">=" => Some(Op::Ge),
            "<" => Some(Op::Lt),
            "<=" => Some(Op::Le),
            _ => None,
        }
    }

    /// Apply the operator to two ordered values.
    fn apply<T: Ord>(self, left: T, right: T) -> bool {
        match self {
            Op::Eq => left == right,
            Op::Ne => left != right,
            Op::Gt => left > right,
            Op::Ge => left >= right,
            Op::Lt => left < right,
            Op::Le => left <= right,
        }
    }
}

/// Right-hand side of a `WHERE` clause.
enum Value {
    Text(String),
    Number(u64),
}

/// One parsed `WHERE` condition.
struct Condition {
    field: Field,
    op: Op,
    value: Value,
}

impl Condition {
    fn matches(&self, slice: &Slice) -> bool {
        match &self.value {
            Value::Text(value) => {
                matches!(self.field, Field::Name)
                    && self.op.apply(slice.name.as_str(), value.as_str())
            }
            Value::Number(value) => {
                let actual = match self.field {
                    Field::Ts => slice.ts,
                    Field::Dur => slice.dur,
                    Field::Track => u64::from(slice.track),
                    // The parser never pairs a number with a name; be safe.
                    Field::Name => return false,
                };
                self.op.apply(actual, *value)
            }
        }
    }
}

/// One parsed `ORDER BY` key.
struct Order {
    field: Field,
    descending: bool,
}

impl Order {
    fn compare(&self, left: &Slice, right: &Slice) -> Ordering {
        let ordering = self.field.compare(left, right);
        if self.descending {
            ordering.reverse()
        } else {
            ordering
        }
    }
}

/// Everything the console understood from one query string.
struct Query {
    conditions: Vec<Condition>,
    order: Option<Order>,
    limit: Option<usize>,
}

/// A parsed query plus the clause labels `explain` reports.
struct Parsed {
    query: Query,
    explain: Vec<String>,
}

/// Parse the supported subset, recording what was recognised.
///
/// Unknown words are skipped instead of failing the whole query, which lets
/// `SELECT ... FROM ...` prefixes and trailing semicolons pass through.
fn parse(query: &str) -> Parsed {
    let tokens = tokenize(query);
    let mut parsed = Parsed {
        query: Query {
            conditions: Vec::new(),
            order: None,
            limit: None,
        },
        explain: Vec::new(),
    };
    let mut index = 0;
    while index < tokens.len() {
        let word = match &tokens[index] {
            Token::Word(word) => word.as_str(),
            _ => {
                index += 1;
                continue;
            }
        };
        if word.eq_ignore_ascii_case("where") {
            if let Some((condition, next)) = parse_condition(&tokens, index + 1) {
                parsed
                    .explain
                    .push(format!("where {}", condition.field.label()));
                parsed.query.conditions.push(condition);
                index = next;
                continue;
            }
        } else if word.eq_ignore_ascii_case("order") {
            if let Some((order, next)) = parse_order(&tokens, index + 1) {
                parsed.explain.push(format!(
                    "order by {} {}",
                    order.field.label(),
                    if order.descending { "desc" } else { "asc" }
                ));
                parsed.query.order = Some(order);
                index = next;
                continue;
            }
        } else if word.eq_ignore_ascii_case("limit") {
            if let Some((limit, next)) = parse_limit(&tokens, index + 1) {
                parsed.explain.push(format!("limit {}", limit));
                parsed.query.limit = Some(limit);
                index = next;
                continue;
            }
        }
        index += 1;
    }
    parsed
}

/// `WHERE <field> <op> <value>` starting at `start`; returns the condition
/// and the index after it.
fn parse_condition(tokens: &[Token], start: usize) -> Option<(Condition, usize)> {
    let field = parse_field(tokens.get(start)?)?;
    let op = match tokens.get(start + 1)? {
        Token::Symbol(symbol) => Op::parse(symbol)?,
        _ => return None,
    };
    let value = match (field, tokens.get(start + 2)?) {
        (Field::Name, Token::Text(text)) => Value::Text(text.clone()),
        // A name only compares against a quoted string, numeric fields only
        // against a number; anything else is a malformed clause.
        (Field::Name, _) => return None,
        (_, Token::Number(number)) => Value::Number(*number),
        (_, _) => return None,
    };
    Some((Condition { field, op, value }, start + 3))
}

/// `ORDER BY <field> [ASC|DESC]` starting just after `ORDER`.
fn parse_order(tokens: &[Token], start: usize) -> Option<(Order, usize)> {
    match tokens.get(start)? {
        Token::Word(word) if word.eq_ignore_ascii_case("by") => {}
        _ => return None,
    }
    let field = parse_field(tokens.get(start + 1)?)?;
    let mut descending = false;
    let mut next = start + 2;
    if let Some(Token::Word(word)) = tokens.get(next) {
        if word.eq_ignore_ascii_case("desc") {
            descending = true;
            next += 1;
        } else if word.eq_ignore_ascii_case("asc") {
            next += 1;
        }
    }
    Some((Order { field, descending }, next))
}

/// `LIMIT <n>` starting just after `LIMIT`.
fn parse_limit(tokens: &[Token], start: usize) -> Option<(usize, usize)> {
    match tokens.get(start)? {
        Token::Number(value) => Some((usize::try_from(*value).unwrap_or(usize::MAX), start + 1)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three slices, deliberately out of duration order.
    fn sample() -> Vec<Slice> {
        parse_table(
            "Inflate|100|250|1\n\
             Measure|200|80|1\n\
             Draw|300|450|2\n",
        )
    }

    #[test]
    fn parses_table_and_skips_malformed_rows() {
        let slices = parse_table(
            "name|ts|dur|track\n\
             Draw|10|20|3\n\
             \n\
             missing fields|1|2\n\
             bad number|x|2|3\n\
             extra|1|2|3|4\n\
             overflow|1|2|4294967296\n",
        );
        assert_eq!(slices.len(), 1);
        assert_eq!(
            slices[0],
            Slice {
                name: "Draw".to_string(),
                ts: 10,
                dur: 20,
                track: 3,
            }
        );
    }

    #[test]
    fn runs_where_name() {
        let rows = run_query(&sample(), "WHERE name = 'Draw'");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Draw");

        let quoted = parse_table("it's|1|2|0");
        assert_eq!(run_query(&quoted, "where name = 'it''s'").len(), 1);
    }

    #[test]
    fn runs_where_dur() {
        let rows = run_query(&sample(), "where dur > 100");
        let names: Vec<&str> = rows.iter().map(|slice| slice.name.as_str()).collect();
        assert_eq!(names, vec!["Inflate", "Draw"]);

        let rows = run_query(&sample(), "WHERE dur <= 80");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Measure");
    }

    #[test]
    fn orders_by_duration_descending_and_ts_ascending() {
        let rows = run_query(&sample(), "ORDER BY dur DESC");
        let durs: Vec<u64> = rows.iter().map(|slice| slice.dur).collect();
        assert_eq!(durs, vec![450, 250, 80]);

        let rows = run_query(&sample(), "order by ts asc");
        let stamps: Vec<u64> = rows.iter().map(|slice| slice.ts).collect();
        assert_eq!(stamps, vec![100, 200, 300]);
    }

    #[test]
    fn limits_rows() {
        let rows = run_query(&sample(), "limit 2");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "Inflate");
        assert!(run_query(&sample(), "LIMIT 0").is_empty());
    }

    #[test]
    fn combines_clauses_in_any_order() {
        let rows = run_query(&sample(), "limit 1 order by dur desc where dur > 100");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Draw");

        // Same clauses in the usual SQL order must agree.
        let rows = run_query(&sample(), "WHERE dur > 100 ORDER BY dur DESC LIMIT 1");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Draw");
    }

    #[test]
    fn no_match_is_empty_and_empty_query_returns_all() {
        assert!(run_query(&sample(), "where name = 'missing'").is_empty());
        assert_eq!(run_query(&sample(), "").len(), 3);
        assert_eq!(run_query(&sample(), "   ").len(), 3);
    }

    #[test]
    fn matches_section_by_name_and_duration() {
        let slices = sample();
        let found = match_section(&slices, "Draw", 450).expect("section present");
        assert_eq!(found.track, 2);
        assert!(match_section(&slices, "Draw", 449).is_none());
        assert!(match_section(&slices, "Missing", 450).is_none());
    }

    #[test]
    fn escapes_single_quotes() {
        assert_eq!(sql_escape("it's"), "it''s");
        assert_eq!(sql_escape("plain"), "plain");
        assert_eq!(sql_escape("''"), "''''");
    }

    #[test]
    fn summarises_slices() {
        let slices = vec![
            Slice {
                name: "a".to_string(),
                ts: 0,
                dur: 100,
                track: 0,
            },
            Slice {
                name: "b".to_string(),
                ts: 0,
                dur: 200,
                track: 0,
            },
            Slice {
                name: "c".to_string(),
                ts: 0,
                dur: 150,
                track: 0,
            },
        ];
        assert_eq!(summary(&slices), "3 slice(s), 450 us total");
        assert_eq!(summary(&[]), "0 slice(s), 0 us total");
    }

    #[test]
    fn explains_recognised_clauses() {
        assert_eq!(
            explain("WHERE name = 'Draw' ORDER BY dur DESC LIMIT 5"),
            vec!["where name", "order by dur desc", "limit 5"]
        );
        assert_eq!(explain("order by ts asc"), vec!["order by ts asc"]);
        assert!(explain("select * from slices").is_empty());
        assert!(explain("").is_empty());
    }
}
