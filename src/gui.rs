//! The Rust Studio window, laid out like Android Studio: compact toolbar with the
//! project menu, run configuration and Run; tool-window rail and Project pane on
//! the left; tabbed editor in the centre; collapsible Build at the bottom; slim
//! status bar with breadcrumbs and cursor position.

use std::path::PathBuf;
use std::time::Duration;

use eframe::egui;
use egui::{Color32, CornerRadius, FontId, Margin, RichText, Stroke};

use crate::history::Caret;
use crate::newproject::{Field, WizardStep, MIN_SDKS, TEMPLATE_NAME};
use crate::studio::{
    line_col_at, offset_of, Banner, BuildTab, PendingSwitch, ProjectView, RunPhase, Studio,
    SwitchChoice,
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
const WARNING: Color32 = Color32::from_rgb(0xE5, 0xC0, 0x7B);
const EDITOR_FONT: f32 = 13.0;

// Welcome screen palette, close to the supplied Android Studio screenshot.
const WELCOME_SIDE: Color32 = Color32::from_rgb(0x2B, 0x2D, 0x2E);
const WELCOME_MAIN: Color32 = Color32::from_rgb(0x3C, 0x3F, 0x41);
const WELCOME_SELECT: Color32 = Color32::from_rgb(0x4A, 0x6F, 0xB5);
const WELCOME_TILE: Color32 = Color32::from_rgb(0x4A, 0x6F, 0xB5);
const WELCOME_TILE_OFF: Color32 = Color32::from_rgb(0x45, 0x48, 0x4A);
const WELCOME_OFF_TEXT: Color32 = Color32::from_rgb(0x7A, 0x7E, 0x81);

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
    studio.poll_sync();
    studio.maintain_android_view();
    shortcuts(ui, studio);
    if studio.project.is_none() {
        // A dedicated pre-project screen: no editor toolbar, file tree, rail or
        // Build pane behind it.
        welcome_screen(ui, studio);
        pending_dialog(ui, studio);
        new_project_dialog(ui, studio);
        return;
    }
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
    declaration_candidates_dialog(ui, studio);
    hover_popup(ui, studio);
    references_dialog(ui, studio);
    completion_popup(ui, studio);
    code_actions_dialog(ui, studio);
    rename_dialog(ui, studio);
    signature_popup(ui, studio);
    symbol_search_dialog(ui, studio);
    bookmarks_dialog(ui, studio);
    goto_line_dialog(ui, studio);
    local_history_dialog(ui, studio);
    pending_dialog(ui, studio);
    save_conflict_dialog(ui, studio);
    goto_file_dialog(ui, studio);
    file_structure_dialog(ui, studio);
    recent_files_dialog(ui, studio);
    find_in_files_dialog(ui, studio);
    new_project_dialog(ui, studio);
}

fn shortcuts(ui: &mut egui::Ui, studio: &mut Studio) {
    let ctx = ui.ctx().clone();
    // The wizard is modal: Escape cancels it and editor shortcuts stay out of
    // the way of its text fields.
    if studio.new_project.is_some() {
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            studio.cancel_new_project();
        }
        return;
    }
    // The completion popup owns navigation keys while it is open.
    if studio.completion_open {
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
            studio.completion_step(1);
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
            studio.completion_step(-1);
        }
        let accept = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
            || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab));
        if accept {
            studio.apply_selected_completion();
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            studio.close_completion();
        }
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Space)) {
        if let Err(message) = studio.lsp_complete_at_caret() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    // Quick fixes / intentions.
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::Enter)) {
        if let Err(message) = studio.lsp_code_actions_at_caret() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F6)) {
        studio.open_rename();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::P)) {
        if let Err(message) = studio.lsp_signature_at_caret() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::N,
        )
    }) {
        studio.open_symbol_search();
    }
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
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::F,
        )
    }) {
        studio.open_find_in_files();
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
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::B)) {
        if let Err(message) = studio.goto_declaration_at_caret() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    // Quick Documentation (F1 in Android Studio on Windows is Ctrl+Q; F1 is
    // the cross-platform binding this editor uses).
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F1)) {
        if let Err(message) = studio.lsp_hover_at_caret() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    // Find Usages.
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::F7)) {
        if let Err(message) = studio.lsp_find_usages_at_caret() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    // Reformat Code.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::L,
        )
    }) {
        if let Err(message) = studio.lsp_format_active() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::G)) {
        studio.open_goto_line();
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::H,
        )
    }) {
        studio.open_local_history();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::D)) {
        studio.duplicate_line();
    }
    // Delete Line moved off Ctrl+Y: that shortcut is Redo in this editor.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::Y,
        )
    }) {
        studio.delete_line();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Slash)) {
        studio.toggle_comment();
    }

    // Application undo, not the widget's: the editor's own undoer is bypassed
    // while it has focus so the two histories never compete. Keys are left for
    // the focused field (Find, Go to File) when the editor does not have focus.
    let editor_focused = studio
        .doc()
        .map(|doc| egui::Id::unique(("code-editor", &doc.path)))
        .map(|id| ctx.memory(|memory| memory.has_focus(id)))
        .unwrap_or(false);
    if editor_focused {
        let redo = ctx.input_mut(|i| {
            i.consume_key(
                egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
                egui::Key::Z,
            )
        }) || ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Y));
        if redo {
            studio.redo();
            clear_widget_undo(ui, studio);
        } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z)) {
            studio.undo();
            clear_widget_undo(ui, studio);
        }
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
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F11)) {
        studio.toggle_bookmark();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F11)) {
        studio.open_bookmarks();
    }
    // Editor zoom, like the IDE's view scaling.
    if ctx.input_mut(|i| {
        i.consume_key(egui::Modifiers::COMMAND, egui::Key::Plus)
            || i.consume_key(egui::Modifiers::COMMAND, egui::Key::Equals)
    }) {
        ctx.set_zoom_factor((ctx.zoom_factor() + 0.1).min(2.0));
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Minus)) {
        ctx.set_zoom_factor((ctx.zoom_factor() - 0.1).max(0.5));
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Num0)) {
        ctx.set_zoom_factor(1.0);
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        if studio.find_in_files.open {
            studio.close_find_in_files();
        }
        if studio.find.open {
            studio.close_find();
        }
        studio.goto_file_open = false;
        studio.file_structure_open = false;
        studio.recent_files_open = false;
        studio.hover_text = None;
        studio.references_open = false;
        studio.code_actions_open = false;
        studio.rename_open = false;
        studio.signature_help = None;
        studio.symbols_open = false;
        studio.bookmarks_open = false;
        studio.goto_line_open = false;
        studio.local_history_open = false;
    }
}

