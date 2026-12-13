//! KSP processor diagnostics: parse, filter, group and navigate them.
//!
//! KSP prints diagnostics as `e: [ksp] ...` / `w: [ksp] ...`. Some point at a
//! source symbol (`/path/Main.kt:12: ...`), while others only describe the
//! failure (`Cannot find symbol X`). The location stays optional so callers can
//! jump to source when possible and fall back to the processor log when not.

use std::collections::BTreeMap;

/// One KSP diagnostic. `path` and `line` are both present when KSP attached a
/// source location; `line` is 1-based.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub path: Option<String>,
    pub line: Option<usize>,
    pub severity: String,
    pub message: String,
}

/// Parse every KSP diagnostic in `text`, preserving output order.
///
/// Lines without an `e:` / `w:` prefix are ignored. The `[ksp]` tag is removed
/// from the message, and a leading `path:line:` is split into the location
/// fields.
pub fn parse(text: &str) -> Vec<Diagnostic> {
    text.lines().filter_map(parse_line).collect()
}

/// Keep only diagnostics that can be opened at a source location.
pub fn with_location(diags: &[Diagnostic]) -> Vec<&Diagnostic> {
    diags.iter().filter(|diag| has_location(diag)).collect()
}

/// Keep only diagnostics that have no source location.
pub fn without_location(diags: &[Diagnostic]) -> Vec<&Diagnostic> {
    diags.iter().filter(|diag| !has_location(diag)).collect()
}

/// Turn a diagnostic into the editor action a user can follow.
pub fn navigate(diag: &Diagnostic) -> String {
    match (&diag.path, diag.line) {
        (Some(path), Some(line)) => format!("open {path}:{line}"),
        _ => "no source location - check the processor log".to_string(),
    }
}

/// Group diagnostics by file path, or under `(no location)`.
///
/// `BTreeMap` keeps the groups sorted by key without a second sort pass.
pub fn group(diags: &[Diagnostic]) -> Vec<(String, Vec<&Diagnostic>)> {
    let mut grouped: BTreeMap<String, Vec<&Diagnostic>> = BTreeMap::new();
    for diag in diags {
        let key = match (&diag.path, diag.line) {
            (Some(path), Some(_)) => path.clone(),
            _ => "(no location)".to_string(),
        };
        grouped.entry(key).or_default().push(diag);
    }
    grouped.into_iter().collect()
}

/// One-line count summary, e.g.
/// `4 diagnostic(s): 3 error, 1 warning, 1 without location`.
///
/// The literal `(s)` keeps the shape stable for zero, one or many diagnostics.
pub fn summary(diags: &[Diagnostic]) -> String {
    let errors = diags.iter().filter(|diag| diag.severity == "error").count();
    let warnings = diags
        .iter()
        .filter(|diag| diag.severity == "warning")
        .count();
    format!(
        "{} diagnostic(s): {} error, {} warning, {} without location",
        diags.len(),
        errors,
        warnings,
        without_location(diags).len()
    )
}

/// A location is useful only when both the file and the line are known.
fn has_location(diag: &Diagnostic) -> bool {
    diag.path.is_some() && diag.line.is_some()
}

/// Parse one `e:` / `w:` line, returning `None` for anything else.
fn parse_line(raw: &str) -> Option<Diagnostic> {
    let line = raw.trim();
    // Require the trailing space so a Windows path like `e:\proj\A.kt` is not
    // mistaken for a severity tag.
    let (severity, rest) = if let Some(rest) = line.strip_prefix("e: ") {
        ("error", rest)
    } else if let Some(rest) = line.strip_prefix("w: ") {
        ("warning", rest)
    } else {
        return None;
    };

    // The KSP tag identifies the producer, not the problem; keep it out of the
    // message the user reads.
    let rest = rest.strip_prefix("[ksp]").unwrap_or(rest).trim_start();
    let (path, line, message) = match source_location(rest) {
        Some((path, line, message)) => (Some(path), Some(line), message),
        None => (None, None, rest),
    };

    Some(Diagnostic {
        path,
        line,
        severity: severity.to_string(),
        message: message.trim().to_string(),
    })
}

