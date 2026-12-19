//! Multiple Logcat tabs (catalog RS-200: "Open another Logcat tab").
//!
//! Android Studio can open a second Logcat tab so two processes are watched in
//! parallel: every tab keeps its own filter, pause state and bounded
//! scrollback, and exactly one tab is active (the one on screen). This module
//! is the headless half of that feature - it owns the tab set, decides which
//! lines reach which tab and persists the set for session restore. It never
//! touches egui, adb or the device.
//!
//! # Filtering
//!
//! A [`LogcatFilter`] is a conjunction of conditions: a minimum [`LogLevel`],
//! an exact tag, an exact package, a pid and a free-text query matched against
//! tag, package and message. An empty filter accepts everything.
//!
//! # Session format
//!
//! [`LogcatTabs::to_session_text`] writes a small line-oriented text file and
//! [`LogcatTabs::from_session_text`] reads it back without ever panicking:
//!
//! ```text
//! logcat-tabs 1
//! tab id=1 title="Logcat" level=V paused=0 query="" tag=- package=- pid=- case=0
//! tab id=2 title="Network" level=D paused=1 query="timeout" tag=OkHttp package=com.example pid=4321 case=1
//! active 2
//! ```
//!
//! Rules of the format:
//!
//! - One record per line: `tab <fields>` or `active <id>`. `#` starts a comment
//!   and blank lines are ignored. The `logcat-tabs 1` header is written but not
//!   required when reading.
//! - Tab fields are `key=value` pairs in any order. `id` is required; every
//!   other key falls back to a default when absent: `title` to `Logcat <id>`,
//!   `level` to `V` (show everything), `paused`/`case` to `0`, and the string
//!   fields to empty.
//! - String values are double-quoted and escape `\"`, `\\`, `\n`, `\t` and
//!   `\r`. For `tag` and `package`, `-` (or an empty value) means "no value".
//! - Unknown records, unknown keys, unparsable numbers and duplicate tab ids
//!   are ignored. An unterminated quote simply runs to the end of the line. A
//!   file without a single valid tab record restores one default tab.

use std::collections::VecDeque;
use std::iter::Peekable;
use std::str::Chars;

/// Most tabs one set may hold.
pub const MAX_TABS: usize = 12;

/// Scrollback kept per tab when no other capacity is requested.
pub const DEFAULT_CAPACITY: usize = 2_000;

/// Severity of one log line, ordered from least to most severe.
///
/// The order is the Android logcat order (`V < D < I < W < E < A`), so a
/// filter's minimum level is a plain `>=` comparison.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    /// `V` - the most detailed output.
    #[default]
    Verbose,
    /// `D` - developer diagnostics.
    Debug,
    /// `I` - ordinary information.
    Info,
    /// `W` - something is off but work continues.
    Warn,
    /// `E` - an operation failed.
    Error,
    /// `A` - the process is asserting or crashing.
    Assert,
}

impl LogLevel {
    /// Every level, least severe first.
    pub const ALL: [LogLevel; 6] = [
        LogLevel::Verbose,
        LogLevel::Debug,
        LogLevel::Info,
        LogLevel::Warn,
        LogLevel::Error,
        LogLevel::Assert,
    ];

    /// The level for a logcat letter (`V`, `D`, `I`, `W`, `E` or `A`).
    ///
    /// Accepts either case. Returns `None` for anything else so a caller can
    /// keep the previous level instead of guessing.
    pub fn from_letter(letter: char) -> Option<Self> {
        match letter.to_ascii_uppercase() {
            'V' => Some(LogLevel::Verbose),
            'D' => Some(LogLevel::Debug),
            'I' => Some(LogLevel::Info),
            'W' => Some(LogLevel::Warn),
            'E' => Some(LogLevel::Error),
            'A' => Some(LogLevel::Assert),
            _ => None,
        }
    }

    /// The logcat letter for this level.
    pub fn letter(self) -> char {
        match self {
            LogLevel::Verbose => 'V',
            LogLevel::Debug => 'D',
            LogLevel::Info => 'I',
            LogLevel::Warn => 'W',
            LogLevel::Error => 'E',
            LogLevel::Assert => 'A',
        }
    }

    /// The display name, e.g. `Warn`.
    pub fn label(self) -> &'static str {
        match self {
            LogLevel::Verbose => "Verbose",
            LogLevel::Debug => "Debug",
            LogLevel::Info => "Info",
            LogLevel::Warn => "Warn",
            LogLevel::Error => "Error",
            LogLevel::Assert => "Assert",
        }
    }
}

