//! Two-pass `BoxConstraints` layout engine producing a resolved `LayoutNode` tree.

use std::collections::HashMap;

use crate::color::{Color, LinearGradient};
use crate::element::ElementNode;
use crate::font;
use crate::geometry::{Alignment, BoxConstraints, EdgeInsets, Offset, Rect, Size};
use crate::widget::{
    Axis, CrossAxisAlignment, ElementId, Key, MainAxisAlignment, MainAxisSize, TextAlign, Widget,
};

/// Optional live interaction state injected during layout (scroll positions,
/// live text field buffers, focused element).
#[derive(Debug, Default, Clone, Copy)]
pub struct LayoutState<'a> {
    pub scroll_offsets: Option<&'a HashMap<ElementId, f32>>,
    pub text_values: Option<&'a HashMap<ElementId, String>>,
    pub focused_id: Option<ElementId>,
}

/// Resolved paint properties attached to each `LayoutNode`.
#[derive(Debug, Clone)]
pub enum PaintData {
    None,
    Text {
        text: String,
        scale: u32,
        color: Color,
        bold: bool,
        align: TextAlign,
    },
    Container {
        /// Painted box rectangle in absolute coordinates (margin excluded).
        box_rect: Rect,
        color: Option<Color>,
        gradient: Option<LinearGradient>,
        border_color: Option<Color>,
        border_width: f32,
        border_radius: f32,
    },
    Button {
        label: String,
        background: Color,
        foreground: Color,
        border_radius: f32,
        scale: u32,
    },
    Opacity {
        opacity: f32,
    },
    ScrollViewport {
        viewport_rect: Rect,
        content_size: Size,
        axis: Axis,
        scroll_offset: f32,
        max_scroll: f32,
        show_scrollbar: bool,
    },
    TextField {
        label: Option<String>,
        value: String,
        placeholder: String,
        focused: bool,
        scale: u32,
        /// Input box rectangle (excluding optional label above it).
        box_rect: Rect,
        padding: EdgeInsets,
        border_radius: f32,
        text_color: Color,
        placeholder_color: Color,
        label_color: Color,
        background: Color,
        border_color: Color,
        focused_border_color: Color,
        caret_color: Color,
    },
}

/// A laid-out node with resolved absolute `rect` and paint payload.
#[derive(Debug, Clone)]
pub struct LayoutNode {
    pub element_id: ElementId,
    pub widget_type: &'static str,
    pub key: Option<Key>,
    /// Absolute bounding rectangle in framebuffer coordinates.
    pub rect: Rect,
    /// Offset relative to parent's origin.
    pub local_offset: Offset,
    /// Constraints received from parent during layout.
    pub constraints: BoxConstraints,
    pub paint_data: PaintData,
    pub children: Vec<LayoutNode>,
}

impl LayoutNode {
    /// Translates this node, any inner paint rects, and all descendants by `(dx, dy)`.
    pub fn shift(&mut self, dx: f32, dy: f32) {
        self.rect = self.rect.translate(dx, dy);
        match self.paint_data {
            PaintData::Container {
                ref mut box_rect, ..
            }
            | PaintData::TextField {
                ref mut box_rect, ..
            } => {
                *box_rect = box_rect.translate(dx, dy);
            }
            PaintData::ScrollViewport {
                ref mut viewport_rect,
                ..
            } => {
                *viewport_rect = viewport_rect.translate(dx, dy);
            }
            _ => {}
        }
        for child in &mut self.children {
            child.shift(dx, dy);
        }
    }
}

/// Performs root layout for `element` tightly constrained to `viewport`.
pub fn layout_root(element: &ElementNode, viewport: Size) -> LayoutNode {
    let constraints = BoxConstraints::tight(viewport);
    layout_node_with_state(element, constraints, &LayoutState::default())
}

/// Performs root layout injecting live interaction state (scroll offsets, text
/// field values, focus).
pub fn layout_root_with_state(
    element: &ElementNode,
    viewport: Size,
    state: &LayoutState<'_>,
) -> LayoutNode {
    let constraints = BoxConstraints::tight(viewport);
    layout_node_with_state(element, constraints, state)
}

