//! Folder exclusions for file search: a generated dump folder can be marked
//! excluded so its files stop showing up in search results.
//!
//! Exclusions are plain path strings, compared case-insensitively at segment
//! boundaries, so `build` hides `build/output` but not `builder`. This module is
//! deliberately standalone: it uses only `std`, so it can also be compiled as
//! its own crate root.

/// Normalize one path for storage and comparison.
fn normalize(path: &str) -> String {
    // Entries are hand-edited in configuration, so stray whitespace and
    // Windows separators should not change their meaning.
    let slashed = path.trim().replace('\\', "/");
    // A folder is the same folder with or without a trailing slash, and the
    // segment check below compares bare paths.
    slashed.trim_end_matches('/').to_string()
}

/// Sort and drop duplicates, ignoring case.
fn sort_dedupe(paths: &mut Vec<String>) {
    // `is_excluded` ignores case, so `Build` and `build` are the same folder;
    // keeping both would show entries that behave identically. Keys are cached
    // because the comparator would otherwise lowercase on every comparison.
    paths.sort_by_cached_key(|path| path.to_lowercase());
    paths.dedup_by(|current, previous| current.to_lowercase() == previous.to_lowercase());
}

/// Parse an exclusion list: one path per line, `#` comments skipped.
pub fn parse(text: &str) -> Vec<String> {
    let mut paths: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(normalize)
        .filter(|path| !path.is_empty())
        .collect();
    sort_dedupe(&mut paths);
    paths
}

/// Add one folder to the exclusion list.
pub fn exclude(excluded: &[String], path: &str) -> Vec<String> {
    let mut paths = excluded.to_vec();
    let normalized = normalize(path);
    // An empty entry would be a prefix of every path, so it is ignored rather
    // than silently excluding the whole workspace.
    if !normalized.is_empty() {
        paths.push(normalized);
    }
    sort_dedupe(&mut paths);
    paths
}

/// Remove one folder from the exclusion list.
pub fn unexclude(excluded: &[String], path: &str) -> Vec<String> {
    let target = normalize(path).to_lowercase();
    excluded
        .iter()
        .filter(|entry| normalize(entry).to_lowercase() != target)
        .cloned()
        .collect()
}

/// Whether `path` is an excluded folder or lives inside one.
pub fn is_excluded(excluded: &[String], path: &str) -> bool {
    let path = normalize(path).to_lowercase();
    if path.is_empty() {
        return false;
    }
    excluded.iter().any(|entry| {
        let entry = normalize(entry).to_lowercase();
        if entry.is_empty() {
            return false;
        }
        // Compare whole segments: `build` must match `build/out` but not
        // `builder`, and only from the start of the path.
        path.strip_prefix(&entry)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

/// Files that are not under an excluded folder, in their original order.
pub fn searchable<'a>(files: &'a [String], excluded: &[String]) -> Vec<&'a String> {
    files
        .iter()
        .filter(|file| !is_excluded(excluded, file))
        .collect()
}

/// One-line search summary, e.g. `12 file(s), 4 excluded`.
pub fn summary(files: &[String], excluded: &[String]) -> String {
    let visible = searchable(files, excluded);
    // Report what is still searchable and how many files the exclusions hid.
    format!(
        "{} file(s), {} excluded",
        visible.len(),
        files.len() - visible.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parse_skips_comments_and_normalizes() {
        let text = r#"
# generated output
build\dumps
build/dumps/
  cached
"#;
        assert_eq!(parse(text), strings(&["build/dumps", "cached"]));
    }

    #[test]
    fn exclude_adds_and_dedupes() {
        let excluded = strings(&["build"]);
        let excluded = exclude(&excluded, "build/");
        assert_eq!(excluded, strings(&["build"]));

        let excluded = exclude(&excluded, "Build\\Dumps");
        assert_eq!(excluded, strings(&["build", "Build/Dumps"]));
    }

    #[test]
    fn unexclude_removes_matching_entry() {
        let excluded = strings(&["Build", "cached"]);
        assert_eq!(unexclude(&excluded, "build/"), strings(&["cached"]));
        assert_eq!(unexclude(&excluded, "missing"), excluded);
    }

    #[test]
    fn is_excluded_matches_exact_and_descendants() {
        let excluded = strings(&["build/dumps"]);
        assert!(is_excluded(&excluded, "build/dumps"));
        assert!(is_excluded(&excluded, "build/dumps/debug.txt"));
    }

    #[test]
    fn is_excluded_rejects_sibling_prefix() {
        let excluded = strings(&["build/dumps"]);
        assert!(!is_excluded(&excluded, "build/dumps2/file.txt"));
        assert!(!is_excluded(&excluded, "src/build/dumps/file.txt"));
    }

    #[test]
    fn searchable_hides_the_dump_file() {
        let files = strings(&[
            "src/main.rs",
            "build/dumps/unique.txt",
            "build/dumps/nested/other.txt",
            "README.md",
        ]);
        let excluded = strings(&["build/dumps"]);
        let visible = searchable(&files, &excluded);
        assert_eq!(visible, vec![&files[0], &files[3]]);
    }

    #[test]
    fn matching_ignores_case() {
        let excluded = strings(&["Build/Dumps"]);
        assert!(is_excluded(&excluded, "build/dumps/unique.txt"));
        assert_eq!(
            summary(&strings(&["BUILD/DUMPS/x"]), &excluded),
            "0 file(s), 1 excluded"
        );
    }

    #[test]
    fn summary_counts_remaining_and_excluded() {
        let files = strings(&["a.txt", "dump/a.txt", "b.txt"]);
        let excluded = strings(&["dump"]);
        assert_eq!(summary(&files, &excluded), "2 file(s), 1 excluded");
    }

    #[test]
    fn empty_inputs_are_harmless() {
        assert!(parse("").is_empty());
        assert!(parse("# only a comment\n\n").is_empty());
        assert!(exclude(&[], "").is_empty());
        assert!(!is_excluded(&[], "src/main.rs"));
        let files = strings(&["a.txt"]);
        assert_eq!(searchable(&files, &[]).len(), 1);
        assert_eq!(summary(&[], &[]), "0 file(s), 0 excluded");
    }
}
