//! Whole-word matching for find and replace.
//!
//! The editor reports offsets in characters, not bytes, so every range here is
//! a character index. A hit is whole-word when neither neighbouring character
//! is a word character; the start and end of the text count as boundaries.
//! Queries are literal strings, optionally compared without case.

/// True for characters that can be part of a word or identifier.
pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether `[start, end)` is a non-empty whole-word range.
///
/// `start` and `end` are character offsets. Empty, reversed and out-of-range
/// ranges are rejected: there is no match there to accept.
pub fn is_whole_word(text: &str, start: usize, end: usize) -> bool {
    if start >= end || end > text.chars().count() {
        return false;
    }
    boundaries_are_clear(
        start.checked_sub(1).and_then(|index| text.chars().nth(index)),
        text.chars().nth(end),
    )
}

/// Keep only the hits that are whole-word ranges, in their original order.
pub fn filter_hits(text: &str, hits: &[(usize, usize)]) -> Vec<(usize, usize)> {
    hits.iter()
        .copied()
        .filter(|&(start, end)| is_whole_word(text, start, end))
        .collect()
}

/// Find non-overlapping whole-word occurrences of `query`, as start offsets.
///
/// Offsets are character offsets. `query` is matched literally; when
/// `case_sensitive` is false both sides are lowercased first. An empty query
/// has no occurrences.
pub fn find_all(text: &str, query: &str, case_sensitive: bool) -> Vec<usize> {
    if query.is_empty() {
        return Vec::new();
    }

    let text_chars: Vec<char> = text.chars().collect();
    let query_chars: Vec<char> = query.chars().collect();
    let lowered = if case_sensitive {
        None
    } else {
        lowercase_comparison(&text_chars, &query_chars)
    };
    let (haystack, needle) = match lowered.as_ref() {
        Some((lowered_text, lowered_query)) => {
            (lowered_text.as_slice(), lowered_query.as_slice())
        }
        None => (text_chars.as_slice(), query_chars.as_slice()),
    };

    let mut hits = Vec::new();
    let mut start = 0;
    while start + needle.len() <= haystack.len() {
        let end = start + needle.len();
        if haystack[start..end] == needle[..] && whole_word_at(&text_chars, start, end) {
            hits.push(start);
            // Hits must not overlap, so resume after the accepted match.
            start = end;
        } else {
            // A rejected candidate can still contain the start of a valid hit.
            start += 1;
        }
    }
    hits
}

/// Lowercased copies for case-insensitive comparison, when offsets stay valid.
///
/// Lowercasing can expand one character into several (`İ` becomes `i` plus a
/// combining dot). Match offsets would then no longer line up with the
/// editor's character positions, so `None` asks the caller to match exactly.
fn lowercase_comparison(text: &[char], query: &[char]) -> Option<(Vec<char>, Vec<char>)> {
    let lowered_text: Vec<char> = text.iter().flat_map(|&c| c.to_lowercase()).collect();
    let lowered_query: Vec<char> = query.iter().flat_map(|&c| c.to_lowercase()).collect();
    if lowered_text.len() == text.len() && lowered_query.len() == query.len() {
        Some((lowered_text, lowered_query))
    } else {
        None
    }
}

/// Whole-word check for an already collected character slice.
fn whole_word_at(chars: &[char], start: usize, end: usize) -> bool {
    if start >= end || end > chars.len() {
        return false;
    }
    boundaries_are_clear(
        start.checked_sub(1).map(|index| chars[index]),
        chars.get(end).copied(),
    )
}

/// Both sides are boundaries when neither neighbour is a word character.
fn boundaries_are_clear(before: Option<char>, after: Option<char>) -> bool {
    !before.map_or(false, is_word_char) && !after.map_or(false, is_word_char)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_chars_include_letters_digits_and_unicode() {
        assert!(is_word_char('a'));
        assert!(is_word_char('7'));
        assert!(is_word_char('é'));
        assert!(!is_word_char('-'));
        assert!(!is_word_char(' '));
    }

    #[test]
    fn identifier_boundary_is_rejected() {
        assert_eq!(find_all("username", "name", true), Vec::<usize>::new());
        assert_eq!(
            find_all("name_suffix", "name", true),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn standalone_match_is_accepted() {
        assert_eq!(find_all("the name here", "name", true), vec![4]);
    }

    #[test]
    fn underscore_counts_as_a_word_char() {
        assert!(is_word_char('_'));
        assert!(find_all("_name", "name", true).is_empty());
        assert!(find_all("name_", "name", true).is_empty());
    }

    #[test]
    fn matches_at_start_and_end_of_text() {
        assert_eq!(find_all("name middle name", "name", true), vec![0, 12]);
        assert!(is_whole_word("name", 0, 4));
    }

    #[test]
    fn punctuation_counts_as_a_boundary() {
        assert_eq!(find_all("(name), name!", "name", true), vec![1, 8]);
    }

    #[test]
    fn case_insensitive_find_uses_lowercase() {
        assert_eq!(find_all("Name NAME name", "name", false), vec![0, 5, 10]);
        assert_eq!(find_all("Name NAME name", "name", true), vec![10]);
    }

    #[test]
    fn multiple_hits_do_not_overlap() {
        assert_eq!(find_all("aa aa aa", "aa", true), vec![0, 3, 6]);
        // The second candidate would share its first 'a' with the accepted hit.
        assert_eq!(find_all("a-a-a", "a-a", true), vec![0]);
    }

    #[test]
    fn filter_hits_keeps_order() {
        let text = "name username name";
        let hits = [(0, 4), (9, 13), (14, 18), (99, 103)];
        assert_eq!(filter_hits(text, &hits), vec![(0, 4), (14, 18)]);
    }

    #[test]
    fn empty_query_has_no_hits() {
        assert!(find_all("anything", "", true).is_empty());
        assert!(find_all("anything", "", false).is_empty());
        assert!(find_all("", "", true).is_empty());
    }

    #[test]
    fn unicode_neighbours_use_character_offsets() {
        let text = "é name 世界";
        assert_eq!(find_all(text, "name", true), vec![2]);
        assert_eq!(find_all("éname", "name", true), Vec::<usize>::new());
        assert!(is_whole_word(text, 2, 6));
    }

    #[test]
    fn empty_and_out_of_range_spans_are_not_whole_words() {
        assert!(!is_whole_word("name", 0, 0));
        assert!(!is_whole_word("name", 3, 1));
        assert!(!is_whole_word("name", 0, 5));
        assert!(!is_whole_word("name", 5, 6));
    }

    #[test]
    fn lowercase_expansion_falls_back_to_exact_matching() {
        // `İ` lowercases to two chars, which would shift every later offset.
        assert_eq!(find_all("İ NAME", "NAME", false), vec![2]);
        assert!(find_all("İ NAME", "name", false).is_empty());
    }
}
