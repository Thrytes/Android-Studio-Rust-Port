//! Highlight every occurrence of the identifier under the caret.
//!
//! Android Studio marks the word at the caret and all of its whole-word
//! twins in the editor. All offsets here are character offsets (what the
//! caret reports), never byte offsets, so multi-byte text cannot cause a
//! slice panic: the text is walked as chars throughout.

/// One highlighted span, as `[start, end)` character offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WordRange {
    pub start: usize,
    pub end: usize,
}

/// True for characters that can be part of an identifier.
///
/// Unicode alphanumerics are included so non-Latin identifiers participate;
/// `_` is the only punctuation Java/Kotlin allow inside a name.
fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Expand the identifier around `offset`, as `[start, end)` character offsets.
///
/// `offset` must point at a character inside the word - the caret is always
/// on one. Whitespace, punctuation or an offset at/past the end yields `None`,
/// which is how the caller knows there is nothing to highlight.
pub fn word_at(text: &str, offset: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    // A stale caret past the end is "no word", not the last word, or clicking
    // after the final character would highlight it.
    let ch = *chars.get(offset)?;
    if !is_word_char(ch) {
        return None;
    }
    let mut start = offset;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = offset + 1;
    while end < chars.len() && is_word_char(chars[end]) {
        end += 1;
    }
    Some((start, end))
}

/// Every whole-word occurrence of `word` in `text`, in order, capped at 1000.
///
/// A match only counts when the characters on both sides are not identifier
/// characters: `cat` must not match inside `concat` or `catalog`. The cap
/// keeps a pathological document (megabytes of one repeated name) from
/// producing an unbounded highlight list for the UI.
pub fn occurrences(text: &str, word: &str) -> Vec<WordRange> {
    const MAX_OCCURRENCES: usize = 1000;
    let needle: Vec<char> = word.chars().collect();
    if needle.is_empty() {
        // An empty word would "match" between every pair of characters; there
        // is nothing meaningful to highlight, so refuse it.
        return Vec::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    // Inclusive bound: a match may end exactly at the last character.
    while i + needle.len() <= chars.len() {
        if found.len() == MAX_OCCURRENCES {
            break;
        }
        let right = i + needle.len();
        let matches = chars[i..right] == needle[..];
        let left_ok = i == 0 || !is_word_char(chars[i - 1]);
        let right_ok = right == chars.len() || !is_word_char(chars[right]);
        if matches && left_ok && right_ok {
            found.push(WordRange { start: i, end: right });
            // Whole-word matches of an identifier cannot overlap; skipping
            // past the match keeps the scan linear in the common case.
            i = right;
        } else {
            i += 1;
        }
    }
    found
}

/// The word at `offset` and every other occurrence of it.
///
/// This is the one call the editor makes when the caret moves: no word means
/// an empty list (clear the highlight), otherwise the caret's own range is
/// included because `occurrences` matches it too.
pub fn highlight_for(text: &str, offset: usize) -> Vec<WordRange> {
    let Some((start, end)) = word_at(text, offset) else {
        return Vec::new();
    };
    let word: String = text.chars().skip(start).take(end - start).collect();
    occurrences(text, &word)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_bounded_by_punctuation() {
        let text = "foo_bar(baz)";
        assert_eq!(word_at(text, 0), Some((0, 7)));
        assert_eq!(word_at(text, 3), Some((0, 7)));
        assert_eq!(word_at(text, 8), Some((8, 11)));
        // The parentheses themselves are not part of any word.
        assert_eq!(word_at(text, 7), None);
        assert_eq!(word_at(text, 11), None);
    }

    #[test]
    fn offset_inside_and_at_word_edges() {
        let text = "hello world";
        for offset in [0, 2, 4] {
            assert_eq!(word_at(text, offset), Some((0, 5)), "offset {offset}");
        }
        assert_eq!(word_at(text, 5), None); // space between words
        assert_eq!(word_at(text, 6), Some((6, 11)));
        assert_eq!(word_at(text, 10), Some((6, 11))); // last char
    }

    #[test]
    fn offset_past_end_is_none() {
        let text = "abc";
        // The end is a valid caret offset but not a word position.
        assert_eq!(word_at(text, 3), None);
        assert_eq!(word_at(text, 100), None);
        assert_eq!(highlight_for(text, 100), Vec::new());
    }

    #[test]
    fn substring_is_not_an_occurrence() {
        // `cat` sits inside `concat` and `catalog`, so neither is a whole word.
        assert!(occurrences("concat", "cat").is_empty());
        assert!(occurrences("catalog", "cat").is_empty());
        let found = occurrences("cat concat cat", "cat");
        assert_eq!(
            found,
            vec![
                WordRange { start: 0, end: 3 },
                WordRange { start: 11, end: 14 },
            ]
        );
    }

    #[test]
    fn occurrences_are_in_order() {
        let found = occurrences("aa bb aa bb aa", "aa");
        let starts: Vec<usize> = found.iter().map(|range| range.start).collect();
        assert_eq!(starts, vec![0, 6, 12]);
    }

    #[test]
    fn unicode_letters_are_identifier_chars() {
        let text = "héllo wörld héllo";
        // é is one char but two bytes: offsets must stay char-based.
        assert_eq!(word_at(text, 1), Some((0, 5)));
        let found = occurrences(text, "héllo");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0], WordRange { start: 0, end: 5 });
        assert_eq!(found[1], WordRange { start: 12, end: 17 });
        // CJK characters are alphanumeric too.
        assert_eq!(word_at("日本語 x", 1), Some((0, 3)));
    }

    #[test]
    fn empty_word_matches_nothing() {
        assert!(occurrences("abc", "").is_empty());
        assert!(occurrences("", "").is_empty());
        assert_eq!(highlight_for("", 0), Vec::new());
    }

    #[test]
    fn underscore_is_part_of_the_word() {
        let text = "_tmp foo_tmp";
        assert_eq!(word_at(text, 0), Some((0, 4)));
        // Only the leading one counts: the `_tmp` suffix inside `foo_tmp` is
        // preceded by an identifier character, so it is not a whole word.
        assert_eq!(occurrences(text, "_tmp").len(), 1);
        assert!(occurrences("foo_tmp", "_tmp").is_empty());
        assert_eq!(occurrences("_tmp foo _tmp", "_tmp").len(), 2);
    }

    #[test]
    fn occurrences_are_capped() {
        // 1005 separated copies: the list stops at the cap, not at the end.
        let text = "x ".repeat(1005);
        assert_eq!(occurrences(&text, "x").len(), 1000);
    }

    #[test]
    fn highlight_for_returns_caret_word_and_twins() {
        let text = "let value = value + 1";
        let found = highlight_for(text, 5);
        assert_eq!(
            found,
            vec![
                WordRange { start: 4, end: 9 },
                WordRange { start: 12, end: 17 },
            ]
        );
        // No word under the caret: nothing to highlight.
        assert!(highlight_for(text, 3).is_empty());
    }
}
