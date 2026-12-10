//! Extracts clickable problems from Gradle build output.
//!
//! Gradle forwards the raw output of the Java and Kotlin compilers, and each
//! compiler has its own line shape. Only lines that carry a file, a line
//! number and usually a column become [`BuildIssue`]s: those are the lines
//! the Build window can turn into a click that jumps to the source.

/// How bad a reported problem is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

/// One clickable problem extracted from build output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildIssue {
    pub path: String,
    pub line: usize,
    pub column: Option<usize>,
    pub severity: Severity,
    pub message: String,
}

/// Parse one output line, returning `None` when it is not a compiler problem.
///
/// Supported shapes:
/// - javac: `C:\proj\Main.java:12: error: cannot find symbol`
/// - kotlinc: `e: file:///C:/proj/Main.kt: (12, 5): unresolved reference: foo`
/// - kotlinc legacy: `e: C:\proj\Main.kt:12:5 unresolved reference`
/// - Gradle warning: `w: C:\proj\Main.kt: (3, 1): unused variable`
pub fn parse_line(line: &str) -> Option<BuildIssue> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }

    // Kotlin output is tagged `e:` / `w:` instead of spelling out
    // `error:` / `warning:`. Fall through when the tag is really a drive
    // letter (`e:\proj\...`) and the rest does not form a Kotlin location.
    if let Some((severity, rest)) = split_kotlin_marker(line) {
        if let Some(issue) = parse_kotlin(severity, rest) {
            return Some(issue);
        }
    }

    parse_javac(line)
}

/// Extract every clickable problem from a build log, in output order.
pub fn parse_log(text: &str) -> Vec<BuildIssue> {
    text.lines().filter_map(parse_line).collect()
}

/// Short `Main.kt:12:5` label for the Build window.
///
/// Only the file name is kept: the full path is already stored in the issue
/// and would make the list unreadably wide. The column is shown only when the
/// compiler reported one.
pub fn location(issue: &BuildIssue) -> String {
    let name = issue
        .path
        .rsplit(|c: char| c == '/' || c == '\\')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(&issue.path);

    match issue.column {
        Some(column) => format!("{}:{}:{}", name, issue.line, column),
        None => format!("{}:{}", name, issue.line),
    }
}

/// Split a leading `e:` / `w:` Kotlin marker into severity and payload.
fn split_kotlin_marker(line: &str) -> Option<(Severity, &str)> {
    let (severity, rest) = if let Some(rest) = line.strip_prefix("e:") {
        (Severity::Error, rest)
    } else if let Some(rest) = line.strip_prefix("w:") {
        (Severity::Warning, rest)
    } else {
        return None;
    };

    let rest = rest.trim_start();
    if rest.is_empty() {
        None
    } else {
        Some((severity, rest))
    }
}

/// Parse the payload after an `e:` / `w:` marker.
fn parse_kotlin(severity: Severity, rest: &str) -> Option<BuildIssue> {
    // Gradle's Kotlin plugin wraps the position in parentheses:
    // `path: (line, column): message`.
    if let Some((path, tail)) = rest.split_once(": (") {
        let (coords, tail) = tail.split_once(')')?;
        let (line, column) = parse_coords(coords)?;
        let message = tail.strip_prefix(':').unwrap_or(tail);
        return make_issue(path, line, Some(column), severity, message);
    }

    // The standalone compiler prints `path:line:column message`.
    let (path, line, column, message) = split_line_column(rest)?;
    make_issue(path, line, Some(column), severity, message)
}

/// javac prints `path:line: error: message` (and the same with `warning:`).
fn parse_javac(line: &str) -> Option<BuildIssue> {
    let (prefix, severity, message) = if let Some((prefix, message)) = line.split_once(": error: ") {
        (prefix, Severity::Error, message)
    } else if let Some((prefix, message)) = line.split_once(": warning: ") {
        (prefix, Severity::Warning, message)
    } else {
        return None;
    };

    let (path, line_number, column) = split_path_position(prefix)?;
    make_issue(path, line_number, column, severity, message)
}

