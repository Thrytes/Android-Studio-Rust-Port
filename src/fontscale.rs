//! Preview font scale: how much longer text wraps when the preview enlarges its font.
//!
//! Catalog item RS-156. The preview panel can render at a larger font scale to
//! emulate accessibility settings, and the visible effect is that the same text
//! needs more lines. This module estimates that effect from character counts:
//! it never measures glyphs, it scales the font size and divides the available
//! width by an average character width.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Average glyph width as a fraction of the font size.
///
/// A proportional font cannot be measured without the font itself; 0.55 of the
/// size is the usual estimate for mixed-case text and is precise enough to
/// decide whether a preview overflows.
const AVERAGE_WIDTH_RATIO: f32 = 0.55;

/// Lowest accepted font scale (Android's smallest accessibility setting).
const MIN_SCALE: f32 = 0.5;

/// Highest accepted font scale (Android's largest accessibility setting).
const MAX_SCALE: f32 = 3.0;

/// Read `fontScale` out of preview parameters.
///
/// Values are written as Kotlin floats (`2f`, `1.5`). A missing, malformed or
/// non-finite value falls back to 1.0 (no scaling), and the result is clamped
/// to [0.5, 3.0] because nothing outside that range is a real device setting.
pub fn of(params: &[(String, String)]) -> f32 {
    let Some((_, value)) = params.iter().find(|(key, _)| key.trim() == "fontScale") else {
        return 1.0;
    };
    parse_scale(value)
        .unwrap_or(1.0)
        .clamp(MIN_SCALE, MAX_SCALE)
}

/// Parse one scale literal, tolerating Kotlin quotes and the `f` suffix.
fn parse_scale(value: &str) -> Option<f32> {
    let value = unquote(value.trim());
    // Kotlin float literals carry an `f` suffix (`2f`). `inf` also ends in
    // `f`, but stripping it leaves `in`, which fails to parse, so no valid
    // number is damaged.
    let value = value
        .strip_suffix('f')
        .or_else(|| value.strip_suffix('F'))
        .unwrap_or(value);
    let scale: f32 = value.trim().parse().ok()?;
    // `NaN` and `inf` parse but are not scales; clamp could not fix them.
    if scale.is_finite() {
        Some(scale)
    } else {
        None
    }
}

/// Strip one matching pair of surrounding quotes.
///
/// Annotation values arrive raw (quotes included), so the Kotlin string
/// literal has to be unquoted here. Quotes are ASCII, so slicing the edges is
/// always on a char boundary.
fn unquote(value: &str) -> &str {
    let bytes = value.as_bytes();
    if bytes.len() >= 2
        && (bytes[0] == b'"' || bytes[0] == b'\'')
        && bytes[bytes.len() - 1] == bytes[0]
    {
        value[1..value.len() - 1].trim()
    } else {
        value
    }
}

/// Scale a sp value, rounded to one decimal.
///
/// The preview UI shows sizes like `14.0sp`, so the result is rounded to the
/// precision it displays instead of leaking float noise.
pub fn scaled_sp(sp: f32, scale: f32) -> f32 {
    (sp * scale * 10.0).round() / 10.0
}

/// Estimated width of one character at `font_px`.
pub fn char_width(font_px: f32) -> f32 {
    font_px * AVERAGE_WIDTH_RATIO
}

/// How many characters fit on one line at the scaled font size.
///
/// The estimate is a floor, never zero: a line too narrow for even one
/// character still gets that character, because wrapping non-empty text can
/// never produce an empty line.
pub fn chars_per_line(width_px: f32, font_px: f32, scale: f32) -> usize {
    let per_char = char_width(font_px * scale);
    // A non-positive size would divide by zero or flip the sign; one character
    // is the honest answer when nothing measurable fits.
    if !(per_char > 0.0) || !(width_px > 0.0) || !per_char.is_finite() || !width_px.is_finite() {
        return 1;
    }
    ((width_px / per_char).floor() as usize).max(1)
}

/// Greedy word wrap of `text` at the scaled font size.
///
/// Words are added while they fit; a word longer than the whole line is kept
/// whole on its own line, since splitting it would not be readable. Explicit
/// line breaks are hard breaks: each paragraph wraps on its own, so a preview
/// of multi-line text reports the lines it really shows. Blank paragraphs do
/// not survive because only the content matters. Empty (or whitespace-only)
/// text yields no lines.
pub fn wrapped_lines(text: &str, width_px: f32, font_px: f32, scale: f32) -> Vec<String> {
    let capacity = chars_per_line(width_px, font_px, scale);
    let mut lines: Vec<String> = Vec::new();
    for paragraph in text.split('\n') {
        wrap_paragraph(paragraph, capacity, &mut lines);
    }
    lines
}

