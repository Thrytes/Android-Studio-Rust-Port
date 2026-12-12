//! Opening a terminal on a module folder.
//!
//! The Project tree reports module paths in several shapes: a Gradle module id
//! (`:app:feature`), a folder path with Windows separators, or one with a
//! trailing slash. The helpers here turn that into the directory a terminal
//! should start in, plan the Windows Terminal (or `cmd`) command line, and keep
//! the requested directory inside the project root.
//!
//! Everything is pure string planning (std only), so the module can be compiled
//! and tested on its own as a crate root.

/// Forward-slash form of `path` without a trailing separator.
fn normalized(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_string()
}

/// Directory a terminal should open for `module_path`.
///
/// Backslashes become forward slashes and a trailing separator is dropped.
/// A Gradle path such as `:app:feature` names modules, not folders: when the
/// last segment starts with `:` there is no directory, so the result is empty.
pub fn terminal_dir(module_path: &str) -> String {
    let path = normalized(module_path);
    let last = path.rsplit('/').next().unwrap_or("");
    if last.starts_with(':') {
        return String::new();
    }
    path
}

/// Windows Terminal command line that opens `dir`.
///
/// `wt -d` sets the starting directory of the new tab. Windows Terminal is not
/// installed everywhere; callers then use [`fallback_args`], which works with
/// the classic console.
pub fn spawn_args(dir: &str) -> (String, Vec<String>) {
    ("wt".to_string(), vec!["-d".to_string(), dir.to_string()])
}

/// Classic console fallback: `cmd /K cd /d dir`.
///
/// `/K` keeps the shell open, and `cd /d` also switches the drive when the
/// project lives on another one than the shell's current directory.
pub fn fallback_args(dir: &str) -> (String, Vec<String>) {
    (
        "cmd".to_string(),
        vec![
            "/K".to_string(),
            "cd".to_string(),
            "/d".to_string(),
            dir.to_string(),
        ],
    )
}

/// Starting directory for the terminal, checked against the project root.
///
/// Both paths are normalized first (forward slashes, `.` and `..` resolved), so
/// a request such as `D:/proj/app/../lib` cannot escape the root after the
/// check. An empty request means the root itself; a relative request has no
/// project anchor and is rejected. Comparison ignores ASCII case because
/// Windows paths are case-insensitive.
pub fn initial_cwd(requested: &str, project_root: &str) -> Result<String, String> {
    let root = normalize_path(project_root);
    if root.is_empty() {
        return Err("Project root is unknown.".to_string());
    }
    let requested = normalize_path(requested);
    // No folder selected: the root is the only safe start.
    let dir = if requested.is_empty() {
        root.clone()
    } else {
        requested
    };
    if !is_inside(&dir, &root) {
        return Err(format!("{dir} is outside the project root {root}."));
    }
    Ok(dir)
}

/// Whether `dir` is one of the known `existing` directories.
///
/// Entries come from different sources (Gradle, the tree, the terminal), so
/// separators and a trailing slash are normalized and ASCII case is ignored,
/// matching how Windows compares paths.
pub fn valid_dir(dir: &str, existing: &[String]) -> bool {
    let dir = normalized(dir);
    existing
        .iter()
        .any(|entry| normalized(entry).eq_ignore_ascii_case(&dir))
}

/// Status line: `terminal opens in D:/proj/app`.
pub fn summary(dir: &str) -> String {
    let dir = normalized(dir);
    if dir.is_empty() {
        // Nothing resolved: name the fallback instead of printing a dangling
        // "opens in " with no folder.
        "terminal opens in the project root".to_string()
    } else {
        format!("terminal opens in {dir}")
    }
}

