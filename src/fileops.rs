//! Safe file operations rooted at a project directory.
//!
//! Every path is checked before it touches the filesystem: absolute paths,
//! Windows drive/UNC prefixes and any `..` component are refused. The checks
//! are lexical on purpose, so they also work for paths that do not exist yet.
//! Existing parents are then resolved to catch a symlinked directory that
//! would redirect an operation outside the project.

use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

/// The part of `path` below `project`, or `None` when it is outside.
pub fn relative_to(project: &Path, path: &Path) -> Option<PathBuf> {
    normalize_relative(path.strip_prefix(project).ok()?)
}

/// Remove `.` components and resolve `..` only while it stays inside.
/// A `..` that would climb above the root makes the whole path invalid.
fn normalize_relative(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => out.push(part),
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            // A relative path must not carry a prefix or a root: joining one
            // could replace the project root instead of extending it.
            Component::Prefix(_) | Component::RootDir => return None,
        }
    }
    Some(out)
}

/// True when `path` starts at a filesystem root instead of a child name.
fn starts_at_root(path: &Path) -> bool {
    path.is_absolute()
        || path.has_root()
        || matches!(path.components().next(), Some(Component::Prefix(_)))
}

/// Validate a path that is about to be created below `project`.
pub fn validate_new_path(project: &Path, relative: &str) -> Result<PathBuf, String> {
    if relative.trim().is_empty() {
        return Err("Path is empty.".to_string());
    }

    let relative_path = Path::new(relative);
    if starts_at_root(relative_path) {
        return Err(format!("\"{relative}\" is not a path inside the project."));
    }
    if relative_path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(format!("\"{relative}\" contains a '..' component."));
    }
    if normalize_relative(relative_path)
        .map(|path| path.as_os_str().is_empty())
        .unwrap_or(true)
    {
        return Err(format!("\"{relative}\" does not name a new entry."));
    }

    let joined = project.join(relative_path);
    // symlink_metadata also sees dangling links; exists() would miss them.
    if fs::symlink_metadata(&joined).is_ok() {
        return Err(format!("{} already exists.", joined.display()));
    }
    Ok(joined)
}

/// Resolve the nearest existing parent and make sure it is really below the
/// project. Lexical checks alone would miss a symlinked directory.
fn ensure_parent_inside(project: &Path, path: &Path) -> Result<(), String> {
    let Some(parent) = path.parent() else {
        return Err(format!("{} has no parent directory.", path.display()));
    };
    let Ok(real_project) = fs::canonicalize(project) else {
        // The project may not exist yet; the create functions can make it.
        return Ok(());
    };

    let mut current = parent;
    loop {
        if let Ok(real) = fs::canonicalize(current) {
            if real.starts_with(&real_project) {
                return Ok(());
            }
            return Err(format!(
                "{} resolves outside {}.",
                path.display(),
                project.display()
            ));
        }
        match current.parent() {
            Some(next) => current = next,
            None => return Ok(()),
        }
    }
}

/// Create a new file, including its parent directories, below `project`.
pub fn create_file(project: &Path, relative: &str, content: &str) -> Result<PathBuf, String> {
    let path = validate_new_path(project, relative)?;
    ensure_parent_inside(project, &path)?;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }

    // create_new closes the gap between validation and writing: an existing
    // file is never truncated, even if another process wins the race.
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| format!("Could not create {}: {error}", path.display()))?;
    file.write_all(content.as_bytes())
        .map_err(|error| format!("Could not write {}: {error}", path.display()))?;
    Ok(path)
}

/// Create a new directory, including its parent directories, below `project`.
pub fn create_directory(project: &Path, relative: &str) -> Result<PathBuf, String> {
    let path = validate_new_path(project, relative)?;
    ensure_parent_inside(project, &path)?;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }
    fs::create_dir(&path)
        .map_err(|error| format!("Could not create {}: {error}", path.display()))?;
    Ok(path)
}

