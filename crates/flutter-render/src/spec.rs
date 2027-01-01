//! Declarative JSON widget specification loader (`WidgetSpec`) enabling external
//! tools (e.g. `dart-vm`, hot-reload pipelines, or CLI previewers) to push UI
//! trees into `flutter-render` without recompiling Rust.
//!
//! Uses a pure-`std` recursive-descent JSON parser with zero external crates.

use std::collections::BTreeMap;
use std::fmt;

use crate::color::Color;
use crate::geometry::{Alignment, EdgeInsets};
use crate::widget::{
    Align, Axis, BuildContext, Button, Center, Column, Container, CrossAxisAlignment, Expanded,
    ListView, MainAxisAlignment, MainAxisSize, Opacity, Padding, Row, SingleChildScrollView,
    SizedBox, Text, TextAlign, TextField, Transform, Widget,
};

const MAX_JSON_DEPTH: usize = 64;

/// Error returned when parsing or validating a declarative `WidgetSpec` JSON payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecError {
    pub message: String,
    pub position: usize,
}

impl SpecError {
    pub fn new(message: impl Into<String>, position: usize) -> Self {
        Self {
            message: message.into(),
            position,
        }
    }
}

impl fmt::Display for SpecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WidgetSpec error at byte {}: {}", self.position, self.message)
    }
}

impl std::error::Error for SpecError {}

/// Serializable declarative description of a built-in `flutter-render` widget tree.
#[derive(Debug, Clone, PartialEq)]
pub enum WidgetSpec {
    Text {
        key: Option<String>,
        text: String,
        font_size: Option<f32>,
        color: Option<Color>,
        bold: Option<bool>,
        align: Option<TextAlign>,
    },
    Container {
        key: Option<String>,
        width: Option<f32>,
        height: Option<f32>,
        color: Option<Color>,
        padding: Option<EdgeInsets>,
        margin: Option<EdgeInsets>,
        border_color: Option<Color>,
        border_width: Option<f32>,
        border_radius: Option<f32>,
        child: Option<Box<WidgetSpec>>,
    },
    Padding {
        key: Option<String>,
        padding: EdgeInsets,
        child: Box<WidgetSpec>,
    },
    Center {
        key: Option<String>,
        child: Box<WidgetSpec>,
    },
    Align {
        key: Option<String>,
        alignment: Alignment,
        child: Box<WidgetSpec>,
    },
    SizedBox {
        key: Option<String>,
        width: Option<f32>,
        height: Option<f32>,
        child: Option<Box<WidgetSpec>>,
    },
    Row {
        key: Option<String>,
        main_axis_alignment: Option<MainAxisAlignment>,
        cross_axis_alignment: Option<CrossAxisAlignment>,
        main_axis_size: Option<MainAxisSize>,
        spacing: Option<f32>,
        children: Vec<WidgetSpec>,
    },
    Column {
        key: Option<String>,
        main_axis_alignment: Option<MainAxisAlignment>,
        cross_axis_alignment: Option<CrossAxisAlignment>,
        main_axis_size: Option<MainAxisSize>,
        spacing: Option<f32>,
        children: Vec<WidgetSpec>,
    },
    Expanded {
        key: Option<String>,
        flex: Option<u32>,
        child: Box<WidgetSpec>,
    },
    Button {
        key: Option<String>,
        label: String,
        background: Option<Color>,
        foreground: Option<Color>,
        padding: Option<EdgeInsets>,
        border_radius: Option<f32>,
        font_size: Option<f32>,
        action: Option<String>,
    },
    Opacity {
        key: Option<String>,
        opacity: f32,
        child: Box<WidgetSpec>,
    },
    Transform {
        key: Option<String>,
        dx: f32,
        dy: f32,
        child: Box<WidgetSpec>,
    },
    SingleChildScrollView {
        key: Option<String>,
        axis: Option<Axis>,
        scroll_offset: Option<f32>,
        max_scroll: Option<f32>,
        viewport_width: Option<f32>,
        viewport_height: Option<f32>,
        padding: Option<EdgeInsets>,
        show_scrollbar: Option<bool>,
        child: Box<WidgetSpec>,
    },
    ListView {
        key: Option<String>,
        axis: Option<Axis>,
        scroll_offset: Option<f32>,
        max_scroll: Option<f32>,
        viewport_width: Option<f32>,
        viewport_height: Option<f32>,
        spacing: Option<f32>,
        padding: Option<EdgeInsets>,
        item_extent: Option<f32>,
        show_scrollbar: Option<bool>,
        children: Vec<WidgetSpec>,
    },
    TextField {
        key: Option<String>,
        label: Option<String>,
        value: Option<String>,
        placeholder: Option<String>,
        focused: Option<bool>,
        font_size: Option<f32>,
        width: Option<f32>,
        padding: Option<EdgeInsets>,
        border_radius: Option<f32>,
        text_color: Option<Color>,
        placeholder_color: Option<Color>,
        label_color: Option<Color>,
        background: Option<Color>,
        border_color: Option<Color>,
        focused_border_color: Option<Color>,
        caret_color: Option<Color>,
    },
}

