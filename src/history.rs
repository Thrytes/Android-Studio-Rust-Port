//! Per-document undo and redo history.
//!
//! Entries store only the changed region (`start`, `removed`, `inserted`) plus
//! the caret before and after the change, so history memory grows with the size
//! of the edits rather than with the size of the file. A short typing burst is
//! coalesced into one entry, which is what Android Studio's undo does too.
//!
//! Keeping the saved text on the document and comparing against it means the
//! dirty marker agrees with undo without a separate flag: undoing back to the
//! saved bytes is clean, redoing away from them is dirty, and undoing past the
//! saved version is dirty as well.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// A caret position as character offsets, matching egui's cursor coordinates.
/// `primary` is the moving end, `secondary` the anchor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caret {
    pub primary: usize,
    pub secondary: usize,
}

impl Caret {
    pub fn at(offset: usize) -> Self {
        Self {
            primary: offset,
            secondary: offset,
        }
    }

    pub fn is_selection(&self) -> bool {
        self.primary != self.secondary
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    /// Text typed, pasted or deleted through the editor widget.
    Typing,
    /// A structured command such as duplicate line or toggle comment.
    Command,
}

#[derive(Clone, Debug)]
struct Edit {
    /// Byte offset in the text as it was before this edit.
    start: usize,
    removed: String,
    inserted: String,
    before: Caret,
    after: Caret,
    kind: EditKind,
}

impl Edit {
    fn bytes(&self) -> usize {
        self.removed.len() + self.inserted.len()
    }
}

/// Maximum number of undo steps and bytes of removed/inserted text kept per
/// document. Both stacks count against the byte budget.
pub const MAX_STEPS: usize = 200;
pub const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct EditHistory {
    undo: VecDeque<Edit>,
    redo: Vec<Edit>,
    bytes: usize,
    last_at: Option<Instant>,
    window: Duration,
}

impl Default for EditHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl EditHistory {
    pub fn new() -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            bytes: 0,
            last_at: None,
            window: Duration::from_millis(700),
        }
    }

    /// Coalescing window for consecutive typed characters. Tests set this to
    /// zero to assert one entry per change.
    pub fn set_coalesce_window(&mut self, window: Duration) {
        self.window = window;
    }

    /// End the current typing run, so the next change becomes its own undo
    /// step. Saving calls this, which is what makes "save, edit, undo" land on
    /// the saved version instead of jumping past it.
    pub fn break_run(&mut self) {
        self.last_at = None;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn depth(&self) -> usize {
        self.undo.len()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.bytes = 0;
        self.last_at = None;
    }

    /// Diff `old` against `new` and record the change. Returns whether an entry
    /// was added or merged.
    pub fn record(
        &mut self,
        old: &str,
        new: &str,
        kind: EditKind,
        before: Caret,
        after: Caret,
    ) -> bool {
        if old == new {
            return false;
        }
        let (start, removed, inserted) = diff(old, new);
        let edit = Edit {
            start,
            removed,
            inserted,
            before,
            after,
            kind,
        };

        let fresh = self
            .last_at
            .map(|at| at.elapsed() <= self.window)
            .unwrap_or(false);
        if fresh && kind == EditKind::Typing {
            if let Some(last) = self.undo.back_mut() {
                if let Some(merged) = merge(last, &edit) {
                    self.bytes += merged;
                    self.last_at = Some(Instant::now());
                    self.redo.clear();
                    self.trim();
                    return true;
                }
            }
        }

        let size = edit.bytes();
        self.undo.push_back(edit);
        self.bytes += size;
        self.redo.clear();
        self.last_at = Some(Instant::now());
        self.trim();
        true
    }

    /// Undo the newest entry, editing `text` in place. Returns the caret to
    /// restore after the edit was applied.
    pub fn undo(&mut self, text: &mut String) -> Option<Caret> {
        let edit = self.undo.pop_back()?;
        let end = edit.start + edit.inserted.len();
        text.replace_range(edit.start..end, &edit.removed);
        let caret = edit.before;
        self.redo.push(edit);
        self.last_at = None;
        Some(caret)
    }

    pub fn redo(&mut self, text: &mut String) -> Option<Caret> {
        let edit = self.redo.pop()?;
        let end = edit.start + edit.removed.len();
        text.replace_range(edit.start..end, &edit.inserted);
        let caret = edit.after;
        self.undo.push_back(edit);
        self.last_at = None;
        Some(caret)
    }

    /// Drop the oldest steps until the history fits the bounds.
    fn trim(&mut self) {
        while self.undo.len() > MAX_STEPS || (self.bytes > MAX_BYTES && self.undo.len() > 1) {
            if let Some(old) = self.undo.pop_front() {
                self.bytes = self.bytes.saturating_sub(old.bytes());
            } else {
                break;
            }
        }
    }
}

