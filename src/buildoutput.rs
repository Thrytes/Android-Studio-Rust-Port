//! Copies build output: parses compiler diagnostics and normalizes them.
//!
//! Build logs mix Android Studio tags (`e:` / `w:`), `file://` URIs, Windows
//! paths and plain relative paths. A copy of a selection should keep exactly
//! the diagnostic lines, in one stable `path:line:column: severity: message`
//! shape, so parsing and normalization live together here.

/// One parsed compiler diagnostic. `line` and `column` are 1-based; the
/// column is 1 when the compiler did not report one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub path: String,
    pub line: usize,
    pub column: usize,
    pub severity: String,
    pub message: String,
}

/// Parse one build-output line, returning `None` when it is not a diagnostic.
///
/// Accepted shapes:
/// - `e: file:///C:/proj/A.kt:12:5: error: unresolved reference: foo`
/// - `w: /home/u/proj/A.kt:7: warning: unused variable`
/// - `C:\proj\A.java:3: error: cannot find symbol`
/// - `A.kt:12:5: error: msg`
pub fn parse_diagnostic(line: &str) -> Option<Diagnostic> {
    let mut rest = line.trim();

    // The `e:` / `w:` tags carry severity but are not part of the path. Require
    // the trailing space so a Windows path like `e:\proj\A.kt` keeps its drive.
    let prefix_severity = if let Some(tail) = rest.strip_prefix("e: ") {
        rest = tail;
        Some("error")
    } else if let Some(tail) = rest.strip_prefix("w: ") {
        rest = tail;
        Some("warning")
    } else {
        None
    };

    // Drop only the URI scheme: the path keeps its spelling (forward slashes,
    // drive letter included), matching what the user sees in the Build window.
    let rest = rest.strip_prefix("file://").unwrap_or(rest);

    // Scan colons left to right and take the first one followed by
    // `line[:column]: severity: `. Starting at the left is what makes the colon
    // inside `C:\` harmless: it is not followed by digits.
    for (idx, _) in rest.match_indices(':') {
        let Some((line, column, tail)) = split_location(&rest[idx + 1..]) else {
            continue;
        };
        let Some((word, message)) = tail.split_once(": ") else {
            continue;
        };
        let Some(severity) = severity_name(word).or(prefix_severity) else {
            continue;
        };
        let path = rest[..idx].trim();
        if path.is_empty() {
            continue;
        }
        return Some(Diagnostic {
            path: path.to_string(),
            line,
            column,
            severity: severity.to_string(),
            message: message.trim().to_string(),
        });
    }

    None
}

/// Parse every diagnostic in a build log, in output order.
pub fn diagnostics(text: &str) -> Vec<Diagnostic> {
    text.lines().filter_map(parse_diagnostic).collect()
}

/// Normalize the diagnostics in `text` for the clipboard.
///
/// When nothing parses (plain Gradle output, for example), the non-empty lines
/// are returned unchanged so a copy never silently drops content.
pub fn copy_text(text: &str) -> String {
    let parsed = diagnostics(text);
    if parsed.is_empty() {
        return text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
    }
    parsed
        .iter()
        .map(normalized)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Copy only the selected 1-based lines that parse as diagnostics.
///
/// Selected lines keep their text order. If none of them parses, the raw
/// selected lines are returned instead, so a selection of ordinary output is
/// still copied verbatim.
pub fn selected_copy(text: &str, selected: &[usize]) -> String {
    let mut raw = Vec::new();
    let mut parsed = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if !selected.contains(&(index + 1)) {
            continue;
        }
        raw.push(line);
        if let Some(diagnostic) = parse_diagnostic(line) {
            parsed.push(normalized(&diagnostic));
        }
    }
    if parsed.is_empty() {
        raw.join("\n")
    } else {
        parsed.join("\n")
    }
}