/// Lays out `element` under `constraints` with its own origin at `(0, 0)`.
pub fn layout_node(element: &ElementNode, constraints: BoxConstraints) -> LayoutNode {
    layout_node_with_state(element, constraints, &LayoutState::default())
}

/// Lays out `element` under `constraints` using optional live interaction state.
pub fn layout_node_with_state(
    element: &ElementNode,
    constraints: BoxConstraints,
    state: &LayoutState<'_>,
) -> LayoutNode {
    match &element.widget {
        Widget::Text(t) => {
            let scale = font::font_size_to_scale(t.font_size);
            let measured = font::measure_text(&t.text, scale);
            let size = constraints.constrain(measured);
            LayoutNode {
                element_id: element.id,
                widget_type: element.widget_type,
                key: element.key.clone(),
                rect: Rect::from_origin_size(Offset::ZERO, size),
                local_offset: Offset::ZERO,
                constraints,
                paint_data: PaintData::Text {
                    text: t.text.clone(),
                    scale,
                    color: t.color,
                    bold: t.bold,
                    align: t.align,
                },
                children: Vec::new(),
            }
        }
        Widget::SizedBox(sb) => {
            let enforced = BoxConstraints::tight_for(sb.width, sb.height).enforce(constraints);
            let (size, children) = if let Some(child_el) = element.children.first() {
                let child_node = layout_node_with_state(child_el, enforced, state);
                let sz = constraints.constrain(child_node.rect.size());
                (sz, vec![child_node])
            } else {
                let desired = Size::new(
                    sb.width.unwrap_or(0.0),
                    sb.height.unwrap_or(0.0),
                );
                let sz = enforced.constrain(desired);
                (constraints.constrain(sz), Vec::new())
            };
            LayoutNode {
                element_id: element.id,
                widget_type: element.widget_type,
                key: element.key.clone(),
                rect: Rect::from_origin_size(Offset::ZERO, size),
                local_offset: Offset::ZERO,
                constraints,
                paint_data: PaintData::None,
                children,
            }
        }
        Widget::Padding(p) => {
            let inner = constraints.deflate(p.padding);
            let (size, children) = if let Some(child_el) = element.children.first() {
                let mut child_node = layout_node_with_state(child_el, inner, state);
                child_node.local_offset = Offset::new(p.padding.left, p.padding.top);
                child_node.shift(p.padding.left, p.padding.top);
                let total = Size::new(
                    child_node.rect.width + p.padding.horizontal(),
                    child_node.rect.height + p.padding.vertical(),
                );
                (constraints.constrain(total), vec![child_node])
            } else {
                (constraints.constrain(p.padding.collapsed_size()), Vec::new())
            };
            LayoutNode {
                element_id: element.id,
                widget_type: element.widget_type,
                key: element.key.clone(),
                rect: Rect::from_origin_size(Offset::ZERO, size),
                local_offset: Offset::ZERO,
                constraints,
                paint_data: PaintData::None,
                children,
            }
        }
        Widget::Center(_) => layout_align(element, constraints, Alignment::CENTER, state),
        Widget::Align(a) => layout_align(element, constraints, a.alignment, state),
        Widget::Container(c) => {
            let margin = c.margin;
            let border_w = if c.border_color.is_some() && c.border_width > 0.0 {
                c.border_width
            } else {
                0.0
            };
            let border_insets = EdgeInsets::all(border_w);
            let total_inner_insets = EdgeInsets::only(
                c.padding.left + border_insets.left,
                c.padding.top + border_insets.top,
                c.padding.right + border_insets.right,
                c.padding.bottom + border_insets.bottom,
            );

            let after_margin = constraints.deflate(margin);
            let box_constraints = if c.width.is_some() || c.height.is_some() {
                BoxConstraints::tight_for(c.width, c.height).enforce(after_margin)
            } else {
                after_margin
            };

            let child_constraints = box_constraints.deflate(total_inner_insets);
            let (box_size, children) = if let Some(child_el) = element.children.first() {
                let mut child_node = layout_node_with_state(child_el, child_constraints, state);
                let cx = margin.left + total_inner_insets.left;
                let cy = margin.top + total_inner_insets.top;
                child_node.local_offset = Offset::new(cx, cy);
                child_node.shift(cx, cy);
                let desired = Size::new(
                    child_node.rect.width + total_inner_insets.horizontal(),
                    child_node.rect.height + total_inner_insets.vertical(),
                );
                (box_constraints.constrain(desired), vec![child_node])
            } else {
                let sz = if box_constraints.is_tight() {
                    Size::new(box_constraints.min_width, box_constraints.min_height)
                } else if c.width.is_some() || c.height.is_some() {
                    box_constraints.constrain(Size::new(
                        c.width.unwrap_or(box_constraints.max_width),
                        c.height.unwrap_or(box_constraints.max_height),
                    ))
                } else {
                    box_constraints.biggest_or(Size::ZERO)
                };
                (sz, Vec::new())
            };

            let outer_size = constraints.constrain(Size::new(
                box_size.width + margin.horizontal(),
                box_size.height + margin.vertical(),
            ));
            let box_rect = Rect::from_ltwh(margin.left, margin.top, box_size.width, box_size.height);

            LayoutNode {
                element_id: element.id,
                widget_type: element.widget_type,
                key: element.key.clone(),
                rect: Rect::from_origin_size(Offset::ZERO, outer_size),
                local_offset: Offset::ZERO,
                constraints,
                paint_data: PaintData::Container {
                    box_rect,
                    color: c.color,
                    gradient: c.gradient.clone(),
                    border_color: c.border_color,
                    border_width: border_w,
                    border_radius: c.border_radius,
                },
                children,
            }
        }
        Widget::Row(r) => layout_flex(
            element,
            constraints,
            Axis::Horizontal,
            r.main_axis_alignment,
            r.cross_axis_alignment,
            r.main_axis_size,
            r.spacing,
            state,
        ),
        Widget::Column(col) => layout_flex(
            element,
            constraints,
            Axis::Vertical,
            col.main_axis_alignment,
            col.cross_axis_alignment,
            col.main_axis_size,
            col.spacing,
            state,
        ),
        Widget::Expanded(_) => {
            // Standalone Expanded outside Row/Column simply passes constraints to its child.
            if let Some(child_el) = element.children.first() {
                let child_node = layout_node_with_state(child_el, constraints, state);
                let sz = child_node.rect.size();
                LayoutNode {
                    element_id: element.id,
                    widget_type: element.widget_type,
                    key: element.key.clone(),
                    rect: Rect::from_origin_size(Offset::ZERO, sz),
                    local_offset: Offset::ZERO,
                    constraints,
                    paint_data: PaintData::None,
                    children: vec![child_node],
                }
            } else {
                LayoutNode {
                    element_id: element.id,
                    widget_type: element.widget_type,
                    key: element.key.clone(),
                    rect: Rect::ZERO,
                    local_offset: Offset::ZERO,
                    constraints,
                    paint_data: PaintData::None,
                    children: Vec::new(),
                }
            }
        }
        Widget::Button(b) => {
            let scale = font::font_size_to_scale(b.font_size);
            let label_sz = font::measure_text(&b.label, scale);
            let desired = Size::new(
                label_sz.width + b.padding.horizontal(),
                label_sz.height + b.padding.vertical(),
            );
            let size = constraints.constrain(desired);
            LayoutNode {
                element_id: element.id,
                widget_type: element.widget_type,
                key: element.key.clone(),
                rect: Rect::from_origin_size(Offset::ZERO, size),
                local_offset: Offset::ZERO,
                constraints,
                paint_data: PaintData::Button {
                    label: b.label.clone(),
                    background: b.background,
                    foreground: b.foreground,
                    border_radius: b.border_radius,
                    scale,
                },
                children: Vec::new(),
            }
        }
        Widget::Opacity(o) => {
            let (sz, children) = if let Some(child_el) = element.children.first() {
                let child_node = layout_node_with_state(child_el, constraints, state);
                let s = child_node.rect.size();
                (s, vec![child_node])
            } else {
                (Size::ZERO, Vec::new())
            };
            LayoutNode {
                element_id: element.id,
                widget_type: element.widget_type,
                key: element.key.clone(),
                rect: Rect::from_origin_size(Offset::ZERO, sz),
                local_offset: Offset::ZERO,
                constraints,
                paint_data: PaintData::Opacity { opacity: o.opacity },
                children,
            }
        }
        Widget::Transform(tr) => {
            let (sz, children) = if let Some(child_el) = element.children.first() {
                let mut child_node = layout_node_with_state(child_el, constraints, state);
                let s = child_node.rect.size();
                child_node.local_offset = Offset::new(tr.dx, tr.dy);
                child_node.shift(tr.dx, tr.dy);
                (s, vec![child_node])
            } else {
                (Size::ZERO, Vec::new())
            };
            LayoutNode {
                element_id: element.id,
                widget_type: element.widget_type,
                key: element.key.clone(),
                rect: Rect::from_origin_size(Offset::ZERO, sz),
                local_offset: Offset::ZERO,
                constraints,
                paint_data: PaintData::None,
                children,
            }
        }
        Widget::SingleChildScrollView(sv) => {
            layout_single_child_scroll_view(element, constraints, sv, state)
        }
        Widget::ListView(lv) => layout_list_view(element, constraints, lv, state),
        Widget::TextField(tf) => layout_text_field(element, constraints, tf, state),
        Widget::Stateless(_) | Widget::Stateful(_) => {
            if let Some(child_el) = element.children.first() {
                let child_node = layout_node_with_state(child_el, constraints, state);
                let sz = child_node.rect.size();
                LayoutNode {
                    element_id: element.id,
                    widget_type: element.widget_type,
                    key: element.key.clone(),
                    rect: Rect::from_origin_size(Offset::ZERO, sz),
                    local_offset: Offset::ZERO,
                    constraints,
                    paint_data: PaintData::None,
                    children: vec![child_node],
                }
            } else {
                LayoutNode {
                    element_id: element.id,
                    widget_type: element.widget_type,
                    key: element.key.clone(),
                    rect: Rect::ZERO,
                    local_offset: Offset::ZERO,
                    constraints,
                    paint_data: PaintData::None,
                    children: Vec::new(),
                }
            }
        }
    }
}

