//! Color markers for the editor gutter.
//!
//! Android Studio draws a small swatch in the gutter next to color literals
//! (`#RRGGBB`, `0xAARRGGBB`, ...). This module finds those literals and turns
//! them into spans the gutter can render.
//!
//! Everything is char based: the editor reports character offsets, and byte
//! slicing is the usual way such helpers panic on non-ASCII lines.

/// One recognized color literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorSpan {
    /// Character offset of the first char (the `#` or the `0` of `0x`).
    pub start: usize,
    /// Character offset one past the last char.
    pub end: usize,
    /// The literal exactly as written, prefix included.
    pub text: String,
    /// Red, green, blue, alpha; alpha is 0xFF when the literal omits it.
    pub rgba: (u8, u8, u8, u8),
}

/// Find every color literal in `text`, in source order.
pub fn colors(text: &str) -> Vec<ColorSpan> {
    let chars: Vec<char> = text.chars().collect();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let prefix = if chars[i] == '#' {
            1
        } else if chars[i] == '0' && chars.get(i + 1).is_some_and(|c| *c == 'x' || *c == 'X') {
            2
        } else {
            i += 1;
            continue;
        };

        // A marker glued to a preceding word char (`foo#123`, `_0x123456`) is
        // part of an identifier, not a color.
        if i > 0 && is_word_char(chars[i - 1]) {
            i += 1;
            continue;
        }

        // Consume the whole hex run first: a longer run (`#123456789`) must be
        // rejected as a whole instead of silently matching its first 8 digits.
        let digits_start = i + prefix;
        let mut end = digits_start;
        while end < chars.len() && chars[end].is_ascii_hexdigit() {
            end += 1;
        }
        let digits = &chars[digits_start..end];
        // `#RGB` shorthand exists, `0xRGB` does not.
        let valid_len = match prefix {
            1 => matches!(digits.len(), 3 | 6 | 8),
            _ => matches!(digits.len(), 6 | 8),
        };
        // Same idea on the right: `#123xyz` is not a color, because the run is
        // followed by more word chars.
        let bounded = end == chars.len() || !is_word_char(chars[end]);

        if valid_len && bounded {
            if let Some(rgba) = rgba_for(digits) {
                spans.push(ColorSpan {
                    start: i,
                    end,
                    text: chars[i..end].iter().collect(),
                    rgba,
                });
                // No marker can start inside a hex run, so skip it entirely.
                i = end;
                continue;
            }
        }
        i += 1;
    }
    spans
}

/// The color span containing character `offset`, if any.
pub fn color_at(text: &str, offset: usize) -> Option<ColorSpan> {
    // Spans are half open: `start <= offset < end`, so the offset right after
    // a literal is a miss.
    colors(text)
        .into_iter()
        .find(|span| span.start <= offset && offset < span.end)
}

/// Normalize a color literal to `#AARRGGBB`, with `alpha` as the alpha byte.
///
/// Accepts the same forms as [`colors`]. A literal that already carries an
/// alpha byte is overridden: the picker's chosen transparency always wins.
/// Returns `None` when `hex` is not exactly one color literal.
pub fn argb(hex: &str, alpha: u8) -> Option<String> {
    let span = whole_color(hex)?;
    let (r, g, b, _) = span.rgba;
    Some(format!("#{:02X}{:02X}{:02X}{:02X}", alpha, r, g, b))
}

/// Replace the first color literal on 1-based `line` with `hex`.
///
/// Only the literal itself changes: indentation, comments and the line ending
/// stay as written, and other lines are untouched. `hex` must be one complete
/// color literal (use [`argb`] to normalize a picked value first). Returns
/// `None` for a bad line number, an invalid `hex`, or a line without a color.
pub fn write_back(text: &str, line: usize, hex: &str) -> Option<String> {
    whole_color(hex)?;
    let index = line.checked_sub(1)?;
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let target = lines.get(index)?;
    let span = colors(target).into_iter().next()?;
    let chars: Vec<char> = target.chars().collect();
    let mut replaced = String::with_capacity(target.len() + hex.len());
    replaced.extend(&chars[..span.start]);
    replaced.push_str(hex);
    replaced.extend(&chars[span.end..]);
    lines[index] = replaced;
    Some(lines.join("\n"))
}

/// The color under the caret: `(start, end, literal)` at char `offset`.
///
/// Same half-open rule as [`color_at`]: the offset must be inside the literal,
/// not one past it. The value is the literal as written, so it can be fed back
/// to [`write_back`].
pub fn token_at(text: &str, offset: usize) -> Option<(usize, usize, String)> {
    let span = color_at(text, offset)?;
    Some((span.start, span.end, span.text))
}

