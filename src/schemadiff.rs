//! Room schema diff for the Database Inspector (RS-555).
//!
//! Room exports a schema version as a flat list of column and index lines:
//!
//! ```text
//! version = 3
//! users.id INTEGER
//! users.name TEXT
//! INDEX idx_users_name ON users(name)
//! ```
//!
//! [`diff`] keys column lines by their first token (`users.name`) so a changed
//! type is one `~` line instead of a separate removal and addition. Indexes are
//! compared by name in [`index_changes`], which is what makes a changed index
//! visible instead of looking like an unrelated drop and create.
//!
//! The module is std only and never refers to the rest of the crate, so it can
//! be compiled and tested on its own:
//! `rustc --edition 2021 --test src/schemadiff.rs`.

use std::collections::BTreeMap;

/// One exported Room schema version.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Schema {
    /// Version number from the `version = N` header line.
    pub version: u32,
    /// Column and index lines, trimmed and sorted.
    pub lines: Vec<String>,
}

/// Parse an exported schema.
///
/// The header carries the version; every other non-empty, non-comment line is
/// a column or index definition. Lines are sorted so two exports of the same
/// schema compare equal regardless of the order Room wrote them in.
pub fn parse(text: &str) -> Schema {
    let mut schema = Schema::default();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || is_comment(line) {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            if key.trim().eq_ignore_ascii_case("version") {
                // A malformed header is still a header, not a schema line.
                if let Some(version) = value
                    .split_whitespace()
                    .next()
                    .and_then(|token| token.trim_end_matches(';').parse().ok())
                {
                    schema.version = version;
                }
                continue;
            }
        }
        schema.lines.push(line.to_owned());
    }
    schema.lines.sort();
    schema
}

/// Column changes from `a` to `b`.
///
/// Additions use `+`, removals `-`, and a changed type `~ key old -> new`.
/// Index lines are handled by [`index_changes`] instead. The result is sorted
/// with additions first, then removals, then changed definitions.
pub fn diff(a: &Schema, b: &Schema) -> Vec<String> {
    let old = column_entries(a);
    let new = column_entries(b);
    let mut keys: Vec<&str> = old
        .keys()
        .map(String::as_str)
        .chain(new.keys().map(String::as_str))
        .collect();
    keys.sort_unstable();
    keys.dedup();

    let mut changes: Vec<(u8, String)> = Vec::new();
    for key in keys {
        match (old.get(key), new.get(key)) {
            (None, Some((_, line))) => changes.push((0, format!("+ {line}"))),
            (Some((_, line)), None) => changes.push((1, format!("- {line}"))),
            (Some((old_value, _)), Some((new_value, _))) if old_value != new_value => {
                changes.push((2, changed_line(key, old_value, new_value)));
            }
            _ => {}
        }
    }
    // Rank first so the marker order is stable, then the rendered line so
    // repeated runs of the same export always produce the same diff.
    changes.sort_by(|(left_rank, left), (right_rank, right)| {
        left_rank.cmp(right_rank).then_with(|| left.cmp(right))
    });
    changes.into_iter().map(|(_, line)| line).collect()
}

/// Index changes from `a` to `b`, one line per affected index.
///
/// The index name is the identity: a changed `ON` clause or column list is
/// reported as `changed`, not as a removal followed by an addition.
pub fn index_changes(a: &Schema, b: &Schema) -> Vec<String> {
    let old = index_entries(a);
    let new = index_entries(b);
    let mut names: Vec<&str> = old
        .keys()
        .map(String::as_str)
        .chain(new.keys().map(String::as_str))
        .collect();
    names.sort_unstable();
    names.dedup();

    let mut changes = Vec::new();
    for name in names {
        match (old.get(name), new.get(name)) {
            (None, Some(_)) => changes.push(format!("index {name} added")),
            (Some(_), None) => changes.push(format!("index {name} removed")),
            (Some(old_line), Some(new_line)) if old_line != new_line => {
                changes.push(format!("index {name} changed"));
            }
            _ => {}
        }
    }
    changes.sort();
    changes
}

/// Counts of added, removed and changed entries, e.g. `+2 -1 ~1`.
pub fn summary(diff: &[String]) -> String {
    let added = diff.iter().filter(|line| line.starts_with('+')).count();
    let removed = diff.iter().filter(|line| line.starts_with('-')).count();
    let changed = diff.iter().filter(|line| line.starts_with('~')).count();
    format!("+{added} -{removed} ~{changed}")
}

/// Check that `b` is a later schema version than `a`.
///
/// A diff only makes sense in one direction; equal versions have nothing to
/// migrate between and an older target would be a rollback.
pub fn validate(a: &Schema, b: &Schema) -> Result<(), String> {
    if b.version <= a.version {
        return Err(format!(
            "target version {} must be greater than source version {}",
            b.version, a.version
        ));
    }
    Ok(())
}

/// True for the line-comment forms the export and hand-written fixtures use.
fn is_comment(line: &str) -> bool {
    line.starts_with("--") || line.starts_with('#') || line.starts_with("//")
}

