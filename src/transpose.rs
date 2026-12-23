//! Transpose commands: swap adjacent characters or words around the caret.
//!
//! These back the editor's Ctrl+T actions. Every offset is a character offset,
//! never a byte offset: the editor speaks in characters and byte slicing would
//! panic on non-ASCII text. A word is a run of alphanumerics or underscores,
//! the same rule the other editor helpers use.

/// True for characters that can be part of a word or identifier.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Swap the characters around `caret` and return the new text and caret.
///
/// In the middle of a word the characters before and at the caret trade places
/// and the caret advances by one, so it stays after the swapped pair. At the end
/// of a word the last two characters swap and the caret stays where it was,
/// which is still just after the pair. At the start of the text (or when there
/// is nothing to swap) the input is returned unchanged.
pub fn transpose(text: &str, caret: usize) -> (String, usize) {
    let chars: Vec<char> = text.chars().collect();
    match transpose_pair(&chars, caret) {
        Some((first, second, next_caret)) => {
            let mut out = chars;
            out.swap(first, second);
            (out.into_iter().collect(), next_caret)
        }
        None => (text.to_string(), caret),
    }
}

/// Swap the word before `caret` with the word after it.
///
/// The words keep their order relative to the surrounding text and the run of
/// separators between them (usually whitespace) is preserved in place. If
/// either side has no word, nothing changes. The caret keeps its offset inside
/// the word that moved to the right, clamped to that word's length.
pub fn transpose_word(text: &str, caret: usize) -> (String, usize) {
    let chars: Vec<char> = text.chars().collect();
    let caret = caret.min(chars.len());

    let (before_start, before_end) = match word_ending_before(&chars, caret) {
        Some(bounds) => bounds,
        None => return (text.to_string(), caret),
    };
    let (after_start, after_end) = match word_starting_after(&chars, before_end) {
        Some(bounds) => bounds,
        None => return (text.to_string(), caret),
    };

    // prefix | second word | separator | first word | suffix
    let mut out: String = chars[..before_start].iter().collect();
    out.extend(&chars[after_start..after_end]);
    out.extend(&chars[before_end..after_start]);
    out.extend(&chars[before_start..before_end]);
    out.extend(&chars[after_end..]);

    let offset = caret
        .saturating_sub(before_start)
        .min(before_end - before_start);
    let new_caret = before_start + (after_end - after_start) + (after_start - before_end) + offset;
    (out, new_caret)
}

/// Whether there are two letters around `caret` to swap.
///
/// This mirrors [`transpose`] exactly: true when the call would move two word
/// characters, false at the edges of the text or in the middle of separators.
pub fn can_transpose(text: &str, caret: usize) -> bool {
    let chars: Vec<char> = text.chars().collect();
    transpose_pair(&chars, caret).is_some()
}

/// Start and end of the word containing or ending at `caret`.
///
/// A caret exactly at a word's start counts as containing it; a caret at its
/// end is the "ending at" case. Carets in separators (or an empty text) return
/// an empty range at the caret. Offsets are character offsets and `caret` is
/// clamped to the text length.
pub fn word_bounds(text: &str, caret: usize) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    let caret = caret.min(chars.len());
    if caret > 0 && is_word_char(chars[caret - 1]) {
        let mut start = caret - 1;
        while start > 0 && is_word_char(chars[start - 1]) {
            start -= 1;
        }
        let mut end = caret;
        while end < chars.len() && is_word_char(chars[end]) {
            end += 1;
        }
        return (start, end);
    }
    if caret < chars.len() && is_word_char(chars[caret]) {
        let mut end = caret;
        while end < chars.len() && is_word_char(chars[end]) {
            end += 1;
        }
        return (caret, end);
    }
    (caret, caret)
}

/// One-line description of the caret and the word it touches.
///
/// Example: `caret 5 in "hello" (chars 0..5)`. Out-of-range carets are clamped
/// to the text length, matching [`word_bounds`].
pub fn summary(text: &str, caret: usize) -> String {
    let caret = caret.min(text.chars().count());
    let (start, end) = word_bounds(text, caret);
    format!("caret {} in {:?} (chars {}..{})", caret, text, start, end)
}

/// The pair of character indices [`transpose`] would swap, and the caret after.
///
/// One helper keeps the predicate and the action from drifting apart: both
/// `transpose` and `can_transpose` go through here.
fn transpose_pair(chars: &[char], caret: usize) -> Option<(usize, usize, usize)> {
    let len = chars.len();
    if caret == 0 || caret > len || len < 2 {
        return None;
    }
    let before = chars[caret - 1];
    let after = chars.get(caret).copied();
    // Middle of a word: swap the letters on both sides of the caret.
    if is_word_char(before) && after.is_some_and(is_word_char) {
        return Some((caret - 1, caret, caret + 1));
    }
    // End of a word: swap the two letters before the caret.
    if is_word_char(before) && caret >= 2 && is_word_char(chars[caret - 2]) {
        return Some((caret - 2, caret - 1, caret));
    }
    None
}

