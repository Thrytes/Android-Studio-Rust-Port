//! Multi-caret editing model (parity catalog RS-022).
//!
//! A [`MultiCaret`] owns an ordered, non-overlapping set of [`Caret`]s - each a
//! selection anchor plus an active end - and applies one edit to all of them at
//! once. Every operation returns an [`Edit`] that records the replaced ranges
//! and both caret states, so the whole multi-caret change undoes and redoes as
//! a single unit.
//!
//! # Coordinates
//!
//! All offsets are character offsets (Unicode scalar values), never byte
//! offsets, matching the editor's caret model. Text is converted to byte
//! boundaries only right before it is sliced, so documents with multi-byte
//! characters are safe.
//!
//! # Invariants
//!
//! After every mutation:
//! - at least one caret exists (an empty set normalizes to one caret at 0);
//! - carets are sorted by their ordered range and never overlap;
//! - identical carets collapse, overlapping selections merge into their union,
//!   and a caret that falls inside another caret's selection is absorbed;
//! - [`MultiCaret::primary_index`] points at a caret that exists.
//!
//! Nothing here panics on malformed input: offsets past the end of a document
//! are clamped when an edit runs, inverted carets (`anchor > offset`) simply
//! select backwards, and a stale [`Edit`] applied to a changed document clamps
//! instead of slicing out of bounds.

/// One caret: `anchor` is where the selection started and `offset` is the
/// active end (where typing happens).
///
/// `anchor == offset` is a plain caret; otherwise the caret carries the
/// selection between the two offsets. The direction is kept as entered, so an
/// inverted caret still reports its original anchor and offset, while
/// [`Caret::range`] always returns the ordered half-open range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caret {
    /// Where the selection started (unchanged by moving the active end).
    pub anchor: usize,
    /// The active end of the selection, and the insertion point of a plain caret.
    pub offset: usize,
}

impl Caret {
    /// A plain caret (no selection) at `offset`.
    pub const fn new(offset: usize) -> Self {
        Self { anchor: offset, offset }
    }

    /// A selection from `anchor` to `offset`; either order is accepted.
    pub const fn selection(anchor: usize, offset: usize) -> Self {
        Self { anchor, offset }
    }

    /// The ordered half-open range `start..end` covered by this caret.
    pub fn range(&self) -> (usize, usize) {
        if self.anchor <= self.offset {
            (self.anchor, self.offset)
        } else {
            (self.offset, self.anchor)
        }
    }

    /// Whether this caret selects text (`anchor != offset`).
    pub fn has_selection(&self) -> bool {
        self.anchor != self.offset
    }
}

/// One replacement inside a document, in character offsets.
///
/// `start..end` was the old range, `removed` its text, and `inserted` is the
/// text that took its place. An insertion has `start == end`; a deletion has
/// an empty `inserted`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// First replaced character offset.
    pub start: usize,
    /// One past the last replaced character offset.
    pub end: usize,
    /// Text that was at `start..end` before the change.
    pub removed: String,
    /// Text that is at `start..end` after the change.
    pub inserted: String,
}

impl Change {
    /// How much the document length changes: `inserted - removed`, in characters.
    ///
    /// Positive for insertions, negative for deletions; positions after this
    /// change shift by this amount.
    pub fn delta(&self) -> isize {
        self.inserted.chars().count() as isize - (self.end - self.start) as isize
    }
}

/// A single undoable multi-caret edit: the changed ranges plus the caret state
/// on both sides of the operation.
///
/// One `Edit` covers every caret, so an editor pushes exactly one entry onto
/// its undo stack per keystroke, no matter how many carets typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    changes: Vec<Change>,
    before: MultiCaret,
    after: MultiCaret,
}

impl Edit {
    fn new(mut changes: Vec<Change>, before: MultiCaret, after: MultiCaret) -> Self {
        // A change that replaces nothing with nothing is not worth an undo entry.
        changes.retain(|change| !(change.removed.is_empty() && change.inserted.is_empty()));
        Self { changes, before, after }
    }

