//! Network response rules for the debug bridge.
//!
//! A rules document is line oriented: `METHOD PATTERN [-> STATUS [BODY]]` with
//! optional `header Name: value` lines that attach to the rule above. Patterns
//! are globs over the request URL, so one rule can cover a whole endpoint
//! family. Everything here is pure text handling - the proxy decides what to do
//! with a rule - which keeps the interesting parts unit testable.

/// One response override parsed from a rules document.
///
/// `status` and `body` are `None` for a match-only rule, which is useful to
/// log or break on a request without rewriting the response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub method: String,
    pub pattern: String,
    pub status: Option<u16>,
    pub body: Option<String>,
    pub headers: Vec<(String, String)>,
}

/// Parse a rules document, keeping file order.
///
/// Blank lines and comments (`#` or `//`) are skipped. A `header Name: value`
/// line attaches to the rule above it, so rules are pushed as they are read.
/// Lines that do not start with a method and a pattern are ignored instead of
/// failing the whole document: one typo should not disable every other rule.
pub fn parse(text: &str) -> Vec<Rule> {
    let mut rules: Vec<Rule> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        if line.split_whitespace().next() == Some("header") {
            // Header lines only make sense after a rule; stray ones are dropped.
            let rest = line["header".len()..].trim_start();
            if let Some(rule) = rules.last_mut() {
                if let Some((name, value)) = rest.split_once(':') {
                    rule.headers
                        .push((name.trim().to_string(), value.trim().to_string()));
                }
            }
            continue;
        }
        let mut words = line.split_whitespace();
        let (Some(method), Some(pattern)) = (words.next(), words.next()) else {
            continue;
        };
        // Slice out the response text instead of re-joining words so a JSON
        // body keeps its own spacing.
        let rest = line[method.len()..]
            .trim_start()
            .get(pattern.len()..)
            .unwrap_or("")
            .trim_start();
        let (status, body) = parse_response(rest);
        rules.push(Rule {
            method: method.to_string(),
            pattern: pattern.to_string(),
            status,
            body,
            headers: Vec::new(),
        });
    }
    rules
}

/// Split `-> STATUS [BODY]` into its parts.
///
/// The arrow is required; without it the rule is match-only. A non-numeric
/// status drops the whole response part, and the body keeps everything after
/// the status so JSON with spaces survives.
fn parse_response(rest: &str) -> (Option<u16>, Option<String>) {
    let Some(after_arrow) = rest.strip_prefix("->") else {
        return (None, None);
    };
    let after_arrow = after_arrow.trim_start();
    let mut parts = after_arrow.splitn(2, char::is_whitespace);
    let Some(status) = parts.next().and_then(|text| text.parse::<u16>().ok()) else {
        return (None, None);
    };
    let body = parts
        .next()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string);
    (Some(status), body)
}

/// Match `text` against a glob pattern.
///
/// `*` matches any run (including none), `?` matches exactly one character and
/// everything else is literal. The whole text must match. Matching works on
/// `char`s so `?` means one user-visible character, not one byte.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    // Remember the last `*` and where it started eating, so a failed literal
    // run can backtrack and let the star consume one more character.
    let mut star: Option<(usize, usize)> = None;
    while ti < text.len() {
        if pi < pattern.len() && (pattern[pi] == '?' || pattern[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pattern.len() && pattern[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((star_pi, star_ti)) = star {
            pi = star_pi + 1;
            ti = star_ti + 1;
            star = Some((star_pi, star_ti + 1));
        } else {
            return false;
        }
    }
    // A trailing star is allowed to match the empty run.
    while pi < pattern.len() && pattern[pi] == '*' {
        pi += 1;
    }
    pi == pattern.len()
}

/// Whether `rule` applies to a request.
///
/// The method must match literally (or the rule uses `*`), and the pattern is
/// tried against both the full URL and the path after `://host`, so a rule can
/// be written either way.
pub fn matches(rule: &Rule, method: &str, url: &str) -> bool {
    if !(rule.method == "*" || rule.method.eq_ignore_ascii_case(method)) {
        return false;
    }
    glob_match(&rule.pattern, url) || glob_match(&rule.pattern, url_path(url))
}

/// The path (plus query) of a URL, or the text itself when it has no scheme.
///
/// Only the first `/` after the authority starts the path, so a port or an
/// IPv6 host cannot be mistaken for one. A URL without a path is `/`.
fn url_path(url: &str) -> &str {
    let Some((_, after_scheme)) = url.split_once("://") else {
        return url;
    };
    match after_scheme.find('/') {
        Some(slash) => &after_scheme[slash..],
        None => "/",
    }
}

/// The first rule that matches the request, if any.
///
/// File order is the priority order: put specific rules above broad ones.
pub fn apply<'a>(rules: &'a [Rule], method: &str, url: &str) -> Option<&'a Rule> {
    rules.iter().find(|rule| matches(rule, method, url))
}