/// Peel `:line` or `:line:column` off the right of `path:line[:column]`.
///
/// Working from the right keeps a Windows drive (`C:`) inside the path: the
/// drive colon is followed by a separator, never by a number.
fn split_path_position(prefix: &str) -> Option<(&str, usize, Option<usize>)> {
    let mut path = prefix;
    let mut numbers = [0usize; 2];
    let mut count = 0;

    while count < numbers.len() {
        let Some((head, tail)) = path.rsplit_once(':') else {
            break;
        };
        let Ok(value) = tail.parse::<usize>() else {
            break;
        };
        numbers[count] = value;
        count += 1;
        path = head;
    }

    if !looks_like_path(path) {
        return None;
    }

    match count {
        1 => Some((path, numbers[0], None)),
        2 => Some((path, numbers[1], Some(numbers[0]))),
        _ => None,
    }
}

/// Find `:line:column` inside `text`, returning path, position and message.
fn split_line_column(text: &str) -> Option<(&str, usize, usize, &str)> {
    let mut start = 0;

    while let Some(offset) = text[start..].find(':') {
        let colon = start + offset;
        let after = &text[colon + 1..];

        if let Some((line, after_line)) = leading_usize(after) {
            if let Some(after_colon) = after_line.strip_prefix(':') {
                if let Some((column, tail)) = leading_usize(after_colon) {
                    // Require a separator after the column, and a file-like
                    // path before it, so `12:34:56` (a clock time) cannot be
                    // read as a location.
                    let message = tail.strip_prefix(':').unwrap_or(tail);
                    if message.is_empty() || message.starts_with(' ') {
                        let path = &text[..colon];
                        if looks_like_path(path) {
                            return Some((path, line, column, message.trim()));
                        }
                    }
                }
            }
        }

        start = colon + 1;
    }

    None
}

/// Parse the `line, column` pair inside `(line, column)`.
fn parse_coords(text: &str) -> Option<(usize, usize)> {
    let (line, column) = text.split_once(',')?;
    Some((line.trim().parse().ok()?, column.trim().parse().ok()?))
}

/// Read a leading run of ASCII digits.
fn leading_usize(text: &str) -> Option<(usize, &str)> {
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    if end == 0 {
        return None;
    }
    let value = text[..end].parse().ok()?;
    Some((value, &text[end..]))
}

/// A location is only clickable when it names something file-like.
fn looks_like_path(path: &str) -> bool {
    !path.is_empty()
        && path.chars().any(|c| c.is_ascii_alphabetic())
        && (path.contains('.') || path.contains('/') || path.contains('\\'))
}

/// Build an issue, rejecting locations the Build window cannot click.
fn make_issue(
    path: &str,
    line: usize,
    column: Option<usize>,
    severity: Severity,
    message: &str,
) -> Option<BuildIssue> {
    if line == 0 || !looks_like_path(path) {
        return None;
    }

    Some(BuildIssue {
        path: normalize_path(path),
        line,
        column,
        severity,
        message: message.trim().to_string(),
    })
}

/// Turn `file:///C:/proj/Main.kt` into `C:/proj/Main.kt`.
///
/// Kotlin prints file URIs, but the Build window opens paths. On Unix the
/// leading slash is the root and must stay; on Windows it sits in front of a
/// drive letter and must go.
fn normalize_path(raw: &str) -> String {
    let Some(rest) = raw.strip_prefix("file://") else {
        return raw.to_string();
    };

    let bytes = rest.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        return rest[1..].to_string();
    }

    rest.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Realistic excerpt: Kotlin and javac output interleaved with Gradle's own
    // task lines, which must not become issues.
    const MIXED_LOG: &str = r"> Task :app:compileDebugKotlin
