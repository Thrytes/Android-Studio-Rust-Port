//! Workspace time travel: bounded local checkpoints of changed files.
//!
//! A checkpoint is a snapshot of the files the editor knows about at one
//! moment, plus the files that were deleted since the previous checkpoint.
//! Restoring is selective and cautious:
//!
//! - only the paths the caller selects are written,
//! - a file whose current text changed externally since the checkpoint is a
//!   conflict and is refused unless forced,
//! - a file the checkpoint never contained is never dropped.
//!
//! A successful restore is bracketed by an undo/redo history, so the user can
//! step back out of a time jump. Everything here is std only and free of crate
//! references, so the file can be compiled and tested on its own as a crate
//! root: `rustc --edition 2021 --test src\checkpoint.rs`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// One checkpoint: the changed files and the files deleted since the previous
/// checkpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// Monotonic id, unique for the lifetime of its [`Store`].
    pub id: u64,
    /// Free-form label shown in the history list.
    pub label: String,
    /// Path to text at the moment of the checkpoint.
    pub files: BTreeMap<String, String>,
    /// Paths that existed at the previous checkpoint and no longer do.
    pub deleted: BTreeSet<String>,
}

/// What restoring a checkpoint would do to one path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// The checkpoint has the file and neither the workspace nor the last
    /// recorded state does: nothing remembered is overwritten.
    Added,
    /// Both sides have the file with different text.
    Modified,
    /// The checkpoint recorded the file as deleted and the workspace has it.
    Deleted,
    /// The checkpoint has the file, the workspace lost it, but the last
    /// recorded state still had it: restoring recovers a deleted file.
    Restored,
}

/// One path of a [`Store::preview`] with its change and conflict state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub path: String,
    pub change: Change,
    /// True when the current text differs from both the checkpoint and the
    /// last recorded state: someone changed the file outside the editor.
    pub conflict: bool,
}

/// Why a restore was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RestoreError {
    /// No checkpoint with this id is kept any more.
    UnknownSnapshot(u64),
    /// The path changed externally since the checkpoint; pass `force` to
    /// overwrite it anyway.
    Conflict(String),
}

impl std::fmt::Display for RestoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RestoreError::UnknownSnapshot(id) => write!(f, "unknown checkpoint {id}"),
            RestoreError::Conflict(path) => {
                write!(
                    f,
                    "{path} changed since the checkpoint; restore it with force"
                )
            }
        }
    }
}

impl std::error::Error for RestoreError {}

/// One completed restore kept for undo/redo.
struct History {
    before: BTreeMap<String, String>,
    after: BTreeMap<String, String>,
}

/// Bounded checkpoint history with undo/redo for restores.
pub struct Store {
    capacity: usize,
    next_id: u64,
    snapshots: VecDeque<Snapshot>,
    /// Files of the most recent checkpoint, to detect deletions.
    last: BTreeMap<String, String>,
    /// Cumulative deletions of the most recent checkpoint.
    last_deleted: BTreeSet<String>,
    history: Vec<History>,
    /// Number of history entries applied; redo starts here.
    cursor: usize,
}