/// One log line as a tab sees it.
///
/// The caller builds these from whatever it read off the device; this module
/// deliberately has no threadtime parser of its own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogEntry {
    /// Severity of the line.
    pub level: LogLevel,
    /// Logcat tag, e.g. `OkHttp`.
    pub tag: String,
    /// Package (or application id) the line came from.
    pub package: String,
    /// Process id, when the source line carries one.
    pub pid: Option<u32>,
    /// The message body.
    pub message: String,
}

impl LogEntry {
    /// A minimal entry with just a level, tag and message.
    pub fn new(level: LogLevel, tag: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            level,
            tag: tag.into(),
            package: String::new(),
            pid: None,
            message: message.into(),
        }
    }

    /// Set the originating package.
    pub fn with_package(mut self, package: impl Into<String>) -> Self {
        self.package = package.into();
        self
    }

    /// Set the originating process id.
    pub fn with_pid(mut self, pid: u32) -> Self {
        self.pid = Some(pid);
        self
    }
}

/// What one Logcat tab accepts.
///
/// All conditions must hold. The query is a plain substring search over tag,
/// package and message - not a regular expression - and is case-insensitive
/// unless [`case_sensitive`](LogcatFilter::case_sensitive) is set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogcatFilter {
    /// Free-text search over tag, package and message. Empty matches all.
    pub query: String,
    /// Exact tag, when limited.
    pub tag: Option<String>,
    /// Minimum severity; lower lines are dropped.
    pub min_level: LogLevel,
    /// Exact package, when limited.
    pub package: Option<String>,
    /// Exact process id, when limited.
    pub pid: Option<u32>,
    /// Whether `query` distinguishes upper and lower case.
    pub case_sensitive: bool,
}

impl Default for LogcatFilter {
    fn default() -> Self {
        Self {
            query: String::new(),
            tag: None,
            min_level: LogLevel::Verbose,
            package: None,
            pid: None,
            case_sensitive: false,
        }
    }
}

impl LogcatFilter {
    /// The permissive filter: every level, no tag, package, pid or query.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `entry` passes every condition.
    pub fn matches(&self, entry: &LogEntry) -> bool {
        if entry.level < self.min_level {
            return false;
        }
        if let Some(tag) = &self.tag {
            if &entry.tag != tag {
                return false;
            }
        }
        if let Some(package) = &self.package {
            if &entry.package != package {
                return false;
            }
        }
        if let Some(pid) = self.pid {
            if entry.pid != Some(pid) {
                return false;
            }
        }
        if self.query.is_empty() {
            return true;
        }
        let lowered = self.query.to_lowercase();
        let text_matches = |text: &str| {
            if self.case_sensitive {
                text.contains(&self.query)
            } else {
                text.to_lowercase().contains(&lowered)
            }
        };
        text_matches(&entry.tag) || text_matches(&entry.package) || text_matches(&entry.message)
    }

    /// Whether the filter accepts every entry (an empty query counts as all,
    /// so `case_sensitive` is irrelevant here).
    pub fn is_unfiltered(&self) -> bool {
        self.query.is_empty()
            && self.tag.is_none()
            && self.package.is_none()
            && self.pid.is_none()
            && self.min_level == LogLevel::Verbose
    }
}

/// One Logcat tab: a title, a filter, a pause flag and a bounded scrollback.
///
/// Read-only from the outside; the owning [`LogcatTabs`] performs every
/// mutation so the set's invariants (unique ids, one active tab) stay intact.
#[derive(Clone, Debug)]
pub struct LogcatTab {
    id: u64,
    title: String,
    filter: LogcatFilter,
    paused: bool,
    lines: VecDeque<LogEntry>,
    unread: usize,
    capacity: usize,
}

impl LogcatTab {
    fn new(id: u64, title: String, capacity: usize) -> Self {
        Self {
            id,
            title,
            filter: LogcatFilter::new(),
            paused: false,
            lines: VecDeque::new(),
            unread: 0,
            capacity,
        }
    }

    /// Stable id, unique within its set and never reused after a close.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Tab title shown in the tab strip.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The filter this tab applies to incoming lines.
    pub fn filter(&self) -> &LogcatFilter {
        &self.filter
    }

    /// Whether the tab currently ignores incoming lines.
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Lines received while this tab was not active and not yet looked at.
    pub fn unread(&self) -> usize {
        self.unread
    }