/// Wrap one paragraph into `lines`, appending greedily.
fn wrap_paragraph(paragraph: &str, capacity: usize, lines: &mut Vec<String>) {
    let mut current = String::new();
    let mut current_len = 0;

    for word in paragraph.split_whitespace() {
        let len = word.chars().count();
        if current_len == 0 {
            current.push_str(word);
            current_len = len;
        } else if current_len + 1 + len <= capacity {
            current.push(' ');
            current.push_str(word);
            current_len += 1 + len;
        } else {
            lines.push(std::mem::take(&mut current));
            current.push_str(word);
            current_len = len;
        }
    }
    if current_len > 0 {
        lines.push(current);
    }
}

/// Number of wrapped lines.
pub fn line_count(text: &str, width_px: f32, font_px: f32, scale: f32) -> usize {
    wrapped_lines(text, width_px, font_px, scale).len()
}

/// Whether `scale` needs more lines than the default 1.0 scale.
///
/// A smaller scale can only shorten the text, which is why this is strictly
/// "grows" and not "differs".
pub fn grows_at_scale(text: &str, width_px: f32, font_px: f32, scale: f32) -> bool {
    line_count(text, width_px, font_px, scale) > line_count(text, width_px, font_px, 1.0)
}

/// One estimated text block: the wrapped lines and their total height.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// Wrapped lines at the requested scale.
    pub lines: Vec<String>,
    /// Estimated height: line count times the scaled line height.
    pub height_px: f32,
}

/// Lay out `text` at `scale` and estimate the block height.
///
/// `line_height` is a multiple of the font size (Android's default text style
/// is around 1.2). The width estimate is the same average-character model as
/// [`wrapped_lines`], so the result is comparable between scales but is not a
/// substitute for measuring real glyphs.
pub fn block(
    text: &str,
    width_px: f32,
    font_px: f32,
    scale: f32,
    line_height: f32,
) -> Block {
    let lines = wrapped_lines(text, width_px, font_px, scale);
    let height_px = lines.len() as f32 * scaled_sp(font_px, scale) * line_height;
    Block { lines, height_px }
}

/// Lay out `text` at the scale carried by preview `params`.
///
/// The bridge between the annotation parameter and the wrap estimate:
/// `@Preview(fontScale = 2f)` lays out exactly like
/// `block(..., 2.0, ...)`, and a missing or malformed parameter behaves like
/// scale 1.0. Same average-character model as [`block`].
pub fn preview_block(
    text: &str,
    width_px: f32,
    font_px: f32,
    params: &[(String, String)],
    line_height: f32,
) -> Block {
    block(text, width_px, font_px, of(params), line_height)
}

