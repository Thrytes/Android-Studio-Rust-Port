//! Non-suspending logpoints for the debugger.
//!
//! A logpoint is a breakpoint that prints instead of pausing: when the app
//! hits the line, the template is rendered from live variables and execution
//! keeps going. Locations are written `path:line`, and a Windows path already
//! contains a colon (`C:\proj\Main.kt`), so the line marker is the last
//! `:<digits>` in the text. Lines are 1-based, as in the editor.

/// One logpoint: where to fire and what to print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogPoint {
    pub path: String,
    pub line: usize,
    pub template: String,
}

/// Parse `path:line log <template>`.
///
/// The line marker is the last `:<digits>` in the text, because a Windows path
/// such as `C:\proj\Main.kt` already contains a colon. Surrounding quotes on
/// the template are delimiters and are removed.
pub fn parse(text: &str) -> Option<LogPoint> {
    let (path, line, rest) = split_location(text.trim())?;
    if path.is_empty() {
        return None;
    }
    let template = directive(rest, "log")?;
    let template = unquote(template);
    // A logpoint that prints nothing would just be an invisible breakpoint.
    if template.is_empty() {
        return None;
    }
    Some(LogPoint {
        path: path.to_string(),
        line,
        template: template.to_string(),
    })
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

/// Check a logpoint before it is handed to the debugger.
pub fn validate(logpoint: &LogPoint) -> Result<(), String> {
    if logpoint.path.trim().is_empty() {
        return Err("logpoint path is empty".to_string());
    }
    if logpoint.line == 0 {
        return Err("logpoint line must be greater than zero".to_string());
    }
    check_template(&logpoint.template)
}

/// Braces must nest; `{{` and `}}` are escaped literals and do not nest.
fn check_template(template: &str) -> Result<(), String> {
    let mut depth = 0usize;
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '{' => {
                if chars.peek() == Some(&'{') {
                    chars.next();
                } else {
                    depth += 1;
                }
            }
            '}' => {
                if chars.peek() == Some(&'}') {
                    chars.next();
                } else if depth == 0 {
                    return Err("unbalanced `}` in logpoint template".to_string());
                } else {
                    depth -= 1;
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        return Err("unbalanced `{` in logpoint template".to_string());
    }
    Ok(())
}

/// Expand `{name}` placeholders from `vars`, keeping unknown ones verbatim.
///
/// `{{` and `}}` are escapes for literal braces, so a template can print a
/// placeholder-looking value without it being substituted.
pub fn render(template: &str, vars: &[(String, String)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(ch) = rest.chars().next() {
        let after = &rest[ch.len_utf8()..];
        match ch {
            '{' => {
                if let Some(tail) = after.strip_prefix('{') {
                    out.push('{');
                    rest = tail;
                } else if let Some(close) = after.find('}') {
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
                } else {
                    // Why: an unclosed brace is literal text, not a placeholder.
                    out.push('{');
                    rest = after;
                }
            }
            '}' => {
                if let Some(tail) = after.strip_prefix('}') {
                    out.push('}');
                    rest = tail;
                } else {
                    out.push('}');
                    rest = after;
                }
            }
            _ => {
                out.push(ch);
                rest = after;
            }
        }
    }
    out
}

/// Whether hitting this logpoint pauses the app.
///
/// Always false: a logpoint exists to print while the app keeps running.
pub fn suspends(_logpoint: &LogPoint) -> bool {
    false
}

/// One-line description for the logpoints list.
pub fn summary(logpoint: &LogPoint) -> String {
    format!(
        "{}:{} log \"{}\"",
        logpoint.path, logpoint.line, logpoint.template
    )
}

/// Turn an `if`-style breakpoint condition into a logpoint.
///
/// A condition starting with `log ` prints instead of stopping, so the same
/// text a user typed in the breakpoint dialog becomes a logpoint. Anything
/// else is a real condition and returns `None`.
pub fn from_condition(path: &str, line: usize, condition: &str) -> Option<LogPoint> {
    let template = directive(condition.trim(), "log")?;
    let template = unquote(template);
    if template.is_empty() {
        return None;
    }
    Some(LogPoint {
        path: path.to_string(),
        line,
        template: template.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logpoint(path: &str, line: usize, template: &str) -> LogPoint {
        LogPoint {
            path: path.to_string(),
            line,
            template: template.to_string(),
        }
    }

    #[test]
    fn parses_basic() {
        let parsed = parse("Main.kt:12 log \"count={count}\"").unwrap();
        assert_eq!(parsed, logpoint("Main.kt", 12, "count={count}"));
    }

    #[test]
    fn parses_windows_path() {
        let parsed = parse(r#"C:\proj\Main.kt:12 log "count={count}""#).unwrap();
        assert_eq!(parsed.path, r"C:\proj\Main.kt");
        assert_eq!(parsed.line, 12);
        assert_eq!(parsed.template, "count={count}");
    }

    #[test]
    fn parses_unquoted_template() {
        let parsed = parse("  Main.kt:7   log  count={count}  ").unwrap();
        assert_eq!(parsed, logpoint("Main.kt", 7, "count={count}"));
    }

    #[test]
    fn rejects_invalid_line() {
        assert_eq!(parse("Main.kt"), None);
        assert_eq!(parse("Main.kt:abc log x"), None);
        assert_eq!(parse("Main.kt:12abc log x"), None);
        assert_eq!(parse("Main.kt:12"), None);
        assert_eq!(parse("Main.kt:12 log"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn validates_balanced_template() {
        assert_eq!(validate(&logpoint("Main.kt", 1, "count={count}")), Ok(()));
        assert_eq!(validate(&logpoint("Main.kt", 1, "plain")), Ok(()));
        assert_eq!(
            validate(&logpoint("Main.kt", 1, "{{literal}} {count}")),
            Ok(())
        );
    }

    #[test]
    fn rejects_unbalanced_template() {
        assert!(validate(&logpoint("Main.kt", 1, "count={count")).is_err());
        assert!(validate(&logpoint("Main.kt", 1, "count=count}")).is_err());
        assert!(validate(&logpoint("Main.kt", 1, "{a{b}")).is_err());
        assert!(validate(&logpoint("", 1, "x")).is_err());
        assert!(validate(&logpoint("Main.kt", 0, "x")).is_err());
    }

    #[test]
    fn renders_substitutions() {
        let vars = vec![
            ("count".to_string(), "5".to_string()),
            ("name".to_string(), "Ada".to_string()),
        ];
        assert_eq!(
            render("count={count} name={name}", &vars),
            "count=5 name=Ada"
        );
        assert_eq!(render("missing={other}", &vars), "missing={other}");
        assert_eq!(render("plain", &vars), "plain");
        assert_eq!(render("open {brace", &vars), "open {brace");
    }

    #[test]
    fn renders_literal_braces() {
        let vars = vec![("count".to_string(), "5".to_string())];
        assert_eq!(render("{{count}}", &vars), "{count}");
        assert_eq!(render("{{{count}}}", &vars), "{5}");
        assert_eq!(render("}}", &vars), "}");
    }

    #[test]
    fn never_suspends() {
        assert!(!suspends(&logpoint("Main.kt", 12, "count={count}")));
    }

    #[test]
    fn summarises_logpoint() {
        assert_eq!(
            summary(&logpoint("Main.kt", 12, "count={count}")),
            "Main.kt:12 log \"count={count}\""
        );
    }

    #[test]
    fn converts_log_condition() {
        assert_eq!(
            from_condition("Main.kt", 12, "log \"count={count}\""),
            Some(logpoint("Main.kt", 12, "count={count}"))
        );
        assert_eq!(
            from_condition("Main.kt", 12, "log count={count}"),
            Some(logpoint("Main.kt", 12, "count={count}"))
        );
    }

    #[test]
    fn ignores_non_log_condition() {
        assert_eq!(from_condition("Main.kt", 12, "count > 3"), None);
        assert_eq!(from_condition("Main.kt", 12, "logger"), None);
        assert_eq!(from_condition("Main.kt", 12, "log"), None);
    }
}
