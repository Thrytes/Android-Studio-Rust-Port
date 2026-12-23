//! Compare one file between two revisions.
//!
//! Revision snapshots arrive as a flat text stream:
//!
//! ```text
//! === rev: abc123 path: Main.kt ===
//! fun main() {}
//! === rev: def456 path: Main.kt ===
//! fun main() { println("hi") }
//! ```
//!
//! Parsing is line-oriented, and comparison reports a minimal line diff for a
//! single path/revision pair.

/// One file snapshot captured at a revision.
#[derive(Debug, Clone)]
pub struct RevisionFile {
    pub revision: String,
    pub path: String,
    pub text: String,
}

/// Parse revision blocks from `text`.
pub fn parse(text: &str) -> Vec<RevisionFile> {
    let mut files = Vec::new();
    let mut current: Option<(RevisionFile, Vec<String>)> = None;

    for raw in text.lines() {
        // Why: accept CRLF input without leaking '\r' into headers or content.
        let line = raw.strip_suffix('\r').unwrap_or(raw);

        if let Some((revision, path)) = parse_header(line) {
            // A header starts a new block, so flush the previous one first.
            if let Some((mut file, lines)) = current.take() {
                file.text = lines.join("\n");
                files.push(file);
            }
            current = Some((
                RevisionFile {
                    revision,
                    path,
                    text: String::new(),
                },
                Vec::new(),
            ));
        } else if let Some((_, lines)) = current.as_mut() {
            lines.push(line.to_string());
        }
    }

    if let Some((mut file, lines)) = current.take() {
        file.text = lines.join("\n");
        files.push(file);
    }

    files
}

/// Compare `path` between revisions `from` and `to`.
///
/// Returns `None` when either revision does not contain that path.
pub fn compare(files: &[RevisionFile], path: &str, from: &str, to: &str) -> Option<Vec<String>> {
    let old = find_file(files, path, from)?;
    let new = find_file(files, path, to)?;
    Some(line_diff(&old.text, &new.text))
}

/// Sorted unique revision names.
pub fn revisions(files: &[RevisionFile]) -> Vec<String> {
    let mut revisions: Vec<String> = files.iter().map(|file| file.revision.clone()).collect();
    revisions.sort();
    revisions.dedup();
    revisions
}

/// Sorted paths present in `revision`.
pub fn files_in(files: &[RevisionFile], revision: &str) -> Vec<String> {
    let mut paths: Vec<String> = files
        .iter()
        .filter(|file| file.revision == revision)
        .map(|file| file.path.clone())
        .collect();
    paths.sort();
    paths
}

/// Minimal LCS line diff: removed lines are `- old`, added lines are `+ new`.
pub fn line_diff(a: &str, b: &str) -> Vec<String> {
    let old: Vec<&str> = a.lines().collect();
    let new: Vec<&str> = b.lines().collect();
    let n = old.len();
    let m = new.len();

    // lcs[i][j] is the LCS length of old[i..] and new[j..]. Suffix lengths let
    // us walk forward and emit the diff in reading order.
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if old[i] == new[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }

    let mut diff = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if old[i] == new[j] {
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            // Why: on ties prefer removals so a replaced line reads
            // "- old" before "+ new".
            diff.push(format!("- {}", old[i]));
            i += 1;
        } else {
            diff.push(format!("+ {}", new[j]));
            j += 1;
        }
    }
    while i < n {
        diff.push(format!("- {}", old[i]));
        i += 1;
    }
    while j < m {
        diff.push(format!("+ {}", new[j]));
        j += 1;
    }
    diff
}

/// Count added and removed lines, e.g. `+2 -1`.
pub fn summary(diff: &[String]) -> String {
    let added = diff.iter().filter(|line| line.starts_with('+')).count();
    let removed = diff.iter().filter(|line| line.starts_with('-')).count();
    format!("+{} -{}", added, removed)
}

/// Sorted paths that differ between `from` and `to`.
///
/// A path present in only one of the revisions counts as changed (it was
/// added or removed), so this is the file list the revision-compare picker
/// should show, not just the edited ones.
pub fn changed_paths(files: &[RevisionFile], from: &str, to: &str) -> Vec<String> {
    let mut paths: Vec<String> = files
        .iter()
        .filter(|file| file.revision == from || file.revision == to)
        .map(|file| file.path.clone())
        .collect();
    paths.sort();
    paths.dedup();
    paths.retain(|path| match compare(files, path, from, to) {
        Some(diff) => !diff.is_empty(),
        None => true,
    });
    paths
}

/// Header plus line diff for one file between two revisions.
///
/// `Main.kt abc123 -> def456 (+1 -1):` then the `-`/`+` lines. `None` when the
/// path is absent from either revision, like [`compare`].
pub fn compare_report(files: &[RevisionFile], path: &str, from: &str, to: &str) -> Option<String> {
    let diff = compare(files, path, from, to)?;
    Some(format!(
        "{path} {from} -> {to} ({}):\n{}",
        summary(&diff),
        diff.join("\n")
    ))
}

