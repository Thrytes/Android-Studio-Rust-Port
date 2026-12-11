//! Color conversions used by the color picker shown next to color literals.
//!
//! Everything here is pure and total: malformed input returns `None`, and
//! numeric edge cases are clamped instead of panicking.

/// An 8-bit sRGB color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// A color in hue/saturation/value space.
///
/// `h` is in degrees (0..360), while `s` and `v` are in 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

/// Parse `#RGB`, `#RRGGBB` or `0xRRGGBB` (case-insensitive).
///
/// Surrounding whitespace is ignored because the text often comes straight
/// from an editor selection. Anything else is rejected rather than guessed at.
pub fn hex_to_rgb(text: &str) -> Option<Rgb> {
    let text = text.trim();

    if let Some(digits) = text.strip_prefix('#') {
        let bytes = digits.as_bytes();
        return match bytes.len() {
            3 => {
                // Short form repeats each nibble: #f80 == #ff8800.
                let r = hex_nibble(*bytes.first()?)?;
                let g = hex_nibble(*bytes.get(1)?)?;
                let b = hex_nibble(*bytes.get(2)?)?;
                Some(Rgb {
                    r: r * 17,
                    g: g * 17,
                    b: b * 17,
                })
            }
            6 => Some(Rgb {
                r: hex_pair(bytes, 0)?,
                g: hex_pair(bytes, 2)?,
                b: hex_pair(bytes, 4)?,
            }),
            _ => None,
        };
    }

    // Accept both `0x` and `0X`; the digits themselves are case-insensitive.
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))?;
    let bytes = digits.as_bytes();
    if bytes.len() != 6 {
        return None;
    }

    Some(Rgb {
        r: hex_pair(bytes, 0)?,
        g: hex_pair(bytes, 2)?,
        b: hex_pair(bytes, 4)?,
    })
}

/// Format a color as an uppercase `#RRGGBB` string.
pub fn rgb_to_hex(rgb: Rgb) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb.r, rgb.g, rgb.b)
}

/// Convert RGB to HSV.
pub fn rgb_to_hsv(rgb: Rgb) -> Hsv {
    let r = rgb.r as f32 / 255.0;
    let g = rgb.g as f32 / 255.0;
    let b = rgb.b as f32 / 255.0;

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let h = if delta == 0.0 {
        0.0
    } else if max == r {
        // `rem_euclid` keeps the hue positive when green < blue.
        (60.0 * ((g - b) / delta)).rem_euclid(360.0)
    } else if max == g {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };

    Hsv {
        h,
        s: if max == 0.0 { 0.0 } else { delta / max },
        v: max,
    }
}

/// Convert HSV to RGB.
pub fn hsv_to_rgb(hsv: Hsv) -> Rgb {
    // Non-finite values have no meaningful color, so fall back to a safe hue
    // and clamp saturation/value rather than letting NaN leak into the result.
    let h = if hsv.h.is_finite() {
        hsv.h.rem_euclid(360.0)
    } else {
        0.0
    };
    let s = clamp_unit(hsv.s);
    let v = clamp_unit(hsv.v);

    let c = v * s;
    let sector = (h / 60.0).floor();
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;

    let (r, g, b) = match sector as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };

    Rgb {
        r: unit_to_u8(r + m),
        g: unit_to_u8(g + m),
        b: unit_to_u8(b + m),
    }
}

/// WCAG relative luminance of an sRGB color.
pub fn luminance(rgb: Rgb) -> f32 {
    0.2126 * linear_channel(rgb.r)
        + 0.7152 * linear_channel(rgb.g)
        + 0.0722 * linear_channel(rgb.b)
}

/// WCAG contrast ratio between two colors, in the range 1..=21.
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let a = luminance(a);
    let b = luminance(b);
    let lighter = a.max(b);
    let darker = a.min(b);
    (lighter + 0.05) / (darker + 0.05)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn hex_pair(bytes: &[u8], start: usize) -> Option<u8> {
    let high = hex_nibble(*bytes.get(start)?)?;
    let low = hex_nibble(*bytes.get(start + 1)?)?;
    Some((high << 4) | low)
}

fn clamp_unit(value: f32) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 1.0)
    }
}

fn unit_to_u8(value: f32) -> u8 {
    (clamp_unit(value) * 255.0).round() as u8
}

