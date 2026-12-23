//! Character-offset text matching and replacement.
//!
//! Editor cursors and selections are character indices (the coordinates egui
//! uses), not byte offsets. Matching over `Vec<char>` keeps every range valid
//! for non-ASCII text and lets replacement splice the text without worrying
//! about UTF-8 boundaries.
//!
//! Case-insensitive comparison lowercases one character at a time. `std` has no
//! full Unicode case-folding API, but per-character lowercase covers accented
//! letters and avoids matching only part of a lowercase expansion.

/// A matched range in character offsets. `end` is exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub start: usize,
    pub end: usize,
}

fn chars_eq(left: char, right: char, case_sensitive: bool) -> bool {
    if case_sensitive {
        left == right
    } else if left.is_ascii() && right.is_ascii() {
        // The common path should not allocate lowercase strings for every
        // character comparison in a large file.
        left.eq_ignore_ascii_case(&right)
    } else {
        left.to_lowercase().eq(right.to_lowercase())
    }
}

/// Non-overlapping matches of `query` in `text`, in order.
///
/// An empty query matches nothing: otherwise it would match at every character
/// boundary and make replacement ambiguous.
pub fn find_matches(text: &str, query: &str, case_sensitive: bool) -> Vec<Match> {
    if query.is_empty() {
        return Vec::new();
    }
    let haystack: Vec<char> = text.chars().collect();
    let needle: Vec<char> = query.chars().collect();
    let mut matches = Vec::new();
    let mut start = 0;
    while start + needle.len() <= haystack.len() {
        let hit = haystack[start..start + needle.len()]
            .iter()
            .zip(&needle)
            .all(|(&text_char, &query_char)| chars_eq(text_char, query_char, case_sensitive));
        if hit {
            matches.push(Match {
                start,
                end: start + needle.len(),
            });
            // Advance past the whole match so results never overlap.
            start += needle.len();
        } else {
            start += 1;
        }
    }
    matches
}

/// Replace every non-overlapping match of `query`.
///
/// Returns the new text and how many matches were replaced.
pub fn replace_all(
    text: &str,
    query: &str,
    replacement: &str,
    case_sensitive: bool,
) -> (String, usize) {
    let matches = find_matches(text, query, case_sensitive);
    if matches.is_empty() {
        return (text.to_string(), 0);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for hit in &matches {
        out.extend(chars[copied..hit.start].iter());
        out.push_str(replacement);
        copied = hit.end;
    }
    out.extend(chars[copied..].iter());
    (out, matches.len())
}

/// Replace exactly the character range described by `target`.
///
/// A range that is reversed or past the end of `text` is ignored, so a stale
/// match cannot panic or corrupt the document.
pub fn replace_one(text: &str, target: &Match, replacement: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if target.start > target.end || target.end > chars.len() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    out.extend(chars[..target.start].iter());
    out.push_str(replacement);
    out.extend(chars[target.end..].iter());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_matches_are_character_ranges_in_order() {
        assert_eq!(
            find_matches("one two one", "one", true),
            vec![Match { start: 0, end: 3 }, Match { start: 8, end: 11 }]
        );
    }

    #[test]
    fn case_insensitive_matching_ignores_case() {
        assert_eq!(
            find_matches("Needle needle NEEDLE", "needle", false).len(),
            3
        );
        assert_eq!(
            find_matches("Needle needle NEEDLE", "needle", true).len(),
            1
        );
    }

    #[test]
    fn unicode_offsets_count_characters_not_bytes() {
        let text = "héllo héllo";
        assert_eq!(
            find_matches(text, "héllo", true),
            vec![Match { start: 0, end: 5 }, Match { start: 6, end: 11 }]
        );
        assert_eq!(
            find_matches(text, "HÉLLO", false),
            vec![Match { start: 0, end: 5 }, Match { start: 6, end: 11 }]
        );
        assert_eq!(
            replace_all(text, "héllo", "hi", true),
            ("hi hi".to_string(), 2)
        );
    }

    #[test]
    fn empty_query_matches_and_replaces_nothing() {
        assert!(find_matches("abc", "", true).is_empty());
        assert_eq!(replace_all("abc", "", "x", false), ("abc".to_string(), 0));
    }

    #[test]
    fn replace_all_returns_the_replacement_count() {
        assert_eq!(
            replace_all("a-b-a", "a", "xy", true),
            ("xy-b-xy".to_string(), 2)
        );
        assert_eq!(
            replace_all("A-b-a", "a", "xy", false),
            ("xy-b-xy".to_string(), 2)
        );
    }

    #[test]
    fn replace_one_changes_only_the_target_range() {
        let text = "héllo world";
        let target = find_matches(text, "world", true)[0];
        assert_eq!(replace_one(text, &target, "Rust"), "héllo Rust");
    }

    #[test]
    fn no_match_leaves_text_unchanged() {
        assert!(find_matches("abc", "zzz", false).is_empty());
        assert_eq!(
            replace_all("abc", "zzz", "x", false),
            ("abc".to_string(), 0)
        );
        assert_eq!(replace_one("abc", &Match { start: 2, end: 99 }, "x"), "abc");
    }

    #[test]
    fn matches_do_not_overlap() {
        assert_eq!(
            find_matches("aaa", "aa", true),
            vec![Match { start: 0, end: 2 }]
        );
    }
}
