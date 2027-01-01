//! Bridge that parses real Dart Flutter widget source using `dart-syntax` and
//! builds an interactive `flutter_render` widget tree (`AppHost`).
//!
//! Supported Flutter widgets:
//! - `MaterialApp`
//! - `Scaffold`
//! - `AppBar`
//! - `Text`
//! - `Container`
//! - `Padding`
//! - `Row`
//! - `Column`
//! - `Center`
//! - `SizedBox`
//! - `ElevatedButton`
//! - `TextButton`
//! - `TextField`
//! - `ListView` (including basic `ListView.builder` fallback notice)
//! - `SingleChildScrollView`
//!
//! Also supported as layout helpers: `Expanded`, `Align`, `Opacity`,
//! `Transform.translate`, `SafeArea`, `Card`, `FloatingActionButton`.
//!
//! Basic stateful interactivity:
//! - Extracts scalar state fields (`int`, `double`, `String`, `bool`) from a
//!   `State<T>` / `StatefulWidget` / `StatelessWidget` class.
//! - Resolves Dart string interpolation (`'$count'`, `'${count + 1}'`).
//! - Evaluates simple `setState(() { ... })` / `setState(() => ...)` button
//!   callbacks (`++`, `--`, `+=`, `-=`, `=`).
//! - Routes unsupported widget constructors to explicit placeholder boxes and
//!   records them in `unsupported` with 1-based source line numbers.

use dart_syntax::{lex, LineIndex, Token, TokenKind};
use flutter_render::{
    Align, Alignment, AppHost, Axis, BuildContext, Button, Center, Color, Column, Container,
    CrossAxisAlignment, EdgeInsets, Expanded, Key, ListView, MainAxisAlignment, MainAxisSize,
    Opacity, Padding, Row, SingleChildScrollView, SizedBox, State, StatefulWidget, Text,
    TextAlign, TextField, Transform, Widget,
};
use std::collections::BTreeMap;

/// List of Flutter widget constructors directly supported by the Dart-to-preview bridge.
pub const SUPPORTED_DART_WIDGETS: &[&str] = &[
    "MaterialApp",
    "Scaffold",
    "AppBar",
    "Text",
    "Container",
    "Padding",
    "Row",
    "Column",
    "Center",
    "SizedBox",
    "ElevatedButton",
    "TextButton",
    "TextField",
    "ListView",
    "SingleChildScrollView",
    "Expanded",
    "Align",
    "Opacity",
    "Transform",
    "SafeArea",
    "Card",
    "FloatingActionButton",
];

/// An unsupported widget encountered while converting Dart source to a preview tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsupportedWidget {
    pub name: String,
    pub line: usize,
    pub message: String,
}

/// Scalar state value captured from a Dart widget class.
#[derive(Debug, Clone, PartialEq)]
pub enum DartScalar {
    Int(i64),
    Double(f64),
    Bool(bool),
    String(String),
}

impl DartScalar {
    fn to_display(&self) -> String {
        match self {
            Self::Int(v) => v.to_string(),
            Self::Double(v) => {
                if v.fract() == 0.0 {
                    format!("{v:.1}")
                } else {
                    v.to_string()
                }
            }
            Self::Bool(v) => v.to_string(),
            Self::String(s) => s.clone(),
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Int(v) => Some(*v as f64),
            Self::Double(v) => Some(*v),
            _ => None,
        }
    }
}

/// Simple state mutation extracted from a Dart `onPressed` / `onChanged` callback.
#[derive(Debug, Clone, PartialEq)]
pub enum StateMutation {
    Inc(String),
    Dec(String),
    Add(String, f64),
    Sub(String, f64),
    Toggle(String),
    Assign(String, DartScalar),
    AssignVar(String, String),
}