    /// Maximum number of lines kept.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Number of lines currently kept.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Whether no lines are kept.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The kept lines, oldest first.
    pub fn lines(&self) -> impl Iterator<Item = &LogEntry> {
        self.lines.iter()
    }

    /// The newest kept line, if any.
    pub fn newest(&self) -> Option<&LogEntry> {
        self.lines.back()
    }

    /// The oldest kept line, if any.
    pub fn oldest(&self) -> Option<&LogEntry> {
        self.lines.front()
    }

    fn accepts(&self, entry: &LogEntry) -> bool {
        !self.paused && self.filter.matches(entry)
    }

    fn push(&mut self, entry: &LogEntry, active: bool) {
        self.lines.push_back(entry.clone());
        while self.lines.len() > self.capacity {
            self.lines.pop_front();
        }
        if !active {
            self.unread += 1;
        }
    }
}

/// A set of Logcat tabs with exactly one active tab and at least one tab.
#[derive(Clone, Debug)]
pub struct LogcatTabs {
    tabs: Vec<LogcatTab>,
    active: usize,
    next_id: u64,
    capacity: usize,
    max_tabs: usize,
}

impl Default for LogcatTabs {
    fn default() -> Self {
        Self::new()
    }
}

impl LogcatTabs {
    /// A set with one tab named `Logcat` and the default scrollback.
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_CAPACITY)
    }

    /// A set with one tab and `capacity` lines of scrollback per tab.
    ///
    /// A capacity of zero is raised to one: a tab that can never hold a line
    /// would be useless.
    pub fn with_capacity(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            tabs: vec![LogcatTab::new(1, "Logcat".to_string(), capacity)],
            active: 0,
            next_id: 2,
            capacity,
            max_tabs: MAX_TABS,
        }
    }

    /// Number of open tabs, always at least one.
    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    /// Scrollback capacity per tab.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Maximum number of tabs this set may hold.
    pub fn max_tabs(&self) -> usize {
        self.max_tabs
    }

    /// The tabs in strip order.
    pub fn tabs(&self) -> impl Iterator<Item = &LogcatTab> {
        self.tabs.iter()
    }

    /// One tab by id.
    pub fn tab(&self, id: u64) -> Option<&LogcatTab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    /// The tab the user is looking at.
    pub fn active(&self) -> &LogcatTab {
        // Invariant: `tabs` is never empty and `active` is always in range.
        &self.tabs[self.active]
    }

    /// Id of the active tab.
    pub fn active_id(&self) -> u64 {
        self.active().id()
    }

    /// Position of the active tab in strip order.
    pub fn active_index(&self) -> usize {
        self.active
    }

    /// Make `index` active and mark it read. Out-of-range indices are ignored.
    fn activate(&mut self, index: usize) {
        if let Some(tab) = self.tabs.get_mut(index) {
            self.active = index;
            tab.unread = 0;
        }
    }

    /// Open a tab with a permissive filter and make it active.
    ///
    /// Returns the new id, or `None` when [`MAX_TABS`] is already reached.
    pub fn open_tab(&mut self) -> Option<u64> {
        self.open_tab_with(LogcatFilter::new())
    }

    /// Open a tab with `filter` and make it active.
    ///
    /// Returns the new id, or `None` when the tab limit is reached.
    pub fn open_tab_with(&mut self, filter: LogcatFilter) -> Option<u64> {
        if self.tabs.len() >= self.max_tabs {
            return None;
        }
        // Skip ids a restored session may already hold, so ids stay unique.
        let mut id = self.next_id;
        while self.tabs.iter().any(|tab| tab.id == id) {
            if id == u64::MAX {
                return None;
            }
            id += 1;
        }
        self.next_id = id.saturating_add(1);
        let title = format!("Logcat {id}");
        let mut tab = LogcatTab::new(id, title, self.capacity);
        tab.filter = filter;
        self.tabs.push(tab);
        self.activate(self.tabs.len() - 1);
        Some(id)
    }

    /// Close one tab. The last tab is never closed.
    ///
    /// When the closed tab was active, the next tab (or the previous one at
    /// the end) becomes active and is marked read.
    pub fn close_tab(&mut self, id: u64) -> bool {
        if self.tabs.len() <= 1 {
            return false;
        }
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return false;
        };
        let was_active = index == self.active;
        self.tabs.remove(index);
        if index < self.active {
            // The active tab shifted one slot left but stays active.
            self.active -= 1;
        } else if was_active {
            // Prefer the next tab, or the previous one when the last closed.
            self.activate(index.min(self.tabs.len() - 1));
        }
        true
    }

    /// Make the tab with `id` active and mark it read.
    pub fn select(&mut self, id: u64) -> bool {
        match self.tabs.iter().position(|tab| tab.id == id) {
            Some(index) => {
                self.activate(index);
                true
            }
            None => false,
        }
    }

    /// Activate the next tab, wrapping at the end. Returns its id.
    pub fn select_next(&mut self) -> u64 {
        self.activate((self.active + 1) % self.tabs.len());
        self.active_id()
    }

    /// Activate the previous tab, wrapping at the start. Returns its id.
    pub fn select_previous(&mut self) -> u64 {
        self.activate((self.active + self.tabs.len() - 1) % self.tabs.len());
        self.active_id()
    }

    /// Rename a tab. Empty or whitespace-only titles are rejected.
    pub fn rename(&mut self, id: u64, title: &str) -> bool {
        let title = title.trim();
        if title.is_empty() {
            return false;
        }
        match self.tabs.iter_mut().find(|tab| tab.id == id) {
            Some(tab) => {
                tab.title = title.to_string();
                true
            }
            None => false,
        }
    }

    /// Replace a tab's filter.
    pub fn set_filter(&mut self, id: u64, filter: LogcatFilter) -> bool {
        match self.tabs.iter_mut().find(|tab| tab.id == id) {
            Some(tab) => {
                tab.filter = filter;
                true
            }
            None => false,
        }
    }

    /// Pause or resume a tab.
    pub fn set_paused(&mut self, id: u64, paused: bool) -> bool {
        match self.tabs.iter_mut().find(|tab| tab.id == id) {
            Some(tab) => {
                tab.paused = paused;
                true
            }
            None => false,
        }
    }

    /// Flip a tab's pause flag. Returns the new state, or `None` for a bad id.
    pub fn toggle_paused(&mut self, id: u64) -> Option<bool> {
        let tab = self.tabs.iter_mut().find(|tab| tab.id == id)?;
        tab.paused = !tab.paused;
        Some(tab.paused)
    }

    /// Offer one line to every tab.
    ///
    /// A tab keeps the line when it is not paused and its filter matches. The
    /// active tab never accumulates unread lines; every other matching tab
    /// counts one. Scrollback drops the oldest lines beyond capacity.
    pub fn ingest(&mut self, entry: &LogEntry) {
        let active = self.active;
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            if tab.accepts(entry) {
                tab.push(entry, index == active);
            }
        }
    }

    /// Drop every line of one tab. Returns false for an unknown id.
    pub fn clear(&mut self, id: u64) -> bool {
        match self.tabs.iter_mut().find(|tab| tab.id == id) {
            Some(tab) => {
                tab.lines.clear();
                true
            }
            None => false,
        }
    }

    /// Drop every line of every tab.
    pub fn clear_all(&mut self) {
        for tab in &mut self.tabs {
            tab.lines.clear();
        }
    }

    /// Reset one tab's unread counter without selecting it.
    pub fn mark_read(&mut self, id: u64) -> bool {
        match self.tabs.iter_mut().find(|tab| tab.id == id) {
            Some(tab) => {
                tab.unread = 0;
                true
            }
            None => false,
        }
    }

    /// Unread count of one tab.
    pub fn unread(&self, id: u64) -> Option<usize> {
        self.tab(id).map(LogcatTab::unread)
    }

    /// Sum of all unread counters.
    pub fn unread_total(&self) -> usize {
        self.tabs.iter().map(LogcatTab::unread).sum()
    }

    /// Kept lines of one tab, oldest first.
    pub fn lines(&self, id: u64) -> Option<impl Iterator<Item = &LogEntry>> {
        self.tab(id).map(LogcatTab::lines)
    }

    /// Serialise the tab set for workspace restore.
    pub fn to_session_text(&self) -> String {
        let mut out = String::from("logcat-tabs 1\n");
        for tab in &self.tabs {
            let filter = &tab.filter;
            out.push_str(&format!(
                "tab id={} title={} level={} paused={} query={} tag={} package={} pid={} case={}\n",
                tab.id,
                quote(&tab.title),
                filter.min_level.letter(),
                u8::from(tab.paused),
                quote(&filter.query),
                opt_quote(&filter.tag),
                opt_quote(&filter.package),
                match filter.pid {
                    Some(pid) => pid.to_string(),
                    None => "-".to_string(),
                },
                u8::from(filter.case_sensitive),
            ));
        }
        out.push_str(&format!("active {}\n", self.active_id()));
        out
    }

    /// Restore a tab set from [`to_session_text`](Self::to_session_text) output.
    ///
    /// Tolerant by design: malformed lines are skipped, defaults fill missing
    /// fields and a file with no valid tab record yields one default tab. It
    /// never fails and never panics.
    pub fn from_session_text(text: &str) -> Self {
        let mut set = Self::new();
        let mut tabs: Vec<LogcatTab> = Vec::new();
        let mut active_id: Option<u64> = None;
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (record, rest) = match line.split_once(char::is_whitespace) {
                Some((record, rest)) => (record, rest),
                None => (line, ""),
            };
            match record {
                "tab" => {
                    let fields = parse_fields(rest);
                    if let Some(tab) = tab_from_fields(&fields, set.capacity) {
                        let duplicate = tabs.iter().any(|existing| existing.id == tab.id);
                        if !duplicate && tabs.len() < set.max_tabs {
                            tabs.push(tab);
                        }
                    }
                }
                "active" => active_id = rest.trim().parse::<u64>().ok(),
                _ => {}
            }
        }
        if tabs.is_empty() {
            return set;
        }
        set.next_id = tabs
            .iter()
            .map(|tab| tab.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        set.tabs = tabs;
        set.active = active_id
            .and_then(|id| set.tabs.iter().position(|tab| tab.id == id))
            .unwrap_or(0);
        set
    }
}

