//! Live table updates for an open table view.
//!
//! A table view keeps the rows it already shows while new rows are committed
//! elsewhere. When the view is live each poll appends the committed rows it has
//! not seen yet; when it is paused the view stays frozen and the pending rows
//! are only counted. `last_seen` is the newest committed row id shown, so a
//! repeated or reordered batch never appends the same row twice.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// An open table view and its live-update state.
pub struct TableView {
    /// Table name, used by [`summary`].
    pub table: String,
    /// Rows currently shown, oldest first.
    pub rows: Vec<String>,
    /// Whether newly committed rows are appended automatically.
    pub live: bool,
    /// Newest committed row id already shown.
    pub last_seen: u64,
}

/// Open `table` with `rows` already shown and live updates on.
pub fn new(table: &str, rows: Vec<String>, last_seen: u64) -> TableView {
    TableView {
        table: table.to_string(),
        rows,
        live: true,
        last_seen,
    }
}

/// Flip between live and paused, returning the updated view.
pub fn toggle(view: &TableView) -> TableView {
    let mut next = copy(view);
    next.live = !next.live;
    next
}

/// Append committed rows newer than `last_seen` when the view is live.
///
/// `committed` may arrive out of order and may repeat rows already shown, so
/// the fresh entries are filtered by id and sorted before being appended. A
/// paused view is returned unchanged.
pub fn poll(view: &TableView, committed: &[(u64, String)]) -> TableView {
    if !view.live {
        return copy(view);
    }
    let mut fresh: Vec<&(u64, String)> = committed
        .iter()
        .filter(|(id, _)| *id > view.last_seen)
        .collect();
    fresh.sort_by_key(|entry| entry.0);
    // One row per id: a poll can repeat a row (reconnect, retried query), and
    // appending it twice would corrupt the view.
    fresh.dedup_by(|a, b| a.0 == b.0);
    let mut next = copy(view);
    for (id, row) in fresh {
        next.rows.push(row.clone());
        next.last_seen = next.last_seen.max(*id);
    }
    next
}

/// Committed rows newer than `last_seen`, i.e. what a paused view holds back.
///
/// Counts distinct row ids, so a repeated committed row is one pending row.
pub fn paused_rows(view: &TableView, committed: &[(u64, String)]) -> usize {
    let mut ids: Vec<u64> = committed
        .iter()
        .filter(|(id, _)| *id > view.last_seen)
        .map(|(id, _)| *id)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids.len()
}

/// Turn live updates back on and append the backlog in one step.
pub fn resume(view: &TableView, committed: &[(u64, String)]) -> TableView {
    let mut resumed = copy(view);
    resumed.live = true;
    poll(&resumed, committed)
}

/// Poll, then keep at most `max_rows` newest rows (`0` keeps everything).
///
/// A long-lived view must not grow with every commit; dropping the oldest rows
/// keeps `last_seen` (and therefore the "never append twice" rule) intact.
pub fn poll_bounded(
    view: &TableView,
    committed: &[(u64, String)],
    max_rows: usize,
) -> TableView {
    let mut next = poll(view, committed);
    if max_rows > 0 && next.rows.len() > max_rows {
        let excess = next.rows.len() - max_rows;
        next.rows.drain(..excess);
    }
    next
}

/// Parse polled rows written as `id|row` lines.
///
/// Lines without a numeric id are skipped, so a header or a note from the
/// database console does not become a row.
pub fn parse_committed(text: &str) -> Vec<(u64, String)> {
    text.lines()
        .filter_map(|line| {
            let (id, row) = line.split_once('|')?;
            Some((id.trim().parse().ok()?, row.to_string()))
        })
        .collect()
}

/// One-line status for the table header, e.g. `users: 120 row(s), live (last id 340)`.
pub fn summary(view: &TableView) -> String {
    let state = if view.live {
        format!("live (last id {})", view.last_seen)
    } else {
        "paused".to_string()
    };
    format!("{}: {} row(s), {}", view.table, view.rows.len(), state)
}

/// The last `limit` rows, oldest first.
///
/// `limit` is a viewport cap, so a larger value is clamped to the row count and
/// zero yields an empty result.
pub fn visible_rows<'a>(view: &'a TableView, limit: usize) -> Vec<&'a str> {
    let start = view.rows.len().saturating_sub(limit);
    view.rows[start..].iter().map(String::as_str).collect()
}

