//! Show invisible whitespace (RS-038).
//!
//! The editor never edits the buffer to display whitespace: it keeps the text
//! and overlays a marker on each invisible character. This module is that
//! model. It walks the text once and reports every space, tab, non-breaking
//! space and line break with its byte range, 0-based line and tab-expanded
//! column, and it can render the marked text for previews and tests.
//!
//! It is pure text analysis - no egui, no syntax tree - so a space inside a
//! string literal is marked exactly like a space in code. Byte offsets always
//! land on character boundaries, `\r\n` counts as one line break, and a lone
//! `\r` (old Mac ending) is a line break too. Every entry point accepts
//! arbitrary `&str` input and never panics: a zero tab width is treated as one
//! and a huge width saturates instead of overflowing.
//!
//! Marker glyphs follow the common editor convention: `·` for a space, `→`
//! for a tab (padded to its tab stop when rendered), and `¶` for a line end.

use std::ops::Range;

/// An invisible character the editor can mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerKind {
    /// An ordinary space, U+0020.
    Space,
    /// A horizontal tab, U+0009.
    Tab,
    /// `\n`, `\r\n` or a lone `\r`.
    LineBreak,
    /// A no-break space, U+00A0.
    NoBreakSpace,
}

impl MarkerKind {
    /// The character drawn as the marker.
    ///
    /// A tab renders as an arrow plus padding (see [`render`]); a no-break
    /// space shares the space dot but keeps its own kind so callers can style
    /// it differently.
    pub fn symbol(self) -> char {
        match self {
            MarkerKind::Space => '·',
            MarkerKind::Tab => '→',
            MarkerKind::LineBreak => '¶',
            MarkerKind::NoBreakSpace => '·',
        }
    }

    /// Whether this marker stands for a line terminator.
    pub fn is_line_break(self) -> bool {
        self == MarkerKind::LineBreak
    }
}

/// One invisible character, or one `\r\n` pair, in the source text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Marker {
    /// Byte offset of the character in the source text.
    pub offset: usize,
    /// Byte length: the character's UTF-8 length, or 2 for `\r\n`.
    pub len: usize,
    /// What the character is.
    pub kind: MarkerKind,
    /// 0-based line the marker starts on.
    pub line: usize,
    /// Tab-expanded visual column where the marker starts.
    pub column: usize,
}

impl Marker {
    /// Byte range of the marker in the source text.
    pub fn range(&self) -> Range<usize> {
        self.offset..self.offset + self.len
    }
}

/// Which markers to produce and how wide a tab is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Mark ordinary spaces and no-break spaces.
    pub spaces: bool,
    /// Mark tabs.
    pub tabs: bool,
    /// Mark line breaks.
    pub line_breaks: bool,
    /// Distance between tab stops; clamped to 1..=64 when used.
    pub tab_width: usize,
}

impl Settings {
    /// Everything on with a four-column tab stop.
    pub const ALL: Settings = Settings {
        spaces: true,
        tabs: true,
        line_breaks: true,
        tab_width: 4,
    };

    /// No markers at all; [`render`] then returns the text unchanged.
    pub const NONE: Settings = Settings {
        spaces: false,
        tabs: false,
        line_breaks: false,
        tab_width: 4,
    };

    /// The same settings with another tab width (clamped when used).
    pub fn with_tab_width(mut self, width: usize) -> Self {
        self.tab_width = width;
        self
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings::ALL
    }
}

/// Widest tab stop the editor honours; anything larger is meaningless on
/// screen and would let a hostile setting cost unbounded padding.
const MAX_TAB_WIDTH: usize = 64;

/// Effective tab width: 0 collapses to 1 and huge values cap at the maximum.
fn effective_tab_width(width: usize) -> usize {
    width.clamp(1, MAX_TAB_WIDTH)
}

/// Column of the next tab stop after `column`.
///
/// Saturating rather than wrapping: `tab_width` comes from user settings and
/// is clamped first, but a column near `usize::MAX` must still not panic.
fn next_stop(column: usize, tab_width: usize) -> usize {
    let width = effective_tab_width(tab_width);
    column.saturating_add(width - column % width)
}

