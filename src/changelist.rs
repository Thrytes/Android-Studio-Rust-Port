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

/// Text form, the inverse of [`parse`]: one `[name] * file, file` line per
/// list, sorted by name, with `*` only when the list is active.
pub fn serialize(lists: &[ChangeList]) -> String {
    let mut sorted: Vec<&ChangeList> = lists.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let mut out = String::new();
    for entry in sorted {
        out.push('[');
        out.push_str(&entry.name);
        out.push(']');
        if entry.active {
            out.push_str(" *");
        }
        if !entry.files.is_empty() {
            out.push(' ');
            out.push_str(&entry.files.join(", "));
        }
        out.push('\n');
    }
    out
}

/// Mark `name` active and clear the marker on every other list.
///
/// An unknown name clears the marker entirely instead of guessing a list.
pub fn set_active(lists: &[ChangeList], name: &str) -> Vec<ChangeList> {
    let mut result: Vec<ChangeList> = lists.to_vec();
    for entry in &mut result {
        entry.active = entry.name == name;
    }
    sort_lists(&mut result);
    result
}

/// Drop one list without submitting it; its files stay uncommitted.
pub fn remove(lists: &[ChangeList], name: &str) -> Vec<ChangeList> {
    lists
        .iter()
        .filter(|entry| entry.name != name)
        .cloned()
        .collect()
}

/// Rename `from` to `to`, merging into `to` when it already exists.
///
/// Files are unioned and the merged list is active when either was. An
/// unknown source, an empty target or a no-op rename leaves the lists as is.
pub fn rename(lists: &[ChangeList], from: &str, to: &str) -> Vec<ChangeList> {
    let to = to.trim();
    if from == to || to.is_empty() || !lists.iter().any(|entry| entry.name == from) {
        return lists.to_vec();
    }
    let mut result: Vec<ChangeList> = lists.to_vec();
    let index = result
        .iter()
        .position(|entry| entry.name == from)
        .expect("checked above");
    let mut moved = result.remove(index);
    moved.name = to.to_string();
    match result.iter_mut().find(|entry| entry.name == to) {
        Some(target) => {
            target.files.extend(moved.files);
            target.files.sort();
            target.files.dedup();
            target.active |= moved.active;
        }
        None => result.push(moved),
    }
    sort_lists(&mut result);
    result
}

/// Every file assigned to any list, unique and sorted.
pub fn files(lists: &[ChangeList]) -> Vec<String> {
    let mut files: Vec<String> = lists
        .iter()
        .flat_map(|entry| entry.files.iter().cloned())
        .collect();
    files.sort();
    files.dedup();
    files
}

/// Changed files that no list owns yet, sorted: the worklist to assign from.
pub fn unassigned(lists: &[ChangeList], changed: &[String]) -> Vec<String> {
    let assigned = files(lists);
    let mut out: Vec<String> = changed
        .iter()
        .filter(|file| !assigned.contains(file))
        .cloned()
        .collect();
    out.sort();
    out.dedup();
    out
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
        assert_eq!(
            active(&lists).map(|entry| entry.name.as_str()),
            Some("feature")
        );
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

    #[test]
    fn serialize_roundtrips_through_parse() {
        let mut lists = parse(TEXT);
        lists.push(ChangeList {
            name: "empty".to_string(),
            files: Vec::new(),
            active: true,
        });
        let reparsed = parse(&serialize(&lists));
        assert_eq!(reparsed, parse(&serialize(&reparsed)));
        assert_eq!(reparsed.len(), 3);
        let empty = reparsed.iter().find(|entry| entry.name == "empty").unwrap();
        assert!(empty.active);
        assert!(empty.files.is_empty());
    }

    #[test]
    fn serialize_sorts_by_name() {
        let lists = vec![
            ChangeList {
                name: "zeta".to_string(),
                files: vec!["Z.kt".to_string()],
                active: false,
            },
            ChangeList {
                name: "alpha".to_string(),
                files: vec!["A.kt".to_string(), "B.kt".to_string()],
                active: true,
            },
        ];
        assert_eq!(serialize(&lists), "[alpha] * A.kt, B.kt\n[zeta] Z.kt\n");
    }

    #[test]
    fn set_active_marks_exactly_one() {
        let lists = parse(TEXT);
        let switched = set_active(&lists, "default");
        assert_eq!(summary(&switched), "2 list(s), 3 file(s), 1 active");
        assert_eq!(
            active(&switched).map(|entry| entry.name.as_str()),
            Some("default")
        );
        // An unknown name clears the marker rather than guessing.
        let cleared = set_active(&lists, "missing");
        assert_eq!(active(&cleared), None);
    }

    #[test]
    fn remove_drops_one_list() {
        let lists = parse(TEXT);
        let left = remove(&lists, "feature");
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].name, "default");
        assert_eq!(remove(&lists, "missing"), lists);
    }

    #[test]
    fn rename_moves_files() {
        let lists = parse(TEXT);
        let renamed = rename(&lists, "feature", "wip");
        assert_eq!(renamed.len(), 2);
        let wip = renamed.iter().find(|entry| entry.name == "wip").unwrap();
        assert_eq!(wip.files, vec!["Other.kt"]);
        // No-ops.
        assert_eq!(rename(&lists, "missing", "wip"), lists);
        assert_eq!(rename(&lists, "feature", "  "), lists);
        assert_eq!(rename(&lists, "feature", "feature"), lists);
    }

    #[test]
    fn rename_merges_into_an_existing_list() {
        let lists = parse("[a] X.kt\n[b] * Y.kt, X.kt\n");
        let merged = rename(&lists, "a", "b");
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].files, vec!["X.kt", "Y.kt"]);
        assert!(merged[0].active);
    }

    #[test]
    fn files_are_unique_and_sorted() {
        let lists = parse("[a] B.kt, A.kt\n[b] A.kt\n");
        assert_eq!(files(&lists), vec!["A.kt", "B.kt"]);
        assert!(files(&[]).is_empty());
    }

    #[test]
    fn unassigned_keeps_only_changed_files_no_list_owns() {
        let lists = parse("[a] Owned.kt\n");
        let changed = vec![
            "New.kt".to_string(),
            "Owned.kt".to_string(),
            "New.kt".to_string(),
        ];
        assert_eq!(unassigned(&lists, &changed), vec!["New.kt"]);
        assert_eq!(unassigned(&[], &changed), vec!["New.kt", "Owned.kt"]);
    }
}
