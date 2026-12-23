//! Git submodule management for the VCS tool window.
//!
//! `.gitmodules` names each submodule and maps it to a working-tree path:
//!
//! ```text
//! [submodule "libs/core"]
//!     path = libs/core
//!     url = https://example.com/core.git
//! ```
//!
//! `git submodule status` reports the commit present in each working tree,
//! prefixed by the state of the checkout:
//!
//! ```text
//!  abc123 libs/core (heads/main)
//! -def456 libs/old
//! +789abc libs/feature
//! ```
//!
//! A space prefix means the checkout matches the revision recorded in the
//! parent's gitlink, `-` means the submodule was never initialized and `+`
//! means it is checked out at a different revision. The parent is the side
//! that "points" at a revision, so `+` and `-` lines are exactly the cases the
//! tool window has to surface as out of date.

use std::collections::BTreeMap;

/// One submodule: where it lives, the revision the parent records and the
/// revision actually checked out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submodule {
    /// Working-tree path, as written in `.gitmodules`.
    pub path: String,
    /// Revision recorded by the parent's gitlink.
    pub recorded: String,
    /// Revision checked out in the working tree; `None` when not initialized.
    pub checked_out: Option<String>,
}

/// Parse `.gitmodules` into `(path, name)` pairs, sorted by path.
///
/// The name is the `[submodule "..."]` section the path appeared under.
/// Paths outside such a section are ignored, as are blank lines and comments.
pub fn parse_modules(text: &str) -> Vec<(String, String)> {
    let mut modules = Vec::new();
    let mut name: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            // A new section owns the keys that follow it; only submodule
            // sections give those keys a name.
            name = submodule_name(line);
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "path" {
            continue;
        }
        let path = value.trim();
        // A path line with no enclosing [submodule "..."] has nobody to name
        // it, so it cannot become an entry.
        let Some(name) = name.as_deref() else {
            continue;
        };
        if !path.is_empty() {
            modules.push((path.to_string(), name.to_string()));
        }
    }
    modules.sort_by(|a, b| a.0.cmp(&b.0));
    modules
}

