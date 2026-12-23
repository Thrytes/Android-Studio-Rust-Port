//! Batch quick fixes: preview one supported fix across files, apply the
//! approved set, and undo it again.
//!
//! Android Studio lets a quick fix run over a whole search result set. This
//! module keeps that flow headless: [`preview`] shows what each file would lose
//! and gain, [`apply`] rewrites only lines whose trimmed text still matches the
//! approved `before` text, and [`rollback`] restores the originals by path.
//! Refusing a stale fix is deliberate: a line that changed after the preview
//! was approved must not be overwritten. Lines are 1-based.

use std::collections::HashSet;

/// One approved quick fix on a single line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fix {
    pub path: String,
    /// 1-based line number.
    pub line: usize,
    /// Line text expected at `line`, compared after trimming.
    pub before: String,
    /// Full replacement line text.
    pub after: String,
}

/// Check that every fix targets a real line and no line twice.
pub fn validate(fixes: &[Fix]) -> Result<(), String> {
    let mut seen = HashSet::new();
    for fix in fixes {
        if fix.line == 0 {
            return Err(format!("{}:0: line numbers are 1-based", fix.path));
        }
        // Two fixes on one line would race each other, so the set is rejected
        // before anything is applied.
        if !seen.insert((fix.path.as_str(), fix.line)) {
            return Err(format!("{}:{}: duplicate fix", fix.path, fix.line));
        }
    }
    Ok(())
}

/// Human-readable preview, grouped by path in first-seen order.
pub fn preview(fixes: &[Fix]) -> Vec<String> {
    let mut groups: Vec<(&str, Vec<&Fix>)> = Vec::new();
    for fix in fixes {
        // Grouping keeps every change to one file together even when the
        // approved set interleaves paths.
        match groups
            .iter_mut()
            .find(|(path, _)| *path == fix.path.as_str())
        {
            Some((_, group)) => group.push(fix),
            None => groups.push((&fix.path, vec![fix])),
        }
    }
    let mut lines = Vec::new();
    for (path, group) in groups {
        lines.push(format!("{}:", path));
        for fix in group {
            lines.push(format!("  - {}", fix.before));
            lines.push(format!("  + {}", fix.after));
        }
    }
    lines
}

/// Apply `fixes` to `files`, returning the rewritten files in input order.
///
/// A file with no fixes is returned unchanged. A fix only rewrites its line
/// when the trimmed line still equals `before`; otherwise the whole batch is
/// rejected so a partially applied set never reaches the user.
pub fn apply(files: &[(String, String)], fixes: &[Fix]) -> Result<Vec<(String, String)>, String> {
    let mut done = vec![false; fixes.len()];
    let mut out = Vec::with_capacity(files.len());
    for (path, text) in files {
        let targets: Vec<usize> = fixes
            .iter()
            .enumerate()
            .filter(|(_, fix)| &fix.path == path)
            .map(|(index, _)| index)
            .collect();
        if targets.is_empty() {
            out.push((path.clone(), text.clone()));
            continue;
        }
        out.push((
            path.clone(),
            apply_to_text(text, fixes, &targets, &mut done)?,
        ));
    }
    // Anything left over pointed at a missing file or a line past the end.
    if let Some(index) = done.iter().position(|applied| !applied) {
        let fix = &fixes[index];
        return Err(format!(
            "{}:{}: line does not match '{}'",
            fix.path, fix.line, fix.before
        ));
    }
    Ok(out)
}

/// Rewrite one file's matching lines while keeping its line endings.
fn apply_to_text(
    text: &str,
    fixes: &[Fix],
    targets: &[usize],
    done: &mut [bool],
) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    for (index, segment) in text.split_inclusive('\n').enumerate() {
        let line = index + 1;
        let (content, ending) = split_line_ending(segment);
        let mut current = content.to_string();
        for &target in targets {
            let fix = &fixes[target];
            if done[target] || fix.line != line {
                continue;
            }
            if current.trim() != fix.before.as_str() {
                return Err(format!(
                    "{}:{}: expected '{}' but found '{}'",
                    fix.path,
                    fix.line,
                    fix.before,
                    current.trim()
                ));
            }
            current = fix.after.clone();
            done[target] = true;
        }
        out.push_str(&current);
        out.push_str(ending);
    }
    Ok(out)
}

/// Split a `split_inclusive('\n')` segment into content and terminator.
fn split_line_ending(segment: &str) -> (&str, &str) {
    let ending = if segment.ends_with("\r\n") {
        "\r\n"
    } else if segment.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    (&segment[..segment.len() - ending.len()], ending)
}

/// Restore the original text for every applied path, in applied order.
///
/// A path missing from `originals` keeps its applied text rather than
/// disappearing from the result.
pub fn rollback(
    applied: &[(String, String)],
    originals: &[(String, String)],
) -> Vec<(String, String)> {
    applied
        .iter()
        .map(
            |(path, text)| match originals.iter().find(|(original, _)| original == path) {
                Some((_, original)) => (path.clone(), original.clone()),
                None => (path.clone(), text.clone()),
            },
        )
        .collect()
}

