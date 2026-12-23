//! Assertion diff for failing test comparisons.
//!
//! Compares expected and actual multiline strings and points at the first
//! divergence. Line numbers in reports are 1-based; char positions from
//! `char_diff` are 0-based.
//!
//! `line_diff` runs a plain LCS over lines, which is plenty for assertion
//! sized inputs. `format` keeps only the first and last equal lines so a long
//! shared prefix or suffix does not bury the interesting change.

/// One line of the edit script, with the line's text.
///
/// `Equal` lines are shared, `Delete` lines exist only in expected and
/// `Insert` lines only in actual.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffOp {
    Equal(String),
    Insert(String),
    Delete(String),
}

/// True when both strings are byte-identical.
pub fn identical(expected: &str, actual: &str) -> bool {
    expected == actual
}

/// Line-level edit script from expected to actual.
pub fn line_diff(expected: &str, actual: &str) -> Vec<DiffOp> {
    let expected = lines(expected);
    let actual = lines(actual);
    let lcs = lcs_table(&expected, &actual);
    let mut ops = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < expected.len() && j < actual.len() {
        if expected[i] == actual[j] {
            ops.push(DiffOp::Equal(expected[i].to_string()));
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            // Tie goes to Delete so a replaced line reads as - then +.
            ops.push(DiffOp::Delete(expected[i].to_string()));
            i += 1;
        } else {
            ops.push(DiffOp::Insert(actual[j].to_string()));
            j += 1;
        }
    }
    for line in &expected[i..] {
        ops.push(DiffOp::Delete(line.to_string()));
    }
    for line in &actual[j..] {
        ops.push(DiffOp::Insert(line.to_string()));
    }
    ops
}

/// Render a readable report: a header, then marked lines with line numbers.
///
/// Equal lines use `  `, expected-only lines `- ` and actual-only lines `+ `.
/// Only the first and last equal lines survive; the rest are noise around the
/// actual change.
pub fn format(expected: &str, actual: &str) -> String {
    if expected == actual {
        return "expected == actual".to_string();
    }

    let ops = line_diff(expected, actual);
    let equal: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| matches!(op, DiffOp::Equal(_)))
        .map(|(index, _)| index)
        .collect();
    let first = equal.first().copied();
    let last = equal.last().copied();

    let mut out = String::from("expected vs actual");
    let mut expected_line = 0;
    let mut actual_line = 0;
    for (index, op) in ops.iter().enumerate() {
        match op {
            DiffOp::Equal(text) => {
                expected_line += 1;
                actual_line += 1;
                if Some(index) == first || Some(index) == last {
                    // Equal lines can drift apart after an insert or delete;
                    // report the expected side's number.
                    out.push_str(&format!("\n  {expected_line}: {text}"));
                }
            }
            DiffOp::Delete(text) => {
                expected_line += 1;
                out.push_str(&format!("\n- {expected_line}: {text}"));
            }
            DiffOp::Insert(text) => {
                actual_line += 1;
                out.push_str(&format!("\n+ {actual_line}: {text}"));
            }
        }
    }
    out
}

/// 1-based index of the first line that differs, or `None` when equal.
///
/// When one input ends first the index is the first line the other side has
/// extra.
pub fn first_differing_line(expected: &str, actual: &str) -> Option<usize> {
    let expected = lines(expected);
    let actual = lines(actual);
    let shared = expected.len().min(actual.len());
    for index in 0..shared {
        if expected[index] != actual[index] {
            return Some(index + 1);
        }
    }
    if expected.len() != actual.len() {
        Some(shared + 1)
    } else {
        None
    }
}

/// Char-level differences on the first differing line only.
///
/// Returns `(0-based char index, expected char, actual char)` for positions
/// that differ. When one line is shorter its missing positions are `'\0'`.
pub fn char_diff(expected: &str, actual: &str) -> Vec<(usize, char, char)> {
    let Some(line) = first_differing_line(expected, actual) else {
        return Vec::new();
    };
    let expected = lines(expected);
    let actual = lines(actual);
    let expected: Vec<char> = expected
        .get(line - 1)
        .copied()
        .unwrap_or("")
        .chars()
        .collect();
    let actual: Vec<char> = actual
        .get(line - 1)
        .copied()
        .unwrap_or("")
        .chars()
        .collect();

    let mut diffs = Vec::new();
    let length = expected.len().max(actual.len());
    for index in 0..length {
        let left = expected.get(index).copied().unwrap_or('\0');
        let right = actual.get(index).copied().unwrap_or('\0');
        if left != right {
            diffs.push((index, left, right));
        }
    }
    diffs
}

