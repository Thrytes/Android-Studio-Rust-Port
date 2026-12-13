//! Persisted editor font-size and zoom preferences.
//!
//! Preferences are stored as a short whitespace-separated string
//! (`font=14 zoom=1.2`) so they survive restarts without a dependency on a
//! serialization crate. Parsing is deliberately forgiving: unknown keys and
//! malformed values are ignored, and every numeric result is clamped before it
//! reaches the editor's text layout.

/// Font size used when no valid size was persisted.
pub const DEFAULT_FONT: f32 = 13.0;
/// Zoom factor used when no valid zoom was persisted.
pub const DEFAULT_ZOOM: f32 = 1.0;

/// Smallest font size the editor can render without collapsing the viewport.
const MIN_FONT: f32 = 6.0;
/// Largest font size that still leaves usable room for code.
const MAX_FONT: f32 = 48.0;
/// Zooming out further would make the smallest legible font disappear.
const MIN_ZOOM: f32 = 0.5;
/// Zooming in further would push most lines off-screen.
const MAX_ZOOM: f32 = 3.0;

/// Font size and zoom factor for the editor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EditorPrefs {
    /// Base font size in points.
    pub font_size: f32,
    /// Multiplier applied to the base font size.
    pub zoom: f32,
}

/// Parse persisted preferences, filling missing fields with defaults.
///
/// The input is a whitespace-separated list of `key=value` pairs. Only `font`
/// and `zoom` are understood; anything else is ignored so an older or newer
/// file remains readable.
pub fn parse(text: &str) -> EditorPrefs {
    let mut prefs = EditorPrefs {
        font_size: DEFAULT_FONT,
        zoom: DEFAULT_ZOOM,
    };

    for token in text.split_whitespace() {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        match key {
            "font" => {
                if let Ok(font) = value.parse::<f32>() {
                    prefs.font_size = font;
                }
            }
            "zoom" => {
                if let Ok(zoom) = value.parse::<f32>() {
                    prefs.zoom = zoom;
                }
            }
            _ => {}
        }
    }

    // Clamp after all tokens so a later duplicate cannot leave an invalid
    // value behind, and so defaults are treated the same way as parsed ones.
    prefs.font_size = clamp_font(prefs.font_size);
    prefs.zoom = clamp_zoom(prefs.zoom);
    prefs
}

/// Serialize preferences in the format accepted by [`parse`].
pub fn serialize(prefs: &EditorPrefs) -> String {
    // `{}` for f32 prints the shortest representation that round-trips, which
    // keeps whole numbers readable (`font=13`) without losing fractional ones.
    format!("font={} zoom={}", prefs.font_size, prefs.zoom)
}

/// Increase zoom by `step`, stopping at the maximum.
pub fn zoom_in(prefs: &EditorPrefs, step: f32) -> EditorPrefs {
    EditorPrefs {
        zoom: clamp_zoom(prefs.zoom + step),
        ..*prefs
    }
}

/// Decrease zoom by `step`, stopping at the minimum.
pub fn zoom_out(prefs: &EditorPrefs, step: f32) -> EditorPrefs {
    EditorPrefs {
        zoom: clamp_zoom(prefs.zoom - step),
        ..*prefs
    }
}

/// Return zoom to its default while preserving the font size.
pub fn reset_zoom(prefs: &EditorPrefs) -> EditorPrefs {
    EditorPrefs {
        zoom: DEFAULT_ZOOM,
        ..*prefs
    }
}

/// Return the font size to its default while preserving zoom.
pub fn reset_font(prefs: &EditorPrefs) -> EditorPrefs {
    EditorPrefs {
        font_size: DEFAULT_FONT,
        ..*prefs
    }
}

/// Return every preference to its default.
pub fn reset_all(_prefs: &EditorPrefs) -> EditorPrefs {
    EditorPrefs {
        font_size: DEFAULT_FONT,
        zoom: DEFAULT_ZOOM,
    }
}

