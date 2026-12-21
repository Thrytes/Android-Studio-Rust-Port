//! Last-edit navigation history ("go to last edit").
//!
//! Entries are kept newest first. A cursor walks the same list: index 0 is the
//! newest edit and larger indexes go further back in time. Jumping back and
//! forward only moves that cursor; recording a new edit pushes it to the front
//! and snaps the cursor back to the newest entry, which is what the editor does
//! after the user makes another edit.

/// One recorded edit: a file and the byte offset inside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditLocation {
    pub path: String,
    pub offset: usize,
}

/// A bounded last-edit history with a back/forward cursor.
pub struct LastEdits {
    /// Newest entry first.
    entries: Vec<EditLocation>,
    /// Index into `entries` of the entry the cursor currently sits on.
    cursor: usize,
    /// Maximum number of entries kept. Always at least one.
    capacity: usize,
}

impl LastEdits {
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: Vec::new(),
            cursor: 0,
            // A zero-capacity history could never hold anything, so keep one.
            capacity: capacity.max(1),
        }
    }

    /// Record an edit at `offset` in `path`.
    pub fn record(&mut self, path: &str, offset: usize) {
        // Any edit puts the user back at the newest location, even when the
        // edit itself turns out to be a duplicate that is not stored again.
        self.cursor = 0;

        // Repeating the newest location adds nothing: it is already on top.
        if let Some(newest) = self.entries.first() {
            if newest.path == path && newest.offset == offset {
                return;
            }
        }

        self.entries.insert(
            0,
            EditLocation {
                path: path.to_owned(),
                offset,
            },
        );
        // Oldest entries fall off once the capacity is reached.
        self.entries.truncate(self.capacity);
    }

    /// The newest recorded edit.
    pub fn last(&self) -> Option<&EditLocation> {
        self.entries.first()
    }

    /// Move one entry older and return it.
    pub fn jump_back(&mut self) -> Option<EditLocation> {
        // Already at the oldest entry: report a miss instead of moving.
        if self.cursor + 1 >= self.entries.len() {
            return None;
        }
        self.cursor += 1;
        self.entries.get(self.cursor).cloned()
    }

    /// Move one entry newer and return it.
    pub fn jump_forward(&mut self) -> Option<EditLocation> {
        // Already at the newest entry: report a miss instead of moving.
        if self.cursor == 0 {
            return None;
        }
        self.cursor -= 1;
        self.entries.get(self.cursor).cloned()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.cursor = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn location(edits: &LastEdits) -> Option<(&str, usize)> {
        edits
            .last()
            .map(|entry| (entry.path.as_str(), entry.offset))
    }

    fn pair(entry: Option<EditLocation>) -> Option<(String, usize)> {
        entry.map(|entry| (entry.path, entry.offset))
    }

    #[test]
    fn newest_entry_comes_first() {
        let mut edits = LastEdits::new(8);
        edits.record("a.rs", 10);
        edits.record("b.rs", 20);
        edits.record("c.rs", 30);

        assert_eq!(edits.len(), 3);
        assert_eq!(location(&edits), Some(("c.rs", 30)));
        // Walking back visits older entries in reverse order.
        assert_eq!(pair(edits.jump_back()), Some(("b.rs".to_owned(), 20)));
        assert_eq!(pair(edits.jump_back()), Some(("a.rs".to_owned(), 10)));
    }

    #[test]
    fn exact_repeat_is_ignored() {
        let mut edits = LastEdits::new(8);
        edits.record("a.rs", 10);
        edits.record("a.rs", 10);
        assert_eq!(edits.len(), 1);

        // Same file at another offset, or another file at the same offset, is
        // a different location and still recorded.
        edits.record("a.rs", 11);
        edits.record("b.rs", 11);
        assert_eq!(edits.len(), 3);
        assert_eq!(location(&edits), Some(("b.rs", 11)));
    }

    #[test]
    fn capacity_trims_oldest_entries() {
        let mut edits = LastEdits::new(2);
        edits.record("a.rs", 1);
        edits.record("b.rs", 2);
        edits.record("c.rs", 3);

        assert_eq!(edits.len(), 2);
        assert_eq!(pair(edits.jump_back()), Some(("b.rs".to_owned(), 2)));
        // "a.rs" was trimmed away, so nothing older remains.
        assert_eq!(edits.jump_back(), None);
    }

    #[test]
    fn zero_capacity_still_keeps_one() {
        let mut edits = LastEdits::new(0);
        edits.record("a.rs", 1);
        edits.record("b.rs", 2);
        assert_eq!(edits.len(), 1);
        assert_eq!(location(&edits), Some(("b.rs", 2)));
    }

    #[test]
    fn jump_back_and_forward_walk_the_history() {
        let mut edits = LastEdits::new(8);
        edits.record("a.rs", 1);
        edits.record("b.rs", 2);
        edits.record("c.rs", 3);

        assert_eq!(pair(edits.jump_back()), Some(("b.rs".to_owned(), 2)));
        assert_eq!(pair(edits.jump_back()), Some(("a.rs".to_owned(), 1)));
        // Oldest entry: nothing older.
        assert_eq!(edits.jump_back(), None);

        assert_eq!(pair(edits.jump_forward()), Some(("b.rs".to_owned(), 2)));
        assert_eq!(pair(edits.jump_forward()), Some(("c.rs".to_owned(), 3)));
        // Newest entry: nothing newer.
        assert_eq!(edits.jump_forward(), None);
    }

    #[test]
    fn recording_resets_the_cursor_to_the_newest() {
        let mut edits = LastEdits::new(8);
        edits.record("a.rs", 1);
        edits.record("b.rs", 2);
        edits.record("c.rs", 3);
        edits.jump_back();
        edits.jump_back();

        edits.record("d.rs", 4);
        // The cursor is back on the newest entry, so forward is exhausted.
        assert_eq!(edits.jump_forward(), None);
        assert_eq!(location(&edits), Some(("d.rs", 4)));
        assert_eq!(pair(edits.jump_back()), Some(("c.rs".to_owned(), 3)));
    }

    #[test]
    fn empty_history_returns_none() {
        let mut edits = LastEdits::new(4);
        assert_eq!(edits.len(), 0);
        assert_eq!(edits.last(), None);
        assert_eq!(edits.jump_back(), None);
        assert_eq!(edits.jump_forward(), None);
    }

    #[test]
    fn clear_empties_history_and_cursor() {
        let mut edits = LastEdits::new(4);
        edits.record("a.rs", 1);
        edits.record("b.rs", 2);
        edits.jump_back();

        edits.clear();
        assert_eq!(edits.len(), 0);
        assert_eq!(edits.last(), None);
        assert_eq!(edits.jump_back(), None);
        assert_eq!(edits.jump_forward(), None);

        edits.record("c.rs", 3);
        assert_eq!(location(&edits), Some(("c.rs", 3)));
    }
}
