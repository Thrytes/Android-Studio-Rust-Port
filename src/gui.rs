//! The Rust Studio window, laid out like Android Studio: compact toolbar with the
//! project menu, run configuration and Run; tool-window rail and Project pane on
//! the left; tabbed editor in the centre; collapsible Build at the bottom; slim
//! status bar with breadcrumbs and cursor position.

use std::path::PathBuf;
use std::time::Duration;

use eframe::egui;
use egui::{Color32, CornerRadius, FontId, Margin, RichText, Stroke};

use crate::studio::{
    line_col_at, offset_of, Banner, BuildTab, PendingSwitch, RunPhase, Studio, SwitchChoice,
};

const BG: Color32 = Color32::from_rgb(0x2B, 0x2B, 0x2B);
const PANEL: Color32 = Color32::from_rgb(0x3C, 0x3F, 0x41);
const HEADER: Color32 = Color32::from_rgb(0x35, 0x38, 0x3A);
const BORDER: Color32 = Color32::from_rgb(0x32, 0x32, 0x32);
const TEXT: Color32 = Color32::from_rgb(0xBB, 0xBB, 0xBB);
const BRIGHT: Color32 = Color32::from_rgb(0xE8, 0xE8, 0xE8);
const MUTED: Color32 = Color32::from_rgb(0x8A, 0x8F, 0x94);
const GUTTER: Color32 = Color32::from_rgb(0x60, 0x64, 0x68);
const ACCENT: Color32 = Color32::from_rgb(0x58, 0x9D, 0xF6);
const RUN_GREEN: Color32 = Color32::from_rgb(0x39, 0x7D, 0x3C);
const ERROR: Color32 = Color32::from_rgb(0xF2, 0x7B, 0x72);
const EDITOR_FONT: f32 = 13.0;

pub fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = Color32::from_rgb(0x1E, 0x1F, 0x20);
    visuals.faint_bg_color = Color32::from_rgb(0x31, 0x33, 0x35);
    visuals.override_text_color = Some(TEXT);
    visuals.selection.bg_fill = Color32::from_rgb(0x21, 0x42, 0x83);
    visuals.hyperlink_color = ACCENT;
    visuals.widgets.noninteractive.bg_fill = PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(0x4A, 0x4E, 0x51);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x55, 0x5A, 0x5D);
    visuals.widgets.active.bg_fill = Color32::from_rgb(0x21, 0x42, 0x83);
    visuals.window_stroke = Stroke::new(1.0, BORDER);
    ctx.set_visuals(visuals);

    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(6.0, 3.0);
        style.spacing.button_padding = egui::vec2(7.0, 3.0);
        style
            .text_styles
            .insert(egui::TextStyle::Monospace, FontId::monospace(EDITOR_FONT));
        style
            .text_styles
            .insert(egui::TextStyle::Body, FontId::proportional(12.5));
        style
            .text_styles
            .insert(egui::TextStyle::Button, FontId::proportional(12.5));
        style
            .text_styles
            .insert(egui::TextStyle::Small, FontId::proportional(11.0));
    });
}

fn save(studio: &mut Studio) {
    if let Err(message) = studio.save_active() {
        studio.banner = Some(Banner::Error(message));
    }
}

fn icon_for(name: &str, is_dir: bool) -> (&'static str, Color32) {
    if is_dir {
        return ("", MUTED);
    }
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "java" => ("J", Color32::from_rgb(0x6E, 0x9B, 0xD1)),
        "kt" | "kts" => ("K", Color32::from_rgb(0xA9, 0x7B, 0xE0)),
        "xml" => ("X", Color32::from_rgb(0xE0, 0x9A, 0x4A)),
        "gradle" => ("G", Color32::from_rgb(0x7F, 0xB8, 0x6A)),
        "md" => ("M", Color32::from_rgb(0xB0, 0xB0, 0xB0)),
        _ => ("-", MUTED),
    }
}

pub fn draw(ui: &mut egui::Ui, studio: &mut Studio) {
    studio.poll_logcat();
    shortcuts(ui, studio);
    toolbar(ui, studio);
    status_bar(ui, studio);
    if studio.show_build {
        build_panel(ui, studio);
    }
    rail(ui, studio);
    if studio.show_project || studio.show_structure {
        left_dock(ui, studio);
    }
    editor_area(ui, studio);
    edit_configurations_dialog(ui, studio);
    pending_dialog(ui, studio);
    goto_file_dialog(ui, studio);
    file_structure_dialog(ui, studio);
    recent_files_dialog(ui, studio);
}

fn shortcuts(ui: &mut egui::Ui, studio: &mut Studio) {
    let ctx = ui.ctx().clone();
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
        save(studio);
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::N,
        )
    }) {
        studio.open_goto_file();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F)) {
        studio.open_find();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F12)) {
        studio.open_file_structure();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::E)) {
        studio.open_recent_files();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::D)) {
        studio.duplicate_line();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Y)) {
        studio.delete_line();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Slash)) {
        studio.toggle_comment();
    }
    let move_up = ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::ALT.plus(egui::Modifiers::SHIFT),
            egui::Key::ArrowUp,
        )
    });
    if move_up {
        studio.move_line(false);
    }
    let move_down = ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::ALT.plus(egui::Modifiers::SHIFT),
            egui::Key::ArrowDown,
        )
    });
    if move_down {
        studio.move_line(true);
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::ArrowLeft,
        )
    }) {
        studio.nav_back();
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::ArrowRight,
        )
    }) {
        studio.nav_forward();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::W)) {
        studio.request_close_tab(studio.active_tab);
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::Num1)) {
        studio.toggle_project();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::Num7)) {
        studio.toggle_structure();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F3)) {
        studio.find_step(false);
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F3)) {
        studio.find_step(true);
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F10)) {
        if let Err(message) = studio.run_active() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        if studio.find.open {
            studio.close_find();
        }
        studio.goto_file_open = false;
        studio.file_structure_open = false;
        studio.recent_files_open = false;
    }
}

