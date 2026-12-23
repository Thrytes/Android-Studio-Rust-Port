//! Project-relative path helpers for the "Copy Path" actions.
//!
//! Paths are handled as plain strings with `/` separators, so the same values
//! work for Windows drive paths and Unix-style roots. Nothing here touches the
//! filesystem: callers already know the paths and only want display text.

/// Normalize `path` to forward slashes and resolve `.` and `..` textually.
///
/// A drive prefix (`C:/`) is preserved. `..` clamps at an absolute root, but a
/// leading `..` in a relative path stays because there is nothing to pop.
pub fn normalize(path: &str) -> String {
    let unified = path.replace('\\', "/");
    let (drive, rest) = split_drive(&unified);
    // A drive or a leading slash means `..` cannot escape above the root.
    let rooted = drive.is_some() || rest.starts_with('/');
    let parts = resolve_segments(rest, rooted);

    let mut out = String::new();
    if let Some(drive) = drive {
        out.push_str(drive);
        out.push('/');
    } else if rooted {
        out.push('/');
    }
    out.push_str(&parts.join("/"));
    out
}

/// `path` below `root` as a normalized relative path, or `None` when outside.
///
/// The root comparison ignores ASCII case because Windows paths are
/// case-insensitive; the returned remainder keeps the spelling of `path`.
pub fn relative(path: &str, root: &str) -> Option<String> {
    let path = normalize(path);
    let root = normalize(root);
    if root.is_empty() {
        // Everything is relative to nothing; avoid producing a leading slash.
        return Some(if path.is_empty() {
            ".".to_string()
        } else {
            path
        });
    }
    // `get` instead of slicing: a non-ASCII root could end mid-character.
    let prefix = path.get(..root.len())?;
    if !prefix.eq_ignore_ascii_case(&root) {
        return None;
    }
    let rest = &path[root.len()..];
    if rest.is_empty() {
        // The root itself has no shorter name, but `.` still round-trips.
        return Some(".".to_string());
    }
    if root.ends_with('/') {
        // Drive and Unix roots already end with the separator.
        return Some(rest.to_string());
    }
    // Require a component boundary so `D:/project` is not inside `D:/proj`.
    rest.strip_prefix('/').map(|tail| tail.to_string())
}

/// Join `relative_path` onto `root` and normalize the result.
///
/// An already absolute `relative_path` wins: joining it would duplicate the
/// root and produce a nonsense path.
pub fn absolute(relative_path: &str, root: &str) -> String {
    let rel = normalize(relative_path);
    let root = normalize(root);
    if rel.is_empty() {
        return root;
    }
    if is_absolute_path(&rel) || root.is_empty() {
        return rel;
    }
    normalize(&format!("{root}/{rel}"))
}

/// Whether `path` is `root` itself or lives below it.
pub fn is_inside(path: &str, root: &str) -> bool {
    relative(path, root).is_some()
}

/// The text "Copy Path" should put on the clipboard.
///
/// Inside the project the short relative path is what people paste into
/// issues and chat; outside there is no shorter truthful name, so the
/// normalized absolute path is kept.
pub fn copy_text(path: &str, root: &str) -> String {
    relative(path, root).unwrap_or_else(|| normalize(path))
}

/// One-line description such as `app/src/Main.kt (from D:/proj)`.
pub fn summary(path: &str, root: &str) -> String {
    let root = normalize(root);
    if root.is_empty() {
        // "(from )" would be noise; with no root the path speaks for itself.
        return copy_text(path, "");
    }
    format!("{} (from {root})", copy_text(path, &root))
}

/// Split a Windows drive prefix (`C:`) from the rest of `path`.
fn split_drive(path: &str) -> (Option<&str>, &str) {
    let bytes = path.as_bytes();
    // A drive is one ASCII letter followed by `:`, so byte 2 is a char boundary.
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        (Some(&path[..2]), &path[2..])
    } else {
        (None, path)
    }
}

/// Resolve `.` and `..` in the slash-separated `rest`.
fn resolve_segments(rest: &str, rooted: bool) -> Vec<&str> {
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('/') {
        match part {
            "" | "." => {}
            ".." => match parts.last() {
                // Only pop a real name; a leading `..` stays in a relative path.
                Some(&last) if last != ".." => {
                    parts.pop();
                }
                _ if rooted => {} // `/..` is still `/`
                _ => parts.push(".."),
            },
            name => parts.push(name),
        }
    }
    parts
}

