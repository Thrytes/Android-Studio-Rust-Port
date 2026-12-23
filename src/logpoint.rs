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

/// Placeholder expressions of a template, in order of first appearance.
///
/// `{{` and `}}` are literal braces, so they are not placeholders. A `{` with
/// no closing `}` is literal text, matching [`render`].
pub fn placeholders(template: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        if let Some(stripped) = after.strip_prefix('{') {
            rest = stripped;
            continue;
        }
        let Some(close) = after.find('}') else {
            break;
        };
        let name = &after[..close];
        if !name.is_empty() && !names.iter().any(|known: &String| known == name) {
            names.push(name.to_string());
        }
        rest = &after[close + 1..];
    }
    names
}

/// Whether a hit must read frame values before the message can be printed.
///
/// A literal template can be printed from the event alone; a `{name}`
/// placeholder needs the suspended frame to resolve it.
pub fn needs_evaluation(logpoint: &LogPoint) -> bool {
    !placeholders(&logpoint.template).is_empty()
}

/// `JDWP.SuspendPolicy` for the logpoint's breakpoint request.
///
/// `EVENT_THREAD` (1) when placeholders need the hit thread's frame, so only
/// that thread pauses for the evaluation; `NONE` (0) for a literal message,
/// which is printed without pausing the app at all.
pub fn suspend_policy(logpoint: &LogPoint) -> u8 {
    if needs_evaluation(logpoint) {
        SUSPEND_EVENT_THREAD
    } else {
        SUSPEND_NONE
    }
}

/// `JDWP.SuspendPolicy.NONE`: the event is reported but nothing pauses.
const SUSPEND_NONE: u8 = 0;

/// `JDWP.SuspendPolicy.EVENT_THREAD`: only the event thread pauses.
const SUSPEND_EVENT_THREAD: u8 = 1;

/// `JDWP.EventKind.BREAKPOINT`.
const EVENT_BREAKPOINT: u8 = 2;

/// `JDWP.ModifierKind.LOCATION_ONLY`.
const MODIFIER_LOCATION_ONLY: u8 = 7;

/// `JDWP.TypeTag.CLASS`.
const TYPE_TAG_CLASS: u8 = 1;

/// `EventRequest.Set` payload for one logpoint breakpoint.
///
/// One LocationOnly modifier (`modKind 7`, type tag, class id, method id,
/// bytecode index). The suspend policy comes from [`suspend_policy`]: a
/// non-suspending request for a literal message, an event-thread suspension
/// when the template must be evaluated against the hit frame. The logpoint is
/// validated first, so a bad template never produces a request.
pub fn event_request(
    logpoint: &LogPoint,
    class_id: u64,
    method_id: u64,
    index: u64,
    id_size: usize,
) -> Result<Vec<u8>, String> {
    validate(logpoint)?;
    let mut data = Vec::with_capacity(10 + id_size.min(8) * 2 + 8);
    data.push(EVENT_BREAKPOINT);
    data.push(suspend_policy(logpoint));
    data.extend_from_slice(&1u32.to_be_bytes()); // one modifier
    data.push(MODIFIER_LOCATION_ONLY);
    data.push(TYPE_TAG_CLASS);
    push_id(&mut data, class_id, id_size);
    push_id(&mut data, method_id, id_size);
    data.extend_from_slice(&index.to_be_bytes());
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

/// What a breakpoint hit at a logpoint does next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// Line to append to the debug console, prefixed with its location.
    pub message: String,
    /// Always false: a logpoint prints and lets the app continue.
    pub suspend: bool,
}

/// Render one hit from the template and the frame's variables.
///
/// The result never asks for a suspension; the caller resumes an
/// event-thread pause after printing when [`needs_evaluation`] was true.
pub fn hit(logpoint: &LogPoint, vars: &[(String, String)]) -> Hit {
    Hit {
        message: format!(
            "{}:{} {}",
            logpoint.path,
            logpoint.line,
            render(&logpoint.template, vars)
        ),
        suspend: false,
    }
}

/// Whether a runtime source location names this logpoint.
///
/// Both sides are normalised to forward slashes, and a relative class path is
/// accepted as a suffix of an absolute project path. Windows paths compare
/// case-insensitively, matching the file system.
pub fn matches(logpoint: &LogPoint, path: &std::path::Path, line: usize) -> bool {
    if logpoint.line != line {
        return false;
    }
    let target = normalize(std::path::Path::new(&logpoint.path));
    let source = normalize(path);
    if target.is_empty() || source.is_empty() {
        return false;
    }
    target == source
        || target.ends_with(&format!("/{source}"))
        || source.ends_with(&format!("/{target}"))
}

fn normalize(path: &std::path::Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

/// Bounded console for printed logpoint lines.
///
/// Old lines are dropped once the cap is reached, so a logpoint in a hot loop
/// cannot grow the session without limit. `dropped` keeps the loss visible.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogBuffer {
    lines: std::collections::VecDeque<String>,
    capacity: usize,
    dropped: usize,
}

impl LogBuffer {
    /// A buffer keeping at most `capacity` lines (minimum one).
    pub fn new(capacity: usize) -> Self {
        Self {
            lines: std::collections::VecDeque::new(),
            capacity: capacity.max(1),
            dropped: 0,
        }
    }