/// Template for a string literal that may contain `$ident` or `${expr}` interpolations.
#[derive(Debug, Clone, PartialEq)]
pub enum StrPart {
    Literal(String),
    Var(String),
    AddVar(String, f64),
    SubVar(String, f64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct StrTemplate {
    pub parts: Vec<StrPart>,
}

impl StrTemplate {
    pub fn literal(s: impl Into<String>) -> Self {
        Self {
            parts: vec![StrPart::Literal(s.into())],
        }
    }

    pub fn eval(&self, env: &BTreeMap<String, DartScalar>) -> String {
        let mut out = String::new();
        for part in &self.parts {
            match part {
                StrPart::Literal(s) => out.push_str(s),
                StrPart::Var(name) => {
                    if let Some(val) = env.get(name) {
                        out.push_str(&val.to_display());
                    } else {
                        out.push('$');
                        out.push_str(name);
                    }
                }
                StrPart::AddVar(name, delta) => {
                    if let Some(val) = env.get(name) {
                        match val {
                            DartScalar::Int(i) if delta.fract() == 0.0 => {
                                out.push_str(&(i + *delta as i64).to_string());
                            }
                            _ => {
                                if let Some(n) = val.as_f64() {
                                    out.push_str(&format_num(n + delta));
                                } else {
                                    out.push_str(&format!("${{{name} + {delta}}}"));
                                }
                            }
                        }
                    } else {
                        out.push_str(&format!("${{{name} + {delta}}}"));
                    }
                }
                StrPart::SubVar(name, delta) => {
                    if let Some(val) = env.get(name) {
                        match val {
                            DartScalar::Int(i) if delta.fract() == 0.0 => {
                                out.push_str(&(i - *delta as i64).to_string());
                            }
                            _ => {
                                if let Some(n) = val.as_f64() {
                                    out.push_str(&format_num(n - delta));
                                } else {
                                    out.push_str(&format!("${{{name} - {delta}}}"));
                                }
                            }
                        }
                    } else {
                        out.push_str(&format!("${{{name} - {delta}}}"));
                    }
                }
            }
        }
        out
    }
}

fn format_num(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// Intermediate AST node mirroring supported Flutter widgets with live state bindings.
#[derive(Debug, Clone)]
pub enum DartWidgetNode {
    MaterialApp {
        title: Option<StrTemplate>,
        primary_color: Option<Color>,
        home: Option<Box<DartWidgetNode>>,
    },
    Scaffold {
        app_bar: Option<Box<DartWidgetNode>>,
        body: Option<Box<DartWidgetNode>>,
        background_color: Option<Color>,
        fab: Option<Box<DartWidgetNode>>,
    },
    AppBar {
        title: Option<Box<DartWidgetNode>>,
        background_color: Option<Color>,
        foreground_color: Option<Color>,
    },
    Text {
        text: StrTemplate,
        font_size: Option<f32>,
        color: Option<Color>,
        bold: Option<bool>,
        align: Option<TextAlign>,
    },
    Container {
        width: Option<f32>,
        height: Option<f32>,
        color: Option<Color>,
        padding: Option<EdgeInsets>,
        margin: Option<EdgeInsets>,
        border_color: Option<Color>,
        border_width: Option<f32>,
        border_radius: Option<f32>,
        child: Option<Box<DartWidgetNode>>,
    },
    Padding {
        padding: EdgeInsets,
        child: Box<DartWidgetNode>,
    },
    Center {
        child: Box<DartWidgetNode>,
    },
    Align {
        alignment: Alignment,
        child: Box<DartWidgetNode>,
    },
    SizedBox {
        width: Option<f32>,
        height: Option<f32>,
        child: Option<Box<DartWidgetNode>>,
    },
    Row {
        main_axis_alignment: Option<MainAxisAlignment>,
        cross_axis_alignment: Option<CrossAxisAlignment>,
        main_axis_size: Option<MainAxisSize>,
        spacing: Option<f32>,
        children: Vec<DartWidgetNode>,
    },
    Column {
        main_axis_alignment: Option<MainAxisAlignment>,
        cross_axis_alignment: Option<CrossAxisAlignment>,
        main_axis_size: Option<MainAxisSize>,
        spacing: Option<f32>,
        children: Vec<DartWidgetNode>,
    },
    Expanded {
        flex: Option<u32>,
        child: Box<DartWidgetNode>,
    },
    Button {
        label: StrTemplate,
        background: Option<Color>,
        foreground: Option<Color>,
        is_text_button: bool,
        action_id: Option<String>,
    },
    TextField {
        key: String,
        label: Option<StrTemplate>,
        placeholder: Option<StrTemplate>,
        initial_value: Option<StrTemplate>,
        bound_var: Option<String>,
    },
    ListView {
        axis: Option<Axis>,
        padding: Option<EdgeInsets>,
        spacing: Option<f32>,
        item_extent: Option<f32>,
        children: Vec<DartWidgetNode>,
    },
    SingleChildScrollView {
        axis: Option<Axis>,
        padding: Option<EdgeInsets>,
        child: Box<DartWidgetNode>,
    },
    Opacity {
        opacity: f32,
        child: Box<DartWidgetNode>,
    },
    Transform {
        dx: f32,
        dy: f32,
        child: Box<DartWidgetNode>,
    },
    UnsupportedPlaceholder {
        name: String,
        line: usize,
    },
}

/// Result of parsing a Dart source file into a previewable widget tree.
#[derive(Debug, Clone)]
pub struct DartPreviewPlan {
    pub widget_name: Option<String>,
    pub root: DartWidgetNode,
    pub initial_state: BTreeMap<String, DartScalar>,
    pub actions: BTreeMap<String, Vec<StateMutation>>,
    pub text_bindings: BTreeMap<String, String>,
    pub unsupported: Vec<UnsupportedWidget>,
    pub widget_count: usize,
}

impl DartPreviewPlan {
    /// Mount this parsed Dart widget tree into a live `flutter_render::AppHost`.
    pub fn into_app_host(self, width: u32, height: u32) -> AppHost {
        let widget = DartSourceApp { plan: self };
        AppHost::new(Widget::stateful(widget), width, height)
    }

    /// Summary string for the preview header bar.
    pub fn summary(&self) -> String {
        let name = self.widget_name.as_deref().unwrap_or("Widget");
        if self.unsupported.is_empty() {
            format!("{name} · {} widgets", self.widget_count)
        } else {
            format!(
                "{name} · {} widgets · {} unsupported",
                self.widget_count,
                self.unsupported.len()
            )
        }
    }
}

/// `StatefulWidget` wrapper that executes parsed Dart widget trees inside `flutter-render`.
#[derive(Debug, Clone)]
pub struct DartSourceApp {
    pub plan: DartPreviewPlan,
}

impl StatefulWidget for DartSourceApp {
    fn key(&self) -> Option<&Key> {
        // Key by widget name so replacing a different widget resets state cleanly.
        None
    }

    fn create_state(&self) -> Box<dyn State> {
        Box::new(DartSourceState {
            env: self.plan.initial_state.clone(),
            plan: self.plan.clone(),
        })
    }
}

#[derive(Debug, Clone)]
pub struct DartSourceState {
    pub env: BTreeMap<String, DartScalar>,
    pub plan: DartPreviewPlan,
}

impl State for DartSourceState {
    fn on_action(&mut self, action: &str) -> bool {
        if let Some((key, value)) = action.split_once(":text:") {
            if let Some(var) = self.plan.text_bindings.get(key) {
                self.env
                    .insert(var.clone(), DartScalar::String(value.to_string()));
                return true;
            }
            return false;
        }
        let Some(mutations) = self.plan.actions.get(action).cloned() else {
            return false;
        };
        let mut changed = false;
        for m in mutations {
            match m {
                StateMutation::Inc(var) => {
                    let cur = self.env.get(&var);
                    match cur {
                        Some(DartScalar::Int(i)) => {
                            self.env.insert(var, DartScalar::Int(i + 1));
                            changed = true;
                        }
                        Some(DartScalar::Double(d)) => {
                            self.env.insert(var, DartScalar::Double(d + 1.0));
                            changed = true;
                        }
                        _ => {
                            self.env.insert(var, DartScalar::Int(1));
                            changed = true;
                        }
                    }
                }
                StateMutation::Dec(var) => match self.env.get(&var) {
                    Some(DartScalar::Int(i)) => {
                        self.env.insert(var, DartScalar::Int(i - 1));
                        changed = true;
                    }
                    Some(DartScalar::Double(d)) => {
                        self.env.insert(var, DartScalar::Double(d - 1.0));
                        changed = true;
                    }
                    _ => {
                        self.env.insert(var, DartScalar::Int(-1));
                        changed = true;
                    }
                },
                StateMutation::Add(var, delta) => match self.env.get(&var) {
                    Some(DartScalar::Int(i)) if delta.fract() == 0.0 => {
                        self.env.insert(var, DartScalar::Int(i + delta as i64));
                        changed = true;
                    }
                    Some(DartScalar::Double(d)) => {
                        self.env.insert(var, DartScalar::Double(d + delta));
                        changed = true;
                    }
                    Some(DartScalar::Int(i)) => {
                        self.env.insert(var, DartScalar::Double(*i as f64 + delta));
                        changed = true;
                    }
                    _ => {}
                },
                StateMutation::Sub(var, delta) => match self.env.get(&var) {
                    Some(DartScalar::Int(i)) if delta.fract() == 0.0 => {
                        self.env.insert(var, DartScalar::Int(i - delta as i64));
                        changed = true;
                    }
                    Some(DartScalar::Double(d)) => {
                        self.env.insert(var, DartScalar::Double(d - delta));
                        changed = true;
                    }
                    Some(DartScalar::Int(i)) => {
                        self.env.insert(var, DartScalar::Double(*i as f64 - delta));
                        changed = true;
                    }
                    _ => {}
                },
                StateMutation::Toggle(var) => {
                    let next = !matches!(self.env.get(&var), Some(DartScalar::Bool(true)));
                    self.env.insert(var, DartScalar::Bool(next));
                    changed = true;
                }
                StateMutation::Assign(var, val) => {
                    if self.env.get(&var) != Some(&val) {
                        self.env.insert(var, val);
                        changed = true;
                    }
                }
                StateMutation::AssignVar(target, source) => {
                    if let Some(val) = self.env.get(&source).cloned() {
                        if self.env.get(&target) != Some(&val) {
                            self.env.insert(target, val);
                            changed = true;
                        }
                    }
                }
            }
        }
        changed
    }

    fn build(&self, ctx: &BuildContext) -> Widget {
        let primary = match &self.plan.root {
            DartWidgetNode::MaterialApp { primary_color, .. } => {
                primary_color.unwrap_or(Color::INDIGO)
            }
            _ => Color::INDIGO,
        };
        build_node(&self.plan.root, &self.env, ctx, primary)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

fn build_node(
    node: &DartWidgetNode,
    env: &BTreeMap<String, DartScalar>,
    ctx: &BuildContext,
    primary: Color,
) -> Widget {
    match node {
        DartWidgetNode::MaterialApp {
            title,
            primary_color,
            home,
        } => {
            let p = primary_color.unwrap_or(primary);
            if let Some(home) = home {
                build_node(home, env, ctx, p)
            } else {
                let text = title
                    .as_ref()
                    .map(|t| t.eval(env))
                    .unwrap_or_else(|| "MaterialApp".to_string());
                Center::new(Text::new(text).font_size(16.0).color(p).bold(true)).into()
            }
        }
        DartWidgetNode::Scaffold {
            app_bar,
            body,
            background_color,
            fab,
        } => {
            let mut rows = Vec::new();
            if let Some(bar) = app_bar {
                rows.push(build_node(bar, env, ctx, primary));
            }
            if let Some(body) = body {
                rows.push(Expanded::new(1, build_node(body, env, ctx, primary)).into());
            } else {
                rows.push(Expanded::new(1, SizedBox::new(None, None)).into());
            }
            if let Some(fab) = fab {
                rows.push(
                    Align::new(
                        Alignment::BOTTOM_RIGHT,
                        Padding::new(EdgeInsets::all(12.0), build_node(fab, env, ctx, primary)),
                    )
                    .into(),
                );
            }
            let bg = background_color.unwrap_or(Color::from_rgb(0xF8, 0xFA, 0xFC));
            Container::new()
                .color(bg)
                .child(
                    Column::new(rows)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .main_axis_size(MainAxisSize::Max),
                )
                .into()
        }
        DartWidgetNode::AppBar {
            title,
            background_color,
            foreground_color,
        } => {
            let bg = background_color.unwrap_or(primary);
            let fg = foreground_color.unwrap_or(Color::WHITE);
            let inner = if let Some(t) = title {
                match t.as_ref() {
                    DartWidgetNode::Text {
                        text,
                        font_size,
                        color,
                        bold,
                        align,
                    } => {
                        let mut tw = Text::new(text.eval(env))
                            .font_size(font_size.unwrap_or(16.0))
                            .color(color.unwrap_or(fg))
                            .bold(bold.unwrap_or(true));
                        if let Some(a) = align {
                            tw = tw.align(*a);
                        }
                        tw.into()
                    }
                    other => build_node(other, env, ctx, primary),
                }
            } else {
                Text::new("App").color(fg).font_size(16.0).bold(true).into()
            };
            Container::new()
                .color(bg)
                .padding(EdgeInsets::symmetric(14.0, 10.0))
                .child(
                    Row::new(vec![inner])
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .main_axis_alignment(MainAxisAlignment::Start),
                )
                .into()
        }
        DartWidgetNode::Text {
            text,
            font_size,
            color,
            bold,
            align,
        } => {
            let mut w = Text::new(text.eval(env));
            if let Some(fs) = font_size {
                w = w.font_size(*fs);
            }
            if let Some(c) = color {
                w = w.color(*c);
            } else {
                w = w.color(Color::from_rgb(0x1E, 0x29, 0x3B));
            }
            if let Some(b) = bold {
                w = w.bold(*b);
            }
            if let Some(a) = align {
                w = w.align(*a);
            }
            w.into()
        }
        DartWidgetNode::Container {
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
                w = w.child(build_node(ch, env, ctx, primary));
            }
            w.into()
        }
        DartWidgetNode::Padding { padding, child } => {
            Padding::new(*padding, build_node(child, env, ctx, primary)).into()
        }
        DartWidgetNode::Center { child } => Center::new(build_node(child, env, ctx, primary)).into(),
        DartWidgetNode::Align { alignment, child } => {
            Align::new(*alignment, build_node(child, env, ctx, primary)).into()
        }
        DartWidgetNode::SizedBox {
            width,
            height,
            child,
        } => {
            let mut w = SizedBox::new(*width, *height);
            if let Some(ch) = child {
                w = w.child(build_node(ch, env, ctx, primary));
            }
            w.into()
        }
        DartWidgetNode::Row {
            main_axis_alignment,
            cross_axis_alignment,
            main_axis_size,
            spacing,
            children,
        } => {
            let mut w = Row::new(
                children
                    .iter()
                    .map(|c| build_node(c, env, ctx, primary))
                    .collect(),
            );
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
        DartWidgetNode::Column {
            main_axis_alignment,
            cross_axis_alignment,
            main_axis_size,
            spacing,
            children,
        } => {
            let mut w = Column::new(
                children
                    .iter()
                    .map(|c| build_node(c, env, ctx, primary))
                    .collect(),
            );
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
        DartWidgetNode::Expanded { flex, child } => {
            Expanded::new(flex.unwrap_or(1), build_node(child, env, ctx, primary)).into()
        }
        DartWidgetNode::Button {
            label,
            background,
            foreground,
            is_text_button,
            action_id,
        } => {
            let mut b = Button::new(label.eval(env));
            if *is_text_button {
                b = b
                    .background(background.unwrap_or(Color::from_rgb(0xE2, 0xE8, 0xF0)))
                    .foreground(foreground.unwrap_or(primary))
                    .border_radius(6.0)
                    .padding(EdgeInsets::symmetric(10.0, 6.0));
            } else {
                b = b
                    .background(background.unwrap_or(primary))
                    .foreground(foreground.unwrap_or(Color::WHITE))
                    .border_radius(8.0)
                    .padding(EdgeInsets::symmetric(14.0, 9.0));
            }
            if let Some(id) = action_id {
                b = b.on_pressed(ctx.dispatch(id.clone()));
            }
            b.into()
        }
        DartWidgetNode::TextField {
            key,
            label,
            placeholder,
            initial_value,
            bound_var,
        } => {
            let mut tf = TextField::new().key(key.clone()).width(240.0);
            if let Some(l) = label {
                tf = tf.label(l.eval(env));
            }
            if let Some(p) = placeholder {
                tf = tf.placeholder(p.eval(env));
            }
            if let Some(var) = bound_var {
                if let Some(val) = env.get(var) {
                    tf = tf.value(val.to_display());
                }
            } else if let Some(v) = initial_value {
                tf = tf.value(v.eval(env));
            }
            tf.into()
        }
        DartWidgetNode::ListView {
            axis,
            padding,
            spacing,
            item_extent,
            children,
        } => {
            let mut lv = ListView::new(
                children
                    .iter()
                    .map(|c| build_node(c, env, ctx, primary))
                    .collect(),
            );
            if let Some(ax) = axis {
                lv = lv.axis(*ax);
            }
            if let Some(p) = padding {
                lv = lv.padding(*p);
            }
            if let Some(sp) = spacing {
                lv = lv.spacing(*sp);
            }
            if let Some(ext) = item_extent {
                lv = lv.item_extent(*ext);
            }
            lv.into()
        }
        DartWidgetNode::SingleChildScrollView {
            axis,
            padding,
            child,
        } => {
            let mut sv = SingleChildScrollView::new(build_node(child, env, ctx, primary));
            if let Some(ax) = axis {
                sv = sv.axis(*ax);
            }
            if let Some(p) = padding {
                sv = sv.padding(*p);
            }
            sv.into()
        }
        DartWidgetNode::Opacity { opacity, child } => {
            Opacity::new(*opacity, build_node(child, env, ctx, primary)).into()
        }
        DartWidgetNode::Transform { dx, dy, child } => {
            Transform::translate(*dx, *dy, build_node(child, env, ctx, primary)).into()
        }
        DartWidgetNode::UnsupportedPlaceholder { name, line } => Container::new()
            .color(Color::from_rgb(0xFF, 0xF3, 0xCD))
            .border(Color::from_rgb(0xD9, 0x77, 0x06), 1.0)
            .border_radius(4.0)
            .padding(EdgeInsets::symmetric(8.0, 5.0))
            .child(
                Text::new(format!("Unsupported: {name} (L{line})"))
                    .color(Color::from_rgb(0x92, 0x40, 0x0E))
                    .font_size(11.0),
            )
            .into(),
    }
}

/// Parse Dart source code containing a Flutter widget tree into a [`DartPreviewPlan`].
pub fn parse_dart_preview(source: &str) -> Result<DartPreviewPlan, String> {
    let tokens: Vec<Token> = lex(source)
        .into_iter()
        .filter(|t| !t.kind.is_trivia() && t.kind != TokenKind::Eof)
        .collect();

    let line_index = LineIndex::new(source);
    if tokens.is_empty() {
        return Err("Empty Dart file.".to_string());
    }

    let mut parser = DartPreviewParser {
        source,
        line_index: &line_index,
        tokens: &tokens,
        pos: 0,
        next_action: 0,
        next_field_key: 0,
        initial_state: BTreeMap::new(),
        actions: BTreeMap::new(),
        text_bindings: BTreeMap::new(),
        unsupported: Vec::new(),
        widget_count: 0,
    };

    // 1. Collect scalar state fields from the first State/Widget class found.
    let widget_name = parser.extract_class_state();

    // 2. Locate the first `Widget build(...)` method or `runApp(...)` call.
    if let Some(root) = parser.find_build_root() {
        if parser.widget_count == 0 {
            parser.widget_count = 1;
        }
        return Ok(DartPreviewPlan {
            widget_name,
            root,
            initial_state: parser.initial_state,
            actions: parser.actions,
            text_bindings: parser.text_bindings,
            unsupported: parser.unsupported,
            widget_count: parser.widget_count,
        });
    }

    // 3. Fallback: parse top-level widget expression if someone pasted a bare widget.
    parser.pos = 0;
    if let Some(root) = parser.try_parse_widget_expr() {
        return Ok(DartPreviewPlan {
            widget_name,
            root,
            initial_state: parser.initial_state,
            actions: parser.actions,
            text_bindings: parser.text_bindings,
            unsupported: parser.unsupported,
            widget_count: parser.widget_count.max(1),
        });
    }

    Err(
        "No previewable Flutter widget found (expected `Widget build(...) { return ...; }`, `runApp(...)`, or a supported widget expression)."
            .to_string(),
    )
}

struct DartPreviewParser<'a> {
    source: &'a str,
    line_index: &'a LineIndex,
    tokens: &'a [Token],
    pos: usize,
    next_action: usize,
    next_field_key: usize,
    initial_state: BTreeMap<String, DartScalar>,
    actions: BTreeMap<String, Vec<StateMutation>>,
    text_bindings: BTreeMap<String, String>,
    unsupported: Vec<UnsupportedWidget>,
    widget_count: usize,
}

impl<'a> DartPreviewParser<'a> {
    fn peek(&self) -> Option<Token> {
        self.tokens.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<Token> {
        self.tokens.get(self.pos + offset).copied()
    }

    fn text(&self, tok: Token) -> &'a str {
        tok.text(self.source)
    }

    fn peek_text(&self) -> Option<&'a str> {
        self.peek().map(|t| self.text(t))
    }

    fn line_of(&self, tok: Token) -> usize {
        self.line_index.offset_to_position(self.source, tok.span.start).line as usize + 1
    }

    fn bump(&mut self) -> Option<Token> {
        let tok = self.peek()?;
        self.pos += 1;
        Some(tok)
    }

    fn eat(&mut self, kind: TokenKind) -> bool {
        if self.peek().is_some_and(|t| t.kind == kind) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_ident(&mut self, name: &str) -> bool {
        if self.peek().is_some_and(|t| t.kind == TokenKind::Ident && self.text(t) == name) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn skip_balanced(&mut self, open: TokenKind, close: TokenKind) {
        if !self.eat(open) {
            return;
        }
        let mut depth = 1usize;
        while let Some(tok) = self.bump() {
            if tok.kind == open {
                depth += 1;
            } else if tok.kind == close {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
        }
    }

    fn extract_class_state(&mut self) -> Option<String> {
        let mut widget_name = None;
        let mut i = 0;
        while i < self.tokens.len() {
            if self.tokens[i].kind == TokenKind::Ident && self.text(self.tokens[i]) == "class" {
                let name = self
                    .tokens
                    .get(i + 1)
                    .filter(|t| t.kind == TokenKind::Ident)
                    .map(|t| self.text(*t).to_string());
                if widget_name.is_none() {
                    widget_name = name.clone();
                }
                // Check if class extends State<...> or StatefulWidget or StatelessWidget.
                let mut j = i + 2;
                let mut is_state = false;
                while j < self.tokens.len() && self.tokens[j].kind != TokenKind::LBrace {
                    if self.tokens[j].kind == TokenKind::Ident
                        && self.text(self.tokens[j]) == "State"
                    {
                        is_state = true;
                    }
                    j += 1;
                }
                if is_state {
                    if let Some(n) = name {
                        widget_name = Some(n);
                    }
                }
                if j < self.tokens.len() && self.tokens[j].kind == TokenKind::LBrace {
                    // Scan top-level field declarations inside this class body.
                    let mut depth = 1usize;
                    let mut k = j + 1;
                    while k < self.tokens.len() && depth > 0 {
                        let tok = self.tokens[k];
                        if depth == 1 && tok.kind == TokenKind::Ident {
                            let ty = self.text(tok);
                            if matches!(ty, "int" | "double" | "String" | "bool" | "final" | "var")
                            {
                                let mut fidx = k + 1;
                                if matches!(ty, "final" | "var") {
                                    if let Some(next) = self.tokens.get(fidx) {
                                        if next.kind == TokenKind::Ident
                                            && matches!(
                                                self.text(*next),
                                                "int" | "double" | "String" | "bool"
                                            )
                                        {
                                            fidx += 1;
                                        }
                                    }
                                }
                                if let (Some(name_tok), Some(eq_tok)) =
                                    (self.tokens.get(fidx), self.tokens.get(fidx + 1))
                                {
                                    if name_tok.kind == TokenKind::Ident
                                        && eq_tok.kind == TokenKind::Eq
                                    {
                                        let fname = self.text(*name_tok).to_string();
                                        let save = self.pos;
                                        self.pos = fidx + 2;
                                        if let Some(val) = self.parse_scalar_literal() {
                                            if self.eat(TokenKind::Semicolon) {
                                                self.initial_state.entry(fname).or_insert(val);
                                            }
                                        }
                                        self.pos = save;
                                    }
                                }
                            }
                        }
                        if tok.kind == TokenKind::LBrace {
                            depth += 1;
                        } else if tok.kind == TokenKind::RBrace {
                            depth -= 1;
                        }
                        k += 1;
                    }
                    i = k;
                    continue;
                }
            }
            i += 1;
        }
        widget_name
    }

    fn find_build_root(&mut self) -> Option<DartWidgetNode> {
        // Prefer `build(...)` method inside a State/Widget class (skip MaterialApp-only only if no build).
        let mut build_positions = Vec::new();
        let mut run_app_positions = Vec::new();
        for i in 0..self.tokens.len() {
            if self.tokens[i].kind != TokenKind::Ident {
                continue;
            }
            let t = self.text(self.tokens[i]);
            if t == "build" && self.tokens.get(i + 1).is_some_and(|n| n.kind == TokenKind::LParen)
            {
                build_positions.push(i);
            } else if t == "runApp"
                && self.tokens.get(i + 1).is_some_and(|n| n.kind == TokenKind::LParen)
            {
                run_app_positions.push(i);
            }
        }

        // Try `build` methods in reverse order? Wait: prefer the last `build` in a file
        // if the first is `MaterialApp(home: MyHomePage())` and the second is `_MyHomePageState.build`!
        // Actually if there is a `MaterialApp` whose `home:` is an inline `Scaffold(...)`, return it.
        // If `MaterialApp` has `home: Foo()` where `Foo` is defined in the same file, prefer `Foo`'s build!
        let mut best_material: Option<DartWidgetNode> = None;
        for pos in &build_positions {
            self.pos = *pos + 1;
            self.skip_balanced(TokenKind::LParen, TokenKind::RParen);
            let candidate = if self.eat(TokenKind::Arrow) {
                self.parse_widget_node()
            } else if self.eat(TokenKind::LBrace) {
                self.find_return_widget_in_block()
            } else {
                None
            };
            if let Some(node) = candidate {
                if let DartWidgetNode::MaterialApp { ref home, .. } = node {
                    if let Some(ref h) = home {
                        if matches!(h.as_ref(), DartWidgetNode::UnsupportedPlaceholder { .. }) {
                            best_material = Some(node);
                            continue;
                        }
                    }
                }
                return Some(node);
            }
        }

        for pos in &run_app_positions {
            self.pos = *pos + 2; // past `runApp(`
            if let Some(node) = self.parse_widget_node() {
                if !matches!(node, DartWidgetNode::UnsupportedPlaceholder { .. }) {
                    return Some(node);
                }
            }
        }

        best_material
    }

    fn find_return_widget_in_block(&mut self) -> Option<DartWidgetNode> {
        let mut depth = 1usize;
        while let Some(tok) = self.peek() {
            if tok.kind == TokenKind::LBrace {
                depth += 1;
                self.pos += 1;
                continue;
            }
            if tok.kind == TokenKind::RBrace {
                depth -= 1;
                self.pos += 1;
                if depth == 0 {
                    break;
                }
                continue;
            }
            if depth == 1 && tok.kind == TokenKind::Ident && self.text(tok) == "return" {
                self.pos += 1;
                return self.parse_widget_node();
            }
            self.pos += 1;
        }
        None
    }

    fn try_parse_widget_expr(&mut self) -> Option<DartWidgetNode> {
        while self.pos < self.tokens.len() {
            let tok = self.peek()?;
            if tok.kind == TokenKind::Ident && SUPPORTED_DART_WIDGETS.contains(&self.text(tok)) {
                return self.parse_widget_node();
            }
            self.pos += 1;
        }
        None
    }

    fn parse_widget_node(&mut self) -> Option<DartWidgetNode> {
        // Optional `const` or `new` prefix
        while self.peek().is_some_and(|t| {
            t.kind == TokenKind::Ident && matches!(self.text(t), "const" | "new")
        }) {
            self.pos += 1;
        }

        let name_tok = self.peek()?;
        if name_tok.kind != TokenKind::Ident {
            return None;
        }
        let name = self.text(name_tok).to_string();
        let line = self.line_of(name_tok);
        self.pos += 1;

        // Optional named constructor `.foo` (e.g. `SizedBox.shrink`, `ListView.builder`, `Transform.translate`)
        let ctor = if self.eat(TokenKind::Dot) {
            self.bump().map(|t| self.text(t).to_string())
        } else {
            None
        };

        // Optional generic args `<Widget>`
        if self.peek().is_some_and(|t| t.kind == TokenKind::Lt) {
            self.skip_angle_brackets();
        }

        if !self.eat(TokenKind::LParen) {
            // Bare variable reference or unsupported token
            if !SUPPORTED_DART_WIDGETS.contains(&name.as_str()) {
                return None;
            }
            self.unsupported.push(UnsupportedWidget {
                name: name.clone(),
                line,
                message: format!("{name} without constructor arguments is not supported."),
            });
            return Some(DartWidgetNode::UnsupportedPlaceholder { name, line });
        }

        self.widget_count += 1;

        let node = match (name.as_str(), ctor.as_deref()) {
            ("MaterialApp", _) => self.parse_material_app(),
            ("Scaffold", _) => self.parse_scaffold(),
            ("AppBar", _) => self.parse_app_bar(),
            ("Text", _) => self.parse_text(),
            ("Container", _) => self.parse_container(),
            ("Padding", _) => self.parse_padding(),
            ("Center", _) => self.parse_center(),
            ("Align", _) => self.parse_align(),
            ("SizedBox", ctor) => self.parse_sized_box(ctor),
            ("Row", _) => self.parse_flex(false),
            ("Column", _) => self.parse_flex(true),
            ("Expanded", _) => self.parse_expanded(),
            ("ElevatedButton", _) => self.parse_button(false),
            ("TextButton", _) => self.parse_button(true),
            ("FloatingActionButton", _) => self.parse_fab(),
            ("TextField", _) => self.parse_text_field(),
            ("ListView", ctor) => self.parse_list_view(ctor, line),
            ("SingleChildScrollView", _) => self.parse_single_child_scroll_view(),
            ("Opacity", _) => self.parse_opacity(),
            ("Transform", Some("translate")) => self.parse_transform_translate(),
            ("SafeArea", _) => self.parse_wrapper_child(),
            ("Card", _) => self.parse_card(),
            _ => {
                let display = match ctor {
                    Some(c) => format!("{name}.{c}"),
                    None => name.clone(),
                };
                self.unsupported.push(UnsupportedWidget {
                    name: display.clone(),
                    line,
                    message: format!("Widget '{display}' is not supported by the native Flutter preview yet."),
                });
                self.skip_until_rparen();
                DartWidgetNode::UnsupportedPlaceholder {
                    name: display,
                    line,
                }
            }
        };

        Some(node)
    }

    fn skip_angle_brackets(&mut self) {
        if !self.eat(TokenKind::Lt) {
            return;
        }
        let mut depth = 1usize;
        while let Some(tok) = self.bump() {
            if tok.kind == TokenKind::Lt {
                depth += 1;
            } else if tok.kind == TokenKind::Gt {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
        }
    }

    fn skip_until_rparen(&mut self) {
        let mut depth = 1usize;
        while let Some(tok) = self.bump() {
            if tok.kind == TokenKind::LParen {
                depth += 1;
            } else if tok.kind == TokenKind::RParen {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
        }
    }

    fn skip_arg_value(&mut self) {
        let mut paren = 0usize;
        let mut brace = 0usize;
        let mut bracket = 0usize;
        while let Some(tok) = self.peek() {
            match tok.kind {
                TokenKind::Comma if paren == 0 && brace == 0 && bracket == 0 => {
                    self.pos += 1;
                    break;
                }
                TokenKind::RParen if paren == 0 && brace == 0 && bracket == 0 => break,
                TokenKind::LParen => paren += 1,
                TokenKind::RParen => paren = paren.saturating_sub(1),
                TokenKind::LBrace => brace += 1,
                TokenKind::RBrace => brace = brace.saturating_sub(1),
                TokenKind::LBracket => bracket += 1,
                TokenKind::RBracket => bracket = bracket.saturating_sub(1),
                _ => {}
            }
            self.pos += 1;
        }
    }

    fn next_named_arg(&mut self) -> Option<String> {
        loop {
            if self.eat(TokenKind::Comma) {
                continue;
            }
            if self.peek().is_none() || self.peek().is_some_and(|t| t.kind == TokenKind::RParen) {
                self.eat(TokenKind::RParen);
                return None;
            }
            if let (Some(name_tok), Some(colon_tok)) = (self.peek(), self.peek_at(1)) {
                if name_tok.kind == TokenKind::Ident && colon_tok.kind == TokenKind::Colon {
                    let name = self.text(name_tok).to_string();
                    self.pos += 2;
                    return Some(name);
                }
            }
            // Positional arg inside a named-arg widget: skip it.
            self.skip_arg_value();
        }
    }

    fn parse_material_app(&mut self) -> DartWidgetNode {
        let mut title = None;
        let mut primary_color = None;
        let mut home = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "title" => title = self.parse_str_template(),
                "home" => home = self.parse_widget_node().map(Box::new),
                "theme" => primary_color = self.parse_theme_primary(),
                _ => self.skip_arg_value(),
            }
        }
        DartWidgetNode::MaterialApp {
            title,
            primary_color,
            home,
        }
    }

    fn parse_theme_primary(&mut self) -> Option<Color> {
        // ThemeData(primarySwatch: Colors.blue, colorScheme: ColorScheme.fromSeed(seedColor: ...))
        let mut color = None;
        let mut depth = 0usize;
        while let Some(tok) = self.peek() {
            if tok.kind == TokenKind::Comma && depth == 0 {
                break;
            }
            if tok.kind == TokenKind::RParen && depth == 0 {
                break;
            }
            if tok.kind == TokenKind::LParen {
                depth += 1;
                self.pos += 1;
                continue;
            }
            if tok.kind == TokenKind::RParen {
                depth = depth.saturating_sub(1);
                self.pos += 1;
                continue;
            }
            if tok.kind == TokenKind::Ident {
                let t = self.text(tok);
                if matches!(t, "primaryColor" | "primarySwatch" | "seedColor") {
                    self.pos += 1;
                    if self.eat(TokenKind::Colon) {
                        if let Some(c) = self.parse_color() {
                            color = Some(c);
                        }
                        continue;
                    }
                }
            }
            self.pos += 1;
        }
        color
    }

    fn parse_scaffold(&mut self) -> DartWidgetNode {
        let mut app_bar = None;
        let mut body = None;
        let mut background_color = None;
        let mut fab = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "appBar" => app_bar = self.parse_widget_node().map(Box::new),
                "body" => body = self.parse_widget_node().map(Box::new),
                "backgroundColor" => background_color = self.parse_color(),
                "floatingActionButton" => fab = self.parse_widget_node().map(Box::new),
                _ => self.skip_arg_value(),
            }
        }
        DartWidgetNode::Scaffold {
            app_bar,
            body,
            background_color,
            fab,
        }
    }

    fn parse_app_bar(&mut self) -> DartWidgetNode {
        let mut title = None;
        let mut background_color = None;
        let mut foreground_color = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "title" => title = self.parse_widget_node().map(Box::new),
                "backgroundColor" => background_color = self.parse_color(),
                "foregroundColor" => foreground_color = self.parse_color(),
                _ => self.skip_arg_value(),
            }
        }
        DartWidgetNode::AppBar {
            title,
            background_color,
            foreground_color,
        }
    }

    fn parse_text(&mut self) -> DartWidgetNode {
        let mut text = self.parse_str_template().unwrap_or_else(|| StrTemplate::literal(""));
        let mut font_size = None;
        let mut color = None;
        let mut bold = None;
        let mut align = None;

        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "style" => {
                    let (fs, c, b) = self.parse_text_style();
                    font_size = font_size.or(fs);
                    color = color.or(c);
                    bold = bold.or(b);
                }
                "textAlign" => align = self.parse_text_align(),
                _ => self.skip_arg_value(),
            }
        }
        // In case text was passed as a variable like `Text(_label)`
        if text.parts.is_empty() {
            text = StrTemplate::literal("");
        }
        DartWidgetNode::Text {
            text,
            font_size,
            color,
            bold,
            align,
        }
    }

    fn parse_text_style(&mut self) -> (Option<f32>, Option<Color>, Option<bool>) {
        self.eat_ident("const");
        if !self.eat_ident("TextStyle") || !self.eat(TokenKind::LParen) {
            self.skip_arg_value();
            return (None, None, None);
        }
        let mut font_size = None;
        let mut color = None;
        let mut bold = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "fontSize" => font_size = self.parse_f32(),
                "color" => color = self.parse_color(),
                "fontWeight" => {
                    if self.eat_ident("FontWeight") && self.eat(TokenKind::Dot) {
                        if let Some(w) = self.bump() {
                            let wt = self.text(w);
                            bold = Some(matches!(
                                wt,
                                "bold" | "w600" | "w700" | "w800" | "w900"
                            ));
                        }
                    } else {
                        self.skip_arg_value();
                    }
                }
                _ => self.skip_arg_value(),
            }
        }
        (font_size, color, bold)
    }

    fn parse_container(&mut self) -> DartWidgetNode {
        let mut width = None;
        let mut height = None;
        let mut color = None;
        let mut padding = None;
        let mut margin = None;
        let mut border_color = None;
        let mut border_width = None;
        let mut border_radius = None;
        let mut child = None;

        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "width" => width = self.parse_f32(),
                "height" => height = self.parse_f32(),
                "color" => color = self.parse_color(),
                "padding" => padding = self.parse_edge_insets(),
                "margin" => margin = self.parse_edge_insets(),
                "child" => child = self.parse_widget_node().map(Box::new),
                "decoration" => {
                    let (dc, bc, bw, br) = self.parse_box_decoration();
                    color = color.or(dc);
                    border_color = border_color.or(bc);
                    border_width = border_width.or(bw);
                    border_radius = border_radius.or(br);
                }
                _ => self.skip_arg_value(),
            }
        }

        DartWidgetNode::Container {
            width,
            height,
            color,
            padding,
            margin,
            border_color,
            border_width,
            border_radius,
            child,
        }
    }

    fn parse_box_decoration(&mut self) -> (Option<Color>, Option<Color>, Option<f32>, Option<f32>) {
        self.eat_ident("const");
        if !self.eat_ident("BoxDecoration") || !self.eat(TokenKind::LParen) {
            self.skip_arg_value();
            return (None, None, None, None);
        }
        let mut color = None;
        let mut border_color = None;
        let mut border_width = None;
        let mut border_radius = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "color" => color = self.parse_color(),
                "borderRadius" => {
                    if self.eat_ident("BorderRadius")
                        && self.eat(TokenKind::Dot)
                        && self.eat_ident("circular")
                        && self.eat(TokenKind::LParen)
                    {
                        border_radius = self.parse_f32();
                        self.skip_until_rparen();
                    } else {
                        self.skip_arg_value();
                    }
                }
                "border" => {
                    if self.eat_ident("Border")
                        && self.eat(TokenKind::Dot)
                        && self.eat_ident("all")
                        && self.eat(TokenKind::LParen)
                    {
                        while let Some(ba) = self.next_named_arg() {
                            match ba.as_str() {
                                "color" => border_color = self.parse_color(),
                                "width" => border_width = self.parse_f32(),
                                _ => self.skip_arg_value(),
                            }
                        }
                    } else {
                        self.skip_arg_value();
                    }
                }
                _ => self.skip_arg_value(),
            }
        }
        (color, border_color, border_width, border_radius)
    }

    fn parse_padding(&mut self) -> DartWidgetNode {
        let mut padding = EdgeInsets::ZERO;
        let mut child = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "padding" => {
                    if let Some(p) = self.parse_edge_insets() {
                        padding = p;
                    }
                }
                "child" => child = self.parse_widget_node().map(Box::new),
                _ => self.skip_arg_value(),
            }
        }
        DartWidgetNode::Padding {
            padding,
            child: child.unwrap_or_else(|| {
                Box::new(DartWidgetNode::SizedBox {
                    width: None,
                    height: None,
                    child: None,
                })
            }),
        }
    }

    fn parse_center(&mut self) -> DartWidgetNode {
        let mut child = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "child" => child = self.parse_widget_node().map(Box::new),
                _ => self.skip_arg_value(),
            }
        }
        DartWidgetNode::Center {
            child: child.unwrap_or_else(|| {
                Box::new(DartWidgetNode::SizedBox {
                    width: None,
                    height: None,
                    child: None,
                })
            }),
        }
    }

    fn parse_align(&mut self) -> DartWidgetNode {
        let mut alignment = Alignment::CENTER;
        let mut child = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "alignment" => {
                    if let Some(a) = self.parse_alignment() {
                        alignment = a;
                    }
                }
                "child" => child = self.parse_widget_node().map(Box::new),
                _ => self.skip_arg_value(),
            }
        }
        DartWidgetNode::Align {
            alignment,
            child: child.unwrap_or_else(|| {
                Box::new(DartWidgetNode::SizedBox {
                    width: None,
                    height: None,
                    child: None,
                })
            }),
        }
    }

    fn parse_sized_box(&mut self, ctor: Option<&str>) -> DartWidgetNode {
        if ctor == Some("shrink") {
            self.skip_until_rparen();
            return DartWidgetNode::SizedBox {
                width: Some(0.0),
                height: Some(0.0),
                child: None,
            };
        }
        let mut width = None;
        let mut height = None;
        let mut child = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "width" => width = self.parse_f32(),
                "height" => height = self.parse_f32(),
                "child" => child = self.parse_widget_node().map(Box::new),
                _ => self.skip_arg_value(),
            }
        }
        DartWidgetNode::SizedBox {
            width,
            height,
            child,
        }
    }

    fn parse_flex(&mut self, is_column: bool) -> DartWidgetNode {
        let mut main_axis_alignment = None;
        let mut cross_axis_alignment = None;
        let mut main_axis_size = None;
        let mut spacing = None;
        let mut children = Vec::new();
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "mainAxisAlignment" => main_axis_alignment = self.parse_main_axis_alignment(),
                "crossAxisAlignment" => cross_axis_alignment = self.parse_cross_axis_alignment(),
                "mainAxisSize" => main_axis_size = self.parse_main_axis_size(),
                "spacing" => spacing = self.parse_f32(),
                "children" => children = self.parse_widget_list(),
                _ => self.skip_arg_value(),
            }
        }
        if is_column {
            DartWidgetNode::Column {
                main_axis_alignment,
                cross_axis_alignment,
                main_axis_size,
                spacing,
                children,
            }
        } else {
            DartWidgetNode::Row {
                main_axis_alignment,
                cross_axis_alignment,
                main_axis_size,
                spacing,
                children,
            }
        }
    }

    fn parse_expanded(&mut self) -> DartWidgetNode {
        let mut flex = None;
        let mut child = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "flex" => flex = self.parse_f32().map(|v| v.max(1.0) as u32),
                "child" => child = self.parse_widget_node().map(Box::new),
                _ => self.skip_arg_value(),
            }
        }
        DartWidgetNode::Expanded {
            flex,
            child: child.unwrap_or_else(|| {
                Box::new(DartWidgetNode::SizedBox {
                    width: None,
                    height: None,
                    child: None,
                })
            }),
        }
    }

    fn parse_button(&mut self, is_text_button: bool) -> DartWidgetNode {
        let mut label = StrTemplate::literal("Button");
        let mut action_id = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "child" => {
                    if let Some(ch) = self.parse_widget_node() {
                        if let DartWidgetNode::Text { text, .. } = ch {
                            label = text;
                        }
                    }
                }
                "onPressed" => {
                    let mutations = self.parse_callback_mutations();
                    if !mutations.is_empty() {
                        let id = format!("cb_{}", self.next_action);
                        self.next_action += 1;
                        self.actions.insert(id.clone(), mutations);
                        action_id = Some(id);
                    }
                }
                _ => self.skip_arg_value(),
            }
        }
        DartWidgetNode::Button {
            label,
            background: None,
            foreground: None,
            is_text_button,
            action_id,
        }
    }

    fn parse_fab(&mut self) -> DartWidgetNode {
        let mut label = StrTemplate::literal("+");
        let mut action_id = None;
        let mut background = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "tooltip" => {
                    if let Some(t) = self.parse_str_template() {
                        label = t;
                    }
                }
                "child" => {
                    if let Some(ch) = self.parse_widget_node() {
                        if let DartWidgetNode::Text { text, .. } = ch {
                            label = text;
                        }
                    }
                }
                "backgroundColor" => background = self.parse_color(),
                "onPressed" => {
                    let mutations = self.parse_callback_mutations();
                    if !mutations.is_empty() {
                        let id = format!("cb_{}", self.next_action);
                        self.next_action += 1;
                        self.actions.insert(id.clone(), mutations);
                        action_id = Some(id);
                    }
                }
                _ => self.skip_arg_value(),
            }
        }
        DartWidgetNode::Button {
            label,
            background,
            foreground: None,
            is_text_button: false,
            action_id,
        }
    }

    fn parse_text_field(&mut self) -> DartWidgetNode {
        let key = format!("tf_{}", self.next_field_key);
        self.next_field_key += 1;
        let mut label = None;
        let mut placeholder = None;
        let mut bound_var = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "decoration" => {
                    self.eat_ident("const");
                    if self.eat_ident("InputDecoration") && self.eat(TokenKind::LParen) {
                        while let Some(da) = self.next_named_arg() {
                            match da.as_str() {
                                "labelText" => label = self.parse_str_template(),
                                "hintText" => placeholder = self.parse_str_template(),
                                _ => self.skip_arg_value(),
                            }
                        }
                    } else {
                        self.skip_arg_value();
                    }
                }
                "onChanged" => {
                    let mutations = self.parse_callback_mutations();
                    for m in mutations {
                        if let StateMutation::AssignVar(target, _) = m {
                            bound_var = Some(target.clone());
                            self.text_bindings.insert(key.clone(), target);
                            break;
                        }
                    }
                }
                _ => self.skip_arg_value(),
            }
        }
        DartWidgetNode::TextField {
            key,
            label,
            placeholder,
            initial_value: None,
            bound_var,
        }
    }

    fn parse_list_view(&mut self, ctor: Option<&str>, line: usize) -> DartWidgetNode {
        let mut axis = None;
        let mut padding = None;
        let mut item_extent = None;
        let mut children = Vec::new();
        let mut spacing = None;

        if ctor == Some("builder") {
            self.unsupported.push(UnsupportedWidget {
                name: "ListView.builder".to_string(),
                line,
                message: "Dynamic ListView.builder callbacks are approximated as static placeholder items.".to_string(),
            });
            let mut item_count = 3usize;
            while let Some(arg) = self.next_named_arg() {
                match arg.as_str() {
                    "itemCount" => {
                        if let Some(n) = self.parse_f32() {
                            item_count = (n.max(0.0) as usize).min(20);
                        }
                    }
                    "padding" => padding = self.parse_edge_insets(),
                    "itemExtent" => item_extent = self.parse_f32(),
                    "scrollDirection" => axis = self.parse_axis(),
                    _ => self.skip_arg_value(),
                }
            }
            for i in 0..item_count {
                children.push(DartWidgetNode::Padding {
                    padding: EdgeInsets::symmetric(12.0, 6.0),
                    child: Box::new(DartWidgetNode::Text {
                        text: StrTemplate::literal(format!("Item {i}")),
                        font_size: Some(13.0),
                        color: None,
                        bold: None,
                        align: None,
                    }),
                });
            }
            return DartWidgetNode::ListView {
                axis,
                padding,
                spacing,
                item_extent,
                children,
            };
        }

        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "scrollDirection" => axis = self.parse_axis(),
                "padding" => padding = self.parse_edge_insets(),
                "itemExtent" => item_extent = self.parse_f32(),
                "spacing" => spacing = self.parse_f32(),
                "children" => children = self.parse_widget_list(),
                _ => self.skip_arg_value(),
            }
        }
        DartWidgetNode::ListView {
            axis,
            padding,
            spacing,
            item_extent,
            children,
        }
    }

    fn parse_single_child_scroll_view(&mut self) -> DartWidgetNode {
        let mut axis = None;
        let mut padding = None;
        let mut child = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "scrollDirection" => axis = self.parse_axis(),
                "padding" => padding = self.parse_edge_insets(),
                "child" => child = self.parse_widget_node().map(Box::new),
                _ => self.skip_arg_value(),
            }
        }
        DartWidgetNode::SingleChildScrollView {
            axis,
            padding,
            child: child.unwrap_or_else(|| {
                Box::new(DartWidgetNode::SizedBox {
                    width: None,
                    height: None,
                    child: None,
                })
            }),
        }
    }

    fn parse_opacity(&mut self) -> DartWidgetNode {
        let mut opacity = 1.0f32;
        let mut child = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "opacity" => {
                    if let Some(o) = self.parse_f32() {
                        opacity = o.clamp(0.0, 1.0);
                    }
                }
                "child" => child = self.parse_widget_node().map(Box::new),
                _ => self.skip_arg_value(),
            }
        }
        DartWidgetNode::Opacity {
            opacity,
            child: child.unwrap_or_else(|| {
                Box::new(DartWidgetNode::SizedBox {
                    width: None,
                    height: None,
                    child: None,
                })
            }),
        }
    }

    fn parse_transform_translate(&mut self) -> DartWidgetNode {
        let mut dx = 0.0f32;
        let mut dy = 0.0f32;
        let mut child = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "offset" => {
                    self.eat_ident("const");
                    if self.eat_ident("Offset") && self.eat(TokenKind::LParen) {
                        dx = self.parse_f32().unwrap_or(0.0);
                        self.eat(TokenKind::Comma);
                        dy = self.parse_f32().unwrap_or(0.0);
                        self.skip_until_rparen();
                    } else {
                        self.skip_arg_value();
                    }
                }
                "child" => child = self.parse_widget_node().map(Box::new),
                _ => self.skip_arg_value(),
            }
        }
        DartWidgetNode::Transform {
            dx,
            dy,
            child: child.unwrap_or_else(|| {
                Box::new(DartWidgetNode::SizedBox {
                    width: None,
                    height: None,
                    child: None,
                })
            }),
        }
    }

    fn parse_wrapper_child(&mut self) -> DartWidgetNode {
        let mut child = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "child" => child = self.parse_widget_node().map(Box::new),
                _ => self.skip_arg_value(),
            }
        }
        child.map(|c| *c).unwrap_or(DartWidgetNode::SizedBox {
            width: None,
            height: None,
            child: None,
        })
    }

    fn parse_card(&mut self) -> DartWidgetNode {
        let mut color = Some(Color::WHITE);
        let mut margin = None;
        let mut child = None;
        while let Some(arg) = self.next_named_arg() {
            match arg.as_str() {
                "color" => color = self.parse_color(),
                "margin" => margin = self.parse_edge_insets(),
                "child" => child = self.parse_widget_node().map(Box::new),
                _ => self.skip_arg_value(),
            }
        }
        DartWidgetNode::Container {
            width: None,
            height: None,
            color,
            padding: Some(EdgeInsets::all(10.0)),
            margin,
            border_color: Some(Color::from_rgb(0xCB, 0xD5, 0xE1)),
            border_width: Some(1.0),
            border_radius: Some(8.0),
            child,
        }
    }

    fn parse_widget_list(&mut self) -> Vec<DartWidgetNode> {
        let mut out = Vec::new();
        self.eat_ident("const");
        if self.peek().is_some_and(|t| t.kind == TokenKind::Lt) {
            self.skip_angle_brackets();
        }
        if !self.eat(TokenKind::LBracket) {
            self.skip_arg_value();
            return out;
        }
        loop {
            if self.eat(TokenKind::Comma) {
                continue;
            }
            if self.peek().is_none() || self.eat(TokenKind::RBracket) {
                break;
            }
            if let Some(node) = self.parse_widget_node() {
                out.push(node);
            } else {
                // Skip unknown element up to next comma or bracket.
                self.pos += 1;
            }
        }
        out
    }

    fn parse_callback_mutations(&mut self) -> Vec<StateMutation> {
        let mut out = Vec::new();
        if !self.eat(TokenKind::LParen) {
            self.skip_arg_value();
            return out;
        }
        let mut param_name = None;
        if let Some(p) = self.peek() {
            if p.kind == TokenKind::Ident {
                param_name = Some(self.text(p).to_string());
            }
        }
        while let Some(tok) = self.bump() {
            if tok.kind == TokenKind::RParen {
                break;
            }
        }
        if self.eat(TokenKind::Arrow) {
            self.collect_mutations_in_expr(&mut out, param_name.as_deref());
        } else if self.eat(TokenKind::LBrace) {
            self.collect_mutations_in_block(&mut out, param_name.as_deref());
        }
        out
    }

    fn collect_mutations_in_block(&mut self, out: &mut Vec<StateMutation>, param: Option<&str>) {
        let mut depth = 1usize;
        while let Some(tok) = self.peek() {
            if tok.kind == TokenKind::LBrace {
                depth += 1;
                self.pos += 1;
                continue;
            }
            if tok.kind == TokenKind::RBrace {
                depth -= 1;
                self.pos += 1;
                if depth == 0 {
                    break;
                }
                continue;
            }
            if tok.kind == TokenKind::Ident && self.text(tok) == "setState" {
                self.pos += 1;
                if self.eat(TokenKind::LParen) {
                    if self.eat(TokenKind::LParen) {
                        self.skip_until_rparen();
                    }
                    if self.eat(TokenKind::Arrow) {
                        self.collect_mutations_in_expr(out, param);
                    } else if self.eat(TokenKind::LBrace) {
                        self.collect_mutations_in_block(out, param);
                    }
                    self.skip_until_rparen();
                }
                continue;
            }
            if !self.try_parse_mutation_stmt(out, param) {
                self.pos += 1;
            }
        }
    }

    fn collect_mutations_in_expr(&mut self, out: &mut Vec<StateMutation>, param: Option<&str>) {
        if self.eat_ident("setState") && self.eat(TokenKind::LParen) {
            if self.eat(TokenKind::LParen) {
                self.skip_until_rparen();
            }
            if self.eat(TokenKind::Arrow) {
                self.collect_mutations_in_expr(out, param);
            } else if self.eat(TokenKind::LBrace) {
                self.collect_mutations_in_block(out, param);
            }
            self.skip_until_rparen();
            return;
        }
        let _ = self.try_parse_mutation_stmt(out, param);
    }

    fn try_parse_mutation_stmt(&mut self, out: &mut Vec<StateMutation>, param: Option<&str>) -> bool {
        let Some(id_tok) = self.peek() else {
            return false;
        };
        if id_tok.kind != TokenKind::Ident {
            return false;
        }
        let var = self.text(id_tok).to_string();
        if matches!(var.as_str(), "if" | "else" | "for" | "while" | "return" | "setState") {
            return false;
        }
        let Some(op) = self.peek_at(1) else {
            return false;
        };
        match op.kind {
            TokenKind::PlusPlus => {
                out.push(StateMutation::Inc(var));
                self.pos += 2;
                true
            }
            TokenKind::MinusMinus => {
                out.push(StateMutation::Dec(var));
                self.pos += 2;
                true
            }
            TokenKind::PlusEq => {
                self.pos += 2;
                if let Some(n) = self.parse_f32() {
                    out.push(StateMutation::Add(var, n as f64));
                }
                true
            }
            TokenKind::MinusEq => {
                self.pos += 2;
                if let Some(n) = self.parse_f32() {
                    out.push(StateMutation::Sub(var, n as f64));
                }
                true
            }
            TokenKind::Eq => {
                self.pos += 2;
                // Check toggle: `flag = !flag`
                if self.eat(TokenKind::Bang) {
                    if let Some(rhs) = self.peek() {
                        if rhs.kind == TokenKind::Ident && self.text(rhs) == var {
                            self.pos += 1;
                            out.push(StateMutation::Toggle(var));
                            return true;
                        }
                    }
                }
                // Check `x = param` (for TextField onChanged)
                if let Some(rhs) = self.peek() {
                    if rhs.kind == TokenKind::Ident {
                        let rhs_name = self.text(rhs).to_string();
                        if param == Some(rhs_name.as_str()) {
                            self.pos += 1;
                            out.push(StateMutation::AssignVar(var, rhs_name));
                            return true;
                        }
                    }
                }
                if let Some(val) = self.parse_scalar_literal() {
                    out.push(StateMutation::Assign(var, val));
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    fn parse_scalar_literal(&mut self) -> Option<DartScalar> {
        let tok = self.peek()?;
        match tok.kind {
            TokenKind::Minus => {
                self.pos += 1;
                let num = self.bump()?;
                if num.kind != TokenKind::Number {
                    return None;
                }
                let s = self.text(num).replace('_', "");
                if s.contains('.') || s.contains('e') || s.contains('E') {
                    s.parse::<f64>().ok().map(|v| DartScalar::Double(-v))
                } else {
                    s.parse::<i64>().ok().map(|v| DartScalar::Int(-v))
                }
            }
            TokenKind::Number => {
                self.pos += 1;
                let s = self.text(tok).replace('_', "");
                if s.contains('.') || s.contains('e') || s.contains('E') {
                    s.parse::<f64>().ok().map(DartScalar::Double)
                } else if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                    i64::from_str_radix(hex, 16).ok().map(DartScalar::Int)
                } else {
                    s.parse::<i64>().ok().map(DartScalar::Int)
                }
            }
            TokenKind::Ident if self.text(tok) == "true" => {
                self.pos += 1;
                Some(DartScalar::Bool(true))
            }
            TokenKind::Ident if self.text(tok) == "false" => {
                self.pos += 1;
                Some(DartScalar::Bool(false))
            }
            TokenKind::StringLit => {
                self.pos += 1;
                Some(DartScalar::String(unquote_dart_string(self.text(tok))))
            }
            _ => None,
        }
    }

    fn parse_str_template(&mut self) -> Option<StrTemplate> {
        let tok = self.peek()?;
        match tok.kind {
            TokenKind::StringLit => {
                self.pos += 1;
                Some(StrTemplate::literal(unquote_dart_string(self.text(tok))))
            }
            TokenKind::StringStart => {
                let mut parts = Vec::new();
                let start = strip_opening_quote(self.text(tok));
                if !start.is_empty() {
                    parts.push(StrPart::Literal(start));
                }
                self.pos += 1;
                while let Some(t) = self.bump() {
                    match t.kind {
                        TokenKind::InterpSimple => {
                            if let Some(id) = self.bump() {
                                if id.kind == TokenKind::Ident {
                                    parts.push(StrPart::Var(self.text(id).to_string()));
                                }
                            }
                        }
                        TokenKind::InterpStart => {
                            // Support `${var}`, `${var + n}`, `${var - n}`
                            let first = self.peek();
                            let second = self.peek_at(1);
                            let third = self.peek_at(2);
                            if let (Some(f), Some(s), Some(th)) = (first, second, third) {
                                if f.kind == TokenKind::Ident
                                    && s.kind == TokenKind::Plus
                                    && th.kind == TokenKind::Number
                                {
                                    if let Ok(d) = self.text(th).replace('_', "").parse::<f64>() {
                                        parts.push(StrPart::AddVar(self.text(f).to_string(), d));
                                        self.pos += 3;
                                    }
                                } else if f.kind == TokenKind::Ident
                                    && s.kind == TokenKind::Minus
                                    && th.kind == TokenKind::Number
                                {
                                    if let Ok(d) = self.text(th).replace('_', "").parse::<f64>() {
                                        parts.push(StrPart::SubVar(self.text(f).to_string(), d));
                                        self.pos += 3;
                                    }
                                } else if f.kind == TokenKind::Ident {
                                    parts.push(StrPart::Var(self.text(f).to_string()));
                                    self.pos += 1;
                                }
                            }
                            // Consume through InterpEnd
                            while let Some(it) = self.bump() {
                                if it.kind == TokenKind::InterpEnd {
                                    break;
                                }
                            }
                        }
                        TokenKind::StringMid => {
                            let mid = self.text(t).to_string();
                            if !mid.is_empty() {
                                parts.push(StrPart::Literal(mid));
                            }
                        }
                        TokenKind::StringEnd => {
                            let end = strip_closing_quote(self.text(t));
                            if !end.is_empty() {
                                parts.push(StrPart::Literal(end));
                            }
                            break;
                        }
                        _ => {}
                    }
                }
                Some(StrTemplate { parts })
            }
            TokenKind::Ident => {
                let name = self.text(tok).to_string();
                self.pos += 1;
                Some(StrTemplate {
                    parts: vec![StrPart::Var(name)],
                })
            }
            _ => None,
        }
    }

    fn parse_f32(&mut self) -> Option<f32> {
        let neg = self.eat(TokenKind::Minus);
        let tok = self.peek()?;
        if tok.kind != TokenKind::Number {
            return None;
        }
        self.pos += 1;
        let val = self.text(tok).replace('_', "").parse::<f32>().ok()?;
        Some(if neg { -val } else { val })
    }

    fn parse_color(&mut self) -> Option<Color> {
        self.eat_ident("const");
        let tok = self.peek()?;
        if tok.kind != TokenKind::Ident {
            self.skip_arg_value();
            return None;
        }
        let name = self.text(tok);
        if name == "Colors" {
            self.pos += 1;
            if self.eat(TokenKind::Dot) {
                let cname = self.bump().map(|t| self.text(t)).unwrap_or("");
                return Some(named_flutter_color(cname));
            }
            return None;
        }
        if name == "Color" {
            self.pos += 1;
            if self.eat(TokenKind::LParen) {
                if let Some(num) = self.bump() {
                    let s = self.text(num).replace('_', "");
                    let hex_str = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"));
                    if let Some(h) = hex_str {
                        if let Ok(argb) = u32::from_str_radix(h, 16) {
                            let a = ((argb >> 24) & 0xFF) as u8;
                            let r = ((argb >> 16) & 0xFF) as u8;
                            let g = ((argb >> 8) & 0xFF) as u8;
                            let b = (argb & 0xFF) as u8;
                            self.skip_until_rparen();
                            return Some(Color::from_rgba(r, g, b, a));
                        }
                    }
                }
                self.skip_until_rparen();
            }
            return None;
        }
        self.skip_arg_value();
        None
    }

    fn parse_edge_insets(&mut self) -> Option<EdgeInsets> {
        self.eat_ident("const");
        if !self.eat_ident("EdgeInsets") || !self.eat(TokenKind::Dot) {
            self.skip_arg_value();
            return None;
        }
        let method = self.bump().map(|t| self.text(t))?;
        if !self.eat(TokenKind::LParen) {
            return None;
        }
        match method {
            "all" => {
                let v = self.parse_f32().unwrap_or(0.0);
                self.skip_until_rparen();
                Some(EdgeInsets::all(v))
            }
            "symmetric" => {
                let mut h = 0.0f32;
                let mut v = 0.0f32;
                while let Some(arg) = self.next_named_arg() {
                    match arg.as_str() {
                        "horizontal" => h = self.parse_f32().unwrap_or(0.0),
                        "vertical" => v = self.parse_f32().unwrap_or(0.0),
                        _ => self.skip_arg_value(),
                    }
                }
                Some(EdgeInsets::symmetric(h, v))
            }
            "only" => {
                let (mut l, mut t, mut r, mut b) = (0.0, 0.0, 0.0, 0.0);
                while let Some(arg) = self.next_named_arg() {
                    match arg.as_str() {
                        "left" => l = self.parse_f32().unwrap_or(0.0),
                        "top" => t = self.parse_f32().unwrap_or(0.0),
                        "right" => r = self.parse_f32().unwrap_or(0.0),
                        "bottom" => b = self.parse_f32().unwrap_or(0.0),
                        _ => self.skip_arg_value(),
                    }
                }
                Some(EdgeInsets::only(l, t, r, b))
            }
            "fromLTRB" => {
                let l = self.parse_f32().unwrap_or(0.0);
                self.eat(TokenKind::Comma);
                let t = self.parse_f32().unwrap_or(0.0);
                self.eat(TokenKind::Comma);
                let r = self.parse_f32().unwrap_or(0.0);
                self.eat(TokenKind::Comma);
                let b = self.parse_f32().unwrap_or(0.0);
                self.skip_until_rparen();
                Some(EdgeInsets::only(l, t, r, b))
            }
            _ => {
                self.skip_until_rparen();
                Some(EdgeInsets::ZERO)
            }
        }
    }

    fn parse_alignment(&mut self) -> Option<Alignment> {
        if self.eat_ident("Alignment") && self.eat(TokenKind::Dot) {
            let v = self.bump().map(|t| self.text(t)).unwrap_or("");
            return Some(match v {
                "topLeft" => Alignment::TOP_LEFT,
                "topCenter" => Alignment::TOP_CENTER,
                "topRight" => Alignment::TOP_RIGHT,
                "centerLeft" => Alignment::CENTER_LEFT,
                "center" => Alignment::CENTER,
                "centerRight" => Alignment::CENTER_RIGHT,
                "bottomLeft" => Alignment::BOTTOM_LEFT,
                "bottomCenter" => Alignment::BOTTOM_CENTER,
                "bottomRight" => Alignment::BOTTOM_RIGHT,
                _ => Alignment::CENTER,
            });
        }
        self.skip_arg_value();
        None
    }

    fn parse_main_axis_alignment(&mut self) -> Option<MainAxisAlignment> {
        if self.eat_ident("MainAxisAlignment") && self.eat(TokenKind::Dot) {
            let v = self.bump().map(|t| self.text(t)).unwrap_or("");
            return Some(match v {
                "start" => MainAxisAlignment::Start,
                "end" => MainAxisAlignment::End,
                "center" => MainAxisAlignment::Center,
                "spaceBetween" => MainAxisAlignment::SpaceBetween,
                "spaceAround" => MainAxisAlignment::SpaceAround,
                "spaceEvenly" => MainAxisAlignment::SpaceEvenly,
                _ => MainAxisAlignment::Start,
            });
        }
        self.skip_arg_value();
        None
    }

    fn parse_cross_axis_alignment(&mut self) -> Option<CrossAxisAlignment> {
        if self.eat_ident("CrossAxisAlignment") && self.eat(TokenKind::Dot) {
            let v = self.bump().map(|t| self.text(t)).unwrap_or("");
            return Some(match v {
                "start" => CrossAxisAlignment::Start,
                "end" => CrossAxisAlignment::End,
                "center" => CrossAxisAlignment::Center,
                "stretch" => CrossAxisAlignment::Stretch,
                _ => CrossAxisAlignment::Center,
            });
        }
        self.skip_arg_value();
        None
    }

    fn parse_main_axis_size(&mut self) -> Option<MainAxisSize> {
        if self.eat_ident("MainAxisSize") && self.eat(TokenKind::Dot) {
            let v = self.bump().map(|t| self.text(t)).unwrap_or("");
            return Some(match v {
                "min" => MainAxisSize::Min,
                _ => MainAxisSize::Max,
            });
        }
        self.skip_arg_value();
        None
    }

    fn parse_text_align(&mut self) -> Option<TextAlign> {
        if self.eat_ident("TextAlign") && self.eat(TokenKind::Dot) {
            let v = self.bump().map(|t| self.text(t)).unwrap_or("");
            return Some(match v {
                "center" => TextAlign::Center,
                "right" | "end" => TextAlign::Right,
                _ => TextAlign::Left,
            });
        }
        self.skip_arg_value();
        None
    }

    fn parse_axis(&mut self) -> Option<Axis> {
        if self.eat_ident("Axis") && self.eat(TokenKind::Dot) {
            let v = self.bump().map(|t| self.text(t)).unwrap_or("");
            return Some(match v {
                "horizontal" => Axis::Horizontal,
                _ => Axis::Vertical,
            });
        }
        self.skip_arg_value();
        None
    }
}

fn named_flutter_color(name: &str) -> Color {
    match name {
        "white" | "white70" | "white60" => Color::WHITE,
        "black" | "black87" => Color::from_rgb(0x0F, 0x17, 0x2A),
        "black54" => Color::from_rgb(0x47, 0x55, 0x69),
        "red" | "redAccent" => Color::from_rgb(0xEF, 0x44, 0x44),
        "green" | "greenAccent" => Color::from_rgb(0x22, 0xC5, 0x5E),
        "blue" | "blueAccent" => Color::from_rgb(0x25, 0x63, 0xEB),
        "indigo" | "indigoAccent" => Color::INDIGO,
        "amber" | "amberAccent" => Color::from_rgb(0xF5, 0x9E, 0x0B),
        "orange" | "deepOrange" => Color::from_rgb(0xF9, 0x73, 0x16),
        "purple" | "deepPurple" => Color::from_rgb(0x7C, 0x3A, 0xED),
        "grey" | "gray" => Color::from_rgb(0x94, 0xA3, 0xB8),
        "blueGrey" => Color::from_rgb(0x64, 0x74, 0x8B),
        "teal" => Color::from_rgb(0x14, 0xB8, 0xA6),
        "cyan" => Color::from_rgb(0x06, 0xB6, 0xD4),
        "pink" => Color::from_rgb(0xEC, 0x48, 0x99),
        "yellow" => Color::from_rgb(0xEA, 0xB3, 0x08),
        "transparent" => Color::TRANSPARENT,
        _ => Color::INDIGO,
    }
}

fn unquote_dart_string(raw: &str) -> String {
    let raw = raw.strip_prefix('r').unwrap_or(raw);
    let inner = if let Some(s) = raw.strip_prefix("'''").and_then(|s| s.strip_suffix("'''")) {
        s
    } else if let Some(s) = raw.strip_prefix("\"\"\"").and_then(|s| s.strip_suffix("\"\"\"")) {
        s
    } else if let Some(s) = raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        s
    } else if let Some(s) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        s
    } else {
        raw
    };
    unescape_basic(inner)
}

