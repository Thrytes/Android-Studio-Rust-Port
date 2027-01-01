//! Color and gradient primitives with Porter-Duff source-over alpha blending.

use crate::geometry::Alignment;

/// An immutable 32-bit ARGB color value (`0xAARRGGBB`), matching Flutter's `Color`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Color(pub u32);

impl Color {
    pub const TRANSPARENT: Self = Self::from_argb(0x00, 0x00, 0x00, 0x00);
    pub const WHITE: Self = Self::from_rgb(0xFF, 0xFF, 0xFF);
    pub const BLACK: Self = Self::from_rgb(0x00, 0x00, 0x00);
    pub const RED: Self = Self::from_rgb(0xE5, 0x39, 0x35);
    pub const GREEN: Self = Self::from_rgb(0x43, 0xA0, 0x47);
    pub const BLUE: Self = Self::from_rgb(0x1E, 0x88, 0xE5);
    pub const INDIGO: Self = Self::from_rgb(0x3F, 0x51, 0xB5);
    pub const GREY: Self = Self::from_rgb(0x9E, 0x9E, 0x9E);

    #[inline]
    pub const fn from_argb(a: u8, r: u8, g: u8, b: u8) -> Self {
        Self(((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32))
    }

    #[inline]
    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self::from_argb(0xFF, r, g, b)
    }

    #[inline]
    pub const fn from_rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self::from_argb(a, r, g, b)
    }

    #[inline]
    pub const fn alpha(self) -> u8 {
        ((self.0 >> 24) & 0xFF) as u8
    }

    #[inline]
    pub const fn red(self) -> u8 {
        ((self.0 >> 16) & 0xFF) as u8
    }

    #[inline]
    pub const fn green(self) -> u8 {
        ((self.0 >> 8) & 0xFF) as u8
    }

    #[inline]
    pub const fn blue(self) -> u8 {
        (self.0 & 0xFF) as u8
    }

    #[inline]
    pub const fn to_argb(self) -> u32 {
        self.0
    }

    #[inline]
    pub const fn to_rgba_bytes(self) -> [u8; 4] {
        [self.red(), self.green(), self.blue(), self.alpha()]
    }

    #[inline]
    pub const fn with_alpha(self, a: u8) -> Self {
        Self::from_argb(a, self.red(), self.green(), self.blue())
    }

    /// Returns a copy with alpha scaled to the given opacity in `[0.0, 1.0]`.
    #[inline]
    pub fn with_opacity(self, opacity: f32) -> Self {
        let clamped = if opacity.is_nan() {
            0.0
        } else {
            opacity.clamp(0.0, 1.0)
        };
        let a = (clamped * 255.0).round() as u8;
        self.with_alpha(a)
    }

    /// Blends `src` over `self` (destination) using Porter-Duff source-over compositing.
    pub fn blend(self, src: Color) -> Color {
        let sa = src.alpha() as u32;
        if sa == 0 {
            return self;
        }
        if sa == 255 {
            return src;
        }
        let da = self.alpha() as u32;
        if da == 0 {
            return src;
        }

        let inv_sa = 255 - sa;
        let out_a = sa + (da * inv_sa + 127) / 255;
        if out_a == 0 {
            return Color::TRANSPARENT;
        }

        let blend_ch = |sc: u8, dc: u8| -> u8 {
            let num = (sc as u32) * sa * 255 + (dc as u32) * da * inv_sa;
            let den = out_a * 255;
            ((num + den / 2) / den).min(255) as u8
        };

        Color::from_argb(
            out_a.min(255) as u8,
            blend_ch(src.red(), self.red()),
            blend_ch(src.green(), self.green()),
            blend_ch(src.blue(), self.blue()),
        )
    }

    /// Linearly interpolates between `self` and `other` with factor `t` in `[0.0, 1.0]`.
    pub fn lerp(self, other: Color, t: f32) -> Color {
        let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
        let inv = 1.0 - t;
        let ch = |a: u8, b: u8| -> u8 { ((a as f32) * inv + (b as f32) * t).round().clamp(0.0, 255.0) as u8 };
        Color::from_argb(
            ch(self.alpha(), other.alpha()),
            ch(self.red(), other.red()),
            ch(self.green(), other.green()),
            ch(self.blue(), other.blue()),
        )
    }
}

/// A multi-stop linear gradient between two `Alignment` endpoints.
#[derive(Debug, Clone, PartialEq)]
pub struct LinearGradient {
    pub colors: Vec<Color>,
    pub stops: Vec<f32>,
    pub begin: Alignment,
    pub end: Alignment,
}

impl LinearGradient {
    pub fn new(colors: Vec<Color>, begin: Alignment, end: Alignment) -> Self {
        Self {
            colors,
            stops: Vec::new(),
            begin,
            end,
        }
    }

    pub fn with_stops(mut self, stops: Vec<f32>) -> Self {
        self.stops = stops;
        self
    }

    /// Samples the gradient color at normalized position `t` in `[0.0, 1.0]`.
    pub fn sample(&self, t: f32) -> Color {
        match self.colors.len() {
            0 => Color::TRANSPARENT,
            1 => self.colors[0],
            n => {
                let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
                if self.stops.len() == n {
                    if t <= self.stops[0] {
                        return self.colors[0];
                    }
                    for i in 0..n - 1 {
                        let s0 = self.stops[i];
                        let s1 = self.stops[i + 1];
                        if t <= s1 {
                            let span = s1 - s0;
                            let local = if span.abs() < f32::EPSILON {
                                1.0
                            } else {
                                (t - s0) / span
                            };
                            return self.colors[i].lerp(self.colors[i + 1], local);
                        }
                    }
                    self.colors[n - 1]
                } else {
                    let scaled = t * (n - 1) as f32;
                    let idx = (scaled.floor() as usize).min(n - 2);
                    let frac = scaled - idx as f32;
                    self.colors[idx].lerp(self.colors[idx + 1], frac)
                }
            }
        }
    }
}
