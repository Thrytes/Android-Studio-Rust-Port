//! Clang-Tidy integration: turn the project's native checks into diagnostics.
//!
//! Clang-Tidy runs against the project's `compile_commands.json` database and
//! prints one finding per line:
//!
//! ```text
//! path/file.cpp:12:5: warning: message [check-name]
//! ```
//!
//! The editor needs the source range and the check name, so this module parses
//! that text into [`Diagnostic`]s sorted by position, groups them by check, and
//! reads the `"file"` entries of the compilation database. Severity is not kept
//! on the diagnostic: the summary reports totals, not per-severity counts.
//! Everything is `std`-only, and line/column numbers stay 1-based exactly as
//! clang-tidy printed them.

use std::collections::{BTreeMap, BTreeSet};

/// One clang-tidy finding at a source position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// Source file, as printed by clang-tidy (absolute or relative).
    pub file: String,
    /// 1-based line.
    pub line: usize,
    /// 1-based column.
    pub column: usize,
    /// Check that produced the finding, or `(no check)` for notes without one.
    pub check: String,
    /// Human-readable text without the trailing `[check-name]`.
    pub message: String,
}

/// Parse clang-tidy output into diagnostics sorted by file, line and column.
pub fn parse(text: &str) -> Vec<Diagnostic> {
    let mut diags: Vec<Diagnostic> = text.lines().filter_map(parse_line).collect();
    diags.sort_by(|left, right| {
        left.file
            .cmp(&right.file)
            .then(left.line.cmp(&right.line))
            .then(left.column.cmp(&right.column))
    });
    diags
}

/// Group diagnostics by check name.
///
/// `BTreeMap` keeps the group keys sorted; each group keeps the input order,
/// which is source order for the output of [`parse`].
pub fn by_check(diags: &[Diagnostic]) -> Vec<(String, Vec<&Diagnostic>)> {
    let mut groups: BTreeMap<&str, Vec<&Diagnostic>> = BTreeMap::new();
    for diag in diags {
        groups.entry(diag.check.as_str()).or_default().push(diag);
    }
    groups
        .into_iter()
        .map(|(check, members)| (check.to_string(), members))
        .collect()
}

/// `<file>:<line>:<column>`, ready for the editor's jump-to-source.
pub fn source_range(diag: &Diagnostic) -> String {
    format!("{}:{}:{}", diag.file, diag.line, diag.column)
}

/// Collect the `"file"` entries of a `compile_commands.json` document.
///
/// This is a scanner rather than a JSON dependency: only the file list is
/// needed, and a full parser would be more code than the rest of the module.
/// Entries are sorted and deduplicated so the caller gets a stable list even
/// when the build system repeats a translation unit.
pub fn compile_commands(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut files = Vec::new();
    let mut index = 0;

    while index < chars.len() {
        if chars[index] != '"' {
            index += 1;
            continue;
        }
        let Some((token, after)) = parse_json_string(&chars, index) else {
            break;
        };
        index = after;

        // Only a string used as a key, `"file": "value"`, contributes.
        if token != "file" {
            continue;
        }
        let mut cursor = index;
        while chars.get(cursor).is_some_and(|ch| ch.is_whitespace()) {
            cursor += 1;
        }
        if chars.get(cursor) != Some(&':') {
            continue;
        }
        cursor += 1;
        while chars.get(cursor).is_some_and(|ch| ch.is_whitespace()) {
            cursor += 1;
        }
        if chars.get(cursor) != Some(&'"') {
            continue;
        }
        if let Some((value, after)) = parse_json_string(&chars, cursor) {
            files.push(value);
            index = after;
        }
    }

    files.sort();
    files.dedup();
    files
}

/// One-line total: `N diagnostic(s) in M file(s)`.
pub fn summary(diags: &[Diagnostic]) -> String {
    // A set, not a counter over the sorted list: summary must stay correct for
    // callers that build a diagnostic list by hand.
    let files: BTreeSet<&str> = diags.iter().map(|diag| diag.file.as_str()).collect();
    format!("{} diagnostic(s) in {} file(s)", diags.len(), files.len())
}

/// Parse one `file:line:column: severity: message [check]` line.
fn parse_line(line: &str) -> Option<Diagnostic> {
    let (file, line_number, column, message) = split_location(line.trim())?;
    let (check, message) = split_check(message);
    Some(Diagnostic {
        file: file.to_string(),
        line: line_number,
        column,
        check,
        message,
    })
}

/// Split `file:line:column: severity: message` from the left.
///
/// Colons are tried one at a time instead of splitting on the first one: a
/// Windows path starts with `C:` and the drive colon is followed by a
/// separator, never by `line:column: severity`.
fn split_location(line: &str) -> Option<(&str, usize, usize, &str)> {
    let mut start = 0;
    while let Some(offset) = line[start..].find(':') {
        let colon = start + offset;
        let after = &line[colon + 1..];

        if let Some((line_number, after_line)) = leading_usize(after) {
            if let Some(after_column_colon) = after_line.strip_prefix(':') {
                if let Some((column, rest)) = leading_usize(after_column_colon) {
                    if let Some(rest) = rest.strip_prefix(':') {
                        if let Some(message) = severity_message(rest) {
                            let file = &line[..colon];
                            if looks_like_path(file) {
                                return Some((file, line_number, column, message));
                            }
                        }
                    }
                }
            }
        }

        start = colon + 1;
    }
    None
}

