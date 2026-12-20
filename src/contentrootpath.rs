//! Copy a path relative to the content root that contains it.
//!
//! Android Studio has one content root per Gradle module, and a nested module
//! such as `:app:feature` sits below its parent. Copying from a content root
//! therefore has to pick the *longest* matching root, not the first one or the
//! project root. Paths are plain strings with `/` separators; nothing here
//! touches the filesystem.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/contentrootpath.rs`).

/// Content roots for `project` and its Gradle `modules`.
///
/// Each module name is mapped to `project/module`, with `:` separators turned
/// into directories (`:app:feature` -> `app/feature`). The returned pairs are
/// `(module name, root)` and sorted by module name. A leading or trailing
/// Gradle colon is dropped from the displayed module name.
pub fn content_roots(project: &str, modules: &[String]) -> Vec<(String, String)> {
    let project = normalize(project);
    let mut roots: Vec<(String, String)> = modules
        .iter()
        .map(|module| {
            let name = module_name(module);
            let path = module_path(module);
            let root = join_root(&project, &path);
            (name, root)
        })
        .collect();
    // Stable ordering makes the mapping deterministic for menus and tests.
    roots.sort();
    roots
}

/// Content roots from actual module directories.
///
/// [`content_roots`] derives `project/module`, but a synced variant can report
/// a remapped directory (`:mobile` -> `products/client`), so wiring keeps the
/// real ones. Labels are cleaned like Gradle names, duplicates dropped, and the
/// result sorted by label.
pub fn roots_from_dirs(dirs: &[(String, String)]) -> Vec<(String, String)> {
    let mut roots: Vec<(String, String)> = dirs
        .iter()
        .map(|(module, dir)| (module_name(module), normalize(dir)))
        .collect();
    roots.sort();
    roots.dedup();
    roots
}

/// The longest root that contains `path`, or `None` when no root matches.
///
/// A nested module's root is longer than its parent's, so it wins and the
/// copied path starts at the nested module instead of the parent.
pub fn root_for<'a>(path: &str, roots: &'a [(String, String)]) -> Option<&'a str> {
    let mut best: Option<(&'a str, usize)> = None;
    for (_, root) in roots {
        if relative(path, root).is_none() {
            continue;
        }
        // Compare normalized lengths: a trailing slash or a `.` segment must
        // not make one spelling of the same root look longer than another.
        let length = normalize(root).len();
        if best.map_or(true, |(_, best_length)| length > best_length) {
            best = Some((root.as_str(), length));
        }
    }
    best.map(|(root, _)| root)
}

/// `path` below `module_root` with `/` separators, or `None` when outside.
///
/// Root matching is ASCII case-insensitive because Windows paths can arrive in
/// any casing. The returned remainder keeps the spelling of `path`. The root
/// itself is `.` so a copied path always names something.
pub fn relative(path: &str, module_root: &str) -> Option<String> {
    let path = normalize(path);
    let root = normalize(module_root);
    if root.is_empty() {
        // Everything is relative to nothing; avoid a leading separator.
        return Some(if path.is_empty() { ".".to_string() } else { path });
    }
    // `get` instead of slicing: a non-ASCII root could end mid-character.
    let prefix = path.get(..root.len())?;
    if !prefix.eq_ignore_ascii_case(&root) {
        return None;
    }
    let rest = &path[root.len()..];
    if rest.is_empty() {
        return Some(".".to_string());
    }
    if root.ends_with('/') {
        // Drive and Unix roots already end with their separator.
        return Some(rest.to_string());
    }
    // Require a component boundary so `D:/project` is not inside `D:/proj`.
    rest.strip_prefix('/').map(str::to_string)
}

/// The text "Copy Path from Content Root" puts on the clipboard.
///
/// The longest matching root wins. Outside every root there is no shorter
/// truthful name, so the normalized absolute path is kept.
pub fn copy_text(path: &str, roots: &[(String, String)]) -> String {
    let Some(root) = root_for(path, roots) else {
        return normalize(path);
    };
    relative(path, root).unwrap_or_else(|| normalize(path))
}

/// One-line description such as
/// `app: src/main/kotlin/Main.kt (from D:/proj/app)`.
///
/// Without a matching root the path speaks for itself, mirroring
/// [`copy_text`].
pub fn summary(path: &str, roots: &[(String, String)]) -> String {
    let Some(root) = root_for(path, roots) else {
        return copy_text(path, roots);
    };
    // `root_for` returns a borrowed root from `roots`; find its module label.
    let module = roots
        .iter()
        .find(|(_, candidate)| candidate == root)
        .map(|(name, _)| name.as_str())
        .unwrap_or("");
    let text = relative(path, root).unwrap_or_else(|| normalize(path));
    let root = normalize(root);
    if module.is_empty() {
        // The root project has no useful `: ` prefix.
        format!("{text} (from {root})")
    } else {
        format!("{module}: {text} (from {root})")
    }
}

