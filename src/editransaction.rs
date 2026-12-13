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
pub fn apply(edits: &[FileEdit], files: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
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
        self.undo.push(std::mem::replace(&mut self.current, applied));
        // A new commit starts a new branch of history.
        self.redo.clear();
        Ok(())
    }

    /// Restore the snapshot before the last commit, if any.
    pub fn undo(&mut self) -> bool {
        match self.undo.pop() {
            Some(previous) => {
                self.redo.push(std::mem::replace(&mut self.current, previous));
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
        let applied = vec![file("A.kt", "one 2"), file("B.kt", "blue green")];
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
}