/// Drop egui's own undo stack for the active editor, so Ctrl+Z after an
/// application undo cannot replay a stale widget-level snapshot.
fn clear_widget_undo(ui: &egui::Ui, studio: &Studio) {
    let Some(doc) = studio.doc() else {
        return;
    };
    let id = egui::Id::unique(("code-editor", &doc.path));
    if let Some(mut state) = egui::text_edit::TextEditState::load(ui.ctx(), id) {
        state.clear_undoer();
        state.store(ui.ctx(), id);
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
                        studio.request_close_project();
                        ui.close();
                    }
                    ui.separator();
                    ui.add_enabled(false, egui::Label::new(RichText::new(&full_path).small()));
                });
                if !full_path.is_empty() {
                    menu.response.on_hover_text(&full_path);
                }

                // Project discovery is explicit and on demand.
                let syncing = studio.sync.is_running();
                if ui
                    .add_enabled(
                        !syncing && studio.project.is_some(),
                        egui::Button::new(RichText::new(if syncing {
                            "Syncing…"
                        } else {
                            "Sync Project"
                        })
                        .size(12.0)),
                    )
                    .on_hover_text(
                        "Ask Gradle for this project's modules and runnable variants",
                    )
                    .clicked()
                {
                    studio.start_sync();
                }
                if syncing {
                    ui.spinner();
                }
                let stale = studio.sync_is_stale();
                if stale
                    && ui
                        .add(
                            egui::Button::new(
                                RichText::new("Stale — Sync")
                                    .size(11.0)
                                    .color(ERROR),
                            )
                            .frame(false),
                        )
                        .on_hover_text("A build file changed since the last sync")
                        .clicked()
                {
                    studio.start_sync();
                }
                if let Some(summary) = studio.synced_summary() {
                    ui.label(RichText::new(summary).size(10.0).color(MUTED));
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
                        let android = ui.selectable_label(
                            studio.project_view == ProjectView::Android,
                            RichText::new("Android").size(11.5),
                        );
                        if android.clicked() {
                            studio.project_view = ProjectView::Android;
                        }
                        let project = ui.selectable_label(
                            studio.project_view == ProjectView::Project,
                            RichText::new("Project").size(11.5),
                        );
                        if project.clicked() {
                            studio.project_view = ProjectView::Project;
                        }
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

                    if studio.project_view == ProjectView::Android {
                        if !matches!(studio.sync, crate::studio::SyncState::Ready { .. }) {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new("Sync the project to see the Android view")
                                    .color(MUTED)
                                    .size(11.5),
                            );
                            return;
                        }
                        let nodes = studio.android_nodes();
                        let visible = studio.visible_android(&nodes);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for node in visible {
                            ui.horizontal(|ui| {
                                ui.add_space(4.0 + node.depth as f32 * 12.0);
                                if node.is_dir {
                                    let arrow = if studio.android_collapsed.contains(&node.key) {
                                        ">"
                                    } else {
                                        "v"
                                    };
                                    if ui
                                        .selectable_label(false, format!("{arrow} {}", node.label))
                                        .clicked()
                                    {
                                        studio.toggle_android_group(&node.key);
                                    }
                                } else if let Some(file) = node.file.clone() {
                                    let opened = studio.tabs.iter().any(|d| d.path == file);
                                    let selected = studio
                                        .doc()
                                        .map(|d| d.path == file)
                                        .unwrap_or(false);
                                    let (icon, color) = icon_for(&node.label, false);
                                    ui.label(
                                        RichText::new(icon)
                                            .size(11.0)
                                            .monospace()
                                            .color(color),
                                    );
                                    let text = if opened {
                                        RichText::new(&node.label).color(BRIGHT)
                                    } else {
                                        RichText::new(&node.label)
                                    };
                                    if ui.selectable_label(selected, text).clicked() {
                                        studio.request_file(&file);
                                    }
                                }
                            });
                        }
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
                                studio.build_tab == BuildTab::Todo,
                                RichText::new("TODO").size(11.5),
                            )
                            .on_hover_text("TODO/FIXME comments in the project")
                            .clicked()
                        {
                            studio.build_tab = BuildTab::Todo;
                            studio.todos_scanned = false;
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
            if studio.build_tab == BuildTab::Todo {
                todo_view(ui, studio);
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
fn collect_problems(studio: &Studio) -> Vec<(PathBuf, usize, String, crate::lsp::Severity)> {
    let mut found = Vec::new();
    if let Some(run) = studio.run.as_ref() {
        if run.phase == RunPhase::Failed {
            let project = studio.project.clone();
            let mut seen: Vec<(PathBuf, usize)> = Vec::new();
            for line in run.log.iter() {
                if let Some((path, number)) =
                    crate::studio::error_location(line, project.as_deref())
                {
                    if seen.contains(&(path.clone(), number)) {
                        continue;
                    }
                    seen.push((path.clone(), number));
                    found.push((
                        path,
                        number,
                        line.trim().to_string(),
                        crate::lsp::Severity::Error,
                    ));
                    if found.len() >= 200 {
                        break;
                    }
                }
            }
        }
    }
    // Live language-server diagnostics from every open file.
    'tabs: for tab in &studio.tabs {
        for diagnostic in studio.lsp_diagnostics(&tab.path) {
            found.push((
                tab.path.clone(),
                diagnostic.line + 1,
                diagnostic.message,
                diagnostic.severity,
            ));
            if found.len() >= 200 {
                break 'tabs;
            }
        }
    }
    found
}

fn problems_view(
    ui: &mut egui::Ui,
    studio: &mut Studio,
    problems: &[(PathBuf, usize, String, crate::lsp::Severity)],
) {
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
            for (path, number, message, severity) in problems {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                let (marker, color) = match severity {
                    crate::lsp::Severity::Error => ("E", ERROR),
                    crate::lsp::Severity::Warning => ("W", WARNING),
                    crate::lsp::Severity::Info => ("I", ACCENT),
                    crate::lsp::Severity::Hint => ("H", MUTED),
                };
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(marker)
                            .size(10.5)
                            .monospace()
                            .color(color),
                    );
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

/// TODO/FIXME comments found in the project, scanned on first show.
fn todo_view(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.todos_scanned {
        studio.scan_todos();
        studio.todos_scanned = true;
    }
    let todos = studio.todos.clone();
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{} TODO comments", todos.len()))
                .size(10.5)
                .color(MUTED),
        );
        if ui.small_button("Rescan").clicked() {
            studio.todos_scanned = false;
        }
    });
    if todos.is_empty() {
        ui.label(
            RichText::new("No TODO/FIXME comments found")
                .size(11.0)
                .color(MUTED),
        );
        return;
    }
    let mut jump: Option<(PathBuf, usize)> = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for todo in &todos {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&todo.marker)
                            .size(10.5)
                            .monospace()
                            .color(WARNING),
                    );
                    let name = todo
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    let link = ui.add(
                        egui::Label::new(
                            RichText::new(format!("{name}:{}", todo.line))
                                .size(11.0)
                                .color(ACCENT)
                                .underline(),
                        )
                        .sense(egui::Sense::click()),
                    );
                    if link.clicked() {
                        jump = Some((todo.path.clone(), todo.line));
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new(&todo.text)
                                .monospace()
                                .size(10.5)
                                .color(TEXT),
                        )
                        .wrap_mode(egui::TextWrapMode::Truncate),
                    );
                });
            }
        });
    if let Some((path, line)) = jump {
        studio.open_at_line(&path, line);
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
                        let diagnostics = studio.lsp_diagnostics(&doc.path);
                        if !diagnostics.is_empty() {
                            let errors = diagnostics
                                .iter()
                                .filter(|d| d.severity == crate::lsp::Severity::Error)
                                .count();
                            let warnings = diagnostics
                                .iter()
                                .filter(|d| d.severity == crate::lsp::Severity::Warning)
                                .count();
                            ui.label(
                                RichText::new(format!("{errors} err, {warnings} warn"))
                                    .size(10.5)
                                    .color(if errors > 0 { ERROR } else { WARNING }),
                            );
                        }
                    }
                    if let Some(status) = studio.lsp_status() {
                        ui.label(
                            RichText::new(status)
                                .size(10.5)
                                .color(if studio.lsp.is_some() { RUN_GREEN } else { MUTED }),
                        );
                    }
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

