//! Collapse unchanged context in a diff view.
//!
//! Long stretches of context bury the change a reader is looking for, so a
//! run longer than `2 * context + 1` becomes one fold row. The fold row carries
//! the hidden count in its text: `expand` receives no original index, and
//! `summary` must count hidden lines without re-running the collapse.

/// One rendered diff row.
///
/// `kind` is `"context"`, `"added"`, `"removed"` or `"fold"`. A fold row's text
/// is `... <n> unchanged lines ...`, where `n` is the number of hidden rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub kind: String,
    pub text: String,
}

/// Collapse every context run longer than `2 * context + 1`.
///
/// `context` rows stay next to each change, so a middle run keeps both ends.
/// A run touching a file edge has a change on one side only, so it keeps
/// context just there and folds the rest toward the edge.
pub fn collapse(rows: &[Row], context: usize) -> Vec<Row> {
    collapse_with(rows, context, None)
}

/// Collapse like [`collapse`], but leave the context next to `focus` whole.
///
/// `focus` is a row index in `rows`. The run directly before or after it is
/// what the reader is looking at, so it stays expanded while the other long
/// runs fold.
pub fn collapse_around(rows: &[Row], context: usize, focus: usize) -> Vec<Row> {
    collapse_with(rows, context, Some(focus))
}

fn collapse_with(rows: &[Row], context: usize, focus: Option<usize>) -> Vec<Row> {
    let mut out = Vec::with_capacity(rows.len());
    let mut index = 0;
    while index < rows.len() {
        if rows[index].kind != "context" {
            out.push(rows[index].clone());
            index += 1;
            continue;
        }
        let start = index;
        while index < rows.len() && rows[index].kind == "context" {
            index += 1;
        }
        let run = &rows[start..index];
        // The focused change is right below or above this run.
        let touches_focus = match focus {
            Some(focus) => start == focus + 1 || index == focus,
            None => false,
        };
        // A short run reads faster in full than as a fold plus kept context.
        if touches_focus || run.len() <= 2 * context + 1 {
            out.extend_from_slice(run);
            continue;
        }
        // No change above the first edge or below the last, so context is only
        // needed on the side that faces one. A run spanning the whole file has
        // no change at all and keeps both file ends instead.
        let at_start = start == 0;
        let at_end = index == rows.len();
        let front = if at_start && !at_end { 0 } else { context };
        let back = if at_end && !at_start { 0 } else { context };
        let hidden = run.len() - front - back;
        out.extend_from_slice(&run[..front]);
        out.push(fold(hidden));
        out.extend_from_slice(&run[front + hidden..]);
    }
    out
}

/// Replace the fold row at `fold_index` with the rows it hid.
///
/// `all` is the uncollapsed list. Every row before the fold consumes one
/// original row, except a fold, which consumes the count in its text; that
/// running offset locates the hidden slice. A non-fold index comes back as a
/// plain copy so callers do not have to guard the click target.
pub fn expand(rows: &[Row], fold_index: usize, all: &[Row]) -> Vec<Row> {
    let fold_row = match rows.get(fold_index) {
        Some(row) if row.kind == "fold" => row,
        _ => return rows.to_vec(),
    };
    let offset: usize = rows[..fold_index].iter().map(consumed).sum();
    let start = offset.min(all.len());
    let end = (offset + hidden_count(&fold_row.text)).min(all.len());
    let mut out = Vec::with_capacity(rows.len() - 1 + (end - start));
    out.extend_from_slice(&rows[..fold_index]);
    out.extend_from_slice(&all[start..end]);
    out.extend_from_slice(&rows[fold_index + 1..]);
    out
}

/// Start and length of each context run, in row order.
pub fn unchanged_runs(rows: &[Row]) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut index = 0;
    while index < rows.len() {
        if rows[index].kind != "context" {
            index += 1;
            continue;
        }
        let start = index;
        while index < rows.len() && rows[index].kind == "context" {
            index += 1;
        }
        runs.push((start, index - start));
    }
    runs
}

/// Indices of the fold rows, in row order - the clickable rows of the view.
pub fn fold_indices(rows: &[Row]) -> Vec<usize> {
    rows.iter()
        .enumerate()
        .filter(|(_, row)| row.kind == "fold")
        .map(|(index, _)| index)
        .collect()
}

/// Indices of the changed rows (`added` or `removed`), in row order.
pub fn change_indices(rows: &[Row]) -> Vec<usize> {
    rows.iter()
        .enumerate()
        .filter(|(_, row)| row.kind == "added" || row.kind == "removed")
        .map(|(index, _)| index)
        .collect()
}

