//! Preview quick-fix changes before accepting them.
//!
//! A quick fix is only safe to apply while the line it targets still holds the
//! text the fix was computed from. This module parses a compact fix listing,
//! renders the affected lines as a diff, and applies a fix only when the
//! trimmed target line still matches `before` - keeping the original
//! indentation so the edit does not reflow the surrounding code. Lines are
//! 1-based, and everything is std only.

use std::collections::HashSet;

/// One quick fix offered on a single line of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fix {
    pub title: String,
    pub path: String,
    /// 1-based line number.
    pub line: usize,
    /// Line text expected at `line`, compared after trimming.
    pub before: String,
    /// Replacement line text, already trimmed.
    pub after: String,
}

/// Parse fix lines of the form `path:12 [Title] before => after`.
///
/// Blank and malformed lines are skipped so a listing can carry headers or
/// notes between fixes without breaking the rest.
pub fn parse(text: &str) -> Vec<Fix> {
    text.lines().filter_map(parse_line).collect()
}

/// Parse one fix line, or `None` when any required piece is missing.
fn parse_line(line: &str) -> Option<Fix> {
    let (path, number, rest) = split_location(line.trim())?;
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('[')?;
    let (title, rest) = rest.split_once(']')?;
    let (before, after) = rest.split_once("=>")?;
    let title = title.trim();
    let before = before.trim();
    let after = after.trim();
    // An empty title has nothing to select by, and an empty `before` would
    // match any blank line, so neither is a fix worth offering.
    if title.is_empty() || before.is_empty() {
        return None;
    }
    Some(Fix {
        title: title.to_string(),
        path: path.to_string(),
        line: number,
        before: before.to_string(),
        after: after.to_string(),
    })
}

/// Split `path:12 rest` into path, line number and the remainder.
///
/// The first `:` followed by digits and whitespace wins, so a Windows drive
/// letter (`D:\...`) is not mistaken for the line separator.
fn split_location(line: &str) -> Option<(&str, usize, &str)> {
    for (index, _) in line.match_indices(':') {
        let path = &line[..index];
        let rest = &line[index + 1..];
        let digits = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        if path.is_empty() || digits == 0 {
            continue;
        }
        let tail = &rest[digits..];
        if !tail.chars().next().is_some_and(char::is_whitespace) {
            continue;
        }
        let number = rest[..digits].parse().ok()?;
        // Line numbers are 1-based; 0 can never address a line.
        if number == 0 {
            return None;
        }
        return Some((path, number, tail));
    }
    None
}

/// Diff-style preview of one fix: location, removed line, added line.
pub fn preview(fix: &Fix) -> Vec<String> {
    vec![
        format!("{}:{}", fix.path, fix.line),
        format!("- {}", fix.before),
        format!("+ {}", fix.after),
    ]
}

/// Apply `fix` to `text` when its target line still matches.
///
/// Returns `None` for an out-of-range line or a line that no longer trims to
/// `before`: accepting a stale fix would overwrite someone else's edit.
pub fn accept(fix: &Fix, text: &str) -> Option<String> {
    if fix.line == 0 {
        return None;
    }
    let mut out = String::with_capacity(text.len() + fix.after.len());
    let mut replaced = false;
    for (index, segment) in text.split_inclusive('\n').enumerate() {
        if index + 1 != fix.line {
            out.push_str(segment);
            continue;
        }
        let (content, ending) = split_line_ending(segment);
        if content.trim() != fix.before {
            return None;
        }
        // Keep the original leading whitespace; `after` is a trimmed line.
        let indent = &content[..content.len() - content.trim_start().len()];
        out.push_str(indent);
        out.push_str(&fix.after);
        out.push_str(ending);
        replaced = true;
    }
    if replaced {
        Some(out)
    } else {
        None
    }
}

/// Split a `split_inclusive('\n')` segment into content and terminator.
fn split_line_ending(segment: &str) -> (&str, &str) {
    let ending = if segment.ends_with("\r\n") {
        "\r\n"
    } else if segment.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    (&segment[..segment.len() - ending.len()], ending)
}

/// Drop every fix with the given title, keeping the rest in order.
pub fn reject(fixes: &[Fix], title: &str) -> Vec<Fix> {
    fixes
        .iter()
        .filter(|fix| fix.title != title)
        .cloned()
        .collect()
}

