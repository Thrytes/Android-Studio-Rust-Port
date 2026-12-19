//! Logcat query language: parsing and matching.
//!
//! The Logcat tool window's search field accepts a small query language and
//! this module is its pure model: it turns the typed text into [`Term`]s and
//! decides whether a log [`Entry`] passes them. It never touches the UI, a
//! device, or the log buffer itself.
//!
//! # Grammar
//!
//! ```text
//! query := term*                      all terms must match
//! term  := '-'? ( text | field )
//! field := key ':' value
//! text  := word | '"' ... '"'
//! value := word | '"' ... '"'
//! ```
//!
//! Terms are separated by whitespace. A leading `-` negates the term.
//!
//! # Fields
//!
//! | Key | Aliases | Matches |
//! |---|---|---|
//! | `tag:` | | the tag, exactly, case-insensitively |
//! | `package:` | `pkg:` | the package name, exactly |
//! | `process:` | `proc:` | the process name, exactly |
//! | `pid:` | | the process id |
//! | `tid:` | | the thread id |
//! | `level:` | `l:` | severity at least this high (`v`, `d`, `i`, `w`, `e`, `f` or a name) |
//! | `message:` | `msg:`, `m:` | the message containing the value |
//! | `age:` | | entries no older than the value (`30s`, `5m`, `2h`, `1d`, or bare seconds) |
//!
//! Everything else is free text and is matched against the tag and the
//! message. Unknown keys stay text - colons are common in real searches
//! (`http://...`, `TODO:`) and dropping them would silently change what the
//! user is looking for.
//!
//! # Quoting
//!
//! Double quotes group whitespace: `tag:"My Tag"`. Inside quotes `\"` is a
//! literal quote and `\\` a literal backslash; outside quotes a backslash is
//! just a character. A token that consists *entirely* of quoted text is never
//! treated as a field or negated, so `"level:error"` searches for that text.
//! An unterminated quote simply runs to the end of the input.
//!
//! # Malformed input
//!
//! [`parse`] never fails and never panics. A known key with an invalid value
//! (`level:banana`, `age:soon`, `pid:-1`) is dropped and reported in
//! [`Query::errors`]; the rest of the query still parses. Matching is
//! likewise infallible: a field the entry does not carry never matches
//! positively, and therefore always matches when negated.

use std::fmt;

/// Logcat severity, ordered from least to most severe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Verbose,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

impl Level {
    /// Single-letter code used by logcat (`V`, `D`, `I`, `W`, `E`, `F`).
    pub fn letter(self) -> char {
        match self {
            Level::Verbose => 'V',
            Level::Debug => 'D',
            Level::Info => 'I',
            Level::Warn => 'W',
            Level::Error => 'E',
            Level::Fatal => 'F',
        }
    }

    /// Lowercase name used in queries: `verbose` through `fatal`.
    pub fn name(self) -> &'static str {
        match self {
            Level::Verbose => "verbose",
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
            Level::Fatal => "fatal",
        }
    }

    /// Parse a level name, `warn`ing alias, or single letter, case-insensitively.
    ///
    /// Returns `None` for anything else; the caller decides whether that is an
    /// error or a reason to treat the term as text.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "v" | "verbose" => Some(Level::Verbose),
            "d" | "debug" => Some(Level::Debug),
            "i" | "info" => Some(Level::Info),
            "w" | "warn" | "warning" => Some(Level::Warn),
            "e" | "error" => Some(Level::Error),
            "f" | "fatal" => Some(Level::Fatal),
            _ => None,
        }
    }

    /// True when `self` is at least as severe as `minimum`.
    pub fn at_least(self, minimum: Level) -> bool {
        self >= minimum
    }
}

