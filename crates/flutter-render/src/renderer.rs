//! Paint traversal mapping a resolved `LayoutNode` tree onto a `Framebuffer`.

use crate::canvas::Framebuffer;
use crate::color::Color;
use crate::element::AppHost;
use crate::font;
use crate::geometry::{Offset, Rect};
use crate::layout::{LayoutNode, PaintData};
use crate::widget::{Axis, TextAlign, Widget};

/// Clears `fb` to `bg` and paints the entire `LayoutNode` tree in pre-order.
pub fn paint_tree(layout: &LayoutNode, fb: &mut Framebuffer, bg: Color) {
    fb.clear(bg);
    paint_node(layout, fb);
}

fn collect_subtree_bounds(node: &LayoutNode, acc: &mut Option<Rect>) {
    let r = node.rect;
    if !r.is_empty() {
        *acc = Some(match *acc {
            Some(existing) => union_rect(existing, r),
            None => r,
        });
    }
    for child in &node.children {
        collect_subtree_bounds(child, acc);
    }
}

fn union_rect(a: Rect, b: Rect) -> Rect {
    let l = a.left().min(b.left());
    let t = a.top().min(b.top());
    let r = a.right().max(b.right());
    let bot = a.bottom().max(b.bottom());
    Rect::from_ltwh(l, t, (r - l).max(0.0), (bot - t).max(0.0))
}

fn paint_node(node: &LayoutNode, fb: &mut Framebuffer) {
    match &node.paint_data {
        PaintData::None => {
            for child in &node.children {
                paint_node(child, fb);
            }
        }
        PaintData::Container {
            box_rect,
            color,
            gradient,
            border_color,
            border_width,
            border_radius,
        } => {
            if let Some(ref grad) = gradient {
                fb.fill_rounded_linear_gradient(*box_rect, *border_radius, grad);
            } else if let Some(c) = color {
                fb.fill_rounded_rect(*box_rect, *border_radius, *c);
            }

            // Clip child subtree to container box bounds so content does not bleed outside.
            fb.push_clip(*box_rect);
            for child in &node.children {
                paint_node(child, fb);
            }
            fb.pop_clip();

            if let Some(bc) = border_color {
                if *border_width > 0.0 {
                    fb.stroke_rounded_rect(*box_rect, *border_radius, *border_width, *bc);
                }
            }
        }
        PaintData::Text {
            text,
            scale,
            color,
            bold,
            align,
        } => {
            let measured = font::measure_text(text, *scale);
            let x = match align {
                TextAlign::Left => node.rect.x,
                TextAlign::Center => node.rect.x + (node.rect.width - measured.width).max(0.0) * 0.5,
                TextAlign::Right => node.rect.x + (node.rect.width - measured.width).max(0.0),
            };
            if *scale >= 2 {
                fb.draw_text_smooth(text, x, node.rect.y, *scale as f32, *color, *bold);
            } else {
                fb.draw_text(text, x, node.rect.y, *scale, *color, *bold);
            }
        }
        PaintData::Button {
            label,
            background,
            foreground,
            border_radius,
            scale,
        } => {
            fb.fill_rounded_rect(node.rect, *border_radius, *background);
            // Subtle inner highlight border for crisp visual separation.
            let border = Color::WHITE.with_alpha(48);
            fb.stroke_rounded_rect(node.rect, *border_radius, 1.0, border);
            let label_sz = font::measure_text(label, *scale);
            let tx = node.rect.x + (node.rect.width - label_sz.width) * 0.5;
            let ty = node.rect.y + (node.rect.height - label_sz.height) * 0.5;
            fb.push_clip(node.rect);
            fb.draw_text(label, tx, ty, *scale, *foreground, true);
            fb.pop_clip();
        }
        PaintData::Opacity { opacity } => {
            let op = if opacity.is_nan() {
                0.0
            } else {
                opacity.clamp(0.0, 1.0)
            };
            if op <= 0.001 {
                return;
            }
            if op >= 0.999 {
                for child in &node.children {
                    paint_node(child, fb);
                }
                return;
            }
            let mut bounds_opt = None;
            collect_subtree_bounds(node, &mut bounds_opt);
            let Some(subtree_bounds) = bounds_opt else {
                return;
            };
            let off = fb.current_offset();
            let world_bounds = subtree_bounds.translate(off.dx, off.dy);
            let visible = world_bounds.intersect(&fb.current_clip()).intersect(&fb.bounds());
            if visible.is_empty() {
                return;
            }
            let ox = visible.left().floor() as i32;
            let oy = visible.top().floor() as i32;
            let lw = (visible.right().ceil() as i32 - ox).max(0) as u32;
            let lh = (visible.bottom().ceil() as i32 - oy).max(0) as u32;
            if lw == 0 || lh == 0 {
                return;
            }
            let mut layer = Framebuffer::new(lw, lh);
            layer.push_offset(Offset::new(off.dx - ox as f32, off.dy - oy as f32));
            for child in &node.children {
                paint_node(child, &mut layer);
            }
            layer.pop_offset();
            fb.composite_layer(&layer, ox, oy, op);
        }
        PaintData::ScrollViewport {
            viewport_rect,
            content_size,
            axis,
            scroll_offset,
            max_scroll,
            show_scrollbar,
        } => {
            fb.push_clip(*viewport_rect);
            for child in &node.children {
                paint_node(child, fb);
            }
            if *show_scrollbar && *max_scroll > 0.0 {
                paint_scrollbar(
                    fb,
                    *viewport_rect,
                    *content_size,
                    *axis,
                    *scroll_offset,
                    *max_scroll,
                );
            }
            fb.pop_clip();
        }
        PaintData::TextField {
            label,
            value,
            placeholder,
            focused,
            scale,
            box_rect,
            padding,
            border_radius,
            text_color,
            placeholder_color,
            label_color,
            background,
            border_color,
            focused_border_color,
            caret_color,
        } => {
            if let Some(ref lbl) = label {
                fb.draw_text(lbl, node.rect.x, node.rect.y, 1, *label_color, true);
            }

            fb.fill_rounded_rect(*box_rect, *border_radius, *background);

            let inner = box_rect.deflate(*padding);
            fb.push_clip(inner);
            let line_h = (font::GLYPH_HEIGHT * (*scale).max(1)) as f32;
            let text_y = inner.y + (inner.height - line_h) * 0.5;
            if value.is_empty() {
                if !placeholder.is_empty() {
                    fb.draw_text(placeholder, inner.x, text_y, *scale, *placeholder_color, false);
                }
            } else {
                fb.draw_text(value, inner.x, text_y, *scale, *text_color, false);
            }

            if *focused {
                let text_w = if value.is_empty() {
                    0.0
                } else {
                    font::measure_text(value, *scale).width + 2.0
                };
                let caret_x = inner.x + text_w;
                let caret_h = (line_h + 2.0).min(inner.height.max(line_h));
                let caret_y = inner.y + (inner.height - caret_h) * 0.5;
                fb.fill_rect(Rect::from_ltwh(caret_x, caret_y, 2.0, caret_h), *caret_color);
            }
            fb.pop_clip();

            let (bc, bw) = if *focused {
                (*focused_border_color, 2.0)
            } else {
                (*border_color, 1.0)
            };
            fb.stroke_rounded_rect(*box_rect, *border_radius, bw, bc);
        }
    }
}

