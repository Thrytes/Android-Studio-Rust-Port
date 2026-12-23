//! Workspace-wide edit transactions for rename, move and extract refactorings.
//!
//! A refactoring produces one batch of edits spread over many files. This
//! module treats that batch as a unit: [`validate`] rejects overlapping or
//! out-of-range edits up front, [`apply`] rewrites everything or nothing,
//! [`preview`] shows the before/after text per file, and [`Transaction`] keeps
//! the undo/redo history the editor needs.
//!
//! Offsets are CHARACTER offsets, not byte offsets, so an edit stays valid for
//! source files that contain non-ASCII text.

use std::collections::HashSet;

/// One replacement of `start..end` with `replacement` inside `path`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEdit {
    pub path: String,
    pub start: usize,
    pub end: usize,
    pub replacement: String,
}

/// Before and after text of one file touched by an edit batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub path: String,
    pub before: String,
    pub after: String,
}

/// Check that every edit targets a real file, fits its text, and that no two
/// edits on one file overlap.
pub fn validate(edits: &[FileEdit], files: &[(String, String)]) -> Result<(), String> {
    for edit in edits {
        let Some((_, text)) = files.iter().find(|(path, _)| path == &edit.path) else {
            return Err(format!("{}: unknown file", edit.path));
        };
        check_range(edit, text)?;
    }
    let refs: Vec<&FileEdit> = edits.iter().collect();
    check_overlaps(&refs)
}

/// Apply `edits` to `files`, returning every file in input order.
///
/// This is all-or-nothing: on any invalid edit the caller gets `Err` and keeps
/// the originals, because nothing is ever written back into `files`. Edits of
/// one file are applied from the end of the text so earlier offsets stay valid
/// while a replacement changes the text length.
pub fn apply(
    edits: &[FileEdit],
    files: &[(String, String)],
) -> Result<Vec<(String, String)>, String> {
    validate(edits, files)?;
    let mut out = Vec::with_capacity(files.len());
    for (path, text) in files {
        let targets: Vec<&FileEdit> = edits.iter().filter(|edit| &edit.path == path).collect();
        out.push((path.clone(), rewrite(text, targets)));
    }
    Ok(out)
}

/// Before/after text for every file with edits, sorted by path.
///
/// A file whose edits do not apply cleanly is left out instead of showing a
/// half-applied result; call [`validate`] first when the batch is untrusted.
pub fn preview(edits: &[FileEdit], files: &[(String, String)]) -> Vec<Preview> {
    let mut paths: Vec<&str> = edits.iter().map(|edit| edit.path.as_str()).collect();
    paths.sort_unstable();
    paths.dedup();
    let mut out = Vec::new();
    for path in paths {
        let Some((_, text)) = files.iter().find(|(file, _)| file.as_str() == path) else {
            continue;
        };
        let targets: Vec<&FileEdit> = edits.iter().filter(|edit| edit.path == path).collect();
        let invalid = targets
            .iter()
            .copied()
            .any(|edit| check_range(edit, text).is_err());
        if invalid || check_overlaps(&targets).is_err() {
            continue;
        }
        out.push(Preview {
            path: path.to_string(),
            before: text.to_string(),
            after: rewrite(text, targets),
        });
    }
    out
}

/// One undoable batch over a workspace snapshot.
#[derive(Clone, Debug)]
pub struct Transaction {
    current: Vec<(String, String)>,
    undo: Vec<Vec<(String, String)>>,
    redo: Vec<Vec<(String, String)>>,
}