/// One-line count such as `4 fix(es) in 2 file(s)`.
pub fn summary(fixes: &[Fix]) -> String {
    let mut paths = HashSet::new();
    for fix in fixes {
        paths.insert(fix.path.as_str());
    }
    format!("{} fix(es) in {} file(s)", fixes.len(), paths.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix(path: &str, line: usize, before: &str, after: &str) -> Fix {
        Fix {
            path: path.to_string(),
            line,
            before: before.to_string(),
            after: after.to_string(),
        }
    }

    #[test]
    fn validate_accepts_distinct_lines() {
        let fixes = vec![
            fix("A.kt", 1, "a", "b"),
            fix("A.kt", 2, "c", "d"),
            fix("B.kt", 1, "e", "f"),
        ];
        assert_eq!(validate(&fixes), Ok(()));
    }

    #[test]
    fn validate_rejects_duplicate_line() {
        let fixes = vec![fix("A.kt", 1, "a", "b"), fix("A.kt", 1, "c", "d")];
        let error = validate(&fixes).unwrap_err();
        assert!(error.contains("A.kt:1"));
        assert!(error.contains("duplicate"));
    }

    #[test]
    fn validate_rejects_line_zero() {
        let error = validate(&[fix("A.kt", 0, "a", "b")]).unwrap_err();
        assert!(error.contains("A.kt:0"));
    }

    #[test]
    fn preview_groups_by_path() {
        let fixes = vec![
            fix("A.kt", 1, "old a", "new a"),
            fix("B.kt", 2, "old b", "new b"),
            fix("A.kt", 3, "old c", "new c"),
        ];
        assert_eq!(
            preview(&fixes),
            vec![
                "A.kt:".to_string(),
                "  - old a".to_string(),
                "  + new a".to_string(),
                "  - old c".to_string(),
                "  + new c".to_string(),
                "B.kt:".to_string(),
                "  - old b".to_string(),
                "  + new b".to_string(),
            ]
        );
    }

    #[test]
    fn apply_rewrites_two_files() {
        let files = vec![
            ("A.kt".to_string(), "one\ntwo\nthree\n".to_string()),
            ("B.kt".to_string(), "x\ny\n".to_string()),
        ];
        let fixes = vec![fix("A.kt", 2, "two", "TWO"), fix("B.kt", 1, "x", "X")];
        assert_eq!(
            apply(&files, &fixes).unwrap(),
            vec![
                ("A.kt".to_string(), "one\nTWO\nthree\n".to_string()),
                ("B.kt".to_string(), "X\ny\n".to_string()),
            ]
        );
    }

    #[test]
    fn apply_rejects_a_stale_line() {
        let files = vec![("A.kt".to_string(), "one\ntwo\n".to_string())];
        let error = apply(&files, &[fix("A.kt", 2, "old", "new")]).unwrap_err();
        assert!(error.contains("A.kt"));
        assert!(error.contains(":2"));
    }

    #[test]
    fn apply_keeps_files_without_fixes() {
        let files = vec![
            ("A.kt".to_string(), "a\n".to_string()),
            ("B.kt".to_string(), "b\n".to_string()),
        ];
        assert_eq!(
            apply(&files, &[fix("B.kt", 1, "b", "B")]).unwrap(),
            vec![
                ("A.kt".to_string(), "a\n".to_string()),
                ("B.kt".to_string(), "B\n".to_string()),
            ]
        );
    }

    #[test]
    fn apply_preserves_line_endings() {
        let files = vec![("A.kt".to_string(), "one\r\ntwo\r\n".to_string())];
        assert_eq!(
            apply(&files, &[fix("A.kt", 2, "two", "TWO")]).unwrap(),
            vec![("A.kt".to_string(), "one\r\nTWO\r\n".to_string())]
        );
    }

    #[test]
    fn rollback_restores_originals_by_path() {
        let originals = vec![
            ("A.kt".to_string(), "old a\n".to_string()),
            ("B.kt".to_string(), "old b\n".to_string()),
        ];
        let applied = vec![
            ("B.kt".to_string(), "new b\n".to_string()),
            ("A.kt".to_string(), "new a\n".to_string()),
        ];
        assert_eq!(
            rollback(&applied, &originals),
            vec![
                ("B.kt".to_string(), "old b\n".to_string()),
                ("A.kt".to_string(), "old a\n".to_string()),
            ]
        );
    }

    #[test]
    fn summary_counts_fixes_and_files() {
        let fixes = vec![
            fix("A.kt", 1, "a", "b"),
            fix("A.kt", 2, "c", "d"),
            fix("B.kt", 1, "e", "f"),
            fix("B.kt", 4, "g", "h"),
        ];
        assert_eq!(summary(&fixes), "4 fix(es) in 2 file(s)");
    }

    #[test]
    fn empty_batch_is_a_no_op() {
        assert_eq!(validate(&[]), Ok(()));
        assert!(preview(&[]).is_empty());
        let files = vec![("A.kt".to_string(), "a\n".to_string())];
        assert_eq!(apply(&files, &[]).unwrap(), files);
        assert_eq!(rollback(&[], &[]), Vec::new());
        assert_eq!(summary(&[]), "0 fix(es) in 0 file(s)");
    }
}