/// Extract revision and path from `=== rev: ... path: ... ===`.
fn parse_header(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix("=== rev: ")?;
    let rest = rest.strip_suffix(" ===")?;
    let (revision, path) = rest.split_once(" path: ")?;
    if revision.is_empty() || path.is_empty() {
        return None;
    }
    Some((revision.to_string(), path.to_string()))
}

/// First snapshot for a path/revision pair.
fn find_file<'a>(
    files: &'a [RevisionFile],
    path: &str,
    revision: &str,
) -> Option<&'a RevisionFile> {
    files
        .iter()
        .find(|file| file.path == path && file.revision == revision)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"=== rev: abc123 path: Main.kt ===
fun main() {
    println("hi")
}
=== rev: def456 path: Main.kt ===
fun main() {
    println("bye")
}
=== rev: abc123 path: Util.kt ===
fun util() = 1
"#;

    #[test]
    fn parses_two_revisions() {
        let files = parse(SAMPLE);
        assert_eq!(files.len(), 3);
        assert_eq!(files[0].revision, "abc123");
        assert_eq!(files[0].path, "Main.kt");
        assert_eq!(files[0].text, "fun main() {\n    println(\"hi\")\n}");
        assert_eq!(files[1].revision, "def456");
        assert_eq!(files[2].path, "Util.kt");
    }

    #[test]
    fn parses_empty_text() {
        assert!(parse("").is_empty());
    }

    #[test]
    fn compares_identical_revision_to_empty_diff() {
        let files = parse(SAMPLE);
        assert_eq!(
            compare(&files, "Main.kt", "abc123", "abc123"),
            Some(Vec::new())
        );
    }

    #[test]
    fn compares_changed_lines() {
        let files = parse(SAMPLE);
        let diff = compare(&files, "Main.kt", "abc123", "def456").expect("both revisions exist");
        assert_eq!(
            diff,
            vec![
                "-     println(\"hi\")".to_string(),
                "+     println(\"bye\")".to_string(),
            ]
        );
    }

    #[test]
    fn compare_missing_revision_is_none() {
        let files = parse(SAMPLE);
        assert_eq!(compare(&files, "Main.kt", "abc123", "missing"), None);
        assert_eq!(compare(&files, "Missing.kt", "abc123", "def456"), None);
    }

    #[test]
    fn revisions_are_sorted_unique() {
        let files = parse(SAMPLE);
        assert_eq!(
            revisions(&files),
            vec!["abc123".to_string(), "def456".to_string()]
        );
    }

    #[test]
    fn files_in_revision_are_sorted() {
        let files = parse(SAMPLE);
        assert_eq!(
            files_in(&files, "abc123"),
            vec!["Main.kt".to_string(), "Util.kt".to_string()]
        );
        assert_eq!(files_in(&files, "def456"), vec!["Main.kt".to_string()]);
        assert!(files_in(&files, "missing").is_empty());
    }

    #[test]
    fn line_diff_adds_and_removes() {
        assert_eq!(line_diff("a\nb", "a\nb\nc"), vec!["+ c".to_string()]);
        assert_eq!(line_diff("a\nb\nc", "a\nc"), vec!["- b".to_string()]);
        assert_eq!(line_diff("", "x"), vec!["+ x".to_string()]);
        assert_eq!(line_diff("x", ""), vec!["- x".to_string()]);
        assert!(line_diff("same", "same").is_empty());
    }

    #[test]
    fn summary_counts_changes() {
        assert_eq!(
            summary(&[
                "- old".to_string(),
                "+ new".to_string(),
                "- another".to_string(),
            ]),
            "+1 -2"
        );
        assert_eq!(summary(&[]), "+0 -0");
    }

    #[test]
    fn changed_paths_lists_edits_adds_and_removals() {
        let files = parse(SAMPLE);
        // Main.kt was edited; Util.kt exists only in abc123.
        assert_eq!(
            changed_paths(&files, "abc123", "def456"),
            vec!["Main.kt".to_string(), "Util.kt".to_string()]
        );
        // The same pair reversed sees the same two paths.
        assert_eq!(
            changed_paths(&files, "def456", "abc123"),
            vec!["Main.kt".to_string(), "Util.kt".to_string()]
        );
        // Identical revisions have nothing to show.
        assert!(changed_paths(&files, "abc123", "abc123").is_empty());
    }

    #[test]
    fn compare_report_headers_then_diff() {
        let files = parse(SAMPLE);
        assert_eq!(
            compare_report(&files, "Main.kt", "abc123", "def456").as_deref(),
            Some(
                "Main.kt abc123 -> def456 (+1 -1):\n\
                 -     println(\"hi\")\n\
                 +     println(\"bye\")"
            )
        );
        assert_eq!(
            compare_report(&files, "Missing.kt", "abc123", "def456"),
            None
        );
        assert_eq!(compare_report(&files, "Main.kt", "abc123", "nope"), None);
    }
}
