//! Merged text ranges for diagnostics, diff hunks and highlights.
//!
//! Producers emit spans in arbitrary order and often overlap: a diagnostic and
//! a search hit can cover the same line, adjacent diff hunks touch. This set
//! normalises them into sorted, non-overlapping ranges so callers can binary
//! search an offset or iterate merged spans. Everything is std only.

/// One half-open span of text, `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub start: usize,
    pub end: usize,
}

/// A sorted set of non-overlapping text ranges.
///
/// Invariants after every `insert`: ranges are ordered by start, no two
/// overlap, and no two touch (touching ranges would have been merged).
#[derive(Debug, Clone, Default)]
pub struct RangeSet {
    ranges: Vec<Range>,
}

impl RangeSet {
    /// An empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add the half-open span `[start, end)`, merging it with any neighbours.
    ///
    /// Empty spans (`start >= end`) are ignored: they cover no text, so they
    /// would only add noise to the merged list.
    pub fn insert(&mut self, start: usize, end: usize) {
        if start >= end {
            return;
        }
        // First range that starts at or after the new one. Ranges before it
        // may still touch or overlap, so the merge walk goes both ways.
        let index = self.ranges.partition_point(|range| range.start < start);
        let mut merged = Range { start, end };

        // Absorb neighbours to the left. `end >= start` includes touching:
        // `[0, 5)` and `[5, 9)` must become one range. Growing `end` here can
        // also pull in more ranges on the right, which the next loop sees.
        let mut left = index;
        while left > 0 && self.ranges[left - 1].end >= merged.start {
            left -= 1;
            merged.start = merged.start.min(self.ranges[left].start);
            merged.end = merged.end.max(self.ranges[left].end);
        }

        // Absorb neighbours to the right, including those that only touch.
        let mut right = index;
        while right < self.ranges.len() && self.ranges[right].start <= merged.end {
            merged.end = merged.end.max(self.ranges[right].end);
            right += 1;
        }

        // The absorbed ranges are contiguous, so one splice replaces them.
        self.ranges.splice(left..right, [merged]);
    }

    /// Whether `offset` falls inside any range, half-open.
    ///
    /// An offset equal to a range's `end` is not contained.
    pub fn contains(&self, offset: usize) -> bool {
        // Only the last range starting at or before `offset` can contain it,
        // because ranges are sorted and disjoint.
        let index = self.ranges.partition_point(|range| range.start <= offset);
        index > 0 && offset < self.ranges[index - 1].end
    }

    /// The merged ranges, sorted and non-overlapping.
    pub fn ranges(&self) -> &[Range] {
        &self.ranges
    }

    /// Number of merged ranges.
    pub fn len(&self) -> usize {
        self.ranges.len()
    }

    /// Whether the set holds no ranges.
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// Remove every range.
    pub fn clear(&mut self) {
        self.ranges.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Insert every span in order; used to compare set shapes.
    fn build(spans: &[(usize, usize)]) -> RangeSet {
        let mut set = RangeSet::new();
        for &(start, end) in spans {
            set.insert(start, end);
        }
        set
    }

    #[test]
    fn empty_set() {
        let set = RangeSet::new();
        assert!(set.is_empty());
        assert_eq!(set.len(), 0);
        assert_eq!(set.ranges(), &[]);
        assert!(!set.contains(0));
    }

    #[test]
    fn single_insert() {
        let mut set = RangeSet::new();
        set.insert(3, 7);
        assert_eq!(set.ranges(), &[Range { start: 3, end: 7 }]);
        assert_eq!(set.len(), 1);
        assert!(!set.is_empty());
    }

    #[test]
    fn overlapping_ranges_merge() {
        let mut set = RangeSet::new();
        set.insert(0, 5);
        set.insert(3, 8);
        assert_eq!(set.ranges(), &[Range { start: 0, end: 8 }]);
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn touching_ranges_merge() {
        let mut set = RangeSet::new();
        set.insert(0, 5);
        set.insert(5, 9);
        assert_eq!(set.ranges(), &[Range { start: 0, end: 9 }]);
        // A span bridging two neighbours collapses all three.
        let mut bridged = build(&[(0, 2), (5, 7)]);
        bridged.insert(2, 5);
        assert_eq!(bridged.ranges(), &[Range { start: 0, end: 7 }]);
    }

    #[test]
    fn disjoint_ranges_stay_separate() {
        let mut set = RangeSet::new();
        set.insert(0, 2);
        set.insert(5, 7);
        assert_eq!(
            set.ranges(),
            &[Range { start: 0, end: 2 }, Range { start: 5, end: 7 }]
        );
        assert_eq!(set.len(), 2);
    }

    #[test]
    fn contains_boundaries() {
        let mut set = RangeSet::new();
        set.insert(2, 5);
        assert!(!set.contains(1));
        assert!(set.contains(2)); // start is inside
        assert!(set.contains(4));
        assert!(!set.contains(5)); // end is exclusive
        assert!(!set.contains(6));
    }

    #[test]
    fn empty_range_ignored() {
        let mut set = RangeSet::new();
        set.insert(4, 4);
        set.insert(9, 3);
        assert!(set.is_empty());
        assert_eq!(set.len(), 0);
    }

    #[test]
    fn clear_removes_everything() {
        let mut set = RangeSet::new();
        set.insert(0, 10);
        set.clear();
        assert!(set.is_empty());
        assert_eq!(set.len(), 0);
        assert!(!set.contains(5));
    }

    #[test]
    fn insertion_order_independent() {
        let spans = [(0, 3), (2, 6), (10, 12), (6, 10), (20, 22)];
        let forward = build(&spans);
        let mut reversed = spans;
        reversed.reverse();
        let backward = build(&reversed);
        assert_eq!(forward.ranges(), backward.ranges());
        // (6, 10) bridges (2, 6) and (10, 12), so the first four spans merge.
        assert_eq!(
            forward.ranges(),
            &[Range { start: 0, end: 12 }, Range { start: 20, end: 22 }]
        );
    }
}
