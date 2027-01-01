//! Core 2D geometry and box-constraint primitives modeled after Flutter's
//! `dart:ui` and `package:flutter/rendering.dart`.

use std::ops::{Add, Sub};

/// A 2D size with non-negative logical pixel dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const ZERO: Self = Self {
        width: 0.0,
        height: 0.0,
    };

    #[inline]
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }

    #[inline]
    pub fn is_finite(&self) -> bool {
        self.width.is_finite() && self.height.is_finite()
    }
}

/// A 2D displacement or point offset.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Offset {
    pub dx: f32,
    pub dy: f32,
}

impl Offset {
    pub const ZERO: Self = Self { dx: 0.0, dy: 0.0 };

    #[inline]
    pub const fn new(dx: f32, dy: f32) -> Self {
        Self { dx, dy }
    }

    #[inline]
    pub fn translate(&self, dx: f32, dy: f32) -> Self {
        Self {
            dx: self.dx + dx,
            dy: self.dy + dy,
        }
    }
}

impl Add for Offset {
    type Output = Self;

    #[inline]
    fn add(self, rhs: Self) -> Self::Output {
        Self {
            dx: self.dx + rhs.dx,
            dy: self.dy + rhs.dy,
        }
    }
}

impl Sub for Offset {
    type Output = Self;

    #[inline]
    fn sub(self, rhs: Self) -> Self::Output {
        Self {
            dx: self.dx - rhs.dx,
            dy: self.dy - rhs.dy,
        }
    }
}

/// An axis-aligned rectangle defined by its top-left origin and size.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const ZERO: Self = Self {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    };

    #[inline]
    pub const fn from_ltwh(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    #[inline]
    pub const fn from_origin_size(origin: Offset, size: Size) -> Self {
        Self {
            x: origin.dx,
            y: origin.dy,
            width: size.width,
            height: size.height,
        }
    }

    #[inline]
    pub const fn left(&self) -> f32 {
        self.x
    }

    #[inline]
    pub const fn top(&self) -> f32 {
        self.y
    }

    #[inline]
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    #[inline]
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    #[inline]
    pub const fn origin(&self) -> Offset {
        Offset {
            dx: self.x,
            dy: self.y,
        }
    }

    #[inline]
    pub const fn size(&self) -> Size {
        Size {
            width: self.width,
            height: self.height,
        }
    }

    #[inline]
    pub fn center(&self) -> Offset {
        Offset {
            dx: self.x + self.width * 0.5,
            dy: self.y + self.height * 0.5,
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }

    /// Returns `true` if the point `(px, py)` lies within the half-open box
    /// `[left, right) × [top, bottom)`.
    #[inline]
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.left() && px < self.right() && py >= self.top() && py < self.bottom()
    }

    /// Translates the rectangle by `(dx, dy)`.
    #[inline]
    pub fn translate(&self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            width: self.width,
            height: self.height,
        }
    }

    /// Returns the intersection of two rectangles, or `Rect::ZERO` if disjoint.
    pub fn intersect(&self, other: &Rect) -> Self {
        let l = self.left().max(other.left());
        let t = self.top().max(other.top());
        let r = self.right().min(other.right());
        let b = self.bottom().min(other.bottom());
        if r <= l || b <= t {
            Self::ZERO
        } else {
            Self::from_ltwh(l, t, r - l, b - t)
        }
    }

    /// Shrinks the rectangle inward by `insets`, clamping dimensions at zero.
    pub fn deflate(&self, insets: EdgeInsets) -> Self {
        let width = (self.width - insets.horizontal()).max(0.0);
        let height = (self.height - insets.vertical()).max(0.0);
        Self::from_ltwh(self.x + insets.left, self.y + insets.top, width, height)
    }

    /// Expands the rectangle outward by `insets`.
    pub fn inflate(&self, insets: EdgeInsets) -> Self {
        Self::from_ltwh(
            self.x - insets.left,
            self.y - insets.top,
            self.width + insets.horizontal(),
            self.height + insets.vertical(),
        )
    }
}

