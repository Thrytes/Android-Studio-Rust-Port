//! Search in selection: replace whole-word hits inside a selection only.
//!
//! The editor reports offsets in characters, not bytes, so every range and hit
//! here is a character index. A hit is accepted when it is a whole word
//! (neither neighbour is an identifier character) and lies fully inside the
//! selection; the same word outside the selection stays untouched.

/// True for characters that can be part of a word or identifier.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Order a selection and clamp it to the text length.
///
/// The editor can hold a reversed range, or one past the end of a document
/// that changed underneath it, so both ends are normalized first.
pub fn clamp_selection(text: &str, start: usize, end: usize) -> (usize, usize) {
    let len = text.chars().count();
    let mut start = start.min(len);
    let mut end = end.min(len);
    if start > end {
        std::mem::swap(&mut start, &mut end);
    }
    (start, end)
}

/// Whether `[at, at + len)` is a whole-word character range.
///
/// `at` and `len` are character offsets and counts. Empty, reversed and
/// out-of-range ranges are rejected: there is no match there to accept.
pub fn whole_word(text: &str, at: usize, len: usize) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let Some(end) = at.checked_add(len) else {
        return false;
    };
    whole_word_at(&chars, at, end)
}

/// Whole-word check for a range already measured in a character slice.
fn whole_word_at(chars: &[char], start: usize, end: usize) -> bool {
    if start >= end || end > chars.len() {
        return false;
    }
    let before = start.checked_sub(1).map(|index| chars[index]);
    let after = chars.get(end).copied();
    !before.map_or(false, is_word_char) && !after.map_or(false, is_word_char)
}

/// Non-overlapping whole-word occurrences of `word`, as character ranges.
fn whole_word_occurrences(chars: &[char], word: &[char]) -> Vec<(usize, usize)> {
    if word.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    let mut start = 0;
    while start + word.len() <= chars.len() {
        let end = start + word.len();
        if chars[start..end] == word[..] && whole_word_at(chars, start, end) {
            hits.push((start, end));
            // Hits must not overlap, so resume after the accepted match.
            start = end;
        } else {
            // A rejected candidate can still contain the start of a valid hit.
            start += 1;
        }
    }
    hits
}

/// Whole-word occurrences of `word` that lie fully inside the selection.
///
/// The selection is ordered and clamped first, so a reversed range works.
pub fn find_in_selection(text: &str, start: usize, end: usize, word: &str) -> Vec<(usize, usize)> {
    let (start, end) = clamp_selection(text, start, end);
    let chars: Vec<char> = text.chars().collect();
    let word: Vec<char> = word.chars().collect();
    whole_word_occurrences(&chars, &word)
        .into_iter()
        .filter(|&(hit_start, hit_end)| hit_start >= start && hit_end <= end)
        .collect()
}

