//! Overwrite-mode editing: type over existing text, or insert normally.
//!
//! The editor toggles between insert and overwrite with the Insert key. These
//! helpers keep that logic in one place and speak character offsets, never
//! byte offsets: the caret is measured in characters, and byte indexing would
//! panic on non-ASCII text.

/// Flip between insert and overwrite mode.
pub fn toggle(overwrite: bool) -> bool {
    !overwrite
}

/// Replace the character at `caret` with `ch` and advance the caret.
///
/// At (or past) the end of the text there is nothing to replace, so the
/// character is appended instead. That fallback is what lets overwrite mode
/// keep growing once the caret reaches the end of the line.
pub fn replace_at(text: &str, caret: usize, ch: char) -> (String, usize) {
    let mut chars: Vec<char> = text.chars().collect();
    // Clamp so a stale caret still lands somewhere sensible instead of panicking.
    let at = caret.min(chars.len());
    if at == chars.len() {
        chars.push(ch);
    } else {
        chars[at] = ch;
    }
    (chars.into_iter().collect(), at + 1)
}

/// Type `ch` at `caret`, either inserting it or overwriting what is there.
pub fn type_char(text: &str, caret: usize, overwrite: bool, ch: char) -> (String, usize) {
    if overwrite {
        return replace_at(text, caret, ch);
    }
    let mut chars: Vec<char> = text.chars().collect();
    let at = caret.min(chars.len());
    chars.insert(at, ch);
    (chars.into_iter().collect(), at + 1)
}

/// Type a whole string one character at a time.
///
/// Each character goes through [`type_char`] with the caret left by the
/// previous one, so overwrite mode consumes existing text first and then
/// appends once the caret passes the end.
pub fn type_text(text: &str, caret: usize, overwrite: bool, input: &str) -> (String, usize) {
    let mut current = text.to_string();
    let mut pos = caret;
    for ch in input.chars() {
        let (next, next_pos) = type_char(&current, pos, overwrite, ch);
        current = next;
        pos = next_pos;
    }
    (current, pos)
}

/// Short label the status bar shows for the current mode.
pub fn status_label(overwrite: bool) -> &'static str {
    if overwrite {
        "OVR"
    } else {
        "INS"
    }
}

/// Human-readable one-liner for the mode.
pub fn summary(overwrite: bool) -> String {
    if overwrite {
        "overwrite mode on".to_string()
    } else {
        "insert mode".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_flips_both_ways() {
        assert!(toggle(false));
        assert!(!toggle(true));
    }

    #[test]
    fn replace_at_overwrites_the_middle() {
        assert_eq!(replace_at("abc", 1, 'X'), ("aXc".to_string(), 2));
        // Character offsets, not byte offsets.
        assert_eq!(replace_at("héllo", 1, 'X'), ("hXllo".to_string(), 2));
    }

    #[test]
    fn replace_at_the_end_inserts() {
        assert_eq!(replace_at("abc", 3, 'd'), ("abcd".to_string(), 4));
        // A caret past the end is clamped and still appends.
        assert_eq!(replace_at("abc", 99, 'd'), ("abcd".to_string(), 4));
    }

    #[test]
    fn type_char_inserts_when_not_overwriting() {
        assert_eq!(type_char("ac", 1, false, 'b'), ("abc".to_string(), 2));
    }

    #[test]
    fn type_char_overwrites_when_asked() {
        assert_eq!(type_char("abc", 1, true, 'X'), ("aXc".to_string(), 2));
    }

    #[test]
    fn type_text_overwrite_keeps_growing_past_the_end() {
        // Input is longer than the text: overwrite consumes the rest, then appends.
        assert_eq!(type_text("ab", 0, true, "XYZ"), ("XYZ".to_string(), 3));
        assert_eq!(
            type_text("abcd", 2, true, "WXYZ"),
            ("abWXYZ".to_string(), 6)
        );
    }

    #[test]
    fn type_text_inserts_all_input() {
        // Insertion shifts the existing tail right instead of consuming it.
        assert_eq!(type_text("ac", 1, false, "bd"), ("abdc".to_string(), 3));
        assert_eq!(type_text("", 0, false, "hi"), ("hi".to_string(), 2));
    }

    #[test]
    fn status_labels_name_the_mode() {
        assert_eq!(status_label(true), "OVR");
        assert_eq!(status_label(false), "INS");
    }

    #[test]
    fn summary_describes_the_mode() {
        assert_eq!(summary(true), "overwrite mode on");
        assert_eq!(summary(false), "insert mode");
    }

    #[test]
    fn empty_text_is_just_insertion() {
        assert_eq!(replace_at("", 0, 'a'), ("a".to_string(), 1));
        assert_eq!(type_char("", 0, true, 'a'), ("a".to_string(), 1));
        assert_eq!(type_text("", 0, true, "hi"), ("hi".to_string(), 2));
    }
}
