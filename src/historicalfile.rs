//! Historical file contents for the file history view.
//!
//! A history dump is a flat text stream of revision blocks:
//!
//! ```text
//! === abc1234
//! fun main() {}
//! === def5678
//! fun main() { println("hi") }
//! ```
//!
//! Content is kept byte-for-byte - including CRLF endings and a missing final
//! newline - so copying a historical revision restores the file exactly as it
//! was committed.

use std::collections::HashMap;

/// One file snapshot captured at a revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision {
    pub commit: String,
    pub content: String,
}

/// Parse revision blocks from `text`, sorted by commit.
///
/// Lines before the first `=== <commit>` header are log preamble and ignored.
pub fn parse_revisions(text: &str) -> Vec<Revision> {
    let mut revisions = Vec::new();
    let mut current: Option<Revision> = None;

    // Why: split_inclusive keeps each line ending, so CRLF content survives
    // the round trip instead of being normalized to LF.
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(|c: char| c == '\r' || c == '\n');

        if let Some(commit) = header_commit(bare) {
            // A header starts a new block, so flush the previous one first.
            if let Some(revision) = current.take() {
                revisions.push(revision);
            }
            current = Some(Revision {
                commit: commit.to_string(),
                content: String::new(),
            });
        } else if let Some(revision) = current.as_mut() {
            revision.content.push_str(line);
        }
    }

    if let Some(revision) = current {
        revisions.push(revision);
    }

    // Why: dumps arrive newest-first, but lookups assume hash order.
    revisions.sort_by(|left, right| left.commit.cmp(&right.commit));
    revisions
}

/// Commit hash of a `=== <commit>` header line, if `line` is one.
fn header_commit(line: &str) -> Option<&str> {
    let commit = line.strip_prefix("=== ")?.trim();
    if commit.is_empty() {
        None
    } else {
        Some(commit)
    }
}

/// Complete content of the revision matching a commit prefix, e.g. `abc1234`.
pub fn file_at<'a>(revisions: &'a [Revision], commit: &str) -> Option<&'a str> {
    // Why: every hash starts with "", so an empty prefix would silently
    // select the first revision instead of reporting a miss.
    if commit.is_empty() {
        return None;
    }

    revisions
        .iter()
        .find(|revision| revision.commit.starts_with(commit))
        .map(|revision| revision.content.as_str())
}

