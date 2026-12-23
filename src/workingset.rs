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

use std::fs;
use std::path::{Path, PathBuf};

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

/// The working sets of one workspace, plus whatever could not be reopened.
///
/// One `.ws` file per set, each in the format [`serialize`] writes. Loading a
/// directory is the "restart" path: the views a user built before closing the
/// app come back from disk with their entries intact. A file that cannot be
/// read or validated is reported in [`errors`](Self::errors) instead of being
/// dropped silently, so the tree can explain what is missing.
#[derive(Debug, Default)]
pub struct WorkingSetStore {
    sets: Vec<WorkingSet>,
    errors: Vec<String>,
}

impl WorkingSetStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// The views, in file-name order after a load and insertion order after
    /// [`create`](Self::create).
    pub fn sets(&self) -> &[WorkingSet] {
        &self.sets
    }

    /// One message per file that could not be reopened.
    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    pub fn open(&self, name: &str) -> Option<&WorkingSet> {
        self.sets.iter().find(|set| set.name == name)
    }

    /// Load every `.ws` file in `dir`.
    ///
    /// A missing directory is an empty store: the first run has nothing to
    /// restore. Files are read in sorted order so the result does not depend on
    /// directory enumeration. Two files with the same view name keep the first
    /// one and report the second as an error, because the tree addresses views
    /// by name.
    pub fn load(dir: &Path) -> Self {
        let mut store = Self::default();
        let Ok(entries) = fs::read_dir(dir) else {
            return store;
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| is_working_set_file(path))
            .collect();
        paths.sort();
        for path in paths {
            let reopened = fs::read_to_string(&path)
                .map_err(|error| error.to_string())
                .and_then(|text| reopen(&text));
            match reopened {
                Ok(set) => {
                    if store.open(&set.name).is_some() {
                        store.errors.push(format!(
                            "{}: duplicate working set \"{}\"",
                            path.display(),
                            set.name
                        ));
                    } else {
                        store.sets.push(set);
                    }
                }
                Err(error) => store.errors.push(format!("{}: {error}", path.display())),
            }
        }
        store
    }

    /// Write every view as a `.ws` file, creating `dir` when needed.
    ///
    /// File names come from the view name and are made unique within the call,
    /// so two views that sanitize to the same stem both survive a restart.
    /// Existing files are overwritten; files for views that were removed are
    /// left alone (this function never deletes).
    pub fn save(&self, dir: &Path) -> Result<Vec<PathBuf>, String> {
        fs::create_dir_all(dir)
            .map_err(|error| format!("Could not create {}: {error}", dir.display()))?;
        let mut used = std::collections::HashSet::new();
        let mut written = Vec::with_capacity(self.sets.len());
        for set in &self.sets {
            let stem = file_stem(&set.name);
            let mut file = format!("{stem}.ws");
            let mut index = 2;
            while !used.insert(file.clone()) {
                file = format!("{stem}-{index}.ws");
                index += 1;
            }
            let path = dir.join(&file);
            fs::write(&path, serialize(set))
                .map_err(|error| format!("Could not write {}: {error}", path.display()))?;
            written.push(path);
        }
        Ok(written)
    }

    /// Add a view. Names are unique, and a view needs a name and one entry.
    pub fn create(&mut self, name: &str, entries: &[&str]) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Enter a working set name.".into());
        }
        if self.open(name).is_some() {
            return Err(format!("A working set named \"{name}\" already exists."));
        }
        let mut entries: Vec<String> = entries
            .iter()
            .map(|entry| entry.trim())
            .filter(|entry| !entry.is_empty())
            .map(|entry| entry.to_string())
            .collect();
        entries.sort();
        entries.dedup();
        if entries.is_empty() {
            return Err("Add at least one package or file to the working set.".into());
        }
        self.sets.push(WorkingSet {
            name: name.to_string(),
            entries,
        });
        Ok(())
    }

    /// Add an entry to the named view, keeping the set invariants.
    pub fn add_entry(&mut self, name: &str, path: &str) -> Result<(), String> {
        let index = self.index_of(name)?;
        self.sets[index] = add(&self.sets[index], path);
        Ok(())
    }

    /// Remove an entry from the named view. The view itself stays, even when
    /// it becomes empty; [`save`](Self::save) will not resurrect it because the
    /// empty view no longer passes [`reopen`].
    pub fn remove_entry(&mut self, name: &str, path: &str) -> Result<(), String> {
        let index = self.index_of(name)?;
        self.sets[index] = remove(&self.sets[index], path);
        Ok(())
    }

    /// Drop a view. Its file is not deleted by [`save`](Self::save).
    pub fn remove_set(&mut self, name: &str) -> Option<WorkingSet> {
        let index = self.sets.iter().position(|set| set.name == name)?;
        Some(self.sets.remove(index))
    }

    fn index_of(&self, name: &str) -> Result<usize, String> {
        self.sets
            .iter()
            .position(|set| set.name == name)
            .ok_or_else(|| format!("Working set \"{name}\" does not exist."))
    }
}

