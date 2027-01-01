//! Declarative Flutter-compatible widget descriptions, `StatelessWidget` /
//! `StatefulWidget` traits, and `BuildContext`.

use std::any::Any;
use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use crate::color::{Color, LinearGradient};
use crate::geometry::{Alignment, EdgeInsets, Size};

/// Unique identifier assigned to a mounted element node in an `AppHost`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ElementId(pub u64);

/// Optional identity key used during element reconciliation alongside `widget_type`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key(pub String);

impl Key {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for Key {
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}

impl From<String> for Key {
    fn from(s: String) -> Self {
        Self::new(s)
    }
}

/// Primary layout or scrolling axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Axis {
    #[default]
    Vertical,
    Horizontal,
}

/// How children should be placed along the main axis of a `Row` or `Column`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MainAxisAlignment {
    #[default]
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

/// How children should be aligned along the cross axis of a `Row` or `Column`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CrossAxisAlignment {
    Start,
    #[default]
    Center,
    End,
    Stretch,
}

/// How much space a `Row` or `Column` should occupy on its main axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MainAxisSize {
    Min,
    #[default]
    Max,
}

/// Horizontal text alignment within a `Text` widget's layout box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Basic theme and media metrics exposed via `BuildContext`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeData {
    pub primary_color: Color,
    pub background_color: Color,
    pub surface_color: Color,
    pub text_color: Color,
    pub brightness_dark: bool,
    pub device_pixel_ratio: f32,
}

impl Default for ThemeData {
    fn default() -> Self {
        Self {
            primary_color: Color::INDIGO,
            background_color: Color::from_rgb(0xF5, 0xF7, 0xFA),
            surface_color: Color::WHITE,
            text_color: Color::from_rgb(0x1E, 0x24, 0x30),
            brightness_dark: false,
            device_pixel_ratio: 1.0,
        }
    }
}

/// Queued `(stateful_element_id, action_name)` event produced by widget callbacks.
pub type ActionQueue = Rc<RefCell<Vec<(ElementId, String)>>>;

/// Read-only context supplied to `StatelessWidget::build` and `State::build`.
#[derive(Clone)]
pub struct BuildContext {
    pub size: Size,
    pub theme: ThemeData,
    scope_id: ElementId,
    actions: ActionQueue,
}

impl fmt::Debug for BuildContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BuildContext")
            .field("size", &self.size)
            .field("theme", &self.theme)
            .field("scope_id", &self.scope_id)
            .finish()
    }
}

impl BuildContext {
    pub fn new(size: Size, theme: ThemeData, scope_id: ElementId, actions: ActionQueue) -> Self {
        Self {
            size,
            theme,
            scope_id,
            actions,
        }
    }

    /// Creates a child context pointing to a nested `StatefulElement` scope.
    pub(crate) fn with_scope(&self, scope_id: ElementId) -> Self {
        Self {
            size: self.size,
            theme: self.theme,
            scope_id,
            actions: Rc::clone(&self.actions),
        }
    }

    /// Returns the `ElementId` of the nearest enclosing `StatefulElement`.
    #[inline]
    pub fn scope_id(&self) -> ElementId {
        self.scope_id
    }

    /// Immediately enqueues a named action targeting the enclosing `StatefulElement`.
    pub fn emit(&self, action: impl Into<String>) {
        self.actions.borrow_mut().push((self.scope_id, action.into()));
    }

    /// Returns a reusable callback closure that dispatches `action` to the
    /// enclosing `StatefulElement` when invoked.
    pub fn dispatch(&self, action: impl Into<String>) -> Rc<dyn Fn()> {
        let queue = Rc::clone(&self.actions);
        let scope = self.scope_id;
        let name = action.into();
        Rc::new(move || {
            queue.borrow_mut().push((scope, name.clone()));
        })
    }

