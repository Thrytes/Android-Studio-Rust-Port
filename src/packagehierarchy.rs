//! Package hierarchy creation for new source files.
//!
//! Entering a dotted package name (`com.app.ui`) implies a directory chain on
//! disk (`com`, `com/app`, `com/app/ui`). This module validates the name,
//! derives that chain, and plans which directories still have to be created
//! under a source root, so the caller can create them without touching
//! directories that already exist.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --edition 2021 --test src/packagehierarchy.rs`).

/// Check that `package` is a dotted lowercase identifier.
///
/// Every segment must start with a lowercase ASCII letter and contain only
/// lowercase letters, digits and underscores. Empty segments, spaces and
/// leading/trailing dots are rejected because they would produce empty or
/// invalid directory names.
pub fn validate(package: &str) -> Result<(), String> {
    if package.is_empty() {
        return Err("package name is empty".to_string());
    }
    // Report the dot case directly: it names the actual mistake instead of
    // complaining about an empty segment the user cannot see.
    if package.starts_with('.') || package.ends_with('.') {
        return Err(format!(
            "package `{package}` must not start or end with a dot"
        ));
    }
    for segment in package.split('.') {
        if !valid_segment(segment) {
            return Err(format!(
                "invalid package segment `{segment}`: use lowercase letters, digits and underscores, starting with a letter"
            ));
        }
    }
    Ok(())
}

/// One segment: lowercase letter first, then lowercase letters, digits or `_`.
fn valid_segment(segment: &str) -> bool {
    let mut chars = segment.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_lowercase()
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Non-empty segments of a dotted package name.
///
/// Empty segments are skipped so a malformed name still yields a usable chain
/// instead of a directory named ""; `validate` is the place that rejects it.
fn segments(package: &str) -> impl Iterator<Item = &str> {
    package.split('.').filter(|segment| !segment.is_empty())
}

/// Cumulative relative directories for a package: `com`, `com/app`, `com/app/ui`.
pub fn directory_chain(package: &str) -> Vec<String> {
    let mut current = String::new();
    let mut chain = Vec::new();
    for segment in segments(package) {
        // Build on the previous entry so each entry is the full relative path,
        // not just its own segment.
        if !current.is_empty() {
            current.push('/');
        }
        current.push_str(segment);
        chain.push(current.clone());
    }
    chain
}

/// Join a source root and a relative directory, avoiding a double separator.
fn join_root(source_root: &str, relative: &str) -> String {
    let root = source_root.trim_end_matches(['/', '\\']);
    if root.is_empty() {
        return relative.to_string();
    }
    if relative.is_empty() {
        return root.to_string();
    }
    format!("{root}/{relative}")
}

/// Source root joined with every package segment: `src/main/java/com/app/ui`.
pub fn package_path(source_root: &str, package: &str) -> String {
    let chain = directory_chain(package);
    match chain.last() {
        Some(relative) => join_root(source_root, relative),
        None => join_root(source_root, ""),
    }
}

/// Canonical form used only for comparisons.
///
/// The same directory can be recorded with either separator on Windows and
/// with or without a trailing slash, so comparisons ignore both. The returned
/// paths keep the caller's original spelling.
fn normalize(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_string()
}

/// Chain entries (prefixed by `source_root`) that are not in `existing` yet.
pub fn create_plan(source_root: &str, package: &str, existing: &[String]) -> Vec<String> {
    let existing: Vec<String> = existing.iter().map(|path| normalize(path)).collect();
    directory_chain(package)
        .iter()
        .map(|entry| join_root(source_root, entry))
        .filter(|entry| !existing.contains(&normalize(entry)))
        .collect()
}

/// Chain entries that are already in `existing`, in chain order.
pub fn existing_dirs(chain: &[String], existing: &[String]) -> Vec<String> {
    let existing: Vec<String> = existing.iter().map(|path| normalize(path)).collect();
    chain
        .iter()
        .filter(|entry| existing.contains(&normalize(entry)))
        .cloned()
        .collect()
}

/// One-line plan size, e.g. `2 director(ies) to create`.
pub fn summary(plan: &[String]) -> String {
    format!("{} director(ies) to create", plan.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn validate_accepts_dotted_lowercase_names() {
        assert_eq!(validate("com"), Ok(()));
        assert_eq!(validate("com.app"), Ok(()));
        assert_eq!(validate("com.app.ui_2"), Ok(()));
    }

    #[test]
    fn validate_rejects_bad_forms() {
        for bad in [
            "",
            ".com",
            "com.",
            "com..app",
            "Com.app",
            "com.App",
            "com app",
            "com.1app",
            "com.app-x",
        ] {
            assert!(validate(bad).is_err(), "`{bad}` should be rejected");
        }
    }

    #[test]
    fn directory_chain_is_cumulative() {
        assert_eq!(
            directory_chain("com.app.ui"),
            strings(&["com", "com/app", "com/app/ui"])
        );
    }

    #[test]
    fn package_path_joins_root_and_every_segment() {
        assert_eq!(
            package_path("src/main/java", "com.app"),
            "src/main/java/com/app"
        );
        // A trailing separator on the root must not produce a double slash.
        assert_eq!(
            package_path("src/main/java/", "com.app"),
            "src/main/java/com/app"
        );
    }

    #[test]
    fn create_plan_lists_all_directories_when_none_exist() {
        assert_eq!(
            create_plan("src/main/java", "com.app.ui", &[]),
            strings(&[
                "src/main/java/com",
                "src/main/java/com/app",
                "src/main/java/com/app/ui",
            ])
        );
    }

    #[test]
    fn create_plan_skips_directories_already_on_disk() {
        let existing = strings(&[
            "src/main/java/com",
            "src/main/java/com/app/ui",
            "src/main/java/com/other",
        ]);
        assert_eq!(
            create_plan("src/main/java", "com.app.ui", &existing),
            strings(&["src/main/java/com/app"])
        );
    }

    #[test]
    fn create_plan_matches_existing_dirs_with_windows_separators() {
        let existing = strings(&[r"src\main\java\com", r"src\main\java\com\app\"]);
        assert_eq!(
            create_plan("src/main/java", "com.app.ui", &existing),
            strings(&["src/main/java/com/app/ui"])
        );
    }

    #[test]
    fn existing_dirs_keeps_only_chain_entries_present_on_disk() {
        let chain = directory_chain("com.app.ui");
        let existing = strings(&["com/app", "com/other"]);
        assert_eq!(existing_dirs(&chain, &existing), strings(&["com/app"]));
    }

    #[test]
    fn summary_reports_directory_count() {
        assert_eq!(summary(&[]), "0 director(ies) to create");
        assert_eq!(summary(&strings(&["a", "b"])), "2 director(ies) to create");
    }

    #[test]
    fn empty_package_produces_nothing() {
        assert!(validate("").is_err());
        assert!(directory_chain("").is_empty());
        assert_eq!(package_path("src", ""), "src");
        assert!(create_plan("src", "", &[]).is_empty());
        assert!(existing_dirs(&[], &[]).is_empty());
        assert_eq!(summary(&[]), "0 director(ies) to create");
    }
}