fn linear_channel(channel: u8) -> f32 {
    let c = channel as f32 / 255.0;
    if c <= 0.03928 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_rgb_close(actual: Rgb, expected: Rgb) {
        assert!(
            actual.r.abs_diff(expected.r) <= 1
                && actual.g.abs_diff(expected.g) <= 1
                && actual.b.abs_diff(expected.b) <= 1,
            "expected {expected:?}, got {actual:?}"
        );
    }

    fn assert_hue(hsv: Hsv, expected: f32) {
        assert!(
            (hsv.h - expected).abs() < 0.001,
            "expected hue {expected}, got {}",
            hsv.h
        );
    }

    #[test]
    fn parses_all_supported_hex_forms() {
        assert_eq!(
            hex_to_rgb("#f00"),
            Some(Rgb { r: 255, g: 0, b: 0 })
        );
        assert_eq!(
            hex_to_rgb("#0F8"),
            Some(Rgb {
                r: 0,
                g: 255,
                b: 136
            })
        );
        assert_eq!(
            hex_to_rgb("#00ff7F"),
            Some(Rgb {
                r: 0,
                g: 255,
                b: 127
            })
        );
        assert_eq!(
            hex_to_rgb("0x0000FF"),
            Some(Rgb { r: 0, g: 0, b: 255 })
        );
        assert_eq!(
            hex_to_rgb("0Xa1B2c3"),
            Some(Rgb {
                r: 0xA1,
                g: 0xB2,
                b: 0xC3
            })
        );
        assert_eq!(
            hex_to_rgb("  #123456  "),
            Some(Rgb {
                r: 0x12,
                g: 0x34,
                b: 0x56
            })
        );
    }

    #[test]
    fn rejects_invalid_hex_input() {
        for text in [
            "",
            "#",
            "#12",
            "#1234",
            "#12345",
            "#1234567",
            "#gggggg",
            "0x12345",
            "0x1234567",
            "0xgggggg",
            "123456",
            "#12 456",
            "#-12345",
        ] {
            assert_eq!(hex_to_rgb(text), None, "should reject {text:?}");
        }
    }

    #[test]
    fn formats_uppercase_hex() {
        assert_eq!(
            rgb_to_hex(Rgb {
                r: 0x0a,
                g: 0xBC,
                b: 0xff
            }),
            "#0ABCFF"
        );
        assert_eq!(rgb_to_hex(Rgb { r: 0, g: 0, b: 0 }), "#000000");
    }

    #[test]
    fn hue_of_pure_primaries() {
        assert_hue(rgb_to_hsv(Rgb { r: 255, g: 0, b: 0 }), 0.0);
        assert_hue(rgb_to_hsv(Rgb { r: 0, g: 255, b: 0 }), 120.0);
        assert_hue(rgb_to_hsv(Rgb { r: 0, g: 0, b: 255 }), 240.0);
    }

    #[test]
    fn hsv_round_trips_several_colors() {
        for rgb in [
            Rgb { r: 0, g: 0, b: 0 },
            Rgb {
                r: 255,
                g: 255,
                b: 255,
            },
            Rgb {
                r: 128,
                g: 64,
                b: 32,
            },
            Rgb {
                r: 12,
                g: 200,
                b: 150,
            },
            Rgb {
                r: 250,
                g: 10,
                b: 90,
            },
            Rgb {
                r: 70,
                g: 70,
                b: 70,
            },
        ] {
            assert_rgb_close(hsv_to_rgb(rgb_to_hsv(rgb)), rgb);
        }
    }

    #[test]
    fn black_and_white_have_maximum_contrast() {
        let black = Rgb { r: 0, g: 0, b: 0 };
        let white = Rgb {
            r: 255,
            g: 255,
            b: 255,
        };
        assert!((contrast(black, white) - 21.0).abs() < 0.0001);
        assert!((contrast(white, black) - 21.0).abs() < 0.0001);
    }

    #[test]
    fn same_color_has_unit_contrast() {
        for rgb in [
            Rgb { r: 0, g: 0, b: 0 },
            Rgb {
                r: 255,
                g: 255,
                b: 255,
            },
            Rgb {
                r: 12,
                g: 200,
                b: 150,
            },
        ] {
            assert!((contrast(rgb, rgb) - 1.0).abs() < 0.0001);
        }
    }

    #[test]
    fn luminance_is_ordered_dark_to_light() {
        let black = Rgb { r: 0, g: 0, b: 0 };
        let blue = Rgb { r: 0, g: 0, b: 255 };
        let red = Rgb { r: 255, g: 0, b: 0 };
        let green = Rgb { r: 0, g: 255, b: 0 };
        let white = Rgb {
            r: 255,
            g: 255,
            b: 255,
        };

        assert!(luminance(black) < luminance(blue));
        assert!(luminance(blue) < luminance(red));
        assert!(luminance(red) < luminance(green));
        assert!(luminance(green) < luminance(white));
    }
}
