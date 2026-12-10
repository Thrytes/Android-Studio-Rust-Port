//! Reopen-closed-tab stack for Ctrl+Shift+T.
//!
//! Reopening walks closed editors newest first, like IntelliJ's Reopen Closed
//! Tab. The stack is bounded, and closing the same file again replaces its
//! older entry so reopening can never produce duplicate tabs.

use std::path::{Path, PathBuf};

pub struct ClosedTabs {
    capacity: usize,
    /// Newest closed tab first.
    entries: Vec<(PathBuf, usize)>,
}

impl ClosedTabs {
    pub fn new(capacity: usize) -> Self {
        Self {
            // A zero capacity would make every closed tab unrecoverable, so
            // keep one slot instead.
            capacity: capacity.max(1),
            entries: Vec::new(),
        }
    }

    pub fn record(&mut self, path: &Path, caret: usize) {
        // A file can be closed more than once. Drop the older entry and keep
        // the latest caret position, so a reopen never duplicates a tab.
        if let Some(index) = self
            .entries
            .iter()
            .position(|(entry_path, _)| entry_path == path)
        {
            self.entries.remove(index);
        }
        self.entries.insert(0, (path.to_path_buf(), caret));
        self.entries.truncate(self.capacity);
    }

    pub fn pop(&mut self) -> Option<(PathBuf, usize)> {
        // The newest closed tab sits at the front.
        if self.entries.is_empty() {
            None
        } else {
            Some(self.entries.remove(0))
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, caret: usize) -> (PathBuf, usize) {
        (PathBuf::from(path), caret)
    }

    #[test]
    fn pop_returns_tabs_in_lifo_order() {
        let mut closed = ClosedTabs::new(4);
        closed.record(Path::new("a.rs"), 1);
        closed.record(Path::new("b.rs"), 2);
        closed.record(Path::new("c.rs"), 3);

        assert_eq!(closed.len(), 3);
        assert_eq!(closed.pop(), Some(entry("c.rs", 3)));
        assert_eq!(closed.pop(), Some(entry("b.rs", 2)));
        assert_eq!(closed.pop(), Some(entry("a.rs", 1)));
        assert!(closed.is_empty());
    }

    #[test]
    fn capacity_trims_the_oldest_tab() {
        let mut closed = ClosedTabs::new(2);
        closed.record(Path::new("a.rs"), 1);
        closed.record(Path::new("b.rs"), 2);
        closed.record(Path::new("c.rs"), 3);

        assert_eq!(closed.len(), 2);
        assert_eq!(closed.pop(), Some(entry("c.rs", 3)));
        assert_eq!(closed.pop(), Some(entry("b.rs", 2)));
        assert_eq!(closed.pop(), None);
    }

    #[test]
    fn duplicate_path_is_replaced_with_the_latest_caret() {
        let mut closed = ClosedTabs::new(4);
        closed.record(Path::new("a.rs"), 1);
        closed.record(Path::new("b.rs"), 2);
        closed.record(Path::new("a.rs"), 3);

        assert_eq!(closed.len(), 2);
        assert_eq!(closed.pop(), Some(entry("a.rs", 3)));
        assert_eq!(closed.pop(), Some(entry("b.rs", 2)));
        assert_eq!(closed.pop(), None);
    }

    #[test]
    fn zero_capacity_is_clamped_to_one() {
        let mut closed = ClosedTabs::new(0);
        closed.record(Path::new("a.rs"), 1);
        closed.record(Path::new("b.rs"), 2);

        assert_eq!(closed.len(), 1);
        assert_eq!(closed.pop(), Some(entry("b.rs", 2)));
        assert_eq!(closed.pop(), None);
    }

    #[test]
    fn clear_empties_the_stack() {
        let mut closed = ClosedTabs::new(4);
        closed.record(Path::new("a.rs"), 1);
        closed.record(Path::new("b.rs"), 2);
        closed.clear();

        assert!(closed.is_empty());
        assert_eq!(closed.len(), 0);
        assert_eq!(closed.pop(), None);
    }

    #[test]
    fn pop_on_empty_returns_none() {
        let mut closed = ClosedTabs::new(4);
        assert_eq!(closed.pop(), None);
    }
}