impl Store {
    /// A store keeping at most `capacity` checkpoints (at least one).
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            next_id: 1,
            snapshots: VecDeque::new(),
            last: BTreeMap::new(),
            last_deleted: BTreeSet::new(),
            history: Vec::new(),
            cursor: 0,
        }
    }

    /// Record `files` as a new checkpoint and return its id.
    ///
    /// Deletions are cumulative: a file missing from `files` but present at
    /// the previous checkpoint (or already deleted) is recorded as deleted
    /// until it reappears. The oldest checkpoint is dropped past `capacity`.
    pub fn record(&mut self, files: &BTreeMap<String, String>, label: &str) -> u64 {
        let mut deleted = self.last_deleted.clone();
        for path in self.last.keys() {
            if !files.contains_key(path) {
                deleted.insert(path.clone());
            }
        }
        for path in files.keys() {
            deleted.remove(path);
        }

        let id = self.next_id;
        self.next_id += 1;
        self.snapshots.push_back(Snapshot {
            id,
            label: label.to_string(),
            files: files.clone(),
            deleted: deleted.clone(),
        });
        while self.snapshots.len() > self.capacity {
            self.snapshots.pop_front();
        }
        self.last = files.clone();
        self.last_deleted = deleted;
        id
    }

    /// Kept checkpoints, oldest first.
    pub fn list(&self) -> Vec<&Snapshot> {
        self.snapshots.iter().collect()
    }

    /// One kept checkpoint by id.
    pub fn get(&self, id: u64) -> Option<&Snapshot> {
        self.snapshots.iter().find(|snapshot| snapshot.id == id)
    }

    /// What restoring `id` over `current` would change, sorted by path.
    ///
    /// Only paths the checkpoint knows are listed: files it contains and
    /// files it recorded as deleted. An unknown id has nothing to preview.
    pub fn preview(&self, id: u64, current: &BTreeMap<String, String>) -> Vec<Preview> {
        let Some(snapshot) = self.get(id) else {
            return Vec::new();
        };
        let mut out: BTreeMap<String, Preview> = BTreeMap::new();
        for (path, checkpoint) in &snapshot.files {
            let now = current.get(path);
            if now == Some(checkpoint) {
                continue; // already at the checkpoint state
            }
            let change = if now.is_none() {
                if self.last.contains_key(path) {
                    Change::Restored
                } else {
                    Change::Added
                }
            } else {
                Change::Modified
            };
            let conflict = now != Some(checkpoint) && now != self.last.get(path);
            out.insert(
                path.clone(),
                Preview {
                    path: path.clone(),
                    change,
                    conflict,
                },
            );
        }
        for path in &snapshot.deleted {
            let Some(now) = current.get(path) else {
                continue; // already deleted
            };
            // The checkpoint says "deleted", so its text is absent; the
            // current content is an external change unless it matches the
            // last recorded state (which can only happen after a re-add).
            let conflict = Some(now) != self.last.get(path);
            out.insert(
                path.clone(),
                Preview {
                    path: path.clone(),
                    change: Change::Deleted,
                    conflict,
                },
            );
        }
        out.into_values().collect()
    }

    /// Restore only the `selected` paths of `id` into `current`.
    ///
    /// Paths the checkpoint does not know are left untouched, and a file is
    /// only removed when the checkpoint explicitly recorded it as deleted.
    /// Conflicting paths are refused unless `force` is set. A successful
    /// restore that changes something is pushed onto the undo history.
    pub fn restore(
        &mut self,
        id: u64,
        current: &BTreeMap<String, String>,
        selected: &[String],
        force: bool,
    ) -> Result<BTreeMap<String, String>, RestoreError> {
        let Some(snapshot) = self.get(id).cloned() else {
            return Err(RestoreError::UnknownSnapshot(id));
        };
        let preview = self.preview(id, current);
        let mut out = current.clone();
        for path in selected {
            let Some(entry) = preview.iter().find(|entry| &entry.path == path) else {
                continue; // no change, or a path the checkpoint never knew
            };
            if entry.conflict && !force {
                return Err(RestoreError::Conflict(path.clone()));
            }
            match entry.change {
                Change::Added | Change::Modified | Change::Restored => {
                    if let Some(text) = snapshot.files.get(path) {
                        out.insert(path.clone(), text.clone());
                    }
                }
                Change::Deleted => {
                    out.remove(path);
                }
            }
        }
        if out != *current {
            self.push_history(current.clone(), out.clone());
        }
        Ok(out)
    }

    /// Method-level restoration: replace the body of `method` in `path` with
    /// the checkpoint's version and keep the rest of the current file.
    ///
    /// Method bodies are found by text search and a brace counter that skips
    /// strings and comments; this is a heuristic, not a parser, so an unusual
    /// signature (or a method missing on either side) returns `None` instead
    /// of guessing.
    pub fn restore_method(
        &self,
        id: u64,
        path: &str,
        method: &str,
        current: &BTreeMap<String, String>,
    ) -> Option<String> {
        let snapshot = self.get(id)?;
        let checkpoint = snapshot.files.get(path)?;
        let now = current.get(path)?;
        let (now_start, now_end) = method_body_span(now, method)?;
        let (old_start, old_end) = method_body_span(checkpoint, method)?;
        let mut out = String::with_capacity(now.len() + (old_end - old_start));
        out.push_str(&now[..now_start]);
        out.push_str(&checkpoint[old_start..old_end]);
        out.push_str(&now[now_end..]);
        Some(out)
    }

    /// Undo the last applied restore, returning the state before it.
    pub fn undo(&mut self) -> Option<BTreeMap<String, String>> {
        if self.cursor == 0 {
            return None;
        }
        self.cursor -= 1;
        Some(self.history[self.cursor].before.clone())
    }

    /// Redo the restore last undone, returning the restored state.
    pub fn redo(&mut self) -> Option<BTreeMap<String, String>> {
        if self.cursor >= self.history.len() {
            return None;
        }
        let state = self.history[self.cursor].after.clone();
        self.cursor += 1;
        Some(state)
    }

    /// Keep one restore, dropping redo entries and the oldest history entry
    /// past the store capacity.
    fn push_history(&mut self, before: BTreeMap<String, String>, after: BTreeMap<String, String>) {
        self.history.truncate(self.cursor);
        self.history.push(History { before, after });
        self.cursor += 1;
        while self.history.len() > self.capacity {
            self.history.remove(0);
            self.cursor -= 1;
        }
    }
}