/// Every invisible character in `text` that `settings` asks for.
///
/// The result is ordered by offset and the markers never overlap. A line break
/// is reported at the end of the line it terminates, `\r\n` as one marker of
/// length 2, and the column is tab-expanded using `settings.tab_width`.
pub fn markers(text: &str, settings: Settings) -> Vec<Marker> {
    let mut out = Vec::new();
    let mut line = 0usize;
    let mut column = 0usize;
    let mut chars = text.char_indices().peekable();
    while let Some((offset, ch)) = chars.next() {
        match ch {
            ' ' => {
                if settings.spaces {
                    out.push(Marker {
                        offset,
                        len: 1,
                        kind: MarkerKind::Space,
                        line,
                        column,
                    });
                }
                column += 1;
            }
            '\u{00A0}' => {
                if settings.spaces {
                    out.push(Marker {
                        offset,
                        len: ch.len_utf8(),
                        kind: MarkerKind::NoBreakSpace,
                        line,
                        column,
                    });
                }
                column += 1;
            }
            '\t' => {
                if settings.tabs {
                    out.push(Marker {
                        offset,
                        len: 1,
                        kind: MarkerKind::Tab,
                        line,
                        column,
                    });
                }
                column = next_stop(column, settings.tab_width);
            }
            '\r' => {
                // CRLF is one line terminator, not two.
                let len = match chars.peek() {
                    Some(&(next, '\n')) if next == offset + 1 => {
                        chars.next();
                        2
                    }
                    _ => 1,
                };
                if settings.line_breaks {
                    out.push(Marker {
                        offset,
                        len,
                        kind: MarkerKind::LineBreak,
                        line,
                        column,
                    });
                }
                line += 1;
                column = 0;
            }
            '\n' => {
                if settings.line_breaks {
                    out.push(Marker {
                        offset,
                        len: 1,
                        kind: MarkerKind::LineBreak,
                        line,
                        column,
                    });
                }
                line += 1;
                column = 0;
            }
            _ => column += 1,
        }
    }
    out
}

/// [`markers`] with [`Settings::default`].
pub fn markers_all(text: &str) -> Vec<Marker> {
    markers(text, Settings::default())
}

/// Advance `column` over ordinary text, honouring tabs and line breaks.
fn advance(text: &str, mut column: usize, tab_width: usize) -> usize {
    for ch in text.chars() {
        match ch {
            '\n' | '\r' => column = 0,
            '\t' => column = next_stop(column, tab_width),
            _ => column += 1,
        }
    }
    column
}

/// Draw `text` with a marker over each invisible character.
///
/// Spaces become `·`, a tab becomes `→` padded with spaces to its tab stop so
/// following text stays aligned, and a line break becomes `¶`. Disabled
/// markers leave the original characters untouched, so
/// `render(text, Settings::NONE)` round-trips exactly.
pub fn render(text: &str, settings: Settings) -> String {
    let mut out = String::with_capacity(text.len());
    let mut copied = 0usize;
    let mut column = 0usize;
    for marker in markers(text, settings) {
        let chunk = &text[copied..marker.offset];
        out.push_str(chunk);
        column = advance(chunk, column, settings.tab_width);
        match marker.kind {
            MarkerKind::Tab => {
                out.push('→');
                let target = next_stop(column, settings.tab_width);
                column += 1;
                while column < target {
                    out.push(' ');
                    column += 1;
                }
            }
            MarkerKind::LineBreak => {
                out.push('¶');
                column = 0;
            }
            MarkerKind::Space | MarkerKind::NoBreakSpace => {
                out.push('·');
                column += 1;
            }
        }
        copied = marker.offset + marker.len;
    }
    out.push_str(&text[copied..]);
    out
}