/// Replace whole-word hits inside the selection, returning the new text and
/// how many hits were replaced.
pub fn replace_in_selection(
    text: &str,
    start: usize,
    end: usize,
    word: &str,
    replacement: &str,
) -> (String, usize) {
    let hits = find_in_selection(text, start, end, word);
    if hits.is_empty() {
        return (text.to_string(), 0);
    }

    let chars: Vec<char> = text.chars().collect();
    let word_len = word.chars().count();
    let mut out = String::with_capacity(text.len());
    let mut replaced = 0;
    let mut next_hit = 0;
    let mut i = 0;
    while i < chars.len() {
        if next_hit < hits.len() && hits[next_hit].0 == i {
            out.push_str(replacement);
            // Skip the whole word, not just one character, so its tail is not
            // copied into the result.
            i += word_len;
            replaced += 1;
            next_hit += 1;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    (out, replaced)
}

/// How many whole-word occurrences of `word` remain outside the selection.
///
/// Only hits fully inside the selection are replaced, so every other
/// occurrence - including one straddling the boundary - is still untouched.
pub fn outside_untouched(text: &str, start: usize, end: usize, word: &str) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let word_chars: Vec<char> = word.chars().collect();
    let total = whole_word_occurrences(&chars, &word_chars).len();
    total - find_in_selection(text, start, end, word).len()
}

/// One-line result for the status bar: `foo: 2 replaced inside, 3 untouched outside`.
pub fn summary(word: &str, replaced: usize, outside: usize) -> String {
    format!("{word}: {replaced} replaced inside, {outside} untouched outside")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_orders_a_reversed_range() {
        assert_eq!(clamp_selection("hello", 4, 1), (1, 4));
    }

    #[test]
    fn clamp_limits_to_text_length() {
        // `héllo` is five characters, so offsets past five collapse to five.
        assert_eq!(clamp_selection("héllo", 3, 99), (3, 5));
        assert_eq!(clamp_selection("", 7, 9), (0, 0));
    }

    #[test]
    fn whole_word_checks_the_neighbours() {
        let text = "foo foobar _foo foo_";
        assert!(whole_word(text, 0, 3));
        assert!(!whole_word(text, 4, 3)); // followed by `b`
        assert!(!whole_word(text, 11, 3)); // preceded by `_`
        assert!(!whole_word(text, 16, 3)); // followed by `_`
    }

    #[test]
    fn whole_word_rejects_empty_and_out_of_range_ranges() {
        assert!(!whole_word("foo", 0, 0));
        assert!(!whole_word("foo", 1, 3));
        assert!(!whole_word("foo", 4, 1));
    }

    #[test]
    fn find_returns_only_hits_inside_the_selection() {
        let text = "foo bar foo baz foo";
        assert_eq!(find_in_selection(text, 4, 11, "foo"), vec![(8, 11)]);
        // A partial word inside the selection is not a whole-word hit.
        assert!(find_in_selection("foobar foo", 0, 10, "foo") == vec![(7, 10)]);
    }

    #[test]
    fn find_handles_multiple_words() {
        let text = "foo bar foo bar foo";
        assert_eq!(
            find_in_selection(text, 0, 15, "foo"),
            vec![(0, 3), (8, 11)]
        );
        assert_eq!(find_in_selection(text, 0, 15, "bar"), vec![(4, 7), (12, 15)]);
    }

    #[test]
    fn replace_inside_leaves_outside_untouched() {
        let text = "foo foo foo";
        let (out, count) = replace_in_selection(text, 4, 7, "foo", "bar");
        assert_eq!(out, "foo bar foo");
        assert_eq!(count, 1);
    }

    #[test]
    fn replace_counts_every_hit() {
        let text = "foo foo foo";
        let (out, count) = replace_in_selection(text, 0, 11, "foo", "x");
        assert_eq!(out, "x x x");
        assert_eq!(count, 3);
    }

    #[test]
    fn outside_counts_remaining_occurrences() {
        let text = "foo foo foo";
        assert_eq!(outside_untouched(text, 4, 7, "foo"), 2);
        assert_eq!(outside_untouched(text, 0, 11, "foo"), 0);
    }

    #[test]
    fn summary_formats_the_counts() {
        assert_eq!(
            summary("foo", 2, 3),
            "foo: 2 replaced inside, 3 untouched outside"
        );
    }

    #[test]
    fn empty_selection_finds_and_replaces_nothing() {
        let text = "foo foo";
        assert_eq!(find_in_selection(text, 3, 3, "foo"), Vec::new());
        let (out, count) = replace_in_selection(text, 3, 3, "foo", "bar");
        assert_eq!(out, text);
        assert_eq!(count, 0);
        assert_eq!(outside_untouched(text, 3, 3, "foo"), 2);
    }

    #[test]
    fn offsets_are_characters_not_bytes() {
        let text = "é foo é foo";
        // `é` is one character but two bytes, so the first hit starts at 2.
        assert_eq!(find_in_selection(text, 0, 6, "foo"), vec![(2, 5)]);
        let (out, count) = replace_in_selection(text, 0, 6, "foo", "bar");
        assert_eq!(out, "é bar é foo");
        assert_eq!(count, 1);
    }

    #[test]
    fn empty_word_has_no_hits() {
        let text = "foo";
        assert!(find_in_selection(text, 0, 3, "").is_empty());
        let (out, count) = replace_in_selection(text, 0, 3, "", "x");
        assert_eq!(out, text);
        assert_eq!(count, 0);
        assert_eq!(outside_untouched(text, 0, 3, ""), 0);
    }
}