/// Build one tab from parsed `key=value` fields.
///
/// Returns `None` when the required `id` is missing or not a number.
fn tab_from_fields(fields: &[(String, String)], capacity: usize) -> Option<LogcatTab> {
    let mut id = None;
    let mut title = String::new();
    let mut filter = LogcatFilter::new();
    let mut paused = false;
    for (key, value) in fields {
        match key.as_str() {
            "id" => id = value.parse::<u64>().ok(),
            "title" => title = value.clone(),
            "level" => {
                filter.min_level =
                    LogLevel::from_letter(value.chars().next().unwrap_or('V')).unwrap_or_default()
            }
            "paused" => paused = truthy(value),
            "query" => filter.query = value.clone(),
            "tag" => filter.tag = optional(value),
            "package" => filter.package = optional(value),
            "pid" => filter.pid = value.parse::<u32>().ok(),
            "case" => filter.case_sensitive = truthy(value),
            _ => {}
        }
    }
    let id = id?;
    let title = if title.trim().is_empty() {
        format!("Logcat {id}")
    } else {
        title
    };
    let mut tab = LogcatTab::new(id, title, capacity);
    tab.filter = filter;
    tab.paused = paused;
    Some(tab)
}

/// Split `rest` into `key=value` pairs.
///
/// Values may be double-quoted to contain spaces; an unterminated quote runs
/// to the end of the input. Stray text without `=` becomes a key with an empty
/// value, which callers ignore as unknown.
fn parse_fields(rest: &str) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    let mut chars = rest.chars().peekable();
    loop {
        while matches!(chars.peek(), Some(c) if c.is_whitespace()) {
            chars.next();
        }
        if chars.peek().is_none() {
            break;
        }
        let mut key = String::new();
        while let Some(&c) = chars.peek() {
            if c == '=' || c.is_whitespace() {
                break;
            }
            key.push(c);
            chars.next();
        }
        if chars.peek() == Some(&'=') {
            chars.next();
        }
        let value = if chars.peek() == Some(&'"') {
            chars.next();
            parse_quoted(&mut chars)
        } else {
            let mut value = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                value.push(c);
                chars.next();
            }
            value
        };
        // Always made progress above, so this cannot loop forever.
        if !key.is_empty() {
            fields.push((key, value));
        }
    }
    fields
}