/// One log record, as much of it as a query can filter on.
///
/// The Logcat view builds this from a parsed log line; fields that a line does
/// not carry stay `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry<'a> {
    /// Severity of the line.
    pub level: Level,
    /// Tag column, for example `ActivityManager`.
    pub tag: &'a str,
    /// Message after the `tag:` separator.
    pub message: &'a str,
    /// Package name, when the log source knows it.
    pub package: Option<&'a str>,
    /// Process name, when the log source knows it.
    pub process: Option<&'a str>,
    /// Process id.
    pub pid: Option<u32>,
    /// Thread id.
    pub tid: Option<u32>,
    /// How long ago the line was logged, in seconds.
    pub age_secs: Option<u64>,
}

impl<'a> Entry<'a> {
    /// An entry with only the fields every log line has; the rest are `None`.
    pub fn new(level: Level, tag: &'a str, message: &'a str) -> Self {
        Entry {
            level,
            tag,
            message,
            package: None,
            process: None,
            pid: None,
            tid: None,
            age_secs: None,
        }
    }
}

/// A field a query term can filter on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Tag,
    Package,
    Process,
    Pid,
    Tid,
    Level,
    Message,
    Age,
}

impl Field {
    /// Parse a field name or alias, case-insensitively.
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "tag" => Some(Field::Tag),
            "package" | "pkg" => Some(Field::Package),
            "process" | "proc" => Some(Field::Process),
            "pid" => Some(Field::Pid),
            "tid" => Some(Field::Tid),
            "level" | "l" => Some(Field::Level),
            "message" | "msg" | "m" => Some(Field::Message),
            "age" => Some(Field::Age),
            _ => None,
        }
    }

    /// Canonical key, as printed by [`to_query`].
    pub fn name(self) -> &'static str {
        match self {
            Field::Tag => "tag",
            Field::Package => "package",
            Field::Process => "process",
            Field::Pid => "pid",
            Field::Tid => "tid",
            Field::Level => "level",
            Field::Message => "message",
            Field::Age => "age",
        }
    }
}

/// What a [`Term`] filters on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TermKind {
    /// Free text, matched against the tag and the message.
    Text(String),
    /// A `key:value` filter.
    Field { key: Field, value: String },
}

/// One term of a query.
///
/// Terms are ANDed: every term must be satisfied. A negated term is satisfied
/// when its filter does *not* match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    /// Whether the term was prefixed with `-`.
    pub negated: bool,
    /// The filter itself.
    pub kind: TermKind,
}

impl Term {
    /// Whether `entry` satisfies this term.
    ///
    /// Hand-built terms with unparseable values simply do not match instead of
    /// panicking.
    pub fn matches(&self, entry: &Entry<'_>) -> bool {
        let hit = match &self.kind {
            TermKind::Text(text) => {
                contains_ignore_case(entry.tag, text) || contains_ignore_case(entry.message, text)
            }
            TermKind::Field { key, value } => field_matches(*key, value, entry),
        };
        hit != self.negated
    }
}

/// Why a term could not be parsed. The term is dropped from [`Query::terms`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseErrorKind {
    /// A `level:` value that is not a known level.
    InvalidLevel,
    /// An `age:` value that is not `<number>[s|m|h|d]`.
    InvalidAge,
    /// A `pid:` or `tid:` value that is not a non-negative integer.
    InvalidNumber,
}

impl fmt::Display for ParseErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseErrorKind::InvalidLevel => f.write_str("unknown level"),
            ParseErrorKind::InvalidAge => {
                f.write_str("expected a duration such as 30s, 5m, 2h or 1d")
            }
            ParseErrorKind::InvalidNumber => f.write_str("expected a non-negative integer"),
        }
    }
}