impl Transaction {
    /// Start a transaction from the current workspace text.
    pub fn begin(files: &[(String, String)]) -> Transaction {
        Transaction {
            current: files.to_vec(),
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    /// Apply `edits` to the current snapshot and record one undo step.
    ///
    /// A rejected batch changes nothing, text or history. An empty batch is a
    /// no-op and records no history either.
    pub fn commit(&mut self, edits: &[FileEdit]) -> Result<(), String> {
        if edits.is_empty() {
            return Ok(());
        }
        let applied = apply(edits, &self.current)?;
        self.undo
            .push(std::mem::replace(&mut self.current, applied));
        // A new commit starts a new branch of history.
        self.redo.clear();
        Ok(())
    }

    /// Restore the snapshot before the last commit, if any.
    pub fn undo(&mut self) -> bool {
        match self.undo.pop() {
            Some(previous) => {
                self.redo
                    .push(std::mem::replace(&mut self.current, previous));
                true
            }
            None => false,
        }
    }

    /// Replay the last undone commit, if any.
    pub fn redo(&mut self) -> bool {
        match self.redo.pop() {
            Some(next) => {
                self.undo.push(std::mem::replace(&mut self.current, next));
                true
            }
            None => false,
        }
    }

    /// Text of every file as of the latest commit, undo or redo.
    pub fn current(&self) -> &[(String, String)] {
        &self.current
    }
}

/// One-line count such as `3 edit(s) in 2 file(s)`.
pub fn summary(edits: &[FileEdit]) -> String {
    let paths: HashSet<&str> = edits.iter().map(|edit| edit.path.as_str()).collect();
    format!("{} edit(s) in {} file(s)", edits.len(), paths.len())
}

/// Check that one edit is ordered and inside the file.
fn check_range(edit: &FileEdit, text: &str) -> Result<(), String> {
    if edit.start > edit.end {
        return Err(format!(
            "{}:{}..{}: start is past end",
            edit.path, edit.start, edit.end
        ));
    }
    let chars = text.chars().count();
    if edit.end > chars {
        return Err(format!(
            "{}:{}..{}: past end of file ({chars} chars)",
            edit.path, edit.start, edit.end
        ));
    }
    Ok(())
}

/// Check that no two edits on the same file share a character.
fn check_overlaps(edits: &[&FileEdit]) -> Result<(), String> {
    let mut sorted: Vec<&FileEdit> = edits.to_vec();
    sorted.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then(a.start.cmp(&b.start))
            .then(a.end.cmp(&b.end))
    });
    for pair in sorted.windows(2) {
        let (previous, next) = (pair[0], pair[1]);
        // Ranges are half-open `start..end`: touching edits are fine, a shared
        // character is not.
        if previous.path == next.path && next.start < previous.end {
            return Err(format!(
                "{}:{}..{} overlaps {}..{}",
                next.path, next.start, next.end, previous.start, previous.end
            ));
        }
    }
    Ok(())
}

/// Rewrite one file, applying edits from the end of the text backwards.
fn rewrite(text: &str, mut edits: Vec<&FileEdit>) -> String {
    // Descending order means a replacement can change the text length without
    // invalidating the offsets of the edits still to come.
    edits.sort_by(|a, b| b.start.cmp(&a.start).then(b.end.cmp(&a.end)));
    let mut out = text.to_string();
    for edit in edits {
        let start = byte_offset(&out, edit.start);
        let end = byte_offset(&out, edit.end);
        out.replace_range(start..end, &edit.replacement);
    }
    out
}

/// Byte index of a character offset, clamped to the end of the text.
fn byte_offset(text: &str, char_offset: usize) -> usize {
    text.char_indices()
        .nth(char_offset)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
}

/// One document a multi-file transaction may rewrite.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentState {
    pub path: String,
    pub text: String,
    /// Caret character offset into `text`.
    pub caret: usize,
    /// Whether the buffer held unsaved changes.
    pub dirty: bool,
}

/// Persists a file transaction's files. Injectable so a failed write can be
/// tested without a real disk.
pub trait FileWriter {
    /// Replace the file at `path` with `text`.
    fn write(&mut self, path: &str, text: &str) -> Result<(), String>;
}

/// One committed batch: the document states before and after it.
#[derive(Clone, Debug)]
struct Record {
    before: Vec<DocumentState>,
    after: Vec<DocumentState>,
}

/// Multi-file write transaction: all files or none, with one-step undo.
///
/// A batch is validated against the current document text before the first
/// write. A write that fails restores every file already written, so the
/// workspace never stays half-applied, and keeps the documents' text, caret
/// and dirty flag as they were.
#[derive(Clone, Debug, Default)]
pub struct FileTransaction {
    undo: Vec<Record>,
    redo: Vec<Record>,
}

impl FileTransaction {
    /// Create an empty transaction history.
    pub fn new() -> FileTransaction {
        FileTransaction::default()
    }