/// Split a leading `path:line:` (or `path:line` at end of input).
///
/// Colons are scanned left to right, so the colon in `C:\` is harmless: it is
/// not followed by digits.
fn source_location(text: &str) -> Option<(String, usize, &str)> {
    for (idx, _) in text.match_indices(':') {
        let Some((line, tail)) = take_number(&text[idx + 1..]) else {
            continue;
        };
        let message = if let Some(message) = tail.strip_prefix(':') {
            message.trim_start()
        } else if tail.trim().is_empty() {
            ""
        } else {
            continue;
        };
        let path = text[..idx].trim();
        if path.is_empty() {
            continue;
        }
        return Some((path.to_string(), line, message));
    }
    None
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_error_with_source_location() {
        let diags = parse("e: [ksp] /path/Main.kt:12: unresolved reference: foo");
        assert_eq!(diags.len(), 1);
        let diag = &diags[0];
        assert_eq!(diag.path.as_deref(), Some("/path/Main.kt"));
        assert_eq!(diag.line, Some(12));
        assert_eq!(diag.severity, "error");
        assert_eq!(diag.message, "unresolved reference: foo");
    }

    #[test]
    fn parses_error_without_source_location() {
        let diags = parse("e: [ksp] Cannot find symbol X");
        assert_eq!(diags.len(), 1);
        let diag = &diags[0];
        assert_eq!(diag.path, None);
        assert_eq!(diag.line, None);
        assert_eq!(diag.severity, "error");
        assert_eq!(diag.message, "Cannot find symbol X");
    }

    #[test]
    fn parses_warning() {
        let diags = parse("w: [ksp] /path/Main.kt:7: unused variable");
        assert_eq!(diags.len(), 1);
        let diag = &diags[0];
        assert_eq!(diag.path.as_deref(), Some("/path/Main.kt"));
        assert_eq!(diag.line, Some(7));
        assert_eq!(diag.severity, "warning");
        assert_eq!(diag.message, "unused variable");
    }

    #[test]
    fn strips_ksp_tag_from_message() {
        let diags = parse("e: [ksp] Cannot find symbol X");
        assert_eq!(diags[0].message, "Cannot find symbol X");
        assert!(!diags[0].message.contains("[ksp]"));
    }

    #[test]
    fn filters_diagnostics_by_source_location() {
        let diags = parse(
            "e: [ksp] /a.kt:1: first\n\
             e: [ksp] Cannot find symbol X\n\
             w: [ksp] /b.kt:2: second",
        );
        let located = with_location(&diags);
        let missing = without_location(&diags);

        assert_eq!(located.len(), 2);
        assert_eq!(missing.len(), 1);
        assert_eq!(located[0].path.as_deref(), Some("/a.kt"));
        assert_eq!(located[1].path.as_deref(), Some("/b.kt"));
        assert_eq!(missing[0].message, "Cannot find symbol X");
    }

    #[test]
    fn navigates_to_source_or_processor_log() {
        let located = Diagnostic {
            path: Some("/path/Main.kt".to_string()),
            line: Some(12),
            severity: "error".to_string(),
            message: "boom".to_string(),
        };
        let missing = Diagnostic {
            path: None,
            line: None,
            severity: "error".to_string(),
            message: "Cannot find symbol X".to_string(),
        };

        assert_eq!(navigate(&located), "open /path/Main.kt:12");
        assert_eq!(
            navigate(&missing),
            "no source location - check the processor log"
        );
    }

    #[test]
    fn groups_by_path_and_missing_location() {
        let diags = parse(
            "e: [ksp] /b.kt:2: b\n\
             e: [ksp] /a.kt:1: a\n\
             e: [ksp] Cannot find symbol X\n\
             e: [ksp] /a.kt:9: a again",
        );
        let grouped = group(&diags);
        let keys: Vec<&str> = grouped.iter().map(|(key, _)| key.as_str()).collect();

        assert_eq!(keys, vec!["(no location)", "/a.kt", "/b.kt"]);
        assert_eq!(grouped[1].1.len(), 2);
        assert_eq!(grouped[1].1[0].line, Some(1));
        assert_eq!(grouped[1].1[1].line, Some(9));
    }

    #[test]
    fn summarizes_counts() {
        let diags = parse(
            "e: [ksp] /a.kt:1: one\n\
             e: [ksp] /b.kt:2: two\n\
             e: [ksp] Cannot find symbol X\n\
             w: [ksp] /c.kt:3: three",
        );
        assert_eq!(
            summary(&diags),
            "4 diagnostic(s): 3 error, 1 warning, 1 without location"
        );
    }

    #[test]
    fn empty_input_has_no_diagnostics() {
        let diags = parse("");
        assert!(diags.is_empty());
        assert!(with_location(&diags).is_empty());
        assert!(without_location(&diags).is_empty());
        assert!(group(&diags).is_empty());
        assert_eq!(
            summary(&diags),
            "0 diagnostic(s): 0 error, 0 warning, 0 without location"
        );
    }
}