/// Short count line, e.g. `3 errors, 1 warning in 2 files`.
///
/// Files are counted by unique path because one file usually reports several
/// diagnostics and the user cares how many files are affected.
pub fn summary(diagnostics: &[Diagnostic]) -> String {
    if diagnostics.is_empty() {
        return "no diagnostics".to_string();
    }

    let errors = count_severity(diagnostics, "error");
    let warnings = count_severity(diagnostics, "warning");
    let infos = count_severity(diagnostics, "info");

    let mut parts = Vec::new();
    if errors > 0 {
        parts.push(plural(errors, "error", "errors"));
    }
    if warnings > 0 {
        parts.push(plural(warnings, "warning", "warnings"));
    }
    if infos > 0 {
        parts.push(plural(infos, "info", "info"));
    }
    if parts.is_empty() {
        return "no diagnostics".to_string();
    }

    let mut paths: Vec<&str> = diagnostics.iter().map(|d| d.path.as_str()).collect();
    paths.sort_unstable();
    paths.dedup();
    let files = plural(paths.len(), "file", "files");

    format!("{} in {}", parts.join(", "), files)
}

/// One diagnostic in clipboard shape: `path:line:column: severity: message`.
fn normalized(diagnostic: &Diagnostic) -> String {
    format!(
        "{}:{}:{}: {}: {}",
        diagnostic.path,
        diagnostic.line,
        diagnostic.column,
        diagnostic.severity,
        diagnostic.message
    )
}

/// Split `line[:column]: rest` where `s` starts right after a colon.
fn split_location(s: &str) -> Option<(usize, usize, &str)> {
    let (line, rest) = take_number(s)?;
    let rest = rest.strip_prefix(':')?;
    // `:7: warning` has no column; `:12:5: error` does.
    if let Some(rest) = rest.strip_prefix(' ') {
        return Some((line, 1, rest));
    }
    let (column, rest) = take_number(rest)?;
    let rest = rest.strip_prefix(": ")?;
    Some((line, column, rest))
}

/// Take a leading run of ASCII digits, keeping the remainder.
fn take_number(s: &str) -> Option<(usize, &str)> {
    let end = s
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(s.len());
    if end == 0 {
        return None;
    }
    s[..end].parse().ok().map(|n| (n, &s[end..]))
}

/// Map the severity word to the canonical lowercase name.
fn severity_name(word: &str) -> Option<&'static str> {
    match word {
        "error" | "e" => Some("error"),
        "warning" | "w" => Some("warning"),
        "info" | "i" => Some("info"),
        _ => None,
    }
}

fn count_severity(diagnostics: &[Diagnostic], severity: &str) -> usize {
    diagnostics
        .iter()
        .filter(|d| d.severity == severity)
        .count()
}