    /// The replaced ranges, in document order.
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    /// Caret state before the edit.
    pub fn carets_before(&self) -> &[Caret] {
        self.before.carets()
    }

    /// Caret state after the edit.
    pub fn carets_after(&self) -> &[Caret] {
        self.after.carets()
    }

    /// Whether the operation changed nothing (for example typing an empty
    /// string over plain carets).
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Reverts every change and returns the caret state from before the edit.
    ///
    /// Clamps to the current document, so undoing against a document that was
    /// modified in the meantime never panics.
    pub fn undo(&self, document: &mut String) -> MultiCaret {
        let mut prefix = 0isize;
        let prefixes: Vec<isize> = self
            .changes
            .iter()
            .map(|change| {
                let before = prefix;
                prefix += change.delta();
                before
            })
            .collect();
        for (index, change) in self.changes.iter().enumerate().rev() {
            // In the edited document this change occupies its start shifted by
            // the earlier deltas, for the length of what it inserted.
            let start = shift(change.start, prefixes[index]);
            let end = start.saturating_add(change.inserted.chars().count());
            replace_chars(document, start, end, &change.removed);
        }
        self.before.clone()
    }

    /// Re-applies every change and returns the caret state from after the edit.
    ///
    /// Clamps to the current document, so redoing against a document that was
    /// modified in the meantime never panics.
    pub fn redo(&self, document: &mut String) -> MultiCaret {
        for change in self.changes.iter().rev() {
            replace_chars(document, change.start, change.end, &change.inserted);
        }
        self.after.clone()
    }
}

/// An ordered set of independent carets that edit together.
///
/// Construct with [`MultiCaret::new`] or [`MultiCaret::from_carets`], then
/// [`MultiCaret::insert`], [`MultiCaret::backspace`] or
/// [`MultiCaret::delete_forward`] to change the document. Each call returns the
/// [`Edit`] that undoes it as one unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultiCaret {
    carets: Vec<Caret>,
    primary: usize,
}

impl MultiCaret {
    /// A single plain caret at `offset`.
    pub fn new(offset: usize) -> Self {
        Self { carets: vec![Caret::new(offset)], primary: 0 }
    }

    /// Build from arbitrary carets; the first one is the primary caret.
    ///
    /// The set is normalized: sorted, deduplicated and merged as described in
    /// the module docs, and an empty input becomes one caret at 0.
    pub fn from_carets(carets: Vec<Caret>) -> Self {
        let mut result = Self { carets: Vec::new(), primary: 0 };
        result.assign(carets);
        result
    }

    /// One selection per occurrence of `needle`, in document order.
    ///
    /// An empty needle or no match falls back to a single caret at 0. Byte
    /// matches are converted to character offsets, so non-ASCII documents keep
    /// the editor's coordinate system.
    pub fn select_all_occurrences(document: &str, needle: &str) -> Self {
        if needle.is_empty() {
            return Self::new(0);
        }
        let carets: Vec<Caret> = document
            .match_indices(needle)
            .map(|(byte, matched)| {
                let start = document[..byte].chars().count();
                Caret::selection(start, start + matched.chars().count())
            })
            .collect();
        if carets.is_empty() {
            Self::new(0)
        } else {
            Self::from_carets(carets)
        }
    }

    /// The carets, always sorted by their ordered range.
    pub fn carets(&self) -> &[Caret] {
        &self.carets
    }

    /// How many carets the set holds (at least one).
    pub fn len(&self) -> usize {
        self.carets.len()
    }

    /// Index of the primary caret - the one the viewport follows and that
    /// survives [`MultiCaret::collapse_to_primary`].
    pub fn primary_index(&self) -> usize {
        self.primary
    }

