//! Pinned editor tabs (RS-011).
//!
//! An editor document tab can be pinned: pinned tabs sort to the front of the
//! strip and survive bulk close actions, so a reference file stays open while
//! the user closes everything else. A plain close of a pinned tab is refused -
//! the caller must unpin it or ask for an explicit forced close - which keeps a
//! stray keyboard shortcut from silently dropping the anchor.
//!
//! The module owns the tab-strip model (order, pin state, active tab, id
//! allocation) and the session format used to persist it:
//!
//! ```text
//! active 2
//! tab 1 p MainActivity.kt
//! tab 2 - MainActivityTest.kt
//! ```
//!
//! - `active <id>` names the focused tab. It is optional, and an id that is not
//!   a tab leaves the strip with no active tab.
//! - `tab <id> <flag> <title>` declares a tab. `<flag>` is `p` for pinned or
//!   `-` for a normal tab. `<title>` is the rest of the line, so it may contain
//!   spaces; surrounding whitespace is trimmed and a title is always
//!   single-line (line breaks in a title become spaces).
//! - Blank lines and lines starting with `#` are ignored. Unknown records,
//!   unparsable ids and duplicate ids are skipped, so a truncated or
//!   hand-edited session loads what it can and never fails.
//!
//! Invariant: `tabs` is kept in display order - pinned tabs first, then normal
//! tabs - and the relative order inside each block is preserved.

/// One editor document tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorTab {
    pub id: u64,
    pub title: String,
    pub pinned: bool,
}

/// What a single [`TabStrip::close`] request did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseResult {
    /// The tab was closed and is returned.
    Closed(EditorTab),
    /// The tab is pinned; unpin it or use [`TabStrip::force_close`].
    RefusedPinned,
    /// No tab has that id.
    NotFound,
}

/// Editor document tabs with pin state, an active tab and session parsing.
#[derive(Debug, Clone, Default)]
pub struct TabStrip {
    /// Always in display order: pinned first, relative order preserved.
    tabs: Vec<EditorTab>,
    active: Option<u64>,
    /// Next id to try; ids are never reused while the strip lives.
    next_id: u64,
}

/// Flatten a caller-supplied title to one trimmed line.
///
/// A tab title is a label, not a document: line breaks would corrupt the
/// line-oriented session format, so they become spaces.
fn one_line(title: &str) -> String {
    let flat: String = title
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    flat.trim().to_string()
}

/// Split the first whitespace-delimited word off `text`.
///
/// Returns the word and the remainder with leading whitespace removed, or
/// `None` when `text` has no word at all.
fn split_word(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    if text.is_empty() {
        return None;
    }
    match text.find(char::is_whitespace) {
        Some(index) => Some((&text[..index], text[index..].trim_start())),
        None => Some((text, "")),
    }
}

/// Body of a record line, e.g. `tab 1 p A` with keyword `tab` gives `1 p A`.
///
/// The keyword must be followed by whitespace (or be the whole line), so
/// `table` is not read as a `tab` record.
fn record_body<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(keyword)?;
    if rest.is_empty() {
        return Some("");
    }
    let mut chars = rest.chars();
    match chars.next() {
        Some(first) if first.is_whitespace() => Some(chars.as_str().trim_start()),
        _ => None,
    }
}

/// Parse the body of a `tab` record: `<id> <flag> <title>`.
fn parse_tab_record(body: &str) -> Option<EditorTab> {
    let (id_text, rest) = split_word(body)?;
    let id = id_text.parse::<u64>().ok()?;
    let (flag, title) = split_word(rest)?;
    let pinned = match flag {
        "p" => true,
        "-" => false,
        _ => return None,
    };
    Some(EditorTab {
        id,
        title: title.trim().to_string(),
        pinned,
    })
}

impl TabStrip {
    pub fn new() -> Self {
        Self::default()
    }