fn welcome_screen(ui: &mut egui::Ui, studio: &mut Studio) {
    let mut open: Option<PathBuf> = None;

    egui::Panel::left("welcome-nav")
        .exact_size(300.0)
        .frame(egui::Frame::NONE.fill(WELCOME_SIDE))
        .show(ui, |ui| {
            ui.add_space(44.0);
            ui.horizontal(|ui| {
                ui.add_space(24.0);
                welcome_mark(ui, 44.0);
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new("Rust Studio").size(18.0).color(BRIGHT));
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(env!("CARGO_PKG_VERSION"))
                            .size(12.5)
                            .color(MUTED),
                    );
                });
            });
            ui.add_space(30.0);

            // Projects is the screen that is showing. The other entries are
            // planned items this slice does not implement; the tooltip and the
            // follow-up tickets say so plainly.
            welcome_nav_item(ui, "Projects", true);
            for (label, ticket) in [
                ("Customize", "RS-004"),
                ("Plugins", "RS-005"),
                ("Learn Rust Studio", "RS-006"),
                ("My Courses", "RS-007"),
            ] {
                welcome_nav_item(ui, label, false)
                    .on_hover_text(format!("Not available yet ({ticket})"));
            }

            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_space(22.0);
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
                    paint_gear(ui.painter(), rect);
                    response.on_hover_text("Settings are not available yet (RS-008)");
                });
            });
        });

    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(WELCOME_MAIN))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(90.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new("Welcome to Rust Studio")
                                .size(34.0)
                                .strong()
                                .color(BRIGHT),
                        );
                        ui.add_space(20.0);
                        ui.label(
                            RichText::new("Create a new project to start from scratch.")
                                .size(14.0)
                                .color(MUTED),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(
                                "Open an existing project from disk or version control.",
                            )
                            .size(14.0)
                            .color(MUTED),
                        );
                        ui.add_space(46.0);
                    });

                    // Fixed-width tile slots: each tile owns exactly its own
                    // column, so one tile cannot grow and push the others off
                    // the row.
                    let tile_width = 120.0;
                    let gap = 36.0;
                    let total = tile_width * 3.0 + gap * 2.0;
                    ui.horizontal(|ui| {
                        let pad = ((ui.available_width() - total) / 2.0).max(0.0);
                        ui.add_space(pad);
                        if welcome_tile(ui, WelcomeIcon::New, "New Project", true, tile_width) {
                            studio.start_new_project();
                        }
                        ui.add_space(gap);
                        if welcome_tile(ui, WelcomeIcon::Open, "Open", true, tile_width) {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                open = Some(dir);
                            }
                        }
                        ui.add_space(gap);
                        welcome_tile(ui, WelcomeIcon::Vcs, "Get from VCS", false, tile_width);
                    });

                    ui.add_space(24.0);
                    ui.vertical_centered(|ui| {
                        let more = ui.add(
                            egui::Button::new(
                                RichText::new("More Actions v").size(13.0).color(ACCENT),
                            )
                            .frame(false),
                        );
                        if more.clicked() {
                            studio.welcome_more_actions = !studio.welcome_more_actions;
                        }
                        if studio.welcome_more_actions {
                            ui.add_space(4.0);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Open Project…").size(12.0).color(ACCENT),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                    open = Some(dir);
                                }
                            }
                            ui.label(
                                RichText::new(
                                    "Import Project and New Project from Version Control \
                                     are not available yet (RS-003).",
                                )
                                .size(10.5)
                                .color(WELCOME_OFF_TEXT),
                            );
                        }

                        if let Some(Banner::Error(message)) = &studio.banner {
                            ui.add_space(12.0);
                            ui.label(RichText::new(message).size(11.5).color(ERROR));
                        }
                    });

                    if !studio.recent_projects.is_empty() {
                        ui.add_space(34.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("Recent projects")
                                    .size(11.0)
                                    .strong()
                                    .color(MUTED),
                            );
                            ui.add_space(8.0);
                        });
                        for path in studio.recent_projects.clone() {
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| path.display().to_string());
                            ui.vertical_centered(|ui| {
                                let button = ui.add(
                                    egui::Button::new(
                                        RichText::new(format!("{name}    {}", path.display()))
                                            .size(11.5),
                                    )
                                    .min_size(egui::vec2(520.0, 34.0))
                                    .fill(PANEL),
                                );
                                if button
                                    .on_hover_text(path.display().to_string())
                                    .clicked()
                                {
                                    open = Some(path.clone());
                                }
                            });
                        }
                    }
                    ui.add_space(40.0);
                });
        });

    if let Some(dir) = open {
        studio.request_project(&dir);
    }
}

#[derive(Clone, Copy)]
enum WelcomeIcon {
    New,
    Open,
    Vcs,
}

/// One of the three large action tiles in the middle of the Welcome screen.
fn welcome_tile(
    ui: &mut egui::Ui,
    icon: WelcomeIcon,
    label: &str,
    enabled: bool,
    width: f32,
) -> bool {
    let mut clicked = false;
    ui.allocate_ui_with_layout(
        egui::vec2(width, 136.0),
        egui::Layout::top_down(egui::Align::Center),
        |ui| {
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        let sense = if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(egui::vec2(96.0, 96.0), sense);
        let fill = if !enabled {
            WELCOME_TILE_OFF
        } else if response.hovered() {
            Color32::from_rgb(0x5B, 0x83, 0xCD)
        } else {
            WELCOME_TILE
        };
        ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
        paint_welcome_icon(
            ui.painter(),
            rect,
            icon,
            if enabled { Color32::WHITE } else { WELCOME_OFF_TEXT },
        );

        let response = if enabled {
            response
        } else {
            let ticket = match icon {
                WelcomeIcon::New => "RS-002",
                WelcomeIcon::Vcs => "RS-003",
                WelcomeIcon::Open => "RS-002",
            };
            response.on_hover_text(format!("Not available yet ({ticket})"))
        };
        if enabled && response.clicked() {
            clicked = true;
        }

        ui.add_space(10.0);
        let caption = ui.add(
            egui::Label::new(
                RichText::new(label)
                    .size(14.0)
                    .color(if enabled { BRIGHT } else { WELCOME_OFF_TEXT }),
            )
            .sense(if enabled {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            }),
        );
        if enabled && caption.clicked() {
            clicked = true;
        }
    },
    );
    clicked
}

