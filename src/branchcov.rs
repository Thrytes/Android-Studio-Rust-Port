//! Branch coverage markers for navigating uncovered branches.
//!
//! A marker names one source location and records which outcomes of a two-way
//! condition executed: `Main.kt:12 then=true else=false`. The navigation
//! action only needs the missing side, so the module keeps the location with
//! two flags and reports which outcome never ran.
//!
//! Locations are `path:line` with 1-based lines. The marker text is plain
//! space-separated tokens, so parsing is simple string work and can be tested
//! without a compiler or a coverage report.

/// Parse branch markers, one per line.
///
/// Each line is `location then=<bool> else=<bool>`, for example
/// `Main.kt:12 then=true else=false`. The two tokens may appear in either
/// order, and a missing side counts as not taken because there is no evidence
/// that it executed. Blank lines and lines with an unreadable flag are
/// skipped. The result is sorted by location so two reports can be diffed.
pub fn parse(text: &str) -> Vec<(String, bool, bool)> {
    let mut entries: Vec<(String, bool, bool)> = text.lines().filter_map(parse_line).collect();
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    entries
}

/// Parse one marker line; `None` when it carries no usable flag.
fn parse_line(line: &str) -> Option<(String, bool, bool)> {
    let mut tokens = line.split_whitespace();
    let location = tokens.next()?;

    let mut then_taken = false;
    let mut else_taken = false;
    let mut seen = false;
    for token in tokens {
        if let Some(value) = token.strip_prefix("then=") {
            then_taken = flag(value)?;
            seen = true;
        } else if let Some(value) = token.strip_prefix("else=") {
            else_taken = flag(value)?;
            seen = true;
        }
    }

    if !seen {
        return None;
    }
    Some((location.to_string(), then_taken, else_taken))
}

/// Read a marker flag; anything besides `true`/`false` makes the line unusable.
fn flag(value: &str) -> Option<bool> {
    match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Coverage state of one branch: `covered` both ways, `partial` one way,
/// `missed` neither way.
pub fn marker(entry: &(String, bool, bool)) -> &'static str {
    match (entry.1, entry.2) {
        (true, true) => "covered",
        (false, false) => "missed",
        _ => "partial",
    }
}

/// One line per outcome that never executed, sorted by location.
///
/// A branch with both sides missed contributes two lines.
pub fn uncovered(entries: &[(String, bool, bool)]) -> Vec<String> {
    let mut lines = Vec::new();
    for (location, then_taken, else_taken) in entries {
        if !then_taken {
            lines.push(format!("{location} then never executed"));
        }
        if !else_taken {
            lines.push(format!("{location} else never executed"));
        }
    }
    lines.sort();
    lines
}

/// One-line totals, for example
/// `3 branch(es): 1 covered, 1 partial, 1 missed`.
pub fn summary(entries: &[(String, bool, bool)]) -> String {
    let mut covered = 0;
    let mut partial = 0;
    let mut missed = 0;
    for entry in entries {
        match marker(entry) {
            "covered" => covered += 1,
            "partial" => partial += 1,
            _ => missed += 1,
        }
    }
    format!(
        "{} branch(es): {covered} covered, {partial} partial, {missed} missed",
        entries.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reads_both_sides_and_sorts_by_location() {
        let entries = parse("Util.kt:3 then=true else=true\nMain.kt:12 then=true else=false\n");

        assert_eq!(
            entries,
            vec![
                ("Main.kt:12".to_string(), true, false),
                ("Util.kt:3".to_string(), true, true),
            ]
        );
    }

    #[test]
    fn parse_accepts_either_token_order_and_defaults_missing_side() {
        let entries = parse("Main.kt:12 else=true then=false\nMain.kt:13 then=true\n");

        assert_eq!(
            entries,
            vec![
                ("Main.kt:12".to_string(), false, true),
                ("Main.kt:13".to_string(), true, false),
            ]
        );
    }

    #[test]
    fn marker_names_each_coverage_state() {
        assert_eq!(marker(&("A.kt:1".to_string(), true, true)), "covered");
        assert_eq!(marker(&("A.kt:1".to_string(), true, false)), "partial");
        assert_eq!(marker(&("A.kt:1".to_string(), false, true)), "partial");
        assert_eq!(marker(&("A.kt:1".to_string(), false, false)), "missed");
    }

    #[test]
    fn uncovered_reports_missing_then_outcome() {
        let entries = vec![("Main.kt:12".to_string(), false, true)];

        assert_eq!(uncovered(&entries), vec!["Main.kt:12 then never executed"]);
    }

    #[test]
    fn uncovered_reports_missing_else_outcome() {
        let entries = vec![("Main.kt:12".to_string(), true, false)];

        assert_eq!(uncovered(&entries), vec!["Main.kt:12 else never executed"]);
    }

    #[test]
    fn uncovered_reports_both_outcomes_when_missed() {
        let entries = vec![("Main.kt:12".to_string(), false, false)];

        assert_eq!(
            uncovered(&entries),
            vec![
                "Main.kt:12 else never executed",
                "Main.kt:12 then never executed",
            ]
        );
    }

    #[test]
    fn summary_counts_each_state() {
        let entries = vec![
            ("A.kt:1".to_string(), true, true),
            ("B.kt:2".to_string(), true, false),
            ("C.kt:3".to_string(), false, false),
        ];

        assert_eq!(
            summary(&entries),
            "3 branch(es): 1 covered, 1 partial, 1 missed"
        );
        assert_eq!(
            summary(&[]),
            "0 branch(es): 0 covered, 0 partial, 0 missed"
        );
    }

    #[test]
    fn empty_input_has_no_branches() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n\t\n").is_empty());
        assert!(uncovered(&[]).is_empty());
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let entries = parse(
            "Main.kt:12 then=maybe else=false\nno flags here\nMain.kt:13 then=true else=true\n",
        );

        assert_eq!(entries, vec![("Main.kt:13".to_string(), true, true)]);
    }
}
