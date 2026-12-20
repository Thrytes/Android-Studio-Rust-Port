//! Pinned search result tabs.
//!
//! Pinning keeps one search result tab visible while a second query runs.
//! Pinned tabs are listed first and cannot be closed, so the first search
//! stays in reach until the user unpins it.

/// One search result tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchTab {
    pub id: String,
    pub query: String,
    pub pinned: bool,
}

/// Sort key for ids: numeric ids compare as numbers (`10` after `2`), and
/// anything else sorts after them lexicographically.
fn id_rank(id: &str) -> (u8, u64, &str) {
    match id.parse::<u64>() {
        Ok(number) => (0, number, id),
        Err(_) => (1, 0, id),
    }
}

fn sort_by_id(tabs: &mut [SearchTab]) {
    tabs.sort_by(|a, b| id_rank(&a.id).cmp(&id_rank(&b.id)));
}

/// Parse tab lines such as `1 foo pinned` or `2 bar`.
///
/// The id is kept exactly as written; a trailing `pinned` marker is state,
/// not part of the query. Empty lines are skipped.
pub fn parse(text: &str) -> Vec<SearchTab> {
    let mut tabs = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(id) = parts.next() else {
            continue;
        };
        let mut words: Vec<&str> = parts.collect();
        let pinned = words.last() == Some(&"pinned");
        if pinned {
            words.pop();
        }
        tabs.push(SearchTab {
            id: id.to_string(),
            query: words.join(" "),
            pinned,
        });
    }
    sort_by_id(&mut tabs);
    tabs
}

/// Serialize tabs back to the line form accepted by [`parse`].
///
/// A query that itself ends in the word `pinned` is ambiguous with the state
/// marker; the editor treats the last word as state, so such a query should
/// not be stored through this round trip.
pub fn to_text(tabs: &[SearchTab]) -> String {
    tabs.iter()
        .map(|tab| {
            let mut line = format!("{} {}", tab.id, tab.query);
            if tab.pinned {
                line.push_str(" pinned");
            }
            line.trim_end().to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Toggle the pinned state of the tab with `id`.
pub fn pin(tabs: &[SearchTab], id: &str) -> Vec<SearchTab> {
    tabs.iter()
        .map(|tab| {
            let mut tab = tab.clone();
            if tab.id == id {
                tab.pinned = !tab.pinned;
            }
            tab
        })
        .collect()
}

/// Open a new unpinned tab for `query`.
///
/// The id is one past the highest numeric id so ids stay unique even after
/// tabs were closed. Existing tabs, pinned or not, are kept.
pub fn open(tabs: &[SearchTab], query: &str) -> Vec<SearchTab> {
    let next = tabs
        .iter()
        .filter_map(|tab| tab.id.parse::<u64>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    let mut opened = tabs.to_vec();
    opened.push(SearchTab {
        id: next.to_string(),
        query: query.to_string(),
        pinned: false,
    });
    opened
}

/// Tabs in display order: pinned first, then the rest, each group by id.
pub fn visible(tabs: &[SearchTab]) -> Vec<&SearchTab> {
    let mut shown: Vec<&SearchTab> = tabs.iter().collect();
    shown.sort_by(|a, b| {
        // `true` sorts after `false`, so reverse the pin comparison to lead
        // with pinned tabs.
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| id_rank(&a.id).cmp(&id_rank(&b.id)))
    });
    shown
}

/// Close the tab with `id`. A pinned tab is kept unchanged.
pub fn close(tabs: &[SearchTab], id: &str) -> Vec<SearchTab> {
    tabs.iter()
        .filter(|tab| tab.id != id || tab.pinned)
        .cloned()
        .collect()
}

/// One-line status such as `3 tab(s), 1 pinned`.
pub fn summary(tabs: &[SearchTab]) -> String {
    let pinned = tabs.iter().filter(|tab| tab.pinned).count();
    format!("{} tab(s), {} pinned", tabs.len(), pinned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: &str, query: &str, pinned: bool) -> SearchTab {
        SearchTab {
            id: id.to_string(),
            query: query.to_string(),
            pinned,
        }
    }

    fn ids(tabs: &[SearchTab]) -> Vec<&str> {
        tabs.iter().map(|tab| tab.id.as_str()).collect()
    }

    #[test]
    fn parse_reads_two_tabs() {
        let tabs = parse("1 foo pinned\n2 bar");
        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs[0], tab("1", "foo", true));
        assert_eq!(tabs[1], tab("2", "bar", false));
    }

    #[test]
    fn parse_sorts_by_id() {
        let tabs = parse("10 ten\n2 two\n1 one");
        assert_eq!(ids(&tabs), vec!["1", "2", "10"]);
    }

    #[test]
    fn pin_toggles_on_and_off() {
        let tabs = parse("1 foo\n2 bar");
        let pinned = pin(&tabs, "2");
        assert!(pinned[1].pinned);
        let unpinned = pin(&pinned, "2");
        assert!(!unpinned[1].pinned);
    }

    #[test]
    fn open_adds_id_3() {
        let tabs = parse("1 foo\n2 bar");
        let opened = open(&tabs, "baz");
        assert_eq!(ids(&opened), vec!["1", "2", "3"]);
        assert_eq!(opened[2].query, "baz");
        assert!(!opened[2].pinned);
    }

    #[test]
    fn visible_lists_pinned_first_then_by_id() {
        let tabs = vec![
            tab("3", "three", true),
            tab("2", "two", false),
            tab("1", "one", true),
        ];
        let shown = visible(&tabs);
        let shown_ids: Vec<&str> = shown.iter().map(|tab| tab.id.as_str()).collect();
        assert_eq!(shown_ids, vec!["1", "3", "2"]);
    }

    #[test]
    fn close_removes_unpinned_tab() {
        let tabs = parse("1 foo\n2 bar");
        assert_eq!(ids(&close(&tabs, "2")), vec!["1"]);
    }

    #[test]
    fn close_keeps_pinned_tab_unchanged() {
        let tabs = parse("1 foo pinned\n2 bar");
        assert_eq!(close(&tabs, "1"), tabs);
    }

    #[test]
    fn summary_counts_tabs_and_pins() {
        let tabs = parse("1 foo pinned\n2 bar\n3 baz pinned");
        assert_eq!(summary(&tabs), "3 tab(s), 2 pinned");
    }

    #[test]
    fn text_round_trips_through_parse() {
        let tabs = parse("1 foo pinned\n2 bar\n3 multi word query");
        assert_eq!(parse(&to_text(&tabs)), tabs);
        assert_eq!(to_text(&[]), "");
    }

    #[test]
    fn empty_input() {
        let tabs = parse("");
        assert!(tabs.is_empty());
        assert!(visible(&tabs).is_empty());
        assert_eq!(close(&tabs, "1"), tabs);
        assert_eq!(summary(&tabs), "0 tab(s), 0 pinned");
    }
}