/// Pick the fix at `index`, as the preview list would number it.
pub fn select(fixes: &[Fix], index: usize) -> Option<&Fix> {
    fixes.get(index)
}

/// One-line count such as `3 quick fix(es) in 2 file(s)`.
pub fn summary(fixes: &[Fix]) -> String {
    let paths: HashSet<&str> = fixes.iter().map(|fix| fix.path.as_str()).collect();
    format!("{} quick fix(es) in {} file(s)", fixes.len(), paths.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix(title: &str, path: &str, line: usize, before: &str, after: &str) -> Fix {
        Fix {
            title: title.to_string(),
            path: path.to_string(),
            line,
            before: before.to_string(),
            after: after.to_string(),
        }
    }

    #[test]
    fn parse_one() {
        let fixes = parse("src/A.kt:12 [Remove cast] (value as Int) => value");
        assert_eq!(
            fixes,
            vec![fix(
                "Remove cast",
                "src/A.kt",
                12,
                "(value as Int)",
                "value"
            )]
        );
    }

    #[test]
    fn parse_two() {
        let fixes = parse("src/A.kt:1 [One] a => b\nsrc/B.kt:2 [Two] c => d");
        assert_eq!(
            fixes,
            vec![
                fix("One", "src/A.kt", 1, "a", "b"),
                fix("Two", "src/B.kt", 2, "c", "d"),
            ]
        );
    }

    #[test]
    fn parse_skips_malformed() {
        let text = "not a fix\n\
                    src/A.kt:0 [Zero] a => b\n\
                    src/A.kt:1 [No arrow] a\n\
                    src/A.kt:x [Bad line] a => b\n\
                    src/A.kt:2 [] a => b\n\
                    src/A.kt:3 [Good] a => b";
        let fixes = parse(text);
        assert_eq!(fixes, vec![fix("Good", "src/A.kt", 3, "a", "b")]);
    }

    #[test]
    fn preview_lines() {
        let fix = fix("T", "src/A.kt", 12, "old", "new");
        assert_eq!(preview(&fix), vec!["src/A.kt:12", "- old", "+ new"]);
    }

    #[test]
    fn accept_replaces_with_indent() {
        let text = "fun main() {\n    val x = 1\n}\n";
        let fix = fix("T", "A.kt", 2, "val x = 1", "val x = 2");
        assert_eq!(
            accept(&fix, text).unwrap(),
            "fun main() {\n    val x = 2\n}\n"
        );
    }

    #[test]
    fn accept_mismatch_is_none() {
        let text = "one\ntwo\n";
        let fix = fix("T", "A.kt", 2, "different", "new");
        assert_eq!(accept(&fix, text), None);
    }

    #[test]
    fn accept_out_of_range_is_none() {
        let text = "one\n";
        let fix = fix("T", "A.kt", 5, "one", "two");
        assert_eq!(accept(&fix, text), None);
    }

    #[test]
    fn reject_removes_title() {
        let fixes = vec![
            fix("Keep", "A.kt", 1, "a", "b"),
            fix("Drop", "B.kt", 2, "c", "d"),
            fix("Drop", "C.kt", 3, "e", "f"),
        ];
        assert_eq!(
            reject(&fixes, "Drop"),
            vec![fix("Keep", "A.kt", 1, "a", "b")]
        );
    }

    #[test]
    fn select_by_index() {
        let fixes = vec![fix("A", "A.kt", 1, "a", "b"), fix("B", "B.kt", 2, "c", "d")];
        assert_eq!(select(&fixes, 1).map(|fix| fix.title.as_str()), Some("B"));
        assert_eq!(select(&fixes, 2), None);
    }

    #[test]
    fn summary_counts_files() {
        let fixes = vec![
            fix("A", "A.kt", 1, "a", "b"),
            fix("B", "A.kt", 2, "c", "d"),
            fix("C", "B.kt", 3, "e", "f"),
        ];
        assert_eq!(summary(&fixes), "3 quick fix(es) in 2 file(s)");
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 quick fix(es) in 0 file(s)");
        assert_eq!(reject(&[], "Any"), Vec::<Fix>::new());
        assert_eq!(select(&[], 0), None);
    }
}