/// Check the parts of a rule that a well-formed document must get right.
///
/// An empty pattern would never match anything useful, and an HTTP status
/// outside `100..=599` cannot be sent to the app.
pub fn validate(rule: &Rule) -> Result<(), String> {
    if rule.pattern.is_empty() {
        return Err("pattern must not be empty".to_string());
    }
    if let Some(status) = rule.status {
        if !(100..=599).contains(&status) {
            return Err(format!("status {status} is outside 100..=599"));
        }
    }
    Ok(())
}

/// One-line count of a rules document: total, response overrides, match-only.
pub fn summary(rules: &[Rule]) -> String {
    let response = rules.iter().filter(|rule| rule.status.is_some()).count();
    format!(
        "{} rule(s): {} response, {} match-only",
        rules.len(),
        response,
        rules.len() - response
    )
}

/// Validate every rule, returning `(index, error)` for the invalid ones.
///
/// The whole document is checked at once so the settings UI can show each
/// broken line instead of stopping at the first.
pub fn validate_all(rules: &[Rule]) -> Vec<(usize, String)> {
    rules
        .iter()
        .enumerate()
        .filter_map(|(index, rule)| validate(rule).err().map(|error| (index, error)))
        .collect()
}

/// One HTTP response as the proxy sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

/// Apply a rule to the original response.
///
/// A match-only rule returns the original unchanged. Header names are
/// case-insensitive: an override replaces an existing value, otherwise it is
/// appended after the originals.
pub fn apply_response(rule: &Rule, original: &Response) -> Response {
    let mut response = original.clone();
    if let Some(status) = rule.status {
        response.status = status;
    }
    if let Some(body) = &rule.body {
        response.body = body.clone();
    }
    for (name, value) in &rule.headers {
        match response
            .headers
            .iter_mut()
            .find(|(existing, _)| existing.eq_ignore_ascii_case(name))
        {
            Some((_, existing)) => *existing = value.clone(),
            None => response.headers.push((name.clone(), value.clone())),
        }
    }
    response
}

