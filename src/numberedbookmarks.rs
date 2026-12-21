//! Numbered bookmarks, matching IntelliJ's Ctrl+Shift+<digit> / Ctrl+<digit>.
//!
//! There are ten slots (0 through 9) and each holds at most one file location.
//! Assigning a slot again replaces what it held, the same way IntelliJ reuses
//! the digit instead of keeping a history.

use std::path::{Path, PathBuf};

/// Highest usable slot: IntelliJ binds the digits 0 through 9.
const MAX_SLOT: u8 = 9;

pub struct NumberedBookmarks {
    /// Indexed by the digit itself, so every operation is O(1) in the slot.
    slots: [Option<(PathBuf, usize)>; 10],
}

impl NumberedBookmarks {
    pub fn new() -> Self {
        Self {
            slots: std::array::from_fn(|_| None),
        }
    }

    /// Map a digit to its array index, rejecting anything outside 0..=9.
    fn slot_index(slot: u8) -> Option<usize> {
        if slot <= MAX_SLOT {
            Some(slot as usize)
        } else {
            None
        }
    }

    pub fn set(&mut self, slot: u8, path: &Path, line: usize) {
        // Out-of-range digits are ignored rather than panicking: the key
        // binding layer may forward anything.
        if let Some(index) = Self::slot_index(slot) {
            self.slots[index] = Some((path.to_path_buf(), line));
        }
    }

    /// Returns true when the bookmark was set, false when it was removed or
    /// the slot is invalid.
    pub fn toggle(&mut self, slot: u8, path: &Path, line: usize) -> bool {
        let Some(index) = Self::slot_index(slot) else {
            return false;
        };
        // Pressing the digit on the line it already marks removes the mark.
        let holds_same = matches!(
            &self.slots[index],
            Some((entry_path, entry_line)) if entry_path == path && *entry_line == line
        );
        if holds_same {
            self.slots[index] = None;
            false
        } else {
            self.slots[index] = Some((path.to_path_buf(), line));
            true
        }
    }

    pub fn get(&self, slot: u8) -> Option<&(PathBuf, usize)> {
        Self::slot_index(slot).and_then(|index| self.slots[index].as_ref())
    }

    pub fn clear(&mut self, slot: u8) {
        if let Some(index) = Self::slot_index(slot) {
            self.slots[index] = None;
        }
    }

    /// All bookmarks as (slot, path, line), sorted by slot because they are
    /// read straight off the digit-indexed array.
    pub fn entries(&self) -> Vec<(u8, PathBuf, usize)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                entry
                    .as_ref()
                    .map(|(path, line)| (index as u8, path.clone(), *line))
            })
            .collect()
    }
}

impl Default for NumberedBookmarks {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Owned strings: the entries Vec is a temporary, so borrowing from it
    // cannot outlive the call.
    fn locations(bookmarks: &NumberedBookmarks) -> Vec<(u8, String, usize)> {
        bookmarks
            .entries()
            .into_iter()
            .map(|(slot, path, line)| (slot, path.to_string_lossy().into_owned(), line))
            .collect()
    }

    #[test]
    fn set_then_get_returns_the_location() {
        let mut bookmarks = NumberedBookmarks::new();
        bookmarks.set(3, Path::new("src/main.rs"), 42);
        assert_eq!(
            bookmarks.get(3),
            Some(&(PathBuf::from("src/main.rs"), 42))
        );
        assert_eq!(bookmarks.get(4), None);
    }

    #[test]
    fn toggle_sets_then_removes_the_same_location() {
        let mut bookmarks = NumberedBookmarks::new();
        assert!(bookmarks.toggle(1, Path::new("a.rs"), 7));
        assert_eq!(bookmarks.get(1), Some(&(PathBuf::from("a.rs"), 7)));

        assert!(!bookmarks.toggle(1, Path::new("a.rs"), 7));
        assert_eq!(bookmarks.get(1), None);
    }

    #[test]
    fn toggle_on_a_different_location_moves_the_slot() {
        let mut bookmarks = NumberedBookmarks::new();
        bookmarks.set(1, Path::new("a.rs"), 7);

        assert!(bookmarks.toggle(1, Path::new("b.rs"), 9));
        assert_eq!(bookmarks.get(1), Some(&(PathBuf::from("b.rs"), 9)));
    }

    #[test]
    fn slots_above_nine_are_ignored() {
        let mut bookmarks = NumberedBookmarks::new();
        bookmarks.set(10, Path::new("a.rs"), 1);
        bookmarks.set(255, Path::new("b.rs"), 2);
        assert!(!bookmarks.toggle(10, Path::new("a.rs"), 1));
        bookmarks.clear(10);

        assert_eq!(bookmarks.get(10), None);
        assert!(bookmarks.entries().is_empty());
    }

    #[test]
    fn clear_removes_only_that_slot() {
        let mut bookmarks = NumberedBookmarks::new();
        bookmarks.set(0, Path::new("a.rs"), 1);
        bookmarks.set(5, Path::new("b.rs"), 2);

        bookmarks.clear(0);
        assert_eq!(bookmarks.get(0), None);
        assert_eq!(bookmarks.get(5), Some(&(PathBuf::from("b.rs"), 2)));
    }

    #[test]
    fn entries_are_sorted_by_slot() {
        let mut bookmarks = NumberedBookmarks::new();
        bookmarks.set(9, Path::new("late.rs"), 90);
        bookmarks.set(0, Path::new("early.rs"), 10);
        bookmarks.set(5, Path::new("middle.rs"), 50);

        assert_eq!(
            locations(&bookmarks),
            vec![
                (0, "early.rs".to_string(), 10),
                (5, "middle.rs".to_string(), 50),
                (9, "late.rs".to_string(), 90),
            ]
        );
    }

    #[test]
    fn setting_the_same_slot_overwrites_the_old_location() {
        let mut bookmarks = NumberedBookmarks::new();
        bookmarks.set(2, Path::new("old.rs"), 1);
        bookmarks.set(2, Path::new("new.rs"), 99);

        assert_eq!(bookmarks.get(2), Some(&(PathBuf::from("new.rs"), 99)));
        assert_eq!(locations(&bookmarks), vec![(2, "new.rs".to_string(), 99)]);
    }
}