/// A one-line before/after summary, e.g. `#FF6200EE -> #FF00FF00`.
///
/// The first color of each side is normalized to ARGB; a side without a color
/// is shown trimmed as-is.
pub fn summary(before: &str, after: &str) -> String {
    format!("{} -> {}", describe(before), describe(after))
}

/// One side of [`summary`]: the first color normalized, or the trimmed text.
fn describe(text: &str) -> String {
    match colors(text).into_iter().next() {
        Some(span) => match argb(&span.text, span.rgba.3) {
            Some(value) => value,
            None => span.text,
        },
        None => text.trim().to_string(),
    }
}

/// The single color literal that is exactly all of `text`, if any.
fn whole_color(text: &str) -> Option<ColorSpan> {
    let mut spans = colors(text);
    if spans.len() != 1 {
        return None;
    }
    let span = spans.remove(0);
    if span.start == 0 && span.end == text.chars().count() {
        Some(span)
    } else {
        None
    }
}

/// Whether `c` counts as a word char for the boundary check.
///
/// Mirrors the `\b` the IDE's own matcher relies on: alphanumerics plus `_`.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Decode the hex digits of a literal into RGBA.
fn rgba_for(digits: &[char]) -> Option<(u8, u8, u8, u8)> {
    match digits.len() {
        // #RGB expands each digit: #F80 is #FF8800.
        3 => Some((
            hex(digits[0]) * 17,
            hex(digits[1]) * 17,
            hex(digits[2]) * 17,
            0xFF,
        )),
        // #RRGGBB / 0xRRGGBB: alpha is implicit.
        6 => Some((byte(digits, 0), byte(digits, 2), byte(digits, 4), 0xFF)),
        // #AARRGGBB / 0xAARRGGBB: alpha comes first.
        8 => Some((
            byte(digits, 2),
            byte(digits, 4),
            byte(digits, 6),
            byte(digits, 0),
        )),
        _ => None,
    }
}

/// One hex digit as a number. Callers only pass `is_ascii_hexdigit` chars.
fn hex(c: char) -> u8 {
    c.to_digit(16).expect("hex digit") as u8
}

