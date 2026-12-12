//! Conditional line breakpoints for the debugger.
//!
//! A breakpoint is a source location plus optional modifiers: a condition that
//! must evaluate to `true` before the debugger suspends, or a log message that
//! is printed without suspending. Locations are written `path:line`, and the
//! path may itself contain a colon on Windows (`C:\proj\Main.kt:12`), so the
//! line marker is the last `:<digits>` in the text.

/// One line breakpoint with an optional condition and log message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConditionalBreakpoint {
    pub path: String,
    pub line: usize,
    pub condition: Option<String>,
    pub log_message: Option<String>,
}

/// Parse `path:line [if <condition> | log <message>]`.
///
/// The line marker is the last `:<digits>` in the text, because a Windows path
/// such as `C:\proj\Main.kt` already contains a colon. Surrounding quotes on a
/// log message are delimiters and are removed.
pub fn parse(text: &str) -> Option<ConditionalBreakpoint> {
    let (path, line, rest) = split_location(text.trim())?;
    if path.is_empty() {
        return None;
    }
    let mut breakpoint = ConditionalBreakpoint {
        path: path.to_string(),
        line,
        condition: None,
        log_message: None,
    };
    if let Some(condition) = directive(rest, "if") {
        if !condition.is_empty() {
            breakpoint.condition = Some(condition.to_string());
        }
    } else if let Some(message) = directive(rest, "log") {
        let message = unquote(message);
        if !message.is_empty() {
            breakpoint.log_message = Some(message.to_string());
        }
    }
    Some(breakpoint)
}

/// Split `path:line rest` into its parts, using the last `:<digits>` marker.
fn split_location(text: &str) -> Option<(&str, usize, &str)> {
    let bytes = text.as_bytes();
    let mut marker = None;
    for colon in 0..bytes.len() {
        if bytes[colon] != b':' {
            continue;
        }
        let mut end = colon + 1;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        // Why: the number ends at whitespace or the end of the text, so a
        // drive prefix such as `C:` cannot be mistaken for a line marker.
        if end > colon + 1 && (end == bytes.len() || bytes[end].is_ascii_whitespace()) {
            marker = Some((colon, end));
        }
    }
    let (colon, end) = marker?;
    let path = text[..colon].trim();
    let line = text[colon + 1..end].parse().ok()?;
    Some((path, line, text[end..].trim()))
}

/// Remainder of `rest` after `keyword`, when the keyword stands alone.
fn directive<'a>(rest: &'a str, keyword: &str) -> Option<&'a str> {
    let tail = rest.strip_prefix(keyword)?;
    if tail.is_empty() || tail.starts_with(char::is_whitespace) {
        Some(tail.trim())
    } else {
        None
    }
}

/// Remove one matching pair of surrounding quotes, if present.
fn unquote(text: &str) -> &str {
    let bytes = text.as_bytes();
    if bytes.len() >= 2
        && (bytes[0] == b'"' || bytes[0] == b'\'')
        && bytes[bytes.len() - 1] == bytes[0]
    {
        &text[1..text.len() - 1]
    } else {
        text
    }
}

/// Check a breakpoint before it is handed to the debugger.
pub fn validate(breakpoint: &ConditionalBreakpoint) -> Result<(), String> {
    if breakpoint.path.trim().is_empty() {
        return Err("breakpoint path is empty".to_string());
    }
    if breakpoint.line == 0 {
        return Err("breakpoint line must be greater than zero".to_string());
    }
    if let Some(condition) = &breakpoint.condition {
        check_condition(condition)?;
    }
    Ok(())
}

/// Parentheses must nest and quotes must close, ignoring text inside quotes.
fn check_condition(condition: &str) -> Result<(), String> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in condition.chars() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    return Err("unbalanced `)` in condition".to_string());
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    if quote.is_some() {
        return Err("unterminated quote in condition".to_string());
    }
    if depth != 0 {
        return Err("unbalanced `(` in condition".to_string());
    }
    Ok(())
}

/// Decide whether execution should stop at this breakpoint.
///
/// A plain breakpoint always stops. A conditional one stops only when the
/// evaluator returns `Some(true)`; a log-only breakpoint never stops because
/// its job is to print a message.
pub fn should_suspend(
    breakpoint: &ConditionalBreakpoint,
    evaluate: impl Fn(&str) -> Option<bool>,
) -> bool {
    match &breakpoint.condition {
        Some(condition) => evaluate(condition) == Some(true),
        None => breakpoint.log_message.is_none(),
    }
}

