//! Sibling directory creation for the project tree.
//!
//! "New Sibling Directory" adds a folder next to the selected one instead of
//! inside it, then keeps the tree selection on the new folder. Everything here
//! is pure string planning: the tree code can preview the path, validate the
//! name and move its selection without touching the filesystem.

/// Forward-slash form of `path` with duplicate and trailing separators removed.
///
/// The tree may hand back Windows separators even though paths are displayed
/// with forward slashes, so every entry point normalizes first.
fn normalize(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut after_separator = false;
    for ch in path.chars() {
        if ch == '/' || ch == '\\' {
            if !after_separator {
                out.push('/');
            }
            after_separator = true;
        } else {
            out.push(ch);
            after_separator = false;
        }
    }
    // A trailing separator would make the last component look empty.
    while out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    out
}

/// Enclosing folder of `path`, or `""` when it is a top-level name.
pub fn parent(path: &str) -> String {
    let path = normalize(path);
    match path.rfind('/') {
        // A leading separator is the root, not a parent folder name.
        Some(0) | None => String::new(),
        Some(index) => path[..index].to_string(),
    }
}

/// Path of `name` beside `folder`: the parent joined with the new name.
pub fn sibling(folder: &str, name: &str) -> String {
    let parent = parent(folder);
    if parent.is_empty() {
        // Nothing to join: the sibling is itself top-level.
        name.to_string()
    } else {
        format!("{parent}/{name}")
    }
}

/// Check that `name` is a single, usable folder name.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("Name is empty.".to_string());
    }
    if name == "." || name == ".." {
        return Err(format!("\"{name}\" is not a folder name."));
    }
    if name.contains('/') || name.contains('\\') {
        return Err("Name must not contain path separators.".to_string());
    }
    // Characters Windows refuses in a file or folder name.
    const FORBIDDEN: &[char] = &['<', '>', ':', '"', '|', '?', '*'];
    if let Some(ch) = name.chars().find(|ch| FORBIDDEN.contains(ch)) {
        return Err(format!("Name must not contain '{ch}'."));
    }
    Ok(())
}

/// Plan creating `name` beside `folder`, refusing an existing sibling.
pub fn create_plan(folder: &str, name: &str, existing: &[String]) -> Result<String, String> {
    validate_name(name)?;
    let path = sibling(folder, name);
    // Normalize the entries too: the tree may report Windows separators.
    if existing.iter().any(|entry| normalize(entry) == path) {
        return Err(format!("{path} already exists."));
    }
    Ok(path)
}

/// Selection after creation: the old folder becomes the new one.
pub fn keep_selection(old: &str, new: &str, selected: &str) -> String {
    if selected == old {
        new.to_string()
    } else {
        selected.to_string()
    }
}

/// Status line for the tree: `create src/main/kotlin/ui beside src/main/kotlin`.
pub fn summary(folder: &str, name: &str) -> String {
    let parent = parent(folder);
    let path = sibling(folder, name);
    if parent.is_empty() {
        // A top-level folder has no parent to name.
        format!("create {path} beside the root")
    } else {
        format!("create {path} beside {parent}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_returns_enclosing_folder() {
        assert_eq!(parent("src/main/kotlin/ui"), "src/main/kotlin");
    }

    #[test]
    fn parent_of_top_level_name_is_empty() {
        assert_eq!(parent("ui"), "");
        assert_eq!(parent(""), "");
    }

    #[test]
    fn sibling_joins_parent_and_name() {
        assert_eq!(
            sibling("src/main/kotlin/ui", "ui-test"),
            "src/main/kotlin/ui-test"
        );
        assert_eq!(sibling("ui", "ui-test"), "ui-test");
    }

    #[test]
    fn validate_accepts_plain_names() {
        assert_eq!(validate_name("ui-test"), Ok(()));
    }

    #[test]
    fn validate_rejects_bad_forms() {
        assert!(validate_name("").is_err());
        assert!(validate_name("   ").is_err());
        assert!(validate_name(".").is_err());
        assert!(validate_name("..").is_err());
        assert!(validate_name("a/b").is_err());
        assert!(validate_name("a\\b").is_err());
        for ch in ['<', '>', ':', '"', '|', '?', '*'] {
            assert!(validate_name(&format!("a{ch}b")).is_err(), "{ch}");
        }
    }

    #[test]
    fn create_plan_returns_new_path() {
        let existing = vec!["src/main/kotlin/ui".to_string()];
        assert_eq!(
            create_plan("src/main/kotlin/ui", "ui-test", &existing),
            Ok("src/main/kotlin/ui-test".to_string())
        );
    }

    #[test]
    fn create_plan_rejects_existing_sibling() {
        let existing = vec!["src/main/kotlin/ui-test".to_string()];
        assert!(create_plan("src/main/kotlin/ui", "ui-test", &existing).is_err());
    }

    #[test]
    fn keep_selection_moves_to_new_folder() {
        assert_eq!(
            keep_selection(
                "src/main/kotlin/ui",
                "src/main/kotlin/ui-test",
                "src/main/kotlin/ui"
            ),
            "src/main/kotlin/ui-test"
        );
    }

    #[test]
    fn keep_selection_leaves_other_selection() {
        assert_eq!(
            keep_selection(
                "src/main/kotlin/ui",
                "src/main/kotlin/ui-test",
                "src/main/kotlin/other"
            ),
            "src/main/kotlin/other"
        );
    }

    #[test]
    fn summary_names_new_folder_and_parent() {
        assert_eq!(
            summary("src/main/kotlin/ui", "ui"),
            "create src/main/kotlin/ui beside src/main/kotlin"
        );
    }

    #[test]
    fn windows_separators_are_normalized() {
        assert_eq!(parent("src\\main\\kotlin\\ui"), "src/main/kotlin");
        assert_eq!(parent("src\\main\\kotlin\\ui\\"), "src/main/kotlin");
        assert_eq!(
            sibling("src\\main\\kotlin\\ui", "ui-test"),
            "src/main/kotlin/ui-test"
        );
        assert_eq!(
            create_plan("src\\main\\kotlin\\ui", "ui-test", &[]),
            Ok("src/main/kotlin/ui-test".to_string())
        );
    }
}