fn toolbar(ui: &mut egui::Ui, studio: &mut Studio) {
    egui::Panel::top("toolbar")
        .frame(
            egui::Frame::NONE
                .fill(PANEL)
                .inner_margin(Margin::symmetric(8, 5)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                // Navigation history, as in the Android Studio toolbar.
                let back = ui
                    .add_enabled(
                        studio.can_nav_back(),
                        egui::Button::new(RichText::new("<").strong().size(13.0)),
                    )
                    .on_hover_text("Back (Ctrl+Alt+Left)");
                let back_enabled = studio.can_nav_back();
                back.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::accesskit::Role::Button, back_enabled, "Back")
                });
                if back.clicked() {
                    studio.nav_back();
                }
                let forward = ui
                    .add_enabled(
                        studio.can_nav_forward(),
                        egui::Button::new(RichText::new(">").strong().size(13.0)),
                    )
                    .on_hover_text("Forward (Ctrl+Alt+Right)");
                let forward_enabled = studio.can_nav_forward();
                forward.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::accesskit::Role::Button,
                        forward_enabled,
                        "Forward",
                    )
                });
                if forward.clicked() {
                    studio.nav_forward();
                }

                // Project menu.
                let project_name = studio
                    .project
                    .as_ref()
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
                    .unwrap_or_else(|| "No project".to_string());
                let full_path = studio
                    .project
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                let menu = ui.menu_button(format!("{project_name} v"), |ui| {
                    if ui.button("Open Project…").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            studio.pending = None;
                            studio.request_project(&dir);
                        }
                        ui.close();
                    }
                    if ui.button("Go to File…").clicked() {
                        studio.open_goto_file();
                        ui.close();
                    }
                    if ui.button("Recent Files…").clicked() {
                        studio.open_recent_files();
                        ui.close();
                    }
                    if studio.project.is_some() && ui.button("Close Project").clicked() {
                        studio.close_project();
                        ui.close();
                    }
                    ui.separator();
                    ui.add_enabled(false, egui::Label::new(RichText::new(&full_path).small()));
                });
                if !full_path.is_empty() {
                    menu.response.on_hover_text(&full_path);
                }

                ui.separator();

                // Run configuration dropdown.
                let task_label = studio.task_label();
                let combo = egui::ComboBox::from_id_salt("run-config")
                    .selected_text(RichText::new(task_label).size(12.0))
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for index in 0..studio.configs.len() {
                            let config = studio.configs[index].clone();
                            let selected = !studio.use_custom && studio.selected_config == index;
                            if ui
                                .selectable_label(
                                    selected,
                                    format!("{}  ({})", config.label, config.task),
                                )
                                .clicked()
                            {
                                studio.selected_config = index;
                                studio.use_custom = false;
                            }
                        }
                        if studio.use_custom {
                            ui.separator();
                            ui.label(RichText::new("Custom task").small());
                            ui.monospace(studio.custom_task.clone());
                        }
                        ui.separator();
                        if ui.button("Edit Configurations…").clicked() {
                            studio.edit_configs_open = true;
                            ui.close();
                        }
                    });
                let spoken_label = studio.task_label();
                combo.response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::accesskit::Role::ComboBox,
                        true,
                        &spoken_label,
                    )
                });

                // Device selector, between the run configuration and Run.
                let devices_menu = ui.menu_button(format!("{} v", studio.device_label()), |ui| {
                    if !studio.devices_loaded {
                        studio.refresh_devices();
                    }
                    for device in studio.devices.clone() {
                        let ready = device.state == "device";
                        let label = if ready {
                            device.serial.clone()
                        } else {
                            format!("{} ({})", device.serial, device.state)
                        };
                        let selected =
                            studio.selected_device.as_deref() == Some(device.serial.as_str());
                        let text = RichText::new(label)
                            .size(11.0)
                            .color(if selected { ACCENT } else { TEXT });
                        if ui
                            .add_enabled(ready, egui::Button::new(text))
                            .clicked()
                        {
                            studio.selected_device = Some(device.serial.clone());
                            ui.close();
                        }
                    }
                    if studio.devices.is_empty() {
                        ui.add_enabled(
                            false,
                            egui::Label::new(RichText::new("No devices").small()),
                        );
                    }
                    ui.separator();
                    if ui.button("Refresh devices").clicked() {
                        studio.refresh_devices();
                    }
                });
                devices_menu
                    .response
                    .on_hover_text("Device used by Run and Logcat (ADB)");

                // Run.
                let running = studio.is_running();
                let can_run = !running;
                let run = ui.add_enabled(
                    can_run,
                    egui::Button::new(
                        RichText::new("Run")
                            .strong()
                            .color(Color32::from_rgb(0xF4, 0xF4, 0xF4)),
                    )
                    .min_size(egui::vec2(70.0, 22.0))
                    .fill(RUN_GREEN)
                    .corner_radius(CornerRadius::same(3)),
                );
                // The green Run triangle, painted so it does not depend on a
                // glyph being present in the bundled font.
                if can_run {
                    let centre = run.rect.left_center() + egui::vec2(12.0, 0.0);
                    ui.painter().add(egui::Shape::convex_polygon(
                        vec![
                            egui::pos2(centre.x - 3.5, centre.y - 5.0),
                            egui::pos2(centre.x + 4.5, centre.y),
                            egui::pos2(centre.x - 3.5, centre.y + 5.0),
                        ],
                        Color32::WHITE,
                        Stroke::NONE,
                    ));
                }
                run.clone()
                    .on_hover_text("Shift+F10 — build and launch the selected configuration");
                if run.clicked() {
                    if let Err(message) = studio.run_active() {
                        studio.banner = Some(Banner::Error(message));
                    }
                }
                if running {
                    ui.spinner();
                }

                ui.separator();
                let dirty = studio.doc().map(|d| d.dirty()).unwrap_or(false);
                if ui
                    .add_enabled(dirty, egui::Button::new("Save"))
                    .on_hover_text("Ctrl+S")
                    .clicked()
                {
                    save(studio);
                }
                if ui
                    .add_enabled(studio.doc().is_some(), egui::Button::new("Find"))
                    .on_hover_text("Ctrl+F — find in the current file")
                    .clicked()
                {
                    studio.open_find();
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if studio.show_build {
                        "Hide Build"
                    } else {
                        "Build"
                    };
                    if ui
                        .selectable_label(studio.show_build, label)
                        .on_hover_text("Show or hide the Build tool window")
                        .clicked()
                    {
                        studio.toggle_build();
                    }
                });
            });

            if let Some(banner) = studio.banner.clone() {
                ui.horizontal(|ui| {
                    let (color, text) = match &banner {
                        Banner::Error(text) => (ERROR, text),
                        Banner::Info(text) => (ACCENT, text),
                    };
                    ui.label(RichText::new(text).color(color).size(11.5));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Dismiss").clicked() {
                            studio.banner = None;
                        }
                    });
                });
            }
        });
}