/// Validate `path` for deletion and return its normalized in-project spelling.
fn delete_target(project: &Path, path: &Path) -> Result<PathBuf, String> {
    let candidate = if starts_at_root(path) {
        path.to_path_buf()
    } else {
        project.join(path)
    };
    let relative = relative_to(project, &candidate)
        .ok_or_else(|| format!("{} is outside {}.", path.display(), project.display()))?;
    if relative.as_os_str().is_empty() {
        return Err("Refusing to delete the project directory.".to_string());
    }

    // Use the normalized spelling from here on: no `..` can survive and point
    // at a different entry between the check and the delete.
    let candidate = project.join(relative);
    ensure_parent_inside(project, &candidate)?;

    let metadata = fs::symlink_metadata(&candidate)
        .map_err(|error| format!("Could not read {}: {error}", candidate.display()))?;
    if metadata.is_dir() {
        return Err(format!(
            "{} is a directory; only files can be deleted.",
            candidate.display()
        ));
    }
    Ok(candidate)
}

/// Delete one file below `project`. Directories are always refused.
pub fn delete_file(project: &Path, path: &Path) -> Result<(), String> {
    let candidate = delete_target(project, path)?;
    fs::remove_file(&candidate)
        .map_err(|error| format!("Could not delete {}: {error}", candidate.display()))
}

/// Rename one file below `project` to the new relative path `to`.
///
/// The source must resolve inside the project and be a file; the target is
/// validated like any new path, so it can never overwrite an existing entry.
pub fn rename_file(project: &Path, from: &Path, to: &str) -> Result<PathBuf, String> {
    let source = existing_file_target(project, from)?;
    let target = validate_new_path(project, to)?;
    ensure_parent_inside(project, &target)?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }
    fs::rename(&source, &target).map_err(|error| {
        format!(
            "Could not rename {} to {}: {error}",
            source.display(),
            target.display()
        )
    })?;
    Ok(target)
}

/// The existing in-project file `path` names, with every escape check applied.
fn existing_file_target(project: &Path, path: &Path) -> Result<PathBuf, String> {
    let candidate = if starts_at_root(path) {
        path.to_path_buf()
    } else {
        project.join(path)
    };
    let relative = relative_to(project, &candidate)
        .ok_or_else(|| format!("{} is outside {}.", path.display(), project.display()))?;
    if relative.as_os_str().is_empty() {
        return Err("Refusing to touch the project directory.".to_string());
    }
    let candidate = project.join(relative);
    ensure_parent_inside(project, &candidate)?;
    let metadata = fs::symlink_metadata(&candidate)
        .map_err(|error| format!("Could not read {}: {error}", candidate.display()))?;
    if metadata.is_dir() {
        return Err(format!(
            "{} is a directory; only files can be renamed.",
            candidate.display()
        ));
    }
    Ok(candidate)
}

/// A file removed from the project, kept so the deletion can be undone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedFile {
    pub path: PathBuf,
    pub content: Vec<u8>,
}

/// Delete one file like [`delete_file`], but keep its contents so the caller
/// can restore it. The backup is read before the delete; a failed delete
/// returns an error and leaves the file on disk.
pub fn delete_file_with_backup(project: &Path, path: &Path) -> Result<DeletedFile, String> {
    let candidate = delete_target(project, path)?;
    let content = fs::read(&candidate)
        .map_err(|error| format!("Could not read {}: {error}", candidate.display()))?;
    fs::remove_file(&candidate)
        .map_err(|error| format!("Could not delete {}: {error}", candidate.display()))?;
    Ok(DeletedFile {
        path: candidate,
        content,
    })
}

