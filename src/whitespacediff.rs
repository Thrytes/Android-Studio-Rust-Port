//! Whitespace-aware filtering for the diff view.
//!
//! Reviewers ask two different questions of a hunk: did the code change, and
//! did only the indentation change? `classify` labels unified-diff lines and
//! the helpers here compare lines with runs of spaces and tabs collapsed, so a
//! re-indented hunk can be hidden or highlighted on demand.

/// Label one unified-diff line as `"added"`, `"removed"` or `"context"`.
///
/// File headers (`+++`/`---`) also start with a marker, but they describe the
/// file rather than a change, so they are context.
pub fn classify(line: &str) -> &'static str {
    if line.starts_with("+++") || line.starts_with("---") {
        return "context";
    }
    match line.chars().next() {
        Some('+') => "added",
        Some('-') => "removed",
        _ => "context",
    }
}

/// Collapse runs of spaces and tabs to one space and trim the ends.
pub fn normalize_whitespace(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_run = false;
    for ch in line.chars() {
        if ch == ' ' || ch == '\t' {
            // One space per run: indentation width stops mattering.
            if !in_run {
                out.push(' ');
                in_run = true;
            }
        } else {
            out.push(ch);
            in_run = false;
        }
    }
    out.trim_matches(|ch| ch == ' ' || ch == '\t').to_string()
}

/// Whether two lines differ only in spacing.
pub fn is_whitespace_only(old: &str, new: &str) -> bool {
    normalize_whitespace(old) == normalize_whitespace(new)
}

/// Drop whitespace-only changes from a unified diff unless `show` is set.
///
/// Headers stay: they are context and never carry a whitespace-only edit.
pub fn filter_whitespace(diff: &[String], show: bool) -> Vec<String> {
    if show {
        return diff.to_vec();
    }
    let marks = whitespace_marks(diff);
    diff.iter()
        .zip(marks)
        .filter_map(|(line, marked)| if marked { None } else { Some(line.clone()) })
        .collect()
}

/// Make invisible characters visible: spaces as `·`, tabs as `→`.
pub fn mark_whitespace(line: &str) -> String {
    line.chars()
        .map(|ch| match ch {
            ' ' => '·',
            '\t' => '→',
            other => other,
        })
        .collect()
}

/// The diff as the view shows it: whitespace-only changes are dropped unless
/// `show` is set, and invisible characters are marked when `mark` is set.
///
/// This is the two independent switches of the diff toolbar: "ignore
/// whitespace" filters, "show whitespace" annotates.
pub fn render(diff: &[String], show: bool, mark: bool) -> Vec<String> {
    filter_whitespace(diff, show)
        .into_iter()
        .map(|line| if mark { mark_whitespace(&line) } else { line })
        .collect()
}

/// One-line count of change lines, split into whitespace-only and real edits.
pub fn summary(diff: &[String]) -> String {
    let marks = whitespace_marks(diff);
    let changes = diff
        .iter()
        .filter(|line| classify(line) != "context")
        .count();
    let whitespace = marks.iter().filter(|marked| **marked).count();
    format!(
        "{} change(s): {} whitespace-only, {} real",
        changes,
        whitespace,
        changes - whitespace
    )
}

/// Mark every change line that belongs to a whitespace-only edit.
///
/// A removed line pairs with a matching added line up to three lines later;
/// an added line left over still counts when it matches the nearest removed
/// line before it.
fn whitespace_marks(diff: &[String]) -> Vec<bool> {
    let mut marks = vec![false; diff.len()];
    for (index, line) in diff.iter().enumerate() {
        if classify(line) != "removed" {
            continue;
        }
        if let Some(added) = matching_added(diff, index) {
            marks[index] = true;
            marks[added] = true;
        }
    }
    for (index, line) in diff.iter().enumerate() {
        if classify(line) != "added" || marks[index] {
            continue;
        }
        if let Some(removed) = preceding_removed(diff, index) {
            if same_content(&diff[removed], line) {
                marks[index] = true;
            }
        }
    }
    marks
}