    /// Returns a reusable text callback that dispatches `format!("{prefix}{value}")`
    /// to the enclosing `StatefulElement` whenever a `TextField` changes or submits.
    pub fn dispatch_value(&self, prefix: impl Into<String>) -> TextCallback {
        let queue = Rc::clone(&self.actions);
        let scope = self.scope_id;
        let pfx = prefix.into();
        Rc::new(move |val: &str| {
            queue
                .borrow_mut()
                .push((scope, format!("{pfx}{val}")));
        })
    }
}

/// A widget that describes part of the user interface without mutable state.
pub trait StatelessWidget: Any {
    fn key(&self) -> Option<&Key> {
        None
    }

    fn type_name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    fn build(&self, ctx: &BuildContext) -> Widget;
}

/// A widget paired with a long-lived `State` object owned by its `StatefulElement`.
pub trait StatefulWidget: Any {
    fn key(&self) -> Option<&Key> {
        None
    }

    fn type_name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    fn create_state(&self) -> Box<dyn State>;
}

/// Mutable state preserved across rebuilds of its owning `StatefulElement`.
pub trait State: Any {
    /// Called once when the state is first mounted into the element tree.
    fn init_state(&mut self) {}

    /// Called when the parent rebuilds with a matching `StatefulWidget`.
    fn did_update_widget(&mut self, _widget: &dyn StatefulWidget) {}

    /// Called when the owning element is removed from the tree.
    fn dispose(&mut self) {}

    /// Handles a dispatched action (e.g. from `ctx.dispatch(...)`).
    /// Return `true` to mark the owning element dirty and trigger a rebuild.
    fn on_action(&mut self, _action: &str) -> bool {
        false
    }

    /// Describes the widget subtree for the current state.
    fn build(&self, ctx: &BuildContext) -> Widget;

    /// Downcast support for inspecting state in tests or host tooling.
    fn as_any(&self) -> &dyn Any;

    /// Mutable downcast support for updating state in tests or host tooling.
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

/// Type-erased button press callback.
pub type ButtonCallback = Rc<dyn Fn()>;

/// Type-erased text change/submit callback.
pub type TextCallback = Rc<dyn Fn(&str)>;

/// Unified widget description enum representing built-in and custom widgets.
#[derive(Clone)]
pub enum Widget {
    Text(Text),
    Container(Container),
    Padding(Padding),
    Center(Center),
    Align(Align),
    SizedBox(SizedBox),
    Row(Row),
    Column(Column),
    Expanded(Expanded),
    Button(Button),
    Opacity(Opacity),
    Transform(Transform),
    SingleChildScrollView(SingleChildScrollView),
    ListView(ListView),
    TextField(TextField),
    Stateless(Rc<dyn StatelessWidget>),
    Stateful(Rc<dyn StatefulWidget>),
}

impl fmt::Debug for Widget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(w) => f.debug_tuple("Text").field(&w.text).finish(),
            Self::Container(w) => f.debug_tuple("Container").field(&w.key).finish(),
            Self::Padding(w) => f.debug_tuple("Padding").field(&w.padding).finish(),
            Self::Center(_) => f.write_str("Center"),
            Self::Align(w) => f.debug_tuple("Align").field(&w.alignment).finish(),
            Self::SizedBox(w) => f
                .debug_struct("SizedBox")
                .field("width", &w.width)
                .field("height", &w.height)
                .finish(),
            Self::Row(w) => f.debug_tuple("Row").field(&w.children.len()).finish(),
            Self::Column(w) => f.debug_tuple("Column").field(&w.children.len()).finish(),
            Self::Expanded(w) => f.debug_tuple("Expanded").field(&w.flex).finish(),
            Self::Button(w) => f.debug_tuple("Button").field(&w.label).finish(),
            Self::Opacity(w) => f.debug_tuple("Opacity").field(&w.opacity).finish(),
            Self::Transform(w) => f
                .debug_struct("Transform")
                .field("dx", &w.dx)
                .field("dy", &w.dy)
                .finish(),
            Self::SingleChildScrollView(w) => f
                .debug_struct("SingleChildScrollView")
                .field("axis", &w.axis)
                .field("scroll_offset", &w.scroll_offset)
                .finish(),
            Self::ListView(w) => f
                .debug_struct("ListView")
                .field("axis", &w.axis)
                .field("children", &w.children.len())
                .field("scroll_offset", &w.scroll_offset)
                .finish(),
            Self::TextField(w) => f
                .debug_struct("TextField")
                .field("value", &w.value)
                .field("placeholder", &w.placeholder)
                .field("focused", &w.focused)
                .finish(),
            Self::Stateless(w) => f.debug_tuple("Stateless").field(&w.type_name()).finish(),
            Self::Stateful(w) => f.debug_tuple("Stateful").field(&w.type_name()).finish(),
        }
    }
}