/// Parses a JSON string into a validated `WidgetSpec`.
pub fn parse_widget_spec(json: &str) -> Result<WidgetSpec, SpecError> {
    let mut parser = JsonParser::new(json);
    let value = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos < parser.bytes.len() {
        return Err(SpecError::new("unexpected trailing content", parser.pos));
    }
    value_to_spec(&value)
}

/// Instantiates a live `Widget` tree from a `WidgetSpec`.
pub fn build_widget(spec: &WidgetSpec) -> Widget {
    build_widget_inner(spec, None)
}

/// Instantiates a live `Widget` tree from a `WidgetSpec`, wiring any `Button.action`
/// names to `ctx.dispatch(action)`.
pub fn build_widget_with_context(spec: &WidgetSpec, ctx: &BuildContext) -> Widget {
    build_widget_inner(spec, Some(ctx))
}

fn build_widget_inner(spec: &WidgetSpec, ctx: Option<&BuildContext>) -> Widget {
    match spec {
        WidgetSpec::Text {
            key,
            text,
            font_size,
            color,
            bold,
            align,
        } => {
            let mut w = Text::new(text.clone());
            if let Some(k) = key {
                w = w.key(k.clone());
            }
            if let Some(fs) = font_size {
                w = w.font_size(*fs);
            }
            if let Some(c) = color {
                w = w.color(*c);
            }
            if let Some(b) = bold {
                w = w.bold(*b);
            }
            if let Some(a) = align {
                w = w.align(*a);
            }
            w.into()
        }
        WidgetSpec::Container {
            key,
            width,
            height,
            color,
            padding,
            margin,
            border_color,
            border_width,
            border_radius,
            child,
        } => {
            let mut w = Container::new();
            if let Some(k) = key {
                w = w.key(k.clone());
            }
            if let Some(width) = width {
                w = w.width(*width);
            }
            if let Some(height) = height {
                w = w.height(*height);
            }
            if let Some(c) = color {
                w = w.color(*c);
            }
            if let Some(p) = padding {
                w = w.padding(*p);
            }
            if let Some(m) = margin {
                w = w.margin(*m);
            }
            if let Some(bc) = border_color {
                w = w.border(*bc, border_width.unwrap_or(1.0));
            }
            if let Some(r) = border_radius {
                w = w.border_radius(*r);
            }
            if let Some(ch) = child {
                w = w.child(build_widget_inner(ch, ctx));
            }
            w.into()
        }
        WidgetSpec::Padding {
            key,
            padding,
            child,
        } => {
            let mut w = Padding::new(*padding, build_widget_inner(child, ctx));
            if let Some(k) = key {
                w = w.key(k.clone());
            }
            w.into()
        }
        WidgetSpec::Center { key, child } => {
            let mut w = Center::new(build_widget_inner(child, ctx));
            if let Some(k) = key {
                w = w.key(k.clone());
            }
            w.into()
        }
        WidgetSpec::Align {
            key,
            alignment,
            child,
        } => {
            let mut w = Align::new(*alignment, build_widget_inner(child, ctx));
            if let Some(k) = key {
                w = w.key(k.clone());
            }
            w.into()
        }
        WidgetSpec::SizedBox {
            key,
            width,
            height,
            child,
        } => {
            let mut w = SizedBox::new(*width, *height);
            if let Some(k) = key {
                w = w.key(k.clone());
            }
            if let Some(ch) = child {
                w = w.child(build_widget_inner(ch, ctx));
            }
            w.into()
        }
        WidgetSpec::Row {
            key,
            main_axis_alignment,
            cross_axis_alignment,
            main_axis_size,
            spacing,
            children,
        } => {
            let mut w = Row::new(
                children
                    .iter()
                    .map(|c| build_widget_inner(c, ctx))
                    .collect(),
            );
            if let Some(k) = key {
                w = w.key(k.clone());
            }
            if let Some(ma) = main_axis_alignment {
                w = w.main_axis_alignment(*ma);
            }
            if let Some(ca) = cross_axis_alignment {
                w = w.cross_axis_alignment(*ca);
            }
            if let Some(ms) = main_axis_size {
                w = w.main_axis_size(*ms);
            }
            if let Some(sp) = spacing {
                w = w.spacing(*sp);
            }
            w.into()
        }
        WidgetSpec::Column {
            key,
            main_axis_alignment,
            cross_axis_alignment,
            main_axis_size,
            spacing,
            children,
        } => {
            let mut w = Column::new(
                children
                    .iter()
                    .map(|c| build_widget_inner(c, ctx))
                    .collect(),
            );
            if let Some(k) = key {
                w = w.key(k.clone());
            }
            if let Some(ma) = main_axis_alignment {
                w = w.main_axis_alignment(*ma);
            }
            if let Some(ca) = cross_axis_alignment {
                w = w.cross_axis_alignment(*ca);
            }
            if let Some(ms) = main_axis_size {
                w = w.main_axis_size(*ms);
            }
            if let Some(sp) = spacing {
                w = w.spacing(*sp);
            }
            w.into()
        }
        WidgetSpec::Expanded { key, flex, child } => {
            let mut w = Expanded::new(flex.unwrap_or(1), build_widget_inner(child, ctx));
            if let Some(k) = key {
                w = w.key(k.clone());
            }
            w.into()
        }
        WidgetSpec::Button {
            key,
            label,
            background,
            foreground,
            padding,
            border_radius,
            font_size,
            action,
        } => {
            let mut w = Button::new(label.clone());
            if let Some(k) = key {
                w = w.key(k.clone());
            }
            if let Some(bg) = background {
                w = w.background(*bg);
            }
            if let Some(fg) = foreground {
                w = w.foreground(*fg);
            }
            if let Some(p) = padding {
                w = w.padding(*p);
            }
            if let Some(r) = border_radius {
                w = w.border_radius(*r);
            }
            if let Some(fs) = font_size {
                w = w.font_size(*fs);
            }
            if let (Some(act), Some(c)) = (action, ctx) {
                w = w.on_pressed(c.dispatch(act.clone()));
            }
            w.into()
        }
        WidgetSpec::Opacity {
            key,
            opacity,
            child,
        } => {
            let mut w = Opacity::new(*opacity, build_widget_inner(child, ctx));
            if let Some(k) = key {
                w = w.key(k.clone());
            }
            w.into()
        }
        WidgetSpec::Transform { key, dx, dy, child } => {
            let mut w = Transform::translate(*dx, *dy, build_widget_inner(child, ctx));
            if let Some(k) = key {
                w = w.key(k.clone());
            }
            w.into()
        }
        WidgetSpec::SingleChildScrollView {
            key,
            axis,
            scroll_offset,
            max_scroll,
            viewport_width,
            viewport_height,
            padding,
            show_scrollbar,
            child,
        } => {
            let mut w = SingleChildScrollView::new(build_widget_inner(child, ctx));
            if let Some(k) = key {
                w = w.key(k.clone());
            }
            if let Some(ax) = axis {
                w = w.axis(*ax);
            }
            if let Some(off) = scroll_offset {
                w = w.scroll_offset(*off);
            }
            if let Some(max) = max_scroll {
                w = w.max_scroll(*max);
            }
            if let Some(vw) = viewport_width {
                w = w.viewport_width(*vw);
            }
            if let Some(vh) = viewport_height {
                w = w.viewport_height(*vh);
            }
            if let Some(p) = padding {
                w = w.padding(*p);
            }
            if let Some(show) = show_scrollbar {
                w = w.show_scrollbar(*show);
            }
            w.into()
        }
        WidgetSpec::ListView {
            key,
            axis,
            scroll_offset,
            max_scroll,
            viewport_width,
            viewport_height,
            spacing,
            padding,
            item_extent,
            show_scrollbar,
            children,
        } => {
            let mut w = ListView::new(
                children
                    .iter()
                    .map(|c| build_widget_inner(c, ctx))
                    .collect(),
            );
            if let Some(k) = key {
                w = w.key(k.clone());
            }
            if let Some(ax) = axis {
                w = w.axis(*ax);
            }
            if let Some(off) = scroll_offset {
                w = w.scroll_offset(*off);
            }
            if let Some(max) = max_scroll {
                w = w.max_scroll(*max);
            }
            if let Some(vw) = viewport_width {
                w = w.viewport_width(*vw);
            }
            if let Some(vh) = viewport_height {
                w = w.viewport_height(*vh);
            }
            if let Some(sp) = spacing {
                w = w.spacing(*sp);
            }
            if let Some(p) = padding {
                w = w.padding(*p);
            }
            if let Some(ext) = item_extent {
                w = w.item_extent(*ext);
            }
            if let Some(show) = show_scrollbar {
                w = w.show_scrollbar(*show);
            }
            w.into()
        }
        WidgetSpec::TextField {
            key,
            label,
            value,
            placeholder,
            focused,
            font_size,
            width,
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
            let mut w = TextField::new();
            if let Some(k) = key {
                w = w.key(k.clone());
            }
            if let Some(l) = label {
                w = w.label(l.clone());
            }
            if let Some(v) = value {
                w = w.value(v.clone());
            }
            if let Some(p) = placeholder {
                w = w.placeholder(p.clone());
            }
            if let Some(f) = focused {
                w = w.focused(*f);
            }
            if let Some(fs) = font_size {
                w = w.font_size(*fs);
            }
            if let Some(width) = width {
                w = w.width(*width);
            }
            if let Some(p) = padding {
                w = w.padding(*p);
            }
            if let Some(r) = border_radius {
                w = w.border_radius(*r);
            }
            if let Some(c) = text_color {
                w = w.text_color(*c);
            }
            if let Some(c) = placeholder_color {
                w = w.placeholder_color(*c);
            }
            if let Some(c) = label_color {
                w = w.label_color(*c);
            }
            if let Some(c) = background {
                w = w.background(*c);
            }
            if let Some(c) = border_color {
                w = w.border_color(*c);
            }
            if let Some(c) = focused_border_color {
                w = w.focused_border_color(*c);
            }
            if let Some(c) = caret_color {
                w = w.caret_color(*c);
            }
            w.into()
        }
    }
}