/// One-line count of rows, folds and hidden lines.
pub fn summary(rows: &[Row]) -> String {
    let folds = rows.iter().filter(|row| row.kind == "fold").count();
    let hidden: usize = rows
        .iter()
        .filter(|row| row.kind == "fold")
        .map(|row| hidden_count(&row.text))
        .sum();
    format!(
        "{} row(s), {} fold(s), {} hidden line(s)",
        rows.len(),
        folds,
        hidden
    )
}

fn fold(hidden: usize) -> Row {
    Row {
        kind: "fold".to_string(),
        text: format!("... {hidden} unchanged lines ..."),
    }
}

/// Hidden count encoded in a fold row's text.
///
/// The first number wins, so the documented `... <n> unchanged lines ...`
/// shape parses; malformed text degrades to zero instead of panicking.
fn hidden_count(text: &str) -> usize {
    text.split_whitespace()
        .find_map(|token| token.parse::<usize>().ok())
        .unwrap_or(0)
}

/// Original rows a collapsed row stands for.
fn consumed(row: &Row) -> usize {
    if row.kind == "fold" {
        hidden_count(&row.text)
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: &str, text: &str) -> Row {
        Row {
            kind: kind.to_string(),
            text: text.to_string(),
        }
    }

    fn context(lines: &[&str]) -> Vec<Row> {
        lines.iter().map(|line| row("context", line)).collect()
    }

    fn kinds(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| row.kind.as_str()).collect()
    }

    #[test]
    fn collapse_one_long_run() {
        let mut rows = vec![row("added", "change")];
        rows.extend(context(&[
            "c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8", "c9", "c10",
        ]));
        rows.push(row("added", "next"));

        let collapsed = collapse(&rows, 2);

        assert_eq!(
            kinds(&collapsed),
            vec![
                "added", "context", "context", "fold", "context", "context", "added"
            ]
        );
        assert_eq!(collapsed[3].text, "... 6 unchanged lines ...");
    }

    #[test]
    fn collapse_keeps_context_around_change() {
        let mut rows = vec![row("removed", "before")];
        rows.extend(context(&[
            "c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8", "c9", "c10",
        ]));
        rows.push(row("added", "after"));

        let collapsed = collapse(&rows, 2);

        // Two lines hug the change on each side; the middle is folded.
        let texts: Vec<&str> = collapsed.iter().map(|row| row.text.as_str()).collect();
        assert_eq!(
            texts,
            vec![
                "before",
                "c1",
                "c2",
                "... 6 unchanged lines ...",
                "c9",
                "c10",
                "after"
            ]
        );
    }

    #[test]
    fn collapse_short_run_untouched() {
        let mut rows = vec![row("added", "a")];
        rows.extend(context(&["c1", "c2", "c3", "c4", "c5"]));
        rows.push(row("removed", "b"));

        // 5 is exactly 2 * 2 + 1, the largest run that stays whole.
        assert_eq!(collapse(&rows, 2), rows);
    }

    #[test]
    fn collapse_start_and_end() {
        let mut rows = context(&["s1", "s2", "s3", "s4", "s5", "s6", "s7", "s8"]);
        rows.push(row("added", "change"));
        rows.extend(context(&["e1", "e2", "e3", "e4", "e5", "e6", "e7", "e8"]));

        let collapsed = collapse(&rows, 2);

        assert_eq!(
            kinds(&collapsed),
            vec![
                "fold", "context", "context", "added", "context", "context", "fold"
            ]
        );
        // The leading fold drops toward the file start, the trailing one toward
        // the file end; context stays beside the change.
        assert_eq!(collapsed[0].text, "... 6 unchanged lines ...");
        assert_eq!(collapsed[1].text, "s7");
        assert_eq!(collapsed[2].text, "s8");
        assert_eq!(collapsed[4].text, "e1");
        assert_eq!(collapsed[5].text, "e2");
        assert_eq!(collapsed[6].text, "... 6 unchanged lines ...");
    }

    #[test]
    fn collapse_all_context_keeps_both_ends() {
        let rows = context(&["1", "2", "3", "4", "5", "6", "7", "8"]);

        let collapsed = collapse(&rows, 2);

        assert_eq!(
            kinds(&collapsed),
            vec!["context", "context", "fold", "context", "context"]
        );
        assert_eq!(collapsed[2].text, "... 4 unchanged lines ...");
    }

    #[test]
    fn expand_one_fold() {
        let mut rows = vec![row("added", "a")];
        rows.extend(context(&["c1", "c2", "c3", "c4", "c5", "c6"]));
        rows.push(row("removed", "b"));

        let collapsed = collapse(&rows, 1);
        assert_eq!(
            kinds(&collapsed),
            vec!["added", "context", "fold", "context", "removed"]
        );
        assert_eq!(expand(&collapsed, 0, &rows), collapsed);

        let expanded = expand(&collapsed, 2, &rows);
        assert_eq!(expanded, rows);
    }

    #[test]
    fn expand_leaves_other_folds_alone() {
        let mut rows = vec![row("added", "a")];
        rows.extend(context(&["c1", "c2", "c3", "c4", "c5", "c6"]));
        rows.push(row("added", "b"));
        rows.extend(context(&["d1", "d2", "d3", "d4", "d5", "d6"]));
        rows.push(row("added", "c"));

        let collapsed = collapse(&rows, 1);
        // [a, c1, fold, c6, b, d1, fold, d6, c]
        let second_fold = collapsed
            .iter()
            .enumerate()
            .filter(|(_, row)| row.kind == "fold")
            .map(|(index, _)| index)
            .nth(1)
            .unwrap();

        let expanded = expand(&collapsed, second_fold, &rows);

        assert_eq!(expanded.iter().filter(|row| row.kind == "fold").count(), 1);
        assert_eq!(expanded[2].kind, "fold");
        assert_eq!(expanded[expanded.len() - 2].text, "d6");
        // The remaining fold still opens to the original list.
        let fully = expand(&expanded, 2, &rows);
        assert_eq!(fully, rows);
    }

    #[test]
    fn unchanged_runs_are_start_and_length() {
        let rows = vec![
            row("context", "a"),
            row("context", "b"),
            row("added", "x"),
            row("context", "c"),
            row("context", "d"),
            row("context", "e"),
            row("removed", "y"),
            row("fold", "... 4 unchanged lines ..."),
            row("context", "f"),
        ];

        assert_eq!(unchanged_runs(&rows), vec![(0, 2), (3, 3), (8, 1)]);
    }

    #[test]
    fn summary_counts_rows_folds_and_hidden() {
        let rows = vec![
            row("context", "a"),
            row("fold", "... 30 unchanged lines ..."),
            row("added", "x"),
            row("fold", "... 10 unchanged lines ..."),
            row("context", "b"),
            row("context", "c"),
            row("removed", "y"),
            row("context", "d"),
            row("context", "e"),
            row("context", "f"),
        ];

        assert_eq!(summary(&rows), "10 row(s), 2 fold(s), 40 hidden line(s)");
    }

    #[test]
    fn empty_inputs_stay_empty() {
        assert!(collapse(&[], 3).is_empty());
        assert!(unchanged_runs(&[]).is_empty());
        assert_eq!(summary(&[]), "0 row(s), 0 fold(s), 0 hidden line(s)");
        assert!(expand(&[], 0, &[]).is_empty());
    }

    /// added a, 10 context, added b, 10 context, added c.
    fn three_changes() -> Vec<Row> {
        let mut rows = vec![row("added", "a")];
        rows.extend(context(&[
            "c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8", "c9", "c10",
        ]));
        rows.push(row("added", "b"));
        rows.extend(context(&[
            "d1", "d2", "d3", "d4", "d5", "d6", "d7", "d8", "d9", "d10",
        ]));
        rows.push(row("added", "c"));
        rows
    }

    #[test]
    fn collapse_around_keeps_the_focused_run() {
        let rows = three_changes();
        // Focus is the first change: the run right below it stays whole.
        let collapsed = collapse_around(&rows, 2, 0);
        assert_eq!(
            kinds(&collapsed),
            vec![
                "added", "context", "context", "context", "context", "context",
                "context", "context", "context", "context", "context", "added",
                "context", "context", "fold", "context", "context", "added"
            ]
        );
        // The second run still folds to its context plus one fold.
        assert_eq!(collapsed[14].text, "... 6 unchanged lines ...");
    }

    #[test]
    fn collapse_around_matches_collapse_when_focus_is_far() {
        let mut rows = vec![row("added", "first")];
        rows.push(row("context", "short"));
        rows.push(row("added", "focus"));
        rows.extend(context(&[
            "e1", "e2", "e3", "e4", "e5", "e6", "e7", "e8", "e9", "e10",
        ]));
        rows.push(row("removed", "last"));

        // The long run is adjacent to "last", not to "first".
        let focused = collapse_around(&rows, 2, 0);
        assert_eq!(focused, collapse(&rows, 2));
    }

    #[test]
    fn fold_and_change_indices() {
        let rows = vec![
            row("context", "a"),
            row("fold", "... 4 unchanged lines ..."),
            row("added", "x"),
            row("context", "b"),
            row("fold", "... 2 unchanged lines ..."),
            row("removed", "y"),
        ];
        assert_eq!(fold_indices(&rows), vec![1, 4]);
        assert_eq!(change_indices(&rows), vec![2, 5]);
        assert!(fold_indices(&[]).is_empty());
        assert!(change_indices(&[]).is_empty());
    }
}