impl Widget {
    pub fn widget_type(&self) -> &'static str {
        match self {
            Self::Text(_) => "Text",
            Self::Container(_) => "Container",
            Self::Padding(_) => "Padding",
            Self::Center(_) => "Center",
            Self::Align(_) => "Align",
            Self::SizedBox(_) => "SizedBox",
            Self::Row(_) => "Row",
            Self::Column(_) => "Column",
            Self::Expanded(_) => "Expanded",
            Self::Button(_) => "Button",
            Self::Opacity(_) => "Opacity",
            Self::Transform(_) => "Transform",
            Self::SingleChildScrollView(_) => "SingleChildScrollView",
            Self::ListView(_) => "ListView",
            Self::TextField(_) => "TextField",
            Self::Stateless(w) => w.type_name(),
            Self::Stateful(w) => w.type_name(),
        }
    }

    pub fn key(&self) -> Option<&Key> {
        match self {
            Self::Text(w) => w.key.as_ref(),
            Self::Container(w) => w.key.as_ref(),
            Self::Padding(w) => w.key.as_ref(),
            Self::Center(w) => w.key.as_ref(),
            Self::Align(w) => w.key.as_ref(),
            Self::SizedBox(w) => w.key.as_ref(),
            Self::Row(w) => w.key.as_ref(),
            Self::Column(w) => w.key.as_ref(),
            Self::Expanded(w) => w.key.as_ref(),
            Self::Button(w) => w.key.as_ref(),
            Self::Opacity(w) => w.key.as_ref(),
            Self::Transform(w) => w.key.as_ref(),
            Self::SingleChildScrollView(w) => w.key.as_ref(),
            Self::ListView(w) => w.key.as_ref(),
            Self::TextField(w) => w.key.as_ref(),
            Self::Stateless(w) => w.key(),
            Self::Stateful(w) => w.key(),
        }
    }

    pub fn stateless<W: StatelessWidget>(widget: W) -> Self {
        Self::Stateless(Rc::new(widget))
    }

    pub fn stateful<W: StatefulWidget>(widget: W) -> Self {
        Self::Stateful(Rc::new(widget))
    }

    /// Returns static child widgets owned directly by structural built-in widgets.
    pub(crate) fn direct_children(&self) -> Vec<Widget> {
        match self {
            Self::Container(w) => w.child.iter().map(|c| (**c).clone()).collect(),
            Self::Padding(w) => vec![(*w.child).clone()],
            Self::Center(w) => vec![(*w.child).clone()],
            Self::Align(w) => vec![(*w.child).clone()],
            Self::SizedBox(w) => w.child.iter().map(|c| (**c).clone()).collect(),
            Self::Expanded(w) => vec![(*w.child).clone()],
            Self::Opacity(w) => vec![(*w.child).clone()],
            Self::Transform(w) => vec![(*w.child).clone()],
            Self::SingleChildScrollView(w) => vec![(*w.child).clone()],
            Self::Row(w) => w.children.clone(),
            Self::Column(w) => w.children.clone(),
            Self::ListView(w) => w.children.clone(),
            Self::Text(_)
            | Self::Button(_)
            | Self::TextField(_)
            | Self::Stateless(_)
            | Self::Stateful(_) => Vec::new(),
        }
    }
}