// ---------------------------------------------------------------------------
// JSON AST -> WidgetSpec conversion
// ---------------------------------------------------------------------------

fn value_to_spec(val: &JsonValue) -> Result<WidgetSpec, SpecError> {
    let map = match val {
        JsonValue::Object(m) => m,
        _ => return Err(SpecError::new("expected JSON object for widget spec", 0)),
    };
    let kind = require_string(map, "type")?;
    let key = opt_string(map, "key")?;

    match kind.as_str() {
        "Text" => Ok(WidgetSpec::Text {
            key,
            text: require_string(map, "text")?,
            font_size: opt_f32(map, "font_size")?,
            color: opt_color(map, "color")?,
            bold: opt_bool(map, "bold")?,
            align: opt_text_align(map, "align")?,
        }),
        "Container" => Ok(WidgetSpec::Container {
            key,
            width: opt_f32(map, "width")?,
            height: opt_f32(map, "height")?,
            color: opt_color(map, "color")?,
            padding: opt_insets(map, "padding")?,
            margin: opt_insets(map, "margin")?,
            border_color: opt_color(map, "border_color")?,
            border_width: opt_f32(map, "border_width")?,
            border_radius: opt_f32(map, "border_radius")?,
            child: opt_child(map, "child")?,
        }),
        "Padding" => Ok(WidgetSpec::Padding {
            key,
            padding: opt_insets(map, "padding")?.unwrap_or(EdgeInsets::ZERO),
            child: require_child(map, "child")?,
        }),
        "Center" => Ok(WidgetSpec::Center {
            key,
            child: require_child(map, "child")?,
        }),
        "Align" => Ok(WidgetSpec::Align {
            key,
            alignment: opt_alignment(map, "alignment")?.unwrap_or(Alignment::CENTER),
            child: require_child(map, "child")?,
        }),
        "SizedBox" => Ok(WidgetSpec::SizedBox {
            key,
            width: opt_f32(map, "width")?,
            height: opt_f32(map, "height")?,
            child: opt_child(map, "child")?,
        }),
        "Row" => Ok(WidgetSpec::Row {
            key,
            main_axis_alignment: opt_main_axis_alignment(map, "main_axis_alignment")?,
            cross_axis_alignment: opt_cross_axis_alignment(map, "cross_axis_alignment")?,
            main_axis_size: opt_main_axis_size(map, "main_axis_size")?,
            spacing: opt_f32(map, "spacing")?,
            children: opt_children(map, "children")?,
        }),
        "Column" => Ok(WidgetSpec::Column {
            key,
            main_axis_alignment: opt_main_axis_alignment(map, "main_axis_alignment")?,
            cross_axis_alignment: opt_cross_axis_alignment(map, "cross_axis_alignment")?,
            main_axis_size: opt_main_axis_size(map, "main_axis_size")?,
            spacing: opt_f32(map, "spacing")?,
            children: opt_children(map, "children")?,
        }),
        "Expanded" => Ok(WidgetSpec::Expanded {
            key,
            flex: opt_u32(map, "flex")?,
            child: require_child(map, "child")?,
        }),
        "Button" => Ok(WidgetSpec::Button {
            key,
            label: require_string(map, "label")?,
            background: opt_color(map, "background")?,
            foreground: opt_color(map, "foreground")?,
            padding: opt_insets(map, "padding")?,
            border_radius: opt_f32(map, "border_radius")?,
            font_size: opt_f32(map, "font_size")?,
            action: opt_string(map, "action")?,
        }),
        "Opacity" => Ok(WidgetSpec::Opacity {
            key,
            opacity: opt_f32(map, "opacity")?.unwrap_or(1.0),
            child: require_child(map, "child")?,
        }),
        "Transform" => Ok(WidgetSpec::Transform {
            key,
            dx: opt_f32(map, "dx")?.unwrap_or(0.0),
            dy: opt_f32(map, "dy")?.unwrap_or(0.0),
            child: require_child(map, "child")?,
        }),
        "SingleChildScrollView" => Ok(WidgetSpec::SingleChildScrollView {
            key,
            axis: opt_axis(map, "axis")?,
            scroll_offset: opt_f32(map, "scroll_offset")?,
            max_scroll: opt_f32(map, "max_scroll")?,
            viewport_width: opt_f32(map, "viewport_width")?,
            viewport_height: opt_f32(map, "viewport_height")?,
            padding: opt_insets(map, "padding")?,
            show_scrollbar: opt_bool(map, "show_scrollbar")?,
            child: require_child(map, "child")?,
        }),
        "ListView" => Ok(WidgetSpec::ListView {
            key,
            axis: opt_axis(map, "axis")?,
            scroll_offset: opt_f32(map, "scroll_offset")?,
            max_scroll: opt_f32(map, "max_scroll")?,
            viewport_width: opt_f32(map, "viewport_width")?,
            viewport_height: opt_f32(map, "viewport_height")?,
            spacing: opt_f32(map, "spacing")?,
            padding: opt_insets(map, "padding")?,
            item_extent: opt_f32(map, "item_extent")?,
            show_scrollbar: opt_bool(map, "show_scrollbar")?,
            children: opt_children(map, "children")?,
        }),
        "TextField" => Ok(WidgetSpec::TextField {
            key,
            label: opt_string(map, "label")?,
            value: opt_string(map, "value")?,
            placeholder: opt_string(map, "placeholder")?,
            focused: opt_bool(map, "focused")?,
            font_size: opt_f32(map, "font_size")?,
            width: opt_f32(map, "width")?,
            padding: opt_insets(map, "padding")?,
            border_radius: opt_f32(map, "border_radius")?,
            text_color: opt_color(map, "text_color")?,
            placeholder_color: opt_color(map, "placeholder_color")?,
            label_color: opt_color(map, "label_color")?,
            background: opt_color(map, "background")?,
            border_color: opt_color(map, "border_color")?,
            focused_border_color: opt_color(map, "focused_border_color")?,
            caret_color: opt_color(map, "caret_color")?,
        }),
        other => Err(SpecError::new(format!("unknown widget type '{other}'"), 0)),
    }
}

