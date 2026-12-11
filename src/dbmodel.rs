//! Grid model for the Database Inspector.
//!
//! The inspector reads SQLite through `adb` and shows one page of a table at a
//! time. This module keeps the view-side logic independent of that transport:
//! tables and query results are plain nullable text cells, paging never panics
//! on an empty result or a zero window size, and a large result can be capped
//! before it reaches the grid.
//!
//! Everything here is `std`-only so the file can also be compiled and tested as
//! its own crate root.

/// One SQLite table as shown in the inspector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    /// Table name as SQLite reports it.
    pub name: String,
    /// Column names in result order.
    pub columns: Vec<String>,
    /// Rows of nullable text cells; `None` is SQL NULL.
    pub rows: Vec<Vec<Option<String>>>,
}

/// One opened SQLite database file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Database {
    /// Database name, usually the file name.
    pub name: String,
    /// Tables in the order the inspector lists them.
    pub tables: Vec<Table>,
}

/// Rows and header returned by a query or a table preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryResult {
    /// Column names in result order.
    pub columns: Vec<String>,
    /// Rows of nullable text cells; `None` is SQL NULL.
    pub rows: Vec<Vec<Option<String>>>,
    /// Whether rows were dropped by a limit or by [`cap`].
    pub truncated: bool,
}

/// Number of pages needed to show `total` rows, at least one.
///
/// `size` comes from the window layout, which can be zero before the first
/// paint; it is clamped to one so the result is always usable. An empty result
/// still has one page, so page zero is a valid, empty view.
pub fn page_count(total: usize, size: usize) -> usize {
    let size = size.max(1);
    if total == 0 {
        return 1;
    }
    total / size + usize::from(total % size != 0)
}

/// Slice one page out of `rows`, clamping `page` to the last page.
///
/// Clamping keeps a resize or a stale scroll position from producing an empty
/// view: the last page is returned instead. `size` is clamped to one, matching
/// [`page_count`].
pub fn page<'a, T>(rows: &'a [T], page: usize, size: usize) -> &'a [T] {
    let size = size.max(1);
    // page_count is never zero, and clamping before multiplying avoids an
    // overflow when the caller passes a huge page index.
    let last = page_count(rows.len(), size) - 1;
    let start = page.min(last) * size;
    let end = start.saturating_add(size).min(rows.len());
    &rows[start..end]
}

/// Display text for a cell: the value itself, or `NULL` for SQL NULL.
pub fn cell(value: &Option<String>) -> &str {
    value.as_deref().unwrap_or("NULL")
}

/// Drop rows past `max_rows`, marking the result truncated if any were lost.
///
/// The flag is only set when rows are actually dropped; an earlier truncation
/// stays set because those rows cannot be recovered by a later, larger cap.
pub fn cap(result: &mut QueryResult, max_rows: usize) {
    if result.rows.len() > max_rows {
        result.rows.truncate(max_rows);
        result.truncated = true;
    }
}

/// Table names in database order, borrowing from `database`.
pub fn table_names(database: &Database) -> Vec<&str> {
    database
        .tables
        .iter()
        .map(|table| table.name.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Position of a named column, or `None` when the table has no such column.
    fn column_index(table: &Table, name: &str) -> Option<usize> {
        table.columns.iter().position(|column| column == name)
    }

    /// Display values under one column, in row order.
    fn column_values<'a>(table: &'a Table, name: &str) -> Option<Vec<&'a str>> {
        let index = column_index(table, name)?;
        Some(
            table
                .rows
                .iter()
                .map(|row| row.get(index).map_or("NULL", cell))
                .collect(),
        )
    }

    fn query_result(count: usize) -> QueryResult {
        QueryResult {
            columns: vec!["n".into()],
            rows: (0..count)
                .map(|n| vec![Some(n.to_string())])
                .collect(),
            truncated: false,
        }
    }

    fn sample_table(name: &str) -> Table {
        Table {
            name: name.into(),
            columns: vec!["id".into(), "name".into()],
            rows: vec![
                vec![Some("1".into()), Some("Ada".into())],
                vec![Some("2".into()), None],
            ],
        }
    }

    #[test]
    fn page_count_handles_empty_exact_and_partial_pages() {
        assert_eq!(page_count(0, 10), 1);
        assert_eq!(page_count(0, 0), 1);
        assert_eq!(page_count(4, 2), 2);
        assert_eq!(page_count(5, 2), 3);
        assert_eq!(page_count(5, 0), 5);
    }

    #[test]
    fn page_returns_the_requested_slice() {
        let rows = [10, 20, 30, 40, 50];
        assert_eq!(page(&rows, 0, 2), &[10, 20]);
        assert_eq!(page(&rows, 1, 2), &[30, 40]);
        assert_eq!(page(&rows, 2, 2), &[50]);
    }

    #[test]
    fn page_clamps_past_the_end() {
        let rows = [10, 20, 30, 40];
        // Four rows at size two is an exact multiple: page one is the last.
        assert_eq!(page(&rows, 99, 2), &[30, 40]);
        assert_eq!(page(&rows, 99, 0), &[40]);
    }

    #[test]
    fn page_of_empty_rows_is_empty_on_every_page() {
        let rows: [u8; 0] = [];
        let empty: &[u8] = &[];
        assert_eq!(page(&rows, 0, 4), empty);
        assert_eq!(page(&rows, 99, 4), empty);
    }

    #[test]
    fn cell_shows_text_and_null() {
        assert_eq!(cell(&None), "NULL");
        assert_eq!(cell(&Some(String::new())), "");
        assert_eq!(cell(&Some("value".into())), "value");
    }

    #[test]
    fn cap_leaves_results_at_or_under_the_limit() {
        let mut result = query_result(3);
        cap(&mut result, 3);
        assert_eq!(result.rows.len(), 3);
        assert!(!result.truncated);

        cap(&mut result, 5);
        assert_eq!(result.rows.len(), 3);
        assert!(!result.truncated);
    }

    #[test]
    fn cap_keeps_an_earlier_truncation_flag() {
        let mut result = query_result(1);
        result.truncated = true;
        cap(&mut result, 5);
        assert_eq!(result.rows.len(), 1);
        assert!(result.truncated);
    }

    #[test]
    fn cap_drops_rows_past_the_limit() {
        let mut result = query_result(3);
        cap(&mut result, 2);
        assert_eq!(result.rows.len(), 2);
        assert!(result.truncated);
    }

    #[test]
    fn cap_to_zero_drops_every_row() {
        let mut result = query_result(2);
        cap(&mut result, 0);
        assert!(result.rows.is_empty());
        assert!(result.truncated);
    }

    #[test]
    fn table_names_follow_database_order() {
        let database = Database {
            name: "app.db".into(),
            tables: vec![sample_table("users"), sample_table("orders")],
        };
        assert_eq!(table_names(&database), vec!["users", "orders"]);
    }

    #[test]
    fn table_names_of_empty_database_is_empty() {
        let database = Database {
            name: "empty.db".into(),
            tables: Vec::new(),
        };
        assert!(table_names(&database).is_empty());
    }

    #[test]
    fn column_lookup_finds_headers_and_values() {
        let table = sample_table("users");
        assert_eq!(column_index(&table, "name"), Some(1));
        assert_eq!(column_index(&table, "missing"), None);
        assert_eq!(column_values(&table, "name"), Some(vec!["Ada", "NULL"]));
        assert_eq!(column_values(&table, "missing"), None);
    }
}
