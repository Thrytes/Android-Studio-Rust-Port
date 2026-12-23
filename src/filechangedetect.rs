//! External file-change detection for an open project.
//!
//! Android Studio notices when files are created, deleted, renamed or edited
//! outside the IDE (a terminal build, a shell script, a VCS checkout) and
//! refreshes the project view. This module is the pure comparison core: it
//! parses a directory listing, diffs two snapshots into [`Change`] values and
//! summarizes them for the status bar. Renames are inferred, because a listing
//! only reports paths, sizes and timestamps.

use std::collections::BTreeMap;

/// One file as reported by a directory listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchedFile {
    pub path: String,
    pub size: u64,
    pub modified_ms: u64,
}

/// What happened to a file between two listings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Created(String),
    Deleted(String),
    Renamed(String, String),
    Modified(String),
}

/// Parse `path size mtime` lines into a path-sorted snapshot.
///
/// Malformed lines are skipped instead of failing the whole listing: the text
/// can come from a shell command whose output is mixed with warnings. The path
/// may contain spaces, so the last two tokens are read as numbers and
/// everything before them is the path.
pub fn parse_listing(text: &str) -> Vec<WatchedFile> {
    let mut files: Vec<WatchedFile> = text.lines().filter_map(parse_line).collect();
    // Sort here so callers always see the same order regardless of how the
    // listing was produced; the extra keys keep duplicate paths stable.
    files.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(left.size.cmp(&right.size))
            .then(left.modified_ms.cmp(&right.modified_ms))
    });
    files
}

fn parse_line(line: &str) -> Option<WatchedFile> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    // A path plus two numbers is the minimum; anything shorter is noise.
    if tokens.len() < 3 {
        return None;
    }
    let modified_ms = tokens[tokens.len() - 1].parse().ok()?;
    let size = tokens[tokens.len() - 2].parse().ok()?;
    let path = tokens[..tokens.len() - 2].join(" ");
    if path.is_empty() {
        return None;
    }
    Some(WatchedFile {
        path,
        size,
        modified_ms,
    })
}

/// Diff two snapshots into a deterministic change list.
///
/// A deleted and a created path with the same size and timestamp are reported
/// as a rename, since unchanged content is the only evidence a listing offers.
/// Each file is paired at most once, so two identical copies still leave one
/// `Created`. The result is ordered by path, then by variant.
pub fn compare(old: &[WatchedFile], new: &[WatchedFile]) -> Vec<Change> {
    // BTreeMap gives path order for free and collapses duplicate paths (last
    // entry wins), which keeps rename pairing deterministic.
    let old_by_path: BTreeMap<&str, &WatchedFile> =
        old.iter().map(|file| (file.path.as_str(), file)).collect();
    let new_by_path: BTreeMap<&str, &WatchedFile> =
        new.iter().map(|file| (file.path.as_str(), file)).collect();

    let mut changes = Vec::new();
    let mut deleted: Vec<&WatchedFile> = Vec::new();
    let mut created: Vec<&WatchedFile> = Vec::new();

    for (path, old_file) in &old_by_path {
        match new_by_path.get(*path) {
            Some(new_file) => {
                // Same path: only a different size or timestamp is an edit.
                if old_file.size != new_file.size || old_file.modified_ms != new_file.modified_ms {
                    changes.push(Change::Modified((*path).to_owned()));
                }
            }
            // Hold gone files back; some of them are renames, not deletions.
            None => deleted.push(*old_file),
        }
    }
    for (path, new_file) in &new_by_path {
        if !old_by_path.contains_key(*path) {
            created.push(*new_file);
        }
    }

    // Both lists are in path order, so greedy one-to-one pairing is stable.
    let mut paired = vec![false; created.len()];
    for gone in deleted {
        let mut partner = None;
        for (index, made) in created.iter().enumerate() {
            if !paired[index] && made.size == gone.size && made.modified_ms == gone.modified_ms {
                partner = Some(index);
                break;
            }
        }
        match partner {
            Some(index) => {
                paired[index] = true;
                changes.push(Change::Renamed(
                    gone.path.clone(),
                    created[index].path.clone(),
                ));
            }
            None => changes.push(Change::Deleted(gone.path.clone())),
        }
    }
    for (index, made) in created.iter().enumerate() {
        if !paired[index] {
            changes.push(Change::Created(made.path.clone()));
        }
    }

    changes.sort_by(|left, right| order_key(left).cmp(&order_key(right)));
    changes
}

/// Sort key: primary path, then variant, then rename target.
fn order_key(change: &Change) -> (&str, u8, &str) {
    match change {
        Change::Created(path) => (path.as_str(), 0, ""),
        Change::Deleted(path) => (path.as_str(), 1, ""),
        Change::Renamed(from, to) => (from.as_str(), 2, to.as_str()),
        Change::Modified(path) => (path.as_str(), 3, ""),
    }
}

/// Whether any change is a rename.
pub fn has_renames(changes: &[Change]) -> bool {
    changes
        .iter()
        .any(|change| matches!(change, Change::Renamed(..)))
}

