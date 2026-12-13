//! Changelist organization for the commit tool window.
//!
//! Uncommitted edits can be split into named local lists so one set of files
//! is submitted while another stays behind:
//!
//! ```text
//! [default] Main.kt, Util.kt
//! [feature] * Other.kt
//! ```
//!
//! A `[name]` header starts a list, the files follow comma separated, and a
//! leading `*` marks the list the UI has active. Submitting a list commits its
//! files and drops the list; the other lists keep theirs. The model is plain
//! data and string work so it is testable without a repository.

/// One named group of uncommitted files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeList {
    /// List name as shown in the commit panel.
    pub name: String,
    /// Files assigned to this list.
    pub files: Vec<String>,
    /// True for the list marked with `*`.
    pub active: bool,
}

/// Parse the changelist section into lists, sorted by name.
pub fn parse(text: &str) -> Vec<ChangeList> {
    let mut lists: Vec<ChangeList> = text.lines().filter_map(parse_line).collect();
    sort_lists(&mut lists);
    lists
}

/// Parse one `[name] file, file` line; `None` when there is no header.
fn parse_line(line: &str) -> Option<ChangeList> {
    let line = line.trim();
    let rest = line.strip_prefix('[')?;
    let close = rest.find(']')?;
    let name = rest[..close].trim();
    if name.is_empty() {
        return None;
    }
    // The star sits before the file list and marks the list the UI shows.
    let mut files = rest[close + 1..].trim();
    let active = match files.strip_prefix('*') {
        Some(stripped) => {
            files = stripped;
            true
        }
        None => false,
    };
    let files = files
        .split(',')
        .map(str::trim)
        .filter(|file| !file.is_empty())
        .map(str::to_string)
        .collect();
    Some(ChangeList {
        name: name.to_string(),
        files,
        active,
    })
}

/// Keep lists in the panel's stable alphabetical order.
fn sort_lists(lists: &mut [ChangeList]) {
    lists.sort_by(|a, b| a.name.cmp(&b.name));
}

/// Move `file` into `list`, creating the list when it does not exist yet.
///
/// A file lives in exactly one list, so it is removed from every list first
/// and then appended to the target. The result is sorted by name like
/// [`parse`].
pub fn assign(lists: &[ChangeList], list: &str, file: &str) -> Vec<ChangeList> {
    let mut result: Vec<ChangeList> = lists.to_vec();
    for entry in &mut result {
        entry.files.retain(|existing| existing != file);
    }
    match result.iter_mut().find(|entry| entry.name == list) {
        Some(target) => target.files.push(file.to_string()),
        None => result.push(ChangeList {
            name: list.to_string(),
            files: vec![file.to_string()],
            active: false,
        }),
    }
    sort_lists(&mut result);
    result
}

/// Submit one list: return the remaining lists and that list's files, sorted.
///
/// The submitted list is removed entirely, even when it was empty. An unknown
/// name submits nothing and leaves the lists untouched.
pub fn submit(lists: &[ChangeList], list: &str) -> (Vec<ChangeList>, Vec<String>) {
    let Some(index) = lists.iter().position(|entry| entry.name == list) else {
        return (lists.to_vec(), Vec::new());
    };
    let mut remaining: Vec<ChangeList> = lists.to_vec();
    let mut submitted = remaining.remove(index).files;
    submitted.sort();
    (remaining, submitted)
}

/// The list marked active, when one is.
pub fn active(lists: &[ChangeList]) -> Option<&ChangeList> {
    lists.iter().find(|entry| entry.active)
}

/// One-line panel status, e.g. `2 list(s), 5 file(s), 1 active`.
pub fn summary(lists: &[ChangeList]) -> String {
    let files: usize = lists.iter().map(|entry| entry.files.len()).sum();
    let active = lists.iter().filter(|entry| entry.active).count();
    format!(
        "{} list(s), {} file(s), {} active",
        lists.len(),
        files,
        active
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "[default] Main.kt, Util.kt\n[feature] * Other.kt\n";

    #[test]
    fn parse_reads_two_lists() {
        let lists = parse(TEXT);
        assert_eq!(lists.len(), 2);
        assert_eq!(lists[0].name, "default");
        assert_eq!(lists[0].files, vec!["Main.kt", "Util.kt"]);
        assert_eq!(lists[1].name, "feature");
        assert_eq!(lists[1].files, vec!["Other.kt"]);
    }

    #[test]
    fn parse_star_marks_active() {
        let lists = parse(TEXT);
        assert!(!lists[0].active);
        assert!(lists[1].active);
        // The star is a marker, not a file name.
        assert_eq!(lists[1].files, vec!["Other.kt"]);
    }

    #[test]
    fn assign_moves_file_between_lists() {
        let lists = parse(TEXT);
        let moved = assign(&lists, "feature", "Main.kt");
        assert_eq!(moved[0].files, vec!["Util.kt"]);
        assert_eq!(moved[1].files, vec!["Other.kt", "Main.kt"]);
        // The source list really lost the file: exactly one copy remains.
        let copies = moved
            .iter()
            .flat_map(|entry| &entry.files)
            .filter(|file| file.as_str() == "Main.kt")
            .count();
        assert_eq!(copies, 1);
    }

    #[test]
    fn assign_creates_missing_list() {
        let lists = parse(TEXT);
        let assigned = assign(&lists, "wip", "New.kt");
        assert_eq!(assigned.len(), 3);
        let wip = assigned.iter().find(|entry| entry.name == "wip").unwrap();
        assert_eq!(wip.files, vec!["New.kt"]);
        assert!(!wip.active);
        // Sorted by name: default, feature, wip.
        assert_eq!(assigned[2].name, "wip");
    }

    #[test]
    fn submit_returns_files_and_drops_list() {
        let lists = parse(TEXT);
        let (remaining, submitted) = submit(&lists, "feature");
        assert_eq!(submitted, vec!["Other.kt"]);
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].name, "default");
        // Files come out sorted regardless of their order in the list.
        let messy = parse("[wip] B.kt, A.kt\n");
        let (_, submitted) = submit(&messy, "wip");
        assert_eq!(submitted, vec!["A.kt", "B.kt"]);
        // An unknown list submits nothing and changes nothing.
        let (same, none) = submit(&lists, "missing");
        assert!(none.is_empty());
        assert_eq!(same, lists);
    }

    #[test]
    fn active_finds_marked_list_or_none() {
        let lists = parse(TEXT);
        assert_eq!(active(&lists).map(|entry| entry.name.as_str()), Some("feature"));
        let plain = parse("[default] Main.kt\n");
        assert_eq!(active(&plain), None);
        assert_eq!(active(&[]), None);
    }

    #[test]
    fn summary_counts_lists_files_and_active() {
        let lists = parse(TEXT);
        assert_eq!(summary(&lists), "2 list(s), 3 file(s), 1 active");
        assert_eq!(summary(&[]), "0 list(s), 0 file(s), 0 active");
    }

    #[test]
    fn empty_text_parses_to_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("\n  \n\t\n").is_empty());
        // A header without files is still a list, just an empty one.
        let bare = parse("[default]\n");
        assert_eq!(bare.len(), 1);
        assert!(bare[0].files.is_empty());
        assert!(!bare[0].active);
    }
}