/// Expand `{name}` placeholders from `vars`, keeping unknown ones verbatim.
pub fn log_text(template: &str, vars: &[(String, String)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) => {
                let name = &after[..close];
                match vars.iter().find(|(key, _)| key == name) {
                    Some((_, value)) => out.push_str(value),
                    None => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                }
                rest = &after[close + 1..];
            }
            None => {
                // Why: an unclosed brace is literal text, not a placeholder.
                out.push_str(&rest[open..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// One-line description for the breakpoints list.
pub fn summary(breakpoint: &ConditionalBreakpoint) -> String {
    let mut text = format!("{}:{}", breakpoint.path, breakpoint.line);
    if let Some(condition) = &breakpoint.condition {
        text.push_str(" if ");
        text.push_str(condition);
    } else if breakpoint.log_message.is_some() {
        text.push_str(" log");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn breakpoint(
        path: &str,
        line: usize,
        condition: Option<&str>,
        log_message: Option<&str>,
    ) -> ConditionalBreakpoint {
        ConditionalBreakpoint {
            path: path.to_string(),
            line,
            condition: condition.map(str::to_string),
            log_message: log_message.map(str::to_string),
        }
    }

    #[test]
    fn parses_condition() {
        let parsed = parse("app/src/Main.kt:12 if count > 3").unwrap();
        assert_eq!(parsed.path, "app/src/Main.kt");
        assert_eq!(parsed.line, 12);
        assert_eq!(parsed.condition.as_deref(), Some("count > 3"));
        assert_eq!(parsed.log_message, None);
    }

    #[test]
    fn parses_log() {
        let parsed = parse("Main.kt:7 log \"count={count}\"").unwrap();
        assert_eq!(parsed.path, "Main.kt");
        assert_eq!(parsed.line, 7);
        assert_eq!(parsed.condition, None);
        assert_eq!(parsed.log_message.as_deref(), Some("count={count}"));
    }

    #[test]
    fn parses_plain() {
        let parsed = parse("Main.kt:9").unwrap();
        assert_eq!(parsed, breakpoint("Main.kt", 9, None, None));
    }

    #[test]
    fn parses_windows_path_line() {
        let parsed = parse(r"C:\proj\Main.kt:12 if count > 3").unwrap();
        assert_eq!(parsed.path, r"C:\proj\Main.kt");
        assert_eq!(parsed.line, 12);
        assert_eq!(parsed.condition.as_deref(), Some("count > 3"));
    }

    #[test]
    fn rejects_invalid_line() {
        assert_eq!(parse("Main.kt"), None);
        assert_eq!(parse("Main.kt:abc"), None);
        assert_eq!(parse("Main.kt:12abc"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn validates_good_breakpoint() {
        let parsed = breakpoint("Main.kt", 3, Some("count > 3 && (ready || retry)"), None);
        assert_eq!(validate(&parsed), Ok(()));
    }

    #[test]
    fn rejects_unbalanced_parenthesis() {
        assert!(validate(&breakpoint("Main.kt", 3, Some("(count > 3"), None)).is_err());
        assert!(validate(&breakpoint("Main.kt", 3, Some("count > 3)"), None)).is_err());
    }

    #[test]
    fn rejects_empty_path_and_zero_line() {
        assert!(validate(&breakpoint("", 3, None, None)).is_err());
        assert!(validate(&breakpoint("Main.kt", 0, None, None)).is_err());
    }

    #[test]
    fn rejects_unterminated_quote() {
        assert!(validate(&breakpoint("Main.kt", 3, Some("name == \"abc"), None)).is_err());
    }

    #[test]
    fn suspends_without_condition() {
        let parsed = breakpoint("Main.kt", 3, None, None);
        assert!(should_suspend(&parsed, |_| None));
    }

    #[test]
    fn suspends_when_condition_is_true() {
        let parsed = breakpoint("Main.kt", 3, Some("count > 3"), None);
        assert!(should_suspend(&parsed, |condition| {
            assert_eq!(condition, "count > 3");
            Some(true)
        }));
    }

    #[test]
    fn does_not_suspend_when_condition_is_false() {
        let parsed = breakpoint("Main.kt", 3, Some("count > 3"), None);
        assert!(!should_suspend(&parsed, |_| Some(false)));
    }

    #[test]
    fn does_not_suspend_when_condition_cannot_be_evaluated() {
        let parsed = breakpoint("Main.kt", 3, Some("count > 3"), None);
        assert!(!should_suspend(&parsed, |_| None));
    }

    #[test]
    fn log_only_never_suspends() {
        let parsed = breakpoint("Main.kt", 7, None, Some("count={count}"));
        assert!(!should_suspend(&parsed, |_| Some(true)));
    }

    #[test]
    fn substitutes_log_variables() {
        let vars = vec![
            ("count".to_string(), "5".to_string()),
            ("name".to_string(), "Ada".to_string()),
        ];
        assert_eq!(log_text("count={count} name={name}", &vars), "count=5 name=Ada");
        assert_eq!(log_text("missing={other}", &vars), "missing={other}");
        assert_eq!(log_text("plain", &vars), "plain");
        assert_eq!(log_text("open {brace", &vars), "open {brace");
    }

    #[test]
    fn summarises_forms() {
        assert_eq!(
            summary(&breakpoint("Main.kt", 12, Some("count > 3"), None)),
            "Main.kt:12 if count > 3"
        );
        assert_eq!(
            summary(&breakpoint("Main.kt", 7, None, Some("count={count}"))),
            "Main.kt:7 log"
        );
        assert_eq!(summary(&breakpoint("Main.kt", 9, None, None)), "Main.kt:9");
    }
}
