//! Detect files changed on disk by outside tools (git checkout, editors) so
//! open editor tabs can reload or warn before saving over someone else's work.
//!
//! No background threads: a stamp is taken when a tab opens or saves, and the
//! caller polls [`compare`] on its own schedule. Comparison uses metadata only
//! (length + modification time), which is cheap enough to poll and never reads
//! file contents.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Metadata snapshot of a file at one point in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    /// Modification time, when the filesystem reports one.
    pub modified: Option<SystemTime>,
    /// File length in bytes.
    pub len: u64,
}

impl FileStamp {
    /// Snapshot `path`, or `None` when the file is missing or unreadable.
    ///
    /// Only metadata is read: the caller may poll this often, and a tab that
    /// is merely being checked should not pull the whole file into memory.
    pub fn read(path: &Path) -> Option<FileStamp> {
        let metadata = std::fs::metadata(path).ok()?;
        Some(FileStamp {
            // `modified` can fail on exotic filesystems; the stamp stays
            // usable with just the length in that case.
            modified: metadata.modified().ok(),
            len: metadata.len(),
        })
    }
}

/// What happened to a file since its stamp was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskChange {
    /// File exists with the same length and modification time.
    Unchanged,
    /// File exists but differs from the stamp.
    Changed,
    /// File no longer exists.
    Missing,
}

/// Compare an earlier stamp with `path` as it is now.
///
/// Length is checked alongside the modification time because mtime resolution
/// varies by filesystem: an append may keep the same timestamp tick, but it can
/// never keep the same length.
pub fn compare(stamp: &FileStamp, path: &Path) -> DiskChange {
    match FileStamp::read(path) {
        None => DiskChange::Missing,
        Some(current) => {
            if current.len == stamp.len && current.modified == stamp.modified {
                DiskChange::Unchanged
            } else {
                DiskChange::Changed
            }
        }
    }
}

/// One file in a directory snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    pub path: PathBuf,
    pub stamp: FileStamp,
}

/// One change between two directory snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeChange {
    Created(PathBuf),
    Removed(PathBuf),
    Modified(PathBuf),
    /// A removed path reappeared under a new name with the same stamp.
    Renamed {
        from: PathBuf,
        to: PathBuf,
    },
}

/// Snapshot every file under `root`, sorted by path.
///
/// `excluded` holds directory names to skip (`build`, `.gradle`, `.git`, ...)
/// so generated output does not look like a user edit. Unreadable
/// directories are skipped, matching the rest of the module's tolerance.
pub fn snapshot(root: &Path, excluded: &[&str]) -> Vec<TreeEntry> {
    snapshot_cancellable(root, excluded, &|| false).unwrap_or_default()
}