e: file:///C:/proj/Main.kt: (12, 5): unresolved reference: foo
> Task :app:compileDebugJavaWithJavac
C:\proj\Main.java:12: error: cannot find symbol
w: C:\proj\Main.kt: (3, 1): unused variable
e: C:\proj\Main.kt:12:5 unresolved reference
BUILD FAILED in 5s
";

    #[test]
    fn parses_javac_error_without_column() {
        let issue = parse_line(r"C:\proj\Main.java:12: error: cannot find symbol").unwrap();

        assert_eq!(issue.path, r"C:\proj\Main.java");
        assert_eq!(issue.line, 12);
        assert_eq!(issue.column, None);
        assert_eq!(issue.severity, Severity::Error);
        assert_eq!(issue.message, "cannot find symbol");
    }

    #[test]
    fn parses_kotlinc_error_with_column() {
        let issue =
            parse_line("e: file:///C:/proj/Main.kt: (12, 5): unresolved reference: foo").unwrap();

        assert_eq!(issue.path, "C:/proj/Main.kt");
        assert_eq!(issue.line, 12);
        assert_eq!(issue.column, Some(5));
        assert_eq!(issue.severity, Severity::Error);
        assert_eq!(issue.message, "unresolved reference: foo");
    }

    #[test]
    fn parses_kotlinc_legacy_error() {
        let issue = parse_line(r"e: C:\proj\Main.kt:12:5 unresolved reference").unwrap();

        assert_eq!(issue.path, r"C:\proj\Main.kt");
        assert_eq!(issue.line, 12);
        assert_eq!(issue.column, Some(5));
        assert_eq!(issue.severity, Severity::Error);
        assert_eq!(issue.message, "unresolved reference");
    }

    #[test]
    fn parses_gradle_warning() {
        let issue = parse_line(r"w: C:\proj\Main.kt: (3, 1): unused variable").unwrap();

        assert_eq!(issue.path, r"C:\proj\Main.kt");
        assert_eq!(issue.line, 3);
        assert_eq!(issue.column, Some(1));
        assert_eq!(issue.severity, Severity::Warning);
        assert_eq!(issue.message, "unused variable");
    }

    #[test]
    fn parse_log_keeps_matching_lines_in_order() {
        let issues = parse_log(MIXED_LOG);

        assert_eq!(issues.len(), 4);
        assert_eq!(
            issues
                .iter()
                .map(|issue| issue.severity)
                .collect::<Vec<_>>(),
            vec![
                Severity::Error,
                Severity::Error,
                Severity::Warning,
                Severity::Error
            ]
        );
        assert_eq!(issues[0].path, "C:/proj/Main.kt");
        assert_eq!(issues[1].path, r"C:\proj\Main.java");
        assert_eq!(issues[2].path, r"C:\proj\Main.kt");
        assert_eq!(issues[3].path, r"C:\proj\Main.kt");
    }

    #[test]
    fn ignores_normal_build_lines_and_timestamps() {
        let log = r"[2026-12-10 12:00:00] > Task :app:assembleDebug
> Task :app:compileDebugKotlin
BUILD FAILED in 5s
FAILURE: Build failed with an exception.
* What went wrong:
Execution failed for task ':app:compileDebugKotlin'.
12:00:00 error: a clock time is not a location
error: cannot find symbol
w: Detected multiple Kotlin daemon sessions at build\kotlin
";

        assert!(parse_log(log).is_empty());
    }

    #[test]
    fn location_uses_file_name_and_optional_column() {
        let issue = BuildIssue {
            path: r"C:\proj\src\Main.kt".to_string(),
            line: 12,
            column: Some(5),
            severity: Severity::Error,
            message: "unresolved reference".to_string(),
        };
        assert_eq!(location(&issue), "Main.kt:12:5");

        let issue = BuildIssue {
            column: None,
            ..issue
        };
        assert_eq!(location(&issue), "Main.kt:12");
    }

    #[test]
    fn location_accepts_forward_slashes() {
        let issue = BuildIssue {
            path: "src/main/kotlin/Main.kt".to_string(),
            line: 7,
            column: None,
            severity: Severity::Warning,
            message: String::new(),
        };

        assert_eq!(location(&issue), "Main.kt:7");
    }
}
