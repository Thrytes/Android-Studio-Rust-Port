//! Bounded most-recently-used file locations.
//!
//! Navigation UI shows the newest location first. Recording the same path and
//! line again moves it to the front instead of adding a duplicate, and the
//! oldest entries fall off once the capacity is reached.

use std::path::{Path, PathBuf};

pub struct RecentLocations {
    capacity: usize,
    entries: Vec<(PathBuf, usize)>,
}

impl RecentLocations {
    pub fn new(capacity: usize) -> RecentLocations {
        RecentLocations {
            // A zero capacity would make every recorded location disappear, so
            // clamp to one slot instead.
            capacity: capacity.max(1),
            entries: Vec::new(),
        }
    }

    pub fn record(&mut self, path: &Path, line: usize) {
        // Remove an identical location first: it belongs at the front, not in
        // both places.
        if let Some(index) = self
            .entries
            .iter()
            .position(|(entry_path, entry_line)| entry_path == path && *entry_line == line)
        {
            self.entries.remove(index);
        }
        self.entries.insert(0, (path.to_path_buf(), line));
        self.entries.truncate(self.capacity);
    }

    pub fn entries(&self) -> &[(PathBuf, usize)] {
        &self.entries
    }

    pub fn remove(&mut self, index: usize) -> Option<(PathBuf, usize)> {
        // Treat a stale index as a miss rather than panicking in the UI.
        if index < self.entries.len() {
            Some(self.entries.remove(index))
        } else {
            None
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(entries: &[(PathBuf, usize)]) -> Vec<(&str, usize)> {
        entries
            .iter()
            .map(|(path, line)| (path.to_str().unwrap(), *line))
            .collect()
    }

    #[test]
    fn newest_is_first() {
        let mut recent = RecentLocations::new(4);
        recent.record(Path::new("a.rs"), 1);
        recent.record(Path::new("b.rs"), 2);
        recent.record(Path::new("c.rs"), 3);

        assert_eq!(
            paths(recent.entries()),
            vec![("c.rs", 3), ("b.rs", 2), ("a.rs", 1)]
        );
    }

    #[test]
    fn duplicate_moves_to_front() {
        let mut recent = RecentLocations::new(4);
        recent.record(Path::new("a.rs"), 1);
        recent.record(Path::new("b.rs"), 2);
        recent.record(Path::new("a.rs"), 1);

        assert_eq!(paths(recent.entries()), vec![("a.rs", 1), ("b.rs", 2)]);
    }

    #[test]
    fn capacity_trims_oldest() {
        let mut recent = RecentLocations::new(2);
        recent.record(Path::new("a.rs"), 1);
        recent.record(Path::new("b.rs"), 2);
        recent.record(Path::new("c.rs"), 3);

        assert_eq!(paths(recent.entries()), vec![("c.rs", 3), ("b.rs", 2)]);
    }

    #[test]
    fn remove_returns_entry_at_index() {
        let mut recent = RecentLocations::new(4);
        recent.record(Path::new("a.rs"), 1);
        recent.record(Path::new("b.rs"), 2);
        recent.record(Path::new("c.rs"), 3);

        let removed = recent.remove(1);
        assert_eq!(removed, Some((PathBuf::from("b.rs"), 2)));
        assert_eq!(paths(recent.entries()), vec![("c.rs", 3), ("a.rs", 1)]);
    }

    #[test]
    fn remove_out_of_range_is_none() {
        let mut recent = RecentLocations::new(2);
        assert_eq!(recent.remove(0), None);

        recent.record(Path::new("a.rs"), 1);
        assert_eq!(recent.remove(1), None);
        assert_eq!(paths(recent.entries()), vec![("a.rs", 1)]);
    }

    #[test]
    fn zero_capacity_keeps_one_entry() {
        let mut recent = RecentLocations::new(0);
        recent.record(Path::new("a.rs"), 1);
        recent.record(Path::new("b.rs"), 2);

        assert_eq!(paths(recent.entries()), vec![("b.rs", 2)]);
    }
}
