//! Typed filters for the Find in Files search field.
//!
//! The field accepts the search text together with a few `key:value` filters:
//! `file:<mask>`, `case:Aa`/`case:aa` and `regex:true`/`regex:false`. A value
//! can be quoted to keep spaces (`file:"*.kt *.java"`). Anything that is not a
//! recognised filter stays in the search text, including unknown `word:word`
//! tokens, because colons are common in real queries (`TODO:`, `http://`) and
//! dropping them would silently change what the user is searching for.

/// A parsed Find in Files query.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery {
    /// Free search text, tokens joined with single spaces.
    pub text: String,
    /// `Some(true)` after `case:Aa`, `Some(false)` after `case:aa`.
    pub case_sensitive: Option<bool>,
    /// The `file:` mask without the filter prefix.
    pub file_mask: Option<String>,
    /// Whether `regex:true` was given.
    pub regex: bool,
}

/// A filter that was recognised and removed from the search text.
enum Filter {
    File(String),
    Case(bool),
    Regex(bool),
}

/// Parse a Find in Files query.
///
/// Filters are order-independent. Quotes are delimiters, not search text, so a
/// mask can contain spaces. An unknown key or an invalid value (`case:yes`) is
/// kept as text instead of being discarded.
pub fn parse(input: &str) -> SearchQuery {
    let mut query = SearchQuery::default();
    let mut words = Vec::new();

    for token in tokenize(input) {
        match filter(&token) {
            Some(Filter::File(mask)) => query.file_mask = Some(mask),
            Some(Filter::Case(sensitive)) => query.case_sensitive = Some(sensitive),
            Some(Filter::Regex(regex)) => query.regex = regex,
            None => words.push(token),
        }
    }

    query.text = words.join(" ");
    query
}

/// Render a query back into the typed syntax.
///
/// Unset filters are omitted and a value containing whitespace is quoted, so
/// the result parses back to the same query. The text is written first because
/// it is the part the user edits most often.
pub fn to_text(query: &SearchQuery) -> String {
    let mut parts = Vec::new();

    let text = query.text.trim();
    if !text.is_empty() {
        parts.push(text.to_string());
    }
    if let Some(mask) = &query.file_mask {
        parts.push(format!("file:{}", quote(mask)));
    }
    match query.case_sensitive {
        Some(true) => parts.push("case:Aa".to_string()),
        Some(false) => parts.push("case:aa".to_string()),
        None => {}
    }
    if query.regex {
        parts.push("regex:true".to_string());
    }

    parts.join(" ")
}

/// Recognise one token as a filter, or return `None` so it stays text.
fn filter(token: &str) -> Option<Filter> {
    let (key, value) = token.split_once(':')?;
    match key {
        "file" => Some(Filter::File(value.to_string())),
        "case" => match value {
            "Aa" => Some(Filter::Case(true)),
            "aa" => Some(Filter::Case(false)),
            _ => None,
        },
        "regex" => match value {
            "true" => Some(Filter::Regex(true)),
            "false" => Some(Filter::Regex(false)),
            _ => None,
        },
        _ => None,
    }
}

/// Quote a filter value when it contains whitespace.
fn quote(value: &str) -> String {
    if value.chars().any(char::is_whitespace) {
        format!("\"{value}\"")
    } else {
        value.to_string()
    }
}

/// Split on whitespace outside quotes.
///
/// Quote characters are syntax and are dropped. An unterminated quote simply
/// runs to the end of the input, which is what a half-typed field should do.
fn tokenize(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;

    for ch in input.chars() {
        match ch {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }

    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_kept() {
        let query = parse("hello world");
        assert_eq!(query.text, "hello world");
        assert_eq!(query.file_mask, None);
        assert_eq!(query.case_sensitive, None);
        assert!(!query.regex);
    }

    #[test]
    fn empty_input_is_the_default_query() {
        assert_eq!(parse("   "), SearchQuery::default());
        assert_eq!(to_text(&SearchQuery::default()), "");
    }

    #[test]
    fn file_mask_is_removed_from_text() {
        let query = parse("needle file:*.kt");
        assert_eq!(query.text, "needle");
        assert_eq!(query.file_mask, Some("*.kt".to_string()));
    }

    #[test]
    fn case_flag_sets_yes_and_no() {
        assert_eq!(parse("case:Aa").case_sensitive, Some(true));
        assert_eq!(parse("case:aa").case_sensitive, Some(false));
    }

    #[test]
    fn regex_flag_sets_the_boolean() {
        assert!(parse("regex:true").regex);
        assert!(!parse("regex:false").regex);
        assert!(!parse("needle").regex);
    }

    #[test]
    fn quoted_mask_keeps_spaces() {
        let query = parse(r#"file:"*.kt *.java""#);
        assert_eq!(query.file_mask, Some("*.kt *.java".to_string()));
        assert_eq!(query.text, "");
    }

    #[test]
    fn filters_work_in_any_order() {
        let query = parse("needle case:Aa file:*.rs regex:true other");
        assert_eq!(query.text, "needle other");
        assert_eq!(query.case_sensitive, Some(true));
        assert_eq!(query.file_mask, Some("*.rs".to_string()));
        assert!(query.regex);
    }

    #[test]
    fn unknown_tokens_stay_in_text() {
        let query = parse("TODO: fix path:src/main");
        assert_eq!(query.text, "TODO: fix path:src/main");
        assert_eq!(query.file_mask, None);
    }

    #[test]
    fn invalid_known_filters_stay_in_text() {
        let query = parse("case:yes regex:maybe file");
        assert_eq!(query.text, "case:yes regex:maybe file");
        assert_eq!(query.case_sensitive, None);
        assert!(!query.regex);
        assert_eq!(query.file_mask, None);
    }

    #[test]
    fn to_text_quotes_masks_with_spaces() {
        let query = SearchQuery {
            text: "needle".to_string(),
            case_sensitive: Some(false),
            file_mask: Some("*.kt *.java".to_string()),
            regex: true,
        };
        assert_eq!(
            to_text(&query),
            r#"needle file:"*.kt *.java" case:aa regex:true"#
        );
    }

    #[test]
    fn round_trip_through_to_text() {
        let inputs = [
            "hello world",
            "file:*.kt",
            "case:Aa",
            "regex:true",
            r#"file:"*.kt *.java""#,
            "needle case:Aa file:*.rs regex:true other",
            "TODO: fix path:src/main",
        ];
        for input in inputs {
            let query = parse(input);
            assert_eq!(
                parse(&to_text(&query)),
                query,
                "round trip failed for {input:?}"
            );
        }
    }

    #[test]
    fn unterminated_quote_does_not_panic() {
        let query = parse(r#"file:"*.kt"#);
        assert_eq!(query.file_mask, Some("*.kt".to_string()));
    }
}