/// Restore a file removed by [`delete_file_with_backup`].
///
/// The parent must still resolve inside `project`, and an existing entry is
/// never overwritten: a file recreated meanwhile is the user's, not ours.
pub fn restore_deleted_file(project: &Path, deleted: &DeletedFile) -> Result<(), String> {
    ensure_parent_inside(project, &deleted.path)?;
    if fs::symlink_metadata(&deleted.path).is_ok() {
        return Err(format!("{} already exists.", deleted.path.display()));
    }
    if let Some(parent) = deleted.path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }
    fs::write(&deleted.path, &deleted.content)
        .map_err(|error| format!("Could not restore {}: {error}", deleted.path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

    /// A unique temp project that removes itself, even when a test panics.
    struct TempProject(PathBuf);

    impl TempProject {
        fn new(label: &str) -> Self {
            let unique = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "rstudio-fileops-{}-{}-{}",
                std::process::id(),
                unique,
                label
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp project");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempProject {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn creates_file_and_parent_directories() {
        let project = TempProject::new("create-file");
        let path = create_file(project.path(), "src/main.txt", "hello").unwrap();

        assert_eq!(path, project.path().join("src").join("main.txt"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "hello");
        assert_eq!(
            relative_to(project.path(), &path),
            Some(PathBuf::from("src").join("main.txt"))
        );
    }

    #[test]
    fn creates_directory_and_parents() {
        let project = TempProject::new("create-dir");
        let path = create_directory(project.path(), "a/b").unwrap();

        assert_eq!(path, project.path().join("a").join("b"));
        assert!(path.is_dir());
    }

    #[test]
    fn rejects_duplicate_path() {
        let project = TempProject::new("duplicate");
        let path = create_file(project.path(), "same.txt", "first").unwrap();

        assert!(validate_new_path(project.path(), "same.txt").is_err());
        assert!(create_file(project.path(), "same.txt", "second").is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "first");
    }

    #[test]
    fn rejects_parent_escape() {
        let project = TempProject::new("parent-escape");

        for bad in ["../escape.txt", "nested/../../escape.txt", r"..\escape.txt"] {
            assert!(
                validate_new_path(project.path(), bad).is_err(),
                "{bad} should be rejected"
            );
        }
    }

    #[test]
    fn rejects_absolute_path() {
        let project = TempProject::new("absolute");
        let absolute = std::env::temp_dir().join("fileops-absolute.txt");
        let text = absolute.to_string_lossy();

        assert!(validate_new_path(project.path(), &text).is_err());
    }

    #[test]
    fn deletes_file_inside_project() {
        let project = TempProject::new("delete-inside");
        let path = create_file(project.path(), "gone.txt", "bye").unwrap();

        delete_file(project.path(), &path).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn rejects_delete_outside_project() {
        let project = TempProject::new("delete-outside-project");
        let other = TempProject::new("delete-outside-file");
        let outside = create_file(other.path(), "keep.txt", "keep").unwrap();

        assert!(delete_file(project.path(), &outside).is_err());
        assert!(outside.exists());
    }

    #[test]
    fn rejects_delete_directory() {
        let project = TempProject::new("delete-directory");
        let directory = create_directory(project.path(), "folder").unwrap();

        assert!(delete_file(project.path(), &directory).is_err());
        assert!(directory.is_dir());
    }

    #[test]
    fn rejects_delete_missing_file() {
        let project = TempProject::new("delete-missing");
        let missing = project.path().join("missing.txt");

        assert!(delete_file(project.path(), &missing).is_err());
    }

    #[test]
    fn delete_with_backup_can_be_restored() {
        let project = TempProject::new("delete-restore");
        let path = create_file(project.path(), "src/notes.txt", "keep me").unwrap();

        let deleted = delete_file_with_backup(project.path(), &path).unwrap();
        assert!(!path.exists());
        assert_eq!(deleted.content, b"keep me");

        restore_deleted_file(project.path(), &deleted).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "keep me");
    }

    #[test]
    fn restore_never_overwrites_an_existing_file() {
        let project = TempProject::new("restore-existing");
        let path = create_file(project.path(), "same.txt", "original").unwrap();
        let deleted = delete_file_with_backup(project.path(), &path).unwrap();
        fs::write(&path, "newer").unwrap();

        assert!(restore_deleted_file(project.path(), &deleted).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "newer");
    }

    #[test]
    fn delete_with_backup_rejects_a_directory() {
        let project = TempProject::new("backup-directory");
        let directory = create_directory(project.path(), "folder").unwrap();

        assert!(delete_file_with_backup(project.path(), &directory).is_err());
        assert!(directory.is_dir());
    }

    #[test]
    fn renames_a_file_inside_the_project() {
        let project = TempProject::new("rename");
        let path = create_file(project.path(), "old/Name.kt", "content").unwrap();

        let target = rename_file(project.path(), &path, "new/Name2.kt").unwrap();
        assert!(!path.exists());
        assert_eq!(target, project.path().join("new").join("Name2.kt"));
        assert_eq!(fs::read_to_string(&target).unwrap(), "content");
    }

    #[test]
    fn rename_rejects_an_existing_target_and_escapes() {
        let project = TempProject::new("rename-guard");
        let path = create_file(project.path(), "a.txt", "a").unwrap();
        let _other = create_file(project.path(), "b.txt", "b").unwrap();

        assert!(rename_file(project.path(), &path, "b.txt").is_err());
        assert!(rename_file(project.path(), &path, "../escape.txt").is_err());
        assert!(
            path.exists(),
            "a refused rename must leave the source in place"
        );
    }
}
