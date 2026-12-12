//! Word-segment navigation for text carets.
//!
//! Splits identifiers into the parts a "move by word" shortcut should visit:
//! camelCase, PascalCase, acronym runs, snake_case and digit runs. Offsets are
//! character offsets, never bytes, so the ranges line up with editor carets
//! even when the text is not ASCII.

/// True when word navigation splits the pair `prev`/`next`.
///
/// Separators (`_`, `-`), lower/digit-to-upper transitions (`fooBar`,
/// `foo2Bar`) and letter/digit transitions all split. The acronym end rule
/// (`HTTP|Server`) needs the character after `next`, so [`segments`] applies
/// it while scanning.
pub fn is_boundary(prev: char, next: char) -> bool {
    if is_separator(prev) || is_separator(next) {
        return true;
    }
    if (prev.is_lowercase() || prev.is_ascii_digit()) && next.is_uppercase() {
        return true;
    }
    // Digits form their own part, so a letter and a digit never share one.
    prev.is_alphanumeric()
        && next.is_alphanumeric()
        && prev.is_ascii_digit() != next.is_ascii_digit()
}

/// Character ranges of the word parts in `word`.
///
/// Separators are not part of any range. Each part is a run of letters or
/// digits, split at camelCase humps, acronym ends, snake_case separators and
/// digit runs. The ranges are ordered and do not overlap.
pub fn segments(word: &str) -> Vec<(usize, usize)> {
    let chars: Vec<char> = word.chars().collect();
    let mut ranges = Vec::new();
    let mut start: Option<usize> = None;
    for (index, &current) in chars.iter().enumerate() {
        if is_separator(current) {
            if let Some(begin) = start.take() {
                ranges.push((begin, index));
            }
            continue;
        }
        match start {
            None => start = Some(index),
            Some(begin) if starts_new_part(&chars, index) => {
                ranges.push((begin, index));
                start = Some(index);
            }
            Some(_) => {}
        }
    }
    if let Some(begin) = start {
        ranges.push((begin, chars.len()));
    }
    ranges
}

/// Start of the segment after `caret`, or the character count at the end.
///
/// `caret` is a character offset and is clamped to the word length. The move
/// is strict: a caret already on a segment start goes to the following one.
pub fn next_segment(word: &str, caret: usize) -> usize {
    let length = word.chars().count();
    let caret = caret.min(length);
    // Segment starts are exactly the stops a forward word-move can land on.
    segments(word)
        .into_iter()
        .map(|(start, _)| start)
        .find(|&start| start > caret)
        .unwrap_or(length)
}

/// Start of the segment before `caret`, or 0 at the beginning.
///
/// `caret` is a character offset and is clamped to the word length.
pub fn prev_segment(word: &str, caret: usize) -> usize {
    let length = word.chars().count();
    let caret = caret.min(length);
    segments(word)
        .into_iter()
        .map(|(start, _)| start)
        .take_while(|&start| start < caret)
        .last()
        .unwrap_or(0)
}

/// The segment containing `caret`, using half-open `[start, end)` ranges.
///
/// A caret sitting on a segment end belongs to the following segment; past
/// the last character it belongs to none.
pub fn segment_at(word: &str, caret: usize) -> Option<(usize, usize)> {
    segments(word)
        .into_iter()
        .find(|&(start, end)| start <= caret && caret < end)
}

/// One-line description of the segment under `caret`, for a status bar.
pub fn summary(word: &str, caret: usize) -> String {
    match segment_at(word, caret) {
        Some((start, end)) => format!(
            "caret {caret} in {word}, segment {} ({start}..{end})",
            char_slice(word, start, end)
        ),
        None => format!("caret {caret} in {word}, no segment"),
    }
}

/// Whether the character at `index` begins a new part instead of continuing.
fn starts_new_part(chars: &[char], index: usize) -> bool {
    let prev = chars[index - 1];
    let current = chars[index];
    if (prev.is_lowercase() || prev.is_ascii_digit()) && current.is_uppercase() {
        return true;
    }
    // An uppercase run ends where Upper+lower starts: HTTPServer -> HTTP|Server.
    if prev.is_uppercase()
        && current.is_uppercase()
        && chars
            .get(index + 1)
            .map_or(false, |&next| next.is_lowercase())
    {
        return true;
    }
    // Digits are their own part: Value2, and 2 in foo2bar.
    prev.is_alphanumeric()
        && current.is_alphanumeric()
        && prev.is_ascii_digit() != current.is_ascii_digit()
}