fn layout_align(
    element: &ElementNode,
    constraints: BoxConstraints,
    alignment: Alignment,
    state: &LayoutState<'_>,
) -> LayoutNode {
    let loose = constraints.loosen();
    let (self_size, children) = if let Some(child_el) = element.children.first() {
        let mut child_node = layout_node_with_state(child_el, loose, state);
        let child_sz = child_node.rect.size();
        let own_sz = constraints.constrain(Size::new(
            if constraints.has_bounded_width() {
                constraints.max_width
            } else {
                child_sz.width
            },
            if constraints.has_bounded_height() {
                constraints.max_height
            } else {
                child_sz.height
            },
        ));
        let placed = alignment.inscribe(child_sz, Rect::from_origin_size(Offset::ZERO, own_sz));
        child_node.local_offset = placed.origin();
        child_node.shift(placed.x, placed.y);
        (own_sz, vec![child_node])
    } else {
        let own_sz = constraints.biggest_or(Size::ZERO);
        (constraints.constrain(own_sz), Vec::new())
    };

    LayoutNode {
        element_id: element.id,
        widget_type: element.widget_type,
        key: element.key.clone(),
        rect: Rect::from_origin_size(Offset::ZERO, self_size),
        local_offset: Offset::ZERO,
        constraints,
        paint_data: PaintData::None,
        children,
    }
}

