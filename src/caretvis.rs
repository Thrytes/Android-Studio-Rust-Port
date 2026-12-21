//! Caret visibility settings for the split editors (RS-780).
//!
//! The editor settings text carries a caret width and blink interval. Both
//! halves of a split editor show the same document, so they must receive the
//! same appearance. This module parses those settings, decides whether the
//! caret is visible at a given moment, and validates the result.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Caret appearance shared by every editor pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caret {
    /// Caret width in pixels.
    pub width: u32,
    /// Blink interval in milliseconds; 0 keeps the caret steady.
    pub blink_ms: u32,
}

/// Width used when the settings text does not name one.
const DEFAULT_WIDTH: u32 = 1;

/// Blink interval used when the settings text does not name one.
const DEFAULT_BLINK_MS: u32 = 0;

/// Narrowest caret the editor can draw.
const MIN_WIDTH: u32 = 1;

/// Widest caret the editor can draw.
const MAX_WIDTH: u32 = 8;

/// Slowest accepted blink interval.
const MAX_BLINK_MS: u32 = 2_000;

/// Read caret settings from `text`.
///
/// Keys are `width` and `blink` (also accepted as `blink_ms`). Missing or
/// malformed values fall back to the defaults, so a partial settings line still
/// produces a usable caret.
pub fn parse(text: &str) -> Caret {
    let mut caret = Caret {
        width: DEFAULT_WIDTH,
        blink_ms: DEFAULT_BLINK_MS,
    };
    let tokens: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || matches!(c, '=' | ':' | ',' | ';'))
        .filter(|token| !token.is_empty())
        .collect();

    let mut index = 0;
    while index < tokens.len() {
        let kind = key_kind(tokens[index]);
        if let (Some(kind), Some(value)) = (kind, tokens.get(index + 1)) {
            if let Ok(value) = value.parse::<u32>() {
                match kind {
                    Key::Width => caret.width = value,
                    Key::Blink => caret.blink_ms = value,
                }
                // Consume the key and its value together; otherwise a value
                // could be mistaken for the next key.
                index += 2;
                continue;
            }
        }
        index += 1;
    }

    caret
}

/// Which caret setting a token names.
enum Key {
    Width,
    Blink,
}

/// Classify a settings key, accepting dotted and quoted spellings.
fn key_kind(token: &str) -> Option<Key> {
    let key = token
        .trim_matches(|c| c == '"' || c == '\'')
        .rsplit('.')
        .next()
        .unwrap_or(token)
        .to_ascii_lowercase();

    match key.as_str() {
        "width" | "caret_width" => Some(Key::Width),
        "blink" | "blink_ms" | "caret_blink" | "caret_blink_ms" => Some(Key::Blink),
        _ => None,
    }
}

/// Appearance delivered to one editor pane.
///
/// A split editor is two panes over one document, so the caret appearance is
/// intentionally identical in both. `editor` only names the pane for messages
/// and must not change the returned settings.
pub fn apply(caret: &Caret, editor: &str) -> (u32, u32) {
    // Keep both halves of the split in sync regardless of the pane name.
    let _ = editor;
    (caret.width, caret.blink_ms)
}

/// Whether the caret is visible after `elapsed` milliseconds.
///
/// The caret is visible during even blink phases. A zero interval means no
/// blinking at all, so the caret stays visible at every elapsed time.
pub fn blink_phase(blink_ms: u32, elapsed: u32) -> bool {
    blink_ms == 0 || (elapsed / blink_ms).is_multiple_of(2)
}

/// Check that the caret settings are within the editor's supported range.
pub fn validate(caret: &Caret) -> Result<(), String> {
    if !(MIN_WIDTH..=MAX_WIDTH).contains(&caret.width) {
        return Err(format!(
            "width must be between {MIN_WIDTH} and {MAX_WIDTH}, got {}",
            caret.width
        ));
    }
    if !(0..=MAX_BLINK_MS).contains(&caret.blink_ms) {
        return Err(format!(
            "blink_ms must be between 0 and {MAX_BLINK_MS}, got {}",
            caret.blink_ms
        ));
    }
    Ok(())
}

/// One-line overview such as `width 2, blink 530 ms`.
pub fn summary(caret: &Caret) -> String {
    format!("width {}, blink {} ms", caret.width, caret.blink_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reads_width_and_blink() {
        assert_eq!(
            parse("width=2 blink=530"),
            Caret {
                width: 2,
                blink_ms: 530
            }
        );
        assert_eq!(
            parse("blink: 700, width: 4"),
            Caret {
                width: 4,
                blink_ms: 700
            }
        );
    }

    #[test]
    fn parse_uses_defaults_for_missing_values() {
        assert_eq!(
            parse("width=2"),
            Caret {
                width: 2,
                blink_ms: 0
            }
        );
        assert_eq!(
            parse("blink=530"),
            Caret {
                width: 1,
                blink_ms: 530
            }
        );
    }

    #[test]
    fn apply_gives_both_editors_the_same_settings() {
        let caret = Caret {
            width: 3,
            blink_ms: 600,
        };
        assert_eq!(apply(&caret, "left"), (3, 600));
        assert_eq!(apply(&caret, "right"), (3, 600));
    }

    #[test]
    fn blink_is_visible_in_even_phases_and_hidden_in_odd_ones() {
        assert!(blink_phase(500, 0));
        assert!(blink_phase(500, 499));
        assert!(!blink_phase(500, 500));
        assert!(!blink_phase(500, 999));
        assert!(blink_phase(500, 1_000));
    }

    #[test]
    fn blink_zero_is_always_visible() {
        assert!(blink_phase(0, 0));
        assert!(blink_phase(0, 1));
        assert!(blink_phase(0, u32::MAX));
    }

    #[test]
    fn validate_accepts_supported_settings() {
        assert!(validate(&Caret {
            width: 1,
            blink_ms: 0
        })
        .is_ok());
        assert!(validate(&Caret {
            width: 8,
            blink_ms: 2_000
        })
        .is_ok());
    }

    #[test]
    fn validate_names_width_when_it_is_out_of_range() {
        let error = validate(&Caret {
            width: 0,
            blink_ms: 530,
        })
        .unwrap_err();
        assert!(error.contains("width"));
        assert!(error.contains('0'));
    }

    #[test]
    fn validate_names_blink_when_it_is_out_of_range() {
        let error = validate(&Caret {
            width: 2,
            blink_ms: 2_001,
        })
        .unwrap_err();
        assert!(error.contains("blink_ms"));
        assert!(error.contains("2001"));
    }

    #[test]
    fn summary_describes_both_settings() {
        assert_eq!(
            summary(&Caret {
                width: 2,
                blink_ms: 530
            }),
            "width 2, blink 530 ms"
        );
    }

    #[test]
    fn empty_text_keeps_the_defaults() {
        assert_eq!(
            parse(""),
            Caret {
                width: 1,
                blink_ms: 0
            }
        );
        assert_eq!(parse("   \n\t"), parse(""));
    }
}
