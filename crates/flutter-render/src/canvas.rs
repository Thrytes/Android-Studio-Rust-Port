//! CPU software RGBA8 framebuffer rasterizer with clip/offset stacks and
//! zero-dependency BMP/PPM image export.

use crate::color::{Color, LinearGradient};
use crate::font::{self, GLYPH_ADVANCE, GLYPH_HEIGHT, GLYPH_WIDTH, LINE_HEIGHT};
use crate::geometry::{Offset, Rect};

/// Row-major RGBA8 pixel buffer with clip-rectangle and translation stacks.
#[derive(Debug, Clone)]
pub struct Framebuffer {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    clips: Vec<Rect>,
    offsets: Vec<Offset>,
}

impl Framebuffer {
    /// Creates a new transparent framebuffer of `width x height` pixels.
    /// Zero-size dimensions are supported safely without panicking.
    pub fn new(width: u32, height: u32) -> Self {
        let len = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        Self {
            width,
            height,
            pixels: vec![0; len],
            clips: Vec::new(),
            offsets: Vec::new(),
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    #[inline]
    pub fn bounds(&self) -> Rect {
        Rect::from_ltwh(0.0, 0.0, self.width as f32, self.height as f32)
    }

    /// Returns the accumulated translation offset on top of the stack.
    #[inline]
    pub fn current_offset(&self) -> Offset {
        self.offsets.last().copied().unwrap_or(Offset::ZERO)
    }

    /// Returns the active clip rectangle in framebuffer coordinates.
    #[inline]
    pub fn current_clip(&self) -> Rect {
        self.clips.last().copied().unwrap_or_else(|| self.bounds())
    }

    /// Pushes a translation offset relative to the current offset.
    pub fn push_offset(&mut self, offset: Offset) {
        let next = self.current_offset() + offset;
        self.offsets.push(next);
    }

    /// Pops the most recently pushed translation offset (no-op if empty).
    pub fn pop_offset(&mut self) {
        self.offsets.pop();
    }

    /// Pushes a clip rectangle expressed in current local coordinates,
    /// intersecting it with the active clip and framebuffer bounds.
    pub fn push_clip(&mut self, rect: Rect) {
        let off = self.current_offset();
        let translated = rect.translate(off.dx, off.dy);
        let next = self.current_clip().intersect(&translated);
        self.clips.push(next);
    }

    /// Pops the most recently pushed clip rectangle (no-op if empty).
    pub fn pop_clip(&mut self) {
        self.clips.pop();
    }

    /// Clears the entire framebuffer to `color`, ignoring clip and offset stacks.
    pub fn clear(&mut self, color: Color) {
        let rgba = color.to_rgba_bytes();
        for chunk in self.pixels.chunks_exact_mut(4) {
            chunk.copy_from_slice(&rgba);
        }
    }

    /// Reads the color at `(x, y)`. Returns `Color::TRANSPARENT` if out of bounds.
    pub fn pixel_at(&self, x: u32, y: u32) -> Color {
        if x >= self.width || y >= self.height {
            return Color::TRANSPARENT;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        if idx + 4 > self.pixels.len() {
            return Color::TRANSPARENT;
        }
        Color::from_rgba(
            self.pixels[idx],
            self.pixels[idx + 1],
            self.pixels[idx + 2],
            self.pixels[idx + 3],
        )
    }

    /// Counts pixels whose RGBA value differs from `bg`.
    pub fn count_non_bg_pixels(&self, bg: Color) -> usize {
        let bg_rgba = bg.to_rgba_bytes();
        self.pixels
            .chunks_exact(4)
            .filter(|px| *px != bg_rgba)
            .count()
    }

    /// Counts the number of pixels that differ between `self` and `other`.
    /// Any non-overlapping area when dimensions differ counts as differing pixels.
    pub fn diff_pixels(&self, other: &Framebuffer) -> usize {
        let common_w = self.width.min(other.width);
        let common_h = self.height.min(other.height);
        let mut diffs = 0usize;

        for y in 0..common_h {
            for x in 0..common_w {
                if self.pixel_at(x, y) != other.pixel_at(x, y) {
                    diffs += 1;
                }
            }
        }

        let self_total = (self.width as usize).saturating_mul(self.height as usize);
        let other_total = (other.width as usize).saturating_mul(other.height as usize);
        let common_total = (common_w as usize).saturating_mul(common_h as usize);
        diffs + (self_total - common_total) + (other_total - common_total)
    }

    /// Alpha-blends `color` at framebuffer coordinate `(x, y)` if inside bounds and active clip.
    #[inline]
    pub fn blend_pixel(&mut self, x: i32, y: i32, color: Color) {
        if self.is_empty() || color.alpha() == 0 {
            return;
        }
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let clip = self.current_clip();
        let fx = x as f32 + 0.5;
        let fy = y as f32 + 0.5;
        if fx < clip.left() || fx > clip.right() || fy < clip.top() || fy > clip.bottom() {
            return;
        }

        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        if idx + 4 > self.pixels.len() {
            return;
        }
        let dst = Color::from_rgba(
            self.pixels[idx],
            self.pixels[idx + 1],
            self.pixels[idx + 2],
            self.pixels[idx + 3],
        );
        let out = dst.blend(color);
        self.pixels[idx..idx + 4].copy_from_slice(&out.to_rgba_bytes());
    }

    /// Computes clipped integer bounds `[x0..x1, y0..y1)` for a local-space rectangle.
    fn clipped_bounds(&self, rect: Rect) -> Option<(i32, i32, i32, i32, Rect)> {
        if self.is_empty() || rect.is_empty() {
            return None;
        }
        let off = self.current_offset();
        let world = rect.translate(off.dx, off.dy);
        let visible = world.intersect(&self.current_clip()).intersect(&self.bounds());
        if visible.is_empty() {
            return None;
        }
        let x0 = (visible.left().floor() as i32).max(0);
        let y0 = (visible.top().floor() as i32).max(0);
        let x1 = (visible.right().ceil() as i32).min(self.width as i32);
        let y1 = (visible.bottom().ceil() as i32).min(self.height as i32);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some((x0, y0, x1, y1, world))
    }

    /// Fills an axis-aligned rectangle with Porter-Duff source-over blending.
    pub fn fill_rect(&mut self, rect: Rect, color: Color) {
        if color.alpha() == 0 {
            return;
        }
        let Some((x0, y0, x1, y1, _)) = self.clipped_bounds(rect) else {
            return;
        };
        for y in y0..y1 {
            for x in x0..x1 {
                self.blend_pixel(x, y, color);
            }
        }
    }

    /// Fills a rounded rectangle using signed-distance-field corner anti-aliasing.
    pub fn fill_rounded_rect(&mut self, rect: Rect, radius: f32, color: Color) {
        if color.alpha() == 0 {
            return;
        }
        let max_r = rect.width.min(rect.height) * 0.5;
        let r = radius.clamp(0.0, max_r.max(0.0));
        if r <= 0.01 {
            self.fill_rect(rect, color);
            return;
        }
        let Some((x0, y0, x1, y1, world)) = self.clipped_bounds(rect) else {
            return;
        };
        let cx = world.x + world.width * 0.5;
        let cy = world.y + world.height * 0.5;
        let hx = world.width * 0.5;
        let hy = world.height * 0.5;

        for y in y0..y1 {
            let py = y as f32 + 0.5;
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let d = rounded_box_sdf(px - cx, py - cy, hx, hy, r);
                if d <= -0.5 {
                    self.blend_pixel(x, y, color);
                } else if d < 0.5 {
                    let coverage = (0.5 - d).clamp(0.0, 1.0);
                    let a = ((color.alpha() as f32) * coverage).round() as u8;
                    if a > 0 {
                        self.blend_pixel(x, y, color.with_alpha(a));
                    }
                }
            }
        }
    }

    /// Strokes the interior border of an axis-aligned rectangle.
    pub fn stroke_rect(&mut self, rect: Rect, width: f32, color: Color) {
        if color.alpha() == 0 || width <= 0.0 || rect.is_empty() {
            return;
        }
        let t = width.min(rect.width * 0.5).min(rect.height * 0.5);
        // Top
        self.fill_rect(Rect::from_ltwh(rect.x, rect.y, rect.width, t), color);
        // Bottom
        self.fill_rect(
            Rect::from_ltwh(rect.x, rect.bottom() - t, rect.width, t),
            color,
        );
        // Left (between top and bottom to avoid double alpha blending corners)
        let inner_h = (rect.height - 2.0 * t).max(0.0);
        if inner_h > 0.0 {
            self.fill_rect(Rect::from_ltwh(rect.x, rect.y + t, t, inner_h), color);
            self.fill_rect(
                Rect::from_ltwh(rect.right() - t, rect.y + t, t, inner_h),
                color,
            );
        }
    }

    /// Strokes the interior border of a rounded rectangle.
    pub fn stroke_rounded_rect(&mut self, rect: Rect, radius: f32, width: f32, color: Color) {
        if color.alpha() == 0 || width <= 0.0 || rect.is_empty() {
            return;
        }
        let max_r = rect.width.min(rect.height) * 0.5;
        let r = radius.clamp(0.0, max_r.max(0.0));
        if r <= 0.01 {
            self.stroke_rect(rect, width, color);
            return;
        }
        let Some((x0, y0, x1, y1, world)) = self.clipped_bounds(rect) else {
            return;
        };
        let cx = world.x + world.width * 0.5;
        let cy = world.y + world.height * 0.5;
        let hx = world.width * 0.5;
        let hy = world.height * 0.5;
        let inner_hx = (hx - width).max(0.0);
        let inner_hy = (hy - width).max(0.0);
        let inner_r = (r - width).max(0.0);

        for y in y0..y1 {
            let py = y as f32 + 0.5;
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let outer_d = rounded_box_sdf(px - cx, py - cy, hx, hy, r);
                let inner_d = rounded_box_sdf(px - cx, py - cy, inner_hx, inner_hy, inner_r);
                let outer_cov = (0.5 - outer_d).clamp(0.0, 1.0);
                let inner_cov = (0.5 - inner_d).clamp(0.0, 1.0);
                let cov = (outer_cov - inner_cov).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let a = ((color.alpha() as f32) * cov).round() as u8;
                    if a > 0 {
                        self.blend_pixel(x, y, color.with_alpha(a));
                    }
                }
            }
        }
    }