fn axis_main(axis: Axis, size: Size) -> f32 {
    match axis {
        Axis::Horizontal => size.width,
        Axis::Vertical => size.height,
    }
}

fn axis_cross(axis: Axis, size: Size) -> f32 {
    match axis {
        Axis::Horizontal => size.height,
        Axis::Vertical => size.width,
    }
}

fn axis_size(axis: Axis, main: f32, cross: f32) -> Size {
    match axis {
        Axis::Horizontal => Size::new(main, cross),
        Axis::Vertical => Size::new(cross, main),
    }
}

fn axis_offset(axis: Axis, main: f32, cross: f32) -> Offset {
    match axis {
        Axis::Horizontal => Offset::new(main, cross),
        Axis::Vertical => Offset::new(cross, main),
    }
}

fn axis_constraints(
    axis: Axis,
    min_main: f32,
    max_main: f32,
    min_cross: f32,
    max_cross: f32,
) -> BoxConstraints {
    match axis {
        Axis::Horizontal => BoxConstraints::new(min_main, max_main, min_cross, max_cross),
        Axis::Vertical => BoxConstraints::new(min_cross, max_cross, min_main, max_main),
    }
}

fn resolve_scroll_offset(
    element_id: ElementId,
    default_offset: f32,
    max_scroll: f32,
    state: &LayoutState<'_>,
) -> f32 {
    let raw = state
        .scroll_offsets
        .and_then(|m| m.get(&element_id).copied())
        .unwrap_or(default_offset);
    if raw.is_nan() {
        0.0
    } else {
        raw.clamp(0.0, max_scroll.max(0.0))
    }
}