    /// Apply `edits` to `documents` and persist every changed file.
    ///
    /// The returned error names the file whose write failed; files written
    /// before it are restored to their previous text and no undo step is
    /// recorded.
    pub fn commit(
        &mut self,
        documents: &mut [DocumentState],
        edits: &[FileEdit],
        writer: &mut impl FileWriter,
    ) -> Result<(), String> {
        let files: Vec<(String, String)> = documents
            .iter()
            .map(|document| (document.path.clone(), document.text.clone()))
            .collect();
        // Validate every edit against the live text before touching a file.
        let applied = apply(edits, &files)?;

        let mut changes: Vec<(DocumentState, DocumentState)> = Vec::new();
        for document in documents.iter() {
            let Some((_, text)) = applied.iter().find(|(path, _)| path == &document.path) else {
                continue;
            };
            if text == &document.text {
                continue;
            }
            let mut next = document.clone();
            next.text = text.clone();
            next.caret = next.caret.min(next.text.chars().count());
            next.dirty = true;
            changes.push((document.clone(), next));
        }
        if changes.is_empty() {
            return Ok(());
        }

        // Write in manifest order; a failure rolls the earlier writes back.
        for position in 0..changes.len() {
            let new = &changes[position].1;
            if let Err(error) = writer.write(&new.path, &new.text) {
                let mut failure = format!("{}: {error}", new.path);
                for (old, _) in changes[..position].iter().rev() {
                    if let Err(restore) = writer.write(&old.path, &old.text) {
                        failure.push_str(&format!("; rollback of {} failed: {restore}", old.path));
                    }
                }
                return Err(failure);
            }
        }

        for (old, new) in &changes {
            if let Some(document) = documents
                .iter_mut()
                .find(|document| document.path == old.path)
            {
                *document = new.clone();
            }
        }
        self.undo.push(Record {
            before: changes.iter().map(|(old, _)| old.clone()).collect(),
            after: changes.iter().map(|(_, new)| new.clone()).collect(),
        });
        self.redo.clear();
        Ok(())
    }

    /// Undo the last commit as one step, writing every file back.
    ///
    /// Returns `Ok(false)` when there is nothing to undo. A failed write keeps
    /// the record for a retry and puts the files already reverted back.
    pub fn undo(
        &mut self,
        documents: &mut [DocumentState],
        writer: &mut impl FileWriter,
    ) -> Result<bool, String> {
        let Some(record) = self.undo.pop() else {
            return Ok(false);
        };
        if let Err(error) = write_back(writer, &record.before, &record.after) {
            self.undo.push(record);
            return Err(error);
        }
        for state in &record.before {
            if let Some(document) = documents
                .iter_mut()
                .find(|document| document.path == state.path)
            {
                *document = state.clone();
            }
        }
        self.redo.push(record);
        Ok(true)
    }

    /// Replay the last undone commit.
    pub fn redo(
        &mut self,
        documents: &mut [DocumentState],
        writer: &mut impl FileWriter,
    ) -> Result<bool, String> {
        let Some(record) = self.redo.pop() else {
            return Ok(false);
        };
        if let Err(error) = write_back(writer, &record.after, &record.before) {
            self.redo.push(record);
            return Err(error);
        }
        for state in &record.after {
            if let Some(document) = documents
                .iter_mut()
                .find(|document| document.path == state.path)
            {
                *document = state.clone();
            }
        }
        self.undo.push(record);
        Ok(true)
    }