fn welcome_nav_item(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, 52.0),
        if selected {
            egui::Sense::hover()
        } else {
            egui::Sense::click()
        },
    );
    let background = if selected {
        WELCOME_SELECT
    } else if response.hovered() {
        Color32::from_rgb(0x34, 0x37, 0x39)
    } else {
        Color32::TRANSPARENT
    };
    if background != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, 0.0, background);
    }
    ui.painter().text(
        rect.left_center() + egui::vec2(28.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.0),
        if selected {
            Color32::from_rgb(0xF2, 0xF2, 0xF2)
        } else {
            TEXT
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::accesskit::Role::Button, !selected, label)
    });
    response
}

/// Product mark: a white disc with an original blue glyph, painted rather than
/// bundled so there is no icon licensing question.
fn welcome_mark(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let painter = ui.painter();
    let centre = rect.center();
    painter.circle_filled(centre, size * 0.5, Color32::from_rgb(0xF1, 0xF1, 0xF1));
    painter.circle_filled(centre + egui::vec2(-5.0, -6.0), 4.0, WELCOME_SELECT);
    painter.circle_filled(centre + egui::vec2(6.0, -6.0), 4.0, WELCOME_SELECT);
    painter.rect_filled(
        egui::Rect::from_min_max(
            centre + egui::vec2(-10.0, 1.0),
            centre + egui::vec2(10.0, 3.5),
        ),
        1.0,
        WELCOME_SELECT,
    );
    painter.rect_filled(
        egui::Rect::from_min_max(
            centre + egui::vec2(-12.0, 7.0),
            centre + egui::vec2(12.0, 9.5),
        ),
        1.0,
        WELCOME_SELECT,
    );
}

fn paint_welcome_icon(
    painter: &egui::Painter,
    rect: egui::Rect,
    icon: WelcomeIcon,
    color: Color32,
) {
    let centre = rect.center();
    match icon {
        WelcomeIcon::New => {
            painter.rect_filled(
                egui::Rect::from_center_size(centre, egui::vec2(5.0, 40.0)),
                1.0,
                color,
            );
            painter.rect_filled(
                egui::Rect::from_center_size(centre, egui::vec2(40.0, 5.0)),
                1.0,
                color,
            );
        }
        WelcomeIcon::Open => {
            let body = egui::Rect::from_min_max(
                centre + egui::vec2(-22.0, -14.0),
                centre + egui::vec2(22.0, 16.0),
            );
            painter.rect_filled(body, 2.0, color);
            let tab = egui::Rect::from_min_max(
                centre + egui::vec2(-22.0, -21.0),
                centre + egui::vec2(1.0, -13.0),
            );
            painter.rect_filled(tab, 2.0, color);
        }
        WelcomeIcon::Vcs => {
            let stroke = Stroke::new(2.0, color);
            painter.circle_filled(centre + egui::vec2(-14.0, -14.0), 5.0, color);
            painter.circle_filled(centre + egui::vec2(14.0, 0.0), 5.0, color);
            painter.circle_filled(centre + egui::vec2(-14.0, 14.0), 5.0, color);
            painter.line_segment(
                [
                    centre + egui::vec2(-14.0, -9.0),
                    centre + egui::vec2(-14.0, 9.0),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    centre + egui::vec2(-9.0, -14.0),
                    centre + egui::vec2(9.0, 0.0),
                ],
                stroke,
            );
        }
    }
}

