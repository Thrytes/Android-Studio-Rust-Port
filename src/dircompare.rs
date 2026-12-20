//! Compare two directory listings and classify every file as changed,
//! identical or present on only one side.
//!
//! A listing is the flat text form `path size hash`, one file per line, as
//! produced by walking a directory tree. Matching by path first and by content
//! hash second keeps the result independent of traversal order: a file that was
//! touched but kept its bytes stays identical, while a same-size rewrite is
//! changed. Everything is std only and compiles on its own
//! (`rustc --test src/dircompare.rs`).

use std::collections::{BTreeMap, BTreeSet};

/// One file in a directory listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub hash: String,
}

/// Parse a listing of `path size hash` lines into entries sorted by path.
///
/// The path may contain spaces: size and hash are read from the end of the
/// line, so only the last two fields are fixed. Empty and malformed lines are
/// skipped instead of failing the whole listing, because a directory walk can
/// include anything. Sorting here means two listings of the same tree can be
/// compared as text when debugging.
pub fn parse(text: &str) -> Vec<Entry> {
    let mut entries = Vec::new();
    for line in text.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        // At least one path token, a size and a hash.
        if tokens.len() < 3 {
            continue;
        }
        let Ok(size) = tokens[tokens.len() - 2].parse::<u64>() else {
            continue;
        };
        let path = tokens[..tokens.len() - 2].join(" ");
        let hash = tokens[tokens.len() - 1].to_string();
        entries.push(Entry { path, size, hash });
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    entries
}

/// Classify every path in either listing as `changed`, `identical`,
/// `left-only` or `right-only`, as `(path, kind)` pairs sorted by path.
///
/// A repeated path keeps the last entry of its listing, matching a walk that
/// revisited the file. Two entries with the same hash are identical even when
/// their sizes disagree, because the hash is the content identity.
pub fn compare(left: &[Entry], right: &[Entry]) -> Vec<(String, String)> {
    let mut left_by_path: BTreeMap<&str, &Entry> = BTreeMap::new();
    for entry in left {
        left_by_path.insert(entry.path.as_str(), entry);
    }
    let mut right_by_path: BTreeMap<&str, &Entry> = BTreeMap::new();
    for entry in right {
        right_by_path.insert(entry.path.as_str(), entry);
    }

    // A set union visits each path once and already yields path order.
    let mut paths: BTreeSet<&str> = BTreeSet::new();
    paths.extend(left_by_path.keys().copied());
    paths.extend(right_by_path.keys().copied());

    paths
        .into_iter()
        .map(|path| {
            let kind = match (left_by_path.get(path), right_by_path.get(path)) {
                (Some(a), Some(b)) if same_content(a, b) => "identical",
                (Some(_), Some(_)) => "changed",
                (Some(_), None) => "left-only",
                // The union guarantees at least one side, so this is right-only.
                _ => "right-only",
            };
            (path.to_string(), kind.to_string())
        })
        .collect()
}

/// Tally results into `(changed, identical, left-only, right-only)`.
///
/// Unknown kind strings are ignored so a caller can hand in a hand-built list
/// without every row having to come from [`compare`].
pub fn counts(results: &[(String, String)]) -> (usize, usize, usize, usize) {
    let (mut changed, mut identical, mut left_only, mut right_only) = (0, 0, 0, 0);
    for (_, kind) in results {
        match kind.as_str() {
            "changed" => changed += 1,
            "identical" => identical += 1,
            "left-only" => left_only += 1,
            "right-only" => right_only += 1,
            _ => {}
        }
    }
    (changed, identical, left_only, right_only)
}

/// One-line report, for example
/// `4 file(s): 1 changed, 2 identical, 1 only on the left`.
///
/// Zero categories are left out so the line stays short when only one kind of
/// difference exists; an empty result is just `0 file(s)`.
pub fn summary(results: &[(String, String)]) -> String {
    let (changed, identical, left_only, right_only) = counts(results);
    let mut parts = Vec::new();
    if changed > 0 {
        parts.push(format!("{changed} changed"));
    }
    if identical > 0 {
        parts.push(format!("{identical} identical"));
    }
    if left_only > 0 {
        parts.push(format!("{left_only} only on the left"));
    }
    if right_only > 0 {
        parts.push(format!("{right_only} only on the right"));
    }
    let head = format!("{} file(s)", results.len());
    if parts.is_empty() {
        head
    } else {
        format!("{head}: {}", parts.join(", "))
    }
}

/// Whether two entries hold the same file bytes.
///
/// The hash is the content identity; size is only a cheap pre-check for the
/// tool that produced the listing. Paths are deliberately ignored: a renamed
/// file with unchanged content is still the same content.
pub fn same_content(a: &Entry, b: &Entry) -> bool {
    a.hash == b.hash
}

/// State of the directory compare window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    pub left: Vec<Entry>,
    pub right: Vec<Entry>,
    pub results: Vec<(String, String)>,
    /// Kind filter for the list: one of the four kinds or None for all.
    pub filter: Option<String>,
}

impl Session {
    /// Compare two listings and keep every row.
    pub fn new(left_text: &str, right_text: &str) -> Session {
        let mut session = Session {
            left: parse(left_text),
            right: parse(right_text),
            ..Session::default()
        };
        session.refresh();
        session
    }

    /// Recompute the rows after a listing changed.
    pub fn refresh(&mut self) {
        self.results = compare(&self.left, &self.right);
    }