fn is_working_set_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| extension.eq_ignore_ascii_case("ws"))
            .unwrap_or(false)
}

/// `UI and data` -> `UI-and-data`: readable, and safe on every platform.
fn file_stem(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut last_dash = false;
    for character in name.chars() {
        if character.is_ascii_alphanumeric() || character == '_' {
            out.push(character);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "working-set".to_string()
    } else {
        trimmed.to_string()
    }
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

    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rstudio-workingset-{}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst),
            name
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn two_unrelated_packages_survive_a_restart() {
        let dir = scratch("restart");
        let mut store = WorkingSetStore::new();
        store
            .create("UI and data", &["com.example.app.ui", "com.example.data"])
            .unwrap();
        store.save(&dir).unwrap();

        // A new process would build a new store from the same directory.
        let reopened = WorkingSetStore::load(&dir);
        assert!(reopened.errors().is_empty(), "{:?}", reopened.errors());
        assert_eq!(reopened.sets().len(), 1);
        let view = reopened.open("UI and data").unwrap();
        assert_eq!(
            view.entries,
            vec![
                "com.example.app.ui".to_string(),
                "com.example.data".to_string()
            ]
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_reports_a_broken_file_instead_of_dropping_it() {
        let dir = scratch("broken");
        fs::write(dir.join("a-good.ws"), "name = good\nentry = com.a\n").unwrap();
        fs::write(dir.join("b-bad.ws"), "entry = com.b\n").unwrap();
        let store = WorkingSetStore::load(&dir);
        assert_eq!(store.sets().len(), 1);
        assert_eq!(store.sets()[0].name, "good");
        assert_eq!(store.errors().len(), 1);
        assert!(
            store.errors()[0].contains("b-bad.ws"),
            "{:?}",
            store.errors()[0]
        );
        assert!(
            store.errors()[0].contains("no name"),
            "{:?}",
            store.errors()[0]
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_reports_a_duplicate_view_name() {
        let dir = scratch("duplicate");
        fs::write(dir.join("a.ws"), "name = v\nentry = com.a\n").unwrap();
        fs::write(dir.join("b.ws"), "name = v\nentry = com.b\n").unwrap();
        let store = WorkingSetStore::load(&dir);
        assert_eq!(store.sets().len(), 1);
        assert_eq!(store.errors().len(), 1);
        assert!(
            store.errors()[0].contains("duplicate"),
            "{:?}",
            store.errors()[0]
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn create_refuses_empty_names_empty_views_and_repeats() {
        let mut store = WorkingSetStore::new();
        assert!(store.create("", &["com.a"]).is_err());
        assert!(store.create("v", &[]).is_err());
        assert!(store.create("v", &["  "]).is_err());
        store.create("v", &["com.b", "com.a", "com.b"]).unwrap();
        assert_eq!(store.open("v").unwrap().entries, vec!["com.a", "com.b"]);
        assert!(store.create(" v ", &["com.c"]).is_err());
    }

    #[test]
    fn add_and_remove_entry_update_the_named_view() {
        let mut store = WorkingSetStore::new();
        store.create("v", &["com.a"]).unwrap();
        store.add_entry("v", "com.b").unwrap();
        store.add_entry("v", "com.a").unwrap();
        assert_eq!(store.open("v").unwrap().entries, vec!["com.a", "com.b"]);
        store.remove_entry("v", "com.a").unwrap();
        assert_eq!(store.open("v").unwrap().entries, vec!["com.b"]);
        assert!(store.add_entry("missing", "com.a").is_err());
    }

    #[test]
    fn save_keeps_views_with_colliding_file_stems() {
        let dir = scratch("stems");
        let mut store = WorkingSetStore::new();
        store.create("a b", &["com.a"]).unwrap();
        store.create("a-b", &["com.b"]).unwrap();
        let written = store.save(&dir).unwrap();
        assert_eq!(written.len(), 2);
        assert_ne!(written[0], written[1]);
        let reopened = WorkingSetStore::load(&dir);
        assert!(reopened.errors().is_empty(), "{:?}", reopened.errors());
        assert_eq!(reopened.sets().len(), 2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_stem_is_readable_and_never_empty() {
        assert_eq!(file_stem("UI and data"), "UI-and-data");
        assert_eq!(file_stem("my_view"), "my_view");
        assert_eq!(file_stem("  ?!  "), "working-set");
    }
}