/// Whether `path` starts at a drive or filesystem root.
fn is_absolute_path(path: &str) -> bool {
    path.starts_with('/') || split_drive(path).0.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_resolves_dots() {
        assert_eq!(normalize("./app/./src/./Main.kt"), "app/src/Main.kt");
        // Mixed separators and duplicate slashes collapse too.
        assert_eq!(normalize(r".\app//src\.\Main.kt"), "app/src/Main.kt");
    }

    #[test]
    fn normalize_resolves_dotdot() {
        assert_eq!(normalize("app/src/../lib/./Main.kt"), "app/lib/Main.kt");
        // A leading `..` has nothing to pop and stays.
        assert_eq!(normalize("../app/../lib"), "../lib");
    }

    #[test]
    fn normalize_keeps_drive_prefix() {
        assert_eq!(normalize(r"C:\proj\app\..\lib\\"), "C:/proj/lib");
        assert_eq!(normalize("c:/proj"), "c:/proj");
        // `..` at a drive root clamps instead of escaping.
        assert_eq!(normalize("C:/../../x"), "C:/x");
    }

    #[test]
    fn relative_inside_root() {
        assert_eq!(
            relative("D:/proj/app/src/Main.kt", "D:/proj"),
            Some("app/src/Main.kt".to_string())
        );
        // Separator style and a trailing root slash are normalized first.
        assert_eq!(
            relative(r"D:\proj\app\src\Main.kt", "D:/proj/"),
            Some("app/src/Main.kt".to_string())
        );
    }

    #[test]
    fn relative_outside_is_none() {
        assert_eq!(relative("E:/other/Main.kt", "D:/proj"), None);
        // Same prefix but not a whole component must not match.
        assert_eq!(relative("D:/project/app/Main.kt", "D:/proj"), None);
    }

    #[test]
    fn relative_ignores_root_case() {
        assert_eq!(
            relative("d:/PROJ/app/Main.kt", "D:/proj"),
            Some("app/Main.kt".to_string())
        );
        assert!(is_inside("d:/proj/app", "D:/PROJ"));
    }

    #[test]
    fn absolute_joins_and_normalizes() {
        assert_eq!(
            absolute("app/./src/../Main.kt", "D:/proj"),
            "D:/proj/app/Main.kt"
        );
        assert_eq!(absolute("../other", "D:/proj/app"), "D:/proj/other");
        // Already absolute input is not joined twice.
        assert_eq!(absolute("E:/x/../y", "D:/proj"), "E:/y");
    }

    #[test]
    fn is_inside_checks_component_boundary() {
        assert!(is_inside("D:/proj/app/src/Main.kt", "D:/proj"));
        assert!(is_inside("D:/proj", "D:/proj"));
        assert!(!is_inside("D:/project/app", "D:/proj"));
        assert!(!is_inside("E:/other", "D:/proj"));
    }

    #[test]
    fn copy_text_inside_uses_relative_path() {
        assert_eq!(
            copy_text(r"D:\proj\app\src\Main.kt", "D:/proj"),
            "app/src/Main.kt"
        );
    }

    #[test]
    fn copy_text_outside_uses_normalized_path() {
        assert_eq!(
            copy_text(r"E:\other\..\x\Main.kt", "D:/proj"),
            "E:/x/Main.kt"
        );
    }

    #[test]
    fn summary_names_the_root() {
        assert_eq!(
            summary("D:/proj/app/src/Main.kt", "D:/proj"),
            "app/src/Main.kt (from D:/proj)"
        );
        assert_eq!(
            summary("E:/other/Main.kt", "D:/proj"),
            "E:/other/Main.kt (from D:/proj)"
        );
        // No root means no "(from ...)" suffix.
        assert_eq!(summary("app/Main.kt", ""), "app/Main.kt");
    }

    #[test]
    fn empty_inputs_are_harmless() {
        assert_eq!(normalize(""), "");
        assert_eq!(normalize("."), "");
        assert_eq!(normalize("/"), "/");
        assert_eq!(normalize("C:/"), "C:/");
        assert_eq!(relative("", ""), Some(".".to_string()));
        assert_eq!(absolute("", ""), "");
        assert!(is_inside("", ""));
        assert_eq!(copy_text("", ""), ".");
        assert_eq!(summary("", ""), ".");
    }
}