    /// The primary caret.
    pub fn primary(&self) -> Caret {
        // The invariant keeps `primary` in bounds.
        self.carets[self.primary]
    }

    /// Focus another caret; out-of-range indexes are ignored.
    pub fn set_primary(&mut self, index: usize) {
        if index < self.carets.len() {
            self.primary = index;
        }
    }

    /// Replace the whole set; the first caret passed in becomes primary.
    pub fn set_carets(&mut self, carets: Vec<Caret>) {
        self.assign(carets);
    }

    /// Add a plain caret at `offset`, merging it with any caret it overlaps.
    pub fn add_caret(&mut self, offset: usize) {
        self.add(Caret::new(offset));
    }

    /// Add a selection from `anchor` to `offset`, merging overlaps.
    pub fn add_selection(&mut self, anchor: usize, offset: usize) {
        self.add(Caret::selection(anchor, offset));
    }

    /// Remove one caret by index; the last remaining caret is kept.
    pub fn remove_caret(&mut self, index: usize) {
        if self.carets.len() <= 1 || index >= self.carets.len() {
            return;
        }
        self.carets.remove(index);
        if self.primary > index {
            self.primary -= 1;
        } else if self.primary == index {
            self.primary = self.primary.min(self.carets.len() - 1);
        }
    }

    /// Keep only the primary caret, collapsed to its active end.
    pub fn collapse_to_primary(&mut self) {
        let offset = self.primary().offset;
        self.carets = vec![Caret::new(offset)];
        self.primary = 0;
    }

    /// Insert `text` at every caret, replacing each selection.
    ///
    /// Carets end up after their inserted text. The returned edit undoes the
    /// whole operation in one step.
    pub fn insert(&mut self, document: &mut String, text: &str) -> Edit {
        let before = self.clone();
        let total = char_count(document);
        let (working, working_primary) = self.clamped(total);
        let inserted_len = text.chars().count();
        let mut changes = Vec::new();
        let mut after = Vec::new();
        let mut delta = 0isize;
        for (index, caret) in working.iter().enumerate() {
            let (start, end) = caret.range();
            let removed = slice_chars(document, start, end);
            // In the new document, the caret sits after the inserted text.
            let position = shift(start, delta) + inserted_len;
            after.push((Caret::new(position), index == working_primary));
            changes.push(Change {
                start,
                end,
                removed,
                inserted: text.to_string(),
            });
            delta += inserted_len as isize - (end - start) as isize;
        }
        apply_changes(document, &changes);
        let (carets, primary) = normalize(after);
        self.carets = carets;
        self.primary = primary;
        Edit::new(changes, before, self.clone())
    }

    /// Delete the selection or the character before every caret.
    ///
    /// A caret at offset 0 with no selection is left untouched. Carets that
    /// converge onto the same offset (two carets deleting the characters
    /// between them) merge into one.
    pub fn backspace(&mut self, document: &mut String) -> Edit {
        self.delete(document, false)
    }

    /// Delete the selection or the character after every caret.
    ///
    /// A caret at the end of the document with no selection is left untouched.
    pub fn delete_forward(&mut self, document: &mut String) -> Edit {
        self.delete(document, true)
    }

    /// Undo `edit` and restore its recorded caret state.
    pub fn apply_undo(&mut self, document: &mut String, edit: &Edit) {
        *self = edit.undo(document);
    }

    /// Redo `edit` and restore its recorded caret state.
    pub fn apply_redo(&mut self, document: &mut String, edit: &Edit) {
        *self = edit.redo(document);
    }