fn paint_gear(painter: &egui::Painter, rect: egui::Rect) {
    let centre = rect.center();
    painter.circle_stroke(centre, 7.0, Stroke::new(2.0, MUTED));
    for index in 0..8 {
        let angle = index as f32 * std::f32::consts::TAU / 8.0;
        let dir = egui::vec2(angle.cos(), angle.sin());
        painter.line_segment(
            [centre + dir * 8.0, centre + dir * 10.5],
            Stroke::new(2.0, MUTED),
        );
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

/// Underline a diagnostic range below the laid-out text. Ranges that span
/// rows are drawn as one segment per row; the scan is capped so one huge
/// diagnostic cannot stall a frame.
fn paint_underline(
    ui: &egui::Ui,
    galley: &egui::Galley,
    galley_pos: egui::Pos2,
    start: usize,
    end: usize,
    severity: crate::lsp::Severity,
) {
    let color = match severity {
        crate::lsp::Severity::Error => ERROR,
        crate::lsp::Severity::Warning => WARNING,
        crate::lsp::Severity::Info => ACCENT,
        crate::lsp::Severity::Hint => MUTED,
    };
    let stroke = egui::Stroke::new(1.0, color);
    let painter = ui.painter();
    let mut index = start;
    let mut guard = 0;
    while index <= end && guard < 4000 {
        let rect = galley.pos_from_cursor(egui::text::CCursor::new(index));
        let row_y = rect.min.y;
        let mut last = index;
        while last < end && guard < 4000 {
            let next = galley.pos_from_cursor(egui::text::CCursor::new(last + 1));
            if (next.min.y - row_y).abs() > 0.5 {
                break;
            }
            last += 1;
            guard += 1;
        }
        let end_rect = galley.pos_from_cursor(egui::text::CCursor::new(last));
        let y = rect.max.y + 1.0;
        let x1 = rect.min.x;
        let x2 = end_rect.min.x.max(x1 + 4.0);
        painter.line_segment(
            [
                galley_pos + egui::vec2(x1, y),
                galley_pos + egui::vec2(x2, y),
            ],
            stroke,
        );
        if last == end {
            break;
        }
        index = last + 1;
    }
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
    let active_path = studio.doc().map(|doc| doc.path.clone()).unwrap_or_default();

    // Diagnostic ranges as char offsets, for underlines under the text. LSP
    // columns are UTF-16 units, so they go through offset_at like everything
    // else that crosses the protocol boundary.
    let squiggles: Vec<(usize, usize, crate::lsp::Severity)> = studio
        .doc()
        .map(|doc| {
            let diagnostics = studio.lsp_diagnostics(&doc.path);
            diagnostics
                .iter()
                .map(|diagnostic| {
                    (
                        crate::lsp::offset_at(&doc.text, diagnostic.line, diagnostic.start_col),
                        crate::lsp::offset_at(&doc.text, diagnostic.line, diagnostic.end_col),
                        diagnostic.severity,
                    )
                })
                .collect()
        })
        .unwrap_or_default();

    egui::ScrollArea::both()
        .auto_shrink([false, false])
        // One scroll state per tab, so switching tabs returns to the same place.
        .id_salt(("editor-scroll", &active_path))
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
                        let diagnostic_lines: std::collections::HashMap<
                            usize,
                            crate::lsp::Severity,
                        > = studio
                            .doc()
                            .map(|doc| {
                                crate::lsp::worst_per_line(&studio.lsp_diagnostics(&doc.path))
                            })
                            .unwrap_or_default();
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for line in 1..=line_count {
                            let color = diagnostic_lines
                                .get(&(line - 1))
                                .map(|severity| match severity {
                                    crate::lsp::Severity::Error => ERROR,
                                    crate::lsp::Severity::Warning => WARNING,
                                    crate::lsp::Severity::Info => ACCENT,
                                    crate::lsp::Severity::Hint => GUTTER,
                                })
                                .unwrap_or(GUTTER);
                            ui.add_sized(
                                egui::vec2(gutter_width - 6.0, row_height),
                                egui::Label::new(
                                    RichText::new(line.to_string())
                                        .monospace()
                                        .size(EDITOR_FONT)
                                        .color(color),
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

                let mut ctrl_click: Option<usize> = None;
                let (editor_id, buffer_path, buffer_name, cursor_now, _caret_range) = {
                    let doc = studio.doc_mut().unwrap();
                    let buffer_name = doc.file_name();
                    let buffer_path = doc.path.clone();
                    let editor_id = egui::Id::unique(("code-editor", &buffer_path));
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

                    for (start, end, severity) in &squiggles {
                        paint_underline(
                            ui,
                            &output.galley,
                            output.galley_pos,
                            *start,
                            *end,
                            *severity,
                        );
                    }

                    let max = doc.text.chars().count();
                    let caret_range = output.cursor_range.map(|range| {
                        (
                            range.primary.index.0.min(max),
                            range.secondary.index.0.min(max),
                        )
                    });
                    if output.response.clicked()
                        && ui.input(|i| i.modifiers.command)
                    {
                        if let Some((primary, _)) = caret_range {
                            ctrl_click = Some(primary);
                        }
                    }
                    let cursor_now = caret_range.map(|(primary, _)| {
                        let consumed: String = doc.text.chars().take(primary).collect();
                        let line = consumed.matches('\n').count() + 1;
                        let column = consumed.rsplit('\n').next().unwrap_or("").chars().count() + 1;
                        (line, column)
                    });

                    // The widget already wrote its edit into `text`; diff it
                    // against the last recorded revision so this tab's history
                    // gets exactly one entry (or a coalesced typing run).
                    let before = doc.caret_state();
                    let after = caret_range
                        .map(|(primary, secondary)| Caret {
                            primary,
                            secondary,
                        })
                        .unwrap_or(before);
                    doc.record_typed_change(before, after);
                    if let Some((primary, secondary)) = caret_range {
                        doc.set_caret(primary, secondary);
                    }
                    (editor_id, buffer_path, buffer_name, cursor_now, caret_range)
                };
                let _ = buffer_name;
                // Typing this frame may have changed the buffer; the server
                // only hears about real changes.
                studio.lsp_did_change(&buffer_path);

                if let Some(offset) = ctrl_click {
                    if let Err(message) = studio.goto_declaration_at(&buffer_path, offset) {
                        studio.banner = Some(Banner::Error(message));
                    }
                }

                if let Some(position) = cursor_now {
                    studio.cursor = position;
                }

                // Precedence: an explicit find hit or build-error link wins,
                // then the caret/selection remembered for this tab (tab switch,
                // Back/Forward or undo), then the widget's own state.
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
                let restore = studio
                    .restore_editor
                    .as_ref()
                    .filter(|(path, _, _)| path == &buffer_path)
                    .map(|(_, primary, secondary)| (*primary, *secondary));
                let target = find_offset
                    .map(|offset| (offset, offset))
                    .or_else(|| goto_offset.map(|offset| (offset, offset)))
                    .or(restore);
                if let Some((primary, secondary)) = target {
                    let max = text.chars().count();
                    let primary = primary.min(max);
                    let secondary = secondary.min(max);
                    let mut state = egui::text_edit::TextEditState::load(ui.ctx(), editor_id)
                        .unwrap_or_default();
                    state.cursor.set_char_range(Some(egui::text::CCursorRange {
                        primary: egui::text::CCursor::new(primary),
                        secondary: egui::text::CCursor::new(secondary),
                        h_pos: None,
                    }));
                    state.store(ui.ctx(), editor_id);
                    if let Some(doc) = studio.doc_mut() {
                        doc.set_caret(primary, secondary);
                    }
                    ui.memory_mut(|m| m.request_focus(editor_id));
                    studio.cursor = line_col_at(&text, primary);
                }
                if studio.caret.as_ref().map(|(p, _)| p == &buffer_path).unwrap_or(false) {
                    studio.caret = None;
                }
                if studio.goto.as_ref().map(|(p, _)| p == &buffer_path).unwrap_or(false) {
                    studio.goto = None;
                }
                if studio
                    .restore_editor
                    .as_ref()
                    .map(|(p, _, _)| p == &buffer_path)
                    .unwrap_or(false)
                {
                    studio.restore_editor = None;
                }
            });
        });
}

fn declaration_candidates_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.declaration_candidates_open {
        return;
    }
    let candidates = studio.declaration_candidates.clone();
    let mut choice = None;
    let mut close = false;
    egui::Window::new("Choose declaration")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label("Several declarations match this reference in the active variant.");
            for (index, declaration) in candidates.iter().enumerate() {
                let label = format!("{}:{}", declaration.path.display(), declaration.line);
                if ui.selectable_label(false, label).clicked() {
                    choice = Some(index);
                }
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
        });
    if let Some(index) = choice {
        studio.choose_declaration(index);
    } else if close {
        studio.declaration_candidates.clear();
        studio.declaration_candidates_open = false;
    }
}

/// Quick Documentation window (F1): plain text of whatever the language
/// server returned for the symbol at the caret.
fn hover_popup(ui: &mut egui::Ui, studio: &mut Studio) {
    let Some(text) = studio.hover_text.clone() else {
        return;
    };
    let mut close = false;
    egui::Window::new("Quick Documentation")
        .collapsible(false)
        .resizable(true)
        .default_width(520.0)
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 70.0))
        .show(ui.ctx(), |ui| {
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.label(RichText::new(text).monospace().size(11.5).color(TEXT));
                });
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if close {
        studio.hover_text = None;
    }
}

/// Find Usages results (Alt+F7), as a chooser like the declaration dialog.
fn references_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.references_open {
        return;
    }
    let references = studio.references.clone();
    let mut choice = None;
    let mut close = false;
    egui::Window::new("Usages")
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(format!("{} usages", references.len()))
                    .size(11.0)
                    .color(MUTED),
            );
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (index, location) in references.iter().enumerate() {
                        let name = location
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| location.path.display().to_string());
                        let label = format!(
                            "{name}:{}:{}",
                            location.line + 1,
                            location.character + 1
                        );
                        if ui.selectable_label(false, label).clicked() {
                            choice = Some(index);
                        }
                    }
                });
            if ui.button("Cancel").clicked() {
                close = true;
            }
        });
    if let Some(index) = choice {
        studio.open_reference(index);
    } else if close {
        studio.references.clear();
        studio.references_open = false;
    }
}

/// Completion popup (Ctrl+Space). Arrow keys and Enter/Tab are consumed in
/// `shortcuts`, so this only renders the candidate list.
fn completion_popup(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.completion_open {
        return;
    }
    let items = studio.completions.clone();
    let selected = studio.completion_index;
    let mut accept = None;
    let mut close = false;
    egui::Window::new("Completion")
        .collapsible(false)
        .resizable(false)
        .default_width(420.0)
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 40.0))
        .show(ui.ctx(), |ui| {
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (index, item) in items.iter().enumerate() {
                        let label = match &item.detail {
                            Some(detail) => format!("{}  {detail}", item.label),
                            None => item.label.clone(),
                        };
                        if ui.selectable_label(index == selected, label).clicked() {
                            accept = Some(index);
                        }
                    }
                });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Up/Down move - Enter/Tab accept - Esc close")
                        .size(10.0)
                        .color(MUTED),
                );
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if let Some(index) = accept {
        studio.apply_completion(index);
    } else if close {
        studio.close_completion();
    }
}

