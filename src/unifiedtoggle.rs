//! Toggle a diff between side-by-side and unified views.
//!
//! A side-by-side row pairs the old and new version of a line; unified output
//! flattens the same rows into `-`, `+` and context lines. This module is
//! deliberately standalone: it uses only `std`, so it can also be compiled as
//! its own crate root.

/// One diff row: the old side and the new side, each `(line number, text)`.
pub type Row = (Option<(usize, String)>, Option<(usize, String)>);

/// A side-by-side diff: each row holds the old and new line, if present.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SideBySide {
    pub rows: Vec<Row>,
}

/// Parse side-by-side text such as `12 old | 12 new` or `- | 13 inserted`.
pub fn parse(text: &str) -> SideBySide {
    let rows = text
        .lines()
        // Blank lines are separators, not rows.
        .filter(|line| !line.trim().is_empty())
        .filter_map(parse_row)
        .collect();
    SideBySide { rows }
}

/// Split one `left | right` row; a row without the separator is dropped.
fn parse_row(line: &str) -> Option<Row> {
    // Split once so text on the right may itself contain " | ".
    let (left, right) = line.split_once(" | ")?;
    Some((parse_side(left), parse_side(right)))
}

/// Parse `12 text`, or `-` for an absent side.
fn parse_side(part: &str) -> Option<(usize, String)> {
    let part = part.trim_start();
    if part.trim_end() == "-" {
        return None;
    }
    // Only the first space separates the number from the text; later spaces
    // (indentation, for example) belong to the text.
    match part.split_once(' ') {
        Some((number, text)) => number.parse().ok().map(|line| (line, text.to_string())),
        None => part
            .trim_end()
            .parse()
            .ok()
            .map(|line| (line, String::new())),
    }
}

/// Flatten side-by-side rows into unified `-`, `+` and context lines.
pub fn to_unified(side: &SideBySide) -> Vec<String> {
    let mut unified = Vec::new();
    for (left, right) in &side.rows {
        match (left, right) {
            // Equal text on both sides is unchanged context.
            (Some((_, old)), Some((_, new))) if old == new => {
                unified.push(format!("  {old}"));
            }
            // A changed row becomes a removal followed by an addition.
            (Some((_, old)), Some((_, new))) => {
                unified.push(format!("- {old}"));
                unified.push(format!("+ {new}"));
            }
            (Some((_, old)), None) => unified.push(format!("- {old}")),
            (None, Some((_, new))) => unified.push(format!("+ {new}")),
            // Nothing on either side means there is nothing to show.
            (None, None) => {}
        }
    }
    unified
}

/// Build a hunk header such as `@@ -1,3 +1,4 @@`.
///
/// Unified lines carry no line numbers, so the hunk starts at line 1 and each
/// side's count is simply how many lines of that side it contains. Context
/// lines belong to both sides.
pub fn hunk_header(unified: &[String]) -> String {
    let mut old_count = 0;
    let mut new_count = 0;
    for line in unified {
        match line.chars().next() {
            Some('-') => old_count += 1,
            Some('+') => new_count += 1,
            // Context, and any unprefixed line, appears on both sides.
            _ => {
                old_count += 1;
                new_count += 1;
            }
        }
    }
    format!("@@ -1,{old_count} +1,{new_count} @@")
}

/// Render the diff as unified lines, or as `L12 old | R12 new` rows.
pub fn toggle(side: &SideBySide, unified: bool) -> Vec<String> {
    if unified {
        to_unified(side)
    } else {
        side.rows.iter().map(format_row).collect()
    }
}

/// One unified line that keeps the numbers of both sides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedLine {
    /// `' '` for context, `'-'` for a removal, `'+'` for an addition.
    pub kind: char,
    pub text: String,
    /// Old-side line number; None for an addition.
    pub old: Option<usize>,
    /// New-side line number; None for a removal.
    pub new: Option<usize>,
}

impl UnifiedLine {
    /// `- old text` style line, ready for the window.
    pub fn render(&self) -> String {
        format!("{} {}", self.kind, self.text)
    }
}

/// Flatten rows into numbered unified lines.
///
/// Unlike [`to_unified`], each line keeps the row's line numbers, so the
/// hunk header can point at the real position instead of line 1.
pub fn unified_lines(side: &SideBySide) -> Vec<UnifiedLine> {
    let mut unified = Vec::new();
    for (left, right) in &side.rows {
        match (left, right) {
            (Some((old, old_text)), Some((new, new_text))) if old_text == new_text => {
                unified.push(UnifiedLine {
                    kind: ' ',
                    text: old_text.clone(),
                    old: Some(*old),
                    new: Some(*new),
                });
            }
            (Some((old, old_text)), Some((new, new_text))) => {
                unified.push(UnifiedLine {
                    kind: '-',
                    text: old_text.clone(),
                    old: Some(*old),
                    new: None,
                });
                unified.push(UnifiedLine {
                    kind: '+',
                    text: new_text.clone(),
                    old: None,
                    new: Some(*new),
                });
            }
            (Some((old, old_text)), None) => unified.push(UnifiedLine {
                kind: '-',
                text: old_text.clone(),
                old: Some(*old),
                new: None,
            }),
            (None, Some((new, new_text))) => unified.push(UnifiedLine {
                kind: '+',
                text: new_text.clone(),
                old: None,
                new: Some(*new),
            }),
            (None, None) => {}
        }
    }
    unified
}