    fn delete(&mut self, document: &mut String, forward: bool) -> Edit {
        let before = self.clone();
        let total = char_count(document);
        let (working, working_primary) = self.clamped(total);
        let mut changes = Vec::new();
        let mut after = Vec::new();
        let mut delta = 0isize;
        for (index, caret) in working.iter().enumerate() {
            let (start, end) = caret.range();
            let (remove_start, remove_end) = if start != end {
                (start, end)
            } else if forward {
                (start, (start + 1).min(total))
            } else {
                (start.saturating_sub(1), start)
            };
            if remove_start == remove_end {
                // Nothing to delete: the caret only shifts with earlier edits.
                after.push((Caret::new(shift(start, delta)), index == working_primary));
                continue;
            }
            let removed = slice_chars(document, remove_start, remove_end);
            after.push((Caret::new(shift(remove_start, delta)), index == working_primary));
            changes.push(Change {
                start: remove_start,
                end: remove_end,
                removed,
                inserted: String::new(),
            });
            delta -= (remove_end - remove_start) as isize;
        }
        apply_changes(document, &changes);
        let (carets, primary) = normalize(after);
        self.carets = carets;
        self.primary = primary;
        Edit::new(changes, before, self.clone())
    }

    /// Normalized copy with every range clamped to a `total`-character document.
    fn clamped(&self, total: usize) -> (Vec<Caret>, usize) {
        let entries = self
            .carets
            .iter()
            .enumerate()
            .map(|(index, caret)| {
                let (start, end) = caret.range();
                (
                    Caret::selection(start.min(total), end.min(total)),
                    index == self.primary,
                )
            })
            .collect();
        normalize(entries)
    }

    fn add(&mut self, caret: Caret) {
        let entries = self
            .carets
            .iter()
            .enumerate()
            .map(|(index, existing)| (*existing, index == self.primary))
            .chain(std::iter::once((caret, false)))
            .collect();
        let (carets, primary) = normalize(entries);
        self.carets = carets;
        self.primary = primary;
    }

    fn assign(&mut self, carets: Vec<Caret>) {
        let entries = carets
            .into_iter()
            .enumerate()
            .map(|(index, caret)| (caret, index == 0))
            .collect();
        let (carets, primary) = normalize(entries);
        self.carets = carets;
        self.primary = primary;
    }
}

/// Merge overlapping carets and pick the primary index.
///
/// Sorted by ordered range; equal or overlapping entries fold into one caret
/// whose selection is the union, and the primary flag of any member keeps the
/// merged caret primary. An empty input yields a single caret at 0.
fn normalize(entries: Vec<(Caret, bool)>) -> (Vec<Caret>, usize) {
    let mut sorted = entries;
    sorted.sort_by_key(|(caret, primary)| {
        let (start, end) = caret.range();
        (start, end, !*primary)
    });
    let mut merged: Vec<(Caret, bool)> = Vec::new();
    for (caret, primary) in sorted {
        if let Some((previous, previous_primary)) = merged.last_mut() {
            if let Some(union) = merge_pair(*previous, caret) {
                *previous = union;
                *previous_primary = *previous_primary || primary;
                continue;
            }
        }
        merged.push((caret, primary));
    }
    if merged.is_empty() {
        return (vec![Caret::new(0)], 0);
    }
    let primary = merged.iter().position(|(_, primary)| *primary).unwrap_or(0);
    (merged.into_iter().map(|(caret, _)| caret).collect(), primary)
}

/// Union of two carets that overlap, or `None` when they are independent.
///
/// Two ranges overlap when they share a character. A plain caret counts as a
/// point that belongs to a selection when it lies on either boundary, so
/// `[0, 4)` plus a caret at 4 folds into one selection while two adjacent
/// selections `[0, 3)` and `[3, 6)` stay independent.
fn merge_pair(a: Caret, b: Caret) -> Option<Caret> {
    let (a_start, a_end) = a.range();
    let (b_start, b_end) = b.range();
    let overlaps = match (a_start == a_end, b_start == b_end) {
        (false, false) => b_start < a_end,
        (true, false) => b_start <= a_start && a_start <= b_end,
        (false, true) => a_start <= b_start && b_start <= a_end,
        (true, true) => a_start == b_start,
    };
    if !overlaps {
        return None;
    }
    Some(Caret::selection(a_start.min(b_start), a_end.max(b_end)))
}