/// Bounds of the word ending at or before `caret`, skipping separators.
///
/// When the caret sits inside a word the whole word is returned, so a transpose
/// never splits an identifier in half.
fn word_ending_before(chars: &[char], caret: usize) -> Option<(usize, usize)> {
    let mut end = caret;
    while end > 0 && !is_word_char(chars[end - 1]) {
        end -= 1;
    }
    if end == 0 {
        return None;
    }
    let mut start = end;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    // Caret inside the word: include the part after it.
    let mut full_end = end;
    while full_end < chars.len() && is_word_char(chars[full_end]) {
        full_end += 1;
    }
    Some((start, full_end))
}

/// Bounds of the first word starting at or after `from`.
fn word_starting_after(chars: &[char], from: usize) -> Option<(usize, usize)> {
    let mut start = from;
    while start < chars.len() && !is_word_char(chars[start]) {
        start += 1;
    }
    if start == chars.len() {
        return None;
    }
    let mut end = start;
    while end < chars.len() && is_word_char(chars[end]) {
        end += 1;
    }
    Some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transposes_in_the_middle_of_a_word() {
        assert_eq!(transpose("abcd", 2), ("acbd".to_string(), 3));
        assert_eq!(transpose("world", 2), ("wrold".to_string(), 3));
    }

    #[test]
    fn transposes_at_the_end_of_a_word() {
        assert_eq!(transpose("hello", 5), ("helol".to_string(), 5));
        assert_eq!(transpose("hello world", 5), ("helol world".to_string(), 5));
        // Punctuation also marks the end of the word; the caret stays after the pair.
        assert_eq!(
            transpose("hello, world", 5),
            ("helol, world".to_string(), 5)
        );
    }

    #[test]
    fn transpose_at_start_is_a_noop() {
        assert_eq!(transpose("hello", 0), ("hello".to_string(), 0));
        assert_eq!(transpose("", 0), (String::new(), 0));
        // A single-letter word has no pair to swap.
        assert_eq!(transpose("a", 1), ("a".to_string(), 1));
    }

    #[test]
    fn transposes_two_words() {
        assert_eq!(
            transpose_word("hello world", 5),
            ("world hello".to_string(), 11)
        );
        // The separator run is kept exactly as it was.
        assert_eq!(
            transpose_word("one  two three", 4),
            ("two  one three".to_string(), 8)
        );
        // Caret inside a word keeps its offset within that word.
        assert_eq!(
            transpose_word("hello world", 3),
            ("world hello".to_string(), 9)
        );
    }

    #[test]
    fn word_bounds_follow_the_caret() {
        assert_eq!(word_bounds("hello world", 3), (0, 5));
        assert_eq!(word_bounds("hello world", 5), (0, 5));
        assert_eq!(word_bounds("hello world", 6), (6, 11));
        assert_eq!(word_bounds("hello world", 11), (6, 11));
        // Word start counts as containing the word.
        assert_eq!(word_bounds("hello world", 0), (0, 5));
        // Separators have no word.
        assert_eq!(word_bounds("  ", 1), (1, 1));
    }

    #[test]
    fn can_transpose_needs_two_letters() {
        assert!(can_transpose("ab", 1));
        assert!(can_transpose("hello", 5));
        assert!(can_transpose("hello", 1));
        assert!(!can_transpose("hello", 0));
        assert!(!can_transpose("a", 1));
        assert!(!can_transpose("", 0));
        // Caret in the separator has no pair of letters around it.
        assert!(!can_transpose("a b", 1));
    }

    #[test]
    fn summarizes_the_caret_position() {
        assert_eq!(summary("hello", 5), "caret 5 in \"hello\" (chars 0..5)");
        assert_eq!(
            summary("hello world", 7),
            "caret 7 in \"hello world\" (chars 6..11)"
        );
        // Out-of-range carets are clamped, like word_bounds.
        assert_eq!(summary("hello", 99), "caret 5 in \"hello\" (chars 0..5)");
    }

    #[test]
    fn unicode_offsets_are_characters() {
        // `é` is two bytes but one character, so the arithmetic stays in chars.
        assert_eq!(transpose("héllo", 2), ("hlélo".to_string(), 3));
        assert_eq!(transpose("héllo", 5), ("hélol".to_string(), 5));
        assert_eq!(word_bounds("héllo world", 2), (0, 5));
        assert_eq!(
            transpose_word("héllo wörld", 5),
            ("wörld héllo".to_string(), 11)
        );
        assert_eq!(transpose("日本語", 3), ("日語本".to_string(), 3));
    }
}
