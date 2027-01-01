//! Pure-Rust Flutter-compatible widget framework, element reconciliation engine,
//! two-pass `BoxConstraints` layout solver, and CPU software pixel rasterizer.
//!
//! This crate intentionally has **zero external dependencies** (pure `std`) and
//! contains no `unsafe` code. It is decoupled from any GUI host (`egui`/`eframe`).

#![forbid(unsafe_code)]

pub mod animation;
pub mod canvas;
pub mod color;
pub mod element;
pub mod font;
pub mod geometry;
pub mod layout;
pub mod preview;
pub mod renderer;
pub mod spec;
pub mod widget;

pub use animation::{lerp_color, lerp_f32, AnimationController, AnimationStatus, Curve, Tween};
pub use canvas::Framebuffer;
pub use color::{Color, LinearGradient};
pub use element::{AppHost, ElementNode, WidgetSnapshot};
pub use font::{font_size_to_scale, glyph_for, measure_text, GLYPH_ADVANCE, GLYPH_HEIGHT, GLYPH_WIDTH, LINE_HEIGHT};
pub use geometry::{Alignment, BoxConstraints, EdgeInsets, Offset, Rect, Size};
pub use layout::{layout_node, layout_node_with_state, layout_root, layout_root_with_state, LayoutNode, LayoutState, PaintData};
pub use preview::{create_counter_app, CounterApp, CounterState, LIMITATIONS, SUPPORTED_WIDGETS};
pub use renderer::{paint_tree, render_app, render_widget};
pub use spec::{build_widget, build_widget_with_context, parse_widget_spec, SpecError, WidgetSpec};
pub use widget::{
    Align, Axis, BuildContext, Button, ButtonCallback, Center, Column, Container,
    CrossAxisAlignment, ElementId, Expanded, Key, ListView, MainAxisAlignment, MainAxisSize,
    Opacity, Padding, Row, SingleChildScrollView, SizedBox, State, StatefulWidget,
    StatelessWidget, Text, TextAlign, TextCallback, TextField, ThemeData, Transform, Widget,
};

#[cfg(test)]
mod tests;