/// Immutable offsets in each of the four cardinal directions.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EdgeInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl EdgeInsets {
    pub const ZERO: Self = Self {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };

    #[inline]
    pub const fn all(value: f32) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }

    #[inline]
    pub const fn symmetric(horizontal: f32, vertical: f32) -> Self {
        Self {
            top: vertical,
            right: horizontal,
            bottom: vertical,
            left: horizontal,
        }
    }

    #[inline]
    pub const fn only(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }

    #[inline]
    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }

    #[inline]
    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }

    #[inline]
    pub fn collapsed_size(&self) -> Size {
        Size::new(self.horizontal(), self.vertical())
    }
}

/// A point within a rectangle where `(-1, -1)` is top-left, `(0, 0)` is center,
/// and `(1, 1)` is bottom-right.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Alignment {
    pub x: f32,
    pub y: f32,
}

impl Alignment {
    pub const TOP_LEFT: Self = Self { x: -1.0, y: -1.0 };
    pub const TOP_CENTER: Self = Self { x: 0.0, y: -1.0 };
    pub const TOP_RIGHT: Self = Self { x: 1.0, y: -1.0 };
    pub const CENTER_LEFT: Self = Self { x: -1.0, y: 0.0 };
    pub const CENTER: Self = Self { x: 0.0, y: 0.0 };
    pub const CENTER_RIGHT: Self = Self { x: 1.0, y: 0.0 };
    pub const BOTTOM_LEFT: Self = Self { x: -1.0, y: 1.0 };
    pub const BOTTOM_CENTER: Self = Self { x: 0.0, y: 1.0 };
    pub const BOTTOM_RIGHT: Self = Self { x: 1.0, y: 1.0 };

    #[inline]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Computes the top-left offset of a child of size `child_size` positioned
    /// inside a parent of size `parent_size`.
    pub fn along_offset(&self, available: Offset) -> Offset {
        let center_x = available.dx * 0.5;
        let center_y = available.dy * 0.5;
        Offset::new(center_x + self.x * center_x, center_y + self.y * center_y)
    }

    /// Returns a rectangle of `size` positioned inside `container`.
    pub fn inscribe(&self, size: Size, container: Rect) -> Rect {
        let avail = Offset::new(
            (container.width - size.width).max(0.0),
            (container.height - size.height).max(0.0),
        );
        let offset = self.along_offset(avail);
        Rect::from_ltwh(
            container.x + offset.dx,
            container.y + offset.dy,
            size.width,
            size.height,
        )
    }
}

/// Immutable layout constraints for box layout, matching Flutter's `BoxConstraints`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxConstraints {
    pub min_width: f32,
    pub max_width: f32,
    pub min_height: f32,
    pub max_height: f32,
}

impl Default for BoxConstraints {
    fn default() -> Self {
        Self::unbounded()
    }
}

impl BoxConstraints {
    pub fn new(min_width: f32, max_width: f32, min_height: f32, max_height: f32) -> Self {
        let min_w = sanitize_non_negative(min_width);
        let max_w = sanitize_non_negative(max_width).max(min_w);
        let min_h = sanitize_non_negative(min_height);
        let max_h = sanitize_non_negative(max_height).max(min_h);
        Self {
            min_width: min_w,
            max_width: max_w,
            min_height: min_h,
            max_height: max_h,
        }
    }

    /// Creates tight constraints fixing both width and height to `size`.
    pub fn tight(size: Size) -> Self {
        let w = sanitize_non_negative(size.width);
        let h = sanitize_non_negative(size.height);
        Self {
            min_width: w,
            max_width: w,
            min_height: h,
            max_height: h,
        }
    }

    /// Creates loose constraints allowing any size from zero up to `size`.
    pub fn loose(size: Size) -> Self {
        Self {
            min_width: 0.0,
            max_width: sanitize_non_negative(size.width),
            min_height: 0.0,
            max_height: sanitize_non_negative(size.height),
        }
    }