/// Quick fixes (Alt+Enter): choose one action and apply its edit/command.
fn code_actions_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.code_actions_open {
        return;
    }
    let actions = studio.code_actions.clone();
    let mut choice = None;
    let mut close = false;
    egui::Window::new("Quick Fixes")
        .collapsible(false)
        .resizable(true)
        .default_width(480.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            for (index, action) in actions.iter().enumerate() {
                let label = match &action.kind {
                    Some(kind) => format!("{}  ({kind})", action.title),
                    None => action.title.clone(),
                };
                if ui.selectable_label(false, label).clicked() {
                    choice = Some(index);
                }
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
        });
    if let Some(index) = choice {
        if let Err(message) = studio.apply_code_action(index) {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.code_actions.clear();
        studio.code_actions_open = false;
    }
}

/// Rename Symbol (Shift+F6): type the new name, then apply the server's
/// workspace edit across every affected file.
fn rename_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.rename_open {
        return;
    }
    let mut apply = false;
    let mut close = false;
    egui::Window::new("Rename Symbol")
        .collapsible(false)
        .resizable(false)
        .default_width(360.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("New name").size(11.0).color(MUTED));
            let response = ui.text_edit_singleline(&mut studio.rename_query);
            if studio.rename_focus {
                response.request_focus();
                studio.rename_focus = false;
            }
            let enter = response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                if ui.button("Rename").clicked() || enter {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if apply {
        if let Err(message) = studio.apply_rename() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.rename_open = false;
    }
}

/// Parameter Info popup (Ctrl+P): the active overload and parameter.
fn signature_popup(ui: &mut egui::Ui, studio: &mut Studio) {
    let Some(help) = studio.signature_help.clone() else {
        return;
    };
    let active = help
        .active_signature
        .min(help.signatures.len().saturating_sub(1));
    let signature = help.signatures.get(active).cloned().unwrap_or_default();
    let mut close = false;
    egui::Window::new("Parameter Info")
        .collapsible(false)
        .resizable(false)
        .default_width(420.0)
        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -40.0))
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(signature)
                    .monospace()
                    .size(12.0)
                    .color(TEXT),
            );
            if let Some(parameter) = help.active_parameter {
                ui.label(
                    RichText::new(format!("Parameter {}", parameter + 1))
                        .size(10.5)
                        .color(ACCENT),
                );
            }
            if help.signatures.len() > 1 {
                ui.label(
                    RichText::new(format!("{}/{} overloads", active + 1, help.signatures.len()))
                        .size(10.0)
                        .color(MUTED),
                );
            }
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if close {
        studio.signature_help = None;
    }
}

/// Go to Symbol (Ctrl+Alt+Shift+N): query the server, choose a hit.
fn symbol_search_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.symbols_open {
        return;
    }
    let mut open = true;
    let mut chosen: Option<usize> = None;
    let mut request = false;
    egui::Window::new("Go to Symbol")
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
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
                egui::TextEdit::singleline(&mut studio.symbols_query)
                    .id(ui.make_persistent_id("symbol-search-field"))
                    .desired_width(f32::INFINITY)
                    .hint_text("Symbol name"),
            );
            if studio.symbols_focus {
                response.request_focus();
                studio.symbols_focus = false;
            }
            if response.changed() {
                // The old hits no longer match the text.
                studio.symbols_results.clear();
                studio.symbols_index = 0;
            }
            if response.has_focus() {
                if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                    studio.symbol_step(1);
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                    studio.symbol_step(-1);
                }
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if studio.symbols_results.is_empty() {
                        request = true;
                    } else {
                        chosen = Some(studio.symbols_index);
                    }
                }
            }
            ui.label(
                RichText::new("Enter searches, then opens the selected hit")
                    .size(10.0)
                    .color(MUTED),
            );
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if studio.symbols_results.is_empty() {
                        ui.label(
                            RichText::new("Type a name and press Enter")
                                .size(11.0)
                                .color(MUTED),
                        );
                    }
                    for (index, symbol) in studio.symbols_results.iter().enumerate() {
                        let file = symbol
                            .location
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default();
                        let label = format!(
                            "{}  ({file}:{})",
                            symbol.name,
                            symbol.location.line + 1
                        );
                        if ui
                            .selectable_label(index == studio.symbols_index, label)
                            .clicked()
                        {
                            chosen = Some(index);
                        }
                    }
                });
        });
    if request {
        if let Err(message) = studio.request_symbols() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if let Some(index) = chosen {
        studio.open_symbol_result(index);
    } else if !open {
        studio.symbols_open = false;
    }
}

/// Bookmarks list (Shift+F11): open or review the F11 marks.
fn bookmarks_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.bookmarks_open {
        return;
    }
    let mut open = true;
    let mut chosen = None;
    let bookmarks = studio.bookmarks.clone();
    egui::Window::new("Bookmarks")
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .open(&mut open)
        .frame(
            egui::Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(12)),
        )
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("F11 toggles a bookmark on the caret's line")
                    .size(10.0)
                    .color(MUTED),
            );
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if bookmarks.is_empty() {
                        ui.label(RichText::new("No bookmarks").size(11.0).color(MUTED));
                    }
                    for (index, bookmark) in bookmarks.iter().enumerate() {
                        let name = bookmark
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default();
                        let label = format!("{name}:{}  {}", bookmark.line, bookmark.label);
                        if ui.selectable_label(false, label).clicked() {
                            chosen = Some(index);
                        }
                    }
                });
        });
    if let Some(index) = chosen {
        studio.open_bookmark(index);
    } else if !open {
        studio.bookmarks_open = false;
    }
}

/// Go to Line (Ctrl+G).
fn goto_line_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.goto_line_open {
        return;
    }
    let mut apply = false;
    let mut close = false;
    egui::Window::new("Go to Line")
        .collapsible(false)
        .resizable(false)
        .default_width(260.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            let response = ui.add(
                egui::TextEdit::singleline(&mut studio.goto_line_query)
                    .id(ui.make_persistent_id("goto-line-field"))
                    .desired_width(f32::INFINITY)
                    .hint_text("Line number"),
            );
            if studio.goto_line_focus {
                response.request_focus();
                studio.goto_line_focus = false;
            }
            let enter =
                response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                if ui.button("Go").clicked() || enter {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if apply {
        if let Err(message) = studio.apply_goto_line() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.goto_line_open = false;
    }
}

/// Local History (Ctrl+Alt+H): saved revisions of the active file, newest
/// first, restoring one as a single undo step.
fn local_history_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.local_history_open {
        return;
    }
    let entries = studio.local_history.clone();
    let mut open = true;
    let mut restore = None;
    egui::Window::new("Local History")
        .collapsible(false)
        .resizable(true)
        .default_width(520.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .open(&mut open)
        .frame(
            egui::Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(12)),
        )
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Revisions are stored when a file is overwritten by a save.")
                    .size(10.0)
                    .color(MUTED),
            );
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if entries.is_empty() {
                        ui.label(
                            RichText::new("No saved revisions for this file")
                                .size(11.0)
                                .color(MUTED),
                        );
                    }
                    for (index, entry) in entries.iter().enumerate() {
                        let label = format!(
                            "{}  ({} bytes)",
                            crate::studio::format_timestamp(entry.stamp),
                            entry.bytes
                        );
                        if ui.selectable_label(false, label).clicked() {
                            restore = Some(index);
                        }
                    }
                });
        });
    if let Some(index) = restore {
        if let Err(message) = studio.restore_history(index) {
            studio.banner = Some(Banner::Error(message));
        }
    } else if !open {
        studio.local_history_open = false;
    }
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