/// Displays a string of text with integer-scaled bitmap glyph rendering.
#[derive(Debug, Clone)]
pub struct Text {
    pub key: Option<Key>,
    pub text: String,
    pub font_size: f32,
    pub color: Color,
    pub bold: bool,
    pub align: TextAlign,
}

impl Text {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            key: None,
            text: text.into(),
            font_size: 14.0,
            color: Color::BLACK,
            bold: false,
            align: TextAlign::Left,
        }
    }

    pub fn key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn font_size(mut self, font_size: f32) -> Self {
        self.font_size = font_size;
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    pub fn bold(mut self, bold: bool) -> Self {
        self.bold = bold;
        self
    }

    pub fn align(mut self, align: TextAlign) -> Self {
        self.align = align;
        self
    }
}

impl From<Text> for Widget {
    fn from(w: Text) -> Self {
        Widget::Text(w)
    }
}

/// Combines painting, sizing, border, margin, and padding around an optional child.
#[derive(Debug, Clone)]
pub struct Container {
    pub key: Option<Key>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub color: Option<Color>,
    pub gradient: Option<LinearGradient>,
    pub padding: EdgeInsets,
    pub margin: EdgeInsets,
    pub border_color: Option<Color>,
    pub border_width: f32,
    pub border_radius: f32,
    pub child: Option<Box<Widget>>,
}

impl Default for Container {
    fn default() -> Self {
        Self::new()
    }
}

impl Container {
    pub fn new() -> Self {
        Self {
            key: None,
            width: None,
            height: None,
            color: None,
            gradient: None,
            padding: EdgeInsets::ZERO,
            margin: EdgeInsets::ZERO,
            border_color: None,
            border_width: 0.0,
            border_radius: 0.0,
            child: None,
        }
    }

    pub fn key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    pub fn gradient(mut self, gradient: LinearGradient) -> Self {
        self.gradient = Some(gradient);
        self
    }

    pub fn padding(mut self, padding: EdgeInsets) -> Self {
        self.padding = padding;
        self
    }

    pub fn margin(mut self, margin: EdgeInsets) -> Self {
        self.margin = margin;
        self
    }

    pub fn border(mut self, color: Color, width: f32) -> Self {
        self.border_color = Some(color);
        self.border_width = width.max(0.0);
        self
    }

    pub fn border_radius(mut self, radius: f32) -> Self {
        self.border_radius = radius.max(0.0);
        self
    }

    pub fn child(mut self, child: impl Into<Widget>) -> Self {
        self.child = Some(Box::new(child.into()));
        self
    }
}

impl From<Container> for Widget {
    fn from(w: Container) -> Self {
        Widget::Container(w)
    }
}

/// Insets its child by the given `EdgeInsets`.
#[derive(Debug, Clone)]
pub struct Padding {
    pub key: Option<Key>,
    pub padding: EdgeInsets,
    pub child: Box<Widget>,
}

impl Padding {
    pub fn new(padding: EdgeInsets, child: impl Into<Widget>) -> Self {
        Self {
            key: None,
            padding,
            child: Box::new(child.into()),
        }
    }

    pub fn key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }
}

impl From<Padding> for Widget {
    fn from(w: Padding) -> Self {
        Widget::Padding(w)
    }
}

/// Centers its child within the available space.
#[derive(Debug, Clone)]
pub struct Center {
    pub key: Option<Key>,
    pub child: Box<Widget>,
}

impl Center {
    pub fn new(child: impl Into<Widget>) -> Self {
        Self {
            key: None,
            child: Box::new(child.into()),
        }
    }

    pub fn key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }
}

impl From<Center> for Widget {
    fn from(w: Center) -> Self {
        Widget::Center(w)
    }
}

/// Positions its child within itself according to `alignment`.
#[derive(Debug, Clone)]
pub struct Align {
    pub key: Option<Key>,
    pub alignment: Alignment,
    pub child: Box<Widget>,
}

impl Align {
    pub fn new(alignment: Alignment, child: impl Into<Widget>) -> Self {
        Self {
            key: None,
            alignment,
            child: Box::new(child.into()),
        }
    }