/// Like [`snapshot`], but stops early and returns `None` when `cancelled`
/// becomes true. Workers use this so a stale large-project walk releases the
/// thread quickly when the project changes or closes.
pub fn snapshot_cancellable(
    root: &Path,
    excluded: &[&str],
    cancelled: &dyn Fn() -> bool,
) -> Option<Vec<TreeEntry>> {
    let mut entries = Vec::new();
    if !walk(root, excluded, &mut entries, cancelled) {
        return None;
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Some(entries)
}

fn walk(
    directory: &Path,
    excluded: &[&str],
    entries: &mut Vec<TreeEntry>,
    cancelled: &dyn Fn() -> bool,
) -> bool {
    if cancelled() {
        return false;
    }
    let Ok(read) = std::fs::read_dir(directory) else {
        return true;
    };
    for entry in read.flatten() {
        if cancelled() {
            return false;
        }
        let path = entry.path();
        // The directory entry already knows what it is on most platforms, so
        // asking the path again would be a second metadata call per file -
        // the expensive part of a project-wide snapshot on Windows. Only a
        // link needs the path query: `file_type` does not follow it, while
        // the walk (as before) treats a link to a directory as a directory.
        let is_dir = match entry.file_type() {
            Ok(file_type) if file_type.is_symlink() => path.is_dir(),
            Ok(file_type) => file_type.is_dir(),
            Err(_) => path.is_dir(),
        };
        if is_dir {
            let name = entry.file_name().to_string_lossy().to_string();
            if excluded.iter().any(|skip| *skip == name) {
                continue;
            }
            if !walk(&path, excluded, entries, cancelled) {
                return false;
            }
        } else if let Some(stamp) = FileStamp::read(&path) {
            entries.push(TreeEntry { path, stamp });
        }
    }
    true
}

/// Compare two snapshots into project-wide changes.
///
/// A removed path and a created path with the identical stamp are reported as
/// one rename: the metadata is unchanged when a file is moved. Anything else
/// becomes Created, Removed or Modified. Results are sorted by the affected
/// path so a poll produces a stable list.
pub fn compare_tree(before: &[TreeEntry], after: &[TreeEntry]) -> Vec<TreeChange> {
    // Sort both sides once, then merge them in linear time. The previous
    // implementation searched the other snapshot for every entry (O(n^2)),
    // which stalled the UI thread on large projects where the poll walks
    // thousands of files every two seconds.
    let mut old_sorted: Vec<&TreeEntry> = before.iter().collect();
    let mut new_sorted: Vec<&TreeEntry> = after.iter().collect();
    old_sorted.sort_by(|a, b| a.path.cmp(&b.path));
    new_sorted.sort_by(|a, b| a.path.cmp(&b.path));

    let mut removed: Vec<&TreeEntry> = Vec::new();
    let mut created: Vec<&TreeEntry> = Vec::new();
    let mut changes = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < old_sorted.len() && j < new_sorted.len() {
        match old_sorted[i].path.cmp(&new_sorted[j].path) {
            std::cmp::Ordering::Less => {
                removed.push(old_sorted[i]);
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                created.push(new_sorted[j]);
                j += 1;
            }
            std::cmp::Ordering::Equal => {
                if old_sorted[i].stamp != new_sorted[j].stamp {
                    changes.push(TreeChange::Modified(old_sorted[i].path.clone()));
                }
                i += 1;
                j += 1;
            }
        }
    }
    removed.extend(old_sorted[i..].iter().copied());
    created.extend(new_sorted[j..].iter().copied());

    // Pair removed and created entries that share the same stamp as renames.
    // A queue per stamp keeps the earlier first-match order (created entries
    // are already sorted by path) without scanning `created` for every entry.
    let mut by_stamp: std::collections::BTreeMap<
        (u64, Option<std::time::SystemTime>),
        std::collections::VecDeque<usize>,
    > = std::collections::BTreeMap::new();
    for (index, entry) in created.iter().enumerate() {
        by_stamp
            .entry((entry.stamp.len, entry.stamp.modified))
            .or_default()
            .push_back(index);
    }
    let mut used = vec![false; created.len()];
    for old in &removed {
        let pair = by_stamp
            .get_mut(&(old.stamp.len, old.stamp.modified))
            .and_then(|queue| queue.pop_front());
        match pair {
            Some(index) => {
                used[index] = true;
                changes.push(TreeChange::Renamed {
                    from: old.path.clone(),
                    to: created[index].path.clone(),
                });
            }
            None => changes.push(TreeChange::Removed(old.path.clone())),
        }
    }
    for (index, new) in created.iter().enumerate() {
        if !used[index] {
            changes.push(TreeChange::Created(new.path.clone()));
        }
    }

    changes.sort_by_key(|change| match change {
        TreeChange::Renamed { to, .. } => to.clone(),
        TreeChange::Created(path) | TreeChange::Removed(path) | TreeChange::Modified(path) => {
            path.clone()
        }
    });
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    /// Temp file that removes itself on drop, so a failed assertion still
    /// cleans up.
    struct TempFile {
        path: PathBuf,
    }

    impl TempFile {
        fn new(tag: &str) -> TempFile {
            // Process id + clock + counter keeps concurrent test binaries and
            // parallel tests from colliding on the same name.
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let count = COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0);
            let name = format!(
                "filewatch_{}_{}_{}_{}.tmp",
                tag,
                std::process::id(),
                nanos,
                count
            );
            TempFile {
                path: std::env::temp_dir().join(name),
            }
        }

        fn path(&self) -> &Path {
            &self.path
        }

        fn write(&self, bytes: &[u8]) {
            fs::write(&self.path, bytes).expect("write temp file");
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
        }
    }

    /// Temp directory that removes itself on drop.
    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(tag: &str) -> TempDir {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let count = COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "filewatch_dir_{}_{}_{}_{}",
                tag,
                std::process::id(),
                nanos,
                count
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp dir");
            TempDir { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }

        fn write(&self, relative: &str, bytes: &[u8]) -> PathBuf {
            let path = self.path.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create parent");
            }
            fs::write(&path, bytes).expect("write temp file");
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn read_stamp() {
        let file = TempFile::new("read");
        file.write(b"hello");
        let stamp = FileStamp::read(file.path()).expect("stamp for existing file");
        assert_eq!(stamp.len, 5);
        assert!(stamp.modified.is_some());
    }

    #[test]
    fn compare_unchanged() {
        let file = TempFile::new("same");
        file.write(b"hello");
        let stamp = FileStamp::read(file.path()).expect("stamp");
        assert_eq!(compare(&stamp, file.path()), DiskChange::Unchanged);
    }

    #[test]
    fn compare_changed_after_append() {
        let file = TempFile::new("append");
        file.write(b"hello");
        let stamp = FileStamp::read(file.path()).expect("stamp");
        file.write(b"hello, world");
        // Length differs, so a coarse mtime cannot hide the change.
        assert_eq!(compare(&stamp, file.path()), DiskChange::Changed);
    }

    #[test]
    fn missing_file() {
        let file = TempFile::new("missing");
        // Never created: read reports nothing and compare reports Missing.
        assert!(FileStamp::read(file.path()).is_none());
        let stamp = FileStamp {
            modified: None,
            len: 0,
        };
        assert_eq!(compare(&stamp, file.path()), DiskChange::Missing);
    }

    #[test]
    fn reappears_after_deletion() {
        let file = TempFile::new("reappear");
        file.write(b"first");
        let stamp = FileStamp::read(file.path()).expect("stamp");
        fs::remove_file(file.path()).expect("delete temp file");
        assert_eq!(compare(&stamp, file.path()), DiskChange::Missing);
        // Longer content guarantees a length difference on recreate too.
        file.write(b"second version");
        assert_eq!(compare(&stamp, file.path()), DiskChange::Changed);
    }

    #[test]
    fn snapshot_walks_recursively_and_skips_excluded_dirs() {
        let dir = TempDir::new("snapshot");
        dir.write("app/Main.kt", b"a");
        dir.write("app/res/strings.xml", b"<resources/>");
        dir.write("build/generated.kt", b"ignored");
        dir.write(".git/HEAD", b"ignored");

        let entries = snapshot(dir.path(), &["build", ".git"]);
        let names: Vec<String> = entries
            .iter()
            .map(|entry| {
                entry
                    .path
                    .strip_prefix(dir.path())
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        assert_eq!(names, vec!["app/Main.kt", "app/res/strings.xml"]);
    }

    #[test]
    fn compare_tree_reports_created_removed_and_modified() {
        let dir = TempDir::new("tree-compare");
        let kept = dir.write("kept.txt", b"one");
        let gone = dir.write("gone.txt", b"bye");
        let before = snapshot(dir.path(), &[]);

        fs::write(&kept, b"one changed").expect("edit kept");
        fs::remove_file(&gone).expect("remove gone");
        dir.write("new.txt", b"brand new content");

        let after = snapshot(dir.path(), &[]);
        let changes = compare_tree(&before, &after);

        assert!(changes.contains(&TreeChange::Modified(kept)));
        assert!(changes.contains(&TreeChange::Removed(gone)));
        assert!(changes.iter().any(
            |change| matches!(change, TreeChange::Created(path) if path.ends_with("new.txt"))
        ));
    }

    #[test]
    fn compare_tree_pairs_a_rename() {
        let dir = TempDir::new("rename");
        let old = dir.write("old.txt", b"content");
        let before = snapshot(dir.path(), &[]);

        let new = dir.path().join("new.txt");
        fs::rename(&old, &new).expect("rename");
        let after = snapshot(dir.path(), &[]);

        assert_eq!(
            compare_tree(&before, &after),
            vec![TreeChange::Renamed { from: old, to: new }]
        );
    }

    #[test]
    fn compare_tree_handles_a_large_snapshot_in_linear_time() {
        let stamp = |len: u64| FileStamp {
            modified: None,
            len,
        };
        let before: Vec<TreeEntry> = (0..8_000u64)
            .map(|i| TreeEntry {
                path: PathBuf::from(format!("src/file_{i:05}.kt")),
                stamp: stamp(i),
            })
            .collect();
        // Two modified, one removed, one created, one renamed (same stamp).
        let mut after: Vec<TreeEntry> = before.clone();
        after[10].stamp = stamp(99_999);
        after[20].stamp = stamp(88_888);
        after.retain(|entry| entry.path != before[30].path);
        after.push(TreeEntry {
            path: PathBuf::from("src/renamed/file_00031.kt"),
            stamp: before[31].stamp,
        });
        after.push(TreeEntry {
            path: PathBuf::from("src/file_new.kt"),
            stamp: stamp(777_777),
        });
        // Remove the original of the rename (it moved).
        after.retain(|entry| entry.path != before[31].path);

        let changes = compare_tree(&before, &after);
        assert!(changes.contains(&TreeChange::Modified(before[10].path.clone())));
        assert!(changes.contains(&TreeChange::Modified(before[20].path.clone())));
        assert!(changes.contains(&TreeChange::Removed(before[30].path.clone())));
        assert!(changes.contains(&TreeChange::Renamed {
            from: before[31].path.clone(),
            to: PathBuf::from("src/renamed/file_00031.kt"),
        }));
        assert!(changes.contains(&TreeChange::Created(PathBuf::from("src/file_new.kt"))));
        assert_eq!(changes.len(), 5, "{changes:?}");
    }
}