fn require_string(map: &BTreeMap<String, JsonValue>, key: &str) -> Result<String, SpecError> {
    match map.get(key) {
        Some(JsonValue::String(s)) => Ok(s.clone()),
        Some(_) => Err(SpecError::new(format!("field '{key}' must be a string"), 0)),
        None => Err(SpecError::new(format!("missing required field '{key}'"), 0)),
    }
}

fn opt_string(map: &BTreeMap<String, JsonValue>, key: &str) -> Result<Option<String>, SpecError> {
    match map.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(SpecError::new(format!("field '{key}' must be a string"), 0)),
    }
}

fn opt_bool(map: &BTreeMap<String, JsonValue>, key: &str) -> Result<Option<bool>, SpecError> {
    match map.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(SpecError::new(format!("field '{key}' must be a boolean"), 0)),
    }
}

fn opt_f32(map: &BTreeMap<String, JsonValue>, key: &str) -> Result<Option<f32>, SpecError> {
    match map.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Number(n)) => {
            let f = *n as f32;
            if f.is_finite() {
                Ok(Some(f))
            } else {
                Err(SpecError::new(format!("field '{key}' must be finite"), 0))
            }
        }
        Some(_) => Err(SpecError::new(format!("field '{key}' must be a number"), 0)),
    }
}