fn rail(ui: &mut egui::Ui, studio: &mut Studio) {
    egui::Panel::left("rail")
        .exact_size(42.0)
        .frame(egui::Frame::NONE.fill(HEADER))
        .show(ui, |ui| {
            ui.add_space(8.0);
            ui.vertical_centered(|ui| {
                let project_selected = studio.show_project;
                if ui
                    .selectable_label(project_selected, RichText::new("P").strong().size(13.0))
                    .on_hover_text("Project (Alt+1)")
                    .clicked()
                {
                    studio.toggle_project();
                }
                ui.add_space(6.0);
                if ui
                    .selectable_label(
                        studio.show_structure,
                        RichText::new("S").strong().size(13.0),
                    )
                    .on_hover_text("Structure (Alt+7)")
                    .clicked()
                {
                    studio.toggle_structure();
                }
                ui.add_space(6.0);
                let build_selected = studio.show_build;
                if ui
                    .selectable_label(build_selected, RichText::new("B").strong().size(13.0))
                    .on_hover_text("Build output")
                    .clicked()
                {
                    studio.toggle_build();
                }
                ui.add_space(6.0);
                let logcat_selected = studio.show_build && studio.build_tab == BuildTab::Logcat;
                if ui
                    .selectable_label(logcat_selected, RichText::new("L").strong().size(13.0))
                    .on_hover_text("Logcat")
                    .clicked()
                {
                    if logcat_selected {
                        studio.show_build = false;
                    } else {
                        studio.show_build = true;
                        studio.build_tab = BuildTab::Logcat;
                    }
                }
            });
        });
}

fn left_dock(ui: &mut egui::Ui, studio: &mut Studio) {
    let shown = egui::Panel::left("project")
        .resizable(true)
        .default_size(studio.project_width)
        .min_size(180.0)
        .frame(egui::Frame::NONE.fill(PANEL))
        .show(ui, |ui| {
            if studio.show_structure {
                let height = if studio.show_project {
                    studio.structure_height
                } else {
                    (ui.available_height() - 2.0).max(90.0)
                };
                let response = egui::Panel::bottom("structure")
                    .resizable(studio.show_project)
                    .default_size(height)
                    .min_size(70.0)
                    .frame(egui::Frame::NONE.fill(PANEL))
                    .show(ui, |ui| structure_body(ui, studio));
                if studio.show_project && ui.input(|i| i.pointer.any_released()) {
                    let height = response.response.rect.height();
                    if (height - studio.structure_height).abs() > 1.0 && height > 40.0 {
                        studio.structure_height = height;
                    }
                }
            }
            if studio.show_project {
            egui::Frame::NONE
                .fill(HEADER)
                .inner_margin(Margin::symmetric(8, 3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Project").size(11.5).strong().color(BRIGHT));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button("x")
                                .on_hover_text("Hide Project (Alt+1)")
                                .clicked()
                            {
                                studio.show_project = false;
                            }
                        });
                    });
                });
            ui.separator();

            egui::ScrollArea::both()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if studio.project.is_none() {
                        ui.add_space(8.0);
                        ui.label(RichText::new("No project open").color(MUTED).size(11.5));
                        return;
                    }

                    let nodes: Vec<(PathBuf, String, usize, bool, bool, bool)> = studio
                        .visible_tree()
                        .into_iter()
                        .map(|node| {
                            let collapsed = studio.collapsed.contains(&node.path);
                            let opened = studio.tabs.iter().any(|d| d.path == node.path);
                            let selected = studio
                                .doc()
                                .map(|d| d.path == node.path)
                                .unwrap_or(false);
                            (
                                node.path.clone(),
                                node.name.clone(),
                                node.depth,
                                node.is_dir,
                                if node.is_dir { collapsed } else { selected },
                                opened,
                            )
                        })
                        .collect();

                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (path, name, depth, is_dir, flag, opened) in nodes {
                        ui.horizontal(|ui| {
                            ui.add_space(4.0 + depth as f32 * 12.0);
                            if is_dir {
                                let arrow = if flag { ">" } else { "v" };
                                if ui
                                    .selectable_label(false, format!("{arrow} {name}"))
                                    .clicked()
                                {
                                    if flag {
                                        studio.collapsed.remove(&path);
                                    } else {
                                        studio.collapsed.insert(path.clone());
                                    }
                                }
                            } else {
                                let (icon, color) = icon_for(&name, false);
                                ui.label(
                                    RichText::new(icon).size(11.0).monospace().color(color),
                                );
                                let text = if opened {
                                    RichText::new(&name).color(BRIGHT)
                                } else {
                                    RichText::new(&name)
                                };
                                let response = ui.selectable_label(flag, text);
                                if response.clicked() {
                                    studio.request_file(&path);
                                }
                            }
                        });
                    }
                });
            }
        });

    // Persist a width the developer dragged, so the next launch matches.
    if ui.input(|i| i.pointer.any_released()) {
        let width = shown.response.rect.width();
        if (width - studio.project_width).abs() > 1.0 {
            studio.project_width = width;
            crate::studio::save_ui_sizes(width, studio.build_height);
        }
    }
}

fn structure_body(ui: &mut egui::Ui, studio: &mut Studio) {
    egui::Frame::NONE
        .fill(HEADER)
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Structure").size(11.5).strong().color(BRIGHT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("x")
                        .on_hover_text("Hide Structure (Alt+7)")
                        .clicked()
                    {
                        studio.show_structure = false;
                    }
                });
            });
        });
    ui.separator();

    let path = studio.doc().map(|doc| doc.path.clone());
    let items = studio.structure().to_vec();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let Some(path) = path else {
                ui.add_space(6.0);
                ui.label(RichText::new("No file selected").size(11.0).color(MUTED));
                return;
            };
            if items.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new("No symbols in this file").size(11.0).color(MUTED));
                return;
            }
            ui.spacing_mut().item_spacing.y = 1.0;
            for item in &items {
                ui.horizontal(|ui| {
                    ui.add_space(6.0 + item.depth as f32 * 10.0);
                    let color = match item.kind {
                        crate::structure::ItemKind::Class
                        | crate::structure::ItemKind::Interface
                        | crate::structure::ItemKind::Enum => ACCENT,
                        crate::structure::ItemKind::Method => TEXT,
                        crate::structure::ItemKind::Field => MUTED,
                        crate::structure::ItemKind::Element => Color32::from_rgb(0xE0, 0x9A, 0x4A),
                    };
                    ui.label(
                        RichText::new(item.kind.badge())
                            .size(10.0)
                            .monospace()
                            .color(color),
                    );
                    if ui
                        .selectable_label(false, RichText::new(&item.label).size(11.0))
                        .on_hover_text(format!("Line {}", item.line))
                        .clicked()
                    {
                        studio.open_at_line(&path, item.line);
                    }
                });
            }
        });
}