    /// Fills a rectangle with a `LinearGradient`.
    pub fn fill_linear_gradient(&mut self, rect: Rect, gradient: &LinearGradient) {
        self.fill_rounded_linear_gradient(rect, 0.0, gradient);
    }

    /// Fills a rounded rectangle with a `LinearGradient`.
    pub fn fill_rounded_linear_gradient(
        &mut self,
        rect: Rect,
        radius: f32,
        gradient: &LinearGradient,
    ) {
        if gradient.colors.is_empty() {
            return;
        }
        let Some((x0, y0, x1, y1, world)) = self.clipped_bounds(rect) else {
            return;
        };
        let bx = world.x + (gradient.begin.x + 1.0) * 0.5 * world.width;
        let by = world.y + (gradient.begin.y + 1.0) * 0.5 * world.height;
        let ex = world.x + (gradient.end.x + 1.0) * 0.5 * world.width;
        let ey = world.y + (gradient.end.y + 1.0) * 0.5 * world.height;
        let dx = ex - bx;
        let dy = ey - by;
        let len_sq = dx * dx + dy * dy;

        let max_r = world.width.min(world.height) * 0.5;
        let r = radius.clamp(0.0, max_r.max(0.0));
        let cx = world.x + world.width * 0.5;
        let cy = world.y + world.height * 0.5;
        let hx = world.width * 0.5;
        let hy = world.height * 0.5;

        for y in y0..y1 {
            let py = y as f32 + 0.5;
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let coverage = if r > 0.01 {
                    let d = rounded_box_sdf(px - cx, py - cy, hx, hy, r);
                    (0.5 - d).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                if coverage <= 0.0 {
                    continue;
                }
                let t = if len_sq <= f32::EPSILON {
                    0.0
                } else {
                    ((px - bx) * dx + (py - by) * dy) / len_sq
                };
                let c = gradient.sample(t);
                let a = ((c.alpha() as f32) * coverage).round() as u8;
                if a > 0 {
                    self.blend_pixel(x, y, c.with_alpha(a));
                }
            }
        }
    }