/// Byte range of the body of `method` (text between its braces).
///
/// The method is an occurrence of `method(` whose line also names `fun`, so a
/// call site is not mistaken for a declaration. The matching brace skips
/// string, character and comment contents.
fn method_body_span(text: &str, method: &str) -> Option<(usize, usize)> {
    if method.is_empty() {
        return None;
    }
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mut search = 0;
    while let Some(found) = text[search..].find(method) {
        let start = search + found;
        search = start + method.len();
        let before = text[..start].chars().next_back();
        let after_char = text[start + method.len()..].chars().next();
        if before.is_some_and(is_word) || after_char.is_some_and(is_word) {
            continue;
        }
        let after = &text[start + method.len()..];
        let trimmed = after.trim_start();
        if !trimmed.starts_with('(') {
            continue;
        }
        let line_start = text[..start]
            .rfind('\n')
            .map(|index| index + 1)
            .unwrap_or(0);
        let head = &text[line_start..start];
        if !head.split_whitespace().any(|word| word == "fun") {
            continue;
        }
        let Some(open_offset) = after.find('{') else {
            continue;
        };
        let open = start + method.len() + open_offset;
        let close = matching_brace(text, open)?;
        return Some((open + 1, close));
    }
    None
}

/// Index of the brace matching the `{` at `open`, skipping strings and
/// comments so a `}` inside them cannot close the body early.
fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escape = false;
    let mut line_comment = false;
    let mut block_comment = false;
    for (offset, ch) in text[open..].char_indices() {
        let index = open + offset;
        let next = &text[index + ch.len_utf8()..];
        if line_comment {
            if ch == '\n' {
                line_comment = false;
            }
            continue;
        }
        if block_comment {
            if ch == '*' && next.starts_with('/') {
                block_comment = false;
            }
            continue;
        }
        if let Some(open_quote) = quote {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == open_quote {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' => quote = Some('"'),
            '\'' => quote = Some('\''),
            '/' if next.starts_with('/') => line_comment = true,
            '/' if next.starts_with('*') => block_comment = true,
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(path, text)| (path.to_string(), text.to_string()))
            .collect()
    }

    fn preview_map(
        store: &Store,
        id: u64,
        current: &BTreeMap<String, String>,
    ) -> BTreeMap<String, (Change, bool)> {
        store
            .preview(id, current)
            .into_iter()
            .map(|entry| (entry.path, (entry.change, entry.conflict)))
            .collect()
    }

    #[test]
    fn record_is_bounded_and_ids_stay_monotonic() {
        let mut store = Store::new(2);
        let first = store.record(&files(&[("a.kt", "1")]), "one");
        let second = store.record(&files(&[("a.kt", "2")]), "two");
        let third = store.record(&files(&[("a.kt", "3")]), "three");
        assert!(first < second && second < third);
        assert_eq!(store.list().len(), 2);
        assert!(store.get(first).is_none(), "oldest checkpoint is dropped");
        assert_eq!(store.get(third).unwrap().files["a.kt"], "3");
        assert_eq!(
            store.list().iter().map(|s| s.id).collect::<Vec<_>>(),
            vec![second, third]
        );
        // A zero capacity still keeps the newest checkpoint.
        let mut tiny = Store::new(0);
        let id = tiny.record(&files(&[("a.kt", "x")]), "only");
        assert!(tiny.get(id).is_some());
    }

    #[test]
    fn record_tracks_deleted_files() {
        let mut store = Store::new(4);
        store.record(&files(&[("a.kt", "a"), ("b.kt", "b")]), "both");
        let gone = store.record(&files(&[("a.kt", "a2")]), "b gone");
        let snapshot = store.get(gone).unwrap();
        assert_eq!(
            snapshot.deleted.iter().cloned().collect::<Vec<_>>(),
            vec!["b.kt".to_string()]
        );
        // The deletion is cumulative while the file stays missing.
        let still = store.record(&files(&[("a.kt", "a3")]), "b still gone");
        assert!(store.get(still).unwrap().deleted.contains("b.kt"));
        // Re-adding the file clears the deletion.
        let back = store.record(&files(&[("a.kt", "a4"), ("b.kt", "b2")]), "b back");
        assert!(store.get(back).unwrap().deleted.is_empty());
    }

    #[test]
    fn preview_labels_each_change() {
        let mut store = Store::new(4);
        store.record(
            &files(&[("mod.kt", "old"), ("gone.kt", "x"), ("del.kt", "y")]),
            "base",
        );
        let second = store.record(&files(&[("mod.kt", "old"), ("gone.kt", "x")]), "del gone");
        let current = files(&[("mod.kt", "external"), ("del.kt", "y again")]);
        let preview = preview_map(&store, second, &current);
        assert_eq!(preview["mod.kt"], (Change::Modified, true));
        assert_eq!(preview["gone.kt"], (Change::Restored, true));
        assert_eq!(preview["del.kt"], (Change::Deleted, true));
        // The workspace already at the last recorded state has nothing to restore.
        let recorded = files(&[("mod.kt", "old"), ("gone.kt", "x")]);
        assert!(store.preview(second, &recorded).is_empty());
        // A file only the checkpoint knows (a later checkpoint dropped it)
        // is Added, without a conflict.
        let added = store.record(
            &files(&[("mod.kt", "old"), ("gone.kt", "x"), ("new.kt", "n")]),
            "new",
        );
        store.record(
            &files(&[("mod.kt", "old"), ("gone.kt", "x")]),
            "new dropped",
        );
        let preview = preview_map(&store, added, &recorded);
        assert_eq!(preview["new.kt"], (Change::Added, false));
        // Unknown ids preview nothing.
        assert!(store.preview(999, &current).is_empty());
    }

    #[test]
    fn restore_only_selected_paths_and_refuses_conflicts() {
        let mut store = Store::new(4);
        let id = store.record(&files(&[("a.kt", "checkpoint"), ("b.kt", "b-old")]), "base");
        let current = files(&[("a.kt", "external"), ("b.kt", "b-old"), ("mine.kt", "keep")]);

        let error = store
            .restore(id, &current, &["a.kt".to_string()], false)
            .unwrap_err();
        assert_eq!(error, RestoreError::Conflict("a.kt".to_string()));

        let restored = store
            .restore(id, &current, &["a.kt".to_string()], true)
            .unwrap();
        assert_eq!(restored["a.kt"], "checkpoint");
        assert_eq!(restored["b.kt"], "b-old", "unselected path is untouched");
        assert_eq!(restored["mine.kt"], "keep", "unknown path is never dropped");

        assert_eq!(
            store.restore(999, &current, &[], false).unwrap_err(),
            RestoreError::UnknownSnapshot(999)
        );
        // An empty selection is a no-op.
        assert_eq!(store.restore(id, &current, &[], false).unwrap(), current);
    }

    #[test]
    fn restore_deletes_only_recorded_deletions() {
        let mut store = Store::new(4);
        store.record(&files(&[("a.kt", "a"), ("b.kt", "b")]), "both");
        let id = store.record(&files(&[("a.kt", "a")]), "b deleted");
        let current = files(&[("a.kt", "a"), ("b.kt", "b"), ("c.kt", "c")]);
        let restored = store
            .restore(
                id,
                &current,
                &["b.kt".to_string(), "c.kt".to_string()],
                true,
            )
            .unwrap();
        assert!(!restored.contains_key("b.kt"), "recorded deletion applies");
        assert_eq!(restored["c.kt"], "c", "unknown file is kept");
    }

    #[test]
    fn undo_and_redo_bracket_a_restore() {
        let mut store = Store::new(4);
        let base = store.record(&files(&[("a.kt", "old")]), "base");
        store.record(&files(&[("a.kt", "new")]), "later");
        let current = files(&[("a.kt", "new")]);

        // No conflict: the workspace still matches the last recorded state.
        let restored = store
            .restore(base, &current, &["a.kt".to_string()], false)
            .unwrap();
        assert_eq!(restored["a.kt"], "old");

        assert_eq!(store.undo().unwrap()["a.kt"], "new");
        assert_eq!(store.redo().unwrap()["a.kt"], "old");
        assert!(store.redo().is_none(), "nothing left to redo");
        assert_eq!(store.undo().unwrap()["a.kt"], "new");
        assert!(store.undo().is_none(), "history is exhausted");

        // A new restore truncates the redo branch.
        store
            .restore(base, &current, &["a.kt".to_string()], true)
            .unwrap();
        assert!(store.redo().is_none());
    }

    #[test]
    fn history_is_bounded_by_the_store_capacity() {
        let mut store = Store::new(1);
        let base = store.record(&files(&[("a.kt", "one")]), "base");
        let current = files(&[("a.kt", "two")]);
        store
            .restore(base, &current, &["a.kt".to_string()], true)
            .unwrap();
        store
            .restore(base, &current, &["a.kt".to_string()], true)
            .unwrap();
        assert!(store.undo().is_some());
        assert!(store.undo().is_none(), "only one restore is kept");
    }

    #[test]
    fn restore_method_replaces_only_the_named_body() {
        let checkpoint =
            "class A {\n    fun keep() { old }\n    fun target() {\n        oldCall()\n    }\n}\n";
        let current = "class A {\n    fun keep() { new }\n    fun target() {\n        newCall()\n        more()\n    }\n}\n";
        let mut store = Store::new(2);
        let id = store.record(&files(&[("A.kt", checkpoint)]), "base");
        let now = files(&[("A.kt", current)]);

        let merged = store.restore_method(id, "A.kt", "target", &now).unwrap();
        assert_eq!(
            merged,
            "class A {\n    fun keep() { new }\n    fun target() {\n        oldCall()\n    }\n}\n"
        );

        assert!(store.restore_method(id, "A.kt", "missing", &now).is_none());
        assert!(store.restore_method(999, "A.kt", "target", &now).is_none());
        assert!(store
            .restore_method(id, "Other.kt", "target", &now)
            .is_none());
        // A method present in only one version has nothing to merge with.
        let only_current = files(&[("A.kt", "fun extra() { x }\n")]);
        assert!(store
            .restore_method(id, "A.kt", "extra", &only_current)
            .is_none());
    }

    #[test]
    fn method_matching_ignores_braces_in_strings_and_comments() {
        let checkpoint = "fun target() {\n    one()\n}\nfun after() { keep() }\n";
        let current =
            "fun target() {\n    val s = \"}\"\n    // }\n    two()\n}\nfun after() { keep() }\n";
        let mut store = Store::new(2);
        let id = store.record(&files(&[("A.kt", checkpoint)]), "base");
        let merged = store
            .restore_method(id, "A.kt", "target", &files(&[("A.kt", current)]))
            .unwrap();
        assert_eq!(
            merged,
            "fun target() {\n    one()\n}\nfun after() { keep() }\n"
        );
    }
}