/// Read a leading run of ASCII digits.
fn leading_usize(text: &str) -> Option<(usize, &str)> {
    let end = text
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(text.len());
    if end == 0 {
        return None;
    }
    Some((text[..end].parse().ok()?, &text[end..]))
}

/// Drop a leading `error:` / `warning:` / `note:` marker.
fn severity_message(rest: &str) -> Option<&str> {
    let rest = rest.trim_start();
    for prefix in ["error:", "warning:", "note:"] {
        if let Some(message) = rest.strip_prefix(prefix) {
            return Some(message.trim_start());
        }
    }
    None
}

/// Split the trailing `[check-name]` off a message.
///
/// Brackets elsewhere in the message are left alone: only a group that closes
/// the line is a check. clang-tidy appends `,-warnings-as-errors` when the
/// build promotes warnings, so the name stops at the first comma.
fn split_check(message: &str) -> (String, String) {
    let message = message.trim();
    if let Some(open) = message.rfind('[') {
        if message.ends_with(']') && open + 1 < message.len() {
            let raw = &message[open + 1..message.len() - 1];
            let check = raw.split(',').next().unwrap_or(raw).trim();
            if !check.is_empty() {
                return (check.to_string(), message[..open].trim_end().to_string());
            }
        }
    }
    ("(no check)".to_string(), message.to_string())
}

/// A location is only a diagnostic when the prefix looks like a file.
///
/// This keeps clock times such as `12:34:56: warning: ...` from being read as
/// a file named `12`.
fn looks_like_path(path: &str) -> bool {
    !path.is_empty() && path.chars().any(|ch| ch.is_ascii_alphabetic())
}

/// Decode one JSON string starting at `start` (which must point at `"`).
///
/// Returns the decoded text and the index just past the closing quote.
/// Unknown escapes are kept literally: one odd path should not hide every
/// other entry in the compilation database.
fn parse_json_string(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut out = String::new();
    let mut index = start + 1;
    while index < chars.len() {
        match chars[index] {
            '"' => return Some((out, index + 1)),
            '\\' => {
                index += 1;
                let escaped = *chars.get(index)?;
                match escaped {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    other => {
                        out.push('\\');
                        out.push(other);
                    }
                }
            }
            ch => out.push(ch),
        }
        index += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // Realistic shape: one Windows path, one relative path repeated at two
    // positions, and a note without a check name.
    const OUTPUT: &str = r"src/ui.cpp:12:5: warning: narrowing conversion [bugprone-narrowing-conversions]
C:\proj\app.cpp:3:1: error: use of undeclared identifier 'x'
src/ui.cpp:2:9: note: expanded from macro 'SIZE'
";

    #[test]
    fn parses_two_diagnostics_sorted() {
        let diags = parse(OUTPUT);
        assert_eq!(diags.len(), 3);
        assert_eq!(
            diags
                .iter()
                .map(|diag| (diag.file.as_str(), diag.line, diag.column))
                .collect::<Vec<_>>(),
            vec![
                (r"C:\proj\app.cpp", 3, 1),
                ("src/ui.cpp", 2, 9),
                ("src/ui.cpp", 12, 5),
            ]
        );
        assert_eq!(diags[2].check, "bugprone-narrowing-conversions");
        assert_eq!(diags[2].message, "narrowing conversion");
    }

    #[test]
    fn missing_check_gets_placeholder() {
        let diags = parse("src/ui.cpp:2:9: note: expanded from macro 'SIZE'");
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].check, "(no check)");
        assert_eq!(diags[0].message, "expanded from macro 'SIZE'");
    }

    #[test]
    fn by_check_groups_and_sorts() {
        let diags = parse(OUTPUT);
        let groups = by_check(&diags);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, "(no check)");
        assert_eq!(groups[0].1.len(), 2);
        assert_eq!(groups[1].0, "bugprone-narrowing-conversions");
        assert_eq!(groups[1].1.len(), 1);
    }

    #[test]
    fn source_range_is_file_line_column() {
        let diag = Diagnostic {
            file: "src/ui.cpp".to_string(),
            line: 12,
            column: 5,
            check: "bugprone-narrowing-conversions".to_string(),
            message: String::new(),
        };
        assert_eq!(source_range(&diag), "src/ui.cpp:12:5");
    }

    #[test]
    fn compile_commands_extracts_sorted_unique_files() {
        let text = r#"[
  {"directory": "D:/proj", "command": "clang++ -c src/b.cpp", "file": "src/b.cpp"},
  {"directory": "D:/proj", "command": "clang++ -c src/a.cpp", "file": "src/a.cpp"},
  {"directory": "D:/proj", "command": "clang++ -c src/b.cpp", "file": "src/b.cpp"},
  {"directory": "D:/proj", "command": "clang++ -c win.cpp", "file": "C:\\proj\\win.cpp"}
]"#;
        assert_eq!(
            compile_commands(text),
            vec![
                r"C:\proj\win.cpp".to_string(),
                "src/a.cpp".to_string(),
                "src/b.cpp".to_string(),
            ]
        );
    }

    #[test]
    fn summary_counts_diagnostics_and_files() {
        assert_eq!(summary(&parse(OUTPUT)), "3 diagnostic(s) in 2 file(s)");
    }

    #[test]
    fn empty_input_is_empty() {
        assert!(parse("").is_empty());
        assert!(by_check(&[]).is_empty());
        assert!(compile_commands("[]").is_empty());
        assert_eq!(summary(&[]), "0 diagnostic(s) in 0 file(s)");
    }
}