/// Split into lines without terminators. CRLF is normalized, like
/// `str::lines`.
fn lines(text: &str) -> Vec<&str> {
    text.lines().collect()
}

/// Suffix LCS table: `table[i][j]` is the LCS length of `a[i..]` and `b[j..]`.
fn lcs_table(a: &[&str], b: &[&str]) -> Vec<Vec<usize>> {
    let mut table = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            table[i][j] = if a[i] == b[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_true() {
        assert!(identical("same\ntext", "same\ntext"));
        assert!(identical("", ""));
    }

    #[test]
    fn identical_false() {
        assert!(!identical("a", "b"));
        assert!(!identical("a\n", "a"));
    }

    #[test]
    fn line_diff_insert() {
        assert_eq!(
            line_diff("a\nb", "a\nx\nb"),
            vec![
                DiffOp::Equal("a".to_string()),
                DiffOp::Insert("x".to_string()),
                DiffOp::Equal("b".to_string()),
            ]
        );
    }

    #[test]
    fn line_diff_delete() {
        assert_eq!(
            line_diff("a\nx\nb", "a\nb"),
            vec![
                DiffOp::Equal("a".to_string()),
                DiffOp::Delete("x".to_string()),
                DiffOp::Equal("b".to_string()),
            ]
        );
    }

    #[test]
    fn line_diff_mixed() {
        assert_eq!(
            line_diff("a\nb\nc", "a\nx\nc\nd"),
            vec![
                DiffOp::Equal("a".to_string()),
                DiffOp::Delete("b".to_string()),
                DiffOp::Insert("x".to_string()),
                DiffOp::Equal("c".to_string()),
                DiffOp::Insert("d".to_string()),
            ]
        );
    }

    #[test]
    fn format_has_header_and_markers() {
        let rendered = format("a\nb\nc\nd", "a\nX\nc\nd");
        assert_eq!(
            rendered,
            "expected vs actual\n  1: a\n- 2: b\n+ 2: X\n  4: d"
        );
    }

    #[test]
    fn format_identical() {
        assert_eq!(format("same", "same"), "expected == actual");
        assert_eq!(format("", ""), "expected == actual");
    }

    #[test]
    fn first_differing_line_inside() {
        assert_eq!(first_differing_line("a\nb\nc", "a\nx\nc"), Some(2));
    }

    #[test]
    fn first_differing_line_at_end() {
        assert_eq!(first_differing_line("a\nb", "a\nb\nc"), Some(3));
        assert_eq!(first_differing_line("a\nb\nc", "a\nb"), Some(3));
        assert_eq!(first_differing_line("a\nb", "a\nb"), None);
    }

    #[test]
    fn char_diff_simple() {
        assert_eq!(char_diff("abc", "axc"), vec![(1, 'b', 'x')]);
        assert_eq!(char_diff("ok\nhello", "ok\nhallo"), vec![(1, 'e', 'a')]);
    }

    #[test]
    fn char_diff_length_difference() {
        assert_eq!(char_diff("abc", "abcd"), vec![(3, '\0', 'd')]);
        assert_eq!(char_diff("abcd", "abc"), vec![(3, 'd', '\0')]);
    }

    #[test]
    fn empty_inputs() {
        assert!(identical("", ""));
        assert_eq!(line_diff("", ""), Vec::new());
        assert_eq!(line_diff("", "a"), vec![DiffOp::Insert("a".to_string())]);
        assert_eq!(line_diff("a", ""), vec![DiffOp::Delete("a".to_string())]);
        assert_eq!(first_differing_line("", ""), None);
        assert_eq!(first_differing_line("", "a"), Some(1));
        assert_eq!(char_diff("", ""), Vec::new());
        assert_eq!(char_diff("", "a"), vec![(0, '\0', 'a')]);
    }
}