/// Absolute-looking form of `path`: forward slashes, `.` and `..` resolved.
///
/// A drive prefix (`D:/`) is preserved. `..` clamps at an absolute root, but a
/// leading `..` in a relative path stays because there is nothing to pop.
fn normalize_path(path: &str) -> String {
    let unified = path.replace('\\', "/");
    let (drive, rest) = split_drive(&unified);
    // A drive or a leading slash means `..` cannot climb above the root.
    let rooted = drive.is_some() || rest.starts_with('/');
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

/// Whether `path` is `root` itself or lives below it.
fn is_inside(path: &str, root: &str) -> bool {
    if path.eq_ignore_ascii_case(root) {
        return true;
    }
    // `get` instead of slicing: a non-ASCII root could end mid-character.
    let prefix = match path.get(..root.len()) {
        Some(prefix) => prefix,
        None => return false,
    };
    if !prefix.eq_ignore_ascii_case(root) {
        return false;
    }
    let rest = &path[root.len()..];
    // Require a component boundary so `D:/project` is not inside `D:/proj`.
    root.ends_with('/') || rest.starts_with('/')
}

/// Split a Windows drive prefix (`C:`) from the rest of `path`.
fn split_drive(path: &str) -> (Option<&str>, &str) {
    let bytes = path.as_bytes();
    // A drive is one ASCII letter followed by `:`, so byte 2 is char boundary.
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        (Some(&path[..2]), &path[2..])
    } else {
        (None, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn terminal_dir_keeps_nested_module_path() {
        assert_eq!(terminal_dir("app/feature"), "app/feature");
        assert_eq!(terminal_dir("feature/login/src"), "feature/login/src");
    }

    #[test]
    fn terminal_dir_of_gradle_path_is_empty() {
        // `:app:feature` names modules, not a folder.
        assert_eq!(terminal_dir(":app:feature"), "");
        assert_eq!(terminal_dir(":app"), "");
    }

    #[test]
    fn terminal_dir_strips_trailing_slash() {
        assert_eq!(terminal_dir("app/feature/"), "app/feature");
        assert_eq!(terminal_dir("app\\feature\\"), "app/feature");
    }

    #[test]
    fn spawn_args_start_windows_terminal() {
        assert_eq!(
            spawn_args("D:/proj/app"),
            ("wt".to_string(), args(&["-d", "D:/proj/app"]))
        );
    }

    #[test]
    fn fallback_args_start_cmd() {
        assert_eq!(
            fallback_args("D:/proj/app"),
            ("cmd".to_string(), args(&["/K", "cd", "/d", "D:/proj/app"]))
        );
    }

    #[test]
    fn initial_cwd_accepts_folder_inside_root() {
        assert_eq!(
            initial_cwd("D:/proj/app/feature", "D:/proj"),
            Ok("D:/proj/app/feature".to_string())
        );
        // The root itself and a case-different spelling are fine too.
        assert_eq!(initial_cwd("D:/proj", "D:/proj"), Ok("D:/proj".to_string()));
        assert_eq!(
            initial_cwd("d:/PROJ/app", "D:/proj"),
            Ok("d:/PROJ/app".to_string())
        );
    }

    #[test]
    fn initial_cwd_rejects_folder_outside_root() {
        assert!(initial_cwd("E:/other", "D:/proj").is_err());
        // A shared prefix is not enough without a component boundary.
        assert!(initial_cwd("D:/project/app", "D:/proj").is_err());
        // `..` is resolved before the check, so it cannot escape.
        assert!(initial_cwd("D:/proj/../other", "D:/proj").is_err());
    }

    #[test]
    fn valid_dir_matches_existing_case_insensitively() {
        let existing = args(&["D:/proj/app", "D:/proj/lib"]);
        assert!(valid_dir("D:/proj/app", &existing));
        assert!(valid_dir("d:/PROJ/APP", &existing));
        assert!(valid_dir("D:\\proj\\lib\\", &existing));
        assert!(!valid_dir("D:/proj/other", &existing));
    }

    #[test]
    fn summary_names_the_folder() {
        assert_eq!(summary("D:/proj/app"), "terminal opens in D:/proj/app");
        assert_eq!(summary("D:\\proj\\app"), "terminal opens in D:/proj/app");
    }

    #[test]
    fn empty_inputs_are_harmless() {
        assert_eq!(terminal_dir(""), "");
        assert_eq!(summary(""), "terminal opens in the project root");
        assert!(!valid_dir("", &[]));
        assert_eq!(initial_cwd("", "D:/proj"), Ok("D:/proj".to_string()));
    }
}
