//! Single-consumer input bridge. No guest memory or GUI objects cross threads.
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::Thread,
};

/// Independent lanes so a starved device cannot block the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputKind {
    /// Direct screen contact.
    Touch,
    /// Physical keys.
    Keyboard,
}

/// Primary contact transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerAction {
    /// Begin a contact.
    Down,
    /// Update a contact.
    Move,
    /// End a contact.
    Up,
}

/// Host transitions. Coordinates are normalized to the displayed panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InputEvent {
    /// Single finger (slot 0).
    Touch {
        /// Contact transition.
        action: PointerAction,
        /// Horizontal fraction from left.
        x: f32,
        /// Vertical fraction from top.
        y: f32,
    },
    /// Multitouch contact on an explicit slot (`0` or `1`).
    TouchSlot {
        /// Type-B multitouch slot index (`0..=1`).
        slot: u8,
        /// Contact transition.
        action: PointerAction,
        /// Horizontal fraction from left.
        x: f32,
        /// Vertical fraction from top.
        y: f32,
    },
    /// Linux evdev key transition.
    Key {
        /// Linux KEY_* code.
        code: u16,
        /// True on press.
        down: bool,
    },
    /// Cancel all active contacts and keys on focus loss.
    ReleaseAll,
}

/// Maximum queued host transitions per input device.
pub const CAPACITY: usize = 256;
#[derive(Default, Debug)]
struct State {
    lanes: [VecDeque<InputEvent>; 2],
    worker: Option<Thread>,
}
#[derive(Default, Debug)]
struct Bridge {
    state: Mutex<State>,
    pending: AtomicBool,
}

/// Cloneable producer handle. Use one bridge per running VM.
#[derive(Default, Clone, Debug)]
pub struct InputQueue(Arc<Bridge>);
impl InputQueue {
    /// Queue a transition. Overflow cancels the affected lane before accepting
    /// new input, so losing an up event cannot strand a key or finger.
    pub fn send(&self, event: InputEvent) {
        let mut s = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        for kind in [InputKind::Touch, InputKind::Keyboard] {
            match event {
                InputEvent::Touch { x, y, .. } | InputEvent::TouchSlot { x, y, .. }
                    if kind != InputKind::Touch || !x.is_finite() || !y.is_finite() =>
                {
                    continue
                }
                InputEvent::Key { .. } if kind != InputKind::Keyboard => continue,
                _ => {}
            }
            let q = &mut s.lanes[kind as usize];
            if q.len() == CAPACITY {
                q.clear();
                q.push_back(InputEvent::ReleaseAll);
            }
            q.push_back(event);
        }
        if !self.0.pending.swap(true, Ordering::AcqRel) {
            if let Some(worker) = &s.worker {
                worker.unpark();
            }
        }
    }

    /// Register the VM thread for interruptible HLT waits.
    pub fn bind_worker(&self) {
        self.0
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .worker = Some(std::thread::current());
    }

    /// Consume an edge once. Guest buffer replenishment retries backlogged input.
    pub fn take_wake(&self) -> bool {
        self.0.pending.load(Ordering::Acquire) && self.0.pending.swap(false, Ordering::AcqRel)
    }

    /// Device-side dequeue.
    pub fn pop(&self, kind: InputKind) -> Option<InputEvent> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner()).lanes[kind as usize].pop_front()
    }
    /// Discard stale transitions on device reset.
    pub fn clear(&self, kind: InputKind) {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner()).lanes[kind as usize].clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overflow_cancels_and_wakes_once() {
        let q = InputQueue::default();
        for _ in 0..=CAPACITY {
            q.send(InputEvent::Key {
                code: 30,
                down: true,
            });
        }
        assert!(q.take_wake());
        assert!(!q.take_wake());
        assert_eq!(q.pop(InputKind::Keyboard), Some(InputEvent::ReleaseAll));
        assert_eq!(q.pop(InputKind::Touch), None);
    }
}
