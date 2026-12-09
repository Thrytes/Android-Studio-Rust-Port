//! Clipboard ring for paste-from-history (Ctrl+Shift+V).
//!
//! Entries are kept newest first. Pushing text that is already in the ring
//! moves that entry to the front instead of adding a duplicate, so the ring is
//! a most-recently-used list rather than a plain log.

/// A bounded, deduplicated clipboard history.
pub struct ClipHistory {
    /// Newest entry first.
    entries: Vec<String>,
    /// Maximum number of entries kept. Always at least one.
    capacity: usize,
}

impl ClipHistory {
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: Vec::new(),
            // A zero-capacity ring could never hold anything, so keep one.
            capacity: capacity.max(1),
        }
    }

    /// Add `text` to the front of the ring.
    pub fn push(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self
            .entries
            .first()
            .is_some_and(|newest| newest.as_str() == text)
        {
            return;
        }

        // An older copy becomes the newest entry rather than a duplicate.
        if let Some(index) = self
            .entries
            .iter()
            .position(|entry| entry.as_str() == text)
        {
            let existing = self.entries.remove(index);
            self.entries.insert(0, existing);
            return;
        }

        self.entries.insert(0, text.to_owned());
        self.entries.truncate(self.capacity);
    }

    /// Entries in paste order: newest first.
    pub fn entries(&self) -> &[String] {
        &self.entries
    }

    /// Remove the entry at `index`, returning it when the index is valid.
    pub fn remove(&mut self, index: usize) -> Option<String> {
        if index >= self.entries.len() {
            return None;
        }
        Some(self.entries.remove(index))
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(history: &ClipHistory) -> Vec<&str> {
        history.entries().iter().map(String::as_str).collect()
    }

    #[test]
    fn entries_are_newest_first() {
        let mut history = ClipHistory::new(4);
        history.push("one");
        history.push("two");
        history.push("three");
        assert_eq!(texts(&history), vec!["three", "two", "one"]);
    }

    #[test]
    fn newest_duplicate_is_ignored() {
        let mut history = ClipHistory::new(4);
        history.push("same");
        history.push("same");
        assert_eq!(texts(&history), vec!["same"]);
    }

    #[test]
    fn older_duplicate_moves_to_front() {
        let mut history = ClipHistory::new(4);
        history.push("a");
        history.push("b");
        history.push("c");
        history.push("a");
        assert_eq!(texts(&history), vec!["a", "c", "b"]);
    }

    #[test]
    fn capacity_trims_the_oldest_entry() {
        let mut history = ClipHistory::new(2);
        history.push("a");
        history.push("b");
        history.push("c");
        assert_eq!(texts(&history), vec!["c", "b"]);
    }

    #[test]
    fn empty_text_is_ignored() {
        let mut history = ClipHistory::new(4);
        history.push("");
        history.push("kept");
        history.push("");
        assert_eq!(texts(&history), vec!["kept"]);
    }

    #[test]
    fn remove_returns_entry_and_rejects_out_of_range() {
        let mut history = ClipHistory::new(4);
        history.push("a");
        history.push("b");
        history.push("c");

        assert_eq!(history.remove(1), Some("b".to_string()));
        assert_eq!(texts(&history), vec!["c", "a"]);
        assert_eq!(history.remove(2), None);
        assert_eq!(texts(&history), vec!["c", "a"]);
    }

    #[test]
    fn clear_empties_the_ring() {
        let mut history = ClipHistory::new(4);
        history.push("a");
        history.push("b");
        history.clear();
        assert!(history.entries().is_empty());
    }

    #[test]
    fn zero_capacity_is_clamped_to_one() {
        let mut history = ClipHistory::new(0);
        history.push("first");
        history.push("second");
        assert_eq!(texts(&history), vec!["second"]);
    }
}