/// The first added line within three lines that only reshapes `removed`.
fn matching_added(diff: &[String], removed: usize) -> Option<usize> {
    // Exclusive end: the next three lines are removed+1, +2 and +3.
    let end = (removed + 4).min(diff.len());
    (removed + 1..end).find(|&index| {
        classify(&diff[index]) == "added" && same_content(&diff[removed], &diff[index])
    })
}

/// Whether two diff lines match once their `-`/`+` markers are removed.
///
/// The markers always differ, so comparing raw lines would never find a pair.
fn same_content(old: &str, new: &str) -> bool {
    is_whitespace_only(content(old), content(new))
}

/// The line text without its unified-diff marker.
fn content(line: &str) -> &str {
    match classify(line) {
        "added" | "removed" => &line[1..],
        _ => line,
    }
}

/// Nearest removed line before `added`, however far back it sits.
fn preceding_removed(diff: &[String], added: usize) -> Option<usize> {
    (0..added)
        .rev()
        .find(|&index| classify(&diff[index]) == "removed")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn classify_marks_change_lines() {
        assert_eq!(classify("+added"), "added");
        assert_eq!(classify("-removed"), "removed");
        assert_eq!(classify(" context"), "context");
        assert_eq!(classify(""), "context");
    }

    #[test]
    fn classify_treats_file_headers_as_context() {
        assert_eq!(classify("--- a/src/main.rs"), "context");
        assert_eq!(classify("+++ b/src/main.rs"), "context");
    }

    #[test]
    fn normalize_collapses_space_and_tab_runs() {
        assert_eq!(normalize_whitespace("  a\t\t b  "), "a b");
        assert_eq!(normalize_whitespace("\t \t"), "");
        assert_eq!(normalize_whitespace("plain"), "plain");
    }

    #[test]
    fn whitespace_only_compares_normalized_text() {
        assert!(is_whitespace_only("let  x\t= 1;", "let x = 1;"));
        assert!(!is_whitespace_only("let x = 1;", "let y = 1;"));
    }

    #[test]
    fn filter_drops_whitespace_only_pair() {
        let diff = lines(&["-let  x = 1;", "+let x = 1;"]);
        assert!(filter_whitespace(&diff, false).is_empty());
    }

    #[test]
    fn filter_keeps_real_change() {
        let diff = lines(&["-old name", "+new name"]);
        assert_eq!(filter_whitespace(&diff, false), diff);
    }

    #[test]
    fn filter_show_keeps_every_line() {
        let diff = lines(&["--- a/x", "+++ b/x", "-a", "+a "]);
        assert_eq!(filter_whitespace(&diff, true), diff);
    }

    #[test]
    fn filter_keeps_headers_when_hiding_whitespace() {
        let diff = lines(&["--- a/x", "+++ b/x", "-a", "+a "]);
        assert_eq!(
            filter_whitespace(&diff, false),
            lines(&["--- a/x", "+++ b/x"])
        );
    }

    #[test]
    fn mark_whitespace_reveals_spaces_and_tabs() {
        assert_eq!(mark_whitespace("a b\tc"), "a·b→c");
    }

    #[test]
    fn summary_counts_whitespace_and_real_changes() {
        let diff = lines(&["-a", "+a ", "+new"]);
        assert_eq!(summary(&diff), "3 change(s): 2 whitespace-only, 1 real");
    }

    #[test]
    fn empty_diff_has_no_changes() {
        assert!(filter_whitespace(&[], false).is_empty());
        assert_eq!(summary(&[]), "0 change(s): 0 whitespace-only, 0 real");
    }

    #[test]
    fn render_combines_the_filter_and_the_marks() {
        let diff = lines(&["-a", "+a ", "-b", "+c"]);
        // Ignore whitespace, no marks: only the real edit survives.
        assert_eq!(render(&diff, false, false), lines(&["-b", "+c"]));
        // Ignore whitespace and mark the rest.
        assert_eq!(render(&diff, false, true), lines(&["-b", "+c"]));
        // Show everything, marking invisible characters.
        assert_eq!(
            render(&diff, true, true),
            lines(&["-a", "+a·", "-b", "+c"])
        );
        // Show everything unchanged.
        assert_eq!(render(&diff, true, false), diff);
        assert!(render(&[], false, true).is_empty());
    }
}
