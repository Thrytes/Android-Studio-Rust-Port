//! Character, word and line counts for the editor status bar.
//!
//! Selection offsets arrive from the UI as character positions (what the
//! caret counts), not bytes, so every count here goes through `chars()`.
//! Words are runs split on Unicode whitespace (`split_whitespace`), which
//! keeps non-Latin scripts and non-breaking spaces counting the same way
//! the standard library splits them.

/// Counts for a whole document and, when there is a selection, for it too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextStats {
    pub chars: usize,
    pub words: usize,
    pub lines: usize,
    pub selected_chars: usize,
    pub selected_words: usize,
}

/// Count characters, words and lines, plus the same counts inside `selection`.
///
/// `selection` is `(anchor, cursor)` in character offsets. It is clamped to
/// the text and swapped when reversed, because the editor may hand over the
/// pair in click order and the document may have shrunk since that click.
/// Without a selection the selected fields stay 0.
pub fn stats(text: &str, selection: Option<(usize, usize)>) -> TextStats {
    let chars = text.chars().count();
    let words = text.split_whitespace().count();
    // `lines()` has no entry for the empty tail after a final newline, and an
    // empty text has no line at all; anything else is at least one line.
    let lines = text
        .lines()
        .count()
        .max(if text.is_empty() { 0 } else { 1 });
    let (selected_chars, selected_words) = match normalize(selection, chars) {
        Some((start, end)) => (end - start, words_in(text, start, end)),
        None => (0, 0),
    };
    TextStats {
        chars,
        words,
        lines,
        selected_chars,
        selected_words,
    }
}

/// Clamp offsets to the text length and put them in reading order.
fn normalize(selection: Option<(usize, usize)>, len: usize) -> Option<(usize, usize)> {
    selection.map(|(anchor, cursor)| {
        let (start, end) = if anchor <= cursor {
            (anchor, cursor)
        } else {
            (cursor, anchor)
        };
        (start.min(len), end.min(len))
    })
}

/// Count words whose character range overlaps `[start, end)`.
fn words_in(text: &str, start: usize, end: usize) -> usize {
    if start >= end {
        // An empty selection selects nothing: a caret inside a word is not a
        // selection of that word.
        return 0;
    }
    word_spans(text)
        .into_iter()
        .filter(|&(from, to)| from < end && to > start)
        .count()
}

/// Maximal runs of non-whitespace as `[start, end)` character ranges.
fn word_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = None;
    let mut len = 0;
    for (index, ch) in text.chars().enumerate() {
        len = index + 1;
        if ch.is_whitespace() {
            if let Some(from) = start.take() {
                spans.push((from, index));
            }
        } else if start.is_none() {
            start = Some(index);
        }
    }
    if let Some(from) = start {
        spans.push((from, len));
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_text_has_no_lines_or_words() {
        assert_eq!(
            stats("", None),
            TextStats {
                chars: 0,
                words: 0,
                lines: 0,
                selected_chars: 0,
                selected_words: 0,
            }
        );
        // An empty selection over an empty document is still empty.
        let empty_selection = stats("", Some((0, 0)));
        assert_eq!(empty_selection.selected_chars, 0);
        assert_eq!(empty_selection.selected_words, 0);
    }

    #[test]
    fn single_line_counts() {
        let s = stats("hello world", None);
        assert_eq!((s.chars, s.words, s.lines), (11, 2, 1));
        assert_eq!((s.selected_chars, s.selected_words), (0, 0));
    }

    #[test]
    fn multi_line_with_trailing_newline() {
        // The trailing newline does not add a line, but "\n" alone is one.
        let s = stats("one\ntwo\n", None);
        assert_eq!((s.chars, s.words, s.lines), (8, 2, 2));
        assert_eq!(stats("a\n\n", None).lines, 2);
        assert_eq!(stats("\n", None).lines, 1);
    }

    #[test]
    fn unicode_words_and_chars() {
        // "héllo" is 5 chars but 6 bytes; U+00A0 is Unicode whitespace and
        // separates words; unspaced Japanese is a single word.
        let text = "héllo\u{00A0}wörld 日本語";
        let s = stats(text, None);
        assert_eq!(s.words, 3);
        assert_eq!(s.chars, text.chars().count());
        assert_eq!(s.chars, 15);
        // Selection offsets are chars, not bytes: one char here is two bytes.
        let inside = stats("é", Some((0, 1)));
        assert_eq!(inside.selected_chars, 1);
        assert_eq!(inside.selected_words, 1);
    }

    #[test]
    fn selection_inside_a_word_counts_that_word() {
        let s = stats("hello world", Some((1, 4)));
        assert_eq!(s.selected_chars, 3);
        assert_eq!(s.selected_words, 1);
        // A selection spanning two words counts both, even partially.
        let across = stats("hello world", Some((3, 8)));
        assert_eq!(across.selected_chars, 5);
        assert_eq!(across.selected_words, 2);
    }

    #[test]
    fn reversed_selection_is_swapped() {
        let s = stats("hello world", Some((7, 2)));
        assert_eq!(s.selected_chars, 5);
        assert_eq!(s.selected_words, 2);
    }

    #[test]
    fn selection_past_the_end_is_clamped() {
        let s = stats("abc def", Some((5, 100)));
        assert_eq!(s.selected_chars, 2);
        assert_eq!(s.selected_words, 1);
        // Entirely past the end: nothing left to select.
        let beyond = stats("abc def", Some((100, 200)));
        assert_eq!(beyond.selected_chars, 0);
        assert_eq!(beyond.selected_words, 0);
        // Reversed and out of range at once.
        let both = stats("abc def", Some((100, 5)));
        assert_eq!(both.selected_chars, 2);
        assert_eq!(both.selected_words, 1);
    }
}
