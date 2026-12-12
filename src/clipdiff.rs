//! Compare the active document with clipboard text (RS-399).
//!
//! Both sides are read-only inputs: the file text is borrowed and the
//! clipboard is only read, never written back. The line diff is a longest
//! common subsequence, so unchanged lines survive around edits and ties are
//! resolved the same way on every run.

/// One step of the LCS walk.
#[derive(Clone, Copy)]
enum Op {
    /// The same line exists on both sides.
    Match,
    /// A line that only exists in the file.
    Remove,
    /// A line that only exists in the clipboard.
    Add,
}

/// Split text into lines, dropping the `\r` of Windows line endings.
fn lines(text: &str) -> Vec<&str> {
    text.lines().collect()
}

/// `table[i][j]` is the LCS length of `file[i..]` and `clip[j..]`.
///
/// Filled from the back so the walk in [`ops`] can decide greedily from the
/// front without re-counting suffixes.
fn lcs_table(file: &[&str], clip: &[&str]) -> Vec<Vec<usize>> {
    let mut table = vec![vec![0; clip.len() + 1]; file.len() + 1];
    for i in (0..file.len()).rev() {
        for j in (0..clip.len()).rev() {
            table[i][j] = if file[i] == clip[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    table
}

/// Walk the table from the front, yielding `(op, file_index, clip_index)`.
fn ops(file: &[&str], clip: &[&str]) -> Vec<(Op, usize, usize)> {
    let table = lcs_table(file, clip);
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < file.len() && j < clip.len() {
        if file[i] == clip[j] {
            out.push((Op::Match, i, j));
            i += 1;
            j += 1;
        } else if table[i + 1][j] >= table[i][j + 1] {
            // Tie prefers the removal so file lines are reported before the
            // clipboard lines that replace them.
            out.push((Op::Remove, i, j));
            i += 1;
        } else {
            out.push((Op::Add, i, j));
            j += 1;
        }
    }
    // Whatever is left on either side can only be a change.
    while i < file.len() {
        out.push((Op::Remove, i, j));
        i += 1;
    }
    while j < clip.len() {
        out.push((Op::Add, i, j));
        j += 1;
    }
    out
}

/// Line diff of the file against the clipboard.
///
/// Removed file lines are prefixed with `-`, added clipboard lines with `+`.
/// Matching lines are omitted, so identical text yields an empty vector.
pub fn compare(file_text: &str, clipboard: &str) -> Vec<String> {
    let file = lines(file_text);
    let clip = lines(clipboard);
    ops(&file, &clip)
        .into_iter()
        .filter_map(|(op, i, j)| match op {
            Op::Match => None,
            Op::Remove => Some(format!("- {}", file[i])),
            Op::Add => Some(format!("+ {}", clip[j])),
        })
        .collect()
}

/// Counts of added and removed lines, as `+2 -1`.
pub fn summary(diff: &[String]) -> String {
    let added = diff.iter().filter(|line| line.starts_with('+')).count();
    let removed = diff.iter().filter(|line| line.starts_with('-')).count();
    format!("+{} -{}", added, removed)
}

/// Whether the file text and the clipboard are exactly the same text.
pub fn identical(file_text: &str, clipboard: &str) -> bool {
    file_text == clipboard
}

/// First `limit` characters of the clipboard, with `...` when more remains.
///
/// Counted in characters rather than bytes so a limit never splits a UTF-8
/// sequence.
pub fn clipboard_preview(clipboard: &str, limit: usize) -> String {
    let mut chars = clipboard.chars();
    let head: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        format!("{}...", head)
    } else {
        head
    }
}

/// Diff rows for a table view: `(file line number, rendered line)`.
///
/// Removals and context matches carry the 1-based line number they have in
/// the file; insertions carry `0` because they exist only in the clipboard.
/// Context lines are rendered with a leading space, like a unified diff.
pub fn diff_rows(file_text: &str, clipboard: &str) -> Vec<(usize, String)> {
    let file = lines(file_text);
    let clip = lines(clipboard);
    ops(&file, &clip)
        .into_iter()
        .map(|(op, i, j)| match op {
            Op::Match => (i + 1, format!(" {}", file[i])),
            Op::Remove => (i + 1, format!("- {}", file[i])),
            Op::Add => (0, format!("+ {}", clip[j])),
        })
        .collect()
}

/// One line reminding the user that comparing never writes to either side.
pub fn readonly_note() -> &'static str {
    "Read-only diff: neither the file nor the clipboard is modified."
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rendered(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn identical_text_has_empty_diff() {
        assert!(compare("a\nb\n", "a\nb\n").is_empty());
    }

    #[test]
    fn one_changed_line_shows_both_sides() {
        assert_eq!(
            compare("a\nold\nb", "a\nnew\nb"),
            rendered(&["- old", "+ new"])
        );
    }

    #[test]
    fn added_line_is_clipboard_only() {
        assert_eq!(compare("a\nb", "a\nnew\nb"), rendered(&["+ new"]));
    }

    #[test]
    fn removed_line_is_file_only() {
        assert_eq!(compare("a\nold\nb", "a\nb"), rendered(&["- old"]));
    }

    #[test]
    fn ties_prefer_removal() {
        // No common lines: both orders have LCS 0, so the file line goes first.
        assert_eq!(compare("a", "b"), rendered(&["- a", "+ b"]));
    }

    #[test]
    fn ties_prefer_removal_when_either_line_could_match() {
        // Either "a" or "b" can match, so the tie is resolved by removing first.
        assert_eq!(compare("a\nb", "b\na"), rendered(&["- a", "+ a"]));
    }

    #[test]
    fn summary_counts_both_sides() {
        assert_eq!(summary(&rendered(&["+a", "-b", "+c"])), "+2 -1");
        assert_eq!(summary(&[]), "+0 -0");
    }

    #[test]
    fn identical_compares_exact_text() {
        assert!(identical("same", "same"));
        assert!(identical("", ""));
        assert!(!identical("a", "b"));
        assert!(!identical("a", "a\n"));
    }

    #[test]
    fn preview_truncates_with_ellipsis() {
        assert_eq!(clipboard_preview("hello world", 5), "hello...");
        assert_eq!(clipboard_preview("x", 0), "...");
    }

    #[test]
    fn preview_keeps_short_text() {
        assert_eq!(clipboard_preview("hi", 5), "hi");
        // Exactly at the limit is not truncated.
        assert_eq!(clipboard_preview("hello", 5), "hello");
    }

    #[test]
    fn preview_counts_characters_not_bytes() {
        assert_eq!(clipboard_preview("héllo", 2), "hé...");
    }

    #[test]
    fn diff_rows_number_file_lines_and_zero_insertions() {
        assert_eq!(
            diff_rows("a\nb\nc", "a\nx\nc"),
            vec![
                (1, " a".to_string()),
                (2, "- b".to_string()),
                (0, "+ x".to_string()),
                (3, " c".to_string()),
            ]
        );
    }

    #[test]
    fn readonly_note_states_both_sides_are_untouched() {
        let note = readonly_note();
        assert!(note.contains("neither"));
        assert!(note.contains("file"));
        assert!(note.contains("clipboard"));
        assert!(note.contains("modified"));
        // The contract is one line.
        assert!(!note.contains('\n'));
    }

    #[test]
    fn empty_inputs() {
        assert!(compare("", "").is_empty());
        assert_eq!(compare("", "x"), rendered(&["+ x"]));
        assert_eq!(compare("x", ""), rendered(&["- x"]));
        assert!(diff_rows("", "").is_empty());
        assert_eq!(clipboard_preview("", 4), "");
        assert_eq!(summary(&[]), "+0 -0");
        assert!(identical("", ""));
    }

    #[test]
    fn windows_line_endings_match_unix() {
        assert!(compare("a\r\nb\r\n", "a\nb").is_empty());
    }
}
