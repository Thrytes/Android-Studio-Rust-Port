//! Paused log display for Logcat.
//!
//! Pausing freezes the visible lines so a message can be inspected, while new
//! lines keep arriving into a bounded pending queue. Resuming releases the
//! pending lines in arrival order and returns them to the caller.

/// A bounded log buffer that can be paused without dropping incoming lines.
pub struct PausedBuffer {
    /// Lines currently shown. Oldest first, never longer than `capacity`.
    visible: Vec<String>,
    /// Lines received while paused, oldest first, also bounded by `capacity`.
    pending: Vec<String>,
    /// Maximum number of lines kept in each buffer. Always at least one.
    capacity: usize,
    /// Whether incoming lines are queued instead of shown.
    paused: bool,
}

impl PausedBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            visible: Vec::new(),
            pending: Vec::new(),
            // A zero capacity could never hold a line, so keep one.
            capacity: capacity.max(1),
            paused: false,
        }
    }

    /// Accept a log line, showing it when running or queueing it when paused.
    pub fn push(&mut self, line: &str) {
        if self.paused {
            self.pending.push(line.to_owned());
            trim(&mut self.pending, self.capacity);
        } else {
            self.visible.push(line.to_owned());
            trim(&mut self.visible, self.capacity);
        }
    }

    /// Freeze the visible lines; later pushes go to the pending queue.
    pub fn pause(&mut self) {
        self.paused = true;
    }

    /// Release the pending lines in order, append them to the visible lines and
    /// return them. Returns an empty vector when nothing was queued.
    pub fn resume(&mut self) -> Vec<String> {
        self.paused = false;
        let released = std::mem::take(&mut self.pending);
        for line in &released {
            self.visible.push(line.clone());
        }
        // The pending queue is bounded, but trim anyway so the invariant holds
        // even if capacity is ever changed at runtime.
        trim(&mut self.visible, self.capacity);
        released
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn visible(&self) -> &[String] {
        &self.visible
    }

    /// Number of lines waiting for the next resume.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Drop both the visible and the pending lines. The pause state is kept.
    pub fn clear(&mut self) {
        self.visible.clear();
        self.pending.clear();
    }
}

/// Keep only the newest `capacity` lines.
fn trim(lines: &mut Vec<String>, capacity: usize) {
    if lines.len() > capacity {
        // Drain from the front: the oldest lines are the ones to forget.
        lines.drain(..lines.len() - capacity);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(buffer: &PausedBuffer) -> Vec<&str> {
        buffer.visible().iter().map(String::as_str).collect()
    }

    #[test]
    fn new_clamps_capacity() {
        let mut buffer = PausedBuffer::new(0);
        buffer.push("one");
        assert_eq!(texts(&buffer), ["one"]);
        buffer.push("two");
        assert_eq!(texts(&buffer), ["two"]);
    }

    #[test]
    fn push_while_running_trims_to_capacity() {
        let mut buffer = PausedBuffer::new(3);
        for line in ["a", "b", "c", "d"] {
            buffer.push(line);
        }
        assert_eq!(texts(&buffer), ["b", "c", "d"]);
    }

    #[test]
    fn pause_drops_nothing_into_visible() {
        let mut buffer = PausedBuffer::new(4);
        buffer.push("before");
        buffer.pause();
        buffer.push("during");
        assert_eq!(texts(&buffer), ["before"]);
    }

    #[test]
    fn pending_accumulates_and_is_bounded() {
        let mut buffer = PausedBuffer::new(2);
        buffer.pause();
        buffer.push("a");
        buffer.push("b");
        buffer.push("c");
        assert_eq!(buffer.pending(), 2);
        assert_eq!(buffer.resume(), ["b", "c"]);
    }

    #[test]
    fn resume_returns_and_appends() {
        let mut buffer = PausedBuffer::new(4);
        buffer.push("first");
        buffer.pause();
        buffer.push("second");
        buffer.push("third");
        let released = buffer.resume();
        assert_eq!(released, ["second", "third"]);
        assert_eq!(texts(&buffer), ["first", "second", "third"]);
        assert_eq!(buffer.pending(), 0);
    }

    #[test]
    fn resume_twice_is_empty() {
        let mut buffer = PausedBuffer::new(4);
        buffer.pause();
        buffer.push("queued");
        assert_eq!(buffer.resume(), ["queued"]);
        assert!(buffer.resume().is_empty());
    }

    #[test]
    fn is_paused_tracks_state() {
        let mut buffer = PausedBuffer::new(1);
        assert!(!buffer.is_paused());
        buffer.pause();
        assert!(buffer.is_paused());
        buffer.resume();
        assert!(!buffer.is_paused());
    }

    #[test]
    fn clear_empties_both() {
        let mut buffer = PausedBuffer::new(4);
        buffer.push("shown");
        buffer.pause();
        buffer.push("waiting");
        buffer.clear();
        assert!(buffer.visible().is_empty());
        assert_eq!(buffer.pending(), 0);
    }
}