fn paint_scrollbar(
    fb: &mut Framebuffer,
    viewport_rect: Rect,
    content_size: crate::geometry::Size,
    axis: Axis,
    scroll_offset: f32,
    max_scroll: f32,
) {
    let thickness = 5.0;
    let margin = 2.0;
    let track_color = Color::from_argb(32, 0x1E, 0x24, 0x30);
    let thumb_color = Color::from_argb(115, 0x3F, 0x51, 0xB5);

    match axis {
        Axis::Vertical => {
            if viewport_rect.height <= 8.0 || viewport_rect.width <= thickness + margin {
                return;
            }
            let track = Rect::from_ltwh(
                viewport_rect.right() - thickness - margin,
                viewport_rect.y + margin,
                thickness,
                (viewport_rect.height - 2.0 * margin).max(0.0),
            );
            fb.fill_rounded_rect(track, thickness * 0.5, track_color);

            let content_h = content_size.height.max(viewport_rect.height);
            let ratio = (viewport_rect.height / content_h).clamp(0.1, 1.0);
            let thumb_h = (track.height * ratio).max(16.0).min(track.height);
            let travel = (track.height - thumb_h).max(0.0);
            let frac = if max_scroll > 0.0 {
                (scroll_offset / max_scroll).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let thumb = Rect::from_ltwh(track.x, track.y + travel * frac, thickness, thumb_h);
            fb.fill_rounded_rect(thumb, thickness * 0.5, thumb_color);
        }
        Axis::Horizontal => {
            if viewport_rect.width <= 8.0 || viewport_rect.height <= thickness + margin {
                return;
            }
            let track = Rect::from_ltwh(
                viewport_rect.x + margin,
                viewport_rect.bottom() - thickness - margin,
                (viewport_rect.width - 2.0 * margin).max(0.0),
                thickness,
            );
            fb.fill_rounded_rect(track, thickness * 0.5, track_color);

            let content_w = content_size.width.max(viewport_rect.width);
            let ratio = (viewport_rect.width / content_w).clamp(0.1, 1.0);
            let thumb_w = (track.width * ratio).max(16.0).min(track.width);
            let travel = (track.width - thumb_w).max(0.0);
            let frac = if max_scroll > 0.0 {
                (scroll_offset / max_scroll).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let thumb = Rect::from_ltwh(track.x + travel * frac, track.y, thumb_w, thickness);
            fb.fill_rounded_rect(thumb, thickness * 0.5, thumb_color);
        }
    }
}

/// Mounts, lays out, and paints a standalone `Widget` into a fresh `Framebuffer`.
pub fn render_widget(widget: Widget, width: u32, height: u32, bg: Color) -> (Framebuffer, LayoutNode) {
    let mut host = AppHost::new(widget, width, height);
    let fb = host.render(bg);
    let layout = host
        .last_layout()
        .cloned()
        .expect("AppHost always produces a layout tree");
    (fb, layout)
}

/// Resizes `host`'s viewport (if needed), flushes pending state updates, and renders a frame.
pub fn render_app(host: &mut AppHost, width: u32, height: u32, bg: Color) -> Framebuffer {
    let current = host.viewport();
    if current.width.round() as u32 != width || current.height.round() as u32 != height {
        host.set_viewport(width, height);
    }
    host.render(bg)
}