fn strip_opening_quote(raw: &str) -> String {
    let s = raw
        .strip_prefix("'''")
        .or_else(|| raw.strip_prefix("\"\"\""))
        .or_else(|| raw.strip_prefix('\''))
        .or_else(|| raw.strip_prefix('"'))
        .unwrap_or(raw);
    unescape_basic(s)
}

fn strip_closing_quote(raw: &str) -> String {
    let s = raw
        .strip_suffix("'''")
        .or_else(|| raw.strip_suffix("\"\"\""))
        .or_else(|| raw.strip_suffix('\''))
        .or_else(|| raw.strip_suffix('"'))
        .unwrap_or(raw);
    unescape_basic(s)
}

fn unescape_basic(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some('\'') => out.push('\''),
                Some('"') => out.push('"'),
                Some('$') => out.push('$'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Live preview state stored on `Studio` (egui-free so `Studio` remains headless).
pub struct FlutterPreviewState {
    pub host: Option<AppHost>,
    pub source_path: Option<std::path::PathBuf>,
    pub source_hash: u64,
    pub width: u32,
    pub height: u32,
    pub status: String,
    pub unsupported: Vec<UnsupportedWidget>,
    pub render_time_ms: f32,
    pub pixels: Vec<u8>,
    pub pixel_gen: u64,
    pub showing_counter_fallback: bool,
}

impl Default for FlutterPreviewState {
    fn default() -> Self {
        Self::new()
    }
}

impl FlutterPreviewState {
    pub fn new() -> Self {
        Self {
            host: None,
            source_path: None,
            source_hash: 0,
            width: 360,
            height: 520,
            status: "Open a .dart Flutter file or use Counter Demo.".to_string(),
            unsupported: Vec::new(),
            render_time_ms: 0.0,
            pixels: Vec::new(),
            pixel_gen: 0,
            showing_counter_fallback: false,
        }
    }

    pub fn load_demo_counter(&mut self) {
        let host = flutter_render::create_counter_app(self.width, self.height);
        self.host = Some(host);
        self.source_path = None;
        self.source_hash = 0;
        self.unsupported.clear();
        self.showing_counter_fallback = true;
        self.status = "Demo: CounterApp (StatefulWidget)".to_string();
        self.rerender();
    }

    pub fn load_dart_source(&mut self, path: std::path::PathBuf, source: &str) {
        let hash = simple_hash(source);
        if self.source_path.as_deref() == Some(path.as_path())
            && self.source_hash == hash
            && self.host.is_some()
        {
            return;
        }
        self.source_path = Some(path.clone());
        self.source_hash = hash;
        self.showing_counter_fallback = false;
        match parse_dart_preview(source) {
            Ok(plan) => {
                self.status = plan.summary();
                self.unsupported = plan.unsupported.clone();
                self.host = Some(plan.into_app_host(self.width, self.height));
                self.rerender();
            }
            Err(err) => {
                self.host = None;
                self.pixels.clear();
                self.unsupported.clear();
                self.status = err;
                self.pixel_gen = self.pixel_gen.wrapping_add(1);
            }
        }
    }

    pub fn set_size(&mut self, width: u32, height: u32) {
        let w = width.clamp(120, 1280);
        let h = height.clamp(120, 1600);
        if w == self.width && h == self.height {
            return;
        }
        self.width = w;
        self.height = h;
        if let Some(host) = self.host.as_mut() {
            host.set_viewport(w, h);
        }
        self.rerender();
    }

    pub fn tap_at(&mut self, x: f32, y: f32) -> bool {
        let Some(host) = self.host.as_mut() else {
            return false;
        };
        let focused = host.focus_at(x, y);
        let tapped = host.tap_at(x, y);
        if focused || tapped {
            self.rerender();
        }
        focused || tapped
    }

    pub fn scroll_at(&mut self, x: f32, y: f32, dy: f32) -> bool {
        let Some(host) = self.host.as_mut() else {
            return false;
        };
        let changed = host.scroll_at(x, y, dy);
        if changed {
            self.rerender();
        }
        changed
    }

    pub fn input_char(&mut self, ch: char) -> bool {
        let Some(host) = self.host.as_mut() else {
            return false;
        };
        let changed = host.input_char(ch);
        if changed {
            self.rerender();
        }
        changed
    }

    pub fn backspace(&mut self) -> bool {
        let Some(host) = self.host.as_mut() else {
            return false;
        };
        let changed = host.backspace();
        if changed {
            self.rerender();
        }
        changed
    }

    pub fn submit(&mut self) -> bool {
        let Some(host) = self.host.as_mut() else {
            return false;
        };
        let changed = host.submit_focused();
        if changed {
            self.rerender();
        }
        changed
    }

    pub fn rerender(&mut self) {
        let Some(host) = self.host.as_mut() else {
            return;
        };
        let start = std::time::Instant::now();
        let bg = Color::from_rgb(0xF0, 0xF2, 0xF5);
        let fb = host.render(bg);
        self.render_time_ms = start.elapsed().as_secs_f32() * 1000.0;
        self.width = fb.width;
        self.height = fb.height;
        self.pixels = fb.pixels;
        self.pixel_gen = self.pixel_gen.wrapping_add(1);
    }
}

fn simple_hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_stateful_counter_and_handles_button_tap() {
        let src = r#"
import 'package:flutter/material.dart';

class CounterPage extends StatefulWidget {
  @override
  State<CounterPage> createState() => _CounterPageState();
}

class _CounterPageState extends State<CounterPage> {
  int _counter = 0;

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Counter Demo',
      home: Scaffold(
        appBar: AppBar(title: Text('Native Preview')),
        body: Center(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                Text('Count: $_counter', style: const TextStyle(fontSize: 20, fontWeight: FontWeight.bold)),
                const SizedBox(height: 12),
                Row(
                  children: [
                    ElevatedButton(
                      onPressed: () {
                        setState(() {
                          _counter++;
                        });
                      },
                      child: const Text('Increment'),
                    ),
                    TextButton(
                      onPressed: () => setState(() => _counter = 0),
                      child: const Text('Reset'),
                    ),
                  ],
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
"#;
        let plan = parse_dart_preview(src).unwrap();
        assert!(plan.unsupported.is_empty(), "{:?}", plan.unsupported);
        assert_eq!(plan.initial_state.get("_counter"), Some(&DartScalar::Int(0)));

        let mut host = plan.into_app_host(360, 480);
        let texts = host.collect_texts();
        assert!(texts.iter().any(|t| t.contains("Count: 0")), "{texts:?}");
        assert!(host.tap_button("Increment"));
        let _ = host.render(Color::WHITE);
        let texts_after = host.collect_texts();
        assert!(texts_after.iter().any(|t| t.contains("Count: 1")), "{texts_after:?}");
        assert!(host.tap_button("Reset"));
        let _ = host.render(Color::WHITE);
        let texts_reset = host.collect_texts();
        assert!(texts_reset.iter().any(|t| t.contains("Count: 0")), "{texts_reset:?}");
    }

    #[test]
    fn reports_unsupported_widgets_with_line_numbers() {
        let src = r#"
class MyWidget extends StatelessWidget {
  @override
  Widget build(BuildContext context) {
    return Container(
      child: Column(
        children: [
          Text('Before'),
          CustomPainter(painter: null),
        ],
      ),
    );
  }
}
"#;
        let plan = parse_dart_preview(src).unwrap();
        assert_eq!(plan.unsupported.len(), 1);
        assert_eq!(plan.unsupported[0].name, "CustomPainter");
        assert_eq!(plan.unsupported[0].line, 9);
    }

    #[test]
    fn supports_scroll_and_textfield_and_preview_state() {
        let src = r#"
Widget build(BuildContext context) {
  return SingleChildScrollView(
    padding: EdgeInsets.all(8),
    child: ListView(
      children: [
        Text('Line 1'),
        TextField(
          decoration: InputDecoration(labelText: 'Name', hintText: 'Enter name'),
        ),
        Text('Line 2'),
      ],
    ),
  );
}
"#;
        let mut state = FlutterPreviewState::new();
        state.load_dart_source("sample.dart".into(), src);
        assert!(state.host.is_some());
        assert!(!state.pixels.is_empty());
        assert!(state.unsupported.is_empty());
        state.set_size(400, 600);
        assert_eq!(state.width, 400);
        assert_eq!(state.height, 600);
    }
}