    /// All tabs in display order (pinned block first).
    pub fn tabs(&self) -> &[EditorTab] {
        &self.tabs
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// The tab with `id`, wherever it sits in the strip.
    pub fn tab(&self, id: u64) -> Option<&EditorTab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    /// Id of the focused tab.
    pub fn active(&self) -> Option<u64> {
        self.active
    }

    /// The focused tab itself.
    pub fn active_tab(&self) -> Option<&EditorTab> {
        self.active.and_then(|id| self.tab(id))
    }

    /// How many tabs are pinned.
    pub fn pinned_count(&self) -> usize {
        self.tabs.iter().filter(|tab| tab.pinned).count()
    }

    /// Ids of the pinned tabs in display order.
    pub fn pinned_ids(&self) -> Vec<u64> {
        self.tabs
            .iter()
            .filter(|tab| tab.pinned)
            .map(|tab| tab.id)
            .collect()
    }

    /// Whether the tab with `id` exists and is pinned.
    pub fn is_pinned(&self, id: u64) -> bool {
        self.tab(id).map_or(false, |tab| tab.pinned)
    }

    /// First unused id at or after `next_id`.
    ///
    /// Wraps around when the counter reaches `u64::MAX`, so a session that
    /// contains the maximum id still opens new tabs without overflowing.
    fn fresh_id(&self) -> u64 {
        let start = self.next_id;
        if self.tab(start).is_none() {
            return start;
        }
        (0..)
            .map(|offset| start.wrapping_add(offset))
            .find(|id| self.tab(*id).is_none())
            .unwrap_or(start)
    }

    /// Open a new tab titled `title`, make it active and return its id.
    pub fn open(&mut self, title: &str) -> u64 {
        let id = self.fresh_id();
        self.next_id = id.wrapping_add(1);
        self.tabs.push(EditorTab {
            id,
            title: one_line(title),
            pinned: false,
        });
        self.active = Some(id);
        id
    }

    /// Open a tab with an explicit id, e.g. when restoring a split group.
    ///
    /// Returns false when `id` is already open; ids are never reused. A
    /// successful call also makes the tab active and reserves the id space up
    /// to `id`.
    pub fn open_with(&mut self, id: u64, title: &str) -> bool {
        if self.tab(id).is_some() {
            return false;
        }
        self.tabs.push(EditorTab {
            id,
            title: one_line(title),
            pinned: false,
        });
        self.next_id = self.next_id.max(id.wrapping_add(1));
        self.active = Some(id);
        true
    }

    /// Focus the tab with `id`. Returns false when it does not exist.
    pub fn activate(&mut self, id: u64) -> bool {
        if self.tab(id).is_none() {
            return false;
        }
        self.active = Some(id);
        true
    }

    /// Stable partition: pinned first, relative order preserved.
    fn normalize(&mut self) {
        // `sort_by_key` is stable, so equal keys keep their input order.
        self.tabs.sort_by_key(|tab| !tab.pinned);
    }

    /// Set the pin state of a tab. Returns false when the tab is missing or
    /// already in that state.
    pub fn set_pinned(&mut self, id: u64, pinned: bool) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return false;
        };
        if tab.pinned == pinned {
            return false;
        }
        tab.pinned = pinned;
        self.normalize();
        true
    }

    /// Pin a tab. Returns false when it is missing or already pinned.
    pub fn pin(&mut self, id: u64) -> bool {
        self.set_pinned(id, true)
    }

    /// Unpin a tab. Returns false when it is missing or not pinned.
    pub fn unpin(&mut self, id: u64) -> bool {
        self.set_pinned(id, false)
    }

    /// Flip the pin state. Returns the new state, or `None` for a missing tab.
    pub fn toggle_pin(&mut self, id: u64) -> Option<bool> {
        let pinned = !self.tab(id)?.pinned;
        self.set_pinned(id, pinned);
        Some(pinned)
    }

    /// Unpin every tab and return how many changed.
    pub fn unpin_all(&mut self) -> usize {
        let count = self.pinned_count();
        for tab in &mut self.tabs {
            tab.pinned = false;
        }
        count
    }

    /// After removing `tabs[index]`, move focus to the tab that took its place
    /// (or the last one) when the removed tab was active.
    fn repair_active_after_removal(&mut self, index: usize, removed: u64) {
        if self.active != Some(removed) {
            return;
        }
        self.active = self
            .tabs
            .get(index)
            .or_else(|| self.tabs.last())
            .map(|tab| tab.id);
    }

    /// After a bulk close, keep focus if it still exists, else prefer `keep`,
    /// else fall back to the first remaining tab.
    fn repair_active_after_bulk(&mut self, keep: Option<u64>) {
        if self.active.map_or(false, |id| self.tab(id).is_some()) {
            return;
        }
        self.active = keep
            .filter(|id| self.tab(*id).is_some())
            .or_else(|| self.tabs.first().map(|tab| tab.id));
    }

    /// Close a normal tab. A pinned tab is refused, never closed silently.
    pub fn close(&mut self, id: u64) -> CloseResult {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return CloseResult::NotFound;
        };
        if self.tabs[index].pinned {
            return CloseResult::RefusedPinned;
        }
        let tab = self.tabs.remove(index);
        self.repair_active_after_removal(index, id);
        CloseResult::Closed(tab)
    }

    /// Close a tab regardless of pin state. Returns the closed tab.
    pub fn force_close(&mut self, id: u64) -> Option<EditorTab> {
        let index = self.tabs.iter().position(|tab| tab.id == id)?;
        let tab = self.tabs.remove(index);
        self.repair_active_after_removal(index, id);
        Some(tab)
    }

    /// Close every normal tab except `keep`; pinned tabs always survive.
    ///
    /// Returns the closed tabs in display order.
    pub fn close_others(&mut self, keep: u64) -> Vec<EditorTab> {
        let mut closed = Vec::new();
        let mut index = 0;
        while index < self.tabs.len() {
            if self.tabs[index].id != keep && !self.tabs[index].pinned {
                closed.push(self.tabs.remove(index));
            } else {
                index += 1;
            }
        }
        self.repair_active_after_bulk(Some(keep));
        closed
    }

    /// Close every normal tab; pinned tabs stay open.
    ///
    /// Returns the closed tabs in display order. Focus moves to the first
    /// surviving tab when the active tab was closed.
    pub fn close_all(&mut self) -> Vec<EditorTab> {
        let mut closed = Vec::new();
        let mut index = 0;
        while index < self.tabs.len() {
            if self.tabs[index].pinned {
                index += 1;
            } else {
                closed.push(self.tabs.remove(index));
            }
        }
        self.repair_active_after_bulk(None);
        closed
    }

    /// One-line status such as `3 tab(s), 1 pinned, active 2`.
    pub fn summary(&self) -> String {
        let active = match self.active {
            Some(id) => id.to_string(),
            None => "none".to_string(),
        };
        format!(
            "{} tab(s), {} pinned, active {}",
            self.tabs.len(),
            self.pinned_count(),
            active
        )
    }

    /// Render the session format described in the module docs.
    ///
    /// Records are written in display order and always end with a newline.
    pub fn serialize(&self) -> String {
        let mut out = String::new();
        if let Some(active) = self.active {
            out.push_str(&format!("active {active}\n"));
        }
        for tab in &self.tabs {
            let flag = if tab.pinned { "p" } else { "-" };
            out.push_str(&format!("tab {} {} {}\n", tab.id, flag, tab.title));
        }
        out
    }

    /// Read a session written by [`TabStrip::serialize`].
    ///
    /// Never fails: malformed records are skipped and the rest is loaded.
    pub fn parse(text: &str) -> Self {
        let mut strip = TabStrip::new();
        let mut active = None;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(body) = record_body(line, "active") {
                if let Some(word) = body.split_whitespace().next() {
                    if let Ok(id) = word.parse::<u64>() {
                        active = Some(id);
                    }
                }
            } else if let Some(body) = record_body(line, "tab") {
                if let Some(tab) = parse_tab_record(body) {
                    // A duplicated id would make `tab(id)` ambiguous; the
                    // first record wins so the file is read top to bottom.
                    if strip.tab(tab.id).is_none() {
                        strip.tabs.push(tab);
                    }
                }
            }
        }
        strip.next_id = strip
            .tabs
            .iter()
            .map(|tab| tab.id)
            .max()
            .map_or(0, |id| id.saturating_add(1));
        strip.normalize();
        strip.active = active.filter(|id| strip.tab(*id).is_some());
        strip
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(strip: &TabStrip) -> Vec<u64> {
        strip.tabs().iter().map(|tab| tab.id).collect()
    }

    fn strip_with(titles: &[&str]) -> TabStrip {
        let mut strip = TabStrip::new();
        for title in titles {
            strip.open(title);
        }
        strip
    }

    #[test]
    fn open_assigns_unique_ids_and_activates_the_new_tab() {
        let mut strip = TabStrip::new();
        assert_eq!(strip.open("MainActivity.kt"), 0);
        assert_eq!(strip.open("MainActivityTest.kt"), 1);
        assert_eq!(ids(&strip), vec![0, 1]);
        assert_eq!(strip.active(), Some(1));
        assert_eq!(
            strip.active_tab().map(|tab| tab.title.as_str()),
            Some("MainActivityTest.kt")
        );
    }

    #[test]
    fn ids_are_not_reused_after_a_close() {
        let mut strip = strip_with(&["a", "b"]);
        assert!(matches!(strip.close(0), CloseResult::Closed(_)));
        assert_eq!(strip.open("c"), 2);
        assert_eq!(ids(&strip), vec![1, 2]);
    }

    #[test]
    fn open_with_rejects_a_duplicate_id_and_reserves_the_id_space() {
        let mut strip = TabStrip::new();
        assert!(strip.open_with(7, "seven"));
        assert!(!strip.open_with(7, "again"));
        assert_eq!(strip.open("eight"), 8);
        assert_eq!(strip.tab(7).map(|tab| tab.title.as_str()), Some("seven"));
    }

    #[test]
    fn activate_unknown_id_changes_nothing() {
        let mut strip = strip_with(&["a"]);
        assert!(strip.activate(0));
        assert!(!strip.activate(9));
        assert_eq!(strip.active(), Some(0));
    }

    #[test]
    fn pinning_keeps_pinned_tabs_first_in_their_original_order() {
        let mut strip = strip_with(&["a", "b", "c"]);
        assert!(strip.pin(1));
        assert_eq!(ids(&strip), vec![1, 0, 2]);
        assert!(strip.pin(2));
        assert_eq!(ids(&strip), vec![1, 2, 0]);
        assert_eq!(strip.pinned_ids(), vec![1, 2]);
        assert_eq!(strip.pinned_count(), 2);
        assert!(strip.is_pinned(2));
        assert!(!strip.is_pinned(0));
    }

    #[test]
    fn pinning_an_already_pinned_tab_is_a_no_op() {
        let mut strip = strip_with(&["a"]);
        assert!(strip.pin(0));
        assert!(!strip.pin(0));
        assert!(!strip.pin(99));
        assert!(!strip.unpin(99));
    }

    #[test]
    fn unpinning_moves_the_tab_to_the_start_of_the_unpinned_block() {
        let mut strip = strip_with(&["a", "b", "c"]);
        strip.pin(2);
        strip.pin(0);
        assert_eq!(ids(&strip), vec![2, 0, 1]);
        assert!(strip.unpin(2));
        assert_eq!(ids(&strip), vec![0, 2, 1]);
    }

    #[test]
    fn toggle_pin_reports_the_new_state() {
        let mut strip = strip_with(&["a"]);
        assert_eq!(strip.toggle_pin(0), Some(true));
        assert_eq!(strip.toggle_pin(0), Some(false));
        assert_eq!(strip.toggle_pin(5), None);
    }

    #[test]
    fn a_pinned_tab_refuses_a_plain_close() {
        let mut strip = strip_with(&["a", "b"]);
        strip.pin(0);
        assert_eq!(strip.close(0), CloseResult::RefusedPinned);
        assert_eq!(strip.len(), 2);
        assert_eq!(strip.close(9), CloseResult::NotFound);
    }

    #[test]
    fn force_close_removes_a_pinned_tab() {
        let mut strip = strip_with(&["a", "b"]);
        strip.pin(0);
        assert_eq!(
            strip.force_close(0),
            Some(EditorTab {
                id: 0,
                title: "a".to_string(),
                pinned: true,
            })
        );
        assert_eq!(ids(&strip), vec![1]);
        assert_eq!(strip.force_close(0), None);
    }

    #[test]
    fn closing_the_active_tab_selects_the_following_tab_then_the_previous() {
        let mut strip = strip_with(&["a", "b", "c"]);
        strip.activate(1);
        assert!(matches!(strip.close(1), CloseResult::Closed(_)));
        assert_eq!(strip.active(), Some(2));
        assert!(matches!(strip.close(2), CloseResult::Closed(_)));
        assert_eq!(strip.active(), Some(0));
        assert!(matches!(strip.close(0), CloseResult::Closed(_)));
        assert_eq!(strip.active(), None);
        assert!(strip.is_empty());
    }

    #[test]
    fn closing_an_inactive_tab_keeps_the_active_one() {
        let mut strip = strip_with(&["a", "b", "c"]);
        strip.activate(0);
        assert!(matches!(strip.close(2), CloseResult::Closed(_)));
        assert_eq!(strip.active(), Some(0));
    }

    #[test]
    fn close_others_keeps_pinned_tabs_and_the_named_tab() {
        let mut strip = strip_with(&["a", "b", "c", "d"]);
        strip.pin(0);
        let closed: Vec<u64> = strip.close_others(2).iter().map(|tab| tab.id).collect();
        assert_eq!(closed, vec![1, 3]);
        assert_eq!(ids(&strip), vec![0, 2]);
        assert_eq!(strip.active(), Some(2));
    }

    #[test]
    fn close_all_keeps_only_pinned_tabs() {
        let mut strip = strip_with(&["a", "b", "c"]);
        strip.pin(1);
        let closed: Vec<u64> = strip.close_all().iter().map(|tab| tab.id).collect();
        assert_eq!(closed, vec![0, 2]);
        assert_eq!(ids(&strip), vec![1]);
        assert_eq!(strip.active(), Some(1));
    }

    #[test]
    fn unpin_all_unpins_every_tab_and_keeps_order() {
        let mut strip = strip_with(&["a", "b", "c"]);
        strip.pin(2);
        strip.pin(0);
        assert_eq!(ids(&strip), vec![2, 0, 1]);
        assert_eq!(strip.unpin_all(), 2);
        assert_eq!(strip.pinned_count(), 0);
        assert_eq!(ids(&strip), vec![2, 0, 1]);
        assert_eq!(strip.unpin_all(), 0);
    }

    #[test]
    fn serialize_round_trips_through_parse() {
        let mut strip = strip_with(&["MainActivity.kt", "MainActivityTest.kt", "README.md"]);
        strip.pin(2);
        strip.activate(0);
        let text = strip.serialize();
        assert_eq!(
            text,
            "active 0\ntab 2 p README.md\ntab 0 - MainActivity.kt\ntab 1 - MainActivityTest.kt\n"
        );
        let mut restored = TabStrip::parse(&text);
        assert_eq!(restored.tabs(), strip.tabs());
        assert_eq!(restored.active(), Some(0));
        // Restored ids must not be handed out a second time.
        assert_eq!(restored.open("new.kt"), 3);
    }

    #[test]
    fn titles_with_spaces_and_unicode_round_trip() {
        let mut strip = TabStrip::new();
        strip.open("  héllo wörld 🌍.kt  ");
        assert_eq!(strip.tab(0).map(|tab| tab.title.as_str()), Some("héllo wörld 🌍.kt"));
        let restored = TabStrip::parse(&strip.serialize());
        assert_eq!(restored.tabs(), strip.tabs());
    }

    #[test]
    fn a_title_with_line_breaks_stays_single_line() {
        let mut strip = TabStrip::new();
        strip.open("first\nsecond\r\nthird");
        let title = &strip.tab(0).unwrap().title;
        assert!(!title.contains('\n'));
        assert!(!title.contains('\r'));
        assert_eq!(title, "first second  third");
        let restored = TabStrip::parse(&strip.serialize());
        assert_eq!(restored.tabs(), strip.tabs());
    }

    #[test]
    fn parse_skips_malformed_records_without_panicking() {
        let text = r#"
# session
tab
tab x p Broken.kt
tab 1 q WrongFlag.kt
tab 2 p Pinned.kt
tab 3 -
active
active x
active 99
unknown 7
tab 999999999999999999999999 - Overflow.kt
"#;
        let strip = TabStrip::parse(text);
        assert_eq!(ids(&strip), vec![2, 3]);
        assert_eq!(strip.active(), None);
        assert_eq!(strip.tab(2).map(|tab| tab.title.as_str()), Some("Pinned.kt"));
        assert_eq!(strip.tab(3).map(|tab| tab.title.as_str()), Some(""));
    }

    #[test]
    fn parse_keeps_the_first_of_duplicate_ids() {
        let strip = TabStrip::parse("tab 1 p First\ntab 1 - Second\n");
        assert_eq!(strip.len(), 1);
        assert_eq!(strip.tab(1).map(|tab| tab.title.as_str()), Some("First"));
    }

    #[test]
    fn parse_resolves_active_only_when_the_tab_exists() {
        let strip = TabStrip::parse("active 7\ntab 1 - A\n");
        assert_eq!(strip.active(), None);
        let strip = TabStrip::parse("tab 1 - A\nactive 1\n");
        assert_eq!(strip.active(), Some(1));
    }

    #[test]
    fn parse_of_empty_text_is_an_empty_strip() {
        let strip = TabStrip::parse("");
        assert!(strip.is_empty());
        assert_eq!(strip.active(), None);
        assert_eq!(strip.serialize(), "");
    }

    #[test]
    fn huge_ids_do_not_overflow_the_id_counter() {
        let mut strip = TabStrip::parse("tab 18446744073709551615 - Max\n");
        assert_eq!(strip.len(), 1);
        let id = strip.open("next");
        assert_ne!(id, u64::MAX);
        assert_eq!(strip.len(), 2);
    }

    #[test]
    fn summary_counts_tabs_and_pins() {
        let mut strip = strip_with(&["a", "b"]);
        assert_eq!(strip.summary(), "2 tab(s), 0 pinned, active 1");
        strip.pin(0);
        assert_eq!(strip.summary(), "2 tab(s), 1 pinned, active 1");
        let empty = TabStrip::new();
        assert_eq!(empty.summary(), "0 tab(s), 0 pinned, active none");
    }
}