fn layout_single_child_scroll_view(
    element: &ElementNode,
    constraints: BoxConstraints,
    sv: &crate::widget::SingleChildScrollView,
    state: &LayoutState<'_>,
) -> LayoutNode {
    let vp_constraints = if sv.viewport_width.is_some() || sv.viewport_height.is_some() {
        BoxConstraints::tight_for(sv.viewport_width, sv.viewport_height).enforce(constraints)
    } else {
        constraints
    };
    let padded_w = vp_constraints.max_width;
    let padded_h = vp_constraints.max_height;
    let cross_limit = match sv.axis {
        Axis::Vertical => {
            if padded_w.is_finite() {
                (padded_w - sv.padding.horizontal()).max(0.0)
            } else {
                f32::INFINITY
            }
        }
        Axis::Horizontal => {
            if padded_h.is_finite() {
                (padded_h - sv.padding.vertical()).max(0.0)
            } else {
                f32::INFINITY
            }
        }
    };
    let child_constraints = axis_constraints(sv.axis, 0.0, f32::INFINITY, 0.0, cross_limit);

    let (mut child_opt, content_size) = if let Some(child_el) = element.children.first() {
        let node = layout_node_with_state(child_el, child_constraints, state);
        let sz = Size::new(
            node.rect.width + sv.padding.horizontal(),
            node.rect.height + sv.padding.vertical(),
        );
        (Some(node), sz)
    } else {
        (None, sv.padding.collapsed_size())
    };

    let vp_size = vp_constraints.constrain(Size::new(
        sv.viewport_width.unwrap_or_else(|| {
            if vp_constraints.has_bounded_width() {
                vp_constraints.max_width
            } else {
                content_size.width
            }
        }),
        sv.viewport_height.unwrap_or_else(|| {
            if vp_constraints.has_bounded_height() {
                vp_constraints.max_height
            } else {
                content_size.height
            }
        }),
    ));
    let outer_size = constraints.constrain(vp_size);
    let viewport_rect = Rect::from_origin_size(Offset::ZERO, outer_size);

    let computed_max = (axis_main(sv.axis, content_size) - axis_main(sv.axis, outer_size)).max(0.0);
    let max_scroll = match sv.max_scroll {
        Some(m) => m.max(0.0),
        None => computed_max,
    };
    let scroll_offset = resolve_scroll_offset(element.id, sv.scroll_offset, max_scroll, state);
    let (dx, dy) = match sv.axis {
        Axis::Vertical => (sv.padding.left, sv.padding.top - scroll_offset),
        Axis::Horizontal => (sv.padding.left - scroll_offset, sv.padding.top),
    };

    let mut children = Vec::new();
    if let Some(mut c) = child_opt.take() {
        c.local_offset = Offset::new(dx, dy);
        c.shift(dx, dy);
        children.push(c);
    }

    LayoutNode {
        element_id: element.id,
        widget_type: element.widget_type,
        key: element.key.clone(),
        rect: viewport_rect,
        local_offset: Offset::ZERO,
        constraints,
        paint_data: PaintData::ScrollViewport {
            viewport_rect,
            content_size,
            axis: sv.axis,
            scroll_offset,
            max_scroll,
            show_scrollbar: sv.show_scrollbar,
        },
        children,
    }
}