    pub fn key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }
}

impl From<Align> for Widget {
    fn from(w: Align) -> Self {
        Widget::Align(w)
    }
}

/// A box with optional explicit width and/or height.
#[derive(Debug, Clone)]
pub struct SizedBox {
    pub key: Option<Key>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub child: Option<Box<Widget>>,
}

impl SizedBox {
    pub fn new(width: Option<f32>, height: Option<f32>) -> Self {
        Self {
            key: None,
            width,
            height,
            child: None,
        }
    }

    pub fn size(width: f32, height: f32) -> Self {
        Self::new(Some(width), Some(height))
    }

    pub fn width(width: f32) -> Self {
        Self::new(Some(width), None)
    }

    pub fn height(height: f32) -> Self {
        Self::new(None, Some(height))
    }

    pub fn shrink() -> Self {
        Self::new(Some(0.0), Some(0.0))
    }

    pub fn key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn child(mut self, child: impl Into<Widget>) -> Self {
        self.child = Some(Box::new(child.into()));
        self
    }
}

impl From<SizedBox> for Widget {
    fn from(w: SizedBox) -> Self {
        Widget::SizedBox(w)
    }
}

/// Lays out children horizontally.
#[derive(Debug, Clone)]
pub struct Row {
    pub key: Option<Key>,
    pub main_axis_alignment: MainAxisAlignment,
    pub cross_axis_alignment: CrossAxisAlignment,
    pub main_axis_size: MainAxisSize,
    pub spacing: f32,
    pub children: Vec<Widget>,
}

impl Row {
    pub fn new(children: Vec<Widget>) -> Self {
        Self {
            key: None,
            main_axis_alignment: MainAxisAlignment::Start,
            cross_axis_alignment: CrossAxisAlignment::Center,
            main_axis_size: MainAxisSize::Max,
            spacing: 0.0,
            children,
        }
    }

    pub fn key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn main_axis_alignment(mut self, alignment: MainAxisAlignment) -> Self {
        self.main_axis_alignment = alignment;
        self
    }

    pub fn cross_axis_alignment(mut self, alignment: CrossAxisAlignment) -> Self {
        self.cross_axis_alignment = alignment;
        self
    }

    pub fn main_axis_size(mut self, size: MainAxisSize) -> Self {
        self.main_axis_size = size;
        self
    }

    pub fn spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing.max(0.0);
        self
    }
}

impl From<Row> for Widget {
    fn from(w: Row) -> Self {
        Widget::Row(w)
    }
}

/// Lays out children vertically.
#[derive(Debug, Clone)]
pub struct Column {
    pub key: Option<Key>,
    pub main_axis_alignment: MainAxisAlignment,
    pub cross_axis_alignment: CrossAxisAlignment,
    pub main_axis_size: MainAxisSize,
    pub spacing: f32,
    pub children: Vec<Widget>,
}

impl Column {
    pub fn new(children: Vec<Widget>) -> Self {
        Self {
            key: None,
            main_axis_alignment: MainAxisAlignment::Start,
            cross_axis_alignment: CrossAxisAlignment::Center,
            main_axis_size: MainAxisSize::Max,
            spacing: 0.0,
            children,
        }
    }

    pub fn key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn main_axis_alignment(mut self, alignment: MainAxisAlignment) -> Self {
        self.main_axis_alignment = alignment;
        self
    }

    pub fn cross_axis_alignment(mut self, alignment: CrossAxisAlignment) -> Self {
        self.cross_axis_alignment = alignment;
        self
    }

    pub fn main_axis_size(mut self, size: MainAxisSize) -> Self {
        self.main_axis_size = size;
        self
    }

    pub fn spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing.max(0.0);
        self
    }
}

impl From<Column> for Widget {
    fn from(w: Column) -> Self {
        Widget::Column(w)
    }
}