/// Name from a `[submodule "name"]` header; `None` for any other section.
fn submodule_name(line: &str) -> Option<String> {
    let rest = line.strip_prefix("[submodule")?;
    // git writes the name quoted; trim the gap before the opening quote.
    let rest = rest.trim().strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Parse `git submodule status` into `(path, checked_out)` pairs, sorted by
/// path.
///
/// `checked_out` is the commit shown on the line, or `None` for a `-` line
/// (submodule not initialized). The `+` marker is not kept: its commit already
/// differs from the recorded revision, which is what [`mismatched`] checks.
pub fn parse_status(text: &str) -> Vec<(String, Option<String>)> {
    let mut entries: Vec<(String, Option<String>)> =
        text.lines().filter_map(parse_status_line).collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries
}

/// One status line: `[ +-U]commit path (annotation)`.
fn parse_status_line(line: &str) -> Option<(String, Option<String>)> {
    // Trim only the end: a leading space is the "clean" marker.
    let line = line.trim_end();
    if line.trim().is_empty() {
        return None;
    }
    let mut chars = line.chars();
    let first = chars.next()?;
    // `U` is an unresolved merge conflict; a checkout exists, so it counts as
    // some revision even though the Option cannot label the conflict.
    let (initialized, rest) = match first {
        ' ' | '+' | 'U' => (true, chars.as_str()),
        '-' => (false, chars.as_str()),
        // Some callers strip the marker column. A commit hash never starts
        // with a marker character, so the whole line is the payload then.
        _ => (true, line),
    };
    let rest = rest.trim_start();
    let split = rest.find(char::is_whitespace)?;
    let commit = &rest[..split];
    if commit.is_empty() {
        return None;
    }
    // The annotation is display-only and a path may contain spaces, so strip
    // the trailing parenthetical instead of splitting on whitespace.
    let path = strip_annotation(rest[split..].trim_start());
    if path.is_empty() {
        return None;
    }
    Some((path.to_string(), initialized.then(|| commit.to_string())))
}

/// Drop a trailing ` (heads/main)` style annotation.
fn strip_annotation(path: &str) -> &str {
    if path.ends_with(')') {
        if let Some(open) = path.rfind(" (") {
            return path[..open].trim_end();
        }
    }
    path
}

/// Combine `(path, recorded)` pairs with status entries into submodules.
///
/// The recorded revision is not in `.gitmodules`: it comes from the parent's
/// gitlink (`git ls-tree HEAD -- <path>`). Status entries are looked up by
/// path; a submodule missing from the status output stays `None`.
pub fn merge(modules: &[(String, String)], status: &[(String, Option<String>)]) -> Vec<Submodule> {
    // Status is looked up once per module; a map keeps the merge linear even
    // for projects with many submodules.
    let status: BTreeMap<&str, Option<&str>> = status
        .iter()
        .map(|(path, commit)| (path.as_str(), commit.as_deref()))
        .collect();
    let mut merged: Vec<Submodule> = modules
        .iter()
        .map(|(path, recorded)| Submodule {
            path: path.clone(),
            recorded: recorded.clone(),
            checked_out: status
                .get(path.as_str())
                .copied()
                .flatten()
                .map(str::to_string),
        })
        .collect();
    merged.sort_by(|a, b| a.path.cmp(&b.path));
    merged
}

/// Paths whose checkout differs from the recorded revision, sorted.
///
/// A submodule that was never initialized counts as out of date too: the
/// working tree has no revision at all, so the parent's pointer is unresolved.
pub fn mismatched(modules: &[Submodule]) -> Vec<String> {
    let mut paths: Vec<String> = modules
        .iter()
        .filter(|module| module.checked_out.as_deref() != Some(module.recorded.as_str()))
        .map(|module| module.path.clone())
        .collect();
    paths.sort();
    paths
}

/// Command that initializes `path` at the revision recorded by the parent.
pub fn init_command(path: &str) -> String {
    format!("git submodule update --init {path}")
}

/// One-line count for the tool window, e.g. `2 submodule(s), 1 out of date`.
pub fn summary(modules: &[Submodule]) -> String {
    format!(
        "{} submodule(s), {} out of date",
        modules.len(),
        mismatched(modules).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    fn statuses(list: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
        list.iter()
            .map(|(path, commit)| (path.to_string(), commit.map(str::to_string)))
            .collect()
    }

    fn submodule(path: &str, recorded: &str, checked_out: Option<&str>) -> Submodule {
        Submodule {
            path: path.to_string(),
            recorded: recorded.to_string(),
            checked_out: checked_out.map(str::to_string),
        }
    }

    const GITMODULES: &str = "\
[submodule \"core\"]
\tpath = libs/core
\turl = https://example.com/core.git
[submodule \"app\"]
\tpath = libs/app
";

    #[test]
    fn parse_modules_keeps_section_name_and_sorts_by_path() {
        // The `[core]` section has a path too, but it is not a submodule.
        let text = format!("{GITMODULES}[core]\n\tpath = not/a/submodule\n");
        assert_eq!(
            parse_modules(&text),
            pairs(&[("libs/app", "app"), ("libs/core", "core")])
        );
    }

    #[test]
    fn parse_status_handles_clean_missing_and_moved() {
        let text = "\
 abc123 libs/core (heads/main)
-def456 libs/old
+789abc libs/feature (heads/feature)
";
        assert_eq!(
            parse_status(text),
            statuses(&[
                ("libs/core", Some("abc123")),
                ("libs/feature", Some("789abc")),
                ("libs/old", None),
            ])
        );
    }

    #[test]
    fn merge_takes_recorded_from_modules_and_checkout_from_status() {
        let modules = pairs(&[
            ("libs/a", "aaa111"),
            ("libs/b", "bbb222"),
            ("libs/c", "ccc333"),
        ]);
        let status = statuses(&[
            ("libs/a", Some("aaa111")),
            ("libs/b", Some("999999")),
            ("libs/c", None),
        ]);
        assert_eq!(
            merge(&modules, &status),
            vec![
                submodule("libs/a", "aaa111", Some("aaa111")),
                submodule("libs/b", "bbb222", Some("999999")),
                submodule("libs/c", "ccc333", None),
            ]
        );
    }

    #[test]
    fn mismatched_lists_other_checkout() {
        let modules = vec![
            submodule("libs/a", "aaa111", Some("aaa111")),
            submodule("libs/b", "bbb222", Some("999999")),
        ];
        assert_eq!(mismatched(&modules), vec!["libs/b".to_string()]);
    }

    #[test]
    fn mismatched_lists_uninitialized() {
        let modules = vec![
            submodule("libs/a", "aaa111", None),
            submodule("libs/b", "bbb222", Some("bbb222")),
        ];
        assert_eq!(mismatched(&modules), vec!["libs/a".to_string()]);
    }

    #[test]
    fn mismatched_empty_when_all_clean() {
        let modules = vec![
            submodule("libs/a", "aaa111", Some("aaa111")),
            submodule("libs/b", "bbb222", Some("bbb222")),
        ];
        assert!(mismatched(&modules).is_empty());
    }

    #[test]
    fn init_command_names_path() {
        assert_eq!(
            init_command("libs/core"),
            "git submodule update --init libs/core"
        );
    }

    #[test]
    fn summary_counts_modules_and_out_of_date() {
        let modules = vec![
            submodule("libs/a", "aaa111", Some("aaa111")),
            submodule("libs/b", "bbb222", Some("999999")),
        ];
        assert_eq!(summary(&modules), "2 submodule(s), 1 out of date");
    }

    #[test]
    fn empty_inputs_produce_empty_outputs() {
        assert!(parse_modules("").is_empty());
        assert!(parse_status("").is_empty());
        assert!(merge(&[], &[]).is_empty());
        assert!(mismatched(&[]).is_empty());
        assert_eq!(summary(&[]), "0 submodule(s), 0 out of date");
    }
}
