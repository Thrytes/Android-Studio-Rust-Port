//! Natural ("human") ordering for file trees and lists.
//!
//! Android Studio lists `file2` before `file10`; plain string order does the
//! opposite because `'1'` sorts before `'2'`. This module compares runs of
//! ASCII digits by numeric value and everything else case-insensitively, with
//! a lowercase-before-uppercase tie-break so the result is deterministic.
//! Std only: callers pass plain `String`s or `PathBuf`s.

use std::cmp::Ordering;
use std::path::PathBuf;

/// Compare two names the way a file tree should display them.
///
/// Digit runs compare by numeric value; other characters compare
/// case-insensitively. Names that differ only in case fall back to putting
/// lowercase first.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let ordering = compare_ignoring_case(a, b);
    if ordering != Ordering::Equal {
        return ordering;
    }
    // Only case is left to decide; doing it separately keeps the main loop
    // simple and makes sure case never affects digit handling.
    compare_case(a, b)
}

/// Sort names in place.
///
/// The sort is stable, so names that compare equal keep their input order and
/// the tree does not jump around between refreshes.
pub fn sort(items: &mut [String]) {
    items.sort_by(|a, b| natural_cmp(a, b));
}

/// Return a naturally sorted copy of `items`.
pub fn sorted(items: &[String]) -> Vec<String> {
    let mut copy = items.to_vec();
    sort(&mut copy);
    copy
}

/// Sort file paths in place with the same natural order.
///
/// Whole paths are compared as one string, so numbered directories and file
/// names both sort numerically. Non-UTF-8 paths go through their lossy form:
/// the order stays total and nothing panics.
pub fn sort_paths(items: &mut [PathBuf]) {
    items.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
}

/// Case-insensitive comparison with digit runs compared as numbers.
fn compare_ignoring_case(a: &str, b: &str) -> Ordering {
    let mut a_pos = 0;
    let mut b_pos = 0;
    loop {
        let a_char = a[a_pos..].chars().next();
        let b_char = b[b_pos..].chars().next();
        match (a_char, b_char) {
            (None, None) => return Ordering::Equal,
            // A prefix sorts before the longer name: "file" < "file2".
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(a_char), Some(b_char)) => {
                if a_char.is_ascii_digit() && b_char.is_ascii_digit() {
                    let (ordering, a_len, b_len) = compare_digit_runs(&a[a_pos..], &b[b_pos..]);
                    if ordering != Ordering::Equal {
                        return ordering;
                    }
                    a_pos += a_len;
                    b_pos += b_len;
                } else {
                    let ordering = a_char.to_lowercase().cmp(b_char.to_lowercase());
                    if ordering != Ordering::Equal {
                        return ordering;
                    }
                    a_pos += a_char.len_utf8();
                    b_pos += b_char.len_utf8();
                }
            }
        }
    }
}

/// Compare the digit runs at the start of `a` and `b`.
///
/// Returns the ordering plus the byte length of each run so the caller can
/// skip exactly what was compared.
fn compare_digit_runs(a: &str, b: &str) -> (Ordering, usize, usize) {
    let a_len = a.bytes().take_while(|byte| byte.is_ascii_digit()).count();
    let b_len = b.bytes().take_while(|byte| byte.is_ascii_digit()).count();
    let ordering = compare_numbers(&a[..a_len], &b[..b_len]);
    (ordering, a_len, b_len)
}

/// Compare two non-empty ASCII digit runs by value.
///
/// Parsing into an integer would overflow on long runs, so leading zeros are
/// stripped instead: the longer remaining run is the bigger number, and equal
/// lengths compare digit by digit. Equal values fall back to run length, which
/// puts `a1` before `a01` and keeps distinct names distinct.
fn compare_numbers(a: &str, b: &str) -> Ordering {
    let a_value = a.trim_start_matches('0');
    let b_value = b.trim_start_matches('0');
    a_value
        .len()
        .cmp(&b_value.len())
        .then_with(|| a_value.cmp(b_value))
        .then_with(|| a.len().cmp(&b.len()))
}

