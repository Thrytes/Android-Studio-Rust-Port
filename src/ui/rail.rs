//! Android Studio / IntelliJ New UI vector icon tool-window rail.
//! Clean 44px strip with anti-aliased icons, active pill highlight, bottom
//! utility icons (Device Tools, Plugins, Settings), and full AccessKit labels.

use eframe::egui::{self, Color32, CornerRadius, Painter, Rect, Sense, Stroke};

use crate::studio::{BuildTab, Studio};
use crate::ui::{icons, theme};

fn rail_btn(
    ui: &mut egui::Ui,
    light: bool,
    selected: bool,
    tip: &str,
    a11y_label: &str,
    paint: impl FnOnce(&Painter, Rect, Color32),
) -> bool {
    let p = theme::palette(light);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), Sense::click());
    let bg = if selected {
        p.selected
    } else if resp.hovered() {
        p.hover
    } else {
        Color32::TRANSPARENT
    };
    let ink = if selected {
        p.accent
    } else if resp.hovered() {
        p.text_bright
    } else {
        p.text_muted
    };
    ui.painter().rect_filled(rect, CornerRadius::same(theme::RADIUS_MD), bg);
    if selected {
        let bar = Rect::from_min_size(
            egui::pos2(rect.min.x - 5.0, rect.min.y + 7.0),
            egui::vec2(3.0, rect.height() - 14.0),
        );
        ui.painter().rect_filled(bar, CornerRadius::same(2), p.accent);
    }
    paint(ui.painter(), rect, ink);
    let resp = resp.on_hover_text(tip);
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, a11y_label)
    });
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(1.0),
            CornerRadius::same(theme::RADIUS_MD + 1),
            Stroke::new(1.5, p.accent),
            egui::StrokeKind::Outside,
        );
    }
    resp.clicked()
}

pub fn draw(ui: &mut egui::Ui, studio: &mut Studio, light: bool) {
    let p = theme::palette(light);
    egui::Panel::left("rail")
        .exact_size(theme::RAIL_WIDTH)
        .frame(
            egui::Frame::NONE
                .fill(p.toolbar)
                .stroke(Stroke::new(1.0, p.border_subtle)),
        )
        .show(ui, |ui| {
            ui.add_space(6.0);
            ui.vertical_centered(|ui| {
                if rail_btn(ui, light, studio.show_project, "Project (Alt+1)", "P", icons::folder) {
                    studio.toggle_project();
                }
                ui.add_space(3.0);
                if rail_btn(ui, light, studio.show_structure, "Structure (Alt+7)", "S", icons::structure) {
                    studio.toggle_structure();
                }
                ui.add_space(3.0);
                let build_sel = studio.show_build && studio.build_tab == BuildTab::Build;
                if rail_btn(ui, light, build_sel, "Build output", "B", icons::build) {
                    if build_sel {
                        studio.show_build = false;
                    } else {
                        studio.show_build = true;
                        studio.build_tab = BuildTab::Build;
                    }
                }
                ui.add_space(3.0);
                let logcat_sel = studio.show_build && studio.build_tab == BuildTab::Logcat;
                if rail_btn(ui, light, logcat_sel, "Logcat", "Logcat tool window", icons::logcat) {
                    if logcat_sel {
                        studio.show_build = false;
                    } else {
                        studio.show_build = true;
                        studio.build_tab = BuildTab::Logcat;
                    }
                }
                ui.add_space(3.0);
                let term_sel = studio.show_build && studio.build_tab == BuildTab::Terminal;
                if rail_btn(ui, light, term_sel, "Terminal", "Terminal tool window", icons::terminal) {
                    if term_sel {
                        studio.show_build = false;
                    } else {
                        studio.show_build = true;
                        studio.build_tab = BuildTab::Terminal;
                        studio.terminal_focus = true;
                    }
                }
                ui.add_space(3.0);
                let dbg_sel = studio.show_build && studio.build_tab == BuildTab::DartDebug;
                if rail_btn(ui, light, dbg_sel, "Debugger", "Debugger tool window", icons::debug) {
                    if dbg_sel {
                        studio.show_build = false;
                    } else {
                        studio.show_build = true;
                        studio.build_tab = BuildTab::DartDebug;
                    }
                }
            });

            // Bottom utility anchors: Device Tools, Plugins, Settings
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                ui.add_space(8.0);
                if rail_btn(ui, light, studio.settings_open, "Settings (Ctrl+Alt+S)", "IDE Settings", icons::settings) {
                    studio.open_settings();
                }
                ui.add_space(3.0);
                if rail_btn(ui, light, studio.plugins_open, "Plugins & Marketplace", "Plugin Manager", icons::plugins) {
                    studio.plugins_open = true;
                }
                ui.add_space(3.0);
                if rail_btn(ui, light, studio.device_tools_open, "Device Tools (sensors, call, SMS, proxy...)", "Device Tools", icons::phone) {
                    studio.open_device_tools();
                }
            });
        });
}