fn build_panel(ui: &mut egui::Ui, studio: &mut Studio) {
    let problems = collect_problems(studio);
    let shown = egui::Panel::bottom("build")
        .resizable(true)
        .default_size(studio.build_height)
        .min_size(90.0)
        .frame(egui::Frame::NONE.fill(PANEL).inner_margin(Margin {
            left: 8,
            right: 8,
            top: 0,
            bottom: 0,
        }))
        .show(ui, |ui| {
            egui::Frame::NONE
                .fill(HEADER)
                .inner_margin(Margin {
                    left: 0,
                    right: 0,
                    top: 3,
                    bottom: 3,
                })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(
                                studio.build_tab == BuildTab::Build,
                                RichText::new("Build").size(11.5).strong(),
                            )
                            .clicked()
                        {
                            studio.build_tab = BuildTab::Build;
                        }
                        let problems_label = if problems.is_empty() {
                            "Problems".to_string()
                        } else {
                            format!("Problems ({})", problems.len())
                        };
                        if ui
                            .selectable_label(
                                studio.build_tab == BuildTab::Problems,
                                RichText::new(problems_label).size(11.5),
                            )
                            .on_hover_text("Compile errors with links to the source")
                            .clicked()
                        {
                            studio.build_tab = BuildTab::Problems;
                        }
                        if ui
                            .selectable_label(
                                studio.build_tab == BuildTab::Logcat,
                                RichText::new("Logcat").size(11.5),
                            )
                            .on_hover_text("Device log stream (adb logcat)")
                            .clicked()
                        {
                            studio.build_tab = BuildTab::Logcat;
                        }
                        ui.separator();
                        let (status, color) = match studio.run.as_ref() {
                            None => ("Ready".to_string(), MUTED),
                            Some(run) => match run.phase {
                                RunPhase::Running => {
                                    (format!("Running {}", run.task), ACCENT)
                                }
                                RunPhase::Succeeded => ("Build succeeded".to_string(), RUN_GREEN),
                                RunPhase::Failed => {
                                    let code = run
                                        .exit_code
                                        .map(|c| format!(" (exit {c})"))
                                        .unwrap_or_default();
                                    // Building and launching are separate steps; a
                                    // successful APK with no device is not a
                                    // compile failure.
                                    let built = run.log.iter().any(|l| l.contains("build: OK"));
                                    if built {
                                        let reason = if run
                                            .log
                                            .iter()
                                            .any(|l| l.contains("no authorized device"))
                                        {
                                            "no device"
                                        } else {
                                            "launch failed"
                                        };
                                        (format!("Build OK, {reason}{code}"), ERROR)
                                    } else {
                                        (format!("Run failed{code}"), ERROR)
                                    }
                                }
                                RunPhase::Idle => ("Ready".to_string(), MUTED),
                            },
                        };
                        ui.label(RichText::new(status).size(11.0).color(color));

                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui
                                    .small_button("x")
                                    .on_hover_text("Hide Build while it keeps running")
                                    .clicked()
                                {
                                    studio.show_build = false;
                                }
                                ui.checkbox(
                                    &mut studio.autoscroll,
                                    RichText::new("Follow").size(10.5),
                                );
                                if ui.small_button("Clear").clicked() {
                                    if studio.build_tab == BuildTab::Logcat {
                                        studio.logcat_log.clear();
                                        studio.logcat_error = None;
                                    } else if let Some(run) = studio.run.as_mut() {
                                        run.log.clear();
                                    }
                                }
                            },
                        );
                    });
                });
            ui.separator();

            if studio.build_tab == BuildTab::Problems {
                problems_view(ui, studio, &problems);
                return;
            }
            if studio.build_tab == BuildTab::Logcat {
                logcat_view(ui, studio);
                return;
            }

            // A failed build surfaces the first located errors right under the
            // header, so the file and line are visible without scrolling.
            let failures: Vec<(PathBuf, usize, String)> = {
                let mut seen: Vec<(PathBuf, usize)> = Vec::new();
                let mut found = Vec::new();
                if let Some(run) = studio.run.as_ref() {
                    if run.phase == RunPhase::Failed {
                        let project = studio.project.clone();
                        for line in run.log.iter() {
                            if let Some((path, number)) =
                                crate::studio::error_location(line, project.as_deref())
                            {
                                if seen.contains(&(path.clone(), number)) {
                                    continue;
                                }
                                seen.push((path.clone(), number));
                                found.push((path, number, line.clone()));
                                if found.len() >= 3 {
                                    break;
                                }
                            }
                        }
                    }
                }
                found
            };
            if !failures.is_empty() {
                ui.add_space(3.0);
                for (path, number, line) in failures {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.display().to_string());
                    let link = ui.add(
                        egui::Label::new(
                            RichText::new(format!("{name}:{number}"))
                                .size(11.5)
                                .color(ACCENT)
                                .underline(),
                        )
                        .sense(egui::Sense::click()),
                    );
                    link.clone()
                        .on_hover_text(format!("Open {} at line {number}", path.display()));
                    if link.clicked() {
                        studio.open_at_line(&path, number);
                    }
                    ui.label(
                        RichText::new(line)
                            .monospace()
                            .size(11.0)
                            .color(MUTED),
                    );
                }
                ui.add_space(3.0);
            }

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .stick_to_bottom(studio.autoscroll)
                .show(ui, |ui| {
                    let Some(run) = studio.run.as_ref() else {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("Run the app to see build output here.")
                                .size(11.0)
                                .color(MUTED),
                        );
                        return;
                    };
                    let total = run.log.len();
                    let skip = total.saturating_sub(2_000);
                    let lines: Vec<String> = run.log.iter().skip(skip).cloned().collect();
                    let project = studio.project.clone();
                    let mut jump: Option<(PathBuf, usize)> = None;
                    for line in lines {
                        // Any log line that names a source file and line becomes a
                        // link into the editor.
                        if let Some((path, number)) =
                            crate::studio::error_location(&line, project.as_deref())
                        {
                            let response = ui.add(
                                egui::Label::new(
                                    RichText::new(&line)
                                        .monospace()
                                        .size(11.5)
                                        .color(ERROR)
                                        .underline(),
                                )
                                .sense(egui::Sense::click())
                                .wrap_mode(egui::TextWrapMode::Extend),
                            );
                            let hint = format!("Open {} at line {number}", path.display());
                            response.clone().on_hover_text(hint);
                            if response.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if response.clicked() {
                                jump = Some((path, number));
                            }
                            continue;
                        }
                        let is_error = line.contains("error:")
                            || line.contains("FAILED")
                            || line.contains("error[")
                            || line.starts_with("rstudio:");
                        ui.add(
                            egui::Label::new(
                                RichText::new(&line)
                                    .monospace()
                                    .size(11.5)
                                    .color(if is_error { ERROR } else { TEXT }),
                            )
                            .wrap_mode(egui::TextWrapMode::Extend),
                        );
                    }
                    if let Some((path, number)) = jump {
                        studio.open_at_line(&path, number);
                    }
                });
        });
    remember_build_height(ui, studio, &shown);
}

