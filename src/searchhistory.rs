//! Bounded most-recently-used find queries.
//!
//! The find bar recalls earlier searches with Up/Down, newest first. Pushing
//! the same query again moves it to the front instead of adding a duplicate,
//! and the oldest entries fall off once the capacity is reached.

#[derive(Clone, Debug)]
pub struct SearchHistory {
    capacity: usize,
    entries: Vec<String>,
}

impl SearchHistory {
    pub fn new(capacity: usize) -> Self {
        Self {
            // A zero capacity would make every pushed query disappear, so
            // clamp to one slot instead.
            capacity: capacity.max(1),
            entries: Vec::new(),
        }
    }

    pub fn push(&mut self, query: &str) {
        // Whitespace-only queries carry nothing to recall; pressing Enter on
        // an empty find field should not pollute the history.
        if query.trim().is_empty() {
            return;
        }
        // Repeating the newest query (for example searching the same term
        // twice in a row) is already at the front.
        if self.entries.first().map(String::as_str) == Some(query) {
            return;
        }
        // An older identical query belongs at the front, not in both places.
        if let Some(index) = self.entries.iter().position(|entry| entry == query) {
            let entry = self.entries.remove(index);
            self.entries.insert(0, entry);
            return;
        }
        self.entries.insert(0, query.to_string());
        self.entries.truncate(self.capacity);
    }

    /// `steps_back` 0 is the newest query, 1 the one before it, and so on.
    pub fn recall(&self, steps_back: usize) -> Option<&str> {
        self.entries.get(steps_back).map(String::as_str)
    }

    pub fn entries(&self) -> &[String] {
        &self.entries
    }
}

impl Default for SearchHistory {
    fn default() -> Self {
        // Enough to recall a working session without unbounded growth.
        Self::new(20)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queries(history: &SearchHistory) -> Vec<&str> {
        history.entries().iter().map(String::as_str).collect()
    }

    #[test]
    fn newest_is_first() {
        let mut history = SearchHistory::new(4);
        history.push("alpha");
        history.push("beta");
        history.push("gamma");

        assert_eq!(queries(&history), vec!["gamma", "beta", "alpha"]);
    }

    #[test]
    fn repeated_query_is_not_duplicated() {
        let mut history = SearchHistory::new(4);
        history.push("alpha");
        history.push("alpha");

        assert_eq!(queries(&history), vec!["alpha"]);
    }

    #[test]
    fn older_duplicate_moves_to_front() {
        let mut history = SearchHistory::new(4);
        history.push("alpha");
        history.push("beta");
        history.push("alpha");

        assert_eq!(queries(&history), vec!["alpha", "beta"]);
    }

    #[test]
    fn capacity_trims_oldest() {
        let mut history = SearchHistory::new(2);
        history.push("alpha");
        history.push("beta");
        history.push("gamma");

        assert_eq!(queries(&history), vec!["gamma", "beta"]);
    }

    #[test]
    fn whitespace_only_is_ignored() {
        let mut history = SearchHistory::new(4);
        history.push("alpha");
        history.push("");
        history.push("   ");

        assert_eq!(queries(&history), vec!["alpha"]);
    }

    #[test]
    fn recall_walks_back_from_newest() {
        let mut history = SearchHistory::new(4);
        history.push("alpha");
        history.push("beta");
        history.push("gamma");

        assert_eq!(history.recall(0), Some("gamma"));
        assert_eq!(history.recall(1), Some("beta"));
        assert_eq!(history.recall(2), Some("alpha"));
        assert_eq!(history.recall(3), None);
        assert_eq!(history.recall(usize::MAX), None);
    }

    #[test]
    fn zero_capacity_keeps_one_entry() {
        let mut history = SearchHistory::new(0);
        history.push("alpha");
        history.push("beta");

        assert_eq!(queries(&history), vec!["beta"]);
        assert_eq!(history.recall(0), Some("beta"));
        assert_eq!(history.recall(1), None);
    }
}