    /// Creates constraints that are tight for whichever dimensions are `Some`.
    pub fn tight_for(width: Option<f32>, height: Option<f32>) -> Self {
        let (min_width, max_width) = match width {
            Some(w) => {
                let w = sanitize_non_negative(w);
                (w, w)
            }
            None => (0.0, f32::INFINITY),
        };
        let (min_height, max_height) = match height {
            Some(h) => {
                let h = sanitize_non_negative(h);
                (h, h)
            }
            None => (0.0, f32::INFINITY),
        };
        Self {
            min_width,
            max_width,
            min_height,
            max_height,
        }
    }

    /// Returns unbounded constraints allowing any non-negative size.
    pub const fn unbounded() -> Self {
        Self {
            min_width: 0.0,
            max_width: f32::INFINITY,
            min_height: 0.0,
            max_height: f32::INFINITY,
        }
    }

    /// Returns a copy with minimum dimensions set to zero.
    pub fn loosen(&self) -> Self {
        Self {
            min_width: 0.0,
            max_width: self.max_width,
            min_height: 0.0,
            max_height: self.max_height,
        }
    }

    /// Returns `true` if both width and height have equal min and max bounds.
    #[inline]
    pub fn is_tight(&self) -> bool {
        self.min_width == self.max_width && self.min_height == self.max_height
    }

    #[inline]
    pub fn has_bounded_width(&self) -> bool {
        self.max_width.is_finite()
    }

    #[inline]
    pub fn has_bounded_height(&self) -> bool {
        self.max_height.is_finite()
    }

    /// Clamps `size` to satisfy these constraints.
    pub fn constrain(&self, size: Size) -> Size {
        Size::new(
            clamp_bound(size.width, self.min_width, self.max_width),
            clamp_bound(size.height, self.min_height, self.max_height),
        )
    }

    /// Returns new constraints that respect both `self` and `other`.
    pub fn enforce(&self, other: BoxConstraints) -> Self {
        let min_width = self.min_width.clamp(other.min_width, other.max_width);
        let max_width = self.max_width.clamp(other.min_width, other.max_width);
        let min_height = self.min_height.clamp(other.min_height, other.max_height);
        let max_height = self.max_height.clamp(other.min_height, other.max_height);
        Self::new(min_width, max_width, min_height, max_height)
    }

    /// Shrinks both minimum and maximum constraints by `edges`, keeping values
    /// non-negative and preserving `min <= max`.
    pub fn deflate(&self, edges: EdgeInsets) -> Self {
        let h = edges.horizontal();
        let v = edges.vertical();
        let min_w = (self.min_width - h).max(0.0);
        let max_w = if self.max_width.is_finite() {
            (self.max_width - h).max(min_w)
        } else {
            f32::INFINITY
        };
        let min_h = (self.min_height - v).max(0.0);
        let max_h = if self.max_height.is_finite() {
            (self.max_height - v).max(min_h)
        } else {
            f32::INFINITY
        };
        Self {
            min_width: min_w,
            max_width: max_w,
            min_height: min_h,
            max_height: max_h,
        }
    }

    /// Returns the largest finite size permitted by these constraints, using
    /// `fallback` for any unbounded dimension.
    pub fn biggest_or(&self, fallback: Size) -> Size {
        Size::new(
            if self.max_width.is_finite() {
                self.max_width
            } else {
                fallback.width
            },
            if self.max_height.is_finite() {
                self.max_height
            } else {
                fallback.height
            },
        )
    }
}

#[inline]
fn sanitize_non_negative(v: f32) -> f32 {
    if v.is_nan() || v < 0.0 {
        0.0
    } else {
        v
    }
}

#[inline]
fn clamp_bound(value: f32, min: f32, max: f32) -> f32 {
    let v = sanitize_non_negative(value);
    if v < min {
        min
    } else if v > max {
        max
    } else {
        v
    }
}