fn opt_u32(map: &BTreeMap<String, JsonValue>, key: &str) -> Result<Option<u32>, SpecError> {
    match map.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Number(n)) if *n >= 0.0 && n.is_finite() => Ok(Some(*n as u32)),
        Some(_) => Err(SpecError::new(
            format!("field '{key}' must be a non-negative integer"),
            0,
        )),
    }
}

fn opt_child(
    map: &BTreeMap<String, JsonValue>,
    key: &str,
) -> Result<Option<Box<WidgetSpec>>, SpecError> {
    match map.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(v) => Ok(Some(Box::new(value_to_spec(v)?))),
    }
}

fn require_child(
    map: &BTreeMap<String, JsonValue>,
    key: &str,
) -> Result<Box<WidgetSpec>, SpecError> {
    match map.get(key) {
        Some(v) if !matches!(v, JsonValue::Null) => Ok(Box::new(value_to_spec(v)?)),
        _ => Err(SpecError::new(format!("missing required child '{key}'"), 0)),
    }
}

fn opt_children(
    map: &BTreeMap<String, JsonValue>,
    key: &str,
) -> Result<Vec<WidgetSpec>, SpecError> {
    match map.get(key) {
        None | Some(JsonValue::Null) => Ok(Vec::new()),
        Some(JsonValue::Array(items)) => items.iter().map(value_to_spec).collect(),
        Some(_) => Err(SpecError::new(format!("field '{key}' must be an array"), 0)),
    }
}