/// Read a quoted value after its opening quote, decoding backslash escapes.
///
/// The closing quote is consumed; EOF ends the value too. Unknown escapes keep
/// the escaped character (`\x` becomes `x`) instead of failing.
fn parse_quoted(chars: &mut Peekable<Chars<'_>>) -> String {
    let mut value = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('n') => value.push('\n'),
                Some('t') => value.push('\t'),
                Some('r') => value.push('\r'),
                Some('\\') => value.push('\\'),
                Some('"') => value.push('"'),
                Some(other) => value.push(other),
                None => break,
            },
            other => value.push(other),
        }
    }
    value
}

/// Quote a string for the session format.
fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Quote an optional string, using `-` for "no value".
fn opt_quote(value: &Option<String>) -> String {
    match value {
        Some(text) if !text.is_empty() => quote(text),
        _ => "-".to_string(),
    }
}

/// Interpret a session-format flag (`1`, `true`, `yes`, `on`).
fn truthy(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// `-` and the empty string mean "no value".
fn optional(value: &str) -> Option<String> {
    if value.is_empty() || value == "-" {
        None
    } else {
        Some(value.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(level: LogLevel, tag: &str, package: &str, pid: u32, message: &str) -> LogEntry {
        LogEntry {
            level,
            tag: tag.to_string(),
            package: package.to_string(),
            pid: Some(pid),
            message: message.to_string(),
        }
    }

    fn messages<'a>(lines: impl Iterator<Item = &'a LogEntry>) -> Vec<&'a str> {
        lines.map(|entry| entry.message.as_str()).collect()
    }

    #[test]
    fn new_set_has_one_active_tab() {
        let tabs = LogcatTabs::new();
        assert_eq!(tabs.tab_count(), 1);
        assert_eq!(tabs.active_id(), 1);
        assert_eq!(tabs.active().title(), "Logcat");
        assert!(tabs.active().filter().is_unfiltered());
        assert_eq!(tabs.unread_total(), 0);
    }

    #[test]
    fn open_tab_activates_it_and_ids_are_never_reused() {
        let mut tabs = LogcatTabs::new();
        assert_eq!(tabs.open_tab(), Some(2));
        assert_eq!(tabs.open_tab(), Some(3));
        assert_eq!(tabs.active_id(), 3);
        assert_eq!(tabs.active().title(), "Logcat 3");
        assert!(tabs.close_tab(3));
        assert_eq!(tabs.open_tab(), Some(4));
    }

    #[test]
    fn open_tab_stops_at_the_maximum() {
        let mut tabs = LogcatTabs::new();
        while tabs.tab_count() < MAX_TABS {
            assert!(tabs.open_tab().is_some());
        }
        assert_eq!(tabs.open_tab(), None);
        assert_eq!(tabs.tab_count(), MAX_TABS);
    }

    #[test]
    fn the_last_tab_cannot_be_closed() {
        let mut tabs = LogcatTabs::new();
        assert!(!tabs.close_tab(1));
        assert_eq!(tabs.tab_count(), 1);
        assert!(!tabs.close_tab(99));
    }

    #[test]
    fn closing_the_active_tab_activates_the_neighbour() {
        let mut tabs = LogcatTabs::new();
        tabs.open_tab();
        tabs.open_tab();
        assert_eq!(tabs.active_id(), 3);
        assert!(tabs.close_tab(3));
        assert_eq!(tabs.active_id(), 2);
        assert!(tabs.close_tab(2));
        assert_eq!(tabs.active_id(), 1);
    }

    #[test]
    fn closing_a_tab_before_the_active_one_keeps_the_active_tab() {
        let mut tabs = LogcatTabs::new();
        tabs.open_tab();
        let third = tabs.open_tab().unwrap();
        assert!(tabs.close_tab(1));
        assert_eq!(tabs.active_id(), third);
    }

    #[test]
    fn selection_walks_and_wraps() {
        let mut tabs = LogcatTabs::new();
        tabs.open_tab();
        tabs.open_tab();
        assert_eq!(tabs.select_next(), 1);
        assert_eq!(tabs.select_next(), 2);
        assert_eq!(tabs.select_previous(), 1);
        assert!(tabs.select(3));
        assert!(!tabs.select(42));
        assert_eq!(tabs.active_id(), 3);
    }

    #[test]
    fn rename_trims_and_rejects_empty_titles() {
        let mut tabs = LogcatTabs::new();
        assert!(tabs.rename(1, "  App main  "));
        assert_eq!(tabs.active().title(), "App main");
        assert!(!tabs.rename(1, "   "));
        assert_eq!(tabs.active().title(), "App main");
        assert!(!tabs.rename(99, "Nope"));
    }

    #[test]
    fn default_filter_accepts_everything() {
        let filter = LogcatFilter::new();
        assert!(filter.is_unfiltered());
        assert!(filter.matches(&LogEntry::default()));
        assert!(filter.matches(&entry(
            LogLevel::Assert,
            "Any",
            "com.example",
            1,
            "boom"
        )));
    }

    #[test]
    fn filter_combines_level_tag_package_pid_and_query() {
        let line = entry(LogLevel::Warn, "OkHttp", "com.example.app", 42, "slow request");
        let mut filter = LogcatFilter::new();
        assert!(filter.matches(&line));
        filter.min_level = LogLevel::Error;
        assert!(!filter.matches(&line));
        filter.min_level = LogLevel::Verbose;
        filter.tag = Some("OkHttp".to_string());
        filter.package = Some("com.example.app".to_string());
        filter.pid = Some(42);
        filter.query = "SLOW".to_string();
        assert!(filter.matches(&line));
        filter.pid = Some(7);
        assert!(!filter.matches(&line));
    }

    #[test]
    fn query_is_case_insensitive_until_asked() {
        let line = entry(LogLevel::Info, "OkHttp", "com.example", 1, "Timed Out");
        let mut filter = LogcatFilter::new();
        filter.query = "timed out".to_string();
        assert!(filter.matches(&line));
        filter.case_sensitive = true;
        assert!(!filter.matches(&line));
        filter.query = "Timed".to_string();
        assert!(filter.matches(&line));
    }

    #[test]
    fn two_tabs_watch_two_processes_in_parallel() {
        let mut tabs = LogcatTabs::new();
        let second = tabs.open_tab().unwrap();
        assert!(tabs.set_filter(
            1,
            LogcatFilter {
                package: Some("com.example.one".to_string()),
                ..LogcatFilter::new()
            }
        ));
        assert!(tabs.set_filter(
            second,
            LogcatFilter {
                package: Some("com.example.two".to_string()),
                ..LogcatFilter::new()
            }
        ));
        tabs.ingest(&entry(LogLevel::Info, "One", "com.example.one", 11, "from one"));
        tabs.ingest(&entry(LogLevel::Info, "Two", "com.example.two", 22, "from two"));
        tabs.ingest(&entry(
            LogLevel::Info,
            "Other",
            "com.example.three",
            33,
            "elsewhere",
        ));
        assert_eq!(messages(tabs.lines(1).unwrap()), vec!["from one"]);
        assert_eq!(messages(tabs.lines(second).unwrap()), vec!["from two"]);
        // The active tab is read; the background one accumulated a line.
        assert_eq!(tabs.unread(second), Some(0));
        assert_eq!(tabs.unread(1), Some(1));
    }

    #[test]
    fn paused_tab_ignores_lines_until_resumed() {
        let mut tabs = LogcatTabs::new();
        let id = tabs.active_id();
        assert!(tabs.set_paused(id, true));
        tabs.ingest(&entry(LogLevel::Info, "Tag", "pkg", 1, "while paused"));
        assert!(tabs.active().lines().next().is_none());
        assert_eq!(tabs.toggle_paused(id), Some(false));
        tabs.ingest(&entry(LogLevel::Info, "Tag", "pkg", 1, "after resume"));
        assert_eq!(messages(tabs.lines(id).unwrap()), vec!["after resume"]);
    }

    #[test]
    fn buffer_is_bounded_and_keeps_the_newest_lines() {
        let mut tabs = LogcatTabs::with_capacity(2);
        for message in ["one", "two", "three"] {
            tabs.ingest(&entry(LogLevel::Info, "Tag", "pkg", 1, message));
        }
        assert_eq!(tabs.active().line_count(), 2);
        assert_eq!(messages(tabs.lines(1).unwrap()), vec!["two", "three"]);
        assert_eq!(tabs.active().newest().unwrap().message, "three");
        assert_eq!(tabs.active().oldest().unwrap().message, "two");
    }

    #[test]
    fn unread_resets_on_select_or_mark_read() {
        let mut tabs = LogcatTabs::new();
        let second = tabs.open_tab().unwrap();
        tabs.select(1);
        tabs.ingest(&entry(LogLevel::Info, "Tag", "pkg", 1, "background"));
        assert_eq!(tabs.unread(second), Some(1));
        assert!(tabs.mark_read(second));
        assert_eq!(tabs.unread(second), Some(0));
        tabs.ingest(&entry(LogLevel::Info, "Tag", "pkg", 1, "again"));
        assert_eq!(tabs.unread(second), Some(1));
        tabs.select(second);
        assert_eq!(tabs.unread(second), Some(0));
    }

    #[test]
    fn clear_empties_one_tab_or_all() {
        let mut tabs = LogcatTabs::new();
        let second = tabs.open_tab().unwrap();
        tabs.ingest(&entry(LogLevel::Info, "Tag", "pkg", 1, "line"));
        assert!(tabs.clear(1));
        assert_eq!(tabs.tab(1).unwrap().line_count(), 0);
        assert_eq!(tabs.tab(second).unwrap().line_count(), 1);
        tabs.clear_all();
        assert_eq!(tabs.tab(second).unwrap().line_count(), 0);
        assert!(!tabs.clear(99));
    }

    #[test]
    fn session_text_round_trips() {
        let mut tabs = LogcatTabs::new();
        assert!(tabs.rename(1, "App \"main\"\nlog"));
        let network = tabs.open_tab().unwrap();
        assert!(tabs.rename(network, "Network\tlog"));
        let filter = LogcatFilter {
            query: "timeout".to_string(),
            tag: Some("OkHttp".to_string()),
            min_level: LogLevel::Debug,
            package: Some("com.example".to_string()),
            pid: Some(4321),
            case_sensitive: true,
        };
        assert!(tabs.set_filter(network, filter.clone()));
        assert!(tabs.set_paused(network, true));

        let restored = LogcatTabs::from_session_text(&tabs.to_session_text());
        assert_eq!(restored.tab_count(), 2);
        assert_eq!(restored.active_id(), network);
        assert_eq!(restored.tab(1).unwrap().title(), "App \"main\"\nlog");
        assert_eq!(restored.tab(network).unwrap().title(), "Network\tlog");
        assert_eq!(restored.tab(network).unwrap().filter(), &filter);
        assert!(restored.tab(network).unwrap().is_paused());
        assert!(!restored.tab(1).unwrap().is_paused());
    }

    #[test]
    fn session_parser_survives_malformed_input() {
        let text = "not a header\n\
                    tab\n\
                    tab id=abc title=Broken\n\
                    tab id=2 level=Z pid=oops paused=maybe title=\"unterminated\n\
                    tab id=2 title=Duplicate\n\
                    tab id=3 title=Fine extra=ignored\n\
                    active nonsense\n\
                    ???\n";
        let tabs = LogcatTabs::from_session_text(text);
        assert_eq!(tabs.tab_count(), 2);
        assert_eq!(tabs.tab(2).unwrap().title(), "unterminated");
        assert_eq!(tabs.tab(2).unwrap().filter().min_level, LogLevel::Verbose);
        assert_eq!(tabs.tab(2).unwrap().filter().pid, None);
        assert_eq!(tabs.tab(3).unwrap().title(), "Fine");
        // An unparsable active id falls back to the first tab.
        assert_eq!(tabs.active_id(), 2);
    }

    #[test]
    fn session_parser_defaults_when_nothing_is_valid() {
        for text in ["", "logcat-tabs 1\n", "tab id=x\n", "\u{0}\u{0}\u{0}"] {
            let tabs = LogcatTabs::from_session_text(text);
            assert_eq!(tabs.tab_count(), 1);
            assert_eq!(tabs.active_id(), 1);
        }
    }

    #[test]
    fn session_parser_accepts_crlf_comments_and_missing_header() {
        let text = "# restored from the last session\r\n\
                    tab id=7 title=\"A\" level=W\r\n\
                    active 7\r\n";
        let tabs = LogcatTabs::from_session_text(text);
        assert_eq!(tabs.active_id(), 7);
        assert_eq!(tabs.tab(7).unwrap().title(), "A");
        assert_eq!(tabs.tab(7).unwrap().filter().min_level, LogLevel::Warn);
    }

    #[test]
    fn session_parser_clamps_to_the_tab_limit() {
        let mut text = String::new();
        for id in 1..=20 {
            text.push_str(&format!("tab id={id} title=\"T{id}\"\n"));
        }
        let tabs = LogcatTabs::from_session_text(&text);
        assert_eq!(tabs.tab_count(), MAX_TABS);
        assert_eq!(tabs.tab(1).unwrap().title(), "T1");
        assert_eq!(tabs.tab(MAX_TABS as u64).unwrap().title(), "T12");
    }

    #[test]
    fn level_letters_round_trip() {
        for level in LogLevel::ALL {
            assert_eq!(LogLevel::from_letter(level.letter()), Some(level));
            assert_eq!(LogLevel::from_letter(level.letter().to_ascii_lowercase()), Some(level));
        }
        assert_eq!(LogLevel::from_letter('Z'), None);
        assert_eq!(LogLevel::from_letter('é'), None);
        assert_eq!(LogLevel::Verbose.label(), "Verbose");
        assert!(LogLevel::Verbose < LogLevel::Assert);
    }
}