fn logcat_color(level: Option<crate::adb::LogLevel>) -> Color32 {
    match level {
        Some(crate::adb::LogLevel::Verbose) | None => MUTED,
        Some(crate::adb::LogLevel::Debug) => Color32::from_rgb(0x7C, 0xA7, 0xE0),
        Some(crate::adb::LogLevel::Info) => Color32::from_rgb(0x8F, 0xC9, 0x7E),
        Some(crate::adb::LogLevel::Warn) => Color32::from_rgb(0xE0, 0x9A, 0x4A),
        Some(crate::adb::LogLevel::Error) => ERROR,
        Some(crate::adb::LogLevel::Fatal) => Color32::from_rgb(0xF2, 0x5B, 0x5B),
    }
}

fn logcat_view(ui: &mut egui::Ui, studio: &mut Studio) {
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        let running = studio.logcat.is_some();
        let action = if running { "Stop" } else { "Start" };
        if ui
            .add(egui::Button::new(RichText::new(action).size(11.0)))
            .on_hover_text(if running {
                "Stop streaming logcat"
            } else {
                "Stream adb logcat from the selected device"
            })
            .clicked()
        {
            if running {
                studio.stop_logcat();
            } else {
                studio.start_logcat();
            }
        }
        if ui.small_button("Refresh devices").clicked() {
            studio.refresh_devices();
        }
        let device_color = if running {
            RUN_GREEN
        } else if studio.selected_device.is_some() {
            ACCENT
        } else {
            MUTED
        };
        ui.label(
            RichText::new(studio.device_label())
                .size(11.0)
                .color(device_color),
        );
        ui.separator();
        ui.add(
            egui::TextEdit::singleline(&mut studio.logcat_filter)
                .hint_text("Filter")
                .desired_width(170.0),
        );
        let level_combo = egui::ComboBox::from_id_salt("logcat-level")
            .selected_text(RichText::new(studio.logcat_level.label()).size(11.0))
            .width(78.0)
            .show_ui(ui, |ui| {
                for level in crate::adb::LogLevel::ALL {
                    ui.selectable_value(&mut studio.logcat_level, level, level.label());
                }
            });
        level_combo.response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::accesskit::Role::ComboBox, true, "Log level")
        });
        ui.checkbox(&mut studio.autoscroll, RichText::new("Follow").size(10.5));
        if ui.small_button("Clear").clicked() {
            studio.logcat_log.clear();
            studio.logcat_error = None;
        }
    });

    if let Some(error) = studio.logcat_error.clone() {
        ui.label(RichText::new(error).size(11.0).color(ERROR));
    }
    ui.separator();

    if studio.logcat.is_none() && studio.logcat_log.is_empty() {
        ui.add_space(8.0);
        let message = if studio.selected_device.is_some() {
            "Logcat is stopped. Press Start to stream this device."
        } else {
            "No devices attached. Connect a device or start an emulator, then press Start."
        };
        ui.label(RichText::new(message).size(11.0).color(MUTED));
        return;
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .stick_to_bottom(studio.autoscroll)
        .show(ui, |ui| {
            if studio.logcat_log.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new("Waiting for log output…").size(11.0).color(MUTED));
                return;
            }
            for line in studio.logcat_log.iter() {
                if !studio.logcat_visible(line) {
                    continue;
                }
                let level = crate::adb::LogLevel::of_line(line);
                ui.add(
                    egui::Label::new(
                        RichText::new(line)
                            .monospace()
                            .size(11.0)
                            .color(logcat_color(level)),
                    )
                    .wrap_mode(egui::TextWrapMode::Extend),
                );
            }
        });
}

/// Compile errors located in the build log, deduplicated by file and line.
fn collect_problems(studio: &Studio) -> Vec<(PathBuf, usize, String)> {
    let mut found = Vec::new();
    let Some(run) = studio.run.as_ref() else {
        return found;
    };
    if run.phase != RunPhase::Failed {
        return found;
    }
    let project = studio.project.clone();
    let mut seen: Vec<(PathBuf, usize)> = Vec::new();
    for line in run.log.iter() {
        if let Some((path, number)) = crate::studio::error_location(line, project.as_deref()) {
            if seen.contains(&(path.clone(), number)) {
                continue;
            }
            seen.push((path.clone(), number));
            found.push((path, number, line.trim().to_string()));
            if found.len() >= 200 {
                break;
            }
        }
    }
    found
}

fn problems_view(ui: &mut egui::Ui, studio: &mut Studio, problems: &[(PathBuf, usize, String)]) {
    if problems.is_empty() {
        ui.add_space(6.0);
        ui.label(
            RichText::new("No problems")
                .size(11.0)
                .color(MUTED),
        );
        return;
    }
    let mut jump: Option<(PathBuf, usize)> = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for (path, number, message) in problems {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("E").size(10.5).monospace().color(ERROR));
                    let link = ui.add(
                        egui::Label::new(
                            RichText::new(format!("{name}:{number}"))
                                .size(11.5)
                                .color(ACCENT)
                                .underline(),
                        )
                        .sense(egui::Sense::click()),
                    );
                    if link.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    link.clone()
                        .on_hover_text(format!("Open {} at line {number}", path.display()));
                    if link.clicked() {
                        jump = Some((path.clone(), *number));
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new(message)
                                .monospace()
                                .size(11.0)
                                .color(TEXT),
                        )
                        .wrap_mode(egui::TextWrapMode::Truncate),
                    );
                });
            }
        });
    if let Some((path, number)) = jump {
        studio.open_at_line(&path, number);
    }
}

fn remember_build_height(ui: &egui::Ui, studio: &mut Studio, shown: &egui::InnerResponse<()>) {
    if ui.input(|i| i.pointer.any_released()) {
        let height = shown.response.rect.height();
        if (height - studio.build_height).abs() > 1.0 {
            studio.build_height = height;
            crate::studio::save_ui_sizes(studio.project_width, height);
        }
    }
}