/// Apply changes given in ascending, disjoint old-document coordinates.
///
/// Applied back to front so earlier offsets stay valid while later text is
/// replaced.
fn apply_changes(document: &mut String, changes: &[Change]) {
    for change in changes.iter().rev() {
        replace_chars(document, change.start, change.end, &change.inserted);
    }
}

/// Number of characters (Unicode scalar values) in `text`.
fn char_count(text: &str) -> usize {
    text.chars().count()
}

/// Byte offset of character `char_offset`, clamped to the end of `text`.
///
/// Always a char boundary, which is what makes the slicing helpers panic-free.
fn byte_offset(text: &str, char_offset: usize) -> usize {
    match text.char_indices().nth(char_offset) {
        Some((byte, _)) => byte,
        None => text.len(),
    }
}

/// The `start..end` character slice of `text`, ordered and clamped.
fn slice_chars(text: &str, start: usize, end: usize) -> String {
    let (start, end) = order(start, end);
    let start_byte = byte_offset(text, start);
    let end_byte = byte_offset(text, end).max(start_byte);
    text[start_byte..end_byte].to_string()
}

/// Replace the `start..end` character range of `text` with `with`.
///
/// Clamps to the document and never slices through a multi-byte character, so
/// stale offsets from an edit applied to changed text cannot panic.
fn replace_chars(text: &mut String, start: usize, end: usize, with: &str) {
    let (start, end) = order(start, end);
    let start_byte = byte_offset(text, start);
    let end_byte = byte_offset(text, end).max(start_byte);
    text.replace_range(start_byte..end_byte, with);
}

fn order(start: usize, end: usize) -> (usize, usize) {
    if start <= end {
        (start, end)
    } else {
        (end, start)
    }
}