/// Merge `edit` into `last` when it continues the same typing run. Returns the
/// number of bytes added to the history, if merged.
fn merge(last: &mut Edit, edit: &Edit) -> Option<usize> {
    if edit.kind != EditKind::Typing {
        return None;
    }
    // Consecutive insertions: typing forwards.
    if last.removed.is_empty() && edit.removed.is_empty() {
        if last.start + last.inserted.len() == edit.start {
            last.inserted.push_str(&edit.inserted);
            last.after = edit.after;
            return Some(edit.inserted.len());
        }
        return None;
    }
    // Consecutive deletions with no replacement: backspace or delete.
    if last.inserted.is_empty() && edit.inserted.is_empty() {
        if last.start == edit.start + edit.removed.len() {
            // Backspace: the new deletion sits in front of the previous one.
            last.start = edit.start;
            let mut removed = edit.removed.clone();
            removed.push_str(&last.removed);
            last.removed = removed;
            last.after = edit.after;
            return Some(edit.removed.len());
        }
        if last.start == edit.start {
            // Forward delete: the deletion extends to the right.
            last.removed.push_str(&edit.removed);
            last.after = edit.after;
            return Some(edit.removed.len());
        }
    }
    None
}

/// Common prefix and suffix of `old` and `new`, returned as byte offsets and
/// the changed strings. Prefix and suffix are trimmed to character boundaries so
/// multi-byte text never produces an invalid slice.
fn diff(old: &str, new: &str) -> (usize, String, String) {
    let a = old.as_bytes();
    let b = new.as_bytes();
    let max = a.len().min(b.len());
    let mut prefix = 0;
    while prefix < max && a[prefix] == b[prefix] {
        prefix += 1;
    }
    while prefix > 0 && (!old.is_char_boundary(prefix) || !new.is_char_boundary(prefix)) {
        prefix -= 1;
    }

    let mut suffix = 0;
    while suffix < a.len().saturating_sub(prefix)
        && suffix < b.len().saturating_sub(prefix)
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }
    while suffix > 0
        && (!old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix))
    {
        suffix -= 1;
    }

    let old_end = old.len() - suffix;
    let new_end = new.len() - suffix;
    (
        prefix,
        old[prefix..old_end].to_string(),
        new[prefix..new_end].to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history() -> EditHistory {
        let mut h = EditHistory::new();
        h.set_coalesce_window(Duration::ZERO);
        h
    }

    fn insert(h: &mut EditHistory, text: &mut String, at: usize, value: &str) {
        let before = Caret::at(at);
        let mut new = text.clone();
        new.insert_str(at, value);
        h.record(
            text,
            &new,
            EditKind::Typing,
            before,
            Caret::at(at + value.chars().count()),
        );
        *text = new;
    }

    #[test]
    fn typing_and_backspace_round_trip() {
        let mut h = history();
        let mut text = "ac".to_string();
        insert(&mut h, &mut text, 1, "b");
        assert_eq!(text, "abc");
        let caret = h.undo(&mut text).unwrap();
        assert_eq!(text, "ac");
        assert_eq!(caret, Caret::at(1));
        let caret = h.redo(&mut text).unwrap();
        assert_eq!(text, "abc");
        assert_eq!(caret, Caret::at(2));
    }

    #[test]
    fn a_typing_burst_is_one_step() {
        let mut h = EditHistory::new();
        let mut text = String::new();
        for (index, ch) in "hello".chars().enumerate() {
            let before = Caret::at(index);
            let mut new = text.clone();
            new.push(ch);
            h.record(&text, &new, EditKind::Typing, before, Caret::at(index + 1));
            text = new;
        }
        assert_eq!(h.depth(), 1, "typing should coalesce into one step");
        h.undo(&mut text);
        assert_eq!(text, "");
    }

    #[test]
    fn non_ascii_edits_never_split_a_character() {
        let mut h = history();
        let mut text = "héllo 🌍".to_string();
        let at = text.find("🌍").unwrap();
        let before = Caret::at(text[..at].chars().count());
        let mut new = text.clone();
        new.replace_range(at..at + "🌍".len(), "wörld");
        h.record(&text, &new, EditKind::Command, before, before);
        assert_eq!(new, "héllo wörld");
        text = new;
        h.undo(&mut text);
        assert_eq!(text, "héllo 🌍");
        h.redo(&mut text);
        assert_eq!(text, "héllo wörld");
    }

    #[test]
    fn new_edit_after_undo_clears_redo() {
        let mut h = history();
        let mut text = "a".to_string();
        insert(&mut h, &mut text, 1, "b");
        h.undo(&mut text);
        assert!(h.can_redo());
        insert(&mut h, &mut text, 1, "c");
        assert!(!h.can_redo(), "a new edit must clear redo");
    }

    #[test]
    fn history_is_bounded() {
        let mut h = history();
        let mut text = String::new();
        for _ in 0..(MAX_STEPS + 25) {
            let at = text.len();
            insert(&mut h, &mut text, at, "x");
        }
        assert!(h.depth() <= MAX_STEPS);
        assert!(h.bytes() <= MAX_BYTES);
    }
}