fn layout_list_view(
    element: &ElementNode,
    constraints: BoxConstraints,
    lv: &crate::widget::ListView,
    state: &LayoutState<'_>,
) -> LayoutNode {
    let vp_constraints = if lv.viewport_width.is_some() || lv.viewport_height.is_some() {
        BoxConstraints::tight_for(lv.viewport_width, lv.viewport_height).enforce(constraints)
    } else {
        constraints
    };
    let cross_limit = match lv.axis {
        Axis::Vertical => {
            if vp_constraints.max_width.is_finite() {
                (vp_constraints.max_width - lv.padding.horizontal()).max(0.0)
            } else {
                f32::INFINITY
            }
        }
        Axis::Horizontal => {
            if vp_constraints.max_height.is_finite() {
                (vp_constraints.max_height - lv.padding.vertical()).max(0.0)
            } else {
                f32::INFINITY
            }
        }
    };
    let child_min_cross = if cross_limit.is_finite() {
        cross_limit
    } else {
        0.0
    };
    let (child_min_main, child_max_main) = match lv.item_extent {
        Some(ext) => {
            let e = ext.max(0.0);
            (e, e)
        }
        None => (0.0, f32::INFINITY),
    };
    let child_constraints = axis_constraints(
        lv.axis,
        child_min_main,
        child_max_main,
        child_min_cross,
        cross_limit,
    );

    let spacing = lv.spacing.max(0.0);
    let mut raw_children = Vec::with_capacity(element.children.len());
    let mut main_cursor = 0.0f32;
    let mut max_cross = 0.0f32;

    for (idx, child_el) in element.children.iter().enumerate() {
        if idx > 0 {
            main_cursor += spacing;
        }
        let node = layout_node_with_state(child_el, child_constraints, state);
        let sz = node.rect.size();
        max_cross = max_cross.max(axis_cross(lv.axis, sz));
        raw_children.push((main_cursor, node));
        main_cursor += axis_main(lv.axis, sz);
    }

    let content_size = match lv.axis {
        Axis::Vertical => Size::new(
            max_cross + lv.padding.horizontal(),
            main_cursor + lv.padding.vertical(),
        ),
        Axis::Horizontal => Size::new(
            main_cursor + lv.padding.horizontal(),
            max_cross + lv.padding.vertical(),
        ),
    };

    let vp_size = vp_constraints.constrain(Size::new(
        lv.viewport_width.unwrap_or_else(|| {
            if vp_constraints.has_bounded_width() {
                vp_constraints.max_width
            } else {
                content_size.width
            }
        }),
        lv.viewport_height.unwrap_or_else(|| {
            if vp_constraints.has_bounded_height() {
                vp_constraints.max_height
            } else {
                content_size.height
            }
        }),
    ));
    let outer_size = constraints.constrain(vp_size);
    let viewport_rect = Rect::from_origin_size(Offset::ZERO, outer_size);

    let computed_max = (axis_main(lv.axis, content_size) - axis_main(lv.axis, outer_size)).max(0.0);
    let max_scroll = match lv.max_scroll {
        Some(m) => m.max(0.0),
        None => computed_max,
    };
    let scroll_offset = resolve_scroll_offset(element.id, lv.scroll_offset, max_scroll, state);

    let mut children = Vec::with_capacity(raw_children.len());
    for (pos_main, mut node) in raw_children {
        let (dx, dy) = match lv.axis {
            Axis::Vertical => (lv.padding.left, lv.padding.top + pos_main - scroll_offset),
            Axis::Horizontal => (lv.padding.left + pos_main - scroll_offset, lv.padding.top),
        };
        node.local_offset = Offset::new(dx, dy);
        node.shift(dx, dy);
        children.push(node);
    }

    LayoutNode {
        element_id: element.id,
        widget_type: element.widget_type,
        key: element.key.clone(),
        rect: viewport_rect,
        local_offset: Offset::ZERO,
        constraints,
        paint_data: PaintData::ScrollViewport {
            viewport_rect,
            content_size,
            axis: lv.axis,
            scroll_offset,
            max_scroll,
            show_scrollbar: lv.show_scrollbar,
        },
        children,
    }
}

