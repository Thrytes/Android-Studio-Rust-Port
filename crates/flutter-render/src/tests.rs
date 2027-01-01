use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::*;

fn find_layout_by_key<'a>(node: &'a LayoutNode, key: &str) -> Option<&'a LayoutNode> {
    if node.key.as_ref().map(|k| k.as_str()) == Some(key) {
        return Some(node);
    }
    for child in &node.children {
        if let Some(found) = find_layout_by_key(child, key) {
            return Some(found);
        }
    }
    None
}

fn approx_eq(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

// ---------------------------------------------------------------------------
// Geometry & BoxConstraints tests
// ---------------------------------------------------------------------------

#[test]
fn geometry_rect_and_insets_math() {
    let r = Rect::from_ltwh(10.0, 20.0, 100.0, 50.0);
    assert!(approx_eq(r.right(), 110.0));
    assert!(approx_eq(r.bottom(), 70.0));
    assert_eq!(r.center(), Offset::new(60.0, 45.0));
    assert!(r.contains(10.0, 20.0));
    assert!(!r.contains(110.0, 20.0));

    let deflated = r.deflate(EdgeInsets::symmetric(10.0, 5.0));
    assert_eq!(deflated, Rect::from_ltwh(20.0, 25.0, 80.0, 40.0));

    let inflated = deflated.inflate(EdgeInsets::symmetric(10.0, 5.0));
    assert_eq!(inflated, r);

    let other = Rect::from_ltwh(60.0, 40.0, 80.0, 50.0);
    assert_eq!(r.intersect(&other), Rect::from_ltwh(60.0, 40.0, 50.0, 30.0));

    let disjoint = Rect::from_ltwh(200.0, 200.0, 10.0, 10.0);
    assert_eq!(r.intersect(&disjoint), Rect::ZERO);
}

#[test]
fn box_constraints_operations() {
    let tight = BoxConstraints::tight(Size::new(200.0, 100.0));
    assert!(tight.is_tight());
    assert_eq!(tight.constrain(Size::new(50.0, 500.0)), Size::new(200.0, 100.0));

    let loose = BoxConstraints::loose(Size::new(200.0, 100.0));
    assert!(!loose.is_tight());
    assert_eq!(loose.constrain(Size::new(50.0, 500.0)), Size::new(50.0, 100.0));

    let tf = BoxConstraints::tight_for(Some(120.0), None);
    assert!(tf.has_bounded_width());
    assert!(!tf.has_bounded_height());
    assert_eq!(tf.constrain(Size::new(10.0, 45.0)), Size::new(120.0, 45.0));

    let def = tight.deflate(EdgeInsets::all(20.0));
    assert_eq!(def.min_width, 160.0);
    assert_eq!(def.max_width, 160.0);
    assert_eq!(def.min_height, 60.0);
    assert_eq!(def.max_height, 60.0);

    // Over-deflating clamps safely at zero without inverted min/max.
    let over = loose.deflate(EdgeInsets::all(500.0));
    assert_eq!(over.min_width, 0.0);
    assert_eq!(over.max_width, 0.0);
    assert_eq!(over.min_height, 0.0);
    assert_eq!(over.max_height, 0.0);
}

// ---------------------------------------------------------------------------
// Color & LinearGradient tests
// ---------------------------------------------------------------------------

#[test]
fn color_porter_duff_blending_and_gradient() {
    let bg = Color::from_rgb(0, 0, 255);
    assert_eq!(bg.blend(Color::TRANSPARENT), bg);
    assert_eq!(bg.blend(Color::RED), Color::RED);
    assert_eq!(Color::TRANSPARENT.blend(Color::GREEN), Color::GREEN);

    // 50% red over opaque blue -> roughly (128, 0, 127, 255).
    let semi_red = Color::from_argb(128, 255, 0, 0);
    let blended = bg.blend(semi_red);
    assert_eq!(blended.alpha(), 255);
    assert!(blended.red() >= 127 && blended.red() <= 129);
    assert_eq!(blended.green(), 0);
    assert!(blended.blue() >= 126 && blended.blue() <= 128);

    // Translucent over translucent.
    let dst = Color::from_argb(128, 0, 0, 255);
    let out = dst.blend(semi_red);
    assert!(out.alpha() > 180 && out.alpha() < 200);

    // Gradient sampling.
    let grad = LinearGradient::new(
        vec![Color::BLACK, Color::WHITE],
        Alignment::CENTER_LEFT,
        Alignment::CENTER_RIGHT,
    );
    assert_eq!(grad.sample(0.0), Color::BLACK);
    assert_eq!(grad.sample(1.0), Color::WHITE);
    let mid = grad.sample(0.5);
    assert!(mid.red() >= 127 && mid.red() <= 128);
    assert_eq!(mid.red(), mid.green());
    assert_eq!(mid.green(), mid.blue());
}

// ---------------------------------------------------------------------------
// Font tests
// ---------------------------------------------------------------------------

#[test]
fn font_ascii_metrics_and_glyphs() {
    assert_eq!(measure_text("", 2), Size::ZERO);
    assert_eq!(measure_text("A", 1), Size::new(5.0, 7.0));
    assert_eq!(measure_text("AB", 1), Size::new(11.0, 7.0));
    assert_eq!(measure_text("AB", 2), Size::new(22.0, 14.0));
    assert_eq!(measure_text("Hi\nWorld", 1), Size::new(29.0, 16.0));
    assert_eq!(font_size_to_scale(7.0), 1);
    assert_eq!(font_size_to_scale(14.0), 2);
    assert_eq!(font_size_to_scale(21.0), 3);

    // Every printable ASCII character except space has at least one lit pixel.
    for code in 33u8..=126u8 {
        let g = glyph_for(code as char);
        let lit: u32 = g.iter().map(|row| row.count_ones()).sum();
        assert!(lit > 0, "glyph for ASCII {code} ({}) should be non-empty", code as char);
    }
    assert_eq!(glyph_for(' '), &[0; 7]);
}

// ---------------------------------------------------------------------------
// Layout engine tests for every widget
// ---------------------------------------------------------------------------

#[test]
fn layout_basic_box_widgets() {
    // Text inside Padding inside Align inside SizedBox.
    // Wrap in top-left Align so the root's tight viewport loosens before SizedBox.
    let tree: Widget = Align::new(
        Alignment::TOP_LEFT,
        SizedBox::size(300.0, 200.0)
            .key("root_box")
            .child(
                Align::new(
                    Alignment::BOTTOM_RIGHT,
                    Padding::new(
                        EdgeInsets::only(10.0, 5.0, 20.0, 15.0),
                        Text::new("Hi").key("txt").font_size(14.0),
                    )
                    .key("pad"),
                )
                .key("align"),
            ),
    )
    .into();

    let (_, layout) = render_widget(tree, 400, 300, Color::WHITE);
    let root = find_layout_by_key(&layout, "root_box").unwrap();
    assert_eq!(root.rect, Rect::from_ltwh(0.0, 0.0, 300.0, 200.0));

    // "Hi" at scale 2 => (2*6 - 1)*2 = 22 x 14
    let txt = find_layout_by_key(&layout, "txt").unwrap();
    assert_eq!(txt.rect.size(), Size::new(22.0, 14.0));

    // Padding adds (30, 20) => 52 x 34, bottom-right inside 300x200 => (248, 166)
    let pad = find_layout_by_key(&layout, "pad").unwrap();
    assert_eq!(pad.rect, Rect::from_ltwh(248.0, 166.0, 52.0, 34.0));
    assert_eq!(txt.rect, Rect::from_ltwh(258.0, 171.0, 22.0, 14.0));
}

#[test]
fn layout_container_margin_border_padding() {
    let w: Widget = Center::new(
        Container::new()
            .key("card")
            .margin(EdgeInsets::all(10.0))
            .border(Color::BLACK, 4.0)
            .padding(EdgeInsets::symmetric(12.0, 8.0))
            .color(Color::WHITE)
            .child(SizedBox::size(100.0, 40.0).key("inner")),
    )
    .into();

    let (_, layout) = render_widget(w, 400, 300, Color::GREY);
    let card = find_layout_by_key(&layout, "card").unwrap();
    let inner = find_layout_by_key(&layout, "inner").unwrap();

    // Box size = 100 + 2*12 + 2*4 = 132, 40 + 2*8 + 2*4 = 64
    // Outer size = 132 + 20 = 152, 64 + 20 = 84
    assert_eq!(card.rect.size(), Size::new(152.0, 84.0));
    assert!(approx_eq(card.rect.x, (400.0 - 152.0) * 0.5));
    assert!(approx_eq(card.rect.y, (300.0 - 84.0) * 0.5));

    if let PaintData::Container { box_rect, .. } = card.paint_data {
        assert_eq!(box_rect.size(), Size::new(132.0, 64.0));
        assert!(approx_eq(box_rect.x, card.rect.x + 10.0));
        assert!(approx_eq(box_rect.y, card.rect.y + 10.0));
        assert!(approx_eq(inner.rect.x, box_rect.x + 16.0));
        assert!(approx_eq(inner.rect.y, box_rect.y + 12.0));
    } else {
        panic!("expected Container paint data");
    }
}

#[test]
fn layout_row_expanded_flex_ratios_and_spacing() {
    // Total width 320, fixed 80, spacing 10 between 3 items => 20 gap total.
    // Remaining for flex = 320 - 80 - 20 = 220; flex 1:2 => 73.33 / 146.67 (sum = 220).
    let w: Widget = Row::new(vec![
        SizedBox::size(80.0, 30.0).key("fixed").into(),
        Expanded::new(1, Container::new().key("flex1").color(Color::RED)).into(),
        Expanded::new(2, Container::new().key("flex2").color(Color::BLUE)).into(),
    ])
    .spacing(10.0)
    .cross_axis_alignment(CrossAxisAlignment::Stretch)
    .into();

    let (_, layout) = render_widget(w, 320, 100, Color::WHITE);
    let fixed = find_layout_by_key(&layout, "fixed").unwrap();
    let f1 = find_layout_by_key(&layout, "flex1").unwrap();
    let f2 = find_layout_by_key(&layout, "flex2").unwrap();

    assert!(approx_eq(fixed.rect.x, 0.0));
    assert!(approx_eq(fixed.rect.width, 80.0));
    assert!(approx_eq(fixed.rect.height, 100.0)); // stretched

    assert!(approx_eq(f1.rect.x, 90.0));
    assert!(approx_eq(f1.rect.width, 220.0 / 3.0));
    assert!(approx_eq(f2.rect.width, 440.0 / 3.0));
    assert!(approx_eq(f1.rect.width + f2.rect.width, 220.0));
    assert!(approx_eq(f2.rect.right(), 320.0));
}

#[test]
fn layout_column_main_and_cross_axis_alignments() {
    let cases = [
        (MainAxisAlignment::Start, [0.0, 20.0, 40.0]),
        (MainAxisAlignment::End, [140.0, 160.0, 180.0]),
        (MainAxisAlignment::Center, [70.0, 90.0, 110.0]),
        (MainAxisAlignment::SpaceBetween, [0.0, 90.0, 180.0]),
        (MainAxisAlignment::SpaceEvenly, [35.0, 90.0, 145.0]),
        // free = 140, 3 items => step = 46.666, leading = 23.333
        (MainAxisAlignment::SpaceAround, [23.333, 90.0, 156.666]),
    ];

    for (align, expected_y) in cases {
        let col: Widget = Column::new(vec![
            SizedBox::size(40.0, 20.0).key("a").into(),
            SizedBox::size(60.0, 20.0).key("b").into(),
            SizedBox::size(20.0, 20.0).key("c").into(),
        ])
        .main_axis_alignment(align)
        .cross_axis_alignment(CrossAxisAlignment::End)
        .into();

        let (_, layout) = render_widget(col, 100, 200, Color::WHITE);
        let a = find_layout_by_key(&layout, "a").unwrap();
        let b = find_layout_by_key(&layout, "b").unwrap();
        let c = find_layout_by_key(&layout, "c").unwrap();
        assert!(approx_eq(a.rect.y, expected_y[0]), "{align:?} a.y={}", a.rect.y);
        assert!(approx_eq(b.rect.y, expected_y[1]), "{align:?} b.y={}", b.rect.y);
        assert!(approx_eq(c.rect.y, expected_y[2]), "{align:?} c.y={}", c.rect.y);
        assert!(approx_eq(a.rect.right(), 100.0));
        assert!(approx_eq(b.rect.right(), 100.0));
        assert!(approx_eq(c.rect.right(), 100.0));
    }
}

#[test]
fn layout_button_metrics_and_cross_alignment() {
    let w: Widget = Center::new(
        Button::new("OK")
            .key("ok_btn")
            .font_size(14.0)
            .padding(EdgeInsets::symmetric(16.0, 8.0)),
    )
    .into();

    let (_, layout) = render_widget(w, 200, 100, Color::WHITE);
    let btn = find_layout_by_key(&layout, "ok_btn").unwrap();
    // "OK" at scale 2 => 22 x 14; plus padding (32, 16) => 54 x 30
    assert_eq!(btn.rect.size(), Size::new(54.0, 30.0));
    assert!(approx_eq(btn.rect.x, 73.0));
    assert!(approx_eq(btn.rect.y, 35.0));
}

// ---------------------------------------------------------------------------
// StatefulWidget reconciliation, dirty queue & lifecycle tests
// ---------------------------------------------------------------------------

struct TrackedWidget {
    key: Key,
    disposed: Rc<Cell<u32>>,
    inits: Rc<Cell<u32>>,
    updates: Rc<Cell<u32>>,
    initial: i32,
}

struct TrackedState {
    value: i32,
    disposed: Rc<Cell<u32>>,
    inits: Rc<Cell<u32>>,
    updates: Rc<Cell<u32>>,
}

impl StatefulWidget for TrackedWidget {
    fn key(&self) -> Option<&Key> {
        Some(&self.key)
    }

    fn create_state(&self) -> Box<dyn State> {
        Box::new(TrackedState {
            value: self.initial,
            disposed: Rc::clone(&self.disposed),
            inits: Rc::clone(&self.inits),
            updates: Rc::clone(&self.updates),
        })
    }
}

impl State for TrackedState {
    fn init_state(&mut self) {
        self.inits.set(self.inits.get() + 1);
    }

    fn did_update_widget(&mut self, _widget: &dyn StatefulWidget) {
        self.updates.set(self.updates.get() + 1);
    }

    fn dispose(&mut self) {
        self.disposed.set(self.disposed.get() + 1);
    }

    fn on_action(&mut self, action: &str) -> bool {
        if action == "bump" {
            self.value += 1;
            true
        } else {
            false
        }
    }

    fn build(&self, ctx: &BuildContext) -> Widget {
        Button::new(format!("Val: {}", self.value))
            .key("bump_btn")
            .on_pressed(ctx.dispatch("bump"))
            .into()
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[test]
fn stateful_identity_preserved_across_rebuilds_and_keyed_reorder() {
    let inits = Rc::new(Cell::new(0));
    let updates = Rc::new(Cell::new(0));
    let disposed = Rc::new(Cell::new(0));

    let make_pair = |order_ab: bool| {
        let a = Widget::stateful(TrackedWidget {
            key: Key::new("a"),
            disposed: Rc::clone(&disposed),
            inits: Rc::clone(&inits),
            updates: Rc::clone(&updates),
            initial: 10,
        });
        let b = Widget::stateful(TrackedWidget {
            key: Key::new("b"),
            disposed: Rc::clone(&disposed),
            inits: Rc::clone(&inits),
            updates: Rc::clone(&updates),
            initial: 20,
        });
        let children = if order_ab { vec![a, b] } else { vec![b, a] };
        Row::new(children).into()
    };

    let mut host = AppHost::new(make_pair(true), 300, 100);
    assert_eq!(inits.get(), 2);
    assert_eq!(disposed.get(), 0);

    let id_a_before = host.root_element().unwrap().children[0].id;
    let id_b_before = host.root_element().unwrap().children[1].id;

    // Bump state of 'a' via button label.
    assert!(host.tap_button("Val: 10"));
    assert_eq!(host.rebuild_count(), 1);
    assert_eq!(
        host.root_element().unwrap().children[0]
            .state_as::<TrackedState>()
            .unwrap()
            .value,
        11
    );

    // Reorder [a, b] -> [b, a]: keyed reconciliation preserves both ElementIds and state!
    host.mount(make_pair(false));
    assert_eq!(inits.get(), 2);
    assert_eq!(disposed.get(), 0);
    assert_eq!(updates.get(), 2);
    assert_eq!(host.root_element().unwrap().children[0].id, id_b_before);
    assert_eq!(host.root_element().unwrap().children[1].id, id_a_before);
    assert_eq!(
        host.root_element().unwrap().children[1]
            .state_as::<TrackedState>()
            .unwrap()
            .value,
        11
    );

    // Replacing root with unrelated widget disposes both stateful elements.
    host.mount(Text::new("bye").into());
    assert_eq!(disposed.get(), 2);
}

#[test]
fn stateless_widget_and_dirty_queue() {
    struct Badge(String);
    impl StatelessWidget for Badge {
        fn build(&self, ctx: &BuildContext) -> Widget {
            Container::new()
                .color(ctx.theme.primary_color)
                .padding(EdgeInsets::all(4.0))
                .child(Text::new(&self.0).color(Color::WHITE))
                .into()
        }
    }

    let mut host = AppHost::new(Center::new(Widget::stateless(Badge("v1".into()))).into(), 120, 60);
    assert_eq!(host.collect_texts(), vec!["v1".to_string()]);
    let fb = host.render(Color::WHITE);
    assert!(fb.count_non_bg_pixels(Color::WHITE) > 0);
}

// ---------------------------------------------------------------------------
// Canvas clipping, rounded rects, gradients, zero-size safety & image export
// ---------------------------------------------------------------------------

#[test]
fn canvas_clip_stack_and_offset_stack() {
    let mut fb = Framebuffer::new(100, 100);
    fb.clear(Color::WHITE);

    fb.push_offset(Offset::new(10.0, 10.0));
    fb.push_clip(Rect::from_ltwh(0.0, 0.0, 20.0, 20.0));
    // Nested clip restricts further to world [15..25, 15..25).
    fb.push_clip(Rect::from_ltwh(5.0, 5.0, 10.0, 10.0));
    fb.fill_rect(Rect::from_ltwh(-10.0, -10.0, 90.0, 90.0), Color::RED);
    fb.pop_clip();

    // Outside inner clip but inside outer clip should still be WHITE right now.
    assert_eq!(fb.pixel_at(12, 12), Color::WHITE);
    assert_eq!(fb.pixel_at(20, 20), Color::RED);
    assert_eq!(fb.pixel_at(26, 26), Color::WHITE);

    // Drawing now uses outer clip [10..30, 10..30).
    fb.fill_rect(Rect::from_ltwh(-10.0, -10.0, 90.0, 90.0), Color::BLUE);
    assert_eq!(fb.pixel_at(12, 12), Color::BLUE);
    assert_eq!(fb.pixel_at(35, 35), Color::WHITE);

    fb.pop_clip();
    fb.pop_offset();
    // Out-of-bounds reads never panic.
    assert_eq!(fb.pixel_at(999, 999), Color::TRANSPARENT);
}

#[test]
fn canvas_rounded_rect_and_gradient_painting() {
    let mut fb = Framebuffer::new(60, 40);
    fb.clear(Color::BLACK);
    fb.fill_rounded_rect(Rect::from_ltwh(5.0, 5.0, 50.0, 30.0), 12.0, Color::GREEN);
    // Center is solid green; outer bounding corner is still black due to rounding.
    assert_eq!(fb.pixel_at(30, 20), Color::GREEN);
    assert_eq!(fb.pixel_at(5, 5), Color::BLACK);

    let grad = LinearGradient::new(
        vec![Color::from_rgb(255, 0, 0), Color::from_rgb(0, 0, 255)],
        Alignment::CENTER_LEFT,
        Alignment::CENTER_RIGHT,
    );
    fb.clear(Color::BLACK);
    fb.fill_linear_gradient(Rect::from_ltwh(0.0, 0.0, 60.0, 10.0), &grad);
    let left = fb.pixel_at(0, 5);
    let right = fb.pixel_at(59, 5);
    assert!(left.red() > 240 && left.blue() < 15);
    assert!(right.blue() > 240 && right.red() < 15);
}

#[test]
fn canvas_bmp_and_ppm_headers_valid() {
    let mut fb = Framebuffer::new(4, 3);
    fb.clear(Color::from_rgb(0x11, 0x22, 0x33));
    fb.blend_pixel(0, 0, Color::RED);

    let bmp = fb.to_bmp();
    assert_eq!(bmp.len(), 54 + 4 * 3 * 4);
    assert_eq!(&bmp[0..2], b"BM");
    assert_eq!(u32::from_le_bytes(bmp[2..6].try_into().unwrap()), bmp.len() as u32);
    assert_eq!(u32::from_le_bytes(bmp[10..14].try_into().unwrap()), 54);
    assert_eq!(u32::from_le_bytes(bmp[14..18].try_into().unwrap()), 40);
    assert_eq!(u32::from_le_bytes(bmp[18..22].try_into().unwrap()), 4);
    assert_eq!(u32::from_le_bytes(bmp[22..26].try_into().unwrap()), 3);
    assert_eq!(u16::from_le_bytes(bmp[28..30].try_into().unwrap()), 32);

    let ppm = fb.to_ppm();
    let header = b"P6\n4 3\n255\n";
    assert!(ppm.starts_with(header));
    assert_eq!(ppm.len(), header.len() + 4 * 3 * 3);
    // First pixel is Color::RED.
    assert_eq!(&ppm[header.len()..header.len() + 3], &[0xE5, 0x39, 0x35]);
}

#[test]
fn zero_size_framebuffer_and_render_safety() {
    for (w, h) in [(0u32, 0u32), (0, 20), (20, 0)] {
        let mut fb = Framebuffer::new(w, h);
        fb.clear(Color::WHITE);
        fb.push_offset(Offset::new(5.0, 5.0));
        fb.push_clip(Rect::from_ltwh(0.0, 0.0, 10.0, 10.0));
        fb.fill_rect(Rect::from_ltwh(0.0, 0.0, 50.0, 50.0), Color::RED);
        fb.fill_rounded_rect(Rect::from_ltwh(0.0, 0.0, 50.0, 50.0), 8.0, Color::BLUE);
        fb.stroke_rect(Rect::from_ltwh(0.0, 0.0, 50.0, 50.0), 2.0, Color::GREEN);
        fb.fill_linear_gradient(
            Rect::from_ltwh(0.0, 0.0, 50.0, 50.0),
            &LinearGradient::new(vec![Color::RED, Color::BLUE], Alignment::TOP_LEFT, Alignment::BOTTOM_RIGHT),
        );
        fb.draw_line(0.0, 0.0, 50.0, 50.0, Color::BLACK);
        fb.draw_text("Hello", 1.0, 1.0, 2, Color::BLACK, true);
        fb.pop_clip();
        fb.pop_offset();
        assert_eq!(fb.pixel_at(0, 0), Color::TRANSPARENT);
        assert_eq!(fb.count_non_bg_pixels(Color::WHITE), 0);
        assert_eq!(fb.to_bmp().len(), 54);
        assert_eq!(fb.to_ppm(), format!("P6\n{w} {h}\n255\n").into_bytes());

        let (rfb, _) = render_widget(Text::new("Zero").into(), w, h, Color::WHITE);
        assert_eq!(rfb.width, w);
        assert_eq!(rfb.height, h);
    }

    let a = Framebuffer::new(0, 0);
    let b = Framebuffer::new(3, 2);
    assert_eq!(a.diff_pixels(&b), 6);
}

// ---------------------------------------------------------------------------
// End-to-end CounterApp & hit-testing tests
// ---------------------------------------------------------------------------

#[test]
fn counter_app_end_to_end_tap_hit_test_and_framebuffer_diff() {
    assert!(SUPPORTED_WIDGETS.contains(&"Button"));
    assert!(SUPPORTED_WIDGETS.contains(&"Expanded"));
    assert!(LIMITATIONS.iter().any(|l| l.contains("Rust-authored widget descriptions")));

    let bg = Color::from_rgb(0xF0, 0xF2, 0xF5);
    let mut host = create_counter_app(360, 240);
    let counter_id = host.find_state_element_id::<CounterState>().unwrap();

    assert!(host.collect_texts().iter().any(|t| t == "Count: 0"));
    let fb_initial = render_app(&mut host, 360, 240, bg);
    assert!(fb_initial.count_non_bg_pixels(bg) > 1000);

    // Tap "Increment" by label.
    assert!(host.tap_button("Increment"));
    assert_eq!(host.find_state::<CounterState>().unwrap().count, 1);
    assert_eq!(host.find_state_element_id::<CounterState>().unwrap(), counter_id);
    assert!(host.collect_texts().iter().any(|t| t == "Count: 1"));

    let fb_after_inc = host.render(bg);
    assert!(fb_initial.diff_pixels(&fb_after_inc) > 0);

    // Hit-test the Increment button center by coordinates.
    let inc_rect = host.find_button_rect("Increment").expect("Increment rect");
    let center = inc_rect.center();
    assert!(host.tap_at(center.dx, center.dy));
    assert_eq!(host.find_state::<CounterState>().unwrap().count, 2);

    // Tapping outside buttons returns false and leaves state untouched.
    assert!(!host.tap_at(1.0, 1.0));
    assert_eq!(host.find_state::<CounterState>().unwrap().count, 2);
    assert!(!host.tap_button("NonExistent"));

    // Tap "Reset" by key and confirm framebuffer returns exactly to initial render.
    assert!(host.tap_button("reset_btn"));
    assert_eq!(host.find_state::<CounterState>().unwrap().count, 0);
    let fb_after_reset = host.render(bg);
    assert_eq!(fb_initial.diff_pixels(&fb_after_reset), 0);

    // Snapshot mentions widget types and keys.
    let snap = host.snapshot_text();
    assert!(snap.contains("CounterApp"));
    assert!(snap.contains("Increment"));
    assert!(snap.contains("Reset"));
}

#[test]
fn hit_test_row_buttons_and_gap_miss() {
    let clicked = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let c1 = Rc::clone(&clicked);
    let c2 = Rc::clone(&clicked);

    // Manual Column/Container won't overlap, so we test button hit inside Row and miss in gap.
    let w: Widget = Row::new(vec![
        Button::new("Left")
            .key("left")
            .on_press_fn(move || c1.borrow_mut().push("left"))
            .into(),
        SizedBox::width(20.0).into(),
        Button::new("Right")
            .key("right")
            .on_press_fn(move || c2.borrow_mut().push("right"))
            .into(),
    ])
    .into();

    let mut host = AppHost::new(w, 300, 100);
    let left_rect = host.find_button_rect("left").unwrap();
    let right_rect = host.find_button_rect("right").unwrap();

    // Gap between buttons misses both.
    assert!(!host.tap_at(left_rect.right() + 10.0, left_rect.center().dy));
    assert!(clicked.borrow().is_empty());

    assert!(host.tap_at(left_rect.center().dx, left_rect.center().dy));
    assert!(host.tap_at(right_rect.center().dx, right_rect.center().dy));
    assert_eq!(*clicked.borrow(), vec!["left", "right"]);
}

#[test]
fn tight_root_viewport_enforces_constraints_like_flutter() {
    let w: Widget = SizedBox::size(120.0, 80.0).key("root_sb").into();
    let (_, layout) = render_widget(w, 400, 300, Color::WHITE);
    let sb = find_layout_by_key(&layout, "root_sb").unwrap();
    assert_eq!(sb.rect, Rect::from_ltwh(0.0, 0.0, 400.0, 300.0));
}

#[test]
fn column_main_axis_size_min_shrink_wraps_children() {
    let w: Widget = Center::new(
        Column::new(vec![
            SizedBox::size(50.0, 20.0).into(),
            SizedBox::size(90.0, 30.0).into(),
        ])
        .key("min_col")
        .spacing(10.0)
        .main_axis_size(MainAxisSize::Min),
    )
    .into();
    let (_, layout) = render_widget(w, 300, 200, Color::WHITE);
    let col = find_layout_by_key(&layout, "min_col").unwrap();
    assert_eq!(col.rect.size(), Size::new(90.0, 60.0));
    assert!(approx_eq(col.rect.x, 105.0));
    assert!(approx_eq(col.rect.y, 70.0));
}

// ---------------------------------------------------------------------------
// Scrolling viewport tests (SingleChildScrollView & ListView)
// ---------------------------------------------------------------------------

#[test]
fn single_child_scroll_view_clipping_and_scrollbar() {
    let bg = Color::WHITE;
    let tall: Widget = Align::new(
        Alignment::TOP_LEFT,
        SingleChildScrollView::new(
            Container::new()
                .key("tall_content")
                .width(120.0)
                .height(300.0)
                .color(Color::BLUE),
        )
        .key("sv")
        .viewport_width(120.0)
        .viewport_height(100.0),
    )
    .into();

    let mut host = AppHost::new(tall, 200, 200);
    assert!(approx_eq(host.scroll_offset_for("sv").unwrap(), 0.0));
    assert!(approx_eq(host.max_scroll_for("sv").unwrap(), 200.0));

    let fb0 = host.render(bg);
    // Inside viewport (y < 100) is blue; below viewport (y >= 100) must be clipped to bg.
    assert_eq!(fb0.pixel_at(20, 50), Color::BLUE);
    assert_eq!(fb0.pixel_at(20, 120), bg);
    // Scrollbar thumb near right edge should blend visibly over blue background.
    assert_ne!(fb0.pixel_at(115, 10), Color::BLUE);

    // Scroll down by 120; clamps properly and updates live offset.
    assert!(host.scroll_by(0.0, 120.0));
    assert!(approx_eq(host.scroll_offset_for("sv").unwrap(), 120.0));
    let fb1 = host.render(bg);
    assert!(fb0.diff_pixels(&fb1) > 0); // scrollbar thumb moved

    // Overscrolling clamps to max_scroll (200).
    assert!(host.scroll_by(0.0, 500.0));
    assert!(approx_eq(host.scroll_offset_for("sv").unwrap(), 200.0));
    // Further downward scroll is a no-op returning false.
    assert!(!host.scroll_by(0.0, 10.0));
    // Scrolling above 0 clamps back to 0.
    assert!(host.scroll_at(50.0, 50.0, -999.0));
    assert!(approx_eq(host.scroll_offset_for("sv").unwrap(), 0.0));
    // Scrolling outside the viewport misses.
    assert!(!host.scroll_at(180.0, 180.0, 50.0));
}

#[test]
fn list_view_scroll_adjusted_hit_testing_and_spacing() {
    let clicked = Rc::new(RefCell::new(Vec::<usize>::new()));
    let items: Vec<Widget> = (0..6)
        .map(|i| {
            let log = Rc::clone(&clicked);
            Button::new(format!("Item {i}"))
                .key(format!("item_{i}"))
                .on_press_fn(move || log.borrow_mut().push(i))
                .into()
        })
        .collect();

    let w: Widget = Align::new(
        Alignment::TOP_LEFT,
        ListView::new(items)
            .key("list")
            .viewport_width(180.0)
            .viewport_height(100.0)
            .item_extent(40.0)
            .spacing(10.0),
    )
    .into();

    // 6 * 40 + 5 * 10 = 290 content height; viewport 100 => max_scroll = 190.
    let mut host = AppHost::new(w, 200, 200);
    assert!(approx_eq(host.max_scroll_for("list").unwrap(), 190.0));

    // Item 5 is off-screen (y = 250..290); hit-testing its coordinate must FAIL.
    let r5_before = host.find_button_rect("item_5").unwrap();
    assert!(r5_before.y >= 200.0);
    assert!(!host.tap_at(r5_before.center().dx, r5_before.center().dy));
    assert!(clicked.borrow().is_empty());

    // Item 0 is visible at top (y = 0..40) and clickable.
    let r0 = host.find_button_rect("item_0").unwrap();
    assert!(host.tap_at(r0.center().dx, r0.center().dy));
    assert_eq!(*clicked.borrow(), vec![0]);

    // Scroll down to max (190) so item 5 moves into view (y = 60..100).
    assert!(host.scroll_at(50.0, 50.0, 190.0));
    let r5_after = host.find_button_rect("item_5").unwrap();
    assert!(r5_after.y >= 59.0 && r5_after.bottom() <= 101.0);
    assert!(host.tap_at(r5_after.center().dx, r5_after.center().dy));
    assert_eq!(*clicked.borrow(), vec![0, 5]);

    // Item 0 is now scrolled above viewport (y < 0); tapping old spot must not hit item 0.
    let r0_after = host.find_button_rect("item_0").unwrap();
    assert!(r0_after.bottom() <= 0.0);
    assert!(!host.tap_at(r0_after.center().dx, r0_after.center().dy));
}

#[test]
fn horizontal_list_view_scrolls_on_dx() {
    let items: Vec<Widget> = (0..5)
        .map(|i| {
            Container::new()
                .key(format!("h_{i}"))
                .width(60.0)
                .height(40.0)
                .color(Color::INDIGO)
                .into()
        })
        .collect();

    let w: Widget = Align::new(
        Alignment::TOP_LEFT,
        ListView::new(items)
            .key("hlist")
            .axis(Axis::Horizontal)
            .viewport_width(150.0)
            .viewport_height(50.0)
            .spacing(10.0),
    )
    .into();

    // 5 * 60 + 4 * 10 = 340 width; viewport 150 => max_scroll = 190.
    let mut host = AppHost::new(w, 200, 100);
    assert!(approx_eq(host.max_scroll_for("hlist").unwrap(), 190.0));
    assert!(!host.scroll_by(0.0, 50.0)); // vertical delta ignored by horizontal list
    assert!(host.scroll_by(100.0, 0.0));
    assert!(approx_eq(host.scroll_offset_for("hlist").unwrap(), 100.0));
}

// ---------------------------------------------------------------------------
// TextField focus, typing, backspace, submit & StatefulWidget tests
// ---------------------------------------------------------------------------

#[test]
fn text_field_focus_type_backspace_submit_and_visual_diff() {
    let changes = Rc::new(RefCell::new(Vec::<String>::new()));
    let submits = Rc::new(RefCell::new(Vec::<String>::new()));
    let ch_log = Rc::clone(&changes);
    let sub_log = Rc::clone(&submits);

    let bg = Color::from_rgb(0xF5, 0xF7, 0xFA);
    let w: Widget = Center::new(
        TextField::new()
            .key("email")
            .label("Email")
            .placeholder("you@example.com")
            .width(220.0)
            .on_changed_fn(move |v| ch_log.borrow_mut().push(v.to_string()))
            .on_submitted_fn(move |v| sub_log.borrow_mut().push(v.to_string())),
    )
    .into();

    let mut host = AppHost::new(w, 300, 120);
    assert!(host.focused_element().is_none());
    let fb_unfocused = host.render(bg);

    // Typing without focus is ignored.
    assert!(!host.input_char('x'));
    assert!(!host.backspace());
    assert!(!host.submit_focused());

    // Clicking outside misses focus.
    assert!(!host.focus_at(5.0, 5.0));
    assert!(host.focused_element().is_none());

    // Clicking inside TextField focuses it and changes visual render (border + caret).
    let tf_rect = host.find_text_field_rect("email").unwrap();
    assert!(host.focus_at(tf_rect.center().dx, tf_rect.center().dy));
    assert!(host.focused_element().is_some());
    let fb_focused = host.render(bg);
    assert!(fb_unfocused.diff_pixels(&fb_focused) > 0);

    // Type characters, ignore non-printable control char, backspace, submit.
    assert!(host.input_char('a'));
    assert!(host.input_char('b'));
    assert!(host.input_char('c'));
    assert!(!host.input_char('\x07')); // control char ignored
    assert_eq!(host.text_field_value("email").as_deref(), Some("abc"));

    assert!(host.backspace());
    assert_eq!(host.text_field_value("email").as_deref(), Some("ab"));
    assert_eq!(host.focused_text().as_deref(), Some("ab"));

    assert!(host.input_char('!'));
    assert!(host.submit_focused());
    assert_eq!(*changes.borrow(), vec!["a", "ab", "abc", "ab", "ab!"]);
    assert_eq!(*submits.borrow(), vec!["ab!"]);

    // Render with typed text differs from empty focused render.
    let fb_typed = host.render(bg);
    assert!(fb_focused.diff_pixels(&fb_typed) > 0);

    // Clicking outside clears focus.
    assert!(!host.focus_at(2.0, 2.0));
    assert!(host.focused_element().is_none());
}

#[test]
fn text_field_stateful_dispatch_value_integration() {
    struct FormWidget;
    struct FormState {
        name: String,
        submitted: bool,
    }
    impl StatefulWidget for FormWidget {
        fn create_state(&self) -> Box<dyn State> {
            Box::new(FormState {
                name: String::new(),
                submitted: false,
            })
        }
    }
    impl State for FormState {
        fn on_action(&mut self, action: &str) -> bool {
            if let Some(v) = action.strip_prefix("change:") {
                self.name = v.to_string();
                true
            } else if let Some(v) = action.strip_prefix("submit:") {
                self.name = v.to_string();
                self.submitted = true;
                true
            } else {
                false
            }
        }
        fn build(&self, ctx: &BuildContext) -> Widget {
            Column::new(vec![
                TextField::new()
                    .key("name_field")
                    .focused(true)
                    .value(self.name.clone())
                    .on_changed(ctx.dispatch_value("change:"))
                    .on_submitted(ctx.dispatch_value("submit:"))
                    .into(),
                Text::new(if self.submitted {
                    format!("Saved: {}", self.name)
                } else {
                    format!("Typing: {}", self.name)
                })
                .into(),
            ])
            .into()
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    let mut host = AppHost::new(Widget::stateful(FormWidget), 240, 100);
    assert!(host.focused_element().is_some()); // seeded from focused(true)
    assert!(host.input_char('R'));
    assert!(host.input_char('u'));
    assert!(host.input_char('s'));
    assert!(host.input_char('t'));
    assert!(host.collect_texts().iter().any(|t| t == "Typing: Rust"));

    assert!(host.input_char('\n')); // newline triggers submit
    assert!(host.collect_texts().iter().any(|t| t == "Saved: Rust"));
    assert!(host.find_state::<FormState>().unwrap().submitted);
}

// ---------------------------------------------------------------------------
// AnimationController, Curve, Tween, Opacity & Transform tests
// ---------------------------------------------------------------------------

#[test]
fn animation_controller_curves_and_tweens() {
    // Curve boundary & monotonicity checks.
    for curve in [Curve::Linear, Curve::EaseIn, Curve::EaseOut, Curve::EaseInOut] {
        assert!(approx_eq(curve.transform(0.0), 0.0));
        assert!(approx_eq(curve.transform(1.0), 1.0));
        assert!(approx_eq(curve.transform(-5.0), 0.0));
        assert!(approx_eq(curve.transform(5.0), 1.0));
        let mut prev = -1.0;
        for i in 0..=10 {
            let v = curve.transform(i as f32 / 10.0);
            assert!(v >= prev, "{curve:?} non-monotonic at step {i}");
            prev = v;
        }
    }
    assert!(Curve::EaseIn.transform(0.25) < 0.25);
    assert!(Curve::EaseOut.transform(0.25) > 0.25);
    assert!(approx_eq(Curve::EaseInOut.transform(0.5), 0.5));

    // Forward, complete, reverse, dismiss.
    let mut ctrl = AnimationController::new(1.0).with_curve(Curve::EaseIn);
    assert_eq!(ctrl.status(), AnimationStatus::Dismissed);
    assert!(!ctrl.tick(0.2));

    ctrl.forward();
    assert_eq!(ctrl.status(), AnimationStatus::Forward);
    assert!(ctrl.tick(0.5));
    assert!(approx_eq(ctrl.value(), 0.5));
    assert!(approx_eq(ctrl.curved_value(), 0.125));

    let tween_f = Tween::new(10.0f32, 110.0f32);
    assert!(approx_eq(tween_f.evaluate(&ctrl), 22.5));
    let tween_c = Tween::new(Color::BLACK, Color::WHITE);
    let mid_c = tween_c.lerp(0.5);
    assert!(mid_c.red() >= 127 && mid_c.red() <= 128);

    assert!(ctrl.tick(0.8)); // clamps to 1.0 and completes
    assert!(approx_eq(ctrl.value(), 1.0));
    assert_eq!(ctrl.status(), AnimationStatus::Completed);
    assert!(!ctrl.tick(0.1));

    ctrl.reverse();
    assert!(ctrl.tick(0.4));
    assert!(approx_eq(ctrl.value(), 0.6));
    assert!(ctrl.tick(1.0));
    assert!(approx_eq(ctrl.value(), 0.0));
    assert_eq!(ctrl.status(), AnimationStatus::Dismissed);

    // Repeat wraps around.
    ctrl.repeat();
    assert!(ctrl.tick(1.3));
    assert!(approx_eq(ctrl.value(), 0.3));
    assert_eq!(ctrl.status(), AnimationStatus::Forward);

    // Ping-pong repeat reverses direction.
    ctrl.reset();
    ctrl.repeat_reverse();
    assert!(ctrl.tick(1.25));
    assert!(approx_eq(ctrl.value(), 0.75));
    assert_eq!(ctrl.status(), AnimationStatus::Reverse);

    ctrl.stop();
    assert!(!ctrl.is_animating());
    assert!(!ctrl.tick(0.5));

    // Zero-duration animation finishes immediately without NaN.
    let mut instant = AnimationController::new(0.0);
    instant.forward();
    assert!(instant.tick(0.016));
    assert!(approx_eq(instant.value(), 1.0));
    assert_eq!(instant.status(), AnimationStatus::Completed);
    assert!(approx_eq(lerp_f32(0.0, 100.0, 0.25), 25.0));
    assert_eq!(lerp_color(Color::RED, Color::RED, 0.5), Color::RED);
}

#[test]
fn opacity_blends_subtree_and_transform_translates_and_hit_tests() {
    let bg = Color::WHITE;
    let red_box = || {
        Align::new(
            Alignment::TOP_LEFT,
            Container::new().width(40.0).height(40.0).color(Color::from_rgb(255, 0, 0)),
        )
    };

    let (fb_zero, _) = render_widget(Opacity::new(0.0, red_box()).into(), 60, 60, bg);
    assert_eq!(fb_zero.pixel_at(10, 10), bg);

    let (fb_full, _) = render_widget(Opacity::new(1.0, red_box()).into(), 60, 60, bg);
    assert_eq!(fb_full.pixel_at(10, 10), Color::from_rgb(255, 0, 0));

    let (fb_half, _) = render_widget(Opacity::new(0.5, red_box()).into(), 60, 60, bg);
    let px = fb_half.pixel_at(10, 10);
    assert_eq!(px.red(), 255);
    assert!(px.green() >= 126 && px.green() <= 129);
    assert!(px.blue() >= 126 && px.blue() <= 129);

    // Transform::translate shifts both pixels and button hit-testing.
    let clicked = Rc::new(Cell::new(false));
    let cl = Rc::clone(&clicked);
    let moved: Widget = Align::new(
        Alignment::TOP_LEFT,
        Transform::translate(
            50.0,
            30.0,
            Button::new("Go")
                .key("go_btn")
                .on_press_fn(move || cl.set(true)),
        ),
    )
    .into();
    let mut host = AppHost::new(moved, 200, 120);
    let r = host.find_button_rect("go_btn").unwrap();
    assert!(approx_eq(r.x, 50.0) && approx_eq(r.y, 30.0));
    assert!(!host.tap_at(10.0, 10.0)); // original untransformed spot misses
    assert!(host.tap_at(r.center().dx, r.center().dy));
    assert!(clicked.get());
}

// ---------------------------------------------------------------------------
// Unicode glyphs & smooth anti-aliased text tests
// ---------------------------------------------------------------------------

#[test]
fn unicode_symbols_and_smooth_text_rendering() {
    let symbols = ['•', '→', '←', '↑', '↓', '✓', '×', '…', '—', '–'];
    let fallback = glyph_for('\u{2603}'); // snowman -> unsupported fallback
    for ch in symbols {
        let g = glyph_for(ch);
        assert_ne!(g, fallback, "symbol '{ch}' should have a dedicated glyph");
        let lit: u32 = g.iter().map(|row| row.count_ones()).sum();
        assert!(lit > 0, "symbol '{ch}' should have lit pixels");
    }

    // Smooth text at scale 3 produces genuine anti-aliased intermediate pixels
    // along diagonal strokes of "AVW", unlike binary blocky draw_text.
    let bg = Color::WHITE;
    let fg = Color::BLACK;
    let mut fb_blocky = Framebuffer::new(140, 40);
    fb_blocky.clear(bg);
    fb_blocky.draw_text("AVW", 6.0, 6.0, 3, fg, false);

    let mut fb_smooth = Framebuffer::new(140, 40);
    fb_smooth.clear(bg);
    fb_smooth.draw_text_smooth("AVW", 6.0, 6.0, 3.0, fg, false);

    let count_unique_luma = |fb: &Framebuffer| -> usize {
        let mut seen = Vec::new();
        for chunk in fb.pixels.chunks_exact(4) {
            if !seen.contains(&chunk[0]) {
                seen.push(chunk[0]);
            }
        }
        seen.len()
    };

    assert_eq!(count_unique_luma(&fb_blocky), 2); // pure black & white
    assert!(count_unique_luma(&fb_smooth) > 4); // rich anti-aliased ramp
    assert!(fb_smooth.count_non_bg_pixels(bg) > 100);
}

// ---------------------------------------------------------------------------
// Declarative WidgetSpec JSON loader tests
// ---------------------------------------------------------------------------

#[test]
fn widget_spec_parses_all_widgets_and_renders() {
    let json = r##"{
        "type": "Center",
        "child": {
            "type": "Container",
            "key": "root_card",
            "width": 320,
            "height": 220,
            "color": "#FFFFFF",
            "border_color": "indigo",
            "border_width": 2,
            "border_radius": 12,
            "padding": { "horizontal": 12, "vertical": 10 },
            "child": {
                "type": "Column",
                "spacing": 8,
                "cross_axis_alignment": "stretch",
                "children": [
                    { "type": "Text", "key": "hdr", "text": "Hello \u2192 Spec", "font_size": 14, "color": "0xFF1E2430", "bold": true, "align": "center" },
                    { "type": "Padding", "padding": 4, "child": { "type": "Align", "alignment": "centerLeft", "child": { "type": "TextField", "key": "tf", "label": "Name", "placeholder": "Type here", "focused": true } } },
                    { "type": "Opacity", "opacity": 0.85, "child": { "type": "Transform", "dx": 2, "dy": 0, "child": { "type": "Row", "spacing": 6, "children": [ { "type": "Expanded", "flex": 1, "child": { "type": "Button", "key": "ok", "label": "OK", "action": "submit" } }, { "type": "SizedBox", "width": 8 } ] } } },
                    { "type": "SingleChildScrollView", "key": "sv", "viewport_height": 30, "child": { "type": "Text", "text": "Line 1\nLine 2\nLine 3\nLine 4" } },
                    { "type": "ListView", "key": "lv", "viewport_height": 40, "spacing": 4, "children": [ { "type": "Text", "text": "• One" }, { "type": "Text", "text": "• Two" } ] }
                ]
            }
        }
    }"##;

    let spec = parse_widget_spec(json).expect("valid WidgetSpec JSON");
    let widget = build_widget(&spec);
    let mut host = AppHost::new(widget, 360, 260);
    let fb = host.render(Color::from_rgb(0xEE, 0xF2, 0xF6));
    assert!(fb.count_non_bg_pixels(Color::from_rgb(0xEE, 0xF2, 0xF6)) > 500);

    let texts = host.collect_texts();
    assert!(texts.iter().any(|t| t == "Hello → Spec"));
    assert!(texts.iter().any(|t| t == "• One"));
    assert!(host.find_button_rect("ok").is_some());
    assert!(host.find_text_field_rect("tf").is_some());
    assert!(host.find_scroll_rect("sv").is_some());
    assert!(host.find_scroll_rect("lv").is_some());
}

#[test]
fn widget_spec_error_cases_and_metadata() {
    let bad_inputs = [
        "",
        "{",
        r#"{"type": "Text", "text": "ok"} trailing"#,
        r#"{"text": "missing type"}"#,
        r#"{"type": "UnknownWidget"}"#,
        r#"{"type": "Text"}"#,
        r#"{"type": "Center"}"#,
        r#"{"type": "Container", "color": "not_a_color"}"#,
        r#"{"type": "Text", "text": "bad \q escape"}"#,
        r#"{"type": "Row", "children": "not_array"}"#,
    ];
    for bad in bad_inputs {
        let err = parse_widget_spec(bad).expect_err(&format!("expected error for: {bad}"));
        assert!(!err.message.is_empty());
    }

    // Excessive nesting depth is rejected safely.
    let mut deep = String::new();
    for _ in 0..80 {
        deep.push_str(r#"{"type":"Center","child":"#);
    }
    deep.push_str(r#"{"type":"Text","text":"x"}"#);
    for _ in 0..80 {
        deep.push('}');
    }
    assert!(parse_widget_spec(&deep).is_err());

    // Metadata accurately reflects newly supported widgets and honest limits.
    for expected in [
        "SingleChildScrollView",
        "ListView",
        "TextField",
        "Opacity",
        "Transform",
        "Button",
        "Expanded",
    ] {
        assert!(SUPPORTED_WIDGETS.contains(&expected), "missing {expected}");
    }
    assert!(LIMITATIONS.iter().any(|l| l.contains("TrueType/OpenType")));
    assert!(LIMITATIONS.iter().any(|l| l.contains("Skia, Impeller")));
    assert!(LIMITATIONS.iter().any(|l| l.contains("Dart Flutter engine")));
}

#[test]
fn widget_spec_build_with_context_dispatches_action() {
    struct SpecHost(WidgetSpec);
    struct SpecState {
        spec: WidgetSpec,
        clicks: u32,
    }
    impl StatefulWidget for SpecHost {
        fn create_state(&self) -> Box<dyn State> {
            Box::new(SpecState {
                spec: self.0.clone(),
                clicks: 0,
            })
        }
    }
    impl State for SpecState {
        fn on_action(&mut self, action: &str) -> bool {
            if action == "go" {
                self.clicks += 1;
                true
            } else {
                false
            }
        }
        fn build(&self, ctx: &BuildContext) -> Widget {
            build_widget_with_context(&self.spec, ctx)
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    let spec = parse_widget_spec(r#"{"type":"Button","key":"b","label":"Run","action":"go"}"#).unwrap();
    let mut host = AppHost::new(Widget::stateful(SpecHost(spec)), 120, 60);
    assert!(host.tap_button("b"));
    assert_eq!(host.find_state::<SpecState>().unwrap().clicks, 1);
}