/// Join a normalized project root and a module-relative path.
fn join_root(project: &str, module: &str) -> String {
    if project.is_empty() {
        normalize(module)
    } else if module.is_empty() {
        project.to_string()
    } else {
        normalize(&format!("{project}/{module}"))
    }
}

/// Display name for a module: Gradle's leading/trailing colons are noise.
fn module_name(module: &str) -> String {
    module.trim().trim_matches(':').to_string()
}

/// Turn a Gradle module path into a directory path below the project.
fn module_path(module: &str) -> String {
    module
        .trim()
        .split(|c| c == ':' || c == '/' || c == '\\')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect::<Vec<_>>()
        .join("/")
}

/// Normalize `path` to forward slashes and resolve `.` and `..` textually.
///
/// A drive prefix (`C:/`) is preserved. `..` clamps at an absolute root, but a
/// leading `..` in a relative path stays because there is nothing to pop.
fn normalize(path: &str) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn roots(entries: &[(&str, &str)]) -> Vec<(String, String)> {
        entries
            .iter()
            .map(|(name, root)| (name.to_string(), root.to_string()))
            .collect()
    }

    #[test]
    fn content_roots_are_sorted_and_nested() {
        let modules = vec![
            "zeta".to_string(),
            ":app:feature".to_string(),
            "app".to_string(),
        ];
        assert_eq!(
            content_roots(r"D:\proj\", &modules),
            vec![
                ("app".to_string(), "D:/proj/app".to_string()),
                ("app:feature".to_string(), "D:/proj/app/feature".to_string()),
                ("zeta".to_string(), "D:/proj/zeta".to_string()),
            ]
        );
    }

    #[test]
    fn root_for_uses_the_longest_match() {
        let roots = roots(&[
            ("app", "D:/proj/app"),
            ("feature", "D:/proj/app/feature"),
            ("lib", "D:/proj/lib"),
        ]);
        assert_eq!(
            root_for("D:/proj/app/feature/src/Main.kt", &roots),
            Some("D:/proj/app/feature")
        );
        // Input order does not matter.
        let reversed: Vec<(String, String)> = roots.iter().rev().cloned().collect();
        assert_eq!(
            root_for("D:/proj/app/feature/src/Main.kt", &reversed),
            Some("D:/proj/app/feature")
        );
    }

    #[test]
    fn root_for_is_none_outside_every_root() {
        let roots = roots(&[("app", "D:/proj/app")]);
        assert_eq!(root_for("E:/other/Main.kt", &roots), None);
        // A same-prefix directory is not a component match.
        assert_eq!(root_for("D:/project/Main.kt", &roots), None);
    }

    #[test]
    fn relative_inside_and_outside() {
        assert_eq!(
            relative(r"D:\proj\app\src\Main.kt", "D:/proj/app"),
            Some("src/Main.kt".to_string())
        );
        assert_eq!(relative("E:/other/Main.kt", "D:/proj/app"), None);
    }

    #[test]
    fn relative_is_case_insensitive() {
        assert_eq!(
            relative("d:/PROJ/APP/src/Main.kt", "D:/proj/app"),
            Some("src/Main.kt".to_string())
        );
    }

    #[test]
    fn copy_text_uses_the_root_or_the_normalized_path() {
        let roots = roots(&[("app", "D:/proj/app")]);
        assert_eq!(
            copy_text(r"D:\proj\app\src\Main.kt", &roots),
            "src/Main.kt"
        );
        assert_eq!(
            copy_text(r"E:\other\..\x\Main.kt", &roots),
            "E:/x/Main.kt"
        );
    }

    #[test]
    fn summary_names_the_module_and_root() {
        let roots = roots(&[("app", "D:/proj/app")]);
        assert_eq!(
            summary("D:/proj/app/src/main/kotlin/Main.kt", &roots),
            "app: src/main/kotlin/Main.kt (from D:/proj/app)"
        );
    }

    #[test]
    fn roots_from_dirs_keeps_remapped_directories() {
        let dirs = vec![
            (":app".to_string(), r"D:\proj\app".to_string()),
            (":mobile".to_string(), r"D:\proj\products\client".to_string()),
            (":mobile".to_string(), r"D:\proj\products\client\".to_string()),
        ];
        assert_eq!(
            roots_from_dirs(&dirs),
            vec![
                ("app".to_string(), "D:/proj/app".to_string()),
                (
                    "mobile".to_string(),
                    "D:/proj/products/client".to_string()
                ),
            ]
        );
    }

    #[test]
    fn empty_roots_are_harmless() {
        let roots: Vec<(String, String)> = Vec::new();
        assert_eq!(root_for("D:/proj/app/Main.kt", &roots), None);
        assert_eq!(
            copy_text(r"D:\proj\app\..\Main.kt", &roots),
            "D:/proj/Main.kt"
        );
        assert_eq!(
            summary("D:/proj/Main.kt", &roots),
            "D:/proj/Main.kt"
        );
    }
}