/// Split a definition into its identity token and the rest (the type or index
/// target). Whitespace is trimmed so a changed definition formats cleanly.
fn split_definition(line: &str) -> (&str, &str) {
    let line = line.trim();
    match line.find(char::is_whitespace) {
        Some(index) => (&line[..index], line[index..].trim()),
        None => (line, ""),
    }
}

/// Column entries keyed by `table.column`, carrying `(type, original line)`.
fn column_entries(schema: &Schema) -> BTreeMap<String, (String, String)> {
    schema
        .lines
        .iter()
        .filter(|line| !is_index_line(line))
        .map(|line| {
            let (key, value) = split_definition(line);
            (key.to_owned(), (value.to_owned(), line.clone()))
        })
        .collect()
}

/// Index entries keyed by index name, carrying the original definition line.
fn index_entries(schema: &Schema) -> BTreeMap<String, String> {
    schema
        .lines
        .iter()
        .filter_map(|line| index_name(line).map(|name| (name.to_owned(), line.clone())))
        .collect()
}

/// True when the line starts with the `INDEX` keyword.
fn is_index_line(line: &str) -> bool {
    line.split_whitespace()
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case("index"))
}

/// Index name from `INDEX <name> ON ...`.
fn index_name(line: &str) -> Option<&str> {
    let mut words = line.split_whitespace();
    let keyword = words.next()?;
    if !keyword.eq_ignore_ascii_case("index") {
        return None;
    }
    words.next()
}

/// Render one changed column without doubling spaces when a side has no type.
fn changed_line(key: &str, old: &str, new: &str) -> String {
    match (old.is_empty(), new.is_empty()) {
        (true, _) => format!("~ {key} -> {new}"),
        (_, true) => format!("~ {key} {old} ->"),
        _ => format!("~ {key} {old} -> {new}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema(version: u32, lines: &[&str]) -> Schema {
        Schema {
            version,
            lines: lines.iter().map(|line| line.to_string()).collect(),
        }
    }

    #[test]
    fn parses_version_and_sorted_lines_skipping_comments() {
        let parsed = parse(
            "version = 3\n-- exported by Room\n\nusers.name TEXT\n\
             INDEX idx_users_name ON users(name)\nusers.id INTEGER\n",
        );
        assert_eq!(parsed.version, 3);
        assert_eq!(
            parsed.lines,
            vec![
                "INDEX idx_users_name ON users(name)".to_string(),
                "users.id INTEGER".to_string(),
                "users.name TEXT".to_string(),
            ]
        );
    }

    #[test]
    fn diff_reports_added_removed_and_changed_columns() {
        let old = schema(
            1,
            &["users.id INTEGER", "users.name TEXT", "users.old TEXT"],
        );
        let new = schema(
            2,
            &[
                "users.created_at TEXT",
                "users.id INTEGER",
                "users.name VARCHAR",
            ],
        );
        assert_eq!(
            diff(&old, &new),
            vec![
                "+ users.created_at TEXT".to_string(),
                "- users.old TEXT".to_string(),
                "~ users.name TEXT -> VARCHAR".to_string(),
            ]
        );
    }

    #[test]
    fn diff_of_identical_schemas_is_empty() {
        let schema = schema(1, &["users.id INTEGER", "users.name TEXT"]);
        assert!(diff(&schema, &schema).is_empty());
    }

    #[test]
    fn index_changes_reports_changed_added_and_removed() {
        let old = schema(
            1,
            &[
                "INDEX idx_users_name ON users(name)",
                "INDEX idx_old ON users(old)",
            ],
        );
        let new = schema(
            2,
            &[
                "INDEX idx_users_name ON users(display_name)",
                "INDEX idx_new ON users(new)",
            ],
        );
        assert_eq!(
            index_changes(&old, &new),
            vec![
                "index idx_new added".to_string(),
                "index idx_old removed".to_string(),
                "index idx_users_name changed".to_string(),
            ]
        );
    }

    #[test]
    fn summary_counts_each_marker() {
        let changes = vec![
            "+ users.created_at TEXT".to_string(),
            "+ users.email TEXT".to_string(),
            "- users.old TEXT".to_string(),
            "~ users.name TEXT -> VARCHAR".to_string(),
        ];
        assert_eq!(summary(&changes), "+2 -1 ~1");
    }

    #[test]
    fn validate_accepts_a_newer_target() {
        assert_eq!(validate(&schema(1, &[]), &schema(2, &[])), Ok(()));
    }

    #[test]
    fn validate_rejects_same_or_older_target() {
        assert!(validate(&schema(2, &[]), &schema(2, &[])).is_err());
        assert!(validate(&schema(3, &[]), &schema(2, &[])).is_err());
    }

    #[test]
    fn empty_schema_parses_and_compares_clean() {
        let empty = parse("");
        assert_eq!(empty, Schema::default());
        assert!(diff(&empty, &empty).is_empty());
        assert!(index_changes(&empty, &empty).is_empty());
        assert_eq!(summary(&[]), "+0 -0 ~0");
    }
}
