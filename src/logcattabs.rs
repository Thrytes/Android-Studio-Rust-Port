//! Multiple Logcat tabs, each with its own filter and retained lines.
//!
//! The Logcat panel keeps one buffer and one filter set, so looking at a
//! device stream and at an app-only stream at the same time is impossible.
//! [`TabSet`] keeps one bounded view per tab: every incoming line is offered
//! to every view and each view keeps only the lines its own filter accepts.
//! Parsing, filtering and the buffers live here so the tab set can be tested
//! without a device or a window.

use std::collections::VecDeque;

use crate::logcatfilter::{parse_threadtime, ProcessTable, Query};

/// One Logcat view: a display name and the filter it applies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogTab {
    pub name: String,
    /// Filter expression; empty means everything.
    pub filter: String,
}

/// Parse a saved tab set.
///
/// One tab per line, as `name = filter`, `name | filter` or a bare `name` for
/// an unfiltered tab. Blank lines and `#` comments are ignored. A duplicated
/// name keeps its first position but takes the last filter, matching how a
/// user expects an edited tab to behave.
pub fn parse(text: &str) -> Vec<LogTab> {
    let mut tabs = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (name, filter) = split_line(line);
        if name.is_empty() {
            continue;
        }
        push_tab(&mut tabs, name, filter);
    }
    tabs
}

/// Split `name<separator>filter`, trying separators that cannot appear in a
/// tab name. `:` is deliberately not a separator because filters use it
/// (`tag:ActivityManager`).
fn split_line(line: &str) -> (&str, &str) {
    for separator in ['|', '=', '\t'] {
        if let Some((name, filter)) = line.split_once(separator) {
            return (name.trim(), filter.trim());
        }
    }
    (line, "")
}

/// Insert a tab, replacing the filter when the name already exists.
fn push_tab(tabs: &mut Vec<LogTab>, name: &str, filter: &str) {
    match tabs.iter_mut().find(|tab| tab.name == name) {
        Some(existing) => existing.filter = filter.to_string(),
        None => tabs.push(LogTab {
            name: name.to_string(),
            filter: filter.to_string(),
        }),
    }
}

/// Return the tab set with one tab added or updated.
///
/// The input is not mutated so the panel can keep the previous set for undo.
pub fn add(tabs: &[LogTab], name: &str, filter: &str) -> Vec<LogTab> {
    let mut next = tabs.to_vec();
    let name = name.trim();
    if !name.is_empty() {
        push_tab(&mut next, name, filter.trim());
    }
    next
}

/// The tab with exactly this name, if present.
pub fn active<'a>(tabs: &'a [LogTab], name: &str) -> Option<&'a LogTab> {
    tabs.iter().find(|tab| tab.name == name)
}