fn wizard_field(
    ui: &mut egui::Ui,
    label: &str,
    id: &str,
    text: &mut String,
    width: f32,
) -> egui::Response {
    let mut response = None;
    ui.horizontal(|ui| {
        let caption = ui.add_sized(
            [132.0, 20.0],
            egui::Label::new(RichText::new(label).size(12.0)).truncate(),
        );
        response = Some(
            ui.add_sized(
                [width, 22.0],
                egui::TextEdit::singleline(text).id(egui::Id::unique(id)),
            )
            .labelled_by(caption.id),
        );
    });
    response.expect("a field row")
}

/// Welcome -> New Project. One fully supported template; the configuration
/// page only offers choices the generator honors.
fn new_project_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    let Some(mut wizard) = studio.new_project.take() else {
        return;
    };

    #[derive(Clone, Copy, PartialEq)]
    enum Action {
        Next,
        Back,
        Cancel,
        Finish,
    }
    let mut action: Option<Action> = None;
    let mut browse = false;
    let width = if wizard.step == WizardStep::Template {
        640.0
    } else {
        600.0
    };

    egui::Window::new("New Project")
        .collapsible(false)
        .resizable(false)
        .default_width(width)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .frame(
            egui::Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(18)),
        )
        .show(ui.ctx(), |ui| {
            ui.set_width(width);
            match wizard.step {
                WizardStep::Template => {
                    ui.label(
                        RichText::new("Choose a project template")
                            .size(15.0)
                            .strong()
                            .color(BRIGHT),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(
                            "The template creates the project structure and starter source.",
                        )
                        .size(11.0)
                        .color(MUTED),
                    );
                    ui.add_space(12.0);
                    egui::Frame::NONE
                        .fill(Color32::from_rgb(0x4A, 0x6F, 0xB5))
                        .stroke(Stroke::new(1.0, ACCENT))
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(TEMPLATE_NAME)
                                    .size(13.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            );
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(
                                    "Creates one activity with a centered text view you can edit.",
                                )
                                .size(10.5)
                                .color(Color32::from_rgb(0xD7, 0xE3, 0xF7)),
                            );
                        });
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(
                            "Other templates are not available yet. This list only shows templates that generate a working project.",
                        )
                        .size(10.5)
                        .color(MUTED),
                    );

                    ui.add_space(16.0);
                    ui.separator();
                    ui.add_space(8.0);
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if ui.button("Next").clicked() {
                                action = Some(Action::Next);
                            }
                            if ui.button("Cancel").clicked() {
                                action = Some(Action::Cancel);
                            }
                        },
                    );
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        action = Some(Action::Next);
                    }
                }
                WizardStep::Configure => {
                    ui.label(
                        RichText::new(TEMPLATE_NAME)
                            .size(15.0)
                            .strong()
                            .color(BRIGHT),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new("Configure the new project.")
                            .size(11.0)
                            .color(MUTED),
                    );
                    ui.add_space(14.0);

                    if wizard.focus.take() == Some(Field::Name) {
                        ui.memory_mut(|m| m.request_focus(egui::Id::unique("new-project-name")));
                    }
                    let response = wizard_field(
                        ui,
                        "Name",
                        "new-project-name",
                        &mut wizard.app_name,
                        380.0,
                    );
                    if response.changed() {
                        wizard.error = None;
                    }
                    ui.add_space(6.0);
                    let response = wizard_field(
                        ui,
                        "Package name",
                        "new-project-package",
                        &mut wizard.package,
                        380.0,
                    );
                    if response.changed() {
                        wizard.error = None;
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let caption = ui.add_sized(
                            [132.0, 20.0],
                            egui::Label::new(RichText::new("Save location").size(12.0))
                                .truncate(),
                        );
                        let field = ui.add_sized(
                            [300.0, 22.0],
                            egui::TextEdit::singleline(&mut wizard.location)
                                .id(egui::Id::unique("new-project-location")),
                        );
                        field.labelled_by(caption.id);
                        if ui.button("Browse…").clicked() {
                            browse = true;
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let caption = ui.add_sized(
                            [132.0, 20.0],
                            egui::Label::new(RichText::new("Language").size(12.0)).truncate(),
                        );
                        egui::ComboBox::from_id_salt("new-project-language")
                            .selected_text(format!("{} (supported)", wizard.language.label()))
                            .width(220.0)
                            .show_ui(ui, |ui| {
                                for language in crate::newproject::languages() {
                                    ui.selectable_value(
                                        &mut wizard.language,
                                        *language,
                                        language.label(),
                                    );
                                }
                            })
                            .response
                            .labelled_by(caption.id);
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let caption = ui.add_sized(
                            [132.0, 20.0],
                            egui::Label::new(RichText::new("Minimum SDK").size(12.0)).truncate(),
                        );
                        egui::ComboBox::from_id_salt("new-project-min-sdk")
                            .selected_text(format!("API {}", wizard.min_sdk))
                            .width(220.0)
                            .show_ui(ui, |ui| {
                                for sdk in MIN_SDKS {
                                    ui.selectable_value(
                                        &mut wizard.min_sdk,
                                        *sdk,
                                        format!("API {sdk}"),
                                    );
                                }
                            })
                            .response
                            .labelled_by(caption.id);
                    });

                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(format!(
                            "The project goes into {}{}.",
                            wizard.location.trim().trim_end_matches(['/', '\\']),
                            format!("\\{}", wizard.app_name.trim())
                        ))
                        .size(10.5)
                        .color(MUTED),
                    );
                    if let Some(error) = &wizard.error {
                        ui.add_space(6.0);
                        ui.label(RichText::new(error).size(11.5).color(ERROR));
                    }

                    ui.add_space(16.0);
                    ui.separator();
                    ui.add_space(8.0);
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if ui.button("Finish").clicked() {
                                action = Some(Action::Finish);
                            }
                            if ui.button("Cancel").clicked() {
                                action = Some(Action::Cancel);
                            }
                            if ui.button("Back").clicked() {
                                action = Some(Action::Back);
                            }
                        },
                    );
                }
            }
        });

    if browse {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            wizard.location = dir.display().to_string();
            wizard.error = None;
        }
    }

    match action {
        Some(Action::Cancel) => {
            // No filesystem work happens until Finish, so this is enough.
            return;
        }
        Some(Action::Next) => {
            wizard.next();
        }
        Some(Action::Back) => {
            wizard.back();
        }
        Some(Action::Finish) => {
            studio.new_project = Some(wizard);
            match studio.finish_new_project() {
                Ok(_) => {
                    // Discovery is on a worker thread: the window stays live.
                    studio.start_sync();
                    return;
                }
                Err(error) => {
                    if let Some(wizard) = studio.new_project.as_mut() {
                        wizard.error = Some(error);
                    }
                    return;
                }
            }
        }
        None => {}
    }

    studio.new_project = Some(wizard);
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
        PendingSwitch::CloseProject => "Save changes before closing the project?".to_string(),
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

