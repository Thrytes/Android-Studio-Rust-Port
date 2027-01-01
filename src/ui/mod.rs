//! Modular Android Studio / IntelliJ New UI ("Islands Dark" & "Clean Light")
//! shell components. Keeps `Studio` completely headless while providing
//! frameless modal headers, underline tabs, rounded pill buttons, modern
//! collapsing section cards, toggle switches, floating islands, and crisp
//! vector icons.

pub mod icons;
pub mod rail;
pub mod theme;

use eframe::egui;
use egui::{Color32, CornerRadius, FontId, Margin, Rect, Response, Sense, Stroke};

/// Floating rounded "island" container modeled on IntelliJ / Android Studio New UI.
pub fn island_frame(light: bool) -> egui::Frame {
    let p = theme::palette(light);
    egui::Frame::NONE
        .fill(p.island)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::RADIUS_ISLAND))
        .inner_margin(Margin::same(0))
}

/// Elevated modal/dialog surface with generous padding, subtle hairline border, and shadow.
pub fn modal_frame(ui: &egui::Ui, light: bool) -> egui::Frame {
    let p = theme::palette(light);
    egui::Frame::NONE
        .fill(p.elevated)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::RADIUS_MODAL))
        .inner_margin(Margin::same(16))
        .shadow(ui.style().visuals.window_shadow)
}

/// Frameless modern modal header (title, optional muted subtitle, circular `x` close button,
/// and subtle hairline divider). Returns `true` when the close button is clicked.
/// Keeps AccessKit label `"Close"` on the button for keyboard/test compatibility.
pub fn modal_header(ui: &mut egui::Ui, title: &str, subtitle: &str, light: bool) -> bool {
    let p = theme::palette(light);
    let mut closed = false;
    let avail_w = ui.available_width();
    let header_h = if subtitle.is_empty() { 26.0 } else { 38.0 };
    ui.allocate_ui_with_layout(
        egui::vec2(avail_w, header_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            let text_w = (avail_w - 34.0).max(40.0);
            let (t_rect, _) = ui.allocate_exact_size(egui::vec2(text_w, header_h), Sense::hover());
            if subtitle.is_empty() {
                ui.painter().text(
                    t_rect.left_center(),
                    egui::Align2::LEFT_CENTER,
                    title,
                    FontId::proportional(15.0),
                    p.text_bright,
                );
            } else {
                ui.painter().text(
                    egui::pos2(t_rect.min.x, t_rect.min.y + 10.0),
                    egui::Align2::LEFT_CENTER,
                    title,
                    FontId::proportional(15.0),
                    p.text_bright,
                );
                ui.painter().text(
                    egui::pos2(t_rect.min.x, t_rect.min.y + 27.0),
                    egui::Align2::LEFT_CENTER,
                    subtitle,
                    FontId::proportional(11.0),
                    p.text_muted,
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if modal_close_button(ui, light).clicked() {
                    closed = true;
                }
            });
        },
    );
    ui.add_space(6.0);
    let (line_r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(line_r, CornerRadius::ZERO, p.border_subtle);
    ui.add_space(6.0);
    closed
}

/// Title-only frameless modal header (for dialogs that already render their own footer Close button).
pub fn modal_title_row(ui: &mut egui::Ui, title: &str, light: bool) {
    let p = theme::palette(light);
    let (t_rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::hover());
    ui.painter().text(
        t_rect.left_center(),
        egui::Align2::LEFT_CENTER,
        title,
        FontId::proportional(14.5),
        p.text_bright,
    );
    ui.add_space(4.0);
    let (line_r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(line_r, CornerRadius::ZERO, p.border_subtle);
    ui.add_space(6.0);
}

/// Circular vector close (`×`) button for frameless modal headers.
pub fn modal_close_button(ui: &mut egui::Ui, light: bool) -> Response {
    let p = theme::palette(light);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(26.0, 26.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(13), p.hover);
    }
    let ink = if resp.hovered() { p.text_bright } else { p.text_muted };
    let c = rect.center();
    let d = 4.2;
    let s = Stroke::new(1.5, ink);
    ui.painter().line_segment([egui::pos2(c.x - d, c.y - d), egui::pos2(c.x + d, c.y + d)], s);
    ui.painter().line_segment([egui::pos2(c.x + d, c.y - d), egui::pos2(c.x - d, c.y + d)], s);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, "Close window"));
    resp.on_hover_text("Close (Esc)").on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Sleek underline tab matching the editor tab strip (replaces boxy `selectable_label` bars).