/// `_` and `-` join nothing: they are the snake_case separators.
fn is_separator(c: char) -> bool {
    c == '_' || c == '-'
}

/// The `[start, end)` character range of `word` as an owned string.
fn char_slice(word: &str, start: usize, end: usize) -> String {
    word.chars()
        .skip(start)
        .take(end.saturating_sub(start))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_camel_case() {
        assert_eq!(
            segments("myHTTPValue2"),
            vec![(0, 2), (2, 6), (6, 11), (11, 12)]
        );
    }

    #[test]
    fn segments_pascal_with_acronym_run() {
        assert_eq!(segments("HTTPServer"), vec![(0, 4), (4, 10)]);
        assert_eq!(
            segments("XMLHttpRequest"),
            vec![(0, 3), (3, 7), (7, 14)]
        );
    }

    #[test]
    fn segments_snake_case() {
        assert_eq!(segments("foo_bar"), vec![(0, 3), (4, 7)]);
        assert_eq!(segments("_foo--bar_"), vec![(1, 4), (6, 9)]);
    }

    #[test]
    fn segments_digit_parts() {
        assert_eq!(segments("foo2bar"), vec![(0, 3), (3, 4), (4, 7)]);
        assert_eq!(segments("abc123def"), vec![(0, 3), (3, 6), (6, 9)]);
    }

    #[test]
    fn next_segment_moves_forward() {
        assert_eq!(next_segment("myHTTPValue", 3), 6);
        assert_eq!(next_segment("myHTTPValue", 0), 2);
        assert_eq!(next_segment("foo_bar", 1), 4);
    }

    #[test]
    fn next_segment_at_end_stays_at_end() {
        assert_eq!(next_segment("myHTTPValue", 11), 11);
        assert_eq!(next_segment("", 0), 0);
    }

    #[test]
    fn prev_segment_moves_backward() {
        assert_eq!(prev_segment("myHTTPValue", 8), 6);
        assert_eq!(prev_segment("myHTTPValue", 3), 2);
        assert_eq!(prev_segment("foo_bar", 5), 4);
    }

    #[test]
    fn prev_segment_at_start_stays_at_start() {
        assert_eq!(prev_segment("myHTTPValue", 0), 0);
        assert_eq!(prev_segment("", 0), 0);
    }

    #[test]
    fn segment_at_caret() {
        assert_eq!(segment_at("myHTTPValue", 3), Some((2, 6)));
        assert_eq!(segment_at("myHTTPValue", 0), Some((0, 2)));
        assert_eq!(segment_at("myHTTPValue", 11), None);
        assert_eq!(segment_at("foo_bar", 3), None);
    }

    #[test]
    fn is_boundary_pairs() {
        assert!(is_boundary('a', 'B'));
        assert!(is_boundary('1', 'B'));
        assert!(is_boundary('_', 'a'));
        assert!(is_boundary('a', '-'));
        assert!(is_boundary('a', '1'));
        assert!(is_boundary('1', 'a'));
        assert!(!is_boundary('a', 'b'));
        assert!(!is_boundary('B', 'a'));
        assert!(!is_boundary('A', 'B'));
    }

    #[test]
    fn summary_reports_segment() {
        assert_eq!(
            summary("myHTTPValue", 3),
            "caret 3 in myHTTPValue, segment HTTP (2..6)"
        );
        assert_eq!(summary("", 0), "caret 0 in , no segment");
    }

    #[test]
    fn empty_word_has_no_segments() {
        assert!(segments("").is_empty());
        assert_eq!(next_segment("", 0), 0);
        assert_eq!(prev_segment("", 0), 0);
        assert_eq!(segment_at("", 0), None);
    }

    #[test]
    fn offsets_are_char_offsets() {
        // "café" is 4 characters but 5 bytes; Bar starts at character 4.
        assert_eq!(segments("caféBar"), vec![(0, 4), (4, 7)]);
    }
}
