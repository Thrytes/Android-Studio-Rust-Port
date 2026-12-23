//! Crash recovery for unsaved editor buffers.
//!
//! Every dirty buffer is snapshotted to a recovery directory on a timer. If
//! the application dies, the next launch finds the snapshots and can offer to
//! restore them - the same idea as Android Studio's "Recover Files on
//! Startup". A snapshot is written to a temporary file and renamed into place,
//! so a crash mid-write never leaves a torn snapshot behind.
//!
//! The format is one text file per buffer: the original path on the first
//! line, the buffer text after it. Paths on the supported platforms cannot
//! contain a newline, so the first line is unambiguous.

use std::fs;
use std::path::{Path, PathBuf};

/// One unsaved buffer read back from the recovery directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveredBuffer {
    pub path: PathBuf,
    pub text: String,
}

/// Stable file name for `path`: a readable stem plus a path hash, so two
/// files with the same name in different directories never collide.
pub fn slot_name(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "buffer".to_string());
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!(
        "{name}-{:016x}.recovery",
        fnv1a(path.to_string_lossy().as_bytes())
    )
}

/// Identifies a project inside the recovery root.
pub fn project_key(project: &Path) -> String {
    format!("{:016x}", fnv1a(project.to_string_lossy().as_bytes()))
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Snapshot one buffer. Overwrites the previous snapshot for the same path.
pub fn save(dir: &Path, path: &Path, text: &str) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let slot = dir.join(slot_name(path));
    let mut body = String::with_capacity(text.len() + 128);
    body.push_str(&path.to_string_lossy());
    body.push('\n');
    body.push_str(text);
    let temp = slot.with_extension("tmp");
    fs::write(&temp, body)?;
    // Rename is atomic on one volume: readers see the old or the new
    // snapshot, never a half-written one.
    fs::rename(&temp, &slot)
}

/// Drop the snapshot for `path`, e.g. after a successful save.
pub fn discard(dir: &Path, path: &Path) {
    let _ = fs::remove_file(dir.join(slot_name(path)));
}

/// All snapshots in `dir`, sorted by path. Torn or foreign files are skipped.
pub fn load_all(dir: &Path) -> Vec<RecoveredBuffer> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let file = entry.path();
        if file.extension().and_then(|e| e.to_str()) != Some("recovery") {
            continue;
        }
        let Ok(body) = fs::read_to_string(&file) else {
            continue;
        };
        let Some((header, text)) = body.split_once('\n') else {
            continue;
        };
        if header.is_empty() {
            continue;
        }
        out.push(RecoveredBuffer {
            path: PathBuf::from(header),
            text: text.to_string(),
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Remove every snapshot in `dir`.
pub fn clear(dir: &Path) {
    let _ = fs::remove_dir_all(dir);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let unique = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "rstudio-recovery-{}-{}-{}",
                std::process::id(),
                unique,
                label
            ));
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = TempDir::new("round-trip");
        let path = PathBuf::from("C:/project/app/src/Main.kt");
        save(dir.path(), &path, "fun main() {}\n").unwrap();

        let loaded = load_all(dir.path());
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].path, path);
        assert_eq!(loaded[0].text, "fun main() {}\n");
    }

    #[test]
    fn saving_the_same_path_replaces_the_snapshot() {
        let dir = TempDir::new("replace");
        let path = PathBuf::from("C:/project/a.txt");
        save(dir.path(), &path, "first").unwrap();
        save(dir.path(), &path, "second").unwrap();

        let loaded = load_all(dir.path());
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].text, "second");
    }

    #[test]
    fn same_file_name_in_different_directories_does_not_collide() {
        let dir = TempDir::new("collision");
        save(dir.path(), Path::new("C:/one/Main.kt"), "one").unwrap();
        save(dir.path(), Path::new("C:/two/Main.kt"), "two").unwrap();

        let loaded = load_all(dir.path());
        assert_eq!(loaded.len(), 2);
    }

    #[test]
    fn discard_removes_one_snapshot() {
        let dir = TempDir::new("discard");
        let keep = PathBuf::from("C:/project/keep.txt");
        let drop = PathBuf::from("C:/project/drop.txt");
        save(dir.path(), &keep, "keep").unwrap();
        save(dir.path(), &drop, "drop").unwrap();

        discard(dir.path(), &drop);
        let loaded = load_all(dir.path());
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].path, keep);
    }

    #[test]
    fn clear_removes_everything() {
        let dir = TempDir::new("clear");
        save(dir.path(), Path::new("C:/a.txt"), "a").unwrap();
        clear(dir.path());
        assert!(load_all(dir.path()).is_empty());
    }

    #[test]
    fn missing_directory_loads_empty() {
        let dir = TempDir::new("missing");
        assert!(load_all(dir.path()).is_empty());
    }

    #[test]
    fn torn_and_foreign_files_are_ignored() {
        let dir = TempDir::new("torn");
        fs::create_dir_all(dir.path()).unwrap();
        fs::write(dir.path().join("torn.recovery"), "no newline here").unwrap();
        fs::write(dir.path().join("empty.recovery"), "\nbody").unwrap();
        fs::write(dir.path().join("foreign.txt"), "path\nbody").unwrap();

        assert!(load_all(dir.path()).is_empty());
    }

    #[test]
    fn project_key_is_stable_and_distinct() {
        let one = project_key(Path::new("C:/projects/one"));
        let two = project_key(Path::new("C:/projects/two"));
        assert_eq!(one, project_key(Path::new("C:/projects/one")));
        assert_ne!(one, two);
    }
}
