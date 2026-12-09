//! Bounded decoder-to-renderer frame queue.
//!
//! Video decoding can outrun rendering. Letting decoded frames pile up only
//! adds latency: by the time an old frame reaches the screen it is already
//! stale. This queue keeps at most `capacity` frames and returns the oldest
//! one on overflow, so the caller can log or dispose of it instead of carrying
//! it forward.

use std::collections::VecDeque;

/// A bounded FIFO queue that discards the oldest frame when full.
pub struct FrameQueue<T> {
    frames: VecDeque<T>,
    /// Maximum number of frames kept. Always at least one.
    capacity: usize,
    /// Total frames evicted by overflow. Deliberately not reset by `clear`.
    dropped: u64,
}

impl<T> FrameQueue<T> {
    pub fn new(capacity: usize) -> Self {
        Self {
            frames: VecDeque::new(),
            // A zero-capacity queue could never hold a frame, so keep one.
            capacity: capacity.max(1),
            dropped: 0,
        }
    }

    /// Append `frame`, returning the oldest frame when the queue was full.
    ///
    /// The newest frame is the only one worth rendering, so overflow drops
    /// from the front rather than rejecting the incoming frame.
    pub fn push(&mut self, frame: T) -> Option<T> {
        let evicted = if self.frames.len() == self.capacity {
            self.dropped += 1;
            self.frames.pop_front()
        } else {
            None
        };
        self.frames.push_back(frame);
        evicted
    }

    /// Remove and return the oldest frame.
    pub fn pop(&mut self) -> Option<T> {
        self.frames.pop_front()
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Number of frames evicted by overflow since this queue was created.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Empty the queue without counting the discarded frames as drops.
    pub fn clear(&mut self) {
        self.frames.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pops_in_fifo_order() {
        let mut queue = FrameQueue::new(3);
        assert_eq!(queue.push(1), None);
        assert_eq!(queue.push(2), None);
        assert_eq!(queue.push(3), None);

        assert_eq!(queue.pop(), Some(1));
        assert_eq!(queue.pop(), Some(2));
        assert_eq!(queue.pop(), Some(3));
    }

    #[test]
    fn overflow_drops_the_oldest_and_counts_it() {
        let mut queue = FrameQueue::new(2);
        assert_eq!(queue.push(1), None);
        assert_eq!(queue.push(2), None);

        assert_eq!(queue.push(3), Some(1));
        assert_eq!(queue.dropped(), 1);
        assert_eq!(queue.len(), 2);
        assert_eq!(queue.pop(), Some(2));
        assert_eq!(queue.pop(), Some(3));
        // Popping is not dropping.
        assert_eq!(queue.dropped(), 1);
    }

    #[test]
    fn zero_capacity_is_clamped_to_one() {
        let mut queue = FrameQueue::new(0);
        assert_eq!(queue.push("old"), None);
        assert_eq!(queue.push("new"), Some("old"));
        assert_eq!(queue.len(), 1);
        assert_eq!(queue.pop(), Some("new"));
    }

    #[test]
    fn clear_empties_without_counting_drops() {
        let mut queue = FrameQueue::new(2);
        queue.push(1);
        queue.push(2);

        queue.clear();

        assert!(queue.is_empty());
        assert_eq!(queue.len(), 0);
        assert_eq!(queue.pop(), None);
        assert_eq!(queue.dropped(), 0);
    }

    #[test]
    fn pop_empty_returns_none() {
        let mut queue: FrameQueue<i32> = FrameQueue::new(2);
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn dropped_persists_across_clears() {
        let mut queue = FrameQueue::new(1);
        queue.push(1);
        assert_eq!(queue.push(2), Some(1));
        assert_eq!(queue.dropped(), 1);

        queue.clear();
        assert_eq!(queue.dropped(), 1);

        queue.push(3);
        assert_eq!(queue.push(4), Some(3));
        assert_eq!(queue.dropped(), 2);
    }
}