/// Expands a child of a `Row` or `Column` to fill available space proportionally to `flex`.
#[derive(Debug, Clone)]
pub struct Expanded {
    pub key: Option<Key>,
    pub flex: u32,
    pub child: Box<Widget>,
}

impl Expanded {
    pub fn new(flex: u32, child: impl Into<Widget>) -> Self {
        Self {
            key: None,
            flex: flex.max(1),
            child: Box::new(child.into()),
        }
    }

    pub fn key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }
}

impl From<Expanded> for Widget {
    fn from(w: Expanded) -> Self {
        Widget::Expanded(w)
    }
}

/// Interactive rounded button widget with label and optional press callback.
#[derive(Clone)]
pub struct Button {
    pub key: Option<Key>,
    pub label: String,
    pub background: Color,
    pub foreground: Color,
    pub padding: EdgeInsets,
    pub border_radius: f32,
    pub font_size: f32,
    pub on_pressed: Option<ButtonCallback>,
}

impl fmt::Debug for Button {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Button")
            .field("key", &self.key)
            .field("label", &self.label)
            .field("background", &self.background)
            .field("foreground", &self.foreground)
            .field("padding", &self.padding)
            .field("border_radius", &self.border_radius)
            .field("has_callback", &self.on_pressed.is_some())
            .finish()
    }
}

impl Button {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            key: None,
            label: label.into(),
            background: Color::INDIGO,
            foreground: Color::WHITE,
            padding: EdgeInsets::symmetric(16.0, 10.0),
            border_radius: 8.0,
            font_size: 14.0,
            on_pressed: None,
        }
    }

    pub fn key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn background(mut self, color: Color) -> Self {
        self.background = color;
        self
    }

    pub fn foreground(mut self, color: Color) -> Self {
        self.foreground = color;
        self
    }

    pub fn padding(mut self, padding: EdgeInsets) -> Self {
        self.padding = padding;
        self
    }

    pub fn border_radius(mut self, radius: f32) -> Self {
        self.border_radius = radius.max(0.0);
        self
    }

    pub fn font_size(mut self, font_size: f32) -> Self {
        self.font_size = font_size;
        self
    }

    pub fn on_pressed(mut self, callback: ButtonCallback) -> Self {
        self.on_pressed = Some(callback);
        self
    }

    pub fn on_press_fn<F: Fn() + 'static>(mut self, f: F) -> Self {
        self.on_pressed = Some(Rc::new(f));
        self
    }
}

impl From<Button> for Widget {
    fn from(w: Button) -> Self {
        Widget::Button(w)
    }
}

/// Applies uniform alpha opacity (`0.0..=1.0`) to its child subtree using an
/// offscreen layer composite.
#[derive(Debug, Clone)]
pub struct Opacity {
    pub key: Option<Key>,
    pub opacity: f32,
    pub child: Box<Widget>,
}

impl Opacity {
    pub fn new(opacity: f32, child: impl Into<Widget>) -> Self {
        let clamped = if opacity.is_nan() {
            0.0
        } else {
            opacity.clamp(0.0, 1.0)
        };
        Self {
            key: None,
            opacity: clamped,
            child: Box::new(child.into()),
        }
    }

    pub fn key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }
}

impl From<Opacity> for Widget {
    fn from(w: Opacity) -> Self {
        Widget::Opacity(w)
    }
}

/// Translates its child subtree by `(dx, dy)` logical pixels without affecting
/// sibling layout bounds.
#[derive(Debug, Clone)]
pub struct Transform {
    pub key: Option<Key>,
    pub dx: f32,
    pub dy: f32,
    pub child: Box<Widget>,
}

impl Transform {
    pub fn translate(dx: f32, dy: f32, child: impl Into<Widget>) -> Self {
        Self {
            key: None,
            dx,
            dy,
            child: Box::new(child.into()),
        }
    }

    pub fn key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }
}

impl From<Transform> for Widget {
    fn from(w: Transform) -> Self {
        Widget::Transform(w)
    }
}

