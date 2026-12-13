//! Offline viewer for dumped primitive arrays.
//!
//! The debugger dumps a long primitive array as pages, one page per line,
//! each line prefixed with the array header and the page number:
//!
//! ```text
//! [int[1000] page 0] 1 2 3 4
//! [int[1000] page 1] 5 6 7 8
//! ```
//!
//! Only the type (`int[1000]`) is kept from the prefix; the page number is
//! presentation detail the UI can recompute from the line order. Values stay
//! as strings: the dump does not say how they were rendered, and the viewer
//! only displays them.
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

/// One parsed dump: the shared header plus one page of values per line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dump {
    /// Array type as shown to the user, e.g. `int[1000]`.
    pub header: String,
    /// Values in page order; the last page is usually partial.
    pub pages: Vec<Vec<String>>,
}

/// Parse dumped pages. Blank lines are ignored, and a line without a
/// bracketed prefix is read as a page of bare values.
pub fn parse(text: &str) -> Dump {
    let mut dump = Dump {
        header: String::new(),
        pages: Vec::new(),
    };

    for raw in text.lines() {
        // `lines` already splits CRLF; a lone trailing CR is cheap to drop.
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() {
            continue;
        }

        let (header, values) = split_line(line);
        // The header repeats on every page line; the first one wins.
        if dump.header.is_empty() && !header.is_empty() {
            dump.header = header;
        }
        dump.pages.push(values);
    }

    dump
}

/// Split one dump line into `(header, values)`.
///
/// `[int[1000] page 3] 1 2 3` becomes `("int[1000]", ["1", "2", "3"])`.
/// The page number is stripped with `rsplit_once` so a type name that itself
/// contains " page " keeps its full name.
fn split_line(line: &str) -> (String, Vec<String>) {
    let (Some(start), Some(end)) = (line.find('['), line.rfind(']')) else {
        return (String::new(), values_of(line));
    };
    if end <= start {
        return (String::new(), values_of(line));
    }

    let inner = &line[start + 1..end];
    let header = match inner.rsplit_once(" page ") {
        Some((head, _)) => head,
        None => inner,
    };
    (header.trim().to_string(), values_of(&line[end + 1..]))
}

/// Values after a page prefix, split on whitespace.
fn values_of(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

/// Values on the last page; empty when the dump has no pages.
pub fn final_page(dump: &Dump) -> Vec<String> {
    dump.pages.last().cloned().unwrap_or_default()
}

/// Value at a flat index, counting pages in order.
///
/// Returns `None` past the end of the last page instead of panicking, since
/// the viewer asks for indices while the user scrolls.
pub fn value_at(dump: &Dump, index: usize) -> Option<String> {
    let mut remaining = index;
    for page in &dump.pages {
        if remaining < page.len() {
            return Some(page[remaining].clone());
        }
        remaining -= page.len();
    }
    None
}

/// Values per full page, or `0` when there is only one page.
///
/// Every page except the last is full, so the first page gives the width.
/// With a single page nothing proves the dump's page size, hence `0`.
pub fn page_size(dump: &Dump) -> usize {
    if dump.pages.len() < 2 {
        return 0;
    }
    dump.pages[0].len()
}

/// One-line description for the viewer's title, e.g.
/// `int[1000]: 2 page(s), 8 value(s)`.
pub fn summary(dump: &Dump) -> String {
    let values: usize = dump.pages.iter().map(Vec::len).sum();
    format!(
        "{}: {} page(s), {} value(s)",
        dump.header,
        dump.pages.len(),
        values
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = "[int[1000] page 0] 1 2 3 4\n[int[1000] page 1] 5 6 7 8\n";

    #[test]
    fn parses_header_and_pages() {
        let dump = parse(DUMP);
        assert_eq!(dump.header, "int[1000]");
        assert_eq!(
            dump.pages,
            vec![
                vec!["1", "2", "3", "4"],
                vec!["5", "6", "7", "8"],
            ]
        );
    }

    #[test]
    fn counts_pages() {
        assert_eq!(parse(DUMP).pages.len(), 2);
    }

    #[test]
    fn final_page_is_last_line() {
        assert_eq!(final_page(&parse(DUMP)), vec!["5", "6", "7", "8"]);
        // A partial last page keeps only its own values.
        let dump = parse("[int[4] page 0] 1 2 3 4\n[int[4] page 1] 5 6\n");
        assert_eq!(final_page(&dump), vec!["5", "6"]);
    }

    #[test]
    fn value_at_walks_across_pages() {
        let dump = parse(DUMP);
        assert_eq!(value_at(&dump, 0).as_deref(), Some("1"));
        assert_eq!(value_at(&dump, 3).as_deref(), Some("4"));
        assert_eq!(value_at(&dump, 4).as_deref(), Some("5"));
        assert_eq!(value_at(&dump, 7).as_deref(), Some("8"));
    }

    #[test]
    fn value_out_of_range_is_none() {
        assert_eq!(value_at(&parse(DUMP), 8), None);
    }

    #[test]
    fn page_size_is_full_page_width() {
        assert_eq!(page_size(&parse(DUMP)), 4);
        // One page cannot prove a page size.
        assert_eq!(page_size(&parse("[int[4] page 0] 1 2 3 4")), 0);
    }

    #[test]
    fn summary_counts_pages_and_values() {
        assert_eq!(summary(&parse(DUMP)), "int[1000]: 2 page(s), 8 value(s)");
    }

    #[test]
    fn empty_text_is_empty_dump() {
        let dump = parse("");
        assert!(dump.header.is_empty());
        assert!(dump.pages.is_empty());
        assert!(final_page(&dump).is_empty());
        assert_eq!(value_at(&dump, 0), None);
        assert_eq!(page_size(&dump), 0);
    }
}