    /// Append one line, dropping the oldest when full.
    pub fn push(&mut self, line: String) {
        if self.lines.len() == self.capacity {
            self.lines.pop_front();
            self.dropped += 1;
        }
        self.lines.push_back(line);
    }

    /// Kept lines, oldest first.
    pub fn lines(&self) -> impl Iterator<Item = &String> {
        self.lines.iter()
    }

    /// Lines that no longer fit, for an "N earlier lines dropped" notice.
    pub fn dropped(&self) -> usize {
        self.dropped
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.dropped = 0;
    }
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

    #[test]
    fn lists_placeholders_in_order() {
        assert_eq!(
            placeholders("count={count} name={name}"),
            vec!["count", "name"]
        );
        assert_eq!(placeholders("{b} {a} {b}"), vec!["b", "a"]);
        assert_eq!(placeholders("plain"), Vec::<String>::new());
        assert_eq!(placeholders(""), Vec::<String>::new());
    }

    #[test]
    fn escaped_and_unclosed_braces_are_not_placeholders() {
        assert_eq!(placeholders("{{count}}"), Vec::<String>::new());
        assert_eq!(placeholders("{{{count}}}"), vec!["count"]);
        assert_eq!(placeholders("open {brace"), Vec::<String>::new());
        assert_eq!(placeholders("{} {a}"), vec!["a"]);
    }

    #[test]
    fn evaluation_is_needed_only_for_placeholders() {
        assert!(needs_evaluation(&logpoint("Main.kt", 1, "count={count}")));
        assert!(!needs_evaluation(&logpoint("Main.kt", 1, "started")));
        assert!(!needs_evaluation(&logpoint("Main.kt", 1, "{{count}}")));
    }

    #[test]
    fn suspend_policy_follows_the_template() {
        assert_eq!(suspend_policy(&logpoint("Main.kt", 1, "started")), 0);
        assert_eq!(suspend_policy(&logpoint("Main.kt", 1, "count={count}")), 1);
    }

    #[test]
    fn event_request_encodes_a_non_suspending_breakpoint() {
        let data = event_request(
            &logpoint("Main.kt", 4, "started"),
            0x1122_3344,
            0x5566_7788,
            7,
            4,
        )
        .unwrap();
        assert_eq!(
            data,
            vec![
                2, 0, // BREAKPOINT, suspend none
                0, 0, 0, 1, // one modifier
                7, 1, // LocationOnly, class
                0x11, 0x22, 0x33, 0x44, //
                0x55, 0x66, 0x77, 0x88, //
                0, 0, 0, 0, 0, 0, 0, 7,
            ]
        );
    }

    #[test]
    fn event_request_suspends_only_the_thread_for_a_template() {
        let data = event_request(&logpoint("Main.kt", 4, "c={count}"), 1, 2, 3, 4).unwrap();
        assert_eq!(data[1], 1);
        assert_eq!(data.len(), 2 + 4 + 2 + 4 + 4 + 8);
    }

    #[test]
    fn event_request_rejects_an_invalid_logpoint() {
        assert!(event_request(&logpoint("", 1, "x"), 1, 2, 3, 4).is_err());
        assert!(event_request(&logpoint("Main.kt", 0, "x"), 1, 2, 3, 4).is_err());
        assert!(event_request(&logpoint("Main.kt", 1, "{open"), 1, 2, 3, 4).is_err());
    }

    #[test]
    fn hit_renders_and_never_suspends() {
        let vars = vec![("count".to_string(), "5".to_string())];
        assert_eq!(
            hit(&logpoint("Main.kt", 12, "count={count}"), &vars),
            Hit {
                message: "Main.kt:12 count=5".to_string(),
                suspend: false,
            }
        );
        assert!(!hit(&logpoint("Main.kt", 12, "started"), &[]).suspend);
    }

    #[test]
    fn matches_path_and_line() {
        let point = logpoint(r"C:\proj\app\src\Main.kt", 12, "x");
        assert!(matches(
            &point,
            std::path::Path::new(r"C:\proj\app\src\Main.kt"),
            12
        ));
        assert!(matches(&point, std::path::Path::new("app/src/Main.kt"), 12));
        assert!(matches(&point, std::path::Path::new("MAIN.KT"), 12));
        assert!(!matches(&point, std::path::Path::new("Main.kt"), 11));
        assert!(!matches(&point, std::path::Path::new("Other.kt"), 12));
        assert!(!matches(
            &logpoint("", 12, "x"),
            std::path::Path::new("Main.kt"),
            12
        ));
    }

    #[test]
    fn log_buffer_is_bounded_and_reports_drops() {
        let mut buffer = LogBuffer::new(2);
        buffer.push("one".to_string());
        buffer.push("two".to_string());
        buffer.push("three".to_string());
        assert_eq!(
            buffer.lines().cloned().collect::<Vec<_>>(),
            vec!["two", "three"]
        );
        assert_eq!(buffer.dropped(), 1);
        buffer.clear();
        assert_eq!(buffer.lines().count(), 0);
        assert_eq!(buffer.dropped(), 0);
    }
}