/// Scrollable viewport wrapping a single child along `Vertical` or `Horizontal` axis.
#[derive(Debug, Clone)]
pub struct SingleChildScrollView {
    pub key: Option<Key>,
    pub axis: Axis,
    pub scroll_offset: f32,
    pub max_scroll: Option<f32>,
    pub viewport_width: Option<f32>,
    pub viewport_height: Option<f32>,
    pub padding: EdgeInsets,
    pub show_scrollbar: bool,
    pub child: Box<Widget>,
}

impl SingleChildScrollView {
    pub fn new(child: impl Into<Widget>) -> Self {
        Self {
            key: None,
            axis: Axis::Vertical,
            scroll_offset: 0.0,
            max_scroll: None,
            viewport_width: None,
            viewport_height: None,
            padding: EdgeInsets::ZERO,
            show_scrollbar: true,
            child: Box::new(child.into()),
        }
    }

    pub fn key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn axis(mut self, axis: Axis) -> Self {
        self.axis = axis;
        self
    }

    pub fn scroll_offset(mut self, offset: f32) -> Self {
        self.scroll_offset = offset.max(0.0);
        self
    }

    pub fn max_scroll(mut self, max_scroll: f32) -> Self {
        self.max_scroll = Some(max_scroll.max(0.0));
        self
    }

    pub fn viewport_height(mut self, height: f32) -> Self {
        self.viewport_height = Some(height.max(0.0));
        self
    }

    pub fn viewport_width(mut self, width: f32) -> Self {
        self.viewport_width = Some(width.max(0.0));
        self
    }

    pub fn padding(mut self, padding: EdgeInsets) -> Self {
        self.padding = padding;
        self
    }

    pub fn show_scrollbar(mut self, show: bool) -> Self {
        self.show_scrollbar = show;
        self
    }
}

impl From<SingleChildScrollView> for Widget {
    fn from(w: SingleChildScrollView) -> Self {
        Widget::SingleChildScrollView(w)
    }
}

/// Scrollable linear list of child widgets with clipping and optional scrollbar.
#[derive(Debug, Clone)]
pub struct ListView {
    pub key: Option<Key>,
    pub axis: Axis,
    pub scroll_offset: f32,
    pub max_scroll: Option<f32>,
    pub viewport_width: Option<f32>,
    pub viewport_height: Option<f32>,
    pub spacing: f32,
    pub padding: EdgeInsets,
    pub item_extent: Option<f32>,
    pub show_scrollbar: bool,
    pub children: Vec<Widget>,
}

impl ListView {
    pub fn new(children: Vec<Widget>) -> Self {
        Self {
            key: None,
            axis: Axis::Vertical,
            scroll_offset: 0.0,
            max_scroll: None,
            viewport_width: None,
            viewport_height: None,
            spacing: 0.0,
            padding: EdgeInsets::ZERO,
            item_extent: None,
            show_scrollbar: true,
            children,
        }
    }

    pub fn key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn axis(mut self, axis: Axis) -> Self {
        self.axis = axis;
        self
    }

    pub fn scroll_offset(mut self, offset: f32) -> Self {
        self.scroll_offset = offset.max(0.0);
        self
    }

    pub fn max_scroll(mut self, max_scroll: f32) -> Self {
        self.max_scroll = Some(max_scroll.max(0.0));
        self
    }

    pub fn viewport_height(mut self, height: f32) -> Self {
        self.viewport_height = Some(height.max(0.0));
        self
    }

    pub fn viewport_width(mut self, width: f32) -> Self {
        self.viewport_width = Some(width.max(0.0));
        self
    }

    pub fn spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing.max(0.0);
        self
    }

    pub fn padding(mut self, padding: EdgeInsets) -> Self {
        self.padding = padding;
        self
    }

    pub fn item_extent(mut self, extent: f32) -> Self {
        self.item_extent = Some(extent.max(0.0));
        self
    }

    pub fn show_scrollbar(mut self, show: bool) -> Self {
        self.show_scrollbar = show;
        self
    }
}

