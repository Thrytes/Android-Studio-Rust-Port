//! Show invisible whitespace in the editor (parity catalog RS-038).
//!
//! A space and a tab are different characters but look alike, so the editor
//! can draw a glyph on each: `·` for a space, `→` for a tab and `␣` for any
//! other whitespace, line endings included. The mapping is one character to
//! one character, which keeps column positions stable when the rendered line
//! is measured for the caret and selection.

/// Glyph drawn over a space.
pub const SPACE: char = '·';
/// Glyph drawn over a tab.
pub const TAB: char = '→';
/// Glyph drawn over any other whitespace character.
pub const OTHER: char = '␣';

/// Replace invisible whitespace in `line` with visible glyphs.
///
/// Every input character produces exactly one output character, so a caller
/// can still map a rendered column back to the source column.
pub fn render(line: &str) -> String {
    line.chars()
        .map(|ch| match ch {
            ' ' => SPACE,
            '\t' => TAB,
            other if other.is_whitespace() => OTHER,
            other => other,
        })
        .collect()
}

/// Whether `text` has no whitespace that [`render`] would replace.
///
/// The empty string qualifies: there is nothing invisible in it.
pub fn visible_only(text: &str) -> bool {
    !text.chars().any(char::is_whitespace)
}

/// The state after the Toggle Invisible Whitespace action.
pub fn toggle(enabled: bool) -> bool {
    !enabled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_spaces_and_tabs() {
        assert_eq!(render("a b\tc"), "a·b→c");
    }

    #[test]
    fn renders_line_endings_and_other_whitespace() {
        assert_eq!(render("a\nb\r\nc\u{2003}d"), "a␣b␣␣c␣d");
    }

    #[test]
    fn leaves_visible_text_alone() {
        assert_eq!(render("héllo_世界"), "héllo_世界");
        assert_eq!(render(""), "");
    }

    #[test]
    fn render_is_one_character_per_input_character() {
        let line = " \t\n x";
        assert_eq!(render(line).chars().count(), line.chars().count());
    }

    #[test]
    fn visible_only_rejects_any_whitespace() {
        assert!(visible_only("abc"));
        assert!(visible_only(""));
        assert!(!visible_only("a b"));
        assert!(!visible_only("a\tb"));
        assert!(!visible_only("a\nb"));
    }

    #[test]
    fn toggle_flips_the_setting() {
        assert!(toggle(false));
        assert!(!toggle(true));
    }
}
