//! Working sets for the project tree.
//!
//! A working set is a named view over project entries: a few packages or files
//! pulled from unrelated parts of the tree so they can be seen together. Views
//! are persisted as one `name = ...` line plus repeated `entry = ...` lines, so
//! reopening a view after a restart is just parse plus validation.
//!
//! Entries are a set, not a list: parsing, adding and serializing all keep them
//! deduped and sorted. That makes the saved file stable and the tree order
//! predictable no matter how the view was built.

/// One named view over a set of project entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingSet {
    pub name: String,
    pub entries: Vec<String>,
}

/// Parse a working set from `name = ...` and `entry = ...` lines.
///
/// Blank lines and `#` comments are skipped. A later `name` line wins because
/// key/value files are read top to bottom and the last value is the current
/// one. Entries are deduped and sorted so the in-memory set already matches
/// what [`serialize`] writes back.
pub fn parse(text: &str) -> WorkingSet {
    let mut name = String::new();
    let mut entries = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // A line without `=` is not a key/value pair; ignore it rather than
        // guessing that the whole line is an entry.
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "name" => name = value.to_string(),
            "entry" if !value.is_empty() => entries.push(value.to_string()),
            // Unknown keys are ignored so a newer file format still opens.
            _ => {}
        }
    }
    entries.sort();
    entries.dedup();
    WorkingSet { name, entries }
}

/// Copy of `set` with `path` added.
///
/// Adding a path that is already in the view changes nothing: an entry is a
/// set member, not a count.
pub fn add(set: &WorkingSet, path: &str) -> WorkingSet {
    let mut result = set.clone();
    let path = path.trim();
    if !path.is_empty() && !result.entries.iter().any(|entry| entry == path) {
        result.entries.push(path.to_string());
        // Restore the sorted invariant immediately so callers never observe
        // insertion order.
        result.entries.sort();
    }
    result
}

/// Copy of `set` without `path`.
pub fn remove(set: &WorkingSet, path: &str) -> WorkingSet {
    let mut result = set.clone();
    result.entries.retain(|entry| entry != path);
    result
}

/// Write `set` back in the format [`parse`] reads.
///
/// Entries are sorted and a trailing newline is always written, so the file is
/// line oriented and a round trip through [`parse`] returns the same set.
pub fn serialize(set: &WorkingSet) -> String {
    let mut out = format!("name = {}\n", set.name);
    let mut entries: Vec<&String> = set.entries.iter().collect();
    entries.sort();
    for entry in entries {
        out.push_str(&format!("entry = {entry}\n"));
    }
    out
}

/// Parse `text` and check that the view is still usable.
///
/// A view with no name cannot be shown in the tree, and a view with no entries
/// has nothing to show, so both are errors instead of an empty view.
pub fn reopen(text: &str) -> Result<WorkingSet, String> {
    let set = parse(text);
    if set.name.is_empty() {
        return Err("working set has no name".to_string());
    }
    if set.entries.is_empty() {
        return Err("working set has no entries".to_string());
    }
    Ok(set)
}

/// Entries under the package `prefix`, in sorted order.
///
/// The match respects a package/path boundary: `com.a` selects `com.a` and
/// `com.a.b` but not `com.ab`. A prefix that already ends in `.` or `/` is used
/// as written.
pub fn subset<'a>(set: &'a WorkingSet, prefix: &str) -> Vec<&'a String> {
    set.entries
        .iter()
        .filter(|entry| under(entry, prefix))
        .collect()
}

/// Whether `entry` is `prefix` itself or lives below it.
fn under(entry: &str, prefix: &str) -> bool {
    if !entry.starts_with(prefix) {
        return false;
    }
    // Exact match, or the caller already supplied the separator.
    if entry.len() == prefix.len() || prefix.ends_with('.') || prefix.ends_with('/') {
        return true;
    }
    // `prefix` is a valid prefix of `entry`, so the byte at its length is a
    // character boundary and tells us whether a package/path segment follows.
    matches!(entry.as_bytes()[prefix.len()], b'.' | b'/')
}

/// One-line status for the view header.
pub fn summary(set: &WorkingSet) -> String {
    format!("{}: {} entr(ies)", set.name, set.entries.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(name: &str, entries: &[&str]) -> WorkingSet {
        WorkingSet {
            name: name.to_string(),
            entries: entries.iter().map(|entry| entry.to_string()).collect(),
        }
    }

    #[test]
    fn parse_reads_name_and_two_entries() {
        let parsed = parse("name = my view\nentry = com.a\nentry = com.b\n");
        assert_eq!(parsed, set("my view", &["com.a", "com.b"]));
    }

    #[test]
    fn parse_dedupes_and_sorts_entries() {
        let parsed = parse("entry = b\nname = v\nentry = a\nentry = b\n");
        assert_eq!(parsed.entries, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn add_appends_new_entry() {
        let added = add(&set("v", &["a"]), "b");
        assert_eq!(added.entries, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn add_duplicate_keeps_one_entry() {
        let added = add(&set("v", &["a", "b"]), "a");
        assert_eq!(added.entries, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn remove_drops_the_entry() {
        let removed = remove(&set("v", &["a", "b"]), "a");
        assert_eq!(removed.entries, vec!["b".to_string()]);
    }

    #[test]
    fn serialize_sorts_entries_and_ends_with_newline() {
        let text = serialize(&set("v", &["b", "a"]));
        assert_eq!(text, "name = v\nentry = a\nentry = b\n");
    }

    #[test]
    fn serialize_roundtrips_through_parse() {
        let original = set("my view", &["com.a", "com.b"]);
        assert_eq!(parse(&serialize(&original)), original);
    }

    #[test]
    fn reopen_accepts_a_saved_view() {
        let reopened = reopen("name = my view\nentry = com.a\n");
        assert_eq!(reopened, Ok(set("my view", &["com.a"])));
    }

    #[test]
    fn reopen_rejects_missing_name() {
        assert!(reopen("entry = com.a\n").is_err());
    }

    #[test]
    fn reopen_rejects_empty_view() {
        assert!(reopen("name = my view\n").is_err());
    }

    #[test]
    fn subset_selects_entries_under_a_prefix() {
        let view = set("v", &["com.a", "com.a.b", "com.ab", "org.c"]);
        let under: Vec<String> = subset(&view, "com.a").into_iter().cloned().collect();
        assert_eq!(under, vec!["com.a".to_string(), "com.a.b".to_string()]);
    }

    #[test]
    fn summary_counts_entries() {
        assert_eq!(
            summary(&set("my view", &["a", "b", "c"])),
            "my view: 3 entr(ies)"
        );
    }

    #[test]
    fn empty_text_is_an_empty_set() {
        assert_eq!(parse(""), set("", &[]));
        assert!(reopen("").is_err());
    }
}
