//! Search selected text in the current file (parity item RS-451).
//!
//! Android Studio starts a local search from the current selection without
//! making the user retype it. This module holds the pieces the find bar needs:
//! extracting the selection verbatim, scanning the file, picking the next hit,
//! escaping the phrase for the regex toggle and building the result label.
//!
//! All offsets are CHARACTER offsets (what the caret and selection report),
//! never byte offsets, so multi-byte text cannot cause a slice panic.

/// True for characters a regex engine reads as syntax instead of literals.
///
/// This is the usual find-bar set: escaping one character too many is harmless
/// for a literal search, while missing a metacharacter silently changes what
/// the pattern matches.
fn is_regex_meta(ch: char) -> bool {
    matches!(
        ch,
        '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$'
    )
}

/// The exact selected text, or `None` when nothing is selected.
///
/// `start` and `end` are character offsets. A stale selection can point past
/// the end of a document that changed underneath it, so both ends are clamped
/// to the text length, and a reversed selection (anchor after caret) is ordered
/// low..high. Clamping can collapse the range to nothing, which is still an
/// empty selection and therefore `None`. The phrase is returned verbatim - no
/// trimming - because leading or trailing spaces may be exactly what the user
/// selected.
pub fn selected_phrase(text: &str, start: usize, end: usize) -> Option<String> {
    let len = text.chars().count();
    let mut start = start.min(len);
    let mut end = end.min(len);
    if start > end {
        std::mem::swap(&mut start, &mut end);
    }
    if start == end {
        return None;
    }
    Some(text.chars().skip(start).take(end - start).collect())
}

/// Every non-overlapping occurrence of `phrase` in `text`, in order.
///
/// Case-sensitive, like the plain find bar. After a hit the scan resumes at
/// its end, so searching `aa` in `aaa` finds one match, not two overlapping
/// ones. An empty phrase matches nothing: it would otherwise match between
/// every pair of characters.
pub fn local_search(text: &str, phrase: &str) -> Vec<(usize, usize)> {
    let needle: Vec<char> = phrase.chars().collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut hits = Vec::new();
    let mut start = 0;
    while start + needle.len() <= chars.len() {
        let end = start + needle.len();
        if chars[start..end] == needle[..] {
            hits.push((start, end));
            start = end;
        } else {
            start += 1;
        }
    }
    hits
}

/// The first hit at or after `caret`, wrapping to the first hit.
///
/// Find Next only moves forward; wrapping once at the end is what makes it
/// keep working when the caret sits past the last match.
pub fn first_after(hits: &[(usize, usize)], caret: usize) -> Option<(usize, usize)> {
    hits.iter()
        .copied()
        .find(|&(start, _)| start >= caret)
        .or_else(|| hits.first().copied())
}

/// `phrase` with regex metacharacters escaped, for the regex search toggle.
///
/// The escaped phrase matches itself literally when the toggle is on, so
/// switching modes never changes what the user is looking for.
pub fn escaping(phrase: &str) -> String {
    let mut escaped = String::with_capacity(phrase.len());
    for ch in phrase.chars() {
        if is_regex_meta(ch) {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

/// The find bar's result label, e.g. `"foo": 3 match(es)`.
///
/// The phrase is quoted so an empty or whitespace-only search stays readable;
/// the count is the number of hits, not the number of matching lines.
pub fn summary(phrase: &str, hits: &[(usize, usize)]) -> String {
    format!("\"{}\": {} match(es)", phrase, hits.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_is_exact_including_spaces() {
        let text = "let x = foo bar;";
        assert_eq!(selected_phrase(text, 8, 15).as_deref(), Some("foo bar"));
        // No trimming: the surrounding spaces are part of the selection.
        assert_eq!(selected_phrase(text, 7, 12).as_deref(), Some(" foo "));
    }

    #[test]
    fn empty_selection_is_none() {
        assert_eq!(selected_phrase("abc", 1, 1), None);
        assert_eq!(selected_phrase("abc", 0, 0), None);
    }

    #[test]
    fn out_of_range_selection_is_clamped() {
        // A stale end past the document clamps to the end of the text.
        assert_eq!(selected_phrase("hello", 2, 99).as_deref(), Some("llo"));
        // Entirely out of range collapses to empty, which is None.
        assert_eq!(selected_phrase("hello", 99, 100), None);
        // Reversed selections are ordered low..high, like the editor's.
        assert_eq!(selected_phrase("hello", 4, 1).as_deref(), Some("ell"));
    }

    #[test]
    fn local_search_finds_two_hits() {
        assert_eq!(local_search("foo bar foo", "foo"), vec![(0, 3), (8, 11)]);
    }

    #[test]
    fn overlapping_occurrences_do_not_overlap() {
        // "aaa" holds two overlapping "aa" windows but only one real match.
        assert_eq!(local_search("aaa", "aa"), vec![(0, 2)]);
        assert_eq!(local_search("aaaa", "aa"), vec![(0, 2), (2, 4)]);
    }

    #[test]
    fn local_search_is_case_sensitive() {
        assert_eq!(local_search("Foo foo FOO", "foo"), vec![(4, 7)]);
    }

    #[test]
    fn first_after_caret_picks_next_hit() {
        let hits = [(0, 3), (10, 13)];
        assert_eq!(first_after(&hits, 0), Some((0, 3)));
        assert_eq!(first_after(&hits, 1), Some((10, 13)));
        // The caret on a hit's start still counts as "at" that hit.
        assert_eq!(first_after(&hits, 10), Some((10, 13)));
    }

    #[test]
    fn first_after_wraps_to_the_first_hit() {
        let hits = [(0, 3), (10, 13)];
        assert_eq!(first_after(&hits, 11), Some((0, 3)));
        assert_eq!(first_after(&hits, 99), Some((0, 3)));
        assert_eq!(first_after(&[], 0), None);
    }

    #[test]
    fn regex_metacharacters_are_escaped() {
        assert_eq!(escaping("a.b*c?"), "a\\.b\\*c\\?");
        assert_eq!(escaping("[x](y)|z"), "\\[x\\]\\(y\\)\\|z");
        assert_eq!(escaping("plain phrase"), "plain phrase");
    }

    #[test]
    fn summary_quotes_the_phrase_and_counts_hits() {
        let hits = [(0, 3), (4, 7), (8, 11)];
        assert_eq!(summary("foo", &hits), "\"foo\": 3 match(es)");
        assert_eq!(summary("foo", &[]), "\"foo\": 0 match(es)");
    }

    #[test]
    fn empty_text_and_empty_phrase_are_safe() {
        assert_eq!(selected_phrase("", 0, 0), None);
        assert_eq!(selected_phrase("", 0, 5), None);
        assert!(local_search("", "x").is_empty());
        assert!(local_search("abc", "").is_empty());
        assert!(local_search("", "").is_empty());
    }

    #[test]
    fn offsets_are_character_offsets() {
        let text = "héllo wörld";
        assert_eq!(text.chars().count(), 11);
        assert_eq!(selected_phrase(text, 6, 11).as_deref(), Some("wörld"));
        assert_eq!(local_search(text, "l"), vec![(2, 3), (3, 4), (9, 10)]);
    }
}