fn status_bar(ui: &mut egui::Ui, studio: &mut Studio) {
    egui::Panel::bottom("status")
        .exact_size(24.0)
        .frame(
            egui::Frame::NONE
                .fill(HEADER)
                .inner_margin(Margin::symmetric(8, 2)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let crumbs = studio.breadcrumbs();
                if crumbs.is_empty() {
                    ui.label(RichText::new("No file selected").size(10.5).color(MUTED));
                } else {
                    for (index, crumb) in crumbs.iter().enumerate() {
                        if index > 0 {
                            ui.label(RichText::new(">").size(10.0).color(MUTED));
                        }
                        ui.label(RichText::new(crumb).size(10.5).color(TEXT));
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (line, column) = studio.cursor;
                    ui.label(
                        RichText::new(format!("Ln {line}, Col {column}"))
                            .size(10.5)
                            .color(MUTED),
                    );
                    if let Some(doc) = studio.doc() {
                        ui.label(RichText::new("UTF-8").size(10.5).color(MUTED));
                        ui.label(RichText::new("Spaces: 4").size(10.5).color(MUTED));
                        ui.label(RichText::new("LF").size(10.5).color(MUTED));
                        ui.label(
                            RichText::new(doc.extension().to_uppercase())
                                .size(10.5)
                                .color(MUTED),
                        );
                        if doc.dirty() {
                            ui.label(RichText::new("Modified").size(10.5).color(ACCENT));
                        }
                    }
                });
            });
        });
}

fn editor_area(ui: &mut egui::Ui, studio: &mut Studio) {
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(BG))
        .show(ui, |ui| {
            if studio.project.is_none() {
                welcome(ui, studio);
                return;
            }

            // Tab strip.
            egui::Frame::NONE
                .fill(HEADER)
                .inner_margin(Margin {
                    left: 4,
                    right: 4,
                    top: 2,
                    bottom: 0,
                })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let tabs: Vec<(String, bool, bool)> = studio
                            .tabs
                            .iter()
                            .enumerate()
                            .map(|(i, d)| (d.file_name(), d.dirty(), i == studio.active_tab))
                            .collect();
                        let mut close: Option<usize> = None;
                        let mut close_others: Option<usize> = None;
                        let mut close_all = false;
                        for (index, (name, dirty, active)) in tabs.iter().enumerate() {
                            let title = if *dirty {
                                format!("{name} *")
                            } else {
                                name.clone()
                            };

                            let response = ui.add(
                                egui::Button::new(
                                    RichText::new(title).size(11.5).color(if *active {
                                        BRIGHT
                                    } else {
                                        MUTED
                                    }),
                                )
                                .fill(if *active { BG } else { HEADER })
                                .stroke(if *active {
                                    Stroke::new(1.0, ACCENT)
                                } else {
                                    Stroke::NONE
                                })
                                .corner_radius(CornerRadius::same(3)),
                            );
                            if response.clicked() {
                                studio.select_tab(index);
                            }
                            if response.clicked_by(egui::PointerButton::Middle) {
                                close = Some(index);
                            }
                            response.context_menu(|ui| {
                                if ui.button("Close").clicked() {
                                    close = Some(index);
                                    ui.close();
                                }
                                if ui.button("Close Others").clicked() {
                                    close_others = Some(index);
                                    ui.close();
                                }
                                if ui.button("Close All").clicked() {
                                    close_all = true;
                                    ui.close();
                                }
                            });
                            if ui
                                .small_button("x")
                                .on_hover_text("Close file")
                                .clicked()
                            {
                                close = Some(index);
                            }
                        }
                        if let Some(index) = close {
                            studio.request_close_tab(index);
                        }
                        if let Some(index) = close_others {
                            if let Err(message) = studio.close_other_tabs(index) {
                                studio.banner = Some(Banner::Error(message));
                            }
                        }
                        if close_all {
                            if let Err(message) = studio.close_all_tabs() {
                                studio.banner = Some(Banner::Error(message));
                            }
                        }
                    });
                });

            breadcrumb_bar(ui, studio);
            find_bar(ui, studio);

            if studio.doc().is_none() {
                ui.centered_and_justified(|ui| {
                    ui.label(
                        RichText::new("Open a file from the Project pane to start editing")
                            .size(12.0)
                            .color(MUTED),
                    );
                });
                return;
            }

            editor_body(ui, studio);
        });
}

fn welcome(ui: &mut egui::Ui, studio: &mut Studio) {
    let mut open: Option<PathBuf> = None;
    ui.vertical_centered(|ui| {
        ui.add_space(60.0);
        ui.label(
            RichText::new("Rust Studio")
                .size(28.0)
                .strong()
                .color(BRIGHT),
        );
        ui.add_space(2.0);
        ui.label(
            RichText::new("Android projects, built with Gradle")
                .size(12.0)
                .color(MUTED),
        );
        ui.add_space(24.0);
        if ui
            .add(
                egui::Button::new(RichText::new("Open Project…").size(12.5))
                    .min_size(egui::vec2(160.0, 28.0)),
            )
            .clicked()
        {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                open = Some(dir);
            }
        }

        if !studio.recent_projects.is_empty() {
            ui.add_space(30.0);
            ui.label(
                RichText::new("Recent projects")
                    .size(11.0)
                    .strong()
                    .color(MUTED),
            );
            ui.add_space(8.0);
            let recent = studio.recent_projects.clone();
            for path in recent {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                let button = ui.add(
                    egui::Button::new(RichText::new(name).size(12.0))
                        .min_size(egui::vec2(360.0, 26.0))
                        .fill(PANEL),
                );
                if button.on_hover_text(path.display().to_string()).clicked() {
                    open = Some(path);
                }
            }
        }
    });
    if let Some(dir) = open {
        studio.request_project(&dir);
    }
}

fn breadcrumb_bar(ui: &mut egui::Ui, studio: &mut Studio) {
    if studio.doc().is_none() {
        return;
    }
    let crumbs = studio.breadcrumbs();
    egui::Frame::NONE
        .fill(BG)
        .inner_margin(Margin {
            left: 10,
            right: 8,
            top: 1,
            bottom: 2,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                for (index, crumb) in crumbs.iter().enumerate() {
                    if index > 0 {
                        ui.label(RichText::new(">").size(9.0).color(MUTED));
                    }
                    let last = index + 1 == crumbs.len();
                    ui.label(
                        RichText::new(crumb)
                            .size(10.0)
                            .color(if last { TEXT } else { MUTED }),
                    );
                }
            });
        });
}

fn find_bar(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.find.open {
        return;
    }
    egui::Frame::NONE
        .fill(HEADER)
        .inner_margin(Margin {
            left: 8,
            right: 8,
            top: 3,
            bottom: 3,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Find").size(11.0).color(MUTED));
                let response = ui.add(
                    egui::TextEdit::singleline(&mut studio.find.query)
                        .id(ui.make_persistent_id("find-field"))
                        .desired_width(220.0)
                        .hint_text("Find in file"),
                );
                if studio.find.focus {
                    response.request_focus();
                    studio.find.focus = false;
                }
                ui.checkbox(
                    &mut studio.find.case_sensitive,
                    RichText::new("Aa").size(11.0),
                )
                .on_hover_text("Match case");
                studio.refresh_find();
                let label = studio.find_label();
                if !label.is_empty() {
                    ui.label(
                        RichText::new(label)
                            .size(11.0)
                            .color(if studio.find.matches.is_empty() { ERROR } else { MUTED }),
                    );
                }
                if ui.small_button("Prev").on_hover_text("Shift+F3").clicked() {
                    studio.find_step(true);
                }
                if ui.small_button("Next").on_hover_text("Enter / F3").clicked() {
                    studio.find_step(false);
                }
                if response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    let backwards = ui.input(|i| i.modifiers.shift);
                    studio.find_step(backwards);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("x")
                        .on_hover_text("Close find (Esc)")
                        .clicked()
                    {
                        studio.close_find();
                    }
                });
            });
        });
}

