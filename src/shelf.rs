//! Shelf and unshelve: save a named change set and restore it later.
//!
//! A shelf is a snapshot of files held aside under a name, like a stash that
//! never touches version control. Each entry is one `(path, text)` pair plus
//! the name and timestamp of the shelf it belongs to.
//!
//! The text form is a header per file block:
//!
//! ```text
//! --- shelf: work at 1720000000 ---
//! src/main.rs
//! fn main() {}
//! ```
//!
//! Repeating the header for every file keeps multi-line content unambiguous:
//! a block always ends where the next header starts, so content may contain
//! blank lines or lines that look like paths. Trailing newlines are not part
//! of the stored text; `parse` returns the content lines joined with `\n`.

/// One file saved in a named shelf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shelved {
    pub name: String,
    pub path: String,
    pub text: String,
    pub created_at: u64,
}

const HEADER_PREFIX: &str = "--- shelf: ";
const HEADER_SUFFIX: &str = " ---";
const DEFAULT_NAME: &str = "default";

/// Capture `files` under `name`, one entry per file, sorted by path.
///
/// An empty name becomes `default` so a shelf always has something to show
/// and can be restored by name later.
pub fn shelf(files: &[(String, String)], name: &str, created_at: u64) -> Vec<Shelved> {
    let name = if name.is_empty() { DEFAULT_NAME } else { name };
    let mut shelved: Vec<Shelved> = files
        .iter()
        .map(|(path, text)| Shelved {
            name: name.to_string(),
            path: path.clone(),
            text: text.clone(),
            created_at,
        })
        .collect();
    // Sorted by path so the same set of files always produces the same shelf
    // regardless of the order the caller collected them in.
    shelved.sort_by(|a, b| a.path.cmp(&b.path));
    shelved
}