/// Two hex digits starting at `at` as one byte.
fn byte(digits: &[char], at: usize) -> u8 {
    hex(digits[at]) * 16 + hex(digits[at + 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The single span of `text`, or panic - keeps the form tests short.
    fn only(text: &str) -> ColorSpan {
        let mut spans = colors(text);
        assert_eq!(spans.len(), 1, "expected one span in {text:?}: {spans:?}");
        spans.remove(0)
    }

    #[test]
    fn recognizes_all_forms() {
        let short = only("#F80");
        assert_eq!(short.rgba, (0xFF, 0x88, 0x00, 0xFF));
        assert_eq!(short.text, "#F80");
        assert_eq!((short.start, short.end), (0, 4));

        let rgb = only("#123456");
        assert_eq!(rgb.rgba, (0x12, 0x34, 0x56, 0xFF));

        let argb = only("#80123456");
        assert_eq!(argb.rgba, (0x12, 0x34, 0x56, 0x80));

        let java_rgb = only("0x123456");
        assert_eq!(java_rgb.rgba, (0x12, 0x34, 0x56, 0xFF));
        assert_eq!((java_rgb.start, java_rgb.end), (0, 8));

        let java_argb = only("0x80123456");
        assert_eq!(java_argb.rgba, (0x12, 0x34, 0x56, 0x80));
        assert_eq!(java_argb.text, "0x80123456");
    }

    #[test]
    fn short_form_expands_each_digit() {
        assert_eq!(only("#000").rgba, (0x00, 0x00, 0x00, 0xFF));
        assert_eq!(only("#FFF").rgba, (0xFF, 0xFF, 0xFF, 0xFF));
        assert_eq!(only("#aBc").rgba, (0xAA, 0xBB, 0xCC, 0xFF));
    }

    #[test]
    fn rejects_marker_glued_to_word() {
        assert!(colors("foo#123").is_empty());
        assert!(colors("foo#123456").is_empty());
        assert!(colors("_#123456").is_empty());
        assert!(colors("10x123456").is_empty());
        // Boundary only needs a non-word char before the marker.
        assert_eq!(only("(#123)").rgba, (0x11, 0x22, 0x33, 0xFF));
    }

    #[test]
    fn rejects_short_or_odd_hex_runs() {
        assert!(colors("#12").is_empty());
        assert!(colors("#1").is_empty());
        assert!(colors("#1234").is_empty());
        assert!(colors("#1234567").is_empty());
        assert!(colors("#123456789").is_empty());
        // 3 digits are shorthand only for `#`, never for `0x`.
        assert!(colors("0x123").is_empty());
        assert!(colors("0x12345").is_empty());
    }

    #[test]
    fn finds_multiple_colors_in_one_line() {
        let spans = colors("fg #FFF bg #000000 border 0x80FF0000");
        assert_eq!(spans.len(), 3);
        assert_eq!(spans[0].text, "#FFF");
        assert_eq!(spans[0].start, 3);
        assert_eq!(spans[1].text, "#000000");
        assert_eq!(spans[1].start, 11);
        assert_eq!(spans[2].text, "0x80FF0000");
        assert_eq!(spans[2].start, 26);
        assert_eq!(spans[2].rgba, (0xFF, 0x00, 0x00, 0x80));
    }

    #[test]
    fn char_offsets_are_not_byte_offsets() {
        // "é" is one char but two UTF-8 bytes; the span must start at char 2.
        let span = only("é #F80");
        assert_eq!(span.start, 2);
        assert_eq!(span.end, 6);
    }

    #[test]
    fn color_at_hits_inside_and_misses_outside() {
        let text = "let c = #FF0000;";
        assert_eq!(color_at(text, 0), None);
        assert_eq!(color_at(text, 7), None); // the space before the marker
        let hit = color_at(text, 8).expect("offset on the marker");
        assert_eq!(hit.text, "#FF0000");
        assert_eq!(color_at(text, 12).expect("offset inside").text, "#FF0000");
        assert_eq!(color_at(text, 15), None); // span end is exclusive
        assert_eq!(color_at(text, 999), None);
    }

    #[test]
    fn argb_normalizes_to_eight_digits() {
        assert_eq!(argb("#6200EE", 0xFF).as_deref(), Some("#FF6200EE"));
        assert_eq!(argb("#F80", 0x80).as_deref(), Some("#80FF8800"));
        assert_eq!(argb("0x123456", 0xFF).as_deref(), Some("#FF123456"));
        assert_eq!(argb("#ff6200ee", 0xFF).as_deref(), Some("#FF6200EE"));
        // The explicit alpha wins over an alpha already in the literal.
        assert_eq!(argb("#80123456", 0xFF).as_deref(), Some("#FF123456"));
        assert_eq!(argb("#12345", 0xFF), None);
        assert_eq!(argb("red", 0xFF), None);
        // The whole string must be one literal, not just start with one.
        assert_eq!(argb("#FF0000 trailing", 0xFF), None);
    }

    #[test]
    fn write_back_replaces_only_the_token_on_that_line() {
        let text = "a\nlet c = #6200EE; // old\nb";
        assert_eq!(
            write_back(text, 2, "#FF00FF00").as_deref(),
            Some("a\nlet c = #FF00FF00; // old\nb")
        );
        // First literal wins when a line has several.
        assert_eq!(
            write_back("a #000 b #111", 1, "#FFFFFF").as_deref(),
            Some("a #FFFFFF b #111")
        );
        // Char based, so non-ASCII before the literal survives.
        assert_eq!(
            write_back("é #F80", 1, "#FF00FF00").as_deref(),
            Some("é #FF00FF00")
        );
        // CRLF is part of the line text and is preserved.
        assert_eq!(
            write_back("x = #000000\r\ny\r\n", 1, "#FF00FF00").as_deref(),
            Some("x = #FF00FF00\r\ny\r\n")
        );
    }

    #[test]
    fn write_back_rejects_bad_input() {
        assert_eq!(write_back("a\nb", 0, "#FF000000"), None);
        assert_eq!(write_back("a\nb", 3, "#FF000000"), None);
        assert_eq!(write_back("no color", 1, "#FF000000"), None);
        assert_eq!(write_back("a #000", 1, "not a color"), None);
        // An invalid replacement must not corrupt the document.
        assert_eq!(write_back("a #000", 1, "#12"), None);
    }

    #[test]
    fn token_at_reports_range_and_literal() {
        let text = "let c = #FF0000;";
        assert_eq!(token_at(text, 7), None);
        assert_eq!(token_at(text, 8), Some((8, 15, "#FF0000".to_string())));
        assert_eq!(token_at(text, 14), Some((8, 15, "#FF0000".to_string())));
        assert_eq!(token_at(text, 15), None); // end is exclusive
                                              // Offsets are chars, not bytes.
        assert_eq!(token_at("é #F80", 3), Some((2, 6, "#F80".to_string())));
    }

    #[test]
    fn summary_shows_before_and_after() {
        assert_eq!(summary("#FF6200EE", "#FF00FF00"), "#FF6200EE -> #FF00FF00");
        // Short forms are normalized to ARGB.
        assert_eq!(summary("#6200EE", "#00FF00"), "#FF6200EE -> #FF00FF00");
        assert_eq!(
            summary("no color here", "#000"),
            "no color here -> #FF000000"
        );
    }
}