pub fn underline_tab(ui: &mut egui::Ui, label: &str, selected: bool, light: bool) -> Response {
    let p = theme::palette(light);
    let resp = ui.add(
        egui::Button::new(
            egui::RichText::new(label)
                .size(11.5)
                .color(if selected { p.text_bright } else { p.text_muted })
                .strong(),
        )
        .frame(false)
        .min_size(egui::vec2(0.0, 26.0)),
    );
    if resp.hovered() && !selected {
        let bg = Rect::from_min_max(
            egui::pos2(resp.rect.min.x - 4.0, resp.rect.min.y + 2.0),
            egui::pos2(resp.rect.max.x + 4.0, resp.rect.max.y - 2.0),
        );
        ui.painter().rect_filled(bg, CornerRadius::same(5), p.hover);
    }
    if selected {
        let bar = Rect::from_min_max(
            egui::pos2(resp.rect.min.x, resp.rect.max.y - 2.5),
            egui::pos2(resp.rect.max.x, resp.rect.max.y),
        );
        ui.painter().rect_filled(bar, CornerRadius::same(1), p.accent);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Sleek rounded pill button replacing cramped raw `ui.small_button(...)` calls.
pub fn pill_btn(ui: &mut egui::Ui, label: impl Into<egui::WidgetText>, light: bool) -> Response {
    let p = theme::palette(light);
    let fill = if light {
        Color32::from_rgb(0xF0, 0xF2, 0xF6)
    } else {
        Color32::from_rgb(0x25, 0x26, 0x2E)
    };
    let text = match label.into() {
        egui::WidgetText::RichText(rt) => egui::WidgetText::RichText(rt),
        other => egui::WidgetText::RichText(
            egui::RichText::new(other.text())
                .size(11.0)
                .color(p.text)
                .into(),
        ),
    };
    ui.add(
        egui::Button::new(text)
            .fill(fill)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(6))
            .min_size(egui::vec2(0.0, 22.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Elevated rounded collapsible section card replacing raw `egui::CollapsingHeader`.
/// Renders a crisp vector chevron (`›` / `⌄`) and preserves the exact `title` AccessKit label.
pub fn collapsing_card<R>(
    ui: &mut egui::Ui,
    id_salt: &str,
    title: &str,
    default_open: bool,
    light: bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let p = theme::palette(light);
    let id = ui.make_persistent_id(("collapsing-card", id_salt, title));
    let mut open: bool = ui.ctx().data(|d| d.get_temp(id)).unwrap_or(default_open);

    let bg = if light {
        Color32::from_rgb(0xF6, 0xF8, 0xFB)
    } else {
        Color32::from_rgb(0x20, 0x21, 0x28)
    };
    let mut out = None;
    egui::Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            let hdr_w = ui.available_width();
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(hdr_w, 24.0), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(rect, CornerRadius::same(6), p.hover);
            }
            let chev_r = Rect::from_min_size(egui::pos2(rect.min.x + 2.0, rect.min.y + 4.0), egui::vec2(16.0, 16.0));
            icons::tree_chevron(ui.painter(), chev_r, open, if open { p.accent } else { p.text_muted });
            ui.painter().text(
                egui::pos2(rect.min.x + 22.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                title,
                FontId::proportional(11.8),
                if open { p.text_bright } else { p.text },
            );
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, title)
            });
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                open = !open;
            }
            if open {
                ui.add_space(6.0);
                let (sep, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().rect_filled(sep, CornerRadius::ZERO, p.border_subtle);
                ui.add_space(6.0);
                out = Some(add_contents(ui));
            }
        });
    ui.add_space(4.0);
    ui.ctx().data_mut(|d| d.insert_temp(id, open));
    out
}

/// Crisp pill toggle switch with sliding thumb (preserves `Role::CheckBox` for accessibility).
#[allow(dead_code)]
pub fn toggle_switch(ui: &mut egui::Ui, value: &mut bool, label: &str, light: bool) -> Response {
    let p = theme::palette(light);
    let desired = egui::vec2(32.0, 18.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.clicked() {
        *value = !*value;
        resp.mark_changed();
    }
    let track = if *value {
        p.accent
    } else if light {
        Color32::from_rgb(0xC8, 0xCF, 0xDA)
    } else {
        Color32::from_rgb(0x36, 0x39, 0x44)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(9), track);
    if !*value {
        ui.painter().rect_stroke(rect, CornerRadius::same(9), Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    }
    let knob_x = if *value { rect.max.x - 9.0 } else { rect.min.x + 9.0 };
    ui.painter().circle_filled(egui::pos2(knob_x, rect.center().y), 6.5, Color32::WHITE);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::accesskit::Role::CheckBox, true, *value, label)
    });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}