/// Restore the shelf called `name` over `current`.
///
/// Shelved files replace current ones with the same path; current files that
/// are not in the shelf stay untouched. The result is sorted by path.
pub fn restore(shelf: &[Shelved], name: &str, current: &[(String, String)]) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = current.to_vec();
    for entry in shelf.iter().filter(|entry| entry.name == name) {
        match files.iter_mut().find(|(path, _)| *path == entry.path) {
            Some((_, text)) => *text = entry.text.clone(),
            None => files.push((entry.path.clone(), entry.text.clone())),
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

/// Remove every entry of the shelf called `name`.
pub fn drop(shelf: &[Shelved], name: &str) -> Vec<Shelved> {
    shelf
        .iter()
        .filter(|entry| entry.name != name)
        .cloned()
        .collect()
}

/// Names of the shelves present, unique and sorted.
pub fn list(shelf: &[Shelved]) -> Vec<String> {
    let mut names: Vec<String> = shelf.iter().map(|entry| entry.name.clone()).collect();
    names.sort();
    names.dedup();
    names
}

/// Parse the text form back into shelves.
///
/// Text before the first header belongs to no shelf and is ignored. A header
/// without a following path line produces no entry.
pub fn parse(text: &str) -> Vec<Shelved> {
    let mut shelved = Vec::new();
    let mut current: Option<(String, u64, String, Vec<String>)> = None;

    for line in text.lines() {
        // Text may come from Windows tools, so drop the CR of CRLF; the saved
        // form is always LF.
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some((name, created_at)) = parse_header(line) {
            flush(&mut shelved, &mut current);
            current = Some((name, created_at, String::new(), Vec::new()));
        } else if let Some((_, _, path, content)) = current.as_mut() {
            if path.is_empty() {
                *path = line.to_string();
            } else {
                content.push(line.to_string());
            }
        }
    }
    flush(&mut shelved, &mut current);
    shelved
}

/// Write shelves back to text, grouped by name and then path.
///
/// This is the inverse of [`parse`]: each entry gets its own header so a
/// block's content can never be mistaken for the start of the next block.
pub fn serialize(shelf: &[Shelved]) -> String {
    let mut entries: Vec<&Shelved> = shelf.iter().collect();
    entries.sort_by(|a, b| a.name.cmp(&b.name).then(a.path.cmp(&b.path)));

    let mut out = String::new();
    for entry in entries {
        out.push_str(&format!(
            "{HEADER_PREFIX}{} at {}{HEADER_SUFFIX}\n",
            entry.name, entry.created_at
        ));
        out.push_str(&entry.path);
        out.push('\n');
        // One newline terminates the block; content that already ends with
        // one is written as is so no empty line is invented.
        if !entry.text.is_empty() {
            out.push_str(&entry.text);
            if !entry.text.ends_with('\n') {
                out.push('\n');
            }
        }
    }
    out
}

/// Human-readable totals: shelf count and file count.
pub fn summary(shelf: &[Shelved]) -> String {
    format!("{} shelf(es), {} file(s)", list(shelf).len(), shelf.len())
}

/// Parse `--- shelf: <name> at <seconds> ---`.
fn parse_header(line: &str) -> Option<(String, u64)> {
    let body = line
        .trim()
        .strip_prefix(HEADER_PREFIX)?
        .strip_suffix(HEADER_SUFFIX)?;
    // Names may themselves contain " at ", so split from the right: the
    // timestamp is always the last field.
    let (name, created_at) = body.rsplit_once(" at ")?;
    let created_at = created_at.trim().parse().ok()?;
    let name = name.trim();
    let name = if name.is_empty() { DEFAULT_NAME } else { name };
    Some((name.to_string(), created_at))
}

/// Close the block in progress, dropping a header that never got a path.
fn flush(
    shelved: &mut Vec<Shelved>,
    current: &mut Option<(String, u64, String, Vec<String>)>,
) {
    let Some((name, created_at, path, content)) = current.take() else {
        return;
    };
    if path.is_empty() {
        return;
    }
    shelved.push(Shelved {
        name,
        path,
        text: content.join("\n"),
        created_at,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(entries: &[(&str, &str)]) -> Vec<(String, String)> {
        entries
            .iter()
            .map(|(path, text)| (path.to_string(), text.to_string()))
            .collect()
    }

    #[test]
    fn shelf_keeps_one_entry_per_file_sorted_by_path() {
        let shelved = shelf(&files(&[("b.rs", "B"), ("a.rs", "A")]), "work", 7);
        assert_eq!(shelved.len(), 2);
        assert_eq!(shelved[0].path, "a.rs");
        assert_eq!(shelved[1].path, "b.rs");
        assert!(shelved
            .iter()
            .all(|entry| entry.name == "work" && entry.created_at == 7));
    }

    #[test]
    fn shelf_without_a_name_uses_default() {
        let shelved = shelf(&files(&[("a.rs", "A")]), "", 1);
        assert_eq!(shelved[0].name, "default");
    }

    #[test]
    fn restore_replaces_matching_paths_and_keeps_the_rest() {
        let saved = shelf(
            &files(&[("a.rs", "shelved a"), ("c.rs", "shelved c")]),
            "work",
            1,
        );
        let current = files(&[("a.rs", "edited a"), ("b.rs", "b")]);
        assert_eq!(
            restore(&saved, "work", &current),
            files(&[
                ("a.rs", "shelved a"),
                ("b.rs", "b"),
                ("c.rs", "shelved c"),
            ])
        );
    }

    #[test]
    fn restore_of_another_shelf_changes_nothing() {
        let saved = shelf(&files(&[("a.rs", "A")]), "work", 1);
        let current = files(&[("a.rs", "edited")]);
        assert_eq!(restore(&saved, "other", &current), current);
    }

    #[test]
    fn drop_removes_only_the_named_shelf() {
        let mut entries = shelf(&files(&[("a.rs", "A")]), "one", 1);
        entries.extend(shelf(&files(&[("b.rs", "B")]), "two", 2));

        let left = drop(&entries, "one");
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].name, "two");
        assert_eq!(left[0].path, "b.rs");
    }

    #[test]
    fn list_returns_unique_names_sorted() {
        let mut entries = shelf(&files(&[("a.rs", "A")]), "zeta", 1);
        entries.extend(shelf(&files(&[("b.rs", "B")]), "alpha", 2));
        entries.extend(shelf(&files(&[("c.rs", "C")]), "zeta", 3));

        assert_eq!(list(&entries), vec!["alpha".to_string(), "zeta".to_string()]);
    }

    #[test]
    fn parse_reads_a_shelf_block() {
        let text = "--- shelf: work at 1720000000 ---\nsrc/main.rs\nfn main() {}\n";
        let parsed = parse(text);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "work");
        assert_eq!(parsed[0].path, "src/main.rs");
        assert_eq!(parsed[0].text, "fn main() {}");
        assert_eq!(parsed[0].created_at, 1_720_000_000);
    }

    #[test]
    fn parse_ignores_text_before_the_first_header() {
        let parsed = parse("stray text\n--- shelf: work at 5 ---\na.rs\nA\n");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].path, "a.rs");
        assert_eq!(parsed[0].text, "A");
    }

    #[test]
    fn serialize_roundtrips_through_parse() {
        let mut entries = shelf(
            &files(&[("b.rs", "two\nlines"), ("a.rs", "one")]),
            "work",
            9,
        );
        entries.extend(shelf(&files(&[("c.rs", "")]), "other", 3));

        let mut expected = entries.clone();
        expected.sort_by(|a, b| a.name.cmp(&b.name).then(a.path.cmp(&b.path)));
        assert_eq!(parse(&serialize(&entries)), expected);
    }

    #[test]
    fn summary_counts_shelves_and_files() {
        let mut entries = shelf(&files(&[("a.rs", "A"), ("b.rs", "B")]), "one", 1);
        entries.extend(shelf(
            &files(&[("c.rs", "C"), ("d.rs", "D"), ("e.rs", "E")]),
            "two",
            2,
        ));

        assert_eq!(summary(&entries), "2 shelf(es), 5 file(s)");
    }

    #[test]
    fn empty_inputs_stay_empty() {
        let empty: Vec<Shelved> = Vec::new();
        assert!(shelf(&[], "work", 1).is_empty());
        assert!(restore(&empty, "work", &[]).is_empty());
        assert!(drop(&empty, "work").is_empty());
        assert!(list(&empty).is_empty());
        assert!(parse("").is_empty());
        assert_eq!(serialize(&empty), "");
        assert_eq!(summary(&empty), "0 shelf(es), 0 file(s)");
    }
}