/// Final tie-break for names that are equal ignoring case.
///
/// Lowercase sorts before uppercase at the first position where the case
/// differs, so `file` < `File` without depending on input order.
fn compare_case(a: &str, b: &str) -> Ordering {
    a.chars()
        .map(case_rank)
        .cmp(b.chars().map(case_rank))
}

/// Rank used by the case tie-break: lowercase and caseless first, uppercase
/// second.
fn case_rank(c: char) -> u8 {
    if c.is_uppercase() {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Assert `a < b` and, symmetrically, `b > a`.
    fn less(a: &str, b: &str) {
        assert_eq!(natural_cmp(a, b), Ordering::Less, "{a:?} < {b:?}");
        assert_eq!(natural_cmp(b, a), Ordering::Greater, "{b:?} > {a:?}");
    }

    #[test]
    fn numeric_runs_compare_by_value() {
        less("file2", "file10");
        less("file9", "file10");
        less("file10", "file11");
        less("file2", "file20");
        // A prefix is shorter, not a number.
        less("file", "file2");
    }

    #[test]
    fn leading_zeros_do_not_change_the_value() {
        // Same value: fewer leading zeros first.
        less("a1", "a01");
        less("a01", "a001");
        less("a0", "a00");
        // The value still wins over the run length.
        less("a01", "a2");
        // Identical runs are equal.
        assert_eq!(natural_cmp("a01", "a01"), Ordering::Equal);
    }

    #[test]
    fn mixed_case_ignores_case_then_prefers_lowercase() {
        assert_eq!(natural_cmp("file", "FILE"), Ordering::Less);
        assert_eq!(natural_cmp("File", "file"), Ordering::Greater);
        // Case never changes the letter order.
        less("alpha", "Beta");
        less("Beta", "gamma");
        // Digits in mixed-case names still sort numerically.
        less("File2", "file10");
    }

    #[test]
    fn digits_inside_names_are_compared_as_runs() {
        less("a1b2", "a1b10");
        less("x2y", "x10y");
        less("v1.9", "v1.10");
        // A digit against a letter compares like the characters do.
        less("a1", "ab");
    }

    #[test]
    fn paths_sort_with_the_same_order() {
        let mut paths = vec![
            PathBuf::from("src10/file2.rs"),
            PathBuf::from("src/file10.rs"),
            PathBuf::from("src2/file10.rs"),
            PathBuf::from("src/file2.rs"),
            PathBuf::from("src/file1.rs"),
        ];
        sort_paths(&mut paths);
        assert_eq!(
            paths,
            vec![
                PathBuf::from("src/file1.rs"),
                PathBuf::from("src/file2.rs"),
                PathBuf::from("src/file10.rs"),
                PathBuf::from("src2/file10.rs"),
                PathBuf::from("src10/file2.rs"),
            ]
        );
    }

    #[test]
    fn sort_is_stable_for_equal_names() {
        let mut items = vec![
            "file10".to_string(),
            "file2".to_string(),
            "file2".to_string(),
            "file1".to_string(),
        ];
        sort(&mut items);
        assert_eq!(items, vec!["file1", "file2", "file2", "file10"]);
    }

    #[test]
    fn sorted_does_not_touch_the_input() {
        let items = vec!["b10".to_string(), "b2".to_string()];
        assert_eq!(sorted(&items), vec!["b2", "b10"]);
        assert_eq!(items, vec!["b10", "b2"]);
    }

    #[test]
    fn identical_strings_compare_equal() {
        assert_eq!(natural_cmp("File10", "File10"), Ordering::Equal);
        assert_eq!(natural_cmp("", ""), Ordering::Equal);
        // Empty sorts before anything else.
        less("", "a");
    }
}
