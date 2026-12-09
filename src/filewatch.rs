//! Detect files changed on disk by outside tools (git checkout, editors) so
//! open editor tabs can reload or warn before saving over someone else's work.
//!
//! No background threads: a stamp is taken when a tab opens or saves, and the
//! caller polls [`compare`] on its own schedule. Comparison uses metadata only
//! (length + modification time), which is cheap enough to poll and never reads
//! file contents.

use std::path::Path;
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
}