fn editor_body(ui: &mut egui::Ui, studio: &mut Studio) {
    let font = FontId::monospace(EDITOR_FONT);
    let row_height = ui.ctx().fonts_mut(|f| f.row_height(&font));
    let digits = {
        let lines = studio
            .doc()
            .map(|d| d.text.lines().count().max(1))
            .unwrap_or(1);
        lines.to_string().len().max(2)
    };
    let gutter_width = 14.0 + digits as f32 * 7.5;

    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .id_salt("editor-scroll")
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;

                // Line-number gutter: laid out in the same scroll area as the
                // text, one fixed row per source line, so it cannot drift.
                let line_count = studio
                    .doc()
                    .map(|d| {
                        let mut count = d.text.lines().count();
                        if d.text.ends_with('\n') || d.text.is_empty() {
                            count += 1;
                        }
                        count.max(1)
                    })
                    .unwrap_or(1);
                ui.allocate_ui_with_layout(
                    egui::vec2(gutter_width, row_height * line_count as f32),
                    egui::Layout::top_down(egui::Align::RIGHT),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for line in 1..=line_count {
                            ui.add_sized(
                                egui::vec2(gutter_width - 6.0, row_height),
                                egui::Label::new(
                                    RichText::new(line.to_string())
                                        .monospace()
                                        .size(EDITOR_FONT)
                                        .color(GUTTER),
                                ),
                            );
                        }
                    },
                );

                ui.add_space(6.0);

                let extension = studio.doc().map(|d| d.extension()).unwrap_or_default();
                let mut layouter =
                    |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, _wrap: f32| {
                        let job = crate::highlight::layout(buffer.as_str(), &extension, font.clone());
                        ui.ctx().fonts_mut(|f| f.layout_job(job))
                    };

                let (editor_id, buffer_path, buffer_name, cursor_now) = {
                    let doc = studio.doc_mut().unwrap();
                    let buffer_name = doc.file_name();
                    let buffer_path = doc.path.clone();
                    let editor_id = ui.make_persistent_id(("code-editor", &buffer_path));
                    let output = egui::TextEdit::multiline(&mut doc.text)
                        .id(editor_id)
                        .code_editor()
                        .frame(egui::Frame::NONE)
                        .desired_width(f32::INFINITY)
                        .desired_rows(line_count)
                        .layouter(&mut layouter)
                        .show(ui);

                    output.response.response.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::accesskit::Role::MultilineTextInput,
                            true,
                            &buffer_name,
                        )
                    });

                    let cursor_now = output.cursor_range.map(|range| {
                        let index = range.primary.index.0.min(doc.text.chars().count());
                        let consumed: String = doc.text.chars().take(index).collect();
                        let line = consumed.matches('\n').count() + 1;
                        let column = consumed.rsplit('\n').next().unwrap_or("").chars().count() + 1;
                        (line, column)
                    });
                    (editor_id, buffer_path, buffer_name, cursor_now)
                };
                let _ = buffer_name;

                if let Some(position) = cursor_now {
                    studio.cursor = position;
                }

                // A find match or a build-error link was requested: place the
                // caret at that character offset.
                let text = studio.doc().map(|d| d.text.clone()).unwrap_or_default();
                let goto_offset = studio
                    .goto
                    .as_ref()
                    .filter(|(path, _)| path == &buffer_path)
                    .map(|(_, line)| offset_of(&text, *line, 1));
                let find_offset = studio
                    .caret
                    .as_ref()
                    .filter(|(path, _)| path == &buffer_path)
                    .map(|(_, offset)| *offset);
                if let Some(offset) = find_offset.or(goto_offset) {
                    let offset = offset.min(text.chars().count());
                    let mut state = egui::text_edit::TextEditState::load(ui.ctx(), editor_id)
                        .unwrap_or_default();
                    state.cursor.set_char_range(Some(egui::text::CCursorRange {
                        primary: egui::text::CCursor::new(offset),
                        secondary: egui::text::CCursor::new(offset),
                        h_pos: None,
                    }));
                    state.store(ui.ctx(), editor_id);
                    ui.memory_mut(|m| m.request_focus(editor_id));
                    studio.cursor = line_col_at(&text, offset);
                }
                if studio.caret.as_ref().map(|(p, _)| p == &buffer_path).unwrap_or(false) {
                    studio.caret = None;
                }
                if studio.goto.as_ref().map(|(p, _)| p == &buffer_path).unwrap_or(false) {
                    studio.goto = None;
                }
            });
        });
}

fn edit_configurations_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.edit_configs_open {
        return;
    }
    let mut open = true;
    let mut close = false;
    egui::Window::new("Run Configurations")
        .collapsible(false)
        .resizable(false)
        .default_width(430.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .open(&mut open)
        .frame(
            egui::Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(12)),
        )
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("Included project configurations").size(11.0).color(MUTED));
            for index in 0..studio.configs.len() {
                let config = studio.configs[index].clone();
                let selected = !studio.use_custom && studio.selected_config == index;
                if ui
                    .selectable_label(
                        selected,
                        format!("{}  ({})", config.label, config.task),
                    )
                    .clicked()
                {
                    studio.selected_config = index;
                    studio.use_custom = false;
                }
            }
            ui.add_space(8.0);
            ui.label(RichText::new("Other project").size(11.0).color(MUTED));
            if ui
                .selectable_label(studio.use_custom, "Module-qualified assemble task")
                .clicked()
            {
                studio.use_custom = true;
            }
            ui.add_enabled(
                studio.use_custom,
                egui::TextEdit::singleline(&mut studio.custom_task)
                    .hint_text(":app:assembleDebug")
                    .desired_width(f32::INFINITY),
            );
            if studio.use_custom {
                match crate::studio::validate_task(&studio.custom_task) {
                    Ok(()) => {
                        ui.label(RichText::new("Ready to run").size(11.0).color(MUTED));
                    }
                    Err(message) => {
                        ui.label(RichText::new(message).size(11.0).color(ERROR));
                    }
                }
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if close || !open {
        studio.edit_configs_open = false;
    }
}