/// One revision for a commit prefix, refusing an ambiguous prefix.
///
/// [`file_at`] silently takes the first match; a short prefix shared by two
/// commits must not copy the wrong file, so this reports the candidates.
pub fn resolve<'a>(revisions: &'a [Revision], commit: &str) -> Result<&'a Revision, String> {
    let commit = commit.trim();
    if commit.is_empty() {
        return Err("Type a commit to copy from.".to_string());
    }
    let matches: Vec<&Revision> = revisions
        .iter()
        .filter(|revision| revision.commit.starts_with(commit))
        .collect();
    match matches.as_slice() {
        [] => Err(format!("No revision starts with {commit}.")),
        [only] => Ok(only),
        many => Err(format!(
            "{commit} matches {} revisions: {}",
            many.len(),
            many.iter()
                .map(|revision| revision.commit.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// State of the historical-file view: the dump, the current file and the
/// selected revision.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    pub revisions: Vec<Revision>,
    pub current: String,
    pub selected: Option<String>,
}

impl Session {
    /// Parse a history dump and start with no selection.
    pub fn new(dump: &str, current: &str) -> Session {
        Session {
            revisions: parse_revisions(dump),
            current: current.to_string(),
            selected: None,
        }
    }

    /// Select a revision by commit prefix; an ambiguous or missing one is an
    /// error and keeps the previous selection.
    pub fn select(&mut self, commit: &str) -> Result<(), String> {
        let revision = resolve(&self.revisions, commit)?;
        self.selected = Some(revision.commit.clone());
        Ok(())
    }

    /// The selected revision, if the selection is still valid.
    pub fn revision(&self) -> Option<&Revision> {
        let selected = self.selected.as_deref()?;
        self.revisions
            .iter()
            .find(|revision| revision.commit == selected)
    }

    /// Complete text of the selected revision, ready to copy.
    pub fn copy_text(&self) -> Option<String> {
        self.revision().map(copy_text)
    }

    /// Lines of the selection that the current file no longer has.
    pub fn deleted(&self) -> Vec<String> {
        match self.revision() {
            Some(revision) => deleted_lines(&self.current, &revision.content),
            None => Vec::new(),
        }
    }

    /// `abc1234: 40 line(s), 3 deleted` for the view header.
    pub fn summary(&self) -> String {
        match self.revision() {
            Some(revision) => format!(
                "{}, {} deleted",
                summary(revision),
                self.deleted().len()
            ),
            None => format!("{} revision(s), none selected", self.revisions.len()),
        }
    }
}

/// Lines of the historical file that no longer occur in the current file.
///
/// Kept in historical order, like a diff. Occurrences are counted, so a line
/// that appears twice in history but once today reports one deletion.
pub fn deleted_lines(current: &str, historical: &str) -> Vec<String> {
    // Why: count occurrences instead of using a set - duplicates in a file are
    // real, and only the missing occurrences were deleted.
    let mut available: HashMap<&str, usize> = HashMap::new();
    for line in current.lines() {
        *available.entry(line).or_insert(0) += 1;
    }

    let mut deleted = Vec::new();
    for line in historical.lines() {
        match available.get_mut(line) {
            Some(count) if *count > 0 => *count -= 1,
            _ => deleted.push(line.to_string()),
        }
    }
    deleted
}

/// The complete file content, ready to be written back to disk.
pub fn copy_text(revision: &Revision) -> String {
    revision.content.clone()
}

/// One-line label for the revision list, e.g. `abc1234: 40 line(s)`.
pub fn summary(revision: &Revision) -> String {
    format!(
        "{}: {} line(s)",
        revision.commit,
        revision.content.lines().count()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "preamble\n\
=== b2c3d4e\n\
fn main() {}\n\
=== a1b2c3d\n\
line one\n\
line two\n";

    #[test]
    fn parses_two_revisions_sorted() {
        let revisions = parse_revisions(LOG);

        assert_eq!(revisions.len(), 2);
        assert_eq!(revisions[0].commit, "a1b2c3d");
        assert_eq!(revisions[0].content, "line one\nline two\n");
        assert_eq!(revisions[1].commit, "b2c3d4e");
        assert_eq!(revisions[1].content, "fn main() {}\n");
    }

    #[test]
    fn parses_empty_text() {
        assert!(parse_revisions("").is_empty());
    }

    #[test]
    fn preserves_crlf_content() {
        let revisions = parse_revisions("=== abc1234\r\nfirst\r\nsecond\r\n");

        assert_eq!(revisions.len(), 1);
        assert_eq!(revisions[0].content, "first\r\nsecond\r\n");
    }

    #[test]
    fn finds_file_by_prefix() {
        let revisions = parse_revisions(LOG);

        assert_eq!(file_at(&revisions, "b2c"), Some("fn main() {}\n"));
    }

    #[test]
    fn missing_commit_is_none() {
        let revisions = parse_revisions(LOG);

        assert_eq!(file_at(&revisions, "fffffff"), None);
        assert_eq!(file_at(&revisions, ""), None);
    }

    #[test]
    fn reports_deleted_lines() {
        let current = "keep\nchanged\n";
        let historical = "keep\nremoved\nchanged\n";

        assert_eq!(
            deleted_lines(current, historical),
            vec!["removed".to_string()]
        );
    }

    #[test]
    fn no_deleted_lines_when_all_survive() {
        assert!(deleted_lines("one\ntwo\n", "one\n").is_empty());
    }

    #[test]
    fn duplicate_line_reports_one_deletion() {
        assert_eq!(
            deleted_lines("dup\n", "dup\ndup\n"),
            vec!["dup".to_string()]
        );
    }

    #[test]
    fn copies_complete_text() {
        let revision = Revision {
            commit: "abc1234".to_string(),
            content: "a\nb\n".to_string(),
        };

        assert_eq!(copy_text(&revision), "a\nb\n");
    }

    #[test]
    fn summarizes_commit_and_lines() {
        let revision = Revision {
            commit: "abc1234".to_string(),
            content: "a\nb\nc\n".to_string(),
        };

        assert_eq!(summary(&revision), "abc1234: 3 line(s)");
    }

    #[test]
    fn resolve_unique_prefix() {
        let revisions = parse_revisions(LOG);
        let revision = resolve(&revisions, "b2c").unwrap();
        assert_eq!(revision.commit, "b2c3d4e");
        assert_eq!(resolve(&revisions, "a1b2c3d").unwrap().commit, "a1b2c3d");
    }

    #[test]
    fn resolve_rejects_ambiguous_and_missing() {
        let revisions = parse_revisions("=== abc1111\nA\n=== abc2222\nB\n");
        let err = resolve(&revisions, "abc").unwrap_err();
        assert!(err.contains("abc1111") && err.contains("abc2222"), "{}", err);
        assert!(resolve(&revisions, "zzz").is_err());
        assert!(resolve(&revisions, "").is_err());
        assert!(resolve(&[], "abc").is_err());
    }

    #[test]
    fn session_selects_and_copies() {
        let mut session = Session::new(LOG, "line one\nline two\n");
        assert_eq!(session.copy_text(), None);
        session.select("a1b2").unwrap();
        assert_eq!(session.copy_text().as_deref(), Some("line one\nline two\n"));
        assert_eq!(session.deleted(), Vec::<String>::new());
        assert_eq!(session.summary(), "a1b2c3d: 2 line(s), 0 deleted");
    }

    #[test]
    fn session_selection_keeps_old_one_on_error() {
        let mut session = Session::new(LOG, "");
        session.select("a1b2").unwrap();
        assert!(session.select("zzz").is_err());
        assert_eq!(session.selected.as_deref(), Some("a1b2c3d"));
        // A stale selected commit no longer in the dump is simply not found.
        session.selected = Some("gone".to_string());
        assert_eq!(session.revision(), None);
        assert_eq!(session.copy_text(), None);
        assert_eq!(session.summary(), "2 revision(s), none selected");
    }

    #[test]
    fn session_reports_deleted_lines() {
        let mut session = Session::new("=== abc1234\nkeep\nremoved\n", "keep\n");
        session.select("abc").unwrap();
        assert_eq!(session.deleted(), vec!["removed".to_string()]);
        assert_eq!(session.summary(), "abc1234: 2 line(s), 1 deleted");
    }
}
