//! Hard wrapping and unwrapping of long lines (the "Wrap" text transform).
//!
//! Everything here counts characters, never bytes: a line limit is what the
//! user sees in the editor, and slicing at byte offsets is the usual way
//! string helpers panic on non-ASCII text. Line breaks are read in both LF
//! and CRLF form and always emitted as LF, the form the editor buffer keeps.

/// Hard-wrap `text` so no line is wider than `width` characters.
///
/// Existing line breaks are kept, so wrapping a selection never merges
/// paragraphs. Lines that already fit are copied verbatim, spacing included;
/// longer lines are broken at spaces, filling each line as far as it goes.
/// A word longer than `width` is never split - it overflows its line, because
/// chopping a word in the middle is worse than one wide line.
pub fn wrap(text: &str, width: usize) -> String {
    // Zero would mean a break at every character; one is the useful floor.
    let width = width.max(1);
    let mut out = String::with_capacity(text.len());
    for (index, raw) in text.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        // A CRLF break carries a stray CR once split on LF; drop it so the
        // line content (and any width comparison) is the visible text only.
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        wrap_line(line, width, &mut out);
    }
    out
}

/// Wrap one line into `out`; the caller owns the line break before it.
fn wrap_line(line: &str, width: usize, out: &mut String) {
    if line.chars().count() <= width {
        out.push_str(line);
        return;
    }
    let mut column = 0;
    let mut wrote_word = false;
    for word in line.split_whitespace() {
        let len = word.chars().count();
        if !wrote_word {
            out.push_str(word);
            column = len;
            wrote_word = true;
        } else if column + 1 + len <= width {
            out.push(' ');
            out.push_str(word);
            column += 1 + len;
        } else {
            out.push('\n');
            out.push_str(word);
            column = len;
        }
    }
    // Only whitespace: there is no space to break at, so keep the line shape
    // instead of collapsing it to nothing.
    if !wrote_word {
        out.push_str(line);
    }
}

/// Join the lines of each paragraph back into one line.
///
/// Consecutive non-empty lines become one line joined with single spaces.
/// Blank lines separate paragraphs and survive as a single empty line, no
/// matter how many were typed. Line edges are trimmed because that whitespace
/// only positioned the line; leading and trailing blank lines are dropped.
pub fn unwrap(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut started = false;
    // A blank line was seen after the last text, so the next text starts a
    // new paragraph rather than continuing the current line.
    let mut gap = false;
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw).trim();
        if line.is_empty() {
            gap = started;
        } else if !started {
            out.push_str(line);
            started = true;
            gap = false;
        } else if gap {
            // Two breaks: end the paragraph line, then keep the blank one.
            out.push_str("\n\n");
            out.push_str(line);
            gap = false;
        } else {
            out.push(' ');
            out.push_str(line);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_line_untouched() {
        // Verbatim, including the double space: fitting lines are not reflowed.
        assert_eq!(wrap("short  line", 20), "short  line");
        assert_eq!(wrap("", 10), "");
    }

    #[test]
    fn long_line_splits_into_several() {
        assert_eq!(
            wrap("the quick brown fox jumps over the lazy dog", 10),
            "the quick\nbrown fox\njumps over\nthe lazy\ndog"
        );
    }

    #[test]
    fn word_longer_than_width_stays_whole() {
        assert_eq!(wrap("hi abcdefghij ok", 4), "hi\nabcdefghij\nok");
    }

    #[test]
    fn exact_width_boundary() {
        // Exactly `width` fits on one line...
        assert_eq!(wrap("abcd", 4), "abcd");
        // ...and a line that fills to exactly `width` is broken after it.
        assert_eq!(wrap("ab cd ef", 5), "ab cd\nef");
    }

    #[test]
    fn paragraph_preservation() {
        // wrap keeps the blank line, unwrap gives it back.
        let text = "one two three\n\nfour five six";
        assert_eq!(wrap(text, 40), text);
        assert_eq!(unwrap(text), text);
        assert_eq!(
            unwrap("one two\nthree\n\nfour five\nsix"),
            "one two three\n\nfour five six"
        );
        // Several blank lines are still one paragraph gap.
        assert_eq!(unwrap("a\nb\n\n\nc"), "a b\n\nc");
    }

    #[test]
    fn crlf_input_normalized_to_lf() {
        assert_eq!(wrap("aaa bbb\r\nccc", 3), "aaa\nbbb\nccc");
        assert_eq!(unwrap("a\r\nb\r\n\r\nc\r\nd"), "a b\n\nc d");
    }

    #[test]
    fn unicode_text_counts_chars() {
        // Each word is exactly `width` chars; byte lengths would not fit.
        assert_eq!(wrap("héllo wörld", 5), "héllo\nwörld");
        assert_eq!(wrap("日本語 日本語", 3), "日本語\n日本語");
        assert_eq!(unwrap("héllo\nwörld"), "héllo wörld");
    }

    #[test]
    fn width_zero_clamps_to_one() {
        // Width 0 behaves like width 1: words still stay unbroken.
        assert_eq!(wrap("ab cd", 0), "ab\ncd");
        assert_eq!(wrap("abc", 0), "abc");
    }
}