impl From<ListView> for Widget {
    fn from(w: ListView) -> Self {
        Widget::ListView(w)
    }
}

/// Single-line interactive text input widget with label/placeholder, focus
/// border highlight, and caret indicator.
#[derive(Clone)]
pub struct TextField {
    pub key: Option<Key>,
    pub label: Option<String>,
    pub value: String,
    pub placeholder: String,
    pub focused: bool,
    pub font_size: f32,
    pub width: Option<f32>,
    pub padding: EdgeInsets,
    pub border_radius: f32,
    pub text_color: Color,
    pub placeholder_color: Color,
    pub label_color: Color,
    pub background: Color,
    pub border_color: Color,
    pub focused_border_color: Color,
    pub caret_color: Color,
    pub on_changed: Option<TextCallback>,
    pub on_submitted: Option<TextCallback>,
}

impl fmt::Debug for TextField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextField")
            .field("key", &self.key)
            .field("label", &self.label)
            .field("value", &self.value)
            .field("placeholder", &self.placeholder)
            .field("focused", &self.focused)
            .field("font_size", &self.font_size)
            .field("width", &self.width)
            .field("has_on_changed", &self.on_changed.is_some())
            .field("has_on_submitted", &self.on_submitted.is_some())
            .finish()
    }
}

impl Default for TextField {
    fn default() -> Self {
        Self::new()
    }
}

impl TextField {
    pub fn new() -> Self {
        Self {
            key: None,
            label: None,
            value: String::new(),
            placeholder: String::new(),
            focused: false,
            font_size: 14.0,
            width: None,
            padding: EdgeInsets::symmetric(10.0, 8.0),
            border_radius: 6.0,
            text_color: Color::from_rgb(0x1E, 0x24, 0x30),
            placeholder_color: Color::from_rgb(0x90, 0x99, 0xA8),
            label_color: Color::from_rgb(0x45, 0x5A, 0x64),
            background: Color::WHITE,
            border_color: Color::from_rgb(0xC5, 0xCA, 0xD5),
            focused_border_color: Color::INDIGO,
            caret_color: Color::INDIGO,
            on_changed: None,
            on_submitted: None,
        }
    }

    pub fn key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn font_size(mut self, font_size: f32) -> Self {
        self.font_size = font_size;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width.max(0.0));
        self
    }

    pub fn padding(mut self, padding: EdgeInsets) -> Self {
        self.padding = padding;
        self
    }

    pub fn border_radius(mut self, radius: f32) -> Self {
        self.border_radius = radius.max(0.0);
        self
    }

    pub fn text_color(mut self, color: Color) -> Self {
        self.text_color = color;
        self
    }

    pub fn placeholder_color(mut self, color: Color) -> Self {
        self.placeholder_color = color;
        self
    }

    pub fn label_color(mut self, color: Color) -> Self {
        self.label_color = color;
        self
    }

    pub fn background(mut self, color: Color) -> Self {
        self.background = color;
        self
    }

    pub fn border_color(mut self, color: Color) -> Self {
        self.border_color = color;
        self
    }

    pub fn focused_border_color(mut self, color: Color) -> Self {
        self.focused_border_color = color;
        self
    }

    pub fn caret_color(mut self, color: Color) -> Self {
        self.caret_color = color;
        self
    }

    pub fn on_changed(mut self, callback: TextCallback) -> Self {
        self.on_changed = Some(callback);
        self
    }

    pub fn on_changed_fn<F: Fn(&str) + 'static>(mut self, f: F) -> Self {
        self.on_changed = Some(Rc::new(f));
        self
    }

    pub fn on_submitted(mut self, callback: TextCallback) -> Self {
        self.on_submitted = Some(callback);
        self
    }

    pub fn on_submitted_fn<F: Fn(&str) + 'static>(mut self, f: F) -> Self {
        self.on_submitted = Some(Rc::new(f));
        self
    }
}

impl From<TextField> for Widget {
    fn from(w: TextField) -> Self {
        Widget::TextField(w)
    }
}