/// Status-bar text such as `2 created, 1 deleted, 1 renamed, 3 modified`.
///
/// Zero counts are omitted so a quiet refresh does not fill the bar with
/// `0 created, 0 deleted, ...`; an empty list yields an empty string.
pub fn summary(changes: &[Change]) -> String {
    let mut created = 0;
    let mut deleted = 0;
    let mut renamed = 0;
    let mut modified = 0;
    for change in changes {
        match change {
            Change::Created(_) => created += 1,
            Change::Deleted(_) => deleted += 1,
            Change::Renamed(..) => renamed += 1,
            Change::Modified(_) => modified += 1,
        }
    }
    let mut parts = Vec::new();
    if created > 0 {
        parts.push(format!("{created} created"));
    }
    if deleted > 0 {
        parts.push(format!("{deleted} deleted"));
    }
    if renamed > 0 {
        parts.push(format!("{renamed} renamed"));
    }
    if modified > 0 {
        parts.push(format!("{modified} modified"));
    }
    parts.join(", ")
}

/// Poll interval for the project file watcher, in milliseconds.
pub fn refresh_interval_ms() -> u64 {
    // 500 ms keeps external edits visible within a blink while bounding cost:
    // every tick re-stats the watched tree, so halving the interval doubles the
    // syscall load on large projects for a difference nobody can see.
    500
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, size: u64, modified_ms: u64) -> WatchedFile {
        WatchedFile {
            path: path.to_owned(),
            size,
            modified_ms,
        }
    }

    #[test]
    fn parses_listing_and_sorts_by_path() {
        let text = "src/b.kt 20 200\n\nsrc/a.kt 10 100\nnot a listing\n\
                    res/values/my file.xml 5 50\nsrc/c.kt 30 300\n";
        assert_eq!(
            parse_listing(text),
            [
                file("res/values/my file.xml", 5, 50),
                file("src/a.kt", 10, 100),
                file("src/b.kt", 20, 200),
                file("src/c.kt", 30, 300),
            ]
        );
    }

    #[test]
    fn compare_reports_created() {
        let old = [file("a.kt", 1, 10)];
        let new = [file("a.kt", 1, 10), file("b.kt", 2, 20)];
        assert_eq!(compare(&old, &new), [Change::Created("b.kt".to_owned())]);
    }

    #[test]
    fn compare_reports_deleted() {
        let old = [file("a.kt", 1, 10), file("b.kt", 2, 20)];
        let new = [file("a.kt", 1, 10)];
        assert_eq!(compare(&old, &new), [Change::Deleted("b.kt".to_owned())]);
    }

    #[test]
    fn compare_reports_modified_by_size() {
        let old = [file("a.kt", 1, 10)];
        let new = [file("a.kt", 2, 10)];
        assert_eq!(compare(&old, &new), [Change::Modified("a.kt".to_owned())]);
    }

    #[test]
    fn compare_reports_modified_by_mtime() {
        let old = [file("a.kt", 1, 10)];
        let new = [file("a.kt", 1, 11)];
        assert_eq!(compare(&old, &new), [Change::Modified("a.kt".to_owned())]);
    }

    #[test]
    fn compare_pairs_rename() {
        let old = [file("old.kt", 7, 70)];
        let new = [file("new.kt", 7, 70)];
        assert_eq!(
            compare(&old, &new),
            [Change::Renamed("old.kt".to_owned(), "new.kt".to_owned())]
        );
    }

    #[test]
    fn compare_keeps_delete_and_create_when_signature_differs() {
        let old = [file("old.kt", 7, 70)];
        let new = [file("new.kt", 8, 70)];
        assert_eq!(
            compare(&old, &new),
            [
                Change::Created("new.kt".to_owned()),
                Change::Deleted("old.kt".to_owned()),
            ]
        );
    }

    #[test]
    fn compare_pairs_renames_one_to_one() {
        // Two files share size and timestamp, but one deletion can only
        // explain one creation; the other copy stays Created.
        let old = [file("a.kt", 5, 50)];
        let new = [file("b.kt", 5, 50), file("c.kt", 5, 50)];
        assert_eq!(
            compare(&old, &new),
            [
                Change::Renamed("a.kt".to_owned(), "b.kt".to_owned()),
                Change::Created("c.kt".to_owned()),
            ]
        );
    }

    #[test]
    fn compare_no_changes() {
        let files = [file("a.kt", 1, 10), file("b.kt", 2, 20)];
        assert!(compare(&files, &files).is_empty());
    }

    #[test]
    fn has_renames_detects_only_renames() {
        assert!(has_renames(&[Change::Renamed(
            "a".to_owned(),
            "b".to_owned()
        )]));
        assert!(!has_renames(&[
            Change::Created("a".to_owned()),
            Change::Deleted("b".to_owned()),
            Change::Modified("c".to_owned()),
        ]));
    }

    #[test]
    fn summary_counts_every_kind() {
        let changes = [
            Change::Created("a".to_owned()),
            Change::Created("b".to_owned()),
            Change::Deleted("c".to_owned()),
            Change::Renamed("d".to_owned(), "e".to_owned()),
            Change::Modified("f".to_owned()),
            Change::Modified("g".to_owned()),
            Change::Modified("h".to_owned()),
        ];
        assert_eq!(
            summary(&changes),
            "2 created, 1 deleted, 1 renamed, 3 modified"
        );
    }

    #[test]
    fn summary_omits_zero_counts() {
        assert_eq!(summary(&[Change::Modified("a".to_owned())]), "1 modified");
        assert_eq!(
            summary(&[
                Change::Created("a".to_owned()),
                Change::Modified("b".to_owned()),
            ]),
            "1 created, 1 modified"
        );
    }

    #[test]
    fn empty_input_is_harmless() {
        assert!(parse_listing("").is_empty());
        assert!(compare(&[], &[]).is_empty());
        assert_eq!(summary(&[]), "");
        assert!(!has_renames(&[]));
        assert_eq!(refresh_interval_ms(), 500);
    }
}