/// A term that was recognised as a field but had an invalid value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// Byte offset of the term in the original input.
    pub offset: usize,
    /// The offending term without its leading `-`.
    pub term: String,
    /// What was wrong with it.
    pub kind: ParseErrorKind,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}`: {}", self.term, self.kind)
    }
}

/// A parsed query.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    /// Terms that must all match, in the order they were written.
    pub terms: Vec<Term>,
    /// Terms that were dropped because their value was invalid.
    pub errors: Vec<ParseError>,
}

impl Query {
    /// Whether `entry` satisfies every term.
    ///
    /// An empty query matches everything.
    pub fn matches(&self, entry: &Entry<'_>) -> bool {
        self.terms.iter().all(|term| term.matches(entry))
    }

    /// Whether parsing produced no errors.
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }
}

/// Parse `input` into a [`Query`]. Never fails; bad field values end up in
/// [`Query::errors`].
pub fn parse(input: &str) -> Query {
    let mut query = Query::default();
    for token in tokenize(input) {
        push_term(&mut query, token);
    }
    query
}

/// Whether `entry` satisfies `query`. Same as [`Query::matches`].
pub fn matches(query: &Query, entry: &Entry<'_>) -> bool {
    query.matches(entry)
}

/// Render `query` back into query text.
///
/// Terms are quoted where needed so that re-parsing the result gives the same
/// terms back. Dropped (error) terms are not rendered.
pub fn to_query(query: &Query) -> String {
    let mut parts = Vec::with_capacity(query.terms.len());
    for term in &query.terms {
        parts.push(render_term(term));
    }
    parts.join(" ")
}

/// Parse an age value into seconds.
///
/// Accepts a non-negative integer with an optional unit suffix: `s` (seconds,
/// also the default), `m` (minutes), `h` (hours) or `d` (days), each
/// case-insensitive. Overflow returns `None`.
pub fn parse_age(value: &str) -> Option<u64> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let (digits, unit_secs) = match value.as_bytes().last() {
        Some(b's') | Some(b'S') => (&value[..value.len() - 1], 1),
        Some(b'm') | Some(b'M') => (&value[..value.len() - 1], 60),
        Some(b'h') | Some(b'H') => (&value[..value.len() - 1], 60 * 60),
        Some(b'd') | Some(b'D') => (&value[..value.len() - 1], 24 * 60 * 60),
        _ => (value, 1),
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u64>().ok()?.checked_mul(unit_secs)
}

/// One whitespace-delimited token with its quotes already processed.
struct Token {
    /// Content with quotes removed and escapes resolved.
    text: String,
    /// True when the token was nothing but quoted text.
    fully_quoted: bool,
    /// Byte offset of the token start in the input.
    offset: usize,
}

/// Split `input` into tokens, honouring double quotes and `\` escapes inside
/// them. An unterminated quote runs to the end of the input.
fn tokenize(input: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = input.char_indices().peekable();
    while let Some(&(start, first)) = chars.peek() {
        if first.is_whitespace() {
            chars.next();
            continue;
        }
        let mut text = String::new();
        let mut in_quotes = false;
        let mut saw_quote = false;
        let mut saw_plain = false;
        while let Some((_, ch)) = chars.next() {
            match ch {
                '"' => {
                    saw_quote = true;
                    in_quotes = !in_quotes;
                }
                '\\' if in_quotes => match chars.next() {
                    Some((_, escaped)) => text.push(escaped),
                    None => text.push('\\'),
                },
                ch if ch.is_whitespace() && !in_quotes => break,
                ch => {
                    if !in_quotes {
                        saw_plain = true;
                    }
                    text.push(ch);
                }
            }
        }
        let unterminated = in_quotes;
        tokens.push(Token {
            text,
            fully_quoted: saw_quote && !saw_plain && !unterminated,
            offset: start,
        });
    }
    tokens
}

/// Turn one token into a [`Term`], or record why it could not be one.
fn push_term(query: &mut Query, token: Token) {
    let mut text = token.text;
    let mut negated = false;
    // A fully quoted token is literal text, so `"-x"` keeps its dash.
    if !token.fully_quoted {
        if let Some(rest) = text.strip_prefix('-') {
            if !rest.is_empty() {
                negated = true;
                text = rest.to_string();
            }
        }
    }

    let candidate = if token.fully_quoted {
        None
    } else {
        text.split_once(':').and_then(|(key, value)| {
            let field = Field::parse(key)?;
            if value.is_empty() {
                None
            } else {
                Some((field, value.to_string()))
            }
        })
    };

    if let Some((field, value)) = candidate {
        match validate(field, &value) {
            Ok(()) => {
                query.terms.push(Term {
                    negated,
                    kind: TermKind::Field { key: field, value },
                });
                return;
            }
            Err(kind) => {
                query.errors.push(ParseError {
                    offset: token.offset,
                    term: text,
                    kind,
                });
                return;
            }
        }
    }

    if !text.is_empty() {
        query.terms.push(Term {
            negated,
            kind: TermKind::Text(text),
        });
    }
}

/// Check a field value at parse time so the error can be reported once,
/// instead of the term silently matching nothing forever.
fn validate(field: Field, value: &str) -> Result<(), ParseErrorKind> {
    match field {
        Field::Level => Level::parse(value)
            .map(|_| ())
            .ok_or(ParseErrorKind::InvalidLevel),
        Field::Age => parse_age(value)
            .map(|_| ())
            .ok_or(ParseErrorKind::InvalidAge),
        Field::Pid | Field::Tid => value
            .parse::<u32>()
            .map(|_| ())
            .map_err(|_| ParseErrorKind::InvalidNumber),
        Field::Tag | Field::Package | Field::Process | Field::Message => Ok(()),
    }
}

/// Whether one field filter matches `entry`.
fn field_matches(field: Field, value: &str, entry: &Entry<'_>) -> bool {
    match field {
        Field::Tag => eq_ignore_case(entry.tag, value),
        Field::Package => entry
            .package
            .map_or(false, |package| eq_ignore_case(package, value)),
        Field::Process => entry
            .process
            .map_or(false, |process| eq_ignore_case(process, value)),
        Field::Pid => match value.parse::<u32>() {
            Ok(wanted) => entry.pid == Some(wanted),
            Err(_) => false,
        },
        Field::Tid => match value.parse::<u32>() {
            Ok(wanted) => entry.tid == Some(wanted),
            Err(_) => false,
        },
        Field::Level => Level::parse(value).map_or(false, |minimum| entry.level.at_least(minimum)),
        Field::Message => contains_ignore_case(entry.message, value),
        Field::Age => parse_age(value)
            .map_or(false, |limit| entry.age_secs.map_or(false, |age| age <= limit)),
    }
}

/// Render one term, quoting text that would otherwise parse differently.
fn render_term(term: &Term) -> String {
    let body = match &term.kind {
        TermKind::Text(text) => quote_text(text),
        TermKind::Field { key, value } => format!("{}:{}", key.name(), quote_value(value)),
    };
    if term.negated {
        format!("-{body}")
    } else {
        body
    }
}

/// Quote free text that contains whitespace, a quote, a backslash, a colon, or
/// that starts with `-` - all of which would change how it parses.
fn quote_text(text: &str) -> String {
    let needs_quotes = text.is_empty()
        || text.starts_with('-')
        || text.contains(':')
        || needs_value_quotes(text);
    if needs_quotes {
        escape_quoted(text)
    } else {
        text.to_string()
    }
}

/// Quote a field value when it would otherwise split into several tokens.
fn quote_value(value: &str) -> String {
    if needs_value_quotes(value) {
        escape_quoted(value)
    } else {
        value.to_string()
    }
}

fn needs_value_quotes(text: &str) -> bool {
    text.is_empty()
        || text
            .chars()
            .any(|ch| ch.is_whitespace() || ch == '"' || ch == '\\')
}

/// Wrap `text` in quotes, escaping quotes and backslashes for the tokenizer.
fn escape_quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        if ch == '"' || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

/// Compare two strings, case-insensitively.
fn eq_ignore_case(left: &str, right: &str) -> bool {
    if left.is_ascii() && right.is_ascii() {
        left.eq_ignore_ascii_case(right)
    } else {
        left.to_lowercase() == right.to_lowercase()
    }
}

/// Whether `haystack` contains `needle`, case-insensitively. An empty needle
/// matches everything.
fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle.is_ascii() {
        haystack
            .as_bytes()
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
    } else {
        haystack.to_lowercase().contains(&needle.to_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Term {
        Term {
            negated: false,
            kind: TermKind::Text(value.to_string()),
        }
    }

    fn field(key: Field, value: &str) -> Term {
        Term {
            negated: false,
            kind: TermKind::Field {
                key,
                value: value.to_string(),
            },
        }
    }

    fn negated(mut term: Term) -> Term {
        term.negated = true;
        term
    }

    fn crash_entry() -> Entry<'static> {
        Entry {
            package: Some("com.example.shop"),
            process: Some("com.example.shop"),
            pid: Some(4321),
            tid: Some(4330),
            age_secs: Some(12),
            ..Entry::new(
                Level::Error,
                "AndroidRuntime",
                "FATAL EXCEPTION: main",
            )
        }
    }

    #[test]
    fn parses_field_terms() {
        let query = parse("tag:ActivityManager level:error pid:123");
        assert_eq!(
            query.terms,
            vec![
                field(Field::Tag, "ActivityManager"),
                field(Field::Level, "error"),
                field(Field::Pid, "123"),
            ]
        );
        assert!(query.is_valid());
    }

    #[test]
    fn parses_aliases() {
        let query = parse("l:w m:click pkg:com.example proc:main msg:started");
        assert_eq!(
            query.terms,
            vec![
                field(Field::Level, "w"),
                field(Field::Message, "click"),
                field(Field::Package, "com.example"),
                field(Field::Process, "main"),
                field(Field::Message, "started"),
            ]
        );
    }

    #[test]
    fn unknown_keys_stay_text() {
        let query = parse("http://example.com TODO: fix");
        assert_eq!(
            query.terms,
            vec![
                text("http://example.com"),
                text("TODO:"),
                text("fix"),
            ]
        );
        assert!(query.is_valid());
    }

    #[test]
    fn quoted_values_keep_spaces() {
        let query = parse(r#"tag:"My Tag" message:"hello world""#);
        assert_eq!(
            query.terms,
            vec![
                field(Field::Tag, "My Tag"),
                field(Field::Message, "hello world"),
            ]
        );
    }

    #[test]
    fn fully_quoted_term_is_literal() {
        let query = parse(r#""level:error""#);
        assert_eq!(query.terms, vec![text("level:error")]);
    }

    #[test]
    fn negation_applies_to_fields_and_text() {
        let query = parse("-tag:Noise -spam");
        assert_eq!(
            query.terms,
            vec![negated(field(Field::Tag, "Noise")), negated(text("spam"))]
        );
    }

    #[test]
    fn quoted_text_after_dash_is_still_negated() {
        let query = parse(r#"-"exact phrase""#);
        assert_eq!(query.terms, vec![negated(text("exact phrase"))]);
    }

    #[test]
    fn dash_inside_quotes_is_literal() {
        let query = parse(r#""-foo""#);
        assert_eq!(query.terms, vec![text("-foo")]);
        assert!(!query.terms[0].negated);
    }

    #[test]
    fn invalid_level_is_reported_and_dropped() {
        let query = parse("level:banana tag:ActivityManager");
        assert_eq!(query.terms, vec![field(Field::Tag, "ActivityManager")]);
        assert_eq!(query.errors.len(), 1);
        assert_eq!(query.errors[0].kind, ParseErrorKind::InvalidLevel);
        assert_eq!(query.errors[0].term, "level:banana");
        assert_eq!(query.errors[0].offset, 0);
        assert!(!query.is_valid());
    }

    #[test]
    fn invalid_age_is_reported() {
        let query = parse("age:soon");
        assert!(query.terms.is_empty());
        assert_eq!(query.errors[0].kind, ParseErrorKind::InvalidAge);
    }

    #[test]
    fn invalid_pid_is_reported() {
        let query = parse("pid:-1 tid:abc");
        assert!(query.terms.is_empty());
        assert_eq!(query.errors.len(), 2);
        assert_eq!(query.errors[0].kind, ParseErrorKind::InvalidNumber);
        assert_eq!(query.errors[1].kind, ParseErrorKind::InvalidNumber);
    }

    #[test]
    fn empty_value_stays_text() {
        let query = parse("tag:");
        assert_eq!(query.terms, vec![text("tag:")]);
        assert!(query.is_valid());
    }

    #[test]
    fn unterminated_quote_does_not_panic() {
        let query = parse(r#"tag:"abc"#);
        assert_eq!(query.terms, vec![field(Field::Tag, "abc")]);
        let query = parse(r#""abc"#);
        assert_eq!(query.terms, vec![text("abc")]);
    }

    #[test]
    fn escaped_quote_and_backslash_inside_quotes() {
        let query = parse(r#"tag:"a\"b" message:"C:\\tmp""#);
        assert_eq!(
            query.terms,
            vec![
                field(Field::Tag, r#"a"b"#),
                field(Field::Message, r"C:\tmp"),
            ]
        );
    }

    #[test]
    fn empty_input_is_an_empty_query() {
        let query = parse("   \t\n ");
        assert!(query.terms.is_empty());
        assert!(query.errors.is_empty());
        assert!(query.matches(&crash_entry()));
    }

    #[test]
    fn level_parsing_and_ordering() {
        assert_eq!(Level::parse("E"), Some(Level::Error));
        assert_eq!(Level::parse("warning"), Some(Level::Warn));
        assert_eq!(Level::parse(" verbose "), Some(Level::Verbose));
        assert_eq!(Level::parse("banana"), None);
        assert!(Level::Verbose < Level::Debug && Level::Debug < Level::Info);
        assert!(Level::Info < Level::Warn && Level::Warn < Level::Error);
        assert!(Level::Error < Level::Fatal);
        assert!(Level::Error.at_least(Level::Info));
        assert!(!Level::Info.at_least(Level::Error));
        assert_eq!(Level::Fatal.letter(), 'F');
        assert_eq!(Level::Warn.name(), "warn");
    }

    #[test]
    fn age_parsing_units() {
        assert_eq!(parse_age("30"), Some(30));
        assert_eq!(parse_age("30s"), Some(30));
        assert_eq!(parse_age("5m"), Some(300));
        assert_eq!(parse_age("2H"), Some(7200));
        assert_eq!(parse_age("1d"), Some(86_400));
        assert_eq!(parse_age(" 10S "), Some(10));
        assert_eq!(parse_age(""), None);
        assert_eq!(parse_age("m"), None);
        assert_eq!(parse_age("5x"), None);
        assert_eq!(parse_age("-5m"), None);
        assert_eq!(parse_age("1.5h"), None);
        assert_eq!(parse_age("999999999999999999999d"), None);
        assert_eq!(parse_age("18446744073709551615d"), None);
    }

    #[test]
    fn level_filter_is_a_minimum() {
        let entry = crash_entry();
        assert!(parse("level:e").matches(&entry));
        assert!(parse("level:w").matches(&entry));
        assert!(!parse("level:f").matches(&entry));
        assert!(parse("level:error").matches(&entry));
    }

    #[test]
    fn tag_matches_exactly_but_case_insensitively() {
        let entry = crash_entry();
        assert!(parse("tag:androidruntime").matches(&entry));
        assert!(!parse("tag:Android").matches(&entry));
        assert!(parse("tag:AndroidRuntime").matches(&entry));
    }

    #[test]
    fn package_and_process_match_exactly() {
        let entry = crash_entry();
        assert!(parse("package:com.example.shop").matches(&entry));
        assert!(parse("pkg:COM.EXAMPLE.SHOP").matches(&entry));
        assert!(!parse("package:com.example").matches(&entry));
        assert!(parse("process:com.example.shop").matches(&entry));
        assert!(!parse("proc:example").matches(&entry));
    }

    #[test]
    fn message_and_free_text_are_substrings() {
        let entry = crash_entry();
        assert!(parse("message:fatal").matches(&entry));
        assert!(parse("msg:exception").matches(&entry));
        assert!(parse("m:MAIN").matches(&entry));
        // Free text searches the tag and the message.
        assert!(parse("androidruntime").matches(&entry));
        assert!(parse("FATAL").matches(&entry));
        assert!(!parse("NoSuchThing").matches(&entry));
    }

    #[test]
    fn pid_and_tid_match_numbers() {
        let entry = crash_entry();
        assert!(parse("pid:4321").matches(&entry));
        assert!(!parse("pid:4322").matches(&entry));
        assert!(parse("tid:4330").matches(&entry));
        // A hand-built term with a bad number never panics and never matches.
        let bad = field(Field::Pid, "not-a-number");
        assert!(!bad.matches(&entry));
    }

    #[test]
    fn missing_fields_never_match_but_negation_does() {
        let bare = Entry::new(Level::Info, "System", "boot");
        assert!(!parse("pid:123").matches(&bare));
        assert!(parse("-pid:123").matches(&bare));
        assert!(!parse("package:com.example").matches(&bare));
        assert!(parse("-package:com.example").matches(&bare));
    }

    #[test]
    fn age_boundary_is_inclusive() {
        let entry = crash_entry(); // age_secs: 12
        assert!(parse("age:12s").matches(&entry));
        assert!(!parse("age:11s").matches(&entry));
        assert!(parse("age:1m").matches(&entry));
        assert!(parse("-age:11s").matches(&entry));
        assert!(!parse("-age:12s").matches(&entry));
    }

    #[test]
    fn unknown_age_on_entry_fails_positive_query() {
        let bare = Entry::new(Level::Info, "System", "boot");
        assert!(!parse("age:1h").matches(&bare));
        assert!(parse("-age:1h").matches(&bare));
    }

    #[test]
    fn terms_are_anded() {
        let entry = crash_entry();
        assert!(parse("tag:AndroidRuntime level:error").matches(&entry));
        assert!(!parse("tag:AndroidRuntime level:fatal").matches(&entry));
        assert!(!parse("tag:System level:error").matches(&entry));
    }

    #[test]
    fn hand_built_invalid_terms_do_not_panic() {
        let entry = crash_entry();
        assert!(!field(Field::Level, "garbage").matches(&entry));
        assert!(!field(Field::Age, "garbage").matches(&entry));
        assert!(!field(Field::Tid, "").matches(&entry));
        assert!(negated(field(Field::Level, "garbage")).matches(&entry));
    }

    #[test]
    fn unicode_matching_is_case_insensitive() {
        let entry = Entry::new(Level::Info, "Тег", "Привет Мир");
        assert!(parse("привет").matches(&entry));
        assert!(parse("тег").matches(&entry));
        assert!(parse("МИР").matches(&entry));
    }

    #[test]
    fn to_query_round_trips() {
        let inputs = [
            "tag:ActivityManager level:error",
            r#"tag:"My Tag" -"exact phrase""#,
            "TODO: later",
            r#"-message:"a b" pid:42"#,
            r#""level:error" foo"#,
            "-foo",
        ];
        for input in inputs {
            let first = parse(input);
            let rendered = to_query(&first);
            let second = parse(&rendered);
            assert_eq!(first.terms, second.terms, "round trip of {input:?} via {rendered:?}");
        }
    }

    #[test]
    fn to_query_escapes_quotes_and_backslashes() {
        let query = Query {
            terms: vec![field(Field::Tag, r#"a"b\c"#)],
            errors: Vec::new(),
        };
        let rendered = to_query(&query);
        assert_eq!(rendered, r#"tag:"a\"b\\c""#);
        assert_eq!(parse(&rendered).terms, query.terms);
    }

    #[test]
    fn weird_inputs_never_panic() {
        let entries = [
            crash_entry(),
            Entry::new(Level::Verbose, "", ""),
        ];
        let inputs = [
            "",
            "\"",
            "\"\"",
            "-",
            "--",
            ":::",
            "-:",
            "\"unterminated",
            r#"tag:"a b"#,
            "😀:😀",
            "-😀",
            "a:b:c",
            r#""a\"b""#,
            "\\",
            "tag:\\",
        ];
        for input in inputs {
            let query = parse(input);
            for entry in &entries {
                let _ = query.matches(entry);
                let _ = to_query(&query);
            }
        }
    }
}
