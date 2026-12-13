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
}