fn opt_color(map: &BTreeMap<String, JsonValue>, key: &str) -> Result<Option<Color>, SpecError> {
    match map.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String(s)) => parse_color(s).map(Some),
        Some(_) => Err(SpecError::new(
            format!("field '{key}' must be a color string"),
            0,
        )),
    }
}

fn parse_color(s: &str) -> Result<Color, SpecError> {
    let trimmed = s.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "transparent" => return Ok(Color::TRANSPARENT),
        "white" => return Ok(Color::WHITE),
        "black" => return Ok(Color::BLACK),
        "red" => return Ok(Color::RED),
        "green" => return Ok(Color::GREEN),
        "blue" => return Ok(Color::BLUE),
        "indigo" => return Ok(Color::INDIGO),
        "grey" | "gray" => return Ok(Color::GREY),
        _ => {}
    }
    let hex = if let Some(h) = trimmed.strip_prefix('#') {
        h
    } else if let Some(h) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        h
    } else {
        return Err(SpecError::new(format!("invalid color '{s}'"), 0));
    };

    match hex.len() {
        6 => {
            let v = u32::from_str_radix(hex, 16)
                .map_err(|_| SpecError::new(format!("invalid hex color '{s}'"), 0))?;
            Ok(Color(0xFF00_0000 | v))
        }
        8 => {
            let v = u32::from_str_radix(hex, 16)
                .map_err(|_| SpecError::new(format!("invalid hex color '{s}'"), 0))?;
            Ok(Color(v))
        }
        _ => Err(SpecError::new(
            format!("color '{s}' must be #RRGGBB, #AARRGGBB, 0xAARRGGBB, or a named color"),
            0,
        )),
    }
}

fn opt_insets(
    map: &BTreeMap<String, JsonValue>,
    key: &str,
) -> Result<Option<EdgeInsets>, SpecError> {
    match map.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Number(n)) => Ok(Some(EdgeInsets::all((*n as f32).max(0.0)))),
        Some(JsonValue::Object(obj)) => {
            if let Some(all) = opt_f32(obj, "all")? {
                return Ok(Some(EdgeInsets::all(all.max(0.0))));
            }
            let horiz = opt_f32(obj, "horizontal")?.unwrap_or(0.0);
            let vert = opt_f32(obj, "vertical")?.unwrap_or(0.0);
            let left = opt_f32(obj, "left")?.unwrap_or(horiz).max(0.0);
            let right = opt_f32(obj, "right")?.unwrap_or(horiz).max(0.0);
            let top = opt_f32(obj, "top")?.unwrap_or(vert).max(0.0);
            let bottom = opt_f32(obj, "bottom")?.unwrap_or(vert).max(0.0);
            Ok(Some(EdgeInsets::only(left, top, right, bottom)))
        }
        Some(_) => Err(SpecError::new(
            format!("field '{key}' must be a number or EdgeInsets object"),
            0,
        )),
    }
}