/// `offset` moved by `delta`, saturating at both ends instead of overflowing.
fn shift(offset: usize, delta: isize) -> usize {
    if delta >= 0 {
        offset.saturating_add(delta as usize)
    } else {
        offset.saturating_sub(delta.unsigned_abs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_types_at_every_caret() {
        let mut text = "abc".to_string();
        let mut carets = MultiCaret::from_carets(vec![Caret::new(0), Caret::new(2)]);
        let edit = carets.insert(&mut text, "X");
        assert_eq!(text, "XabXc");
        assert_eq!(carets.carets(), &[Caret::new(1), Caret::new(4)]);
        assert_eq!(edit.changes().len(), 2);
    }

    #[test]
    fn insert_replaces_selections_and_shifts_later_carets() {
        let mut text = "hello world".to_string();
        let mut carets =
            MultiCaret::from_carets(vec![Caret::selection(0, 5), Caret::new(6)]);
        carets.insert(&mut text, "HI");
        assert_eq!(text, "HI HIworld");
        assert_eq!(carets.carets(), &[Caret::new(2), Caret::new(5)]);
    }

    #[test]
    fn one_edit_undoes_the_whole_keystroke() {
        let original = "one two three".to_string();
        let mut text = original.clone();
        let mut carets = MultiCaret::from_carets(vec![Caret::new(3), Caret::new(7)]);
        let before = carets.carets().to_vec();
        let edit = carets.insert(&mut text, "_");
        assert_eq!(text, "one_ two_ three");

        let restored = edit.undo(&mut text);
        assert_eq!(text, original);
        assert_eq!(restored.carets(), before.as_slice());

        let redone = edit.redo(&mut text);
        assert_eq!(text, "one_ two_ three");
        assert_eq!(redone.carets(), carets.carets());
    }

    #[test]
    fn apply_undo_and_redo_restore_the_multicaret_state() {
        let mut text = "left right".to_string();
        let mut carets = MultiCaret::from_carets(vec![Caret::new(0), Caret::new(5)]);
        let before = carets.clone();
        let edit = carets.insert(&mut text, "+");
        assert_ne!(carets, before);

        carets.apply_undo(&mut text, &edit);
        assert_eq!(carets, before);
        assert_eq!(text, "left right");

        carets.apply_redo(&mut text, &edit);
        assert_eq!(text, "+left +right");
    }

    #[test]
    fn backspace_deletes_before_every_caret() {
        let mut text = "abcd".to_string();
        let mut carets = MultiCaret::from_carets(vec![Caret::new(1), Caret::new(3)]);
        carets.backspace(&mut text);
        assert_eq!(text, "bd");
        assert_eq!(carets.carets(), &[Caret::new(0), Caret::new(1)]);
    }

    #[test]
    fn backspace_at_zero_is_a_no_op() {
        let mut text = "ab".to_string();
        let mut carets = MultiCaret::from_carets(vec![Caret::new(0), Caret::new(2)]);
        let edit = carets.backspace(&mut text);
        assert_eq!(text, "a");
        assert_eq!(carets.carets(), &[Caret::new(0), Caret::new(1)]);
        assert_eq!(edit.changes().len(), 1);
    }

    #[test]
    fn backspace_converges_carets_onto_one_position() {
        let mut text = "abc".to_string();
        let mut carets = MultiCaret::from_carets(vec![Caret::new(1), Caret::new(2)]);
        carets.backspace(&mut text);
        assert_eq!(text, "c");
        assert_eq!(carets.carets(), &[Caret::new(0)]);
    }

    #[test]
    fn backspace_deletes_a_selection_instead_of_one_character() {
        let mut text = "keep drop keep".to_string();
        let mut carets = MultiCaret::from_carets(vec![Caret::selection(5, 9)]);
        carets.backspace(&mut text);
        assert_eq!(text, "keep  keep");
        assert_eq!(carets.carets(), &[Caret::new(5)]);
    }

    #[test]
    fn delete_forward_removes_after_every_caret() {
        let mut text = "abcd".to_string();
        let mut carets = MultiCaret::from_carets(vec![Caret::new(0), Caret::new(2)]);
        carets.delete_forward(&mut text);
        assert_eq!(text, "bd");
        assert_eq!(carets.carets(), &[Caret::new(0), Caret::new(1)]);
    }

    #[test]
    fn delete_forward_at_end_is_a_no_op() {
        let mut text = "ab".to_string();
        let mut carets = MultiCaret::new(2);
        let edit = carets.delete_forward(&mut text);
        assert_eq!(text, "ab");
        assert!(edit.is_empty());
        assert_eq!(carets.carets(), &[Caret::new(2)]);
    }

    #[test]
    fn offsets_count_characters_not_bytes() {
        let mut text = "héllo wörld".to_string();
        let mut carets = MultiCaret::from_carets(vec![Caret::new(2), Caret::new(8)]);
        carets.insert(&mut text, "→");
        assert_eq!(text, "hé→llo wö→rld");
        assert_eq!(carets.carets(), &[Caret::new(3), Caret::new(10)]);
    }

    #[test]
    fn multibyte_backspace_removes_one_character() {
        let mut text = "añb".to_string();
        let mut carets = MultiCaret::new(2);
        carets.backspace(&mut text);
        assert_eq!(text, "ab");
        assert_eq!(carets.carets(), &[Caret::new(1)]);
    }

    #[test]
    fn carets_past_the_end_are_clamped() {
        let mut text = "abc".to_string();
        let mut carets =
            MultiCaret::from_carets(vec![Caret::new(10), Caret::new(usize::MAX)]);
        carets.insert(&mut text, "X");
        assert_eq!(text, "abcX");
        assert_eq!(carets.carets(), &[Caret::new(4)]);
    }

    #[test]
    fn inverted_caret_selects_backwards() {
        let caret = Caret::selection(5, 1);
        assert_eq!(caret.range(), (1, 5));
        assert!(caret.has_selection());

        let mut text = "abcdef".to_string();
        let mut carets = MultiCaret::from_carets(vec![caret]);
        carets.insert(&mut text, "-");
        assert_eq!(text, "a-f");
        assert_eq!(carets.carets(), &[Caret::new(2)]);
    }

    #[test]
    fn single_reversed_caret_keeps_its_direction() {
        let carets = MultiCaret::from_carets(vec![Caret::selection(3, 1)]);
        assert_eq!(carets.carets(), &[Caret::selection(3, 1)]);
    }

    #[test]
    fn empty_caret_set_normalizes_to_one_caret() {
        let carets = MultiCaret::from_carets(vec![]);
        assert_eq!(carets.carets(), &[Caret::new(0)]);
        assert_eq!(carets.primary_index(), 0);
    }

    #[test]
    fn duplicate_carets_collapse() {
        let carets =
            MultiCaret::from_carets(vec![Caret::new(3), Caret::new(3), Caret::new(1)]);
        assert_eq!(carets.carets(), &[Caret::new(1), Caret::new(3)]);
    }

    #[test]
    fn overlapping_selections_merge_into_their_union() {
        let carets = MultiCaret::from_carets(vec![
            Caret::selection(0, 4),
            Caret::selection(3, 6),
        ]);
        assert_eq!(carets.carets(), &[Caret::selection(0, 6)]);
        assert_eq!(carets.len(), 1);
    }

    #[test]
    fn adjacent_selections_stay_independent() {
        let carets = MultiCaret::from_carets(vec![
            Caret::selection(0, 3),
            Caret::selection(3, 6),
        ]);
        assert_eq!(carets.len(), 2);
    }

    #[test]
    fn caret_inside_a_selection_is_absorbed() {
        let carets = MultiCaret::from_carets(vec![Caret::selection(0, 4), Caret::new(2)]);
        assert_eq!(carets.carets(), &[Caret::selection(0, 4)]);
    }

    #[test]
    fn primary_caret_survives_sorting_and_additions() {
        let mut carets = MultiCaret::from_carets(vec![Caret::new(5), Caret::new(1)]);
        assert_eq!(carets.primary_index(), 1);
        assert_eq!(carets.primary(), Caret::new(5));

        carets.add_caret(3);
        assert_eq!(carets.carets(), &[Caret::new(1), Caret::new(3), Caret::new(5)]);
        assert_eq!(carets.primary(), Caret::new(5));
        assert_eq!(carets.primary_index(), 2);
    }

    #[test]
    fn adding_a_caret_inside_a_selection_extends_it() {
        let mut carets = MultiCaret::from_carets(vec![Caret::selection(2, 4)]);
        carets.add_selection(0, 3);
        assert_eq!(carets.carets(), &[Caret::selection(0, 4)]);
    }

    #[test]
    fn remove_caret_keeps_one_and_fixes_the_primary() {
        let mut carets = MultiCaret::from_carets(vec![
            Caret::new(1),
            Caret::new(3),
            Caret::new(5),
        ]);
        carets.set_primary(1);
        carets.remove_caret(0);
        assert_eq!(carets.carets(), &[Caret::new(3), Caret::new(5)]);
        assert_eq!(carets.primary(), Caret::new(3));

        carets.remove_caret(0);
        carets.remove_caret(0);
        assert_eq!(carets.len(), 1);
        assert_eq!(carets.carets(), &[Caret::new(5)]);
    }

    #[test]
    fn collapse_to_primary_keeps_the_active_end() {
        let mut carets =
            MultiCaret::from_carets(vec![Caret::selection(1, 4), Caret::new(7)]);
        assert_eq!(carets.primary(), Caret::selection(1, 4));
        carets.collapse_to_primary();
        assert_eq!(carets.carets(), &[Caret::new(4)]);
    }

    #[test]
    fn set_carets_keeps_the_first_input_primary() {
        let mut carets = MultiCaret::new(5);
        carets.set_carets(vec![Caret::new(9), Caret::new(2)]);
        assert_eq!(carets.carets(), &[Caret::new(2), Caret::new(9)]);
        assert_eq!(carets.primary(), Caret::new(9));
    }

    #[test]
    fn select_all_occurrences_selects_every_match() {
        let carets = MultiCaret::select_all_occurrences("foo bar foo baz foo", "foo");
        assert_eq!(carets.len(), 3);
        assert_eq!(
            carets.carets(),
            &[
                Caret::selection(0, 3),
                Caret::selection(8, 11),
                Caret::selection(16, 19)
            ]
        );
    }

    #[test]
    fn select_all_occurrences_converts_bytes_to_characters() {
        let carets = MultiCaret::select_all_occurrences("é é", "é");
        assert_eq!(carets.carets(), &[Caret::selection(0, 1), Caret::selection(2, 3)]);
    }

    #[test]
    fn select_all_occurrences_falls_back_to_one_caret() {
        assert_eq!(
            MultiCaret::select_all_occurrences("foo", "").carets(),
            &[Caret::new(0)]
        );
        assert_eq!(
            MultiCaret::select_all_occurrences("foo", "zzz").carets(),
            &[Caret::new(0)]
        );
    }

    #[test]
    fn empty_insert_is_an_empty_edit() {
        let mut text = "abc".to_string();
        let mut carets = MultiCaret::from_carets(vec![Caret::new(1), Caret::new(2)]);
        let edit = carets.insert(&mut text, "");
        assert_eq!(text, "abc");
        assert!(edit.is_empty());
        assert_eq!(carets.carets(), &[Caret::new(1), Caret::new(2)]);
    }

    #[test]
    fn edit_records_removed_and_inserted_text() {
        let mut text = "hello".to_string();
        let mut carets =
            MultiCaret::from_carets(vec![Caret::selection(0, 2), Caret::selection(3, 5)]);
        let edit = carets.insert(&mut text, "X");
        assert_eq!(text, "XlX");
        assert_eq!(edit.changes().len(), 2);
        assert_eq!(edit.changes()[0].removed, "he");
        assert_eq!(edit.changes()[0].inserted, "X");
        assert_eq!(edit.changes()[1].removed, "lo");
    }

    #[test]
    fn multiline_insert_keeps_offsets_in_sync() {
        let mut text = "if (x) {}".to_string();
        let mut carets = MultiCaret::from_carets(vec![Caret::new(7), Caret::new(8)]);
        carets.insert(&mut text, "\n    ");
        assert_eq!(text, "if (x) \n    {\n    }");
        assert_eq!(carets.carets(), &[Caret::new(12), Caret::new(18)]);
    }

    #[test]
    fn stale_edit_applied_to_a_changed_document_never_panics() {
        let mut text = "abcdef".to_string();
        let mut carets = MultiCaret::from_carets(vec![Caret::new(1), Caret::new(4)]);
        let edit = carets.insert(&mut text, "XY");

        // The document changed underneath the recorded offsets.
        text = "z".to_string();
        let restored = edit.undo(&mut text);
        assert!(!restored.carets().is_empty());

        let mut unicode = "é".to_string();
        let redone = edit.redo(&mut unicode);
        assert!(!redone.carets().is_empty());
    }

    #[test]
    fn garbage_offsets_never_panic() {
        let mut text = "ab".to_string();
        let carets = vec![
            Caret::selection(usize::MAX, 0),
            Caret::selection(1, usize::MAX),
            Caret::new(usize::MAX),
        ];
        let mut multi = MultiCaret::from_carets(carets);
        let edit = multi.insert(&mut text, "ok");
        assert!(text.contains("ok"));
        let mut changed = String::from("x");
        let _ = edit.undo(&mut changed);
        let _ = edit.redo(&mut changed);
    }
}