/// Whether what the app received is the altered response.
///
/// Compares status and body exactly. Headers are not compared because the
/// client may add its own.
pub fn verify(observed_status: u16, observed_body: &str, delivered: &Response) -> bool {
    observed_status == delivered.status && observed_body == delivered.body
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(method: &str, pattern: &str) -> Rule {
        Rule {
            method: method.to_string(),
            pattern: pattern.to_string(),
            status: None,
            body: None,
            headers: Vec::new(),
        }
    }

    #[test]
    fn parses_two_rules() {
        let rules = parse("GET /api/users -> 500 {\"error\":\"boom\"}\nPOST /api/login -> 201");
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].method, "GET");
        assert_eq!(rules[0].pattern, "/api/users");
        assert_eq!(rules[0].status, Some(500));
        assert_eq!(rules[0].body.as_deref(), Some("{\"error\":\"boom\"}"));
        assert_eq!(rules[1].method, "POST");
        assert_eq!(rules[1].status, Some(201));
        assert_eq!(rules[1].body, None);
    }

    #[test]
    fn parses_headers_onto_the_previous_rule() {
        let rules = parse(
            "GET /x -> 200\nheader Content-Type: application/json\nheader X-Trace: on\nPOST /y",
        );
        assert_eq!(rules.len(), 2);
        assert_eq!(
            rules[0].headers,
            vec![
                ("Content-Type".to_string(), "application/json".to_string()),
                ("X-Trace".to_string(), "on".to_string()),
            ]
        );
        assert!(rules[1].headers.is_empty());
    }

    #[test]
    fn glob_star_matches_any_run() {
        assert!(glob_match("/api/users/*", "/api/users/42"));
        assert!(glob_match("/api/*/42", "/api/users/42"));
        assert!(glob_match("*", ""));
        assert!(!glob_match("/api/users/*", "/api/posts/42"));
    }

    #[test]
    fn glob_question_matches_one_character() {
        assert!(glob_match("/v?/users", "/v1/users"));
        assert!(glob_match("?", "✓"));
        assert!(!glob_match("/v?/users", "/v10/users"));
        assert!(!glob_match("?", ""));
    }

    #[test]
    fn glob_reports_no_match() {
        assert!(!glob_match("/api/users", "/api/users/42"));
        assert!(!glob_match("*.json", "notes.txt"));
        assert!(!glob_match("abc", "ab"));
    }

    #[test]
    fn matches_method_and_path() {
        let any = rule("*", "/api/users/*");
        assert!(matches(&any, "DELETE", "https://example.com/api/users/7"));

        let get = rule("get", "/api/users/*");
        assert!(matches(&get, "GET", "https://example.com:8443/api/users/7"));
        assert!(!matches(&get, "POST", "https://example.com/api/users/7"));

        // A pattern may also be written against the full URL.
        let full = rule("GET", "https://example.com/*");
        assert!(matches(&full, "GET", "https://example.com/api/users"));
        assert!(!matches(&full, "GET", "https://other.test/api/users"));
    }

    #[test]
    fn apply_returns_the_first_match() {
        let rules = parse("GET /api/* -> 500\nGET /api/users -> 404");
        let hit = apply(&rules, "GET", "https://example.com/api/users").expect("a matching rule");
        assert_eq!(hit.status, Some(500));
        assert!(apply(&rules, "POST", "https://example.com/api/users").is_none());
    }

    #[test]
    fn validate_rejects_a_bad_status() {
        let mut rule = rule("GET", "/x");
        assert!(validate(&rule).is_ok());

        rule.status = Some(700);
        assert!(validate(&rule).is_err());
        rule.status = Some(99);
        assert!(validate(&rule).is_err());
        rule.status = Some(599);
        assert!(validate(&rule).is_ok());

        rule.status = None;
        rule.pattern.clear();
        assert!(validate(&rule).is_err());
    }

    #[test]
    fn summary_counts_responses() {
        let rules = parse("GET /a -> 500\nPOST /b\n* /c");
        assert_eq!(summary(&rules), "3 rule(s): 1 response, 2 match-only");
        assert_eq!(summary(&[]), "0 rule(s): 0 response, 0 match-only");
    }

    #[test]
    fn comments_are_skipped() {
        let rules = parse("# proxy overrides\n\n// also a comment\nGET /a -> 200\n  # indented\n");
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].pattern, "/a");
    }

    #[test]
    fn overrides_status_body_and_headers() {
        let rules = parse("GET /api/* -> 500 {\"error\":\"boom\"}\nheader Content-Type: text/plain\nheader X-New: 1");
        let original = Response {
            status: 200,
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            body: "{}".to_string(),
        };
        let delivered = apply_response(&rules[0], &original);
        assert_eq!(delivered.status, 500);
        assert_eq!(delivered.body, "{\"error\":\"boom\"}");
        // The header name matches case-insensitively and is replaced, while a
        // new one is appended.
        assert_eq!(
            delivered.headers,
            vec![
                ("content-type".to_string(), "text/plain".to_string()),
                ("X-New".to_string(), "1".to_string()),
            ]
        );
        assert!(verify(500, "{\"error\":\"boom\"}", &delivered));
        assert!(!verify(200, "{\"error\":\"boom\"}", &delivered));
        assert!(!verify(500, "{}", &delivered));
    }

    #[test]
    fn a_match_only_rule_delivers_the_original() {
        let rules = parse("GET /api/*");
        let original = Response {
            status: 200,
            headers: Vec::new(),
            body: "ok".to_string(),
        };
        assert_eq!(apply_response(&rules[0], &original), original);
        assert!(verify(200, "ok", &original));
    }

    #[test]
    fn validate_all_indexes_broken_rules() {
        let mut good = rule("GET", "/x");
        good.status = Some(200);
        let mut bad = rule("", "");
        bad.status = Some(700);
        assert!(validate_all(&[good.clone()]).is_empty());
        let errors = validate_all(&[good, bad]);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].0, 1);
    }
}