fn layout_text_field(
    element: &ElementNode,
    constraints: BoxConstraints,
    tf: &crate::widget::TextField,
    state: &LayoutState<'_>,
) -> LayoutNode {
    let scale = font::font_size_to_scale(tf.font_size);
    let line_h = (font::GLYPH_HEIGHT * scale) as f32;
    let label_h = if tf.label.is_some() {
        (font::GLYPH_HEIGHT as f32) + 4.0
    } else {
        0.0
    };
    let value = state
        .text_values
        .and_then(|m| m.get(&element.id).cloned())
        .unwrap_or_else(|| tf.value.clone());
    let focused = match state.focused_id {
        Some(fid) => fid == element.id,
        None => tf.focused,
    };

    let sample_text = if !value.is_empty() {
        value.as_str()
    } else if !tf.placeholder.is_empty() {
        tf.placeholder.as_str()
    } else {
        "            "
    };
    let measured = font::measure_text(sample_text, scale);
    let default_w = tf
        .width
        .unwrap_or_else(|| {
            if constraints.has_bounded_width() {
                constraints.max_width.min(measured.width.max(160.0) + tf.padding.horizontal())
            } else {
                measured.width.max(160.0) + tf.padding.horizontal()
            }
        });
    let box_h = line_h + tf.padding.vertical();
    let total_size = constraints.constrain(Size::new(default_w, label_h + box_h));
    let actual_box_h = (total_size.height - label_h).max(0.0);
    let box_rect = Rect::from_ltwh(0.0, label_h, total_size.width, actual_box_h);

    LayoutNode {
        element_id: element.id,
        widget_type: element.widget_type,
        key: element.key.clone(),
        rect: Rect::from_origin_size(Offset::ZERO, total_size),
        local_offset: Offset::ZERO,
        constraints,
        paint_data: PaintData::TextField {
            label: tf.label.clone(),
            value,
            placeholder: tf.placeholder.clone(),
            focused,
            scale,
            box_rect,
            padding: tf.padding,
            border_radius: tf.border_radius,
            text_color: tf.text_color,
            placeholder_color: tf.placeholder_color,
            label_color: tf.label_color,
            background: tf.background,
            border_color: tf.border_color,
            focused_border_color: tf.focused_border_color,
            caret_color: tf.caret_color,
        },
        children: Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_flex(
    element: &ElementNode,
    constraints: BoxConstraints,
    axis: Axis,
    main_align: MainAxisAlignment,
    cross_align: CrossAxisAlignment,
    main_axis_size: MainAxisSize,
    spacing: f32,
    state: &LayoutState<'_>,
) -> LayoutNode {
    let count = element.children.len();
    let spacing = spacing.max(0.0);
    let total_spacing = if count > 1 {
        spacing * (count - 1) as f32
    } else {
        0.0
    };

    let (max_main, max_cross, min_main, min_cross) = match axis {
        Axis::Horizontal => (
            constraints.max_width,
            constraints.max_height,
            constraints.min_width,
            constraints.min_height,
        ),
        Axis::Vertical => (
            constraints.max_height,
            constraints.max_width,
            constraints.min_height,
            constraints.min_width,
        ),
    };

    let (child_min_cross, child_max_cross) =
        if cross_align == CrossAxisAlignment::Stretch && max_cross.is_finite() {
            (max_cross, max_cross)
        } else {
            (0.0, max_cross)
        };

    let mut laid_out: Vec<Option<LayoutNode>> = vec![None; count];
    let mut non_flex_main = 0.0f32;
    let mut max_child_cross = 0.0f32;
    let mut total_flex: u64 = 0;
    let mut last_flex_idx: Option<usize> = None;

    // Pass 1: measure non-flex children with unbounded main axis.
    for (idx, child) in element.children.iter().enumerate() {
        if let Widget::Expanded(ref exp) = child.widget {
            total_flex += exp.flex.max(1) as u64;
            last_flex_idx = Some(idx);
            continue;
        }
        let child_constraints =
            axis_constraints(axis, 0.0, f32::INFINITY, child_min_cross, child_max_cross);
        let node = layout_node_with_state(child, child_constraints, state);
        let sz = node.rect.size();
        non_flex_main += axis_main(axis, sz);
        max_child_cross = max_child_cross.max(axis_cross(axis, sz));
        laid_out[idx] = Some(node);
    }

    // Pass 2: distribute remaining main-axis space among Expanded children.
    let remaining_main = if max_main.is_finite() {
        (max_main - non_flex_main - total_spacing).max(0.0)
    } else {
        0.0
    };

    let mut flex_main_sum = 0.0f32;
    let mut allocated_flex = 0.0f32;
    if total_flex > 0 {
        for (idx, child) in element.children.iter().enumerate() {
            let Widget::Expanded(ref exp) = child.widget else {
                continue;
            };
            let share = if !max_main.is_finite() {
                0.0
            } else if Some(idx) == last_flex_idx {
                (remaining_main - allocated_flex).max(0.0)
            } else {
                let s = remaining_main * (exp.flex.max(1) as f32 / total_flex as f32);
                allocated_flex += s;
                s
            };
            let child_constraints =
                axis_constraints(axis, share, share, child_min_cross, child_max_cross);
            let node = layout_node_with_state(child, child_constraints, state);
            let sz = node.rect.size();
            flex_main_sum += axis_main(axis, sz);
            max_child_cross = max_child_cross.max(axis_cross(axis, sz));
            laid_out[idx] = Some(node);
        }
    }

    let used_children_main = non_flex_main + flex_main_sum;
    let ideal_main = used_children_main + total_spacing;
    let resolved_main = if main_axis_size == MainAxisSize::Max && max_main.is_finite() {
        max_main
    } else {
        ideal_main
    }
    .clamp(min_main, max_main);

    let ideal_cross = if cross_align == CrossAxisAlignment::Stretch && max_cross.is_finite() {
        max_cross
    } else {
        max_child_cross
    };
    let resolved_cross = ideal_cross.clamp(min_cross, max_cross);

    let free_space = (resolved_main - used_children_main - total_spacing).max(0.0);
    let (leading, gap) = match main_align {
        MainAxisAlignment::Start => (0.0, spacing),
        MainAxisAlignment::End => (free_space, spacing),
        MainAxisAlignment::Center => (free_space * 0.5, spacing),
        MainAxisAlignment::SpaceBetween => {
            let extra = if count > 1 {
                free_space / (count - 1) as f32
            } else {
                0.0
            };
            (0.0, spacing + extra)
        }
        MainAxisAlignment::SpaceAround => {
            let step = if count > 0 {
                free_space / count as f32
            } else {
                0.0
            };
            (step * 0.5, spacing + step)
        }
        MainAxisAlignment::SpaceEvenly => {
            let step = free_space / (count + 1) as f32;
            (step, spacing + step)
        }
    };

    let mut cursor_main = leading;
    let mut children = Vec::with_capacity(count);
    for mut node in laid_out.into_iter().flatten() {
        let child_sz = node.rect.size();
        let child_cross = axis_cross(axis, child_sz);
        let cross_pos = match cross_align {
            CrossAxisAlignment::Start | CrossAxisAlignment::Stretch => 0.0,
            CrossAxisAlignment::Center => (resolved_cross - child_cross) * 0.5,
            CrossAxisAlignment::End => resolved_cross - child_cross,
        };
        let off = axis_offset(axis, cursor_main, cross_pos);
        node.local_offset = off;
        node.shift(off.dx, off.dy);
        cursor_main += axis_main(axis, child_sz) + gap;
        children.push(node);
    }

    let final_size = constraints.constrain(axis_size(axis, resolved_main, resolved_cross));
    LayoutNode {
        element_id: element.id,
        widget_type: element.widget_type,
        key: element.key.clone(),
        rect: Rect::from_origin_size(Offset::ZERO, final_size),
        local_offset: Offset::ZERO,
        constraints,
        paint_data: PaintData::None,
        children,
    }
}