fn opt_alignment(
    map: &BTreeMap<String, JsonValue>,
    key: &str,
) -> Result<Option<Alignment>, SpecError> {
    match map.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String(s)) => {
            let norm = s.to_ascii_lowercase().replace(['_', '-'], "");
            let al = match norm.as_str() {
                "topleft" => Alignment::TOP_LEFT,
                "topcenter" => Alignment::TOP_CENTER,
                "topright" => Alignment::TOP_RIGHT,
                "centerleft" => Alignment::CENTER_LEFT,
                "center" => Alignment::CENTER,
                "centerright" => Alignment::CENTER_RIGHT,
                "bottomleft" => Alignment::BOTTOM_LEFT,
                "bottomcenter" => Alignment::BOTTOM_CENTER,
                "bottomright" => Alignment::BOTTOM_RIGHT,
                _ => return Err(SpecError::new(format!("unknown alignment '{s}'"), 0)),
            };
            Ok(Some(al))
        }
        Some(JsonValue::Object(obj)) => {
            let x = opt_f32(obj, "x")?.unwrap_or(0.0);
            let y = opt_f32(obj, "y")?.unwrap_or(0.0);
            Ok(Some(Alignment::new(x, y)))
        }
        Some(_) => Err(SpecError::new(
            format!("field '{key}' must be an alignment name or {{x, y}} object"),
            0,
        )),
    }
}

fn opt_axis(map: &BTreeMap<String, JsonValue>, key: &str) -> Result<Option<Axis>, SpecError> {
    match opt_string(map, key)? {
        None => Ok(None),
        Some(s) => match s.to_ascii_lowercase().as_str() {
            "vertical" => Ok(Some(Axis::Vertical)),
            "horizontal" => Ok(Some(Axis::Horizontal)),
            _ => Err(SpecError::new(format!("unknown axis '{s}'"), 0)),
        },
    }
}

fn opt_text_align(
    map: &BTreeMap<String, JsonValue>,
    key: &str,
) -> Result<Option<TextAlign>, SpecError> {
    match opt_string(map, key)? {
        None => Ok(None),
        Some(s) => match s.to_ascii_lowercase().as_str() {
            "left" | "start" => Ok(Some(TextAlign::Left)),
            "center" => Ok(Some(TextAlign::Center)),
            "right" | "end" => Ok(Some(TextAlign::Right)),
            _ => Err(SpecError::new(format!("unknown text align '{s}'"), 0)),
        },
    }
}

fn opt_main_axis_alignment(
    map: &BTreeMap<String, JsonValue>,
    key: &str,
) -> Result<Option<MainAxisAlignment>, SpecError> {
    match opt_string(map, key)? {
        None => Ok(None),
        Some(s) => {
            let norm = s.to_ascii_lowercase().replace(['_', '-'], "");
            match norm.as_str() {
                "start" => Ok(Some(MainAxisAlignment::Start)),
                "center" => Ok(Some(MainAxisAlignment::Center)),
                "end" => Ok(Some(MainAxisAlignment::End)),
                "spacebetween" => Ok(Some(MainAxisAlignment::SpaceBetween)),
                "spacearound" => Ok(Some(MainAxisAlignment::SpaceAround)),
                "spaceevenly" => Ok(Some(MainAxisAlignment::SpaceEvenly)),
                _ => Err(SpecError::new(
                    format!("unknown main_axis_alignment '{s}'"),
                    0,
                )),
            }
        }
    }
}

fn opt_cross_axis_alignment(
    map: &BTreeMap<String, JsonValue>,
    key: &str,
) -> Result<Option<CrossAxisAlignment>, SpecError> {
    match opt_string(map, key)? {
        None => Ok(None),
        Some(s) => match s.to_ascii_lowercase().as_str() {
            "start" => Ok(Some(CrossAxisAlignment::Start)),
            "center" => Ok(Some(CrossAxisAlignment::Center)),
            "end" => Ok(Some(CrossAxisAlignment::End)),
            "stretch" => Ok(Some(CrossAxisAlignment::Stretch)),
            _ => Err(SpecError::new(
                format!("unknown cross_axis_alignment '{s}'"),
                0,
            )),
        },
    }
}

fn opt_main_axis_size(
    map: &BTreeMap<String, JsonValue>,
    key: &str,
) -> Result<Option<MainAxisSize>, SpecError> {
    match opt_string(map, key)? {
        None => Ok(None),
        Some(s) => match s.to_ascii_lowercase().as_str() {
            "min" => Ok(Some(MainAxisSize::Min)),
            "max" => Ok(Some(MainAxisSize::Max)),
            _ => Err(SpecError::new(format!("unknown main_axis_size '{s}'"), 0)),
        },
    }
}