/// Copy of `view` with the same rows and state.
fn copy(view: &TableView) -> TableView {
    TableView {
        table: view.table.clone(),
        rows: view.rows.clone(),
        live: view.live,
        last_seen: view.last_seen,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    fn committed(entries: &[(u64, &str)]) -> Vec<(u64, String)> {
        entries
            .iter()
            .map(|(id, row)| (*id, row.to_string()))
            .collect()
    }

    #[test]
    fn new_starts_live() {
        let view = new("users", rows(&["a"]), 7);
        assert_eq!(view.table, "users");
        assert_eq!(view.rows, rows(&["a"]));
        assert!(view.live);
        assert_eq!(view.last_seen, 7);
    }

    #[test]
    fn toggle_flips_off_and_back_on() {
        let view = new("users", rows(&["a"]), 1);
        let paused = toggle(&view);
        assert!(!paused.live);
        // Toggling is pure: the original view keeps its state.
        assert!(view.live);
        let resumed = toggle(&paused);
        assert!(resumed.live);
    }

    #[test]
    fn poll_appends_newer_rows_in_id_order() {
        let view = new("users", rows(&["a"]), 1);
        // Committed out of order; id 1 is already shown and must not repeat.
        let next = poll(&view, &committed(&[(3, "c"), (2, "b"), (1, "a")]));
        assert_eq!(next.rows, rows(&["a", "b", "c"]));
        assert_eq!(next.last_seen, 3);
    }

    #[test]
    fn poll_ignores_older_ids() {
        let view = new("users", rows(&["a", "b"]), 5);
        let next = poll(&view, &committed(&[(4, "old"), (5, "same")]));
        assert_eq!(next.rows, rows(&["a", "b"]));
        assert_eq!(next.last_seen, 5);
    }

    #[test]
    fn poll_leaves_a_paused_view_unchanged() {
        let view = toggle(&new("users", rows(&["a"]), 1));
        let next = poll(&view, &committed(&[(2, "b")]));
        assert_eq!(next.rows, rows(&["a"]));
        assert_eq!(next.last_seen, 1);
        assert!(!next.live);
    }

    #[test]
    fn paused_rows_counts_the_backlog() {
        let view = toggle(&new("users", rows(&["a"]), 1));
        let pending = committed(&[(2, "b"), (3, "c"), (1, "a")]);
        assert_eq!(paused_rows(&view, &pending), 2);
        // Polling while paused does not consume the backlog.
        let still_paused = poll(&view, &pending);
        assert_eq!(paused_rows(&still_paused, &pending), 2);
    }

    #[test]
    fn summary_reports_live_and_paused_state() {
        let view = new("users", rows(&["a"; 120]), 340);
        assert_eq!(summary(&view), "users: 120 row(s), live (last id 340)");
        assert_eq!(summary(&toggle(&view)), "users: 120 row(s), paused");
    }

    #[test]
    fn visible_rows_keeps_the_tail() {
        let view = new("users", rows(&["a", "b", "c"]), 3);
        assert_eq!(visible_rows(&view, 2), vec!["b", "c"]);
        // A limit larger than the table shows everything.
        assert_eq!(visible_rows(&view, 10), vec!["a", "b", "c"]);
        assert!(visible_rows(&view, 0).is_empty());
    }

    #[test]
    fn poll_with_empty_committed_is_a_no_op() {
        let view = new("users", rows(&["a"]), 1);
        let next = poll(&view, &[]);
        assert_eq!(next.rows, rows(&["a"]));
        assert_eq!(next.last_seen, 1);
    }

    #[test]
    fn repeated_ids_in_one_batch_append_once() {
        let view = new("users", rows(&["a"]), 1);
        let next = poll(&view, &committed(&[(2, "b"), (2, "b-again"), (3, "c")]));
        assert_eq!(next.rows, rows(&["a", "b", "c"]));
        assert_eq!(next.last_seen, 3);
    }

    #[test]
    fn paused_rows_counts_distinct_ids() {
        let view = toggle(&new("users", rows(&["a"]), 1));
        let pending = committed(&[(2, "b"), (2, "b"), (3, "c")]);
        assert_eq!(paused_rows(&view, &pending), 2);
    }

    #[test]
    fn resume_flushes_the_backlog() {
        let view = toggle(&new("users", rows(&["a"]), 1));
        let backlog = committed(&[(3, "c"), (2, "b")]);
        let resumed = resume(&view, &backlog);
        assert!(resumed.live);
        assert_eq!(resumed.rows, rows(&["a", "b", "c"]));
        assert_eq!(resumed.last_seen, 3);
        assert_eq!(paused_rows(&resumed, &backlog), 0);
    }

    #[test]
    fn bounded_poll_keeps_the_newest_rows() {
        let view = new("users", rows(&["a", "b"]), 2);
        let next = poll_bounded(&view, &committed(&[(3, "c"), (4, "d")]), 3);
        assert_eq!(next.rows, rows(&["b", "c", "d"]));
        assert_eq!(next.last_seen, 4);
        // Zero keeps everything.
        assert_eq!(
            poll_bounded(&view, &committed(&[(3, "c"), (4, "d")]), 0)
                .rows
                .len(),
            4
        );
    }

    #[test]
    fn parses_polled_rows() {
        assert_eq!(
            parse_committed("2|b\n3|c\nid|header\nx|bad\n"),
            vec![(2, "b".to_string()), (3, "c".to_string())]
        );
        assert!(parse_committed("").is_empty());
    }
}
