//! High-contrast rendering for Windows contrast themes.
//!
//! A contrast theme can override the normal palette, so selection, focus and
//! error states must remain distinguishable without hue. Each state therefore
//! carries a shape or style cue: a border for selection, a ring for focus, and
//! an underline plus an icon for errors.
//!
//! Everything here is `std`-only, including the WCAG contrast helper, so the
//! module can be compiled and tested as its own crate root.

/// Colors used to render the editor under a high-contrast theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub background: (u8, u8, u8),
    pub foreground: (u8, u8, u8),
    pub accent: (u8, u8, u8),
}

/// Default high-contrast palette: black background, white text, yellow accent.
fn default_palette() -> Palette {
    Palette {
        background: (0, 0, 0),
        foreground: (255, 255, 255),
        accent: (255, 255, 0),
    }
}

/// Parse `background=#RRGGBB foreground=#RRGGBB accent=#RRGGBB`.
///
/// Tokens may be separated by whitespace, commas or semicolons. Unknown keys
/// and malformed colors are ignored, leaving the default (or previously parsed)
/// value in place; an empty string therefore yields the default palette.
pub fn parse(text: &str) -> Palette {
    let mut palette = default_palette();
    for token in text.split(|ch: char| ch.is_whitespace() || ch == ',' || ch == ';') {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        let Some(color) = parse_hex(value) else {
            continue;
        };
        let key = key.trim();
        if key.eq_ignore_ascii_case("background") {
            palette.background = color;
        } else if key.eq_ignore_ascii_case("foreground") {
            palette.foreground = color;
        } else if key.eq_ignore_ascii_case("accent") {
            palette.accent = color;
        }
    }
    palette
}

/// Render cue for one UI state.
///
/// Selection uses the accent color plus a border, focus uses the foreground
/// plus a ring, and errors use the foreground plus an underline and an icon.
/// The shape cues are what keep the states distinct when a contrast theme maps
/// several logical colors onto the same visible color.
pub fn element(kind: &str, palette: &Palette) -> ((u8, u8, u8), &'static str) {
    let kind = kind.trim();
    if kind.eq_ignore_ascii_case("selection") {
        (palette.accent, "border 2px")
    } else if kind.eq_ignore_ascii_case("focus") {
        (palette.foreground, "focus ring 2px")
    } else if kind.eq_ignore_ascii_case("error") {
        (palette.foreground, "error underline + icon")
    } else {
        (palette.foreground, "")
    }
}

/// Whether a cue communicates state through shape/style instead of hue.
///
/// The check is intentionally about the cue vocabulary, not a specific theme:
/// any cue containing a border, ring, underline or icon survives a palette
/// where colors collapse.
pub fn not_by_hue(cue: &str) -> bool {
    let cue = cue.to_ascii_lowercase();
    ["border", "ring", "underline", "icon"]
        .iter()
        .any(|marker| cue.contains(marker))
}

/// WCAG contrast ratio between two colors, rounded to two decimals.
pub fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f32 {
    let a = relative_luminance(a);
    let b = relative_luminance(b);
    let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
    (ratio * 100.0).round() / 100.0
}

/// One-line palette summary, e.g. `contrast 21.00, accent #ffff00`.
pub fn summary(palette: &Palette) -> String {
    let (r, g, b) = palette.accent;
    format!(
        "contrast {:.2}, accent #{:02x}{:02x}{:02x}",
        contrast(palette.foreground, palette.background),
        r,
        g,
        b
    )
}

/// Parse `#RGB` or `#RRGGBB` (case-insensitive) into an RGB triple.
fn parse_hex(value: &str) -> Option<(u8, u8, u8)> {
    let digits = value.trim().strip_prefix('#')?.as_bytes();
    match digits.len() {
        3 => {
            // Short form repeats each nibble: #f80 == #ff8800.
            let r = hex_nibble(*digits.first()?)?;
            let g = hex_nibble(*digits.get(1)?)?;
            let b = hex_nibble(*digits.get(2)?)?;
            Some((r * 17, g * 17, b * 17))
        }
        6 => Some((
            hex_pair(digits, 0)?,
            hex_pair(digits, 2)?,
            hex_pair(digits, 4)?,
        )),
        _ => None,
    }
}

fn hex_pair(bytes: &[u8], at: usize) -> Option<u8> {
    Some(hex_nibble(*bytes.get(at)?)? * 16 + hex_nibble(*bytes.get(at + 1)?)?)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// WCAG relative luminance of an 8-bit sRGB color.
fn relative_luminance(color: (u8, u8, u8)) -> f32 {
    0.2126 * linear_channel(color.0)
        + 0.7152 * linear_channel(color.1)
        + 0.0722 * linear_channel(color.2)
}

/// Convert one sRGB channel to linear light for the WCAG luminance formula.
fn linear_channel(value: u8) -> f32 {
    let channel = value as f32 / 255.0;
    if channel <= 0.03928 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_palette() {
        let palette = parse("background=#101010 foreground=#f0f0f0 accent=#00ff00");
        assert_eq!(
            palette,
            Palette {
                background: (16, 16, 16),
                foreground: (240, 240, 240),
                accent: (0, 255, 0),
            }
        );
    }

    #[test]
    fn parses_defaults() {
        let expected = Palette {
            background: (0, 0, 0),
            foreground: (255, 255, 255),
            accent: (255, 255, 0),
        };
        assert_eq!(
            parse("background=#000000 foreground=#FFFFFF accent=#FFFF00"),
            expected
        );
    }

    #[test]
    fn empty_text_uses_defaults() {
        assert_eq!(parse(""), default_palette());
    }

    #[test]
    fn elements_carry_shape_cues() {
        let palette = default_palette();
        assert_eq!(
            element("selection", &palette),
            ((255, 255, 0), "border 2px")
        );
        assert_eq!(
            element("focus", &palette),
            ((255, 255, 255), "focus ring 2px")
        );
        assert_eq!(
            element("error", &palette),
            ((255, 255, 255), "error underline + icon")
        );
        assert_eq!(element("plain", &palette), ((255, 255, 255), ""));
    }

    #[test]
    fn shape_cues_are_not_hue_based() {
        assert!(not_by_hue("border 2px"));
        assert!(not_by_hue("focus ring 2px"));
        assert!(not_by_hue("error underline + icon"));
        assert!(!not_by_hue("red"));
        assert!(!not_by_hue("yellow accent"));
    }

    #[test]
    fn contrast_of_white_and_black_is_maximum() {
        assert_eq!(contrast((255, 255, 255), (0, 0, 0)), 21.0);
    }

    #[test]
    fn contrast_of_same_color_is_one() {
        assert_eq!(contrast((12, 34, 56), (12, 34, 56)), 1.0);
    }

    #[test]
    fn summary_reports_contrast_and_accent() {
        assert_eq!(
            summary(&default_palette()),
            "contrast 21.00, accent #ffff00"
        );
    }
}