/// Font size actually used for rendering, rounded to one decimal place.
pub fn effective_font(prefs: &EditorPrefs) -> f32 {
    // Round through tenths so callers get a stable display value instead of a
    // long binary-float tail such as 15.600000381.
    (prefs.font_size * prefs.zoom * 10.0).round() / 10.0
}

fn clamp_font(font: f32) -> f32 {
    // `f32::clamp` propagates NaN, and a NaN font would poison text layout.
    if font.is_nan() {
        DEFAULT_FONT
    } else {
        font.clamp(MIN_FONT, MAX_FONT)
    }
}

fn clamp_zoom(zoom: f32) -> f32 {
    // Same NaN guard as the font: a NaN zoom would make every computed size
    // unusable rather than merely out of range.
    if zoom.is_nan() {
        DEFAULT_ZOOM
    } else {
        zoom.clamp(MIN_ZOOM, MAX_ZOOM)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_font_and_zoom() {
        let prefs = parse("font=14 zoom=1.2");
        assert_eq!(prefs.font_size, 14.0);
        assert_eq!(prefs.zoom, 1.2);
    }

    #[test]
    fn parses_defaults_for_missing_fields() {
        let font_only = parse("font=20");
        assert_eq!(font_only.font_size, 20.0);
        assert_eq!(font_only.zoom, DEFAULT_ZOOM);

        let zoom_only = parse("zoom=2");
        assert_eq!(zoom_only.font_size, DEFAULT_FONT);
        assert_eq!(zoom_only.zoom, 2.0);
    }

    #[test]
    fn parses_clamped_values() {
        let low = parse("font=1 zoom=0.1");
        assert_eq!(low.font_size, 6.0);
        assert_eq!(low.zoom, 0.5);

        let high = parse("font=99 zoom=9");
        assert_eq!(high.font_size, 48.0);
        assert_eq!(high.zoom, 3.0);
    }

    #[test]
    fn serializes_and_roundtrips() {
        let prefs = EditorPrefs {
            font_size: 14.0,
            zoom: 1.2,
        };
        assert_eq!(serialize(&prefs), "font=14 zoom=1.2");
        assert_eq!(parse(&serialize(&prefs)), prefs);
    }

    #[test]
    fn zoom_in_and_out_clamp() {
        let maxed = EditorPrefs {
            font_size: 13.0,
            zoom: 2.9,
        };
        assert_eq!(zoom_in(&maxed, 0.5).zoom, 3.0);

        let minned = EditorPrefs {
            font_size: 13.0,
            zoom: 0.6,
        };
        assert_eq!(zoom_out(&minned, 0.5).zoom, 0.5);
    }

    #[test]
    fn reset_zoom_keeps_font() {
        let prefs = EditorPrefs {
            font_size: 20.0,
            zoom: 2.5,
        };
        let reset = reset_zoom(&prefs);
        assert_eq!(reset.font_size, 20.0);
        assert_eq!(reset.zoom, DEFAULT_ZOOM);
    }

    #[test]
    fn reset_font_keeps_zoom() {
        let prefs = EditorPrefs {
            font_size: 20.0,
            zoom: 2.5,
        };
        let reset = reset_font(&prefs);
        assert_eq!(reset.font_size, DEFAULT_FONT);
        assert_eq!(reset.zoom, 2.5);
    }

    #[test]
    fn reset_all_returns_defaults() {
        let prefs = EditorPrefs {
            font_size: 20.0,
            zoom: 2.5,
        };
        assert_eq!(
            reset_all(&prefs),
            EditorPrefs {
                font_size: DEFAULT_FONT,
                zoom: DEFAULT_ZOOM,
            }
        );
    }

    #[test]
    fn effective_font_multiplies_and_rounds() {
        let prefs = EditorPrefs {
            font_size: 13.0,
            zoom: 1.2,
        };
        assert_eq!(effective_font(&prefs), 15.6);
    }

    #[test]
    fn empty_text_uses_defaults() {
        assert_eq!(
            parse(""),
            EditorPrefs {
                font_size: DEFAULT_FONT,
                zoom: DEFAULT_ZOOM,
            }
        );
    }
}