/// One-line description of the tab set.
pub fn summary(tabs: &[LogTab]) -> String {
    if tabs.is_empty() {
        return "no Logcat tabs".to_string();
    }
    let names = tabs
        .iter()
        .map(|tab| {
            if tab.filter.is_empty() {
                tab.name.clone()
            } else {
                format!("{} ({})", tab.name, tab.filter)
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("{} Logcat tab(s): {names}", tabs.len())
}

/// One live Logcat view: its tab, parsed filter and retained lines.
///
/// Lines are kept raw so the panel can render or re-parse them; the filter is
/// applied on arrival, which is what lets several views read the same stream.
#[derive(Debug, Clone)]
pub struct TabView {
    pub tab: LogTab,
    /// While paused the view keeps its lines but accepts no new ones.
    pub paused: bool,
    /// Bumped by every clear, so the panel can tell an old buffer apart.
    pub generation: u64,
    query: Query,
    lines: VecDeque<String>,
}

impl TabView {
    fn new(tab: LogTab) -> Self {
        let query = Query::parse(&tab.filter);
        Self {
            tab,
            paused: false,
            generation: 0,
            query,
            lines: VecDeque::new(),
        }
    }

    /// Retained lines, oldest first.
    pub fn lines(&self) -> impl Iterator<Item = &String> {
        self.lines.iter()
    }

    /// Number of retained lines.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// True when nothing has been retained yet.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Drop all retained lines. The filter and pause state stay.
    pub fn clear(&mut self) {
        self.lines.clear();
        self.generation += 1;
    }

    /// Replace the filter. Existing lines are dropped because they were
    /// accepted by the old filter and cannot be re-judged from this buffer.
    pub fn set_filter(&mut self, filter: &str) {
        self.tab.filter = filter.trim().to_string();
        self.query = Query::parse(&self.tab.filter);
        self.clear();
    }

    /// Keep `line` when this view's filter accepts it and the view is live.
    fn push(&mut self, line: &str, processes: &ProcessTable, capacity: usize) -> bool {
        if self.paused {
            return false;
        }
        let keep = match parse_threadtime(line) {
            Some(entry) => self.query.matches(&entry, processes),
            // adb separators ("--------- beginning of main") carry no entry;
            // they stay visible only while the view is unfiltered.
            None => self.query == Query::new(),
        };
        if !keep {
            return false;
        }
        if self.lines.len() >= capacity {
            self.lines.pop_front();
        }
        self.lines.push_back(line.to_string());
        true
    }
}

/// Several Logcat views over one stream.
///
/// Every line is offered to every view, so two tabs can show different
/// slices of the same device output at the same time. The set always keeps at
/// least one tab.
#[derive(Debug, Clone)]
pub struct TabSet {
    views: Vec<TabView>,
    active: usize,
    /// Maximum retained lines per view.
    capacity: usize,
}

impl TabSet {
    /// An empty set holding at most `capacity` lines per view.
    ///
    /// A zero capacity is treated as one so a pushed line is never silently
    /// dropped before it can be read.
    pub fn new(capacity: usize) -> Self {
        Self {
            views: Vec::new(),
            active: 0,
            capacity: capacity.max(1),
        }
    }

    /// A set with one view per tab, the first one active.
    pub fn from_tabs(tabs: &[LogTab], capacity: usize) -> Self {
        let mut set = Self::new(capacity);
        for tab in tabs {
            set.open(&tab.name, &tab.filter);
        }
        // Opening selects each new tab; start on the first one instead.
        set.active = 0;
        set
    }

    /// Every view, in tab order.
    pub fn views(&self) -> &[TabView] {
        &self.views
    }

    /// Index of the active view, when the set is not empty.
    pub fn active_index(&self) -> Option<usize> {
        (!self.views.is_empty()).then_some(self.active)
    }

    /// The active view.
    pub fn active(&self) -> Option<&TabView> {
        self.views.get(self.active)
    }

    /// The active view for editing (filter, pause, clear).
    pub fn active_mut(&mut self) -> Option<&mut TabView> {
        self.views.get_mut(self.active)
    }

    /// Add a tab, or select the existing one with that name. Returns its index.
    ///
    /// A blank name is ignored and the active index is returned unchanged.
    pub fn open(&mut self, name: &str, filter: &str) -> usize {
        let name = name.trim();
        if name.is_empty() {
            return self.active;
        }
        if let Some(index) = self.views.iter().position(|view| view.tab.name == name) {
            self.active = index;
            return index;
        }
        self.views.push(TabView::new(LogTab {
            name: name.to_string(),
            filter: filter.trim().to_string(),
        }));
        self.active = self.views.len() - 1;
        self.active
    }

    /// Select a tab by exact name.
    pub fn select(&mut self, name: &str) -> bool {
        match self.views.iter().position(|view| view.tab.name == name) {
            Some(index) => {
                self.active = index;
                true
            }
            None => false,
        }
    }

    /// Remove a tab by name.
    ///
    /// The last remaining tab cannot be closed, so `false` is returned and
    /// the set stays usable.
    pub fn close(&mut self, name: &str) -> bool {
        let Some(index) = self.views.iter().position(|view| view.tab.name == name) else {
            return false;
        };
        if self.views.len() <= 1 {
            return false;
        }
        self.views.remove(index);
        if self.active >= index && self.active > 0 {
            self.active -= 1;
        }
        true
    }

    /// Offer one raw line to every view. Returns how many views kept it.
    pub fn push_line(&mut self, line: &str, processes: &ProcessTable) -> usize {
        let capacity = self.capacity;
        let mut kept = 0;
        for view in &mut self.views {
            if view.push(line, processes, capacity) {
                kept += 1;
            }
        }
        kept
    }

    /// Clear one view by name.
    pub fn clear(&mut self, name: &str) -> bool {
        match self.views.iter_mut().find(|view| view.tab.name == name) {
            Some(view) => {
                view.clear();
                true
            }
            None => false,
        }
    }

    /// Clear every view.
    pub fn clear_all(&mut self) {
        for view in &mut self.views {
            view.clear();
        }
    }

    /// Replace one view's filter.
    pub fn set_filter(&mut self, name: &str, filter: &str) -> bool {
        match self.views.iter_mut().find(|view| view.tab.name == name) {
            Some(view) => {
                view.set_filter(filter);
                true
            }
            None => false,
        }
    }

    /// Pause or resume one view.
    pub fn set_paused(&mut self, name: &str, paused: bool) -> bool {
        match self.views.iter_mut().find(|view| view.tab.name == name) {
            Some(view) => {
                view.paused = paused;
                true
            }
            None => false,
        }
    }

    /// One-line overview including the active tab and retained line counts.
    pub fn summary(&self) -> String {
        if self.views.is_empty() {
            return "no Logcat tabs".to_string();
        }
        let views = self
            .views
            .iter()
            .map(|view| {
                let filter = if view.tab.filter.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", view.tab.filter)
                };
                format!("{}{}: {} line(s)", view.tab.name, filter, view.len())
            })
            .collect::<Vec<_>>()
            .join(", ");
        let active = self
            .active()
            .map(|view| view.tab.name.as_str())
            .unwrap_or("");
        format!(
            "{} Logcat tab(s): {views}; active {active}",
            self.views.len()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(name: &str, filter: &str) -> LogTab {
        LogTab {
            name: name.to_string(),
            filter: filter.to_string(),
        }
    }

    #[test]
    fn parses_all_three_line_shapes() {
        let text = "# saved tabs\nDevice = emulator-5554\nErrors | level:Error\nAll\n\n";
        assert_eq!(
            parse(text),
            vec![
                tab("Device", "emulator-5554"),
                tab("Errors", "level:Error"),
                tab("All", ""),
            ]
        );
    }

    #[test]
    fn duplicate_names_keep_position_and_last_filter() {
        let text = "Device = first\nErrors = level:Error\nDevice = second";
        assert_eq!(
            parse(text),
            vec![tab("Device", "second"), tab("Errors", "level:Error")]
        );
    }

    #[test]
    fn colon_is_not_a_separator() {
        assert_eq!(parse("App: tag:MyTag"), vec![tab("App: tag:MyTag", "")]);
    }

    #[test]
    fn add_appends_a_new_tab() {
        let tabs = vec![tab("Device", "emulator-5554")];
        let next = add(&tabs, "Errors", "level:Error");
        assert_eq!(next.len(), 2);
        assert_eq!(next[1], tab("Errors", "level:Error"));
        // The original set is untouched.
        assert_eq!(tabs.len(), 1);
    }

    #[test]
    fn add_updates_an_existing_tab() {
        let tabs = vec![tab("Device", "emulator-5554")];
        assert_eq!(
            add(&tabs, "Device", "emulator-5556"),
            vec![tab("Device", "emulator-5556")]
        );
        assert_eq!(add(&tabs, "  ", "ignored"), tabs);
    }

    #[test]
    fn active_matches_the_exact_name() {
        let tabs = vec![tab("Device", "a"), tab("Device 2", "b")];
        assert_eq!(
            active(&tabs, "Device").map(|t| t.filter.as_str()),
            Some("a")
        );
        assert_eq!(
            active(&tabs, "Device 2").map(|t| t.filter.as_str()),
            Some("b")
        );
        assert_eq!(active(&tabs, "Device 3"), None);
    }

    #[test]
    fn summary_lists_names_and_filters() {
        assert_eq!(summary(&[]), "no Logcat tabs");
        let tabs = vec![tab("Device", "emulator-5554"), tab("All", "")];
        assert_eq!(
            summary(&tabs),
            "2 Logcat tab(s): Device (emulator-5554), All"
        );
    }

    const INFO: &str = "01-02 03:04:05.678  1234  5678 I InfoTag : hello";
    const ERROR: &str = "01-02 03:04:05.679  1234  5678 E ErrorTag: boom";
    const SEPARATOR: &str = "--------- beginning of main";

    fn two_views() -> TabSet {
        let mut set = TabSet::new(100);
        set.open("All", "");
        set.open("Errors", "level:E");
        set
    }

    #[test]
    fn two_views_keep_different_slices_of_one_stream() {
        let mut set = two_views();
        let processes = ProcessTable::new();
        set.push_line(INFO, &processes);
        set.push_line(ERROR, &processes);
        set.push_line(SEPARATOR, &processes);

        let all = &set.views()[0];
        let errors = &set.views()[1];
        assert_eq!(all.lines().count(), 3);
        assert_eq!(errors.lines().collect::<Vec<_>>(), vec![ERROR]);
    }

    #[test]
    fn switching_active_keeps_every_buffer() {
        let mut set = two_views();
        let processes = ProcessTable::new();
        set.push_line(ERROR, &processes);
        assert_eq!(set.active().unwrap().tab.name, "Errors");
        assert!(set.select("All"));
        assert_eq!(set.active().unwrap().tab.name, "All");
        assert_eq!(set.active().unwrap().len(), 1);
        // The other view still holds its line.
        assert_eq!(set.views()[1].len(), 1);
    }

    #[test]
    fn clearing_one_view_leaves_the_other() {
        let mut set = two_views();
        let processes = ProcessTable::new();
        set.push_line(ERROR, &processes);
        let before = set.views()[1].generation;
        assert!(set.clear("Errors"));
        assert_eq!(set.views()[1].len(), 0);
        assert_eq!(set.views()[0].len(), 1);
        assert!(set.views()[1].generation > before);
        assert!(!set.clear("Missing"));
    }

    #[test]
    fn pausing_a_view_stops_only_that_view() {
        let mut set = two_views();
        let processes = ProcessTable::new();
        assert!(set.set_paused("Errors", true));
        set.push_line(ERROR, &processes);
        assert_eq!(set.views()[1].len(), 0);
        assert_eq!(set.views()[0].len(), 1);
        set.set_paused("Errors", false);
        set.push_line(ERROR, &processes);
        assert_eq!(set.views()[1].len(), 1);
    }

    #[test]
    fn each_view_is_bounded_separately() {
        let mut set = TabSet::new(2);
        set.open("All", "");
        set.open("Errors", "level:E");
        let processes = ProcessTable::new();
        for index in 0..3 {
            let line = format!("01-02 03:04:05.678  1234  5678 E Tag: error {index}");
            set.push_line(&line, &processes);
        }
        assert_eq!(set.views()[0].len(), 2);
        assert_eq!(set.views()[1].len(), 2);
        assert!(set.views()[0].lines().last().unwrap().ends_with("error 2"));
    }

    #[test]
    fn open_selects_an_existing_name_instead_of_duplicating() {
        let mut set = two_views();
        let index = set.open("All", "ignored");
        assert_eq!(index, 0);
        assert_eq!(set.views().len(), 2);
        assert_eq!(set.active().unwrap().tab.name, "All");
        // A blank name changes nothing.
        let index = set.open("  ", "");
        assert_eq!(index, 0);
    }

    #[test]
    fn the_last_view_cannot_be_closed() {
        let mut set = TabSet::new(10);
        set.open("Only", "");
        assert!(!set.close("Only"));
        set.open("Second", "");
        assert!(set.close("Second"));
        assert_eq!(set.views().len(), 1);
        assert_eq!(set.active().unwrap().tab.name, "Only");
        assert!(!set.close("Missing"));
    }

    #[test]
    fn filter_changes_apply_to_new_lines_and_reset_the_buffer() {
        let mut set = two_views();
        let processes = ProcessTable::new();
        set.push_line(INFO, &processes);
        assert!(set.set_filter("All", "tag:InfoTag"));
        assert_eq!(set.views()[0].len(), 0);
        set.push_line(INFO, &processes);
        set.push_line(ERROR, &processes);
        assert_eq!(set.views()[0].len(), 1);
    }

    #[test]
    fn process_filters_use_the_process_table() {
        let mut set = TabSet::new(10);
        set.open("App", "app:com.example.app");
        let processes = ProcessTable::from_ps_output("PID NAME\n1234 com.example.app\n");
        set.push_line(ERROR, &processes);
        assert_eq!(set.views()[0].len(), 1);
        let other = ProcessTable::new();
        set.push_line(ERROR, &other);
        assert_eq!(set.views()[0].len(), 1);
    }

    #[test]
    fn summary_shows_each_view_and_the_active_one() {
        let mut set = two_views();
        let processes = ProcessTable::new();
        set.push_line(ERROR, &processes);
        assert_eq!(
            set.summary(),
            "2 Logcat tab(s): All: 1 line(s), Errors (level:E): 1 line(s); active Errors"
        );
        assert_eq!(TabSet::new(1).summary(), "no Logcat tabs");
    }

    #[test]
    fn from_tabs_opens_every_saved_tab() {
        let set = TabSet::from_tabs(&parse("Device = emulator-5554\nErrors | level:E\n"), 5);
        assert_eq!(set.views().len(), 2);
        assert_eq!(set.active().unwrap().tab.name, "Device");
        assert_eq!(set.views()[1].tab.filter, "level:E");
    }
}
