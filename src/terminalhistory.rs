//! Up/Down recall of commands typed in the Terminal tab.
//!
//! Entries are kept newest first, like a shell history. A recall cursor walks
//! them: Up moves toward older commands, Down moves back toward the live input
//! line. Pushing a command resets the walk so the next Up starts at the newest
//! entry again.

/// A bounded, deduplicated command history with a recall cursor.
pub struct TerminalHistory {
    /// Maximum number of entries kept. Always at least one.
    capacity: usize,
    /// Newest entry first.
    entries: Vec<String>,
    /// Position the Up/Down walk currently shows, or `None` on the live line.
    cursor: Option<usize>,
}

impl TerminalHistory {
    pub fn new(capacity: usize) -> Self {
        Self {
            // A zero capacity would drop every command immediately, so keep
            // one slot instead of silently disabling recall.
            capacity: capacity.max(1),
            entries: Vec::new(),
            cursor: None,
        }
    }

    /// Record a submitted command line.
    pub fn push(&mut self, line: &str) {
        // Blank input (Enter on an empty prompt) carries nothing to recall.
        if line.trim().is_empty() {
            return;
        }
        // Repeating the newest command is already at the front.
        if self.entries.first().map(String::as_str) == Some(line) {
            self.reset();
            return;
        }
        // An older identical command becomes the newest rather than a
        // duplicate, so recall never shows the same line twice.
        if let Some(index) = self.entries.iter().position(|entry| entry == line) {
            let existing = self.entries.remove(index);
            self.entries.insert(0, existing);
        } else {
            self.entries.insert(0, line.to_string());
        }
        self.entries.truncate(self.capacity);
        // A fresh command starts recall over from the live line.
        self.reset();
    }

    /// Walk one entry older. The first call returns the newest entry, and the
    /// oldest entry stays put once reached.
    pub fn previous(&mut self) -> Option<&str> {
        if self.entries.is_empty() {
            return None;
        }
        let index = match self.cursor {
            Some(index) => (index + 1).min(self.entries.len() - 1),
            None => 0,
        };
        self.cursor = Some(index);
        self.entries.get(index).map(String::as_str)
    }

    /// Walk one entry newer. Past the newest entry this returns `None` and
    /// leaves the cursor on the live line again.
    // Inherent cursor method: the history is navigated in both directions.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<&str> {
        match self.cursor {
            // Already on the live line: nothing newer to recall.
            None => None,
            Some(0) => {
                self.cursor = None;
                None
            }
            Some(index) => {
                let index = index - 1;
                self.cursor = Some(index);
                self.entries.get(index).map(String::as_str)
            }
        }
    }

    /// Return to the live line without touching the stored entries.
    pub fn reset(&mut self) {
        self.cursor = None;
    }

    /// Entries in recall order: newest first.
    pub fn entries(&self) -> &[String] {
        &self.entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(history: &TerminalHistory) -> Vec<&str> {
        history.entries().iter().map(String::as_str).collect()
    }

    #[test]
    fn newest_is_first() {
        let mut history = TerminalHistory::new(4);
        history.push("cargo build");
        history.push("cargo test");
        history.push("cargo run");

        assert_eq!(
            lines(&history),
            vec!["cargo run", "cargo test", "cargo build"]
        );
    }

    #[test]
    fn newest_duplicate_is_ignored() {
        let mut history = TerminalHistory::new(4);
        history.push("ls");
        history.push("ls");

        assert_eq!(lines(&history), vec!["ls"]);
    }

    #[test]
    fn older_duplicate_moves_to_front() {
        let mut history = TerminalHistory::new(4);
        history.push("a");
        history.push("b");
        history.push("c");
        history.push("a");

        assert_eq!(lines(&history), vec!["a", "c", "b"]);
    }

    #[test]
    fn capacity_trims_oldest() {
        let mut history = TerminalHistory::new(2);
        history.push("a");
        history.push("b");
        history.push("c");

        assert_eq!(lines(&history), vec!["c", "b"]);
    }

    #[test]
    fn zero_capacity_keeps_one_entry() {
        let mut history = TerminalHistory::new(0);
        history.push("a");
        history.push("b");

        assert_eq!(lines(&history), vec!["b"]);
    }

    #[test]
    fn whitespace_only_is_ignored() {
        let mut history = TerminalHistory::new(4);
        history.push("kept");
        history.push("");
        history.push("   ");

        assert_eq!(lines(&history), vec!["kept"]);
    }

    #[test]
    fn previous_walks_from_newest_to_oldest() {
        let mut history = TerminalHistory::new(4);
        history.push("a");
        history.push("b");
        history.push("c");

        assert_eq!(history.previous(), Some("c"));
        assert_eq!(history.previous(), Some("b"));
        assert_eq!(history.previous(), Some("a"));
        // The oldest entry stays put instead of walking off the end.
        assert_eq!(history.previous(), Some("a"));
    }

    #[test]
    fn next_walks_back_to_live_line() {
        let mut history = TerminalHistory::new(4);
        history.push("a");
        history.push("b");
        history.push("c");

        assert_eq!(history.previous(), Some("c"));
        assert_eq!(history.previous(), Some("b"));
        assert_eq!(history.next(), Some("c"));
        // Down past the newest entry returns to the live line.
        assert_eq!(history.next(), None);
        assert_eq!(history.next(), None);
        // From the live line, Up starts at the newest entry again.
        assert_eq!(history.previous(), Some("c"));
    }

    #[test]
    fn reset_returns_to_live_line() {
        let mut history = TerminalHistory::new(4);
        history.push("a");
        history.push("b");

        assert_eq!(history.previous(), Some("b"));
        history.reset();
        assert_eq!(history.next(), None);
        assert_eq!(history.previous(), Some("b"));
    }

    #[test]
    fn push_resets_recall() {
        let mut history = TerminalHistory::new(4);
        history.push("a");
        history.push("b");
        assert_eq!(history.previous(), Some("b"));
        assert_eq!(history.previous(), Some("a"));

        history.push("c");
        assert_eq!(history.previous(), Some("c"));
    }
}