fn pending_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    let Some(pending) = studio.pending.clone() else {
        return;
    };
    let question = match &pending {
        PendingSwitch::Project(path) => format!(
            "Save changes before switching to {}?",
            path.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default()
        ),
        PendingSwitch::CloseTab(_) => "Save changes before closing this file?".to_string(),
    };

    let mut choice: Option<SwitchChoice> = None;
    let mut open = true;
    egui::Window::new("Unsaved changes")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .open(&mut open)
        .frame(
            egui::Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(14)),
        )
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new(question).size(12.0));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Save and continue").clicked() {
                    choice = Some(SwitchChoice::Save);
                }
                if ui.button("Discard changes").clicked() {
                    choice = Some(SwitchChoice::Discard);
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(SwitchChoice::Cancel);
                }
            });
        });

    if let Some(choice) = choice {
        studio.resolve_pending(choice);
    } else if !open {
        studio.resolve_pending(SwitchChoice::Cancel);
    }
}

fn recent_files_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.recent_files_open {
        return;
    }
    let mut open = true;
    let mut chosen: Option<PathBuf> = None;
    egui::Window::new("Recent Files")
        .collapsible(false)
        .resizable(true)
        .default_width(460.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .open(&mut open)
        .frame(
            egui::Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(12)),
        )
        .show(ui.ctx(), |ui| {
            let response = ui.add(
                egui::TextEdit::singleline(&mut studio.recent_files_query)
                    .id(ui.make_persistent_id("recent-files-field"))
                    .desired_width(f32::INFINITY)
                    .hint_text("Search recent files"),
            );
            if studio.recent_files_focus {
                response.request_focus();
                studio.recent_files_focus = false;
            }
            ui.label(RichText::new("Ctrl+E").size(10.0).color(MUTED));
            ui.separator();

            let candidates = studio.recent_file_candidates();
            let count = candidates.len();
            if count > 0 {
                if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                    studio.recent_files_index = (studio.recent_files_index + 1) % count;
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                    studio.recent_files_index = (studio.recent_files_index + count - 1) % count;
                }
            }
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if candidates.is_empty() {
                        ui.label(RichText::new("No recent files").size(11.0).color(MUTED));
                    }
                    for (index, path) in candidates.iter().enumerate() {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| path.display().to_string());
                        let relative = studio
                            .project
                            .as_ref()
                            .and_then(|project| path.strip_prefix(project).ok())
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| path.display().to_string());
                        let selected = index == studio.recent_files_index;
                        if ui
                            .selectable_label(
                                selected,
                                RichText::new(format!("{name}    {relative}")).size(11.5),
                            )
                            .clicked()
                        {
                            chosen = Some(path.clone());
                        }
                    }
                });
            if count > 0 && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                chosen = candidates
                    .get(studio.recent_files_index.min(count - 1))
                    .cloned();
            }
        });
    if let Some(path) = chosen {
        studio.open_recent_file(&path);
    } else if !open {
        studio.recent_files_open = false;
    }
}

fn file_structure_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.file_structure_open {
        return;
    }
    let mut open = true;
    let mut chosen: Option<usize> = None;
    egui::Window::new("File Structure")
        .collapsible(false)
        .resizable(true)
        .default_width(380.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .open(&mut open)
        .frame(
            egui::Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(12)),
        )
        .show(ui.ctx(), |ui| {
            let response = ui.add(
                egui::TextEdit::singleline(&mut studio.file_structure_query)
                    .id(ui.make_persistent_id("file-structure-field"))
                    .desired_width(f32::INFINITY)
                    .hint_text("Filter members"),
            );
            if studio.file_structure_focus {
                response.request_focus();
                studio.file_structure_focus = false;
            }
            ui.label(RichText::new("Ctrl+F12").size(10.0).color(MUTED));
            ui.separator();

            let items = studio.file_structure_items();
            let count = items.len();
            if count > 0 {
                if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                    studio.file_structure_index = (studio.file_structure_index + 1) % count;
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                    studio.file_structure_index =
                        (studio.file_structure_index + count - 1) % count;
                }
            }
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if items.is_empty() {
                        ui.label(RichText::new("No matching symbols").size(11.0).color(MUTED));
                    }
                    for (index, item) in items.iter().enumerate() {
                        let selected = index == studio.file_structure_index;
                        let label = format!("{}  {}", item.kind.badge(), item.label);
                        if ui
                            .selectable_label(selected, RichText::new(label).size(11.5))
                            .clicked()
                        {
                            chosen = Some(index);
                        }
                    }
                });
            if count > 0 && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                chosen = Some(studio.file_structure_index.min(count - 1));
            }
        });
    if let Some(index) = chosen {
        studio.choose_file_structure(index);
    } else if !open {
        studio.file_structure_open = false;
    }
}

fn goto_file_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.goto_file_open {
        return;
    }
    let mut open = true;
    let mut chosen: Option<PathBuf> = None;
    egui::Window::new("Go to File")
        .collapsible(false)
        .resizable(true)
        .default_width(520.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .open(&mut open)
        .frame(
            egui::Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(12)),
        )
        .show(ui.ctx(), |ui| {
            let response = ui.add(
                egui::TextEdit::singleline(&mut studio.goto_file_query)
                    .id(ui.make_persistent_id("goto-file-field"))
                    .desired_width(f32::INFINITY)
                    .hint_text("File name or path"),
            );
            if studio.goto_file_focus {
                response.request_focus();
                studio.goto_file_focus = false;
            }
            ui.label(RichText::new("Ctrl+Shift+N").size(10.0).color(MUTED));
            ui.separator();
            let candidates = studio.file_candidates(&studio.goto_file_query);
            let enter = response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if candidates.is_empty() {
                        ui.label(RichText::new("No matching files").size(11.0).color(MUTED));
                    }
                    for (path, relative) in &candidates {
                        if ui
                            .selectable_label(false, RichText::new(relative).size(11.5))
                            .clicked()
                        {
                            chosen = Some(path.clone());
                        }
                    }
                });
            if enter {
                if let Some((path, _)) = candidates.first() {
                    chosen = Some(path.clone());
                }
            }
        });
    if let Some(path) = chosen {
        studio.open_goto_file_path(&path);
    } else if !open {
        studio.goto_file_open = false;
    }
}

/// eframe application shell around the model.
pub struct StudioApp {
    pub studio: Studio,
}

impl StudioApp {
    pub fn new(studio: Studio) -> Self {
        Self { studio }
    }
}

impl eframe::App for StudioApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.studio.poll();
        self.studio.sync_tool_windows();
        if self.studio.is_running() {
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }
        draw(ui, &mut self.studio);
    }
}