    /// Draws a 1-pixel line using Bresenham's algorithm.
    pub fn draw_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: Color) {
        if self.is_empty() || color.alpha() == 0 {
            return;
        }
        let off = self.current_offset();
        let mut ix0 = (x0 + off.dx).round() as i32;
        let mut iy0 = (y0 + off.dy).round() as i32;
        let ix1 = (x1 + off.dx).round() as i32;
        let iy1 = (y1 + off.dy).round() as i32;

        let dx = (ix1 - ix0).abs();
        let sx = if ix0 < ix1 { 1 } else { -1 };
        let dy = -(iy1 - iy0).abs();
        let sy = if iy0 < iy1 { 1 } else { -1 };
        let mut err = dx + dy;

        loop {
            self.blend_pixel(ix0, iy0, color);
            if ix0 == ix1 && iy0 == iy1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                ix0 += sx;
            }
            if e2 <= dx {
                err += dx;
                iy0 += sy;
            }
        }
    }

    /// Renders multi-line bitmap text at local position `(x, y)`.
    pub fn draw_text(&mut self, text: &str, x: f32, y: f32, scale: u32, color: Color, bold: bool) {
        if self.is_empty() || text.is_empty() || color.alpha() == 0 {
            return;
        }
        let scale = scale.max(1) as i32;
        let off = self.current_offset();
        let base_x = (x + off.dx).round() as i32;
        let base_y = (y + off.dy).round() as i32;

        for (line_idx, line) in text.split('\n').enumerate() {
            let line_y = base_y + (line_idx as i32) * (LINE_HEIGHT as i32) * scale;
            for (char_idx, ch) in line.chars().enumerate() {
                let glyph = font::glyph_for(ch);
                let char_x = base_x + (char_idx as i32) * (GLYPH_ADVANCE as i32) * scale;
                for (row, &bits) in glyph.iter().enumerate().take(GLYPH_HEIGHT as usize) {
                    for col in 0..GLYPH_WIDTH {
                        if (bits & (1 << (GLYPH_WIDTH - 1 - col))) != 0 {
                            let px0 = char_x + (col as i32) * scale;
                            let py0 = line_y + (row as i32) * scale;
                            let extra_w = if bold { 1 } else { 0 };
                            for sy in 0..scale {
                                for sx in 0..(scale + extra_w) {
                                    self.blend_pixel(px0 + sx, py0 + sy, color);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Renders multi-line text using smooth bilinear + smoothstep anti-aliased
    /// upsampling so scaled headings (`scale >= 2.0`) look crisp without jagged blocks.
    ///
    /// At `scale <= 1.0`, delegates to `draw_text` to keep tiny glyphs pixel-sharp.
    pub fn draw_text_smooth(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        scale: f32,
        color: Color,
        bold: bool,
    ) {
        if self.is_empty() || text.is_empty() || color.alpha() == 0 {
            return;
        }
        let scale = if scale.is_nan() { 1.0 } else { scale.max(1.0) };
        if scale <= 1.05 {
            self.draw_text(text, x, y, 1, color, bold);
            return;
        }

        let off = self.current_offset();
        let base_x = x + off.dx;
        let base_y = y + off.dy;
        let gw = GLYPH_WIDTH as usize;
        let gh = GLYPH_HEIGHT as usize;
        let pad_w = gw + 3; // 1px border left + optional bold column + 1px border right
        let pad_h = gh + 2; // 1px border top + 1px border bottom
        let bold_extra: usize = if bold { 1 } else { 0 };

        for (line_idx, line) in text.split('\n').enumerate() {
            let line_y = base_y + (line_idx as f32) * (LINE_HEIGHT as f32) * scale;
            for (char_idx, ch) in line.chars().enumerate() {
                let glyph = font::glyph_for(ch);
                let char_x = base_x + (char_idx as f32) * (GLYPH_ADVANCE as f32) * scale;

                // Build padded float bitmap (1px zero margin on all sides).
                let active_w = gw + bold_extra;
                let mut grid = [0.0f32; 8 * 9]; // max pad_w=8, pad_h=9
                let stride = pad_w;
                for row in 0..gh {
                    let bits = glyph[row];
                    for col in 0..gw {
                        if (bits & (1 << (gw - 1 - col))) != 0 {
                            grid[(row + 1) * stride + (col + 1)] = 1.0;
                            if bold && col + 1 < active_w {
                                grid[(row + 1) * stride + (col + 2)] = 1.0;
                            }
                        }
                    }
                }

                let out_w = ((active_w as f32) * scale).ceil() as i32;
                let out_h = ((gh as f32) * scale).ceil() as i32;
                let x0 = char_x.floor() as i32;
                let y0 = line_y.floor() as i32;

                // Sample with 1px bleed margin so anti-aliased edges taper softly.
                for sy in -1..=out_h {
                    let v = ((sy as f32 + 0.5) / scale + 0.5).clamp(0.0, (pad_h - 1) as f32);
                    let iy0 = v.floor() as usize;
                    let iy1 = (iy0 + 1).min(pad_h - 1);
                    let fy = v - iy0 as f32;

                    for sx in -1..=out_w {
                        let u = ((sx as f32 + 0.5) / scale + 0.5).clamp(0.0, (pad_w - 1) as f32);
                        let ix0 = u.floor() as usize;
                        let ix1 = (ix0 + 1).min(pad_w - 1);
                        let fx = u - ix0 as f32;

                        let s00 = grid[iy0 * stride + ix0];
                        let s10 = grid[iy0 * stride + ix1];
                        let s01 = grid[iy1 * stride + ix0];
                        let s11 = grid[iy1 * stride + ix1];

                        let top = s00 + (s10 - s00) * fx;
                        let bot = s01 + (s11 - s01) * fx;
                        let raw = top + (bot - top) * fy;

                        // Smoothstep SDF-like sharpening: rounds stair-step corners while keeping stems solid.
                        let cov = smoothstep(0.28, 0.72, raw);
                        if cov > 0.004 {
                            let a = ((color.alpha() as f32) * cov).round() as u8;
                            if a > 0 {
                                self.blend_pixel(x0 + sx, y0 + sy, color.with_alpha(a));
                            }
                        }
                    }
                }
            }
        }
    }

    /// Alpha-composites `layer` onto `self` at framebuffer position `(origin_x, origin_y)`,
    /// multiplying every source pixel's alpha by `opacity` in `[0.0, 1.0]`.
    pub fn composite_layer(&mut self, layer: &Framebuffer, origin_x: i32, origin_y: i32, opacity: f32) {
        let op = if opacity.is_nan() {
            0.0
        } else {
            opacity.clamp(0.0, 1.0)
        };
        if self.is_empty() || layer.is_empty() || op <= 0.001 {
            return;
        }
        for ly in 0..layer.height {
            let dy = origin_y + ly as i32;
            if dy < 0 || dy >= self.height as i32 {
                continue;
            }
            for lx in 0..layer.width {
                let dx = origin_x + lx as i32;
                if dx < 0 || dx >= self.width as i32 {
                    continue;
                }
                let src = layer.pixel_at(lx, ly);
                if src.alpha() == 0 {
                    continue;
                }
                let a = ((src.alpha() as f32) * op).round().clamp(0.0, 255.0) as u8;
                if a > 0 {
                    self.blend_pixel(dx, dy, src.with_alpha(a));
                }
            }
        }
    }

    /// Encodes the framebuffer as an uncompressed 32-bit BGRA BMP image (bottom-up).
    pub fn to_bmp(&self) -> Vec<u8> {
        let pixel_bytes = (self.width as u64)
            .saturating_mul(self.height as u64)
            .saturating_mul(4);
        let header_size: u32 = 54;
        let file_size = (header_size as u64).saturating_add(pixel_bytes) as u32;
        let image_size = pixel_bytes as u32;

        let mut out = Vec::with_capacity(file_size as usize);
        // BITMAPFILEHEADER (14 bytes)
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&file_size.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&header_size.to_le_bytes());

        // BITMAPINFOHEADER (40 bytes)
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&self.height.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB (uncompressed)
        out.extend_from_slice(&image_size.to_le_bytes());
        out.extend_from_slice(&2835u32.to_le_bytes()); // ~72 DPI X
        out.extend_from_slice(&2835u32.to_le_bytes()); // ~72 DPI Y
        out.extend_from_slice(&0u32.to_le_bytes()); // colors used
        out.extend_from_slice(&0u32.to_le_bytes()); // important colors

        // Bottom-up BGRA scanlines
        for y in (0..self.height).rev() {
            for x in 0..self.width {
                let c = self.pixel_at(x, y);
                out.push(c.blue());
                out.push(c.green());
                out.push(c.red());
                out.push(c.alpha());
            }
        }
        out
    }

    /// Encodes the framebuffer as a binary P6 PPM image (RGB, dropping alpha).
    pub fn to_ppm(&self) -> Vec<u8> {
        let header = format!("P6\n{} {}\n255\n", self.width, self.height);
        let rgb_len = (self.width as usize)
            .saturating_mul(self.height as usize)
            .saturating_mul(3);
        let mut out = Vec::with_capacity(header.len() + rgb_len);
        out.extend_from_slice(header.as_bytes());
        for chunk in self.pixels.chunks_exact(4) {
            out.push(chunk[0]);
            out.push(chunk[1]);
            out.push(chunk[2]);
        }
        out
    }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Signed distance from point `(px, py)` (relative to center) to a rounded box
/// with half-extents `(hx, hy)` and corner radius `r`.
#[inline]
fn rounded_box_sdf(px: f32, py: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = px.abs() - (hx - r);
    let qy = py.abs() - (hy - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}