/// [`render`] with [`Settings::default`].
pub fn render_all(text: &str) -> String {
    render(text, Settings::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KOTLIN: &str = "fun main() {\n\tval x = 1\r\n\tprintln(x)\n}\n";

    /// The source text a marker covers; also proves the range is splittable.
    fn slice<'a>(text: &'a str, marker: &Marker) -> &'a str {
        &text[marker.range()]
    }

    #[test]
    fn empty_text_has_no_markers() {
        assert!(markers_all("").is_empty());
        assert_eq!(render_all(""), "");
    }

    #[test]
    fn plain_text_has_no_markers() {
        assert!(markers_all("abc").is_empty());
        assert_eq!(render_all("abc"), "abc");
    }

    #[test]
    fn kotlin_sample_reports_every_invisible_character() {
        // 2 spaces + 1 newline, tab + 3 spaces + CRLF, tab + newline, newline.
        let found = markers_all(KOTLIN);
        assert_eq!(found.len(), 11);
        assert_eq!(
            found
                .iter()
                .filter(|m| m.kind == MarkerKind::Space)
                .count(),
            5
        );
        assert_eq!(
            found.iter().filter(|m| m.kind == MarkerKind::Tab).count(),
            2
        );
        assert_eq!(
            found
                .iter()
                .filter(|m| m.kind == MarkerKind::LineBreak)
                .count(),
            4
        );
        // The first space is the one in `fun main`.
        assert_eq!(found[0].offset, 3);
        assert_eq!(found[0].line, 0);
        assert_eq!(found[0].column, 3);
    }

    #[test]
    fn every_marker_slice_matches_its_kind() {
        for marker in markers_all(KOTLIN) {
            let source = slice(KOTLIN, &marker);
            match marker.kind {
                MarkerKind::Space => assert_eq!(source, " "),
                MarkerKind::Tab => assert_eq!(source, "\t"),
                MarkerKind::LineBreak => assert!(source == "\n" || source == "\r\n"),
                MarkerKind::NoBreakSpace => assert_eq!(source, "\u{00A0}"),
            }
        }
    }

    #[test]
    fn crlf_is_one_marker_of_length_two() {
        let text = "a\r\nb";
        let found = markers_all(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, MarkerKind::LineBreak);
        assert_eq!(found[0].offset, 1);
        assert_eq!(found[0].len, 2);
        assert_eq!(slice(text, &found[0]), "\r\n");
    }

    #[test]
    fn lone_cr_is_a_line_break() {
        let text = "a\rb";
        let found = markers_all(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].offset, 1);
        assert_eq!(found[0].len, 1);
    }

    #[test]
    fn mixed_endings_increment_the_line_once_each() {
        let text = "a\r\nb\rc\nd";
        let found = markers_all(text);
        let lines: Vec<usize> = found.iter().map(|m| m.line).collect();
        assert_eq!(lines, vec![0, 1, 2]);
        assert_eq!(found[0].offset, 1);
        assert_eq!(found[1].offset, 4);
        assert_eq!(found[2].offset, 6);
    }

    #[test]
    fn columns_are_tab_expanded() {
        let text = "a\tb\tc";
        let four = markers(text, Settings::default().with_tab_width(4));
        assert_eq!(four[0].column, 1);
        assert_eq!(four[1].column, 5);
        let eight = markers(text, Settings::default().with_tab_width(8));
        assert_eq!(eight[0].column, 1);
        assert_eq!(eight[1].column, 9);
    }

    #[test]
    fn disabling_tabs_still_advances_columns() {
        let settings = Settings {
            tabs: false,
            ..Settings::default()
        };
        // The space after the (unmarked) tab must already be at column 4.
        let found = markers("a\t b", settings);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, MarkerKind::Space);
        assert_eq!(found[0].column, 4);
    }

    #[test]
    fn zero_tab_width_behaves_as_one() {
        let found = markers("a\tb", Settings::default().with_tab_width(0));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].column, 1);
    }

    #[test]
    fn huge_tab_width_saturates_without_panicking() {
        let found = markers("a\tb", Settings::default().with_tab_width(usize::MAX));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].column, 1);
        // Rendering must stay bounded too: the width caps at 64.
        assert_eq!(
            render("a\tb", Settings::default().with_tab_width(usize::MAX)),
            format!("a→{}b", " ".repeat(62))
        );
    }

    #[test]
    fn spaces_can_be_disabled() {
        let settings = Settings {
            spaces: false,
            ..Settings::default()
        };
        let kinds: Vec<MarkerKind> = markers("a b\tc\n", settings).iter().map(|m| m.kind).collect();
        assert_eq!(kinds, vec![MarkerKind::Tab, MarkerKind::LineBreak]);
    }

    #[test]
    fn line_breaks_can_be_disabled() {
        let settings = Settings {
            line_breaks: false,
            ..Settings::default()
        };
        let kinds: Vec<MarkerKind> = markers("a\nb\tc", settings).iter().map(|m| m.kind).collect();
        assert_eq!(kinds, vec![MarkerKind::Tab]);
    }

    #[test]
    fn none_settings_render_is_the_identity() {
        for text in ["", "a b\tc\r\nd", "héllo 🌍\r\n", "  \t\r\n"] {
            assert_eq!(render(text, Settings::NONE), text);
        }
    }

    #[test]
    fn render_marks_spaces_and_line_breaks() {
        assert_eq!(render_all("a b\n"), "a·b¶");
        assert_eq!(render_all("a b\r\nc"), "a·b¶c");
    }

    #[test]
    fn render_expands_tabs_to_the_next_stop() {
        assert_eq!(render("a\tb", Settings::default().with_tab_width(4)), "a→  b");
        assert_eq!(render("a\tb", Settings::default().with_tab_width(1)), "a→b");
        // At a tab stop the arrow occupies the first column of the next stop.
        assert_eq!(
            render("abcd\tx", Settings::default().with_tab_width(4)),
            "abcd→   x"
        );
    }

    #[test]
    fn no_break_space_is_its_own_kind() {
        let text = "a\u{00A0}b";
        let found = markers_all(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, MarkerKind::NoBreakSpace);
        assert_eq!(found[0].offset, 1);
        assert_eq!(found[0].len, 2);
        assert_eq!(slice(text, &found[0]), "\u{00A0}");
        assert_eq!(render_all(text), "a·b");
    }

    #[test]
    fn multibyte_text_keeps_offsets_on_char_boundaries() {
        let text = "héllo 🌍\twörld";
        for marker in markers_all(text) {
            assert!(text.is_char_boundary(marker.offset));
            assert!(text.is_char_boundary(marker.offset + marker.len));
        }
        let tab = markers_all(text)
            .into_iter()
            .find(|m| m.kind == MarkerKind::Tab)
            .unwrap();
        assert_eq!(slice(text, &tab), "\t");
        // h é l l o space 🌍 = 7 characters, so the tab starts at column 7.
        assert_eq!(tab.column, 7);
    }

    #[test]
    fn markers_are_ordered_and_do_not_overlap() {
        let found = markers_all(KOTLIN);
        for pair in found.windows(2) {
            assert!(pair[0].offset + pair[0].len <= pair[1].offset);
        }
    }

    #[test]
    fn control_characters_do_not_panic() {
        // NUL, bell, BOM, the Unicode line/paragraph separators and a lone
        // surrogate-adjacent replacement char are all ordinary text here.
        let text = "\u{0000}\u{0007}\u{FEFF}\u{2028}\u{2029}\u{FFFD} \t\r\n";
        let found = markers_all(text);
        assert_eq!(found.len(), 3);
        let rendered = render_all(text);
        assert!(!rendered.is_empty());
    }

    #[test]
    fn only_whitespace_is_handled() {
        let text = " \t\r\n ";
        let found = markers_all(text);
        assert_eq!(found.len(), 4);
        assert_eq!(found.last().unwrap().line, 1);
        assert_eq!(render_all(text), "·→  ¶·");
    }

    #[test]
    fn line_and_column_track_the_kotlin_sample() {
        let found = markers_all(KOTLIN);
        // First line: two spaces, then the newline just past `{`.
        assert_eq!((found[0].line, found[0].column), (0, 3));
        assert_eq!((found[1].line, found[1].column), (0, 10));
        assert_eq!((found[2].line, found[2].column), (0, 12));
        // Second line starts with a tab at column 0.
        assert_eq!((found[3].line, found[3].column), (1, 0));
        // `val` sits at columns 4..7, so the space after it is column 7.
        assert_eq!((found[4].line, found[4].column), (1, 7));
        // The CRLF closes the line after `val x = 1`.
        assert_eq!((found[7].line, found[7].column), (1, 13));
    }
}