/// Hunk header from numbered lines: `@@ -10,3 +10,4 @@`.
///
/// Starts come from the first number of each side; a side with no lines uses
/// the line before the hunk, which is git's convention for a zero-length
/// range (`@@ -4,0 +5,1 @@` for an insertion at line 5).
pub fn numbered_header(lines: &[UnifiedLine]) -> String {
    if lines.is_empty() {
        return "@@ -1,0 +1,0 @@".to_string();
    }
    let old: Vec<usize> = lines.iter().filter_map(|line| line.old).collect();
    let new: Vec<usize> = lines.iter().filter_map(|line| line.new).collect();
    let old_start = match old.first() {
        Some(first) => *first,
        None => new.first().copied().unwrap_or(1).saturating_sub(1),
    };
    let new_start = match new.first() {
        Some(first) => *first,
        None => old.first().copied().unwrap_or(1).saturating_sub(1),
    };
    format!(
        "@@ -{old_start},{} +{new_start},{} @@",
        old.len(),
        new.len()
    )
}

/// Format one row as `L12 old | R12 new`, with `-` for an absent side.
fn format_row(row: &Row) -> String {
    format!(
        "{} | {}",
        format_line("L", &row.0),
        format_line("R", &row.1)
    )
}

/// Format one side of a row, prefixing the line number with `L` or `R`.
fn format_line(prefix: &str, line: &Option<(usize, String)>) -> String {
    match line {
        Some((number, text)) => format!("{prefix}{number} {text}"),
        None => "-".to_string(),
    }
}

/// Summarize the unified view, e.g. `3 row(s): 1 removed, 1 added, 1 context`.
pub fn summary(side: &SideBySide) -> String {
    let unified = to_unified(side);
    // Count unified lines rather than source rows, so a changed pair counts as
    // one removal plus one addition - exactly what the unified view shows.
    let removed = unified.iter().filter(|line| line.starts_with('-')).count();
    let added = unified.iter().filter(|line| line.starts_with('+')).count();
    let context = unified.len() - removed - added;
    format!(
        "{} row(s): {removed} removed, {added} added, {context} context",
        unified.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(number: usize, text: &str) -> Option<(usize, String)> {
        Some((number, text.to_string()))
    }

    /// Rows used by several tests: context, change, removal, addition.
    fn sample() -> SideBySide {
        SideBySide {
            rows: vec![
                (line(1, "keep"), line(1, "keep")),
                (line(2, "old"), line(2, "new")),
                (line(3, "gone"), None),
                (None, line(3, "added")),
            ],
        }
    }

    #[test]
    fn parses_a_pair() {
        let side = parse("12 old | 12 new\n13 same | 13 same");
        assert_eq!(side.rows.len(), 2);
        assert_eq!(side.rows[0], (line(12, "old"), line(12, "new")));
        assert_eq!(side.rows[1], (line(13, "same"), line(13, "same")));
    }

    #[test]
    fn parses_an_absent_side() {
        let side = parse("- | 13 inserted\n14 removed | -");
        assert_eq!(side.rows[0], (None, line(13, "inserted")));
        assert_eq!(side.rows[1], (line(14, "removed"), None));
    }

    #[test]
    fn flattens_to_unified() {
        assert_eq!(
            to_unified(&sample()),
            vec!["  keep", "- old", "+ new", "- gone", "+ added"]
        );
    }

    #[test]
    fn builds_a_hunk_header() {
        assert_eq!(hunk_header(&to_unified(&sample())), "@@ -1,3 +1,3 @@");
        // A pure insertion has no old lines at all.
        assert_eq!(hunk_header(&["+ added".to_string()]), "@@ -1,0 +1,1 @@");
    }

    #[test]
    fn toggles_both_views() {
        let side = sample();
        assert_eq!(toggle(&side, true), to_unified(&side));
        assert_eq!(
            toggle(&side, false),
            vec![
                "L1 keep | R1 keep",
                "L2 old | R2 new",
                "L3 gone | -",
                "- | R3 added"
            ]
        );
    }

    #[test]
    fn summarizes_unified_lines() {
        let side = SideBySide {
            rows: vec![
                (line(1, "same"), line(1, "same")),
                (line(2, "old"), line(2, "new")),
            ],
        };
        assert_eq!(summary(&side), "3 row(s): 1 removed, 1 added, 1 context");
    }

    #[test]
    fn handles_empty_input() {
        let side = parse("");
        assert!(side.rows.is_empty());
        assert!(to_unified(&side).is_empty());
        assert!(toggle(&side, false).is_empty());
        assert_eq!(summary(&side), "0 row(s): 0 removed, 0 added, 0 context");
        assert_eq!(hunk_header(&[]), "@@ -1,0 +1,0 @@");
    }

    #[test]
    fn unified_lines_keep_both_numbers() {
        let lines = unified_lines(&sample());
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0].kind, ' ');
        assert_eq!((lines[0].old, lines[0].new), (Some(1), Some(1)));
        assert_eq!(lines[1].kind, '-');
        assert_eq!((lines[1].old, lines[1].new), (Some(2), None));
        assert_eq!(lines[2].kind, '+');
        assert_eq!((lines[2].old, lines[2].new), (None, Some(2)));
        assert_eq!(lines[4].render(), "+ added");
    }

    #[test]
    fn numbered_header_points_at_the_real_lines() {
        let side = parse("10 keep | 10 keep\n11 old | 11 new\n12 gone | -");
        assert_eq!(numbered_header(&unified_lines(&side)), "@@ -10,3 +10,2 @@");
    }

    #[test]
    fn numbered_header_pure_insertion_uses_the_line_before() {
        let side = parse("- | 5 inserted");
        assert_eq!(numbered_header(&unified_lines(&side)), "@@ -4,0 +5,1 @@");
    }

    #[test]
    fn numbered_header_empty() {
        assert_eq!(numbered_header(&[]), "@@ -1,0 +1,0 @@");
    }
}