// ---------------------------------------------------------------------------
// Minimal pure-std RFC 8259 JSON parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

struct JsonParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b' ' | b'\t' | b'\r' | b'\n' => self.pos += 1,
                _ => break,
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonValue, SpecError> {
        if depth > MAX_JSON_DEPTH {
            return Err(SpecError::new("JSON nesting depth limit exceeded", self.pos));
        }
        self.skip_ws();
        let Some(ch) = self.peek() else {
            return Err(SpecError::new("unexpected end of JSON input", self.pos));
        };
        match ch {
            b'{' => self.parse_object(depth + 1),
            b'[' => self.parse_array(depth + 1),
            b'"' => self.parse_string().map(JsonValue::String),
            b't' => self.parse_literal(b"true", JsonValue::Bool(true)),
            b'f' => self.parse_literal(b"false", JsonValue::Bool(false)),
            b'n' => self.parse_literal(b"null", JsonValue::Null),
            b'-' | b'0'..=b'9' => self.parse_number().map(JsonValue::Number),
            other => Err(SpecError::new(
                format!("unexpected character '{}'", other as char),
                self.pos,
            )),
        }
    }

    fn parse_literal(&mut self, expected: &[u8], value: JsonValue) -> Result<JsonValue, SpecError> {
        if self.bytes[self.pos..].starts_with(expected) {
            self.pos += expected.len();
            Ok(value)
        } else {
            Err(SpecError::new("invalid JSON literal", self.pos))
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonValue, SpecError> {
        self.pos += 1; // '{'
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(SpecError::new("expected string object key", self.pos));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(SpecError::new("expected ':' after object key", self.pos));
            }
            self.pos += 1;
            let val = self.parse_value(depth)?;
            map.insert(key, val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Object(map));
                }
                _ => return Err(SpecError::new("expected ',' or '}' in object", self.pos)),
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<JsonValue, SpecError> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            let val = self.parse_value(depth)?;
            items.push(val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Array(items));
                }
                _ => return Err(SpecError::new("expected ',' or ']' in array", self.pos)),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, SpecError> {
        let start = self.pos;
        self.pos += 1; // opening '"'
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            match b {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    let esc = self
                        .peek()
                        .ok_or_else(|| SpecError::new("unterminated escape sequence", self.pos))?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                // UTF-16 surrogate pair
                                if !self.bytes[self.pos..].starts_with(b"\\u") {
                                    return Err(SpecError::new(
                                        "missing low surrogate in unicode escape",
                                        self.pos,
                                    ));
                                }
                                self.pos += 2;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err(SpecError::new("invalid low surrogate", self.pos));
                                }
                                let combined = 0x10000
                                    + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                                let ch = char::from_u32(combined).ok_or_else(|| {
                                    SpecError::new("invalid unicode scalar value", self.pos)
                                })?;
                                out.push(ch);
                            } else {
                                let ch = char::from_u32(code as u32).ok_or_else(|| {
                                    SpecError::new("invalid unicode escape", self.pos)
                                })?;
                                out.push(ch);
                            }
                        }
                        other => {
                            return Err(SpecError::new(
                                format!("invalid escape '\\{}'", other as char),
                                self.pos - 1,
                            ));
                        }
                    }
                }
                0x00..=0x1F => {
                    return Err(SpecError::new(
                        "unescaped control character in string",
                        self.pos,
                    ));
                }
                _ => {
                    // Decode UTF-8 scalar cleanly.
                    let rest = &self.src[self.pos..];
                    let ch = rest
                        .chars()
                        .next()
                        .ok_or_else(|| SpecError::new("invalid UTF-8 in string", self.pos))?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
        Err(SpecError::new("unterminated JSON string", start))
    }

    fn parse_hex4(&mut self) -> Result<u16, SpecError> {
        if self.pos + 4 > self.bytes.len() {
            return Err(SpecError::new("incomplete \\uXXXX escape", self.pos));
        }
        let slice = &self.src[self.pos..self.pos + 4];
        let val = u16::from_str_radix(slice, 16)
            .map_err(|_| SpecError::new("invalid hex digits in \\uXXXX escape", self.pos))?;
        self.pos += 4;
        Ok(val)
    }

    fn parse_number(&mut self) -> Result<f64, SpecError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(SpecError::new("invalid JSON number", self.pos)),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(SpecError::new("expected digit after decimal point", self.pos));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(SpecError::new("expected digit in exponent", self.pos));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let slice = &self.src[start..self.pos];
        slice
            .parse::<f64>()
            .map_err(|_| SpecError::new(format!("invalid number '{slice}'"), start))
    }
}
