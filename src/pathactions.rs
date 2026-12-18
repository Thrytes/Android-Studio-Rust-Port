//! Path actions behind "Copy Path/Reference" and "Reveal in Explorer".
//!
//! Everything here only computes strings or a command tuple; nothing spawns a
//! process or touches the clipboard. The GUI decides when to act, which keeps
//! these helpers testable without a desktop.

use std::path::{Path, PathBuf};

/// Project-relative path with forward slashes, or the absolute path when
/// `path` is outside `project`.
pub fn relative_display(project: &Path, path: &Path) -> String {
    match path.strip_prefix(project) {
        Ok(relative) => normalize(relative),
        // Outside the project there is no shorter truthful name to show.
        Err(_) => path.display().to_string(),
    }
}

/// `Name.kt:12:5` reference using only the file name.
pub fn file_reference(path: &Path, line: usize, column: usize) -> String {
    // IntelliJ references are file-name based so they stay short when pasted
    // into chat or a bug report.
    let name = match path.file_name() {
        Some(name) => name.to_string_lossy(),
        // Roots and `..` have no file name; the full path beats an empty one.
        None => path.display().to_string().into(),
    };
    format!("{name}:{line}:{column}")
}

/// Full path plus `:line:column`.
pub fn absolute_reference(path: &Path, line: usize, column: usize) -> String {
    format!("{}:{line}:{column}", path.display())
}

/// Qualified symbol name such as `com.example.MainActivity.onCreate`.
///
/// `package`, `container` (a class, object or nested chain) and `symbol` are
/// joined with dots; empty parts are skipped and stray edge dots are trimmed,
/// so a top-level function stays `com.example.topLevel`. This is the name a
/// developer can paste into chat or a search field.
pub fn qualified_symbol(package: &str, container: &str, symbol: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in [package, container, symbol] {
        let part = part.trim().trim_matches('.');
        if !part.is_empty() {
            parts.push(part);
        }
    }
    parts.join(".")
}

/// Forward slashes with duplicate separators collapsed.
pub fn normalize(path: &Path) -> String {
    let text = path.to_string_lossy();
    let mut out = String::with_capacity(text.len());
    let mut after_separator = false;
    for ch in text.chars() {
        if ch == '/' || ch == '\\' {
            // Both kinds count as separators so mixed input such as
            // `C:\src/main` displays uniformly.
            if !after_separator {
                out.push('/');
            }
            after_separator = true;
        } else {
            out.push(ch);
            after_separator = false;
        }
    }
    out
}

/// Fully-qualified form of `path` without touching the filesystem.
fn absolute(path: &Path) -> PathBuf {
    // `absolute` also normalizes separators and `.`/`..` on Windows, which is
    // exactly what Explorer expects. On failure the path is still usable.
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Command that opens Explorer with `path` selected (Windows).
#[cfg(windows)]
pub fn explorer_command(path: &Path) -> (String, Vec<String>) {
    let target = absolute(path);
    // `/select,` highlights an item in its folder. A directory is treated as
    // a file, so its parent is what gets selected.
    let target = if target.is_dir() {
        target.parent().map(Path::to_path_buf).unwrap_or(target)
    } else {
        target
    };
    (
        "explorer.exe".to_string(),
        vec!["/select,".to_string(), target.display().to_string()],
    )
}

/// Command that reveals `path` in Finder (macOS).
#[cfg(target_os = "macos")]
pub fn explorer_command(path: &Path) -> (String, Vec<String>) {
    (
        "open".to_string(),
        vec!["-R".to_string(), absolute(path).display().to_string()],
    )
}

/// Command that opens the containing folder (other Unix desktops).
#[cfg(not(any(windows, target_os = "macos")))]
pub fn explorer_command(path: &Path) -> (String, Vec<String>) {
    let target = absolute(path);
    // xdg-open has no "select this item" mode, so open the folder instead.
    let folder = if target.is_dir() {
        target
    } else {
        target.parent().map(Path::to_path_buf).unwrap_or(target)
    };
    ("xdg-open".to_string(), vec![folder.display().to_string()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_inside_project_uses_forward_slashes() {
        let project = Path::new("work").join("app");
        let path = project.join("src").join("main").join("Main.kt");
        assert_eq!(relative_display(&project, &path), "src/main/Main.kt");
    }

    #[test]
    fn relative_outside_project_keeps_absolute_display() {
        let project = std::env::temp_dir().join("app");
        let path = std::env::temp_dir().join("other").join("Main.kt");
        assert_eq!(
            relative_display(&project, &path),
            path.display().to_string()
        );
    }

    #[test]
    fn file_reference_uses_file_name_only() {
        let path = Path::new("root").join("src").join("Main.kt");
        assert_eq!(file_reference(&path, 12, 5), "Main.kt:12:5");
    }

    #[test]
    fn absolute_reference_keeps_full_path() {
        let path = Path::new("root").join("src").join("Main.kt");
        assert_eq!(
            absolute_reference(&path, 12, 5),
            format!("{}:12:5", path.display())
        );
    }

    #[test]
    fn qualified_symbol_joins_package_container_and_name() {
        assert_eq!(
            qualified_symbol("com.example.app", "MainActivity", "onCreate"),
            "com.example.app.MainActivity.onCreate"
        );
        // Stray edge dots from IDE-style inputs are trimmed.
        assert_eq!(
            qualified_symbol("com.example.", ".MainActivity", "onCreate"),
            "com.example.MainActivity.onCreate"
        );
        // Empty parts are skipped.
        assert_eq!(
            qualified_symbol("com.example", "", "topLevel"),
            "com.example.topLevel"
        );
        assert_eq!(qualified_symbol("", "", "alone"), "alone");
        // Nested containers stay as written.
        assert_eq!(
            qualified_symbol("com.example", "Outer.Inner", "run"),
            "com.example.Outer.Inner.run"
        );
        assert_eq!(qualified_symbol("", " ", ""), "");
    }

    #[cfg(windows)]
    #[test]
    fn explorer_command_shape_on_windows() {
        let path = std::env::temp_dir().join("pathactions_note.kt");
        let (exe, args) = explorer_command(&path);
        assert_eq!(exe, "explorer.exe");
        assert_eq!(args.len(), 2);
        assert_eq!(args[0], "/select,");
        assert!(Path::new(&args[1]).is_absolute());
        assert!(args[1].ends_with("pathactions_note.kt"));
    }

    #[cfg(windows)]
    #[test]
    fn explorer_command_selects_parent_of_directory() {
        let dir = std::env::temp_dir();
        let (_, args) = explorer_command(&dir);
        assert_eq!(Path::new(&args[1]), dir.parent().unwrap());
    }

    #[test]
    fn normalize_mixed_separators() {
        assert_eq!(
            normalize(Path::new(r"C:\Users/ADMIN\proj//src\\main")),
            "C:/Users/ADMIN/proj/src/main"
        );
    }
}