    /// Whether [`Self::undo`] would restore a batch.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether [`Self::redo`] would replay a batch.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

/// Write `states` in order; on failure, write `rollback` texts for the files
/// already written so the disk matches the documents the caller still has.
fn write_back(
    writer: &mut impl FileWriter,
    states: &[DocumentState],
    rollback: &[DocumentState],
) -> Result<(), String> {
    for (position, state) in states.iter().enumerate() {
        if let Err(error) = writer.write(&state.path, &state.text) {
            for done in states[..position].iter().rev() {
                if let Some(after) = rollback.iter().find(|after| after.path == done.path) {
                    let _ = writer.write(&after.path, &after.text);
                }
            }
            return Err(format!("{}: {error}", state.path));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(path: &str, start: usize, end: usize, replacement: &str) -> FileEdit {
        FileEdit {
            path: path.to_string(),
            start,
            end,
            replacement: replacement.to_string(),
        }
    }

    fn file(path: &str, text: &str) -> (String, String) {
        (path.to_string(), text.to_string())
    }

    #[test]
    fn validate_accepts_touching_edits() {
        let files = vec![file("A.kt", "abcdef"), file("B.kt", "xyz")];
        let edits = vec![
            edit("A.kt", 0, 2, "AB"),
            edit("A.kt", 2, 4, "CD"),
            edit("B.kt", 1, 2, "Y"),
        ];
        assert_eq!(validate(&edits, &files), Ok(()));
    }

    #[test]
    fn validate_rejects_overlapping_edits() {
        let files = vec![file("A.kt", "abcdef")];
        let edits = vec![edit("A.kt", 0, 3, "x"), edit("A.kt", 2, 4, "y")];
        let error = validate(&edits, &files).unwrap_err();
        assert!(error.contains("A.kt"));
        assert!(error.contains("overlaps"));
    }

    #[test]
    fn validate_rejects_out_of_range_edits() {
        let files = vec![file("A.kt", "abc")];
        let error = validate(&[edit("A.kt", 1, 4, "x")], &files).unwrap_err();
        assert!(error.contains("A.kt:1..4"));
        assert!(error.contains("3 chars"));
        let error = validate(&[edit("A.kt", 2, 1, "x")], &files).unwrap_err();
        assert!(error.contains("start is past end"));
    }

    #[test]
    fn validate_rejects_unknown_file() {
        let error = validate(&[edit("Z.kt", 0, 1, "x")], &[file("A.kt", "abc")]).unwrap_err();
        assert!(error.contains("Z.kt"));
        assert!(error.contains("unknown file"));
    }

    #[test]
    fn apply_rewrites_two_files() {
        let files = vec![file("A.kt", "one two"), file("B.kt", "red green")];
        let edits = vec![edit("A.kt", 4, 7, "2"), edit("B.kt", 0, 3, "blue")];
        assert_eq!(
            apply(&edits, &files).unwrap(),
            vec![file("A.kt", "one 2"), file("B.kt", "blue green")]
        );
    }

    #[test]
    fn apply_one_file_multiple_edits_in_any_order() {
        let files = vec![file("A.kt", "abcdef")];
        let edits = vec![
            edit("A.kt", 4, 5, "E"),
            edit("A.kt", 0, 1, "A"),
            edit("A.kt", 2, 3, "C"),
        ];
        assert_eq!(apply(&edits, &files).unwrap(), vec![file("A.kt", "AbCdEf")]);
    }

    #[test]
    fn apply_keeps_later_offsets_valid_when_lengths_change() {
        let files = vec![file("A.kt", "abcdef")];
        let edits = vec![edit("A.kt", 0, 1, "LONG"), edit("A.kt", 4, 5, "X")];
        // Both offsets refer to the original text: 0..1 is 'a', 4..5 is 'e'.
        assert_eq!(
            apply(&edits, &files).unwrap(),
            vec![file("A.kt", "LONGbcdXf")]
        );
    }

    #[test]
    fn apply_counts_characters_not_bytes() {
        // 'é' is two bytes; a byte-based 1..2 would split it.
        let files = vec![file("A.kt", "aébc")];
        assert_eq!(
            apply(&[edit("A.kt", 1, 2, "E")], &files).unwrap(),
            vec![file("A.kt", "aEbc")]
        );
    }

    #[test]
    fn apply_invalid_leaves_files_unchanged() {
        let files = vec![file("A.kt", "abc")];
        let original = files.clone();
        assert!(apply(&[edit("A.kt", 0, 9, "x")], &files).is_err());
        assert_eq!(files, original);
    }

    #[test]
    fn preview_is_sorted_by_path() {
        let files = vec![file("B.kt", "bbb"), file("A.kt", "aaa")];
        let edits = vec![edit("B.kt", 0, 1, "B"), edit("A.kt", 0, 1, "A")];
        assert_eq!(
            preview(&edits, &files),
            vec![
                Preview {
                    path: "A.kt".to_string(),
                    before: "aaa".to_string(),
                    after: "Aaa".to_string(),
                },
                Preview {
                    path: "B.kt".to_string(),
                    before: "bbb".to_string(),
                    after: "Bbb".to_string(),
                },
            ]
        );
    }

    #[test]
    fn transaction_commit_then_undo_restores_every_file() {
        let files = vec![file("A.kt", "one two"), file("B.kt", "red green")];
        let mut transaction = Transaction::begin(&files);
        let edits = [edit("A.kt", 4, 7, "2"), edit("B.kt", 0, 3, "blue")];
        transaction.commit(&edits).unwrap();
        let applied = [file("A.kt", "one 2"), file("B.kt", "blue green")];
        assert_eq!(transaction.current(), &applied[..]);
        assert!(transaction.undo());
        assert_eq!(transaction.current(), &files[..]);
        assert!(!transaction.undo());
    }

    #[test]
    fn transaction_redo_replays_an_undo() {
        let files = vec![file("A.kt", "abc")];
        let mut transaction = Transaction::begin(&files);
        transaction.commit(&[edit("A.kt", 0, 1, "A")]).unwrap();
        assert!(transaction.undo());
        assert!(transaction.redo());
        assert_eq!(transaction.current()[0], file("A.kt", "Abc"));
        assert!(!transaction.redo());
    }

    #[test]
    fn transaction_new_commit_drops_redo() {
        let files = vec![file("A.kt", "abc")];
        let mut transaction = Transaction::begin(&files);
        transaction.commit(&[edit("A.kt", 0, 1, "A")]).unwrap();
        assert!(transaction.undo());
        transaction.commit(&[edit("A.kt", 0, 1, "Z")]).unwrap();
        assert!(!transaction.redo());
        assert_eq!(transaction.current()[0], file("A.kt", "Zbc"));
    }

    #[test]
    fn transaction_rejected_commit_changes_nothing() {
        let files = vec![file("A.kt", "abc")];
        let mut transaction = Transaction::begin(&files);
        assert!(transaction.commit(&[edit("A.kt", 0, 9, "x")]).is_err());
        assert_eq!(transaction.current(), &files[..]);
        assert!(!transaction.undo());
    }

    #[test]
    fn summary_counts_edits_and_files() {
        let edits = vec![
            edit("A.kt", 0, 1, "x"),
            edit("A.kt", 2, 3, "y"),
            edit("B.kt", 0, 1, "z"),
        ];
        assert_eq!(summary(&edits), "3 edit(s) in 2 file(s)");
    }

    #[test]
    fn empty_batch_is_a_no_op() {
        let files = vec![file("A.kt", "abc")];
        assert_eq!(validate(&[], &files), Ok(()));
        assert_eq!(apply(&[], &files).unwrap(), files);
        assert!(preview(&[], &files).is_empty());
        assert_eq!(summary(&[]), "0 edit(s) in 0 file(s)");
        let mut transaction = Transaction::begin(&files);
        assert!(transaction.commit(&[]).is_ok());
        assert!(!transaction.undo());
        assert_eq!(transaction.current(), &files[..]);
    }

    /// In-memory disk for a file transaction. `fail_at` is the 1-based write
    /// call that fails, so "the second write" is exact and repeatable.
    #[derive(Default)]
    struct FakeDisk {
        files: Vec<(String, String)>,
        fail_at: Option<usize>,
        writes: usize,
    }

    impl FakeDisk {
        fn with(files: &[(&str, &str)]) -> FakeDisk {
            FakeDisk {
                files: files
                    .iter()
                    .map(|(path, text)| (path.to_string(), text.to_string()))
                    .collect(),
                fail_at: None,
                writes: 0,
            }
        }

        fn text(&self, path: &str) -> String {
            self.files
                .iter()
                .find(|(file, _)| file == path)
                .map(|(_, text)| text.clone())
                .unwrap_or_default()
        }
    }

    impl FileWriter for FakeDisk {
        fn write(&mut self, path: &str, text: &str) -> Result<(), String> {
            self.writes += 1;
            if Some(self.writes) == self.fail_at {
                return Err("disk full".to_string());
            }
            match self.files.iter_mut().find(|(file, _)| file == path) {
                Some((_, slot)) => {
                    *slot = text.to_string();
                    Ok(())
                }
                None => Err(format!("{path}: missing")),
            }
        }
    }

    fn document(path: &str, text: &str, caret: usize, dirty: bool) -> DocumentState {
        DocumentState {
            path: path.to_string(),
            text: text.to_string(),
            caret,
            dirty,
        }
    }

    #[test]
    fn file_transaction_writes_all_then_undoes_as_one_step() {
        let mut documents = vec![
            document("A.kt", "aaa", 2, false),
            document("B.kt", "bbb", 1, true),
        ];
        let original = documents.clone();
        let mut disk = FakeDisk::with(&[("A.kt", "aaa"), ("B.kt", "bbb")]);
        let edits = vec![edit("A.kt", 0, 1, "A"), edit("B.kt", 0, 1, "B")];
        let mut transaction = FileTransaction::new();

        transaction
            .commit(&mut documents, &edits, &mut disk)
            .unwrap();
        assert_eq!(disk.text("A.kt"), "Aaa");
        assert_eq!(disk.text("B.kt"), "Bbb");
        assert_eq!(documents[0].text, "Aaa");
        assert!(documents.iter().all(|document| document.dirty));
        assert!(transaction.can_undo());

        assert!(transaction.undo(&mut documents, &mut disk).unwrap());
        assert_eq!(disk.text("A.kt"), "aaa");
        assert_eq!(disk.text("B.kt"), "bbb");
        assert_eq!(
            documents, original,
            "text, caret and dirty flag must come back"
        );
        assert!(!transaction.can_undo());
        assert!(transaction.can_redo());

        assert!(transaction.redo(&mut documents, &mut disk).unwrap());
        assert_eq!(disk.text("A.kt"), "Aaa");
        assert_eq!(documents[0].text, "Aaa");
    }

    #[test]
    fn failed_second_write_restores_the_first_file_and_keeps_documents() {
        let mut documents = vec![
            document("A.kt", "aaa", 2, false),
            document("B.kt", "bbb", 1, false),
        ];
        let original = documents.clone();
        let mut disk = FakeDisk::with(&[("A.kt", "aaa"), ("B.kt", "bbb")]);
        disk.fail_at = Some(2);
        let edits = vec![edit("A.kt", 0, 1, "A"), edit("B.kt", 0, 1, "B")];
        let mut transaction = FileTransaction::new();

        let error = transaction
            .commit(&mut documents, &edits, &mut disk)
            .unwrap_err();
        assert!(error.contains("B.kt"), "{error}");
        assert_eq!(
            disk.text("A.kt"),
            "aaa",
            "the first write was not rolled back"
        );
        assert_eq!(disk.text("B.kt"), "bbb");
        assert_eq!(
            documents, original,
            "selection and dirty flag must not move"
        );
        assert!(
            !transaction.can_undo(),
            "a refused batch records no undo step"
        );
    }

    #[test]
    fn file_transaction_refuses_invalid_edits_before_writing() {
        let mut documents = vec![document("A.kt", "abc", 0, false)];
        let mut disk = FakeDisk::with(&[("A.kt", "abc")]);
        let edits = vec![edit("A.kt", 0, 9, "x")];
        let mut transaction = FileTransaction::new();

        assert!(transaction
            .commit(&mut documents, &edits, &mut disk)
            .is_err());
        assert_eq!(
            disk.writes, 0,
            "nothing may be written for an invalid batch"
        );
        assert_eq!(disk.text("A.kt"), "abc");
        assert_eq!(documents[0].text, "abc");
        assert!(!transaction.can_undo());
    }

    #[test]
    fn failed_undo_keeps_the_record_and_the_disk_consistent() {
        let mut documents = vec![
            document("A.kt", "aaa", 0, false),
            document("B.kt", "bbb", 0, false),
        ];
        let mut disk = FakeDisk::with(&[("A.kt", "aaa"), ("B.kt", "bbb")]);
        let edits = vec![edit("A.kt", 0, 1, "A"), edit("B.kt", 0, 1, "B")];
        let mut transaction = FileTransaction::new();
        transaction
            .commit(&mut documents, &edits, &mut disk)
            .unwrap();

        // The second write of the undo fails.
        disk.fail_at = Some(disk.writes + 2);
        let error = transaction.undo(&mut documents, &mut disk).unwrap_err();
        assert!(error.contains("B.kt"), "{error}");
        assert!(
            transaction.can_undo(),
            "the undo step must stay for a retry"
        );
        assert_eq!(disk.text("A.kt"), "Aaa", "the reverted file was put back");
        assert_eq!(disk.text("B.kt"), "Bbb");
        assert_eq!(documents[0].text, "Aaa");
    }
}