/// A save found a newer file on disk. Nothing is written until one of these
/// buttons is chosen; closing or cancelling leaves the buffer dirty.
fn save_conflict_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    let Some(conflict) = studio.save_conflict.clone() else {
        return;
    };
    let mut action: Option<u8> = None;
    egui::Window::new("File changed on disk")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .frame(
            egui::Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(14)),
        )
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(format!(
                    "{} changed on disk after it was opened here.",
                    conflict.file_name
                ))
                .size(12.0),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Nothing has been written. Overwrite keeps the editor version; Reload takes the disk version.",
                )
                .size(11.0)
                .color(MUTED),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Overwrite disk").clicked() {
                    action = Some(0);
                }
                if ui.button("Reload from disk").clicked() {
                    action = Some(1);
                }
                if ui.button("Cancel").clicked() {
                    action = Some(2);
                }
            });
        });

    match action {
        Some(0) => {
            if let Err(message) = studio.overwrite_save_conflict() {
                studio.banner = Some(Banner::Error(message));
            }
        }
        Some(1) => {
            if let Err(message) = studio.reload_save_conflict() {
                studio.banner = Some(Banner::Error(message));
            }
        }
        Some(2) => studio.cancel_save_conflict(),
        _ => {}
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

fn find_in_files_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.find_in_files.open {
        return;
    }
    let mut reveal = false;
    if ui
        .input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown))
    {
        studio.step_find_in_files(1);
        reveal = true;
    }
    if ui
        .input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp))
    {
        studio.step_find_in_files(-1);
        reveal = true;
    }
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
        if let Err(message) = studio.open_find_in_files_selected() {
            studio.banner = Some(Banner::Error(message));
        }
        return;
    }

    let mut query_changed = false;
    let mut chosen = None;
    let mut open = true;
    egui::Window::new("Find in Files")
        .collapsible(false)
        .resizable(true)
        .default_width(720.0)
        .default_height(460.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .open(&mut open)
        .frame(
            egui::Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(12)),
        )
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                let field_width = (ui.available_width() - 70.0).max(120.0);
                let response = ui.add_sized(
                    [field_width, 22.0],
                    egui::TextEdit::singleline(&mut studio.find_in_files.query)
                        .id(ui.make_persistent_id("find-in-files-field"))
                        .hint_text("Search project"),
                );
                if studio.find_in_files.focus {
                    response.request_focus();
                    studio.find_in_files.focus = false;
                }
                if response.changed() {
                    query_changed = true;
                }
                if ui
                    .checkbox(
                        &mut studio.find_in_files.case_sensitive,
                        RichText::new("Aa").size(11.0),
                    )
                    .on_hover_text("Match case")
                    .changed()
                {
                    query_changed = true;
                }
            });

            let total = studio.find_in_files.total_matches();
            let summary = if studio.find_in_files.query.is_empty() {
                "Type to search all project files".to_string()
            } else if studio.find_in_files.searching {
                "Searching…".to_string()
            } else if let Some(error) = &studio.find_in_files.error {
                error.clone()
            } else if total == 0 {
                "No matches".to_string()
            } else {
                let mut text = format!(
                    "{total} match{} in {} file{}",
                    if total == 1 { "" } else { "es" },
                    studio.find_in_files.results.len(),
                    if studio.find_in_files.results.len() == 1 {
                        ""
                    } else {
                        "s"
                    }
                );
                if studio.find_in_files.truncated {
                    text.push_str(" (showing the first 1000)");
                }
                text
            };
            ui.label(
                RichText::new(summary)
                    .size(11.0)
                    .color(if studio.find_in_files.searching { MUTED } else { TEXT }),
            );
            ui.separator();

            let mut flat = 0;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .max_height(360.0)
                .show(ui, |ui| {
                    if studio.find_in_files.query.is_empty() {
                        ui.label(
                            RichText::new("Search results appear here, grouped by file.")
                                .size(11.0)
                                .color(MUTED),
                        );
                    }
                    let font = FontId::monospace(12.0);
                    for file in &studio.find_in_files.results {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&file.relative)
                                    .size(11.5)
                                    .color(BRIGHT)
                                    .strong(),
                            );
                            ui.label(
                                RichText::new(format!("({})", file.matches.len()))
                                    .size(10.0)
                                    .color(MUTED),
                            );
                        });
                        for hit in &file.matches {
                            let selected = flat == studio.find_in_files.selected;
                            let mut job = egui::text::LayoutJob::default();
                            job.append(
                                &format!("{:>5}: ", hit.line),
                                0.0,
                                egui::TextFormat {
                                    font_id: font.clone(),
                                    color: MUTED,
                                    ..Default::default()
                                },
                            );
                            let chars: Vec<char> = hit.preview.chars().collect();
                            let highlight = hit.highlight.min(chars.len());
                            let end = (highlight + hit.length).min(chars.len());
                            job.append(
                                &chars[..highlight].iter().collect::<String>(),
                                0.0,
                                egui::TextFormat {
                                    font_id: font.clone(),
                                    color: TEXT,
                                    ..Default::default()
                                },
                            );
                            job.append(
                                &chars[highlight..end].iter().collect::<String>(),
                                0.0,
                                egui::TextFormat {
                                    font_id: font.clone(),
                                    color: BRIGHT,
                                    background: Color32::from_rgb(0x4A, 0x6D, 0x3A),
                                    ..Default::default()
                                },
                            );
                            job.append(
                                &chars[end..].iter().collect::<String>(),
                                0.0,
                                egui::TextFormat {
                                    font_id: font.clone(),
                                    color: TEXT,
                                    ..Default::default()
                                },
                            );
                            let response = ui.selectable_label(selected, job);
                            if selected && reveal {
                                response.scroll_to_me(Some(egui::Align::Center));
                            }
                            if response.clicked() {
                                chosen = Some(flat);
                            }
                            flat += 1;
                        }
                    }
                });
            ui.separator();
            ui.label(
                RichText::new("Enter open - Esc close - Up/Down select - Ctrl+Shift+F")
                    .size(10.0)
                    .color(MUTED),
            );
        });

    if query_changed {
        studio.start_find_in_files();
    }
    if let Some(index) = chosen {
        if let Err(message) = studio.open_find_in_files_hit(index) {
            studio.banner = Some(Banner::Error(message));
        }
    } else if !open {
        studio.close_find_in_files();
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
        if self.studio.is_running() || self.studio.sync.is_running() {
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }
        draw(ui, &mut self.studio);
    }
}
