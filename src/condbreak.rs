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

/// Check a condition expression before it is stored in the target VM.
pub fn validate_condition(condition: &str) -> Result<(), String> {
    if condition.trim().is_empty() {
        return Err("condition is empty".to_string());
    }
    check_condition(condition)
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

/// `JDWP.EventKind.BREAKPOINT`.
const EVENT_BREAKPOINT: u8 = 2;

/// `JDWP.SuspendPolicy.ALL`.
const SUSPEND_ALL: u8 = 2;

/// `JDWP.ModifierKind.CONDITIONAL`.
const MODIFIER_CONDITIONAL: u8 = 2;

/// `JDWP.ModifierKind.LOCATION_ONLY`.
const MODIFIER_LOCATION_ONLY: u8 = 7;

/// `JDWP.TypeTag.CLASS`.
const TYPE_TAG_CLASS: u8 = 1;

/// Payload for `VirtualMachine.CreateString` (command set 1, command 11).
///
/// The VM stores the condition and returns the string object id that a
/// [`conditional_modifier`] references. A JDWP string is a u4 byte length
/// followed by its UTF-8 bytes, so the length counts bytes, not characters.
pub fn create_string_payload(expression: &str) -> Vec<u8> {
    let mut data = Vec::with_capacity(4 + expression.len());
    data.extend_from_slice(&(expression.len() as u32).to_be_bytes());
    data.extend_from_slice(expression.as_bytes());
    data
}

/// `Conditional` modifier: kind (u1) then the expression string's object id.
///
/// `id_size` is the object id width the VM negotiated, exactly as for the
/// location modifier.
pub fn conditional_modifier(expression_id: u64, id_size: usize) -> Vec<u8> {
    let mut data = Vec::with_capacity(1 + id_size.min(8));
    data.push(MODIFIER_CONDITIONAL);
    push_id(&mut data, expression_id, id_size);
    data
}

/// `EventRequest.Set` payload for one conditional line breakpoint.
///
/// Two modifiers: LocationOnly (class, method and bytecode index) and
/// Conditional (the expression string id). The condition is checked first,
/// so an unbalanced expression never produces a request the VM would have to
/// evaluate. This is the conditional counterpart of the plain breakpoint
/// request; packet framing belongs to the transport.
pub fn event_request(
    condition: &str,
    class_id: u64,
    method_id: u64,
    index: u64,
    expression_id: u64,
    id_size: usize,
) -> Result<Vec<u8>, String> {
    validate_condition(condition)?;
    let mut data = Vec::with_capacity(10 + id_size.min(8) * 3 + 8);
    data.push(EVENT_BREAKPOINT);
    data.push(SUSPEND_ALL);
    data.extend_from_slice(&2u32.to_be_bytes()); // two modifiers
    data.push(MODIFIER_LOCATION_ONLY);
    data.push(TYPE_TAG_CLASS);
    push_id(&mut data, class_id, id_size);
    push_id(&mut data, method_id, id_size);
    data.extend_from_slice(&index.to_be_bytes());
    data.extend_from_slice(&conditional_modifier(expression_id, id_size));
    Ok(data)
}

/// Write an ID in the width the VM negotiated through `VirtualMachine.IDSizes`.
///
/// The protocol only defines 4- and 8-byte IDs; anything else writes the full
/// 8 bytes so the payload stays well formed instead of dropping the high half.
fn push_id(out: &mut Vec<u8>, value: u64, id_size: usize) {
    match id_size {
        4 => out.extend_from_slice(&(value as u32).to_be_bytes()),
        _ => out.extend_from_slice(&value.to_be_bytes()),
    }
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
        assert_eq!(
            log_text("count={count} name={name}", &vars),
            "count=5 name=Ada"
        );
        assert_eq!(log_text("missing={other}", &vars), "missing={other}");
        assert_eq!(log_text("plain", &vars), "plain");
        assert_eq!(log_text("open {brace", &vars), "open {brace");
    }

    #[test]
    fn create_string_counts_utf8_bytes() {
        assert_eq!(create_string_payload(""), vec![0, 0, 0, 0]);
        assert_eq!(
            create_string_payload("a\u{e9}"),
            vec![0, 0, 0, 3, b'a', 0xC3, 0xA9]
        );
    }

    #[test]
    fn conditional_modifier_follows_id_size() {
        assert_eq!(
            conditional_modifier(0x1122_3344, 4),
            vec![2, 0x11, 0x22, 0x33, 0x44]
        );
        assert_eq!(
            conditional_modifier(0x1122_3344_5566_7788, 8),
            vec![2, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]
        );
    }

    #[test]
    fn event_request_encodes_location_then_condition() {
        let data = event_request(
            "count > 3",
            0x1122_3344,
            0x5566_7788,
            0x0102_0304_0506_0708,
            0x99AA_BBCC,
            4,
        )
        .unwrap();
        assert_eq!(
            data,
            vec![
                2, 2, // BREAKPOINT, suspend all
                0, 0, 0, 2, // two modifiers
                7, 1, // LocationOnly, class
                0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, //
                0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, //
                2, 0x99, 0xAA, 0xBB, 0xCC, // Conditional
            ]
        );
    }

    #[test]
    fn validates_conditions() {
        assert_eq!(validate_condition("count > 3 && (ready || retry)"), Ok(()));
        assert!(validate_condition("   ").is_err());
        assert!(validate_condition("(count > 3").is_err());
    }

    #[test]
    fn event_request_rejects_an_unusable_condition() {
        assert!(event_request("   ", 1, 2, 3, 4, 4).is_err());
        assert!(event_request("(count > 3", 1, 2, 3, 4, 4).is_err());
        assert!(event_request("name == \"abc", 1, 2, 3, 4, 4).is_err());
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