    /// Restrict the list to one kind; an unknown kind shows everything.
    pub fn set_filter(&mut self, kind: Option<&str>) {
        self.filter = match kind {
            Some(kind)
                if ["changed", "identical", "left-only", "right-only"].contains(&kind) =>
            {
                Some(kind.to_string())
            }
            _ => None,
        };
    }

    /// Rows to show, in path order, after the filter.
    pub fn visible(&self) -> Vec<(String, String)> {
        match &self.filter {
            Some(kind) => self
                .results
                .iter()
                .filter(|(_, row_kind)| row_kind == kind)
                .cloned()
                .collect(),
            None => self.results.clone(),
        }
    }

    /// One-line report of the whole comparison.
    pub fn summary(&self) -> String {
        summary(&self.results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, size: u64, hash: &str) -> Entry {
        Entry {
            path: path.to_string(),
            size,
            hash: hash.to_string(),
        }
    }

    #[test]
    fn parses_entries_sorted_by_path() {
        let entries = parse("b.txt 20 bbbb\na.txt 10 aaaa\n");
        assert_eq!(
            entries,
            vec![entry("a.txt", 10, "aaaa"), entry("b.txt", 20, "bbbb")]
        );
    }

    #[test]
    fn parses_paths_with_spaces_and_skips_malformed_lines() {
        let entries = parse("res/drawable/a b.png 12 deadbeef\nnot a line\nc.txt nope cc\n");
        assert_eq!(entries, vec![entry("res/drawable/a b.png", 12, "deadbeef")]);
    }

    #[test]
    fn compares_all_four_kinds() {
        let left = vec![
            entry("a.txt", 1, "same"),
            entry("b.txt", 2, "old"),
            entry("d.txt", 4, "dddd"),
        ];
        let right = vec![
            entry("a.txt", 1, "same"),
            entry("b.txt", 2, "new"),
            entry("c.txt", 3, "cccc"),
        ];
        assert_eq!(
            compare(&left, &right),
            vec![
                ("a.txt".to_string(), "identical".to_string()),
                ("b.txt".to_string(), "changed".to_string()),
                ("c.txt".to_string(), "right-only".to_string()),
                ("d.txt".to_string(), "left-only".to_string()),
            ]
        );
    }

    #[test]
    fn same_size_different_hash_is_changed() {
        let left = vec![entry("a.txt", 10, "before")];
        let right = vec![entry("a.txt", 10, "after")];
        assert_eq!(
            compare(&left, &right),
            vec![("a.txt".to_string(), "changed".to_string())]
        );
    }

    #[test]
    fn counts_tallies_each_kind() {
        let results = vec![
            ("a".to_string(), "changed".to_string()),
            ("b".to_string(), "identical".to_string()),
            ("c".to_string(), "identical".to_string()),
            ("d".to_string(), "left-only".to_string()),
            ("e".to_string(), "right-only".to_string()),
        ];
        assert_eq!(counts(&results), (1, 2, 1, 1));
    }

    #[test]
    fn summarizes_the_example_line() {
        let results = vec![
            ("a".to_string(), "changed".to_string()),
            ("b".to_string(), "identical".to_string()),
            ("c".to_string(), "identical".to_string()),
            ("d".to_string(), "left-only".to_string()),
        ];
        assert_eq!(
            summary(&results),
            "4 file(s): 1 changed, 2 identical, 1 only on the left"
        );
    }

    #[test]
    fn same_content_compares_hashes_only() {
        assert!(same_content(&entry("a", 1, "hash"), &entry("b", 2, "hash")));
        assert!(!same_content(&entry("a", 1, "one"), &entry("a", 1, "two")));
    }

    #[test]
    fn handles_empty_inputs() {
        assert!(parse("").is_empty());
        assert!(compare(&[], &[]).is_empty());
        assert_eq!(counts(&[]), (0, 0, 0, 0));
        assert_eq!(summary(&[]), "0 file(s)");
    }

    #[test]
    fn session_compares_on_start() {
        let session = Session::new("a.txt 1 same\nb.txt 2 old\n", "a.txt 1 same\nb.txt 2 new\n");
        assert_eq!(session.results.len(), 2);
        assert_eq!(session.summary(), "2 file(s): 1 changed, 1 identical");
    }

    #[test]
    fn session_filters_the_visible_rows() {
        let mut session = Session::new(
            "a.txt 1 same\nb.txt 2 old\n",
            "a.txt 1 same\nb.txt 2 new\nc.txt 3 new\n",
        );
        session.set_filter(Some("changed"));
        assert_eq!(
            session.visible(),
            vec![("b.txt".to_string(), "changed".to_string())]
        );
        session.set_filter(Some("right-only"));
        assert_eq!(session.visible().len(), 1);
    }

    #[test]
    fn session_unknown_filter_shows_everything() {
        let mut session = Session::new("a.txt 1 same\n", "a.txt 1 same\n");
        session.set_filter(Some("bogus"));
        assert_eq!(session.filter, None);
        assert_eq!(session.visible().len(), 1);
        session.set_filter(Some("identical"));
        session.set_filter(None);
        assert_eq!(session.filter, None);
    }

    #[test]
    fn session_refresh_after_a_new_listing() {
        let mut session = Session::new("a.txt 1 one\n", "a.txt 1 one\n");
        assert_eq!(session.summary(), "1 file(s): 1 identical");
        session.right = parse("a.txt 1 two\n");
        session.refresh();
        assert_eq!(session.summary(), "1 file(s): 1 changed");
    }
}