/// First double-quoted literal in source, as a measuring sample.
///
/// Preview sources usually carry their sample text in a string literal. The
/// literal is returned as written (escape sequences are not evaluated) and
/// shortened so a long paragraph does not flood the preview panel. Empty
/// literals are skipped, and `None` means the source has no text to measure.
pub fn sample_text(source: &str) -> Option<String> {
    let mut rest = source;
    while let Some(start) = rest.find('"') {
        rest = &rest[start + 1..];
        let Some(end) = rest.find('"') else {
            return None;
        };
        let text = rest[..end].trim();
        if !text.is_empty() {
            return Some(text.chars().take(40).collect());
        }
        rest = &rest[end + 1..];
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn default_scale_is_one() {
        assert_eq!(of(&[]), 1.0);
        assert_eq!(of(&params(&[("other", "2")])), 1.0);
        assert_eq!(of(&params(&[("fontScale", "garbage")])), 1.0);
        assert_eq!(of(&params(&[("fontScale", "NaN")])), 1.0);
    }

    #[test]
    fn parses_and_clamps_scale() {
        assert_eq!(of(&params(&[("fontScale", "2f")])), 2.0);
        assert_eq!(of(&params(&[("fontScale", "1.5")])), 1.5);
        assert_eq!(of(&params(&[("fontScale", "\"2f\"")])), 2.0);
        // Out of the device range: clamped, not rejected.
        assert_eq!(of(&params(&[("fontScale", "0.1")])), 0.5);
        assert_eq!(of(&params(&[("fontScale", "9f")])), 3.0);
    }

    #[test]
    fn scaled_sp_rounds_to_one_decimal() {
        assert_eq!(scaled_sp(14.0, 1.0), 14.0);
        assert_eq!(scaled_sp(14.0, 1.5), 21.0);
        assert_eq!(scaled_sp(16.0, 1.35), 21.6);
        assert_eq!(scaled_sp(10.0, 0.5), 5.0);
    }

    #[test]
    fn chars_per_line_uses_average_width() {
        // 16px font: one char is 8.8px wide, so 100px fits 11 chars.
        assert_eq!(chars_per_line(100.0, 16.0, 1.0), 11);
        // Doubling the scale doubles the glyph width: only 5 fit.
        assert_eq!(chars_per_line(100.0, 16.0, 2.0), 5);
        // Never zero, even when one character is wider than the line.
        assert_eq!(chars_per_line(1.0, 16.0, 3.0), 1);
    }

    #[test]
    fn wraps_two_words_when_they_do_not_fit() {
        // 50px at 16px fits 5 chars; "hello world" is 11.
        assert_eq!(
            wrapped_lines("hello world", 50.0, 16.0, 1.0),
            vec!["hello".to_string(), "world".to_string()]
        );
        // Exactly 11 chars of room: both words share one line.
        assert_eq!(
            wrapped_lines("hello world", 100.0, 16.0, 1.0),
            vec!["hello world".to_string()]
        );
    }

    #[test]
    fn long_word_stays_whole() {
        // The 12-char word cannot fit the 5-char line but is never split.
        assert_eq!(
            wrapped_lines("hi abcdefghijkl ok", 50.0, 16.0, 1.0),
            vec![
                "hi".to_string(),
                "abcdefghijkl".to_string(),
                "ok".to_string()
            ]
        );
    }

    #[test]
    fn empty_text_has_no_lines() {
        assert!(wrapped_lines("", 100.0, 16.0, 1.0).is_empty());
        assert!(wrapped_lines("   ", 100.0, 16.0, 1.0).is_empty());
        assert_eq!(line_count("", 100.0, 16.0, 1.0), 0);
    }

    #[test]
    fn line_count_matches_wrap() {
        // 100px fits 11 chars: "one two" is 7, adding " three" would be 13.
        assert_eq!(line_count("one two three four", 100.0, 16.0, 1.0), 2);
        assert_eq!(
            line_count("one two three four", 100.0, 16.0, 1.0),
            wrapped_lines("one two three four", 100.0, 16.0, 1.0).len()
        );
    }

    #[test]
    fn grows_with_larger_scale() {
        let text = "the quick brown fox jumps over the lazy dog";
        assert!(grows_at_scale(text, 200.0, 16.0, 2.0));
        // Baseline never "grows" against itself.
        assert!(!grows_at_scale(text, 200.0, 16.0, 1.0));
        // Half scale fits the whole sentence on one line.
        assert!(!grows_at_scale(text, 200.0, 16.0, 0.5));
    }

    #[test]
    fn block_reports_lines_and_height() {
        let layout = block("hello world", 50.0, 16.0, 1.0, 1.2);
        assert_eq!(layout.lines, vec!["hello".to_string(), "world".to_string()]);
        // Two lines at 16px with a 1.2 line height.
        assert!((layout.height_px - 38.4).abs() < 0.01);
        assert!(block("", 100.0, 16.0, 1.0, 1.2).lines.is_empty());
    }

    #[test]
    fn block_height_grows_with_scale() {
        let text = "one two three four five six";
        let normal = block(text, 100.0, 16.0, 1.0, 1.2);
        let large = block(text, 100.0, 16.0, 2.0, 1.2);
        assert!(large.lines.len() >= normal.lines.len());
        assert!(large.height_px > normal.height_px);
    }

    #[test]
    fn sample_text_reads_first_non_empty_literal() {
        let source = "var a = \"\"\nText(\"Hello preview\")\nText(\"Second\")";
        assert_eq!(sample_text(source), Some("Hello preview".to_string()));
        assert_eq!(sample_text("no text here"), None);
        assert_eq!(sample_text("unterminated \"quote"), None);
    }

    #[test]
    fn sample_text_is_shortened() {
        let long = "x".repeat(100);
        let source = format!("\"{long}\"");
        assert_eq!(sample_text(&source).unwrap().chars().count(), 40);
    }

    #[test]
    fn explicit_line_breaks_are_kept() {
        // Both words fit on one line, but the source has a hard break.
        assert_eq!(
            wrapped_lines("one\ntwo", 100.0, 16.0, 1.0),
            vec!["one".to_string(), "two".to_string()]
        );
        // Each paragraph still wraps at the scaled capacity.
        assert_eq!(
            wrapped_lines("one two\nthree", 50.0, 16.0, 1.0),
            vec!["one".to_string(), "two".to_string(), "three".to_string()]
        );
    }

    #[test]
    fn preview_block_lays_out_at_the_parameter_scale() {
        let text = "the quick brown fox jumps over the lazy dog";
        let normal = preview_block(text, 200.0, 16.0, &[], 1.2);
        let large = preview_block(text, 200.0, 16.0, &params(&[("fontScale", "2f")]), 1.2);
        assert!(large.lines.len() > normal.lines.len());
        assert!(large.height_px > normal.height_px);
        // Malformed values fall back to 1.0; out-of-range ones use the clamp.
        assert_eq!(
            preview_block(text, 200.0, 16.0, &params(&[("fontScale", "garbage")]), 1.2),
            normal
        );
        assert_eq!(
            preview_block(text, 200.0, 16.0, &params(&[("fontScale", "9f")]), 1.2),
            block(text, 200.0, 16.0, 3.0, 1.2)
        );
    }
}
