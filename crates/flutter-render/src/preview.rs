//! Controlled Flutter-compatible preview fixture (`CounterApp`) and honest
//! compatibility metadata.

use crate::color::{Color, LinearGradient};
use crate::element::AppHost;
use crate::geometry::{Alignment, EdgeInsets};
use crate::widget::{
    BuildContext, Button, Center, Column, Container, CrossAxisAlignment, Expanded, Key,
    MainAxisAlignment, MainAxisSize, Row, SizedBox, State, StatefulWidget, Text, TextAlign, Widget,
};

/// Built-in widget types supported by `flutter-render`.
pub const SUPPORTED_WIDGETS: &[&str] = &[
    "Text",
    "Container",
    "Padding",
    "Center",
    "Align",
    "SizedBox",
    "Row",
    "Column",
    "Expanded",
    "Button",
    "Opacity",
    "Transform",
    "SingleChildScrollView",
    "ListView",
    "TextField",
    "StatelessWidget",
    "StatefulWidget",
];

/// Honest list of current scope boundaries and unsupported Flutter features.
pub const LIMITATIONS: &[&str] = &[
    "Renders Rust-authored widget descriptions and declarative WidgetSpec JSON payloads only; does not execute the full arbitrary Dart Flutter engine.",
    "Uses a built-in 5x7 bitmap font (printable ASCII 32..=126 plus 10 UI Unicode symbols) with bilinear+smoothstep upsampling for scaled text; no TrueType/OpenType shaping, kerning, or full Unicode scripts.",
    "Single-threaded CPU software rasterizer; does not integrate Skia, Impeller, or GPU shaders.",
    "TextField supports single-line editing, focus, caret, and submit only (no cursor movement, selection, clipboard, IME, or multi-line wrapping).",
    "No physics-based overscroll/fling curves, gesture arena beyond button tap/scroll/focus hit-testing, routing, platform channels, or full Material/Cupertino component catalog.",
];

/// Controlled counter fixture demonstrating `StatefulWidget`, `Column`, `Center`,
/// `Container`, `Text`, `Row`, `Expanded`, and interactive `Button` widgets.
#[derive(Debug, Clone)]
pub struct CounterApp {
    pub key: Option<Key>,
    pub initial_count: i64,
}

impl Default for CounterApp {
    fn default() -> Self {
        Self::new(0)
    }
}

impl CounterApp {
    pub fn new(initial_count: i64) -> Self {
        Self {
            key: Some(Key::new("counter_app")),
            initial_count,
        }
    }
}

impl StatefulWidget for CounterApp {
    fn key(&self) -> Option<&Key> {
        self.key.as_ref()
    }

    fn create_state(&self) -> Box<dyn State> {
        Box::new(CounterState {
            count: self.initial_count,
        })
    }
}

/// Long-lived state owned by `CounterApp`'s `StatefulElement`.
#[derive(Debug, Clone)]
pub struct CounterState {
    pub count: i64,
}

impl State for CounterState {
    fn on_action(&mut self, action: &str) -> bool {
        match action {
            "increment" => {
                self.count += 1;
                true
            }
            "reset" => {
                if self.count != 0 {
                    self.count = 0;
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    fn build(&self, ctx: &BuildContext) -> Widget {
        let card_gradient = LinearGradient::new(
            vec![
                Color::from_rgb(0xFF, 0xFF, 0xFF),
                Color::from_rgb(0xEE, 0xF2, 0xFF),
            ],
            Alignment::TOP_LEFT,
            Alignment::BOTTOM_RIGHT,
        );

        let card = Container::new()
            .key("counter_card")
            .width(300.0)
            .padding(EdgeInsets::all(20.0))
            .gradient(card_gradient)
            .border(Color::from_rgb(0xC5, 0xCA, 0xE9), 2.0)
            .border_radius(16.0)
            .child(
                Column::new(vec![
                    Text::new("Flutter Rust Preview")
                        .key("title")
                        .font_size(14.0)
                        .color(Color::INDIGO)
                        .bold(true)
                        .align(TextAlign::Center)
                        .into(),
                    SizedBox::height(12.0).into(),
                    Text::new(format!("Count: {}", self.count))
                        .key("count_text")
                        .font_size(21.0)
                        .color(ctx.theme.text_color)
                        .bold(true)
                        .align(TextAlign::Center)
                        .into(),
                    SizedBox::height(18.0).into(),
                    Row::new(vec![
                        Expanded::new(
                            1,
                            Button::new("Increment")
                                .key("increment_btn")
                                .background(Color::INDIGO)
                                .foreground(Color::WHITE)
                                .padding(EdgeInsets::symmetric(12.0, 10.0))
                                .border_radius(8.0)
                                .font_size(14.0)
                                .on_pressed(ctx.dispatch("increment")),
                        )
                        .into(),
                        Expanded::new(
                            1,
                            Button::new("Reset")
                                .key("reset_btn")
                                .background(Color::from_rgb(0x45, 0x5A, 0x64))
                                .foreground(Color::WHITE)
                                .padding(EdgeInsets::symmetric(12.0, 10.0))
                                .border_radius(8.0)
                                .font_size(14.0)
                                .on_pressed(ctx.dispatch("reset")),
                        )
                        .into(),
                    ])
                    .spacing(12.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .into(),
                ])
                .main_axis_size(MainAxisSize::Min)
                .main_axis_alignment(MainAxisAlignment::Center)
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
            );

        Center::new(card).into()
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// Convenience helper creating a mounted `AppHost` running `CounterApp`.
pub fn create_counter_app(width: u32, height: u32) -> AppHost {
    AppHost::new(Widget::stateful(CounterApp::default()), width, height)
}