fn plural(count: usize, singular: &str, plural: &str) -> String {
    format!("{} {}", count, if count == 1 { singular } else { plural })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_android_studio_uri_form() {
        let d = parse_diagnostic(
            "e: file:///C:/proj/app/src/A.kt:12:5: error: unresolved reference: foo",
        )
        .unwrap();
        assert_eq!(d.path, "/C:/proj/app/src/A.kt");
        assert_eq!(d.line, 12);
        assert_eq!(d.column, 5);
        assert_eq!(d.severity, "error");
        assert_eq!(d.message, "unresolved reference: foo");
    }

    #[test]
    fn strips_uri_scheme_only() {
        let d = parse_diagnostic("e: file:///C:/proj/A.kt:1:1: error: x").unwrap();
        assert!(!d.path.contains("file://"));
        assert_eq!(d.path, "/C:/proj/A.kt");
    }

    #[test]
    fn parses_warning_prefix_and_defaults_column() {
        let d = parse_diagnostic("w: /home/u/proj/A.kt:7: warning: unused variable").unwrap();
        assert_eq!(d.path, "/home/u/proj/A.kt");
        assert_eq!(d.line, 7);
        assert_eq!(d.column, 1);
        assert_eq!(d.severity, "warning");
        assert_eq!(d.message, "unused variable");
    }

    #[test]
    fn parses_windows_path_with_drive_colon() {
        let d = parse_diagnostic(r"C:\proj\A.java:3: error: cannot find symbol").unwrap();
        assert_eq!(d.path, r"C:\proj\A.java");
        assert_eq!(d.line, 3);
        assert_eq!(d.column, 1);
        assert_eq!(d.severity, "error");
        assert_eq!(d.message, "cannot find symbol");
    }

    #[test]
    fn parses_plain_relative_path() {
        let d = parse_diagnostic("A.kt:12:5: error: msg").unwrap();
        assert_eq!(d.path, "A.kt");
        assert_eq!(d.line, 12);
        assert_eq!(d.column, 5);
        assert_eq!(d.severity, "error");
        assert_eq!(d.message, "msg");
    }

    #[test]
    fn maps_severity_words() {
        assert_eq!(
            parse_diagnostic("A.kt:1: error: e").unwrap().severity,
            "error"
        );
        assert_eq!(
            parse_diagnostic("A.kt:1: warning: w").unwrap().severity,
            "warning"
        );
        assert_eq!(
            parse_diagnostic("A.kt:1: info: i").unwrap().severity,
            "info"
        );
    }

    #[test]
    fn diagnostics_keeps_order_and_skips_junk() {
        let text = "e: file:///C:/A.kt:1:1: error: bad\n\
                    BUILD FAILED\n\
                    \n\
                    w: /h/B.kt:7: warning: unused";
        let parsed = diagnostics(text);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].path, "/C:/A.kt");
        assert_eq!(parsed[1].path, "/h/B.kt");
    }

    #[test]
    fn copy_text_normalizes() {
        let text = "e: file:///C:/p/A.kt:12:5: error: bad\n\
                    w: /h/B.kt:7: warning: unused";
        assert_eq!(
            copy_text(text),
            "/C:/p/A.kt:12:5: error: bad\n/h/B.kt:7:1: warning: unused"
        );
    }

    #[test]
    fn copy_text_falls_back_to_non_empty_lines() {
        let text = "BUILD SUCCESSFUL\n\nFinished in 3s\n";
        assert_eq!(copy_text(text), "BUILD SUCCESSFUL\nFinished in 3s");
    }

    #[test]
    fn selected_copy_keeps_only_parsed_lines() {
        let text = "e: file:///C:/A.kt:12:5: error: bad\n\
                    BUILD FAILED\n\
                    w: /h/B.kt:7: warning: unused";
        assert_eq!(
            selected_copy(text, &[1, 2, 3]),
            "/C:/A.kt:12:5: error: bad\n/h/B.kt:7:1: warning: unused"
        );
    }

    #[test]
    fn selected_copy_falls_back_to_raw_lines() {
        let text = "one\ntwo\nthree";
        assert_eq!(selected_copy(text, &[3, 1]), "one\nthree");
    }

    #[test]
    fn summary_counts_unique_files() {
        let ds = vec![
            Diagnostic {
                path: "A.kt".to_string(),
                line: 1,
                column: 1,
                severity: "error".to_string(),
                message: "x".to_string(),
            },
            Diagnostic {
                path: "A.kt".to_string(),
                line: 2,
                column: 1,
                severity: "error".to_string(),
                message: "y".to_string(),
            },
            Diagnostic {
                path: "B.kt".to_string(),
                line: 3,
                column: 1,
                severity: "warning".to_string(),
                message: "z".to_string(),
            },
        ];
        assert_eq!(summary(&ds), "2 errors, 1 warning in 2 files");
    }

    #[test]
    fn summary_singular_and_empty() {
        let one = vec![Diagnostic {
            path: "A.kt".to_string(),
            line: 1,
            column: 1,
            severity: "error".to_string(),
            message: "x".to_string(),
        }];
        assert_eq!(summary(&one), "1 error in 1 file");
        assert_eq!(summary(&[]), "no diagnostics");
    }

    #[test]
    fn unparseable_lines_return_none() {
        assert_eq!(parse_diagnostic("BUILD SUCCESSFUL in 3s"), None);
        assert_eq!(parse_diagnostic("error: missing location"), None);
        assert_eq!(parse_diagnostic(""), None);
    }
}
