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
/// Subtle tint behind the caret's line, lighter than the editor background.
const CURRENT_LINE: Color32 = Color32::from_rgb(0x33, 0x36, 0x38);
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
    // Local inspections are line-based and hash-guarded, so this is cheap on
    // a frame without edits and feeds both the Problems tab and the editor.
    studio.refresh_inspections();
    shortcuts(ui, studio);
    if studio.project.is_none() {
        // A dedicated pre-project screen: no editor toolbar, file tree, rail or
        // Build pane behind it.
        welcome_screen(ui, studio);
        pending_dialog(ui, studio);
        new_project_dialog(ui, studio);
        find_action_shortcut(ui, studio);
        find_action_dialog(ui, studio);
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
    // After the terminal: its Ctrl+Shift+A has priority while it is focused,
    // because terminal_view consumes the key earlier in the frame.
    find_action_shortcut(ui, studio);
    edit_configurations_dialog(ui, studio);
    declaration_candidates_dialog(ui, studio);
    hover_popup(ui, studio);
    references_dialog(ui, studio);
    completion_popup(ui, studio);
    code_actions_dialog(ui, studio);
    rename_dialog(ui, studio);
    signature_popup(ui, studio);
    symbol_search_dialog(ui, studio);
    struct_search_dialog(ui, studio);
    bookmarks_dialog(ui, studio);
    goto_line_dialog(ui, studio);
    local_history_dialog(ui, studio);
    recent_locations_dialog(ui, studio);
    new_file_dialog(ui, studio);
    delete_file_dialog(ui, studio);
    rename_file_dialog(ui, studio);
    recovery_dialog(ui, studio);
    surround_dialog(ui, studio);
    intentions_dialog(ui, studio);
    generate_dialog(ui, studio);
    generate_methods_dialog(ui, studio);
    refactor_dialog(ui, studio);
    diff_dialog(ui, studio);
    class_search_dialog(ui, studio);
    markdown_preview_dialog(ui, studio);
    settings_dialog(ui, studio);
    keymap_dialog(ui, studio);
    clipboard_dialog(ui, studio);
    gradle_tasks_dialog(ui, studio);
    resource_manager_dialog(ui, studio);
    apk_analyzer_dialog(ui, studio);
    device_manager_dialog(ui, studio);
    database_inspector_dialog(ui, studio);
    profiler_dialog(ui, studio);
    wireless_pairing_dialog(ui, studio);
    avd_wizard_dialog(ui, studio);
    convert_dialog(ui, studio);
    encoding_dialog(ui, studio);
    live_templates_dialog(ui, studio);
    blame_dialog(ui, studio);
    emoji_dialog(ui, studio);
    coverage_dialog(ui, studio);
    line_filter_dialog(ui, studio);
    pending_dialog(ui, studio);
    save_conflict_dialog(ui, studio);
    goto_file_dialog(ui, studio);
    file_structure_dialog(ui, studio);
    recent_files_dialog(ui, studio);
    find_in_files_dialog(ui, studio);
    new_project_dialog(ui, studio);
    find_action_dialog(ui, studio);
}

/// Parse a keymap shortcut like "Ctrl+Shift+Z" into egui parts.
fn parse_shortcut(text: &str) -> Option<(egui::Modifiers, egui::Key)> {
    let mut modifiers = egui::Modifiers::NONE;
    let mut key = None;
    for part in text.split('+') {
        let part = part.trim();
        match part.to_lowercase().as_str() {
            "ctrl" | "cmd" | "command" | "meta" => {
                modifiers = modifiers.plus(egui::Modifiers::COMMAND)
            }
            "shift" => modifiers = modifiers.plus(egui::Modifiers::SHIFT),
            "alt" | "option" => modifiers = modifiers.plus(egui::Modifiers::ALT),
            "/" => key = Some(egui::Key::Slash),
            other => key = Some(egui::Key::from_name(&other.to_uppercase())?),
        }
    }
    Some((modifiers, key?))
}

/// Whether the rebindable `action` was pressed this frame (consuming the key).
fn keymap_pressed(ctx: &egui::Context, studio: &Studio, action: &str) -> bool {
    let Some(binding) = studio.keymap.binding(action) else {
        return false;
    };
    let Some((modifiers, key)) = parse_shortcut(binding) else {
        return false;
    };
    ctx.input_mut(|i| i.consume_key(modifiers, key))
}

fn shortcuts(ui: &mut egui::Ui, studio: &mut Studio) {
    let ctx = ui.ctx().clone();
    // Keep a clipboard ring: the native copy still happens, we only observe it.
    let copied = ctx.input(|i| {
        i.events
            .iter()
            .any(|event| matches!(event, egui::Event::Copy | egui::Event::Cut))
    });
    if copied {
        studio.remember_selection_in_clipboard();
    }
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
    // Intention actions (Alt+Enter): local refactorings plus LSP quick fixes.
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::Enter)) {
        studio.open_intentions();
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
    if keymap_pressed(&ctx, studio, "Save") {
        save(studio);
    }
    if keymap_pressed(&ctx, studio, "Go to File") {
        studio.open_goto_file();
    }
    // Structural Search keeps Ctrl+Shift+F free for Find in Files.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::F,
        )
    }) {
        studio.open_struct_search();
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::F,
        )
    }) {
        studio.open_find_in_files();
    }
    if keymap_pressed(&ctx, studio, "Find") {
        studio.open_find();
    }
    if keymap_pressed(&ctx, studio, "Replace") {
        studio.open_replace();
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::E,
        )
    }) {
        studio.open_recent_locations();
    }
    // Line commands: whole document or selection.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::S,
        )
    }) {
        studio.apply_line_operation(crate::studio::LineOperation::Sort);
    }
    if keymap_pressed(&ctx, studio, "Settings") {
        studio.open_settings();
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::U,
        )
    }) {
        studio.apply_line_operation(crate::studio::LineOperation::RemoveDuplicates);
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::W,
        )
    }) {
        studio.apply_line_operation(crate::studio::LineOperation::TrimWhitespace);
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::E,
        )
    }) {
        studio.apply_line_operation(crate::studio::LineOperation::ToggleLineEndings);
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::T,
        )
    }) {
        studio.open_surround();
    }
    // Refactorings, on Android Studio's bindings.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::V,
        )
    }) {
        studio.open_refactor(crate::studio::RefactorKind::ExtractVariable);
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::M,
        )
    }) {
        studio.open_refactor(crate::studio::RefactorKind::ExtractMethod);
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::N,
        )
    }) {
        if let Err(message) = studio.inline_at_caret() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F6)) {
        if let Err(message) = studio.open_change_signature() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    // Generate code. Alt+Insert stays New File, so this uses Ctrl+Shift+G.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::G,
        )
    }) {
        studio.open_generate();
    }
    if keymap_pressed(&ctx, studio, "Optimize Imports") {
        studio.optimize_imports_active();
    }
    // APK Analyzer: pick a package and list its entries.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::A,
        )
    }) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Android package", &["apk", "aab", "zip"])
            .pick_file()
        {
            studio.load_apk(&path);
        }
    }
    // Coverage: pick a JaCoCo XML report.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::F11,
        )
    }) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("JaCoCo report", &["xml"])
            .pick_file()
        {
            studio.load_coverage(&path);
        }
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::U,
        )
    }) {
        studio.toggle_case_selection();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::J)) {
        studio.templates_open = true;
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::C,
        )
    }) {
        studio.convert_open = true;
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::Insert,
        )
    }) {
        if let Err(message) = studio.new_scratch_file("kt") {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::B,
        )
    }) {
        studio.open_blame();
    }
    // Copy the caret's file:line:column reference.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::C,
        )
    }) {
        if let Some(doc) = studio.doc() {
            let reference =
                crate::pathactions::file_reference(&doc.path, studio.cursor.0, studio.cursor.1);
            ctx.copy_text(reference);
        }
    }
    // Reveal the active file in the OS file manager.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::X,
        )
    }) {
        if let Some(path) = studio.doc().map(|doc| doc.path.clone()) {
            let (program, args) = crate::pathactions::explorer_command(&path);
            let _ = std::process::Command::new(program).args(args).spawn();
        }
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::M,
        )
    }) {
        studio.open_markdown_preview();
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::V,
        )
    }) {
        studio.clipboard_open = true;
    }
    // File operations.
    if keymap_pressed(&ctx, studio, "New File") {
        studio.open_new_file();
    }
    if keymap_pressed(&ctx, studio, "Delete File") {
        studio.open_delete_file();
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
    // Rename File (F2), distinct from Rename Symbol (Shift+F6).
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F2)) {
        studio.open_rename_file();
    }
    // Find Usages.
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::F7)) {
        if let Err(message) = studio.lsp_find_usages_at_caret() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    // Reformat Code.
    if keymap_pressed(&ctx, studio, "Format") {
        if let Err(message) = studio.lsp_format_active() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if keymap_pressed(&ctx, studio, "Go to Line") {
        studio.open_goto_line();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::N)) {
        studio.open_class_search();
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
    if keymap_pressed(&ctx, studio, "Toggle Comment") {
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
    // File-level undo is separate from text undo: this restores the last file
    // deleted from disk, even after its tab is gone.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::Z,
        )
    }) {
        if let Err(message) = studio.undo_file_delete() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    // Smart indent: plain Enter keeps the line's indentation and adds a level
    // after an opening bracket. Shift+Enter still inserts a bare newline.
    if editor_focused && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
    {
        studio.smart_newline();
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
    if keymap_pressed(&ctx, studio, "Close Tab") {
        studio.request_close_tab(studio.active_tab);
    }
    if keymap_pressed(&ctx, studio, "Reopen Tab") {
        if let Err(message) = studio.reopen_closed_tab() {
            studio.banner = Some(Banner::Error(message));
        }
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
    if keymap_pressed(&ctx, studio, "Build") {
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
    const DIGITS: [egui::Key; 10] = [
        egui::Key::Num0,
        egui::Key::Num1,
        egui::Key::Num2,
        egui::Key::Num3,
        egui::Key::Num4,
        egui::Key::Num5,
        egui::Key::Num6,
        egui::Key::Num7,
        egui::Key::Num8,
        egui::Key::Num9,
    ];
    for (slot, key) in DIGITS.iter().enumerate() {
        if ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT), *key)
        }) {
            if let Some(path) = studio.doc().map(|doc| doc.path.clone()) {
                let line = studio.cursor.0;
                studio.toggle_numbered_bookmark(slot as u8, &path, line);
            }
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, *key)) {
            studio.goto_numbered_bookmark(slot as u8);
        }
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::E,
        )
    }) {
        studio.emojis_open = true;
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::L,
        )
    }) {
        studio.line_filter_open = true;
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::M,
        )
    }) {
        if let Err(message) = studio.export_markdown_html() {
            studio.banner = Some(Banner::Error(message));
        }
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
        studio.recent_locations_open = false;
        studio.new_file_open = false;
        studio.delete_file_open = false;
        studio.surround_open = false;
        studio.intentions_open = false;
        studio.generate_open = false;
        studio.generate_methods_open = false;
        studio.refactor_open = false;
        studio.diff_view = None;
        studio.class_search_open = false;
        studio.markdown_preview_open = false;
        studio.blame_open = false;
        studio.emojis_open = false;
        studio.coverage_open = false;
        studio.settings_open = false;
        studio.line_filter_open = false;
        studio.clipboard_open = false;
        studio.gradle_tasks_open = false;
        studio.apk_analyzer_open = false;
        studio.resource_manager_open = false;
        studio.wireless_open = false;
        studio.avd_wizard_open = false;
        studio.encoding_open = false;
        studio.encoding_error = None;
        studio.terminal_palette = None;
        studio.find_action_open = false;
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
                    if ui.button("Database Inspector…").clicked() {
                        studio.open_database_inspector();
                        ui.close();
                    }
                    if ui.button("Profiler…").clicked() {
                        studio.open_profiler();
                        ui.close();
                    }
                    if ui.button("Resource Manager…").clicked() {
                        studio.open_resource_manager();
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
                    if ui.button("Device Manager…").clicked() {
                        studio.device_manager_open = true;
                        ui.close();
                    }
                    if ui.button("Connect Phone…").clicked() {
                        studio.open_wireless_pairing();
                        ui.close();
                    }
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
                if ui
                    .add_enabled(!running, egui::Button::new(RichText::new("Debug").size(12.0)))
                    .on_hover_text("Attach the Java debugger to the running app (JDWP)")
                    .clicked()
                {
                    match studio.start_debug() {
                        Ok(message) => studio.banner = Some(Banner::Info(message)),
                        Err(message) => studio.banner = Some(Banner::Error(message)),
                    }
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
                                studio.build_tab == BuildTab::Terminal,
                                RichText::new("Terminal").size(11.5),
                            )
                            .on_hover_text("Shell in the project directory")
                            .clicked()
                        {
                            studio.build_tab = BuildTab::Terminal;
                            studio.terminal_focus = true;
                        }
                        if ui
                            .selectable_label(
                                studio.build_tab == BuildTab::DeviceFiles,
                                RichText::new("Devices").size(11.5),
                            )
                            .on_hover_text("Files on the selected device")
                            .clicked()
                        {
                            studio.build_tab = BuildTab::DeviceFiles;
                        }
                        if ui
                            .selectable_label(
                                studio.build_tab == BuildTab::Git,
                                RichText::new("Git").size(11.5),
                            )
                            .on_hover_text("Changed files in this project")
                            .clicked()
                        {
                            studio.build_tab = BuildTab::Git;
                            studio.refresh_git_status();
                        }
                        if ui
                            .selectable_label(
                                studio.build_tab == BuildTab::GitLog,
                                RichText::new("Git Log").size(11.5),
                            )
                            .on_hover_text("Commit graph and the files each commit changed")
                            .clicked()
                        {
                            studio.build_tab = BuildTab::GitLog;
                            studio.refresh_git_log();
                        }
                        if ui
                            .selectable_label(
                                studio.build_tab == BuildTab::RunningDevices,
                                RichText::new("Running Devices").size(11.5),
                            )
                            .on_hover_text("Device controls and mirroring")
                            .clicked()
                        {
                            studio.build_tab = BuildTab::RunningDevices;
                        }
                        if ui
                            .selectable_label(
                                studio.build_tab == BuildTab::Preview,
                                RichText::new("Preview").size(11.5),
                            )
                            .on_hover_text("Rendered preview of the active layout XML")
                            .clicked()
                        {
                            studio.build_tab = BuildTab::Preview;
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
                        if ui
                            .selectable_label(
                                studio.build_tab == BuildTab::Debug,
                                RichText::new("Debug").size(11.5),
                            )
                            .on_hover_text("Debugger: call stack, variables and stepping")
                            .clicked()
                        {
                            studio.build_tab = BuildTab::Debug;
                        }
                        let tests_label = if studio.test_cases.is_empty() {
                            "Tests".to_string()
                        } else {
                            format!("Tests ({})", studio.test_cases.len())
                        };
                        if ui
                            .selectable_label(
                                studio.build_tab == BuildTab::Tests,
                                RichText::new(tests_label).size(11.5),
                            )
                            .on_hover_text("JUnit XML and Gradle test results")
                            .clicked()
                        {
                            studio.build_tab = BuildTab::Tests;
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
                        if studio.is_running() {
                            ui.spinner();
                        }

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
                                ui.add(
                                    egui::TextEdit::singleline(&mut studio.build_filter)
                                        .hint_text("Filter output")
                                        .desired_width(150.0),
                                );
                                if ui
                                    .small_button("Gradle")
                                    .on_hover_text("Task list")
                                    .clicked()
                                {
                                    studio.open_gradle_tasks();
                                }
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
            if studio.build_tab == BuildTab::Terminal {
                terminal_view(ui, studio);
                return;
            }
            if studio.build_tab == BuildTab::DeviceFiles {
                device_files_view(ui, studio);
                return;
            }
            if studio.build_tab == BuildTab::Git {
                git_view(ui, studio);
                return;
            }
            if studio.build_tab == BuildTab::GitLog {
                git_log_view(ui, studio);
                return;
            }
            if studio.build_tab == BuildTab::RunningDevices {
                running_devices_view(ui, studio);
                return;
            }
            if studio.build_tab == BuildTab::Preview {
                layout_preview_view(ui, studio);
                return;
            }
            if studio.build_tab == BuildTab::Logcat {
                logcat_view(ui, studio);
                return;
            }
            if studio.build_tab == BuildTab::Debug {
                debug_view(ui, studio);
                return;
            }
            if studio.build_tab == BuildTab::Tests {
                tests_view(ui, studio);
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
                    let needle = studio.build_filter.trim().to_lowercase();
                    let lines: Vec<String> = run
                        .log
                        .iter()
                        .skip(skip)
                        .filter(|line| {
                            needle.is_empty() || line.to_lowercase().contains(&needle)
                        })
                        .cloned()
                        .collect();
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

/// Colour for one logcat line, by its parsed threadtime level.
///
/// Uses the same parser as the logcat filter model, so a line is coloured by
/// exactly the level the filters see. Continuation lines (stack traces) have
/// no level and stay muted.
fn logcat_color(line: &str) -> Color32 {
    use crate::logcatfilter::LogLevel;
    if line.starts_with("--- process restarted") {
        return WARNING;
    }
    match crate::logcatfilter::parse_threadtime(line).map(|record| record.level) {
        Some(LogLevel::Verbose) | None => MUTED,
        Some(LogLevel::Debug) => Color32::from_rgb(0x7C, 0xA7, 0xE0),
        Some(LogLevel::Info) => Color32::from_rgb(0x8F, 0xC9, 0x7E),
        Some(LogLevel::Warn) => Color32::from_rgb(0xE0, 0x9A, 0x4A),
        Some(LogLevel::Error) => ERROR,
        Some(LogLevel::Fatal) => Color32::from_rgb(0xF2, 0x5B, 0x5B),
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
        ui.add(
            egui::TextEdit::singleline(&mut studio.logcat_tag)
                .hint_text("Tag")
                .desired_width(80.0),
        );
        ui.add(
            egui::TextEdit::singleline(&mut studio.logcat_pid)
                .hint_text("PID")
                .desired_width(50.0),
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
            studio.clear_logcat();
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
                ui.add(
                    egui::Label::new(
                        RichText::new(line)
                            .monospace()
                            .size(11.0)
                            .color(logcat_color(line)),
                    )
                    .wrap_mode(egui::TextWrapMode::Extend),
                );
            }
        });
}

/// Debugger: session toolbar, call stack and variables of the selected frame.
fn debug_view(ui: &mut egui::Ui, studio: &mut Studio) {
    use crate::debugger::SessionState;

    let state = studio.debug.state;
    let paused = studio.debug.is_paused();
    let connected = matches!(
        state,
        SessionState::Attaching
            | SessionState::WaitingForVm
            | SessionState::Running
            | SessionState::Paused
            | SessionState::Suspended
    );

    ui.add_space(2.0);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(paused, egui::Button::new(RichText::new("Step Over").size(11.0)))
            .on_hover_text("Step over the current line")
            .clicked()
        {
            studio.debug_step_over();
        }
        if ui
            .add_enabled(paused, egui::Button::new(RichText::new("Step Into").size(11.0)))
            .on_hover_text("Step into the next call")
            .clicked()
        {
            studio.debug_step_into();
        }
        if ui
            .add_enabled(paused, egui::Button::new(RichText::new("Step Out").size(11.0)))
            .on_hover_text("Step out of the current method")
            .clicked()
        {
            studio.debug_step_out();
        }
        if ui
            .add_enabled(paused, egui::Button::new(RichText::new("Resume").size(11.0)))
            .on_hover_text("Resume the paused thread")
            .clicked()
        {
            studio.debug_resume();
        }
        if ui
            .add_enabled(connected, egui::Button::new(RichText::new("Stop").size(11.0)))
            .on_hover_text("End the debug session")
            .clicked()
        {
            studio.debug_stop();
        }
        ui.separator();
        let (label, color) = debug_state_label(state);
        ui.label(RichText::new(label).size(11.0).strong().color(color));
    });

    if let Some(error) = studio.debug_error.clone() {
        ui.label(RichText::new(error).size(11.0).color(ERROR));
    }

    ui.horizontal(|ui| {
        let thread = studio
            .debug
            .paused_thread
            .map(|id| format!("thread {id}"))
            .unwrap_or_else(|| "no paused thread".to_string());
        ui.label(RichText::new(thread).size(10.5).color(MUTED));
        ui.separator();
        ui.label(
            RichText::new(format!(
                "{} breakpoint(s)",
                studio.debug.breakpoints.len()
            ))
            .size(10.5)
            .color(MUTED),
        );
    });
    ui.separator();

    if !connected {
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                "No debugger attached. Launch the app, then press Debug in the toolbar.",
            )
            .size(11.0)
            .color(MUTED),
        );
        return;
    }

    let frames = studio.debug.frames.clone();
    let selected_frame = studio.debug.selected_frame;
    ui.horizontal(|ui| {
        ui.label(RichText::new("Call Stack").size(11.0).strong().color(BRIGHT));
        ui.label(
            RichText::new(format!("{} frame(s)", frames.len()))
                .size(10.5)
                .color(MUTED),
        );
    });
    let mut select = None;
    egui::ScrollArea::vertical()
        .id_salt("debug-frames")
        .max_height(120.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if frames.is_empty() {
                ui.label(
                    RichText::new("No stack frames. Pause on a breakpoint.")
                        .size(11.0)
                        .color(MUTED),
                );
            }
            for (index, frame) in frames.iter().enumerate() {
                let label = match frame.line {
                    Some(line) => format!("{} {}  ·  line {line}", frame.class, frame.method),
                    None => format!("{} {}", frame.class, frame.method),
                };
                if ui
                    .selectable_label(
                        selected_frame == index,
                        RichText::new(label).monospace().size(11.0),
                    )
                    .clicked()
                {
                    select = Some(index);
                }
            }
        });
    if let Some(index) = select {
        studio.select_debug_frame(index);
    }

    ui.separator();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Variables").size(11.0).strong().color(BRIGHT));
        if ui
            .small_button("Refresh")
            .on_hover_text("Request the locals of the selected frame")
            .clicked()
        {
            studio.debug_refresh_locals();
        }
    });
    let variables = studio.debug.variables.clone();
    egui::ScrollArea::vertical()
        .id_salt("debug-variables")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if variables.is_empty() {
                ui.label(RichText::new("No variables loaded.").size(11.0).color(MUTED));
            }
            for variable in &variables {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&variable.name)
                            .monospace()
                            .size(11.0)
                            .color(ACCENT),
                    );
                    ui.label(RichText::new("=").monospace().size(11.0).color(MUTED));
                    ui.label(
                        RichText::new(&variable.value)
                            .monospace()
                            .size(11.0)
                            .color(TEXT),
                    );
                });
            }
        });

    ui.separator();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Evaluate").size(11.0).strong().color(BRIGHT));
        let width = (ui.available_width() - 90.0).max(80.0);
        ui.add(
            egui::TextEdit::singleline(&mut studio.debug_expression)
                .hint_text("expression")
                .desired_width(width),
        );
        if ui.small_button("Evaluate").clicked() {
            studio.debug_evaluate();
        }
    });
    if let Some(result) = studio.debug.evaluation.clone() {
        ui.label(
            RichText::new(format!("= {result}"))
                .monospace()
                .size(11.0)
                .color(RUN_GREEN),
        );
    }

    ui.separator();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Watches").size(11.0).strong().color(BRIGHT));
        if ui
            .small_button("Add")
            .on_hover_text("Add the expression above as a watch")
            .clicked()
        {
            studio.debug_add_watch();
        }
        if ui
            .small_button("Re-evaluate")
            .on_hover_text("Evaluate every watch against the selected frame")
            .clicked()
        {
            studio.debug_evaluate_watches();
        }
    });
    let watches = studio.watches.clone();
    let watch_results = studio.watch_results.clone();
    let mut remove_watch = None;
    if watches.is_empty() {
        ui.label(RichText::new("No watches.").size(11.0).color(MUTED));
    }
    for (index, watch) in watches.iter().enumerate() {
        ui.horizontal(|ui| {
            if ui
                .small_button("x")
                .on_hover_text("Remove this watch")
                .clicked()
            {
                remove_watch = Some(index);
            }
            ui.label(RichText::new(watch).monospace().size(11.0).color(ACCENT));
            match watch_results.get(index).and_then(|result| result.as_ref()) {
                Some(result) => {
                    ui.label(RichText::new("=").monospace().size(11.0).color(MUTED));
                    ui.label(RichText::new(result).monospace().size(11.0).color(TEXT));
                }
                None => {
                    ui.label(RichText::new("not evaluated").size(10.5).color(MUTED));
                }
            }
        });
    }
    if let Some(index) = remove_watch {
        studio.debug_remove_watch(index);
    }

    ui.separator();
    ui.label(RichText::new("Memory").size(11.0).strong().color(BRIGHT));
    let memory = studio.debug_memory_info();
    egui::Grid::new("debug-memory")
        .num_columns(2)
        .spacing([16.0, 2.0])
        .show(ui, |ui| {
            ui.label(RichText::new("Process").size(10.5).color(MUTED));
            ui.label(
                RichText::new(
                    memory
                        .process_id
                        .map(|pid| pid.to_string())
                        .unwrap_or_else(|| "not attached".to_string()),
                )
                .monospace()
                .size(10.5),
            );
            ui.end_row();
            ui.label(RichText::new("Thread").size(10.5).color(MUTED));
            ui.label(
                RichText::new(
                    memory
                        .thread_id
                        .map(|id| id.to_string())
                        .unwrap_or_else(|| "-".to_string()),
                )
                .monospace()
                .size(10.5),
            );
            ui.end_row();
            ui.label(RichText::new("Frames").size(10.5).color(MUTED));
            ui.label(
                RichText::new(if memory.frame_count == 0 {
                    "0".to_string()
                } else {
                    format!("{} (selected #{})", memory.frame_count, memory.selected_frame)
                })
                .monospace()
                .size(10.5),
            );
            ui.end_row();
            ui.label(RichText::new("Variables").size(10.5).color(MUTED));
            ui.label(
                RichText::new(memory.variable_count.to_string())
                    .monospace()
                    .size(10.5),
            );
            ui.end_row();
        });
}

/// Short label and colour for one debugger session state.
fn debug_state_label(state: crate::debugger::SessionState) -> (&'static str, Color32) {
    use crate::debugger::SessionState;
    match state {
        SessionState::Disconnected => ("Disconnected", MUTED),
        SessionState::Attaching => ("Attaching…", WARNING),
        SessionState::WaitingForVm => ("Waiting for VM…", WARNING),
        SessionState::Running => ("Running", RUN_GREEN),
        SessionState::Paused => ("Paused", ACCENT),
        SessionState::Suspended => ("Suspended", ACCENT),
        SessionState::Stopping => ("Stopping…", WARNING),
        SessionState::Stopped => ("Stopped", MUTED),
        SessionState::Failed => ("Failed", ERROR),
    }
}

/// Map a local inspection severity onto the diagnostic levels the Problems
/// view and the gutter already speak.
fn inspection_severity(severity: crate::inspections::Severity) -> crate::lsp::Severity {
    match severity {
        crate::inspections::Severity::Error => crate::lsp::Severity::Error,
        crate::inspections::Severity::Warning => crate::lsp::Severity::Warning,
        crate::inspections::Severity::WeakWarning => crate::lsp::Severity::Info,
        crate::inspections::Severity::Hint => crate::lsp::Severity::Hint,
    }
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
    // Local inspection findings for the active document, refreshed by the
    // hash-guarded pass at the start of the frame.
    if let Some(tab) = studio.tabs.get(studio.active_tab) {
        for finding in &studio.inspection_findings {
            found.push((
                tab.path.clone(),
                finding.line,
                format!("{} [{}]", finding.message, finding.rule),
                inspection_severity(finding.severity),
            ));
            if found.len() >= 200 {
                break;
            }
        }
    }
    // Lint issues imported from an Android Lint XML report.
    for (path, line, message, severity) in studio.lint_problem_rows() {
        found.push((path, line, message, severity));
        if found.len() >= 200 {
            break;
        }
    }
    found
}

fn problems_view(
    ui: &mut egui::Ui,
    studio: &mut Studio,
    problems: &[(PathBuf, usize, String, crate::lsp::Severity)],
) {
    ui.horizontal(|ui| {
        if ui
            .small_button("Re-inspect")
            .on_hover_text("Run the local inspections on the active file again")
            .clicked()
        {
            studio.reinspect();
        }
        if ui
            .small_button("Import Lint XML…")
            .on_hover_text("Merge an Android Lint report (lint-results.xml) into this list")
            .clicked()
        {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Lint XML", &["xml"])
                .pick_file()
            {
                match studio.import_lint_report(&path) {
                    Ok(added) => {
                        studio.banner = Some(Banner::Info(format!(
                            "Imported {added} lint issue(s) from {}.",
                            path.file_name()
                                .map(|name| name.to_string_lossy().to_string())
                                .unwrap_or_else(|| path.display().to_string())
                        )))
                    }
                    Err(message) => studio.banner = Some(Banner::Error(message)),
                }
            }
        }
        if !studio.lint_issues.is_empty() && ui.small_button("Clear imported").clicked() {
            studio.clear_lint_issues();
        }
        let errors = problems
            .iter()
            .filter(|(_, _, _, severity)| *severity == crate::lsp::Severity::Error)
            .count();
        let warnings = problems
            .iter()
            .filter(|(_, _, _, severity)| *severity == crate::lsp::Severity::Warning)
            .count();
        ui.label(
            RichText::new(format!("{errors} errors, {warnings} warnings"))
                .size(10.5)
                .color(MUTED),
        );
    });
    if problems.is_empty() {
        ui.add_space(6.0);
        ui.label(RichText::new("No problems").size(11.0).color(MUTED));
        return;
    }
    // Group by file in first-appearance order so a file's problems stay
    // together without a sort that would move the build errors around.
    let mut groups: Vec<(
        PathBuf,
        Vec<&(PathBuf, usize, String, crate::lsp::Severity)>,
    )> = Vec::new();
    for problem in problems {
        match groups.iter_mut().find(|(path, _)| path == &problem.0) {
            Some((_, rows)) => rows.push(problem),
            None => groups.push((problem.0.clone(), vec![problem])),
        }
    }
    let mut jump: Option<(PathBuf, usize)> = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (path, rows) in &groups {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                ui.add_space(3.0);
                ui.label(
                    RichText::new(format!("{name}  ({})", rows.len()))
                        .size(11.0)
                        .strong()
                        .color(BRIGHT),
                )
                .on_hover_text(path.display().to_string());
                for (_, number, message, severity) in rows {
                    let (marker, color) = match severity {
                        crate::lsp::Severity::Error => ("E", ERROR),
                        crate::lsp::Severity::Warning => ("W", WARNING),
                        crate::lsp::Severity::Info => ("I", ACCENT),
                        crate::lsp::Severity::Hint => ("H", MUTED),
                    };
                    ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(marker)
                                .size(10.5)
                                .monospace()
                                .color(color),
                        );
                        let link = ui.add(
                            egui::Label::new(
                                RichText::new(format!(":{number}"))
                                    .size(11.5)
                                    .color(ACCENT)
                                    .underline(),
                            )
                            .sense(egui::Sense::click()),
                        );
                        if link.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        link.clone().on_hover_text(format!(
                            "Open {} at line {number}",
                            path.display()
                        ));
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

/// Tests tab: JUnit XML files and pasted Gradle output, summarised and listed.
fn tests_view(ui: &mut egui::Ui, studio: &mut Studio) {
    ui.horizontal(|ui| {
        if ui
            .button("Open JUnit XML…")
            .on_hover_text("Parse a JUnit XML report")
            .clicked()
        {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("JUnit XML", &["xml"])
                .pick_file()
            {
                if let Err(message) = studio.load_junit_report(&path) {
                    studio.test_error = Some(message);
                }
            }
        }
        if ui
            .button("Parse Gradle output")
            .on_hover_text("Parse the text below")
            .clicked()
        {
            studio.parse_gradle_tests();
        }
        ui.checkbox(&mut studio.test_failed_first, "Failed first");
        ui.add(
            egui::TextEdit::singleline(&mut studio.test_filter)
                .id(ui.make_persistent_id("test-filter"))
                .hint_text("Filter tests")
                .desired_width(180.0),
        );
        if ui
            .small_button("Clear")
            .on_hover_text("Discard the current results")
            .clicked()
        {
            studio.test_cases.clear();
            studio.test_error = None;
            studio.test_source.clear();
            studio.test_selected = None;
        }
    });
    ui.add(
        egui::TextEdit::multiline(&mut studio.test_gradle_input)
            .id(ui.make_persistent_id("gradle-test-input"))
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .hint_text("Paste Gradle test output here, then Parse Gradle output"),
    );
    if let Some(error) = &studio.test_error {
        ui.label(RichText::new(error).size(11.0).color(ERROR));
    }
    let summary = crate::testrunner::summarize(&studio.test_cases);
    if summary.total > 0 {
        ui.horizontal(|ui| {
            if !studio.test_source.is_empty() {
                ui.label(
                    RichText::new(&studio.test_source)
                        .size(10.5)
                        .color(MUTED),
                );
            }
            ui.label(
                RichText::new(format!("{} tests", summary.total))
                    .size(11.0)
                    .color(TEXT),
            );
            ui.label(
                RichText::new(format!("{} passed", summary.passed))
                    .size(11.0)
                    .color(RUN_GREEN),
            );
            ui.label(
                RichText::new(format!("{} failed", summary.failed))
                    .size(11.0)
                    .color(if summary.failed > 0 { ERROR } else { MUTED }),
            );
            if summary.errored > 0 {
                ui.label(
                    RichText::new(format!("{} errored", summary.errored))
                        .size(11.0)
                        .color(ERROR),
                );
            }
            if summary.skipped > 0 {
                ui.label(
                    RichText::new(format!("{} skipped", summary.skipped))
                        .size(11.0)
                        .color(MUTED),
                );
            }
            if summary.total_duration_ms > 0 {
                ui.label(
                    RichText::new(format!("{:.2}s", summary.total_duration_ms as f64 / 1000.0))
                        .size(10.5)
                        .color(MUTED),
                );
            }
        });
    }
    ui.separator();
    if studio.test_cases.is_empty() {
        ui.label(
            RichText::new("No test results yet. Load a JUnit XML report or paste Gradle output.")
                .size(11.0)
                .color(MUTED),
        );
        return;
    }
    // Clone the visible rows so the list can mutate the selection while the
    // studio is borrowed by the loop.
    let rows: Vec<(usize, crate::testrunner::TestCase)> = studio
        .visible_test_cases()
        .into_iter()
        .filter_map(|index| studio.test_cases.get(index).cloned().map(|case| (index, case)))
        .collect();
    let detail_height = if studio.test_selected.is_some() { 110.0 } else { 0.0 };
    let list_height = (ui.available_height() - detail_height).max(60.0);
    egui::ScrollArea::vertical()
        .id_salt("test-case-list")
        .max_height(list_height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (index, case) in &rows {
                let (marker, color) = match case.status {
                    crate::testrunner::TestStatus::Passed => ("P", RUN_GREEN),
                    crate::testrunner::TestStatus::Failed => ("F", ERROR),
                    crate::testrunner::TestStatus::Errored => ("E", ERROR),
                    crate::testrunner::TestStatus::Skipped => ("S", MUTED),
                };
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(marker)
                            .size(10.5)
                            .monospace()
                            .color(color),
                    );
                    let label = if case.class.is_empty() {
                        case.name.clone()
                    } else {
                        format!("{} > {}", case.class, case.name)
                    };
                    if ui
                        .selectable_label(
                            studio.test_selected == Some(*index),
                            RichText::new(label).size(11.0),
                        )
                        .clicked()
                    {
                        studio.test_selected = Some(*index);
                    }
                    if let Some(ms) = case.duration_ms {
                        ui.label(RichText::new(format!("{ms} ms")).size(10.0).color(MUTED));
                    }
                });
            }
        });
    // The clicked case's message, with a link into the source file named by
    // its first stack frame.
    let Some(case) = studio
        .test_selected
        .and_then(|index| studio.test_cases.get(index).cloned())
    else {
        return;
    };
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{} > {}", case.class, case.name))
                .size(11.0)
                .strong()
                .color(BRIGHT),
        );
        if let Some((file, line)) = case
            .message
            .as_deref()
            .and_then(crate::studio::test_message_location)
        {
            if ui
                .small_button(format!("Open {file}:{line}"))
                .on_hover_text("Open the source file named by the stack frame")
                .clicked()
            {
                if let Err(message) = studio.open_test_source(&file, line) {
                    studio.banner = Some(Banner::Error(message));
                }
            }
        }
    });
    let message = case.message.unwrap_or_else(|| "(no message)".to_string());
    egui::ScrollArea::vertical()
        .id_salt("test-message")
        .max_height(80.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.label(
                RichText::new(message)
                    .monospace()
                    .size(10.5)
                    .color(TEXT),
            );
        });
}
/// Interactive shell in the Build window.
fn terminal_view(ui: &mut egui::Ui, studio: &mut Studio) {
    studio.ensure_terminal();
    let lines: Vec<String> = studio
        .terminal
        .as_ref()
        .map(|terminal| terminal.log().iter().cloned().collect())
        .unwrap_or_default();
    let output_height = (ui.available_height() - 26.0).max(40.0);
    egui::ScrollArea::vertical()
        .stick_to_bottom(true)
        .max_height(output_height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if lines.is_empty() {
                ui.label(RichText::new("Shell ready").size(11.0).color(MUTED));
            }
            for line in &lines {
                ui.label(RichText::new(line).monospace().size(11.0).color(TEXT));
            }
        });
    ui.horizontal(|ui| {
        let input_id = ui.make_persistent_id("terminal-input");
        // The command palette shortcut works while the command line has focus.
        let focused = ui.memory(|m| m.has_focus(input_id)) || studio.terminal_focus;
        if focused
            && ui.input_mut(|i| {
                i.consume_key(
                    egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
                    egui::Key::A,
                )
            })
        {
            toggle_terminal_palette(studio);
        }
        let palette_open = studio.terminal_palette.is_some();
        let response = ui.add(
            egui::TextEdit::singleline(&mut studio.terminal_input)
                .id(input_id)
                .desired_width(ui.available_width() - 64.0)
                .hint_text("Command"),
        );
        if studio.terminal_focus {
            response.request_focus();
            studio.terminal_focus = false;
        }
        // The palette owns Up/Down/Enter while it is open.
        if response.has_focus() && !palette_open {
            if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                let recalled = studio.terminal_history.previous().map(str::to_string);
                if let Some(entry) = recalled {
                    studio.terminal_input = entry;
                }
            }
            if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                let recalled = studio.terminal_history.next().map(str::to_string);
                studio.terminal_input = recalled.unwrap_or_default();
            }
        }
        let enter = response.has_focus()
            && !palette_open
            && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.button("Run").clicked() || enter {
            if let Err(message) = studio.send_terminal_line() {
                studio.banner = Some(Banner::Error(message));
            }
        }
    });
    if studio.terminal_palette.is_some() {
        terminal_palette_popup(ui, studio);
    }
}

/// Ctrl+Shift+A over the terminal: open the history palette, or close it.
fn toggle_terminal_palette(studio: &mut Studio) {
    if studio.terminal_palette.is_some() {
        studio.terminal_palette = None;
        studio.terminal_focus = true;
        return;
    }
    // The terminal owns the shortcut while focused; never stack both popups.
    studio.find_action_open = false;
    let history = studio.terminal_history.entries().to_vec();
    let mut palette = crate::commandpalette::CommandPalette::new();
    palette.set_commands(
        history
            .iter()
            .map(|command| crate::commandpalette::Command {
                id: command.clone(),
                label: command.clone(),
            })
            .collect(),
    );
    // Seed recency newest-first, matching the history order.
    for command in history.iter().rev() {
        palette.record_use(command);
    }
    studio.terminal_palette = Some(palette);
    studio.terminal_palette_query.clear();
}

/// The command palette popup: fuzzy list of past terminal commands.
fn terminal_palette_popup(ui: &mut egui::Ui, studio: &mut Studio) {
    let Some(mut palette) = studio.terminal_palette.take() else {
        return;
    };
    let mut close = false;
    let mut accepted: Option<String> = None;
    egui::Window::new("Terminal Commands")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .frame(
            egui::Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(10)),
        )
        .show(ui.ctx(), |ui| {
            ui.set_width(420.0);
            // Consume navigation before the text field sees the events.
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
                palette.step(1);
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
                palette.step(-1);
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
                accepted = palette.selected().map(|command| command.id.clone());
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                close = true;
            }
            let response = ui.add(
                egui::TextEdit::singleline(&mut studio.terminal_palette_query)
                    .hint_text("Search command history")
                    .desired_width(f32::INFINITY),
            );
            response.request_focus();
            palette.set_query(&studio.terminal_palette_query);
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let visible: Vec<crate::commandpalette::Command> =
                        palette.visible().into_iter().cloned().collect();
                    if visible.is_empty() {
                        ui.label(
                            RichText::new("No matching commands").size(11.0).color(MUTED),
                        );
                    }
                    let selected = palette.selected().map(|command| command.id.clone());
                    for command in visible {
                        let is_selected = selected.as_deref() == Some(command.id.as_str());
                        let highlights =
                            crate::commandpalette::CommandPalette::highlight_indices(
                                &command.label,
                                &studio.terminal_palette_query,
                            );
                        let galley = command_galley(ui, &command.label, &highlights);
                        if ui.selectable_label(is_selected, galley).clicked() {
                            accepted = Some(command.id.clone());
                        }
                    }
                });
        });
    if let Some(id) = accepted {
        palette.record_use(&id);
        studio.terminal_input = id;
        close = true;
    }
    if close {
        studio.terminal_palette = None;
        studio.terminal_focus = true;
    } else {
        studio.terminal_palette = Some(palette);
    }
}

/// Lay out a command label, accenting the characters the fuzzy query matched.
fn command_galley(
    ui: &egui::Ui,
    label: &str,
    highlights: &[usize],
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::default();
    for (index, ch) in label.chars().enumerate() {
        let highlighted = highlights.contains(&index);
        job.append(
            &ch.to_string(),
            0.0,
            egui::TextFormat {
                font_id: FontId::proportional(12.0),
                color: if highlighted { ACCENT } else { TEXT },
                underline: if highlighted {
                    Stroke::new(1.0, ACCENT)
                } else {
                    Stroke::NONE
                },
                ..Default::default()
            },
        );
    }
    ui.ctx().fonts_mut(|fonts| fonts.layout_job(job))
}

/// Ctrl+Shift+A: toggle Find Action.
///
/// Runs late in the frame on purpose: the terminal's command line consumes the
/// same shortcut earlier while it has focus, which keeps the terminal palette
/// the winner there.
fn find_action_shortcut(ui: &mut egui::Ui, studio: &mut Studio) {
    let pressed = ui.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::A,
        )
    });
    if !pressed {
        return;
    }
    // The terminal palette is part of the terminal workflow: close it first.
    if studio.terminal_palette.is_some() {
        studio.terminal_palette = None;
        studio.terminal_focus = true;
        return;
    }
    if studio.find_action_open {
        studio.find_action_open = false;
        return;
    }
    studio.find_action_open = true;
    studio.find_action_query.clear();
    // Reuse the palette so recency from earlier opens survives.
    studio.find_action_palette.set_commands(studio.find_action_commands());
    studio.find_action_palette.set_query("");
}

/// Find Action popup: every executable IDE action, fuzzy-searchable.
fn find_action_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.find_action_open {
        return;
    }
    let mut palette = std::mem::take(&mut studio.find_action_palette);
    let mut close = false;
    let mut accepted: Option<String> = None;
    egui::Window::new("Find Action")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .frame(
            egui::Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(10)),
        )
        .show(ui.ctx(), |ui| {
            ui.set_width(460.0);
            // Consume navigation before the text field sees the events.
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
                palette.step(1);
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
                palette.step(-1);
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
                accepted = palette.selected().map(|command| command.id.clone());
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                close = true;
            }
            let response = ui.add(
                egui::TextEdit::singleline(&mut studio.find_action_query)
                    .hint_text("Search actions")
                    .desired_width(f32::INFINITY),
            );
            response.request_focus();
            palette.set_commands(studio.find_action_commands());
            // Only re-filter on change: set_query resets the selection.
            if palette.query() != studio.find_action_query {
                palette.set_query(&studio.find_action_query);
            }
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let visible: Vec<crate::commandpalette::Command> =
                        palette.visible().into_iter().cloned().collect();
                    if visible.is_empty() {
                        ui.label(
                            RichText::new("No matching actions").size(11.0).color(MUTED),
                        );
                    }
                    let selected = palette.selected().map(|command| command.id.clone());
                    for command in visible {
                        let is_selected = selected.as_deref() == Some(command.id.as_str());
                        let highlights =
                            crate::commandpalette::CommandPalette::highlight_indices(
                                &command.label,
                                &studio.find_action_query,
                            );
                        let galley = command_galley(ui, &command.label, &highlights);
                        if ui.selectable_label(is_selected, galley).clicked() {
                            accepted = Some(command.id.clone());
                        }
                    }
                });
        });
    if let Some(id) = accepted {
        palette.record_use(&id);
        studio.find_action_open = false;
        match studio.run_find_action(&id) {
            crate::studio::FindActionOutcome::PickProject => {
                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    studio.request_project(&dir);
                }
            }
            crate::studio::FindActionOutcome::Done
            | crate::studio::FindActionOutcome::Unknown => {}
        }
    } else if close {
        studio.find_action_open = false;
    }
    studio.find_action_palette = palette;
}

/// Device File Explorer: browse the selected device and pull files open.
fn device_files_view(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.device_files_loaded {
        studio.refresh_device_files();
    }
    ui.horizontal(|ui| {
        if ui.small_button("Up").clicked() {
            studio.device_up();
        }
        if ui.small_button("Refresh").clicked() {
            studio.refresh_device_files();
        }
        ui.label(
            RichText::new(&studio.device_path)
                .monospace()
                .size(11.0)
                .color(MUTED),
        );
    });
    if let Some(error) = studio.device_files_error.clone() {
        ui.label(RichText::new(error).size(11.0).color(ERROR));
    }
    let files = studio.device_files.clone();
    let mut open = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (index, file) in files.iter().enumerate() {
                let label = if file.directory {
                    format!("[D] {}", file.name)
                } else {
                    format!("      {}  ({} B)", file.name, file.size)
                };
                if ui.selectable_label(false, label).clicked() {
                    open = Some(index);
                }
            }
        });
    if let Some(index) = open {
        studio.open_device_entry(index);
    }
}

/// VCS panel: changed files from `git status`, click to open.
fn git_view(ui: &mut egui::Ui, studio: &mut Studio) {
    ui.horizontal(|ui| {
        if ui.small_button("Refresh").clicked() {
            studio.refresh_git_status();
        }
        if ui
            .small_button("Log Graph")
            .on_hover_text("Commit graph and changed files")
            .clicked()
        {
            studio.build_tab = BuildTab::GitLog;
            studio.refresh_git_log();
        }
        ui.label(
            RichText::new(format!("{} changed files", studio.git_files.len()))
                .size(10.5)
                .color(MUTED),
        );
    });
    if let Some(error) = studio.git_error.clone() {
        ui.label(RichText::new(error).size(11.0).color(ERROR));
    }
    let files = studio.git_files.clone();
    let project = studio.project.clone();
    let mut open = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for file in &files {
                let (label, color) = match file.status {
                    crate::gitparse::GitStatus::Added => ("A", RUN_GREEN),
                    crate::gitparse::GitStatus::Modified => ("M", ACCENT),
                    crate::gitparse::GitStatus::Deleted => ("D", ERROR),
                    crate::gitparse::GitStatus::Renamed => ("R", WARNING),
                    crate::gitparse::GitStatus::Untracked => ("?", MUTED),
                    crate::gitparse::GitStatus::Conflict => ("C", ERROR),
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(label).monospace().size(10.5).color(color));
                    if ui
                        .add(
                            egui::Label::new(
                                RichText::new(&file.path).size(11.0).color(ACCENT).underline(),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .clicked()
                    {
                        open = Some(file.path.clone());
                    }
                });
            }
        });
    if let Some(path) = open {
        let full = project
            .map(|project| project.join(&path))
            .unwrap_or_else(|| PathBuf::from(&path));
        studio.open_at_line(&full, 1);
    }
}

/// Git Log: the `git log --graph` commit list, and the changed files of the
/// selected commit from `git show --name-status`.
fn git_log_view(ui: &mut egui::Ui, studio: &mut Studio) {
    ui.horizontal(|ui| {
        if ui.small_button("Refresh").clicked() {
            studio.refresh_git_log();
        }
        if studio.git_log_loading() {
            ui.spinner();
        }
        ui.label(
            RichText::new(format!("{} commits", studio.git_log.len()))
                .size(10.5)
                .color(MUTED),
        );
    });
    if let Some(error) = studio.git_log_error.clone() {
        ui.label(RichText::new(error).size(11.0).color(ERROR));
    }
    let commits = studio.git_log.clone();
    let selected = studio.git_log_selected;
    let mut select = None;
    let list_height = (ui.available_height() - 150.0).max(120.0);
    egui::ScrollArea::vertical()
        .id_salt("git-log-commits")
        .max_height(list_height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (index, commit) in commits.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&commit.graph)
                            .monospace()
                            .size(11.5)
                            .color(ACCENT),
                    );
                    ui.label(
                        RichText::new(&commit.hash)
                            .monospace()
                            .size(10.5)
                            .color(MUTED),
                    );
                    let refs = crate::gitgraph::pretty_refs(commit);
                    if !refs.is_empty() {
                        ui.label(RichText::new(refs).size(9.5).color(WARNING));
                    }
                    if ui
                        .selectable_label(
                            selected == Some(index),
                            RichText::new(&commit.subject).size(11.0),
                        )
                        .clicked()
                    {
                        select = Some(index);
                    }
                });
            }
        });
    if let Some(index) = select {
        studio.select_git_commit(index);
    }
    ui.separator();
    let title = match studio.git_log_selected.and_then(|index| studio.git_log.get(index)) {
        Some(commit) => format!("{}  {}", commit.hash, commit.subject),
        None => "Select a commit to see its files".to_string(),
    };
    ui.label(RichText::new(title).size(10.5).color(MUTED));
    if studio.git_commit_loading() {
        ui.spinner();
    }
    if let Some(error) = studio.git_commit_error.clone() {
        ui.label(RichText::new(error).size(11.0).color(ERROR));
    }
    let files = studio.git_commit_files.clone();
    let mut open = None;
    egui::ScrollArea::vertical()
        .id_salt("git-log-files")
        .max_height(120.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for change in &files {
                let (color, kind) = match change.status {
                    'A' => (RUN_GREEN, "added"),
                    'D' => (ERROR, "deleted"),
                    'R' => (WARNING, "renamed"),
                    'C' => (WARNING, "copied"),
                    _ => (ACCENT, "modified"),
                };
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(change.status.to_string())
                            .monospace()
                            .size(10.5)
                            .color(color),
                    );
                    let link = ui.add(
                        egui::Label::new(
                            RichText::new(&change.path).size(11.0).color(ACCENT).underline(),
                        )
                        .sense(egui::Sense::click()),
                    );
                    if link.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if link.on_hover_text(kind).clicked() {
                        open = Some(change.path.clone());
                    }
                });
            }
        });
    if let Some(path) = open {
        if let Err(message) = studio.open_git_change(&path) {
            studio.banner = Some(Banner::Error(message));
        }
    }
}

/// Running Devices: the selected device plus Android navigation controls.
fn running_devices_view(ui: &mut egui::Ui, studio: &mut Studio) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(studio.device_label()).size(11.5).color(BRIGHT));
        if let Some(serial) = studio.selected_device.clone() {
            ui.label(RichText::new(serial).size(10.5).color(MUTED));
        }
    });
    ui.separator();
    let mut action: Option<&str> = None;
    let mut screenshot = false;
    let mut mirror = false;
    let mut embedded_toggle = false;
    ui.horizontal(|ui| {
        if ui
            .small_button("Home")
            .on_hover_text("KEYCODE_HOME")
            .clicked()
        {
            action = Some("3");
        }
        if ui
            .small_button("Back")
            .on_hover_text("KEYCODE_BACK")
            .clicked()
        {
            action = Some("4");
        }
        if ui
            .small_button("Recents")
            .on_hover_text("KEYCODE_APP_SWITCH")
            .clicked()
        {
            action = Some("187");
        }
        ui.separator();
        if ui.small_button("Vol -").clicked() {
            action = Some("25");
        }
        if ui.small_button("Vol +").clicked() {
            action = Some("24");
        }
        ui.separator();
        if ui
            .small_button("Screenshot")
            .on_hover_text("Save a PNG in the project's screenshots/ folder")
            .clicked()
        {
            screenshot = true;
        }
        let mirroring = studio
            .selected_device
            .as_deref()
            .map(|serial| studio.mirror_state(serial).is_some())
            .unwrap_or(false);
        if ui
            .small_button(if mirroring { "Stop Mirror" } else { "Mirror" })
            .on_hover_text("External scrcpy window for the selected device")
            .clicked()
        {
            mirror = true;
        }
    });
    if let Some(code) = action {
        if let Err(message) = studio.device_key(code) {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if screenshot {
        match studio.device_screenshot() {
            Ok(path) => {
                studio.banner = Some(Banner::Info(format!(
                    "Screenshot saved to {}",
                    path.display()
                )));
            }
            Err(message) => studio.banner = Some(Banner::Error(message)),
        }
    }
    if mirror {
        let result = match studio.selected_device.clone() {
            Some(serial) if studio.mirror_state(&serial).is_some() => studio.stop_mirror(&serial),
            _ => studio.start_mirror(),
        };
        if let Err(message) = result {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if embedded_toggle {
        let result = if studio.mirror_stream.is_some() {
            studio.stop_embedded_mirror();
            Ok(())
        } else {
            studio.start_embedded_mirror()
        };
        if let Err(message) = result {
            studio.banner = Some(Banner::Error(message));
        }
    }
    ui.horizontal(|ui| {
        let response = ui.add(
            egui::TextEdit::singleline(&mut studio.device_text)
                .desired_width(260.0)
                .hint_text("Type text on the device"),
        );
        let enter = response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.small_button("Send").clicked() || enter {
            if let Err(message) = studio.send_device_text() {
                studio.banner = Some(Banner::Error(message));
            }
        }
    });
    ui.horizontal(|ui| {
        let embedded = studio.mirror_stream.is_some();
        if ui
            .small_button(if embedded { "Stop Embedded" } else { "Embed Screen" })
            .on_hover_text("Live screen inside Rust Studio (raw H.264 + openh264)")
            .clicked()
        {
            embedded_toggle = true;
        }
        if let Some(stream) = studio.mirror_stream.as_ref() {
            ui.label(
                RichText::new(format!(
                    "frames {} · dropped {}",
                    stream.decoded(),
                    stream.dropped()
                ))
                .size(10.0)
                .color(MUTED),
            );
        } else if studio.mirror_frame.is_none() {
            ui.label(
                RichText::new("Embedded view needs a selected device and scrcpy")
                    .size(10.0)
                    .color(MUTED),
            );
        }
    });
    embedded_view(ui, studio);
    if studio.selected_device.is_none() {
        ui.add_space(4.0);
        ui.label(
            RichText::new("Select a device in the toolbar first.")
                .size(11.0)
                .color(MUTED),
        );
    }
}

/// Live mirrored screen inside the IDE, uploaded as an egui texture and
/// cached in the context until a newer decoded frame arrives.
fn embedded_view(ui: &mut egui::Ui, studio: &Studio) {
    let Some(frame) = studio.mirror_frame.as_ref() else {
        return;
    };
    let image =
        egui::ColorImage::from_rgba_unmultiplied([frame.width, frame.height], &frame.rgba);
    let id = egui::Id::unique("embedded-mirror-texture");
    let generation = studio.mirror_generation;
    let cached = ui
        .ctx()
        .data(|data| data.get_temp::<(u64, egui::TextureHandle)>(id));
    let handle = match cached {
        Some((cached_generation, handle)) if cached_generation == generation => handle,
        _ => {
            let handle = ui.ctx().load_texture(
                "embedded-mirror",
                image,
                egui::TextureOptions::LINEAR,
            );
            ui.ctx()
                .data_mut(|data| data.insert_temp(id, (generation, handle.clone())));
            handle
        }
    };
    let available = ui.available_size();
    let aspect = frame.width as f32 / frame.height as f32;
    let mut size = egui::vec2(available.x, available.x / aspect);
    if size.y > available.y {
        size = egui::vec2(available.y * aspect, available.y);
    }
    let sized = egui::load::SizedTexture::new(handle.id(), size);
    ui.add(egui::Image::new(sized));
}

/// Preview: the active layout XML rendered as a phone-sized box tree.
fn layout_preview_view(ui: &mut egui::Ui, studio: &mut Studio) {
    let Some(doc) = studio.doc() else {
        ui.label(RichText::new("Open an XML layout file.").size(11.0).color(MUTED));
        return;
    };
    if doc.extension() != "xml" {
        ui.label(
            RichText::new("Open an XML layout file to preview it.")
                .size(11.0)
                .color(MUTED),
        );
        return;
    }
    let text = doc.text.clone();
    let root = crate::layout_preview::parse_layout(&text);
    // A phone-ish canvas in dp; the preview scales to the panel.
    let (screen_width, screen_height) = (360u32, 800u32);
    let placed = crate::layout_preview::layout(&root, screen_width, screen_height);
    let available = ui.available_size();
    let scale = (available.x / screen_width as f32)
        .min(available.y / screen_height as f32)
        .max(0.05);
    let size = egui::vec2(screen_width as f32 * scale, screen_height as f32 * scale);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, Color32::from_rgb(0x1E, 0x1E, 0x1E));
    for item in &placed {
        let min = rect.min
            + egui::vec2(item.rect.x as f32 * scale, item.rect.y as f32 * scale);
        let box_rect = egui::Rect::from_min_size(
            min,
            egui::vec2(item.rect.width as f32 * scale, item.rect.height as f32 * scale),
        );
        painter.rect_stroke(
            box_rect,
            2.0,
            egui::Stroke::new(1.0, ACCENT),
            egui::StrokeKind::Inside,
        );
        painter.text(
            box_rect.min + egui::vec2(2.0, 1.0),
            egui::Align2::LEFT_TOP,
            &item.label,
            egui::FontId::monospace(8.0),
            TEXT,
        );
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
    let mut encoding_clicked = false;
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
                        let selection = if doc.caret != doc.anchor {
                            Some((doc.caret.min(doc.anchor), doc.caret.max(doc.anchor)))
                        } else {
                            None
                        };
                        let stats = crate::wordstats::stats(&doc.text, selection);
                        let label = if stats.selected_chars > 0 {
                            format!("{} selected", stats.selected_chars)
                        } else {
                            format!("{} words, {} chars", stats.words, stats.chars)
                        };
                        ui.label(RichText::new(label).size(10.5).color(MUTED));
                        if doc.text.len() < 200_000 {
                            let hits =
                                crate::selectionhighlight::highlight_for(&doc.text, doc.caret);
                            if hits.len() > 1 {
                                ui.label(
                                    RichText::new(format!("{} occurrences", hits.len()))
                                        .size(10.5)
                                        .color(MUTED),
                                );
                            }
                        }
                    }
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
                        let facts = crate::filefacts::detect(&doc.text);
                        let encoding = ui.add(
                            egui::Label::new(
                                RichText::new(crate::encoding::label(doc.encoding))
                                    .size(10.5)
                                    .color(MUTED),
                            )
                            .sense(egui::Sense::click()),
                        );
                        if encoding.on_hover_text("Change file encoding").clicked() {
                            encoding_clicked = true;
                        }
                        ui.label(
                            RichText::new(format!("{}: {}", facts.indent, facts.indent_size))
                                .size(10.5)
                                .color(MUTED),
                        );
                        ui.label(RichText::new(facts.eol).size(10.5).color(MUTED));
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
    if encoding_clicked {
        studio.encoding_open = true;
        studio.encoding_error = None;
    }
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

            let layout_xml = studio
                .doc()
                .map(|doc| doc.extension() == "xml")
                .unwrap_or(false);
            if layout_xml {
                layout_mode_bar(ui, studio);
                match studio.layout_mode {
                    crate::studio::LayoutMode::Code => editor_body(ui, studio),
                    crate::studio::LayoutMode::Split => {
                        ui.columns(2, |columns| {
                            editor_body(&mut columns[0], studio);
                            design_panel(&mut columns[1], studio);
                        });
                    }
                    crate::studio::LayoutMode::Design => design_panel(ui, studio),
                }
            } else {
                editor_body(ui, studio);
            }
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
                // Up/Down recall earlier queries, newest first.
                if response.has_focus() {
                    if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                        let steps = studio.find.history_index + 1;
                        let recalled = studio
                            .find
                            .history
                            .recall(steps - 1)
                            .map(str::to_string);
                        if let Some(query) = recalled {
                            studio.find.query = query;
                            studio.find.history_index = steps;
                        }
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::ArrowDown))
                        && studio.find.history_index > 0
                    {
                        studio.find.history_index -= 1;
                        let recalled = if studio.find.history_index == 0 {
                            Some(String::new())
                        } else {
                            studio
                                .find
                                .history
                                .recall(studio.find.history_index - 1)
                                .map(str::to_string)
                        };
                        studio.find.query = recalled.unwrap_or_default();
                    }
                    if response.changed() {
                        studio.find.history_index = 0;
                    }
                }
                ui.checkbox(
                    &mut studio.find.case_sensitive,
                    RichText::new("Aa").size(11.0),
                )
                .on_hover_text("Match case");
                ui.checkbox(&mut studio.find.regex, RichText::new(".*").size(11.0))
                    .on_hover_text("Regex");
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
            if studio.find.replace_open {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Replace").size(11.0).color(MUTED));
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut studio.find.replace)
                            .id(ui.make_persistent_id("replace-field"))
                            .desired_width(220.0)
                            .hint_text("Replace with"),
                    );
                    if studio.find.replace_focus {
                        response.request_focus();
                        studio.find.replace_focus = false;
                    }
                    let enter = response.has_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui.small_button("Replace").clicked() || enter {
                        studio.replace_active();
                    }
                    if ui
                        .small_button("All")
                        .on_hover_text("Replace every match")
                        .clicked()
                    {
                        studio.replace_all_active();
                    }
                });
            }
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
    let editor_font = studio.editor_settings.font_size;
    let soft_wrap = studio.editor_settings.soft_wrap;
    let font = FontId::monospace(editor_font);
    let row_height = ui.ctx().fonts_mut(|f| f.row_height(&font));
    let digits = {
        let lines = studio
            .doc()
            .map(|d| d.text.lines().count().max(1))
            .unwrap_or(1);
        lines.to_string().len().max(2)
    };
    let active_path = studio.doc().map(|doc| doc.path.clone()).unwrap_or_default();
    let extension = studio.doc().map(|d| d.extension()).unwrap_or_default();
    // Foldable regions for the active file. Folds are display-only: the
    // buffer text is never rewritten while a region is collapsed.
    let fold_regions: Vec<crate::foldregions::FoldRegion> = studio
        .doc()
        .map(|doc| crate::foldregions::regions(&doc.text, &extension))
        .unwrap_or_default();
    let fold_view: Option<crate::studio::FoldedDisplay> = studio
        .doc()
        .filter(|doc| !doc.folded.is_empty())
        .map(|doc| crate::studio::folded_display(&doc.text, &doc.folded, &fold_regions));
    let folding = fold_view.as_ref().map(|view| view.is_folded()).unwrap_or(false);
    let gutter_width = if studio.editor_settings.show_line_numbers {
        14.0 + digits as f32 * 7.5 + 12.0 + if fold_regions.is_empty() { 0.0 } else { 10.0 }
    } else {
        // With numbers hidden only the breakpoint/colour markers remain.
        24.0
    };

    // Diagnostic ranges as char offsets, for underlines under the text. LSP
    // columns are UTF-16 units, so they go through offset_at like everything
    // else that crosses the protocol boundary. Local inspection findings are
    // line-based and underline their whole line.
    let squiggles: Vec<(usize, usize, crate::lsp::Severity)> = studio
        .doc()
        .map(|doc| {
            let mut spans: Vec<(usize, usize, crate::lsp::Severity)> = studio
                .lsp_diagnostics(&doc.path)
                .iter()
                .map(|diagnostic| {
                    (
                        crate::lsp::offset_at(&doc.text, diagnostic.line, diagnostic.start_col),
                        crate::lsp::offset_at(&doc.text, diagnostic.line, diagnostic.end_col),
                        diagnostic.severity,
                    )
                })
                .collect();
            let ranges = crate::studio::line_char_ranges(&doc.text);
            for finding in &studio.inspection_findings {
                if let Some(&(start, end)) = ranges.get(finding.line.saturating_sub(1)) {
                    spans.push((start, end, inspection_severity(finding.severity)));
                }
            }
            spans
        })
        .unwrap_or_default();

    // Matching bracket under the caret, highlighted with the same painter.
    let bracket_marks: Vec<usize> = studio
        .doc()
        .and_then(|doc| {
            crate::bracketmatch::matching_bracket(&doc.text, doc.caret)
                .map(|target| vec![doc.caret, target])
        })
        .unwrap_or_default();

    // Breakpoints for the active file, for the gutter dots.
    let breakpoints: Vec<usize> = studio
        .doc()
        .map(|doc| studio.breakpoints_for(&doc.path))
        .unwrap_or_default();

    // Numbered bookmarks for the active file, drawn in the same gutter.
    let bookmark_lines: Vec<(u8, usize)> = studio
        .doc()
        .map(|doc| studio.bookmarks_for(&doc.path))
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
                // Rows shown by the gutter and the editor: one per DISPLAY
                // line, so a folded region takes a single placeholder row.
                // Each entry is the ORIGINAL 1-based line it stands for.
                let visible_lines: Vec<usize> = if folding {
                    fold_view
                        .as_ref()
                        .map(|view| view.line_map.clone())
                        .unwrap_or_default()
                } else {
                    (1..=line_count).collect()
                };
                let display_count = visible_lines.len().max(1);
                ui.allocate_ui_with_layout(
                    egui::vec2(gutter_width, row_height * display_count as f32),
                    egui::Layout::top_down(egui::Align::RIGHT),
                    |ui| {
                        let mut diagnostic_lines: std::collections::HashMap<
                            usize,
                            crate::lsp::Severity,
                        > = studio
                            .doc()
                            .map(|doc| {
                                crate::lsp::worst_per_line(&studio.lsp_diagnostics(&doc.path))
                            })
                            .unwrap_or_default();
                        // Local inspection findings share the gutter with LSP
                        // diagnostics; Severity orders worst first, so `min`
                        // keeps the most serious marker per line.
                        for finding in &studio.inspection_findings {
                            let line = finding.line.saturating_sub(1);
                            let severity = inspection_severity(finding.severity);
                            diagnostic_lines
                                .entry(line)
                                .and_modify(|existing| *existing = (*existing).min(severity))
                                .or_insert(severity);
                        }
                        // Android Studio shows a colour swatch next to colour
                        // literals in the gutter.
                        let color_swatches: std::collections::HashMap<usize, egui::Color32> =
                            studio
                                .doc()
                                .map(|doc| {
                                    doc.text
                                        .lines()
                                        .enumerate()
                                        .filter_map(|(index, line)| {
                                            crate::colormarker::colors(line).first().map(
                                                |span| {
                                                    (
                                                        index,
                                                        egui::Color32::from_rgba_unmultiplied(
                                                            span.rgba.0,
                                                            span.rgba.1,
                                                            span.rgba.2,
                                                            span.rgba.3,
                                                        ),
                                                    )
                                                },
                                            )
                                        })
                                        .collect()
                                })
                                .unwrap_or_default();
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (row, &line) in visible_lines.iter().enumerate() {
                            // A placeholder stands for a folded block; it
                            // shares the opening line's number and shows no
                            // per-line markers.
                            let placeholder = folding
                                && fold_view
                                    .as_ref()
                                    .map(|view| {
                                        view.placeholders
                                            .iter()
                                            .any(|&(index, _, _)| index == row)
                                    })
                                    .unwrap_or(false);
                            let color = diagnostic_lines
                                .get(&(line - 1))
                                .map(|severity| match severity {
                                    crate::lsp::Severity::Error => ERROR,
                                    crate::lsp::Severity::Warning => WARNING,
                                    crate::lsp::Severity::Info => ACCENT,
                                    crate::lsp::Severity::Hint => GUTTER,
                                })
                                .unwrap_or(GUTTER);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                if !placeholder {
                                    if let Some(swatch) = color_swatches.get(&(line - 1)) {
                                        ui.label(RichText::new("  ").background_color(*swatch));
                                    }
                                }
                                let has_breakpoint = !placeholder && breakpoints.contains(&line);
                                let bookmark = if placeholder {
                                    None
                                } else {
                                    bookmark_lines
                                        .iter()
                                        .find(|(_, bookmark_line)| *bookmark_line == line)
                                        .map(|(slot, _)| *slot)
                                };
                                let (dot, response) = ui.allocate_exact_size(
                                    egui::vec2(10.0, row_height),
                                    egui::Sense::click(),
                                );
                                if has_breakpoint {
                                    ui.painter().circle_filled(dot.center(), 4.0, ERROR);
                                }
                                if let Some(slot) = bookmark {
                                    // A thin accent bar marks a numbered bookmark;
                                    // the slot number is in the hover text.
                                    ui.painter().rect_filled(
                                        egui::Rect::from_min_size(
                                            dot.left_top(),
                                            egui::vec2(2.0, dot.height()),
                                        ),
                                        0.0,
                                        ACCENT,
                                    );
                                    response
                                        .clone()
                                        .on_hover_text(format!("Bookmark {slot}"));
                                }
                                if response.clicked() && !placeholder {
                                    studio.toggle_breakpoint_at_line(line);
                                }
                                // Fold marker at the region's opening line:
                                // "-" expanded, "+" collapsed (ASCII: the
                                // bundled fonts have no triangle glyphs).
                                // Clicking toggles.
                                let region = if placeholder {
                                    None
                                } else {
                                    fold_regions.iter().find(|r| r.start_line == line)
                                };
                                let (marker, marker_response) = ui.allocate_exact_size(
                                    egui::vec2(10.0, row_height),
                                    egui::Sense::click(),
                                );
                                if let Some(region) = region {
                                    let collapsed = fold_view
                                        .as_ref()
                                        .map(|view| {
                                            view.folds
                                                .iter()
                                                .any(|&(start, _)| start == region.start_line)
                                        })
                                        .unwrap_or(false);
                                    ui.painter().text(
                                        marker.center(),
                                        egui::Align2::CENTER_CENTER,
                                        if collapsed { "+" } else { "-" },
                                        FontId::proportional(10.0),
                                        MUTED,
                                    );
                                    let hover = if collapsed {
                                        "Expand region"
                                    } else {
                                        "Collapse region"
                                    };
                                    if marker_response.on_hover_text(hover).clicked() {
                                        studio.toggle_fold(region.start_line, region.end_line);
                                    }
                                }
                                if studio.editor_settings.show_line_numbers {
                                    ui.label(
                                        RichText::new(line.to_string())
                                            .monospace()
                                            .size(editor_font)
                                            .color(if bookmark.is_some() { ACCENT } else { color }),
                                    );
                                }
                            });
                        }
                    },
                );

                ui.add_space(6.0);

                // Current-line tint, painted before the text so it stays
                // behind it. Row height is fixed, so the caret's line maps to
                // a rect directly; with soft wrap a logical line can span
                // several rows, so the tint is only drawn unwrapped.
                if studio.editor_settings.highlight_current_line && !soft_wrap && !folding {
                    let line = studio.cursor.0.max(1);
                    let width = ui.available_width().min(ui.clip_rect().width());
                    let rect = egui::Rect::from_min_size(
                        egui::pos2(
                            ui.cursor().left(),
                            ui.cursor().top() + (line - 1) as f32 * row_height,
                        ),
                        egui::vec2(width, row_height),
                    );
                    ui.painter().rect_filled(rect, 0.0, CURRENT_LINE);
                }

                let mut layouter =
                    |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, _wrap: f32| {
                        let job = crate::highlight::layout(buffer.as_str(), &extension, font.clone());
                        ui.ctx().fonts_mut(|f| f.layout_job(job))
                    };

                let mut ctrl_click: Option<usize> = None;
                let (editor_id, buffer_path, buffer_name, cursor_now, _caret_range) = {
                    let Some(doc) = studio.doc_mut() else {
                        ui.add_sized(
                            ui.available_size(),
                            egui::Label::new("Open a file to begin editing"),
                        );
                        return;
                    };
                    let buffer_name = doc.file_name();
                    let buffer_path = doc.path.clone();
                    let editor_id = egui::Id::unique(("code-editor", &buffer_path));
                    // While folded the widget shows the folded display text
                    // and is read-only. It gets its own id so the editable
                    // widget keeps its caret state until the folds expand.
                    let mut display_text = fold_view
                        .as_ref()
                        .map(|view| view.text.clone())
                        .unwrap_or_default();
                    let output = if folding {
                        egui::TextEdit::multiline(&mut display_text)
                            .id(egui::Id::unique(("code-editor-folded", &buffer_path)))
                            .code_editor()
                            .frame(egui::Frame::NONE)
                            .desired_width(if soft_wrap {
                                ui.available_width()
                            } else {
                                f32::INFINITY
                            })
                            .desired_rows(display_count)
                            .layouter(&mut layouter)
                            .interactive(false)
                            .show(ui)
                    } else {
                        egui::TextEdit::multiline(&mut doc.text)
                            .id(editor_id)
                            .code_editor()
                            .frame(egui::Frame::NONE)
                            .desired_width(if soft_wrap {
                                ui.available_width()
                            } else {
                                f32::INFINITY
                            })
                            .desired_rows(display_count)
                            .layouter(&mut layouter)
                            .show(ui)
                    };

                    output.response.response.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::accesskit::Role::MultilineTextInput,
                            true,
                            &buffer_name,
                        )
                    });

                    if !folding {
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
                        for mark in &bracket_marks {
                            paint_underline(
                                ui,
                                &output.galley,
                                output.galley_pos,
                                *mark,
                                *mark + 1,
                                crate::lsp::Severity::Info,
                            );
                        }
                    }

                    let max = doc.text.chars().count();
                    // Offsets from the folded widget are display offsets, so
                    // they are only trusted against the real buffer when
                    // nothing is folded.
                    let caret_range = if folding {
                        None
                    } else {
                        output.cursor_range.map(|range| {
                            (
                                range.primary.index.0.min(max),
                                range.secondary.index.0.min(max),
                            )
                        })
                    };
                    if !folding
                        && output.response.clicked()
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

                    if !folding {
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

                if !folding {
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

/// Structural Search (Ctrl+Shift+Alt+F): a template compiled by
/// `structsearch::compile`, with compile errors inline and matches that open
/// in the editor.
fn struct_search_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.struct_search_open {
        return;
    }
    let mut open = true;
    let mut search = false;
    let mut chosen: Option<usize> = None;
    let results = studio.struct_search_results.clone();
    egui::Window::new("Structural Search")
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
                egui::TextEdit::singleline(&mut studio.struct_search_template)
                    .id(ui.make_persistent_id("struct-search-template"))
                    .desired_width(f32::INFINITY)
                    .hint_text("Template, e.g. fun $name$($args$) { $body$ }"),
            );
            if studio.struct_search_focus {
                response.request_focus();
                studio.struct_search_focus = false;
            }
            if response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                search = true;
            }
            if let Some(error) = &studio.struct_search_error {
                ui.label(RichText::new(error).size(11.0).color(ERROR));
            }
            ui.horizontal(|ui| {
                if ui.button("Search").clicked() {
                    search = true;
                }
                ui.label(
                    RichText::new(
                        "$name$ matches text; $name:text=value$ or $name:regex=[a-z]+$ constrains it.",
                    )
                    .size(10.0)
                    .color(MUTED),
                );
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if results.is_empty() {
                        ui.label(
                            RichText::new("No matches yet")
                                .size(11.0)
                                .color(MUTED),
                        );
                    }
                    for (index, hit) in results.iter().enumerate() {
                        let name = hit
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| hit.path.display().to_string());
                        ui.horizontal(|ui| {
                            let link = ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{name}:{}", hit.line))
                                        .size(11.0)
                                        .color(ACCENT)
                                        .underline(),
                                )
                                .sense(egui::Sense::click()),
                            );
                            if link.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if link.clicked() {
                                chosen = Some(index);
                            }
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&hit.preview)
                                        .monospace()
                                        .size(10.5)
                                        .color(TEXT),
                                )
                                .wrap_mode(egui::TextWrapMode::Truncate),
                            );
                        });
                    }
                });
        });
    if search {
        studio.run_struct_search();
    }
    if let Some(index) = chosen {
        studio.open_struct_search_hit(index);
    } else if !open {
        studio.struct_search_open = false;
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
    let mut diff = None;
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
                        ui.horizontal(|ui| {
                            if ui.selectable_label(false, label).clicked() {
                                restore = Some(index);
                            }
                            if ui
                                .small_button("Diff")
                                .on_hover_text("Compare with the current buffer")
                                .clicked()
                            {
                                diff = Some(index);
                            }
                        });
                    }
                });
        });
    if let Some(index) = diff {
        if let Err(message) = studio.open_history_diff(index) {
            studio.banner = Some(Banner::Error(message));
        }
    } else if let Some(index) = restore {
        if let Err(message) = studio.restore_history(index) {
            studio.banner = Some(Banner::Error(message));
        }
    } else if !open {
        studio.local_history_open = false;
    }
}

/// Recent Locations (Ctrl+Shift+E): the last places the editor jumped to.
fn recent_locations_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.recent_locations_open {
        return;
    }
    let entries: Vec<(PathBuf, usize)> = studio.recent_locations.entries().to_vec();
    let mut open = true;
    let mut chosen = None;
    egui::Window::new("Recent Locations")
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
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if entries.is_empty() {
                        ui.label(
                            RichText::new("No recent locations")
                                .size(11.0)
                                .color(MUTED),
                        );
                    }
                    for (index, (path, line)) in entries.iter().enumerate() {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| path.display().to_string());
                        if ui
                            .selectable_label(false, format!("{name}:{line}"))
                            .on_hover_text(path.display().to_string())
                            .clicked()
                        {
                            chosen = Some(index);
                        }
                    }
                });
        });
    if let Some(index) = chosen {
        studio.open_recent_location(index);
    } else if !open {
        studio.recent_locations_open = false;
    }
}

/// New File (Alt+Insert): a path relative to the project root.
fn new_file_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.new_file_open {
        return;
    }
    let mut create = false;
    let mut close = false;
    egui::Window::new("New File")
        .collapsible(false)
        .resizable(false)
        .default_width(420.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Path relative to the project root")
                    .size(10.5)
                    .color(MUTED),
            );
            let response = ui.add(
                egui::TextEdit::singleline(&mut studio.new_file_query)
                    .id(ui.make_persistent_id("new-file-field"))
                    .desired_width(f32::INFINITY)
                    .hint_text("app/src/main/java/Foo.kt"),
            );
            if studio.new_file_focus {
                response.request_focus();
                studio.new_file_focus = false;
            }
            let enter =
                response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                if ui.button("Create").clicked() || enter {
                    create = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if create {
        if let Err(message) = studio.create_new_file() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.new_file_open = false;
    }
}

/// Delete File (Alt+Delete): explicit confirmation, files only.
fn delete_file_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.delete_file_open {
        return;
    }
    let name = studio.doc().map(|doc| doc.file_name()).unwrap_or_default();
    let mut delete = false;
    let mut close = false;
    egui::Window::new("Delete File")
        .collapsible(false)
        .resizable(false)
        .default_width(360.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(format!(
                    "Delete {name}? You can undo this with Ctrl+Alt+Z until the app closes."
                ))
                    .size(11.5)
                    .color(TEXT),
            );
            ui.horizontal(|ui| {
                if ui.button("Delete").clicked() {
                    delete = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if delete {
        if let Err(message) = studio.delete_active_file() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.delete_file_open = false;
    }
}

/// Rename File (F2): the new path is project-relative and validated by
/// `fileops`, so it can never escape or overwrite the project.
fn rename_file_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.rename_file_open {
        return;
    }
    let mut rename = false;
    let mut close = false;
    egui::Window::new("Rename File")
        .collapsible(false)
        .resizable(false)
        .default_width(420.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("New path relative to the project root")
                    .size(10.5)
                    .color(MUTED),
            );
            let response = ui.add(
                egui::TextEdit::singleline(&mut studio.rename_file_query)
                    .id(ui.make_persistent_id("rename-file-field"))
                    .desired_width(f32::INFINITY),
            );
            if studio.rename_file_focus {
                response.request_focus();
                studio.rename_file_focus = false;
            }
            let enter = response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                if ui.button("Rename").clicked() || enter {
                    rename = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if rename {
        let query = studio.rename_file_query.clone();
        if let Err(message) = studio.rename_active_file(&query) {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.rename_file_open = false;
    }
}

/// Offers unsaved buffers recovered after an unclean exit.
fn recovery_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.recovery_open {
        return;
    }
    let mut restore = false;
    let mut discard = false;
    let mut later = false;
    egui::Window::new("Recover Files")
        .collapsible(false)
        .resizable(false)
        .default_width(420.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Rust Studio closed unexpectedly. These files had unsaved changes:")
                    .size(11.5)
                    .color(TEXT),
            );
            ui.add_space(4.0);
            for buffer in &studio.recovery_pending {
                ui.monospace(
                    RichText::new(buffer.path.display().to_string())
                        .size(10.5)
                        .color(MUTED),
                );
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Restore").clicked() {
                    restore = true;
                }
                if ui.button("Discard").clicked() {
                    discard = true;
                }
                if ui.button("Later").clicked() {
                    later = true;
                }
            });
        });
    if restore {
        studio.restore_recovered();
    } else if discard {
        studio.discard_recovered();
    } else if later {
        // Hidden, not forgotten: Find Action can bring it back.
        studio.recovery_open = false;
    }
}

/// Database Inspector: browse SQLite tables read from a debuggable app.
fn database_inspector_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.database_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Database Inspector")
        .collapsible(false)
        .resizable(true)
        .default_width(760.0)
        .default_height(480.0)
        .open(&mut open)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Package").size(11.0));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.database_package)
                        .hint_text("com.example.app")
                        .desired_width(180.0),
                );
                ui.label(RichText::new("DB").size(11.0));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.database_file)
                        .hint_text("app.db")
                        .desired_width(120.0),
                );
                if ui
                    .add_enabled(!studio.database_loading, egui::Button::new("Load"))
                    .clicked()
                {
                    studio.load_app_database();
                }
                if studio.database_loading {
                    ui.spinner();
                }
            });
            ui.label(
                RichText::new(
                    "Reads /data/data/<package>/databases/<file> through run-as; the app must be debuggable.",
                )
                .size(10.0)
                .color(MUTED),
            );
            if let Some(error) = &studio.database_error {
                ui.label(RichText::new(error).size(10.5).color(ERROR));
            }
            ui.separator();
            if studio.database_tables.is_empty() {
                ui.label(RichText::new("No tables loaded").size(11.0).color(MUTED));
                return;
            }
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(190.0);
                    egui::ScrollArea::vertical()
                        .id_salt("db-tables")
                        .max_height(360.0)
                        .show(ui, |ui| {
                            for (index, table) in studio.database_tables.iter().enumerate() {
                                let label = format!("{} ({})", table.name, table.rows.len());
                                if ui
                                    .selectable_label(index == studio.database_selected, label)
                                    .clicked()
                                {
                                    studio.database_selected = index;
                                }
                            }
                        });
                });
                ui.separator();
                let Some(table) = studio.database_tables.get(studio.database_selected) else {
                    return;
                };
                egui::ScrollArea::both()
                    .id_salt("db-rows")
                    .max_height(360.0)
                    .show(ui, |ui| {
                        egui::Grid::new("db-grid").striped(true).show(ui, |ui| {
                            for column in &table.columns {
                                ui.label(RichText::new(&column.name).strong().size(10.5));
                            }
                            ui.end_row();
                            for row in table.rows.iter().take(500) {
                                for value in row {
                                    ui.label(
                                        RichText::new(sql_value_display(value))
                                            .monospace()
                                            .size(10.0),
                                    );
                                }
                                ui.end_row();
                            }
                        });
                    });
            });
        });
    if !open {
        studio.database_open = false;
    }
}

fn sql_value_display(value: &crate::sqlitefile::Value) -> String {
    match value {
        crate::sqlitefile::Value::Null => "NULL".to_string(),
        crate::sqlitefile::Value::Integer(number) => number.to_string(),
        crate::sqlitefile::Value::Real(number) => number.to_string(),
        crate::sqlitefile::Value::Text(text) => text.clone(),
        crate::sqlitefile::Value::Blob(bytes) => format!("<{} bytes>", bytes.len()),
    }
}

/// Profiler: live CPU / memory / frame data from the selected device.
fn profiler_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.profiler_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Profiler")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .default_height(420.0)
        .open(&mut open)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Package").size(11.0));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.profiler_package)
                        .hint_text("com.example.app")
                        .desired_width(180.0),
                );
                if ui.button("Refresh").clicked() {
                    studio.refresh_profiler();
                }
                if let Some(at) = studio.profiler_updated {
                    ui.label(
                        RichText::new(format!("updated {}s ago", at.elapsed().as_secs()))
                            .size(10.0)
                            .color(MUTED),
                    );
                }
            });
            if let Some(error) = &studio.profiler_error {
                ui.label(RichText::new(error).size(10.5).color(ERROR));
            }
            ui.horizontal(|ui| {
                ui.selectable_value(
                    &mut studio.profiler_tab,
                    crate::studio::ProfilerTab::Cpu,
                    "CPU",
                );
                ui.selectable_value(
                    &mut studio.profiler_tab,
                    crate::studio::ProfilerTab::Memory,
                    "Memory",
                );
                ui.selectable_value(
                    &mut studio.profiler_tab,
                    crate::studio::ProfilerTab::Frames,
                    "Frames",
                );
                ui.selectable_value(
                    &mut studio.profiler_tab,
                    crate::studio::ProfilerTab::Network,
                    "Network",
                );
            });
            ui.separator();
            match studio.profiler_tab {
                crate::studio::ProfilerTab::Cpu => {
                    egui::ScrollArea::vertical()
                        .id_salt("profiler-cpu")
                        .show(ui, |ui| {
                            for process in studio.profiler_sample.cpu.iter().take(25) {
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::ProgressBar::new(
                                            (process.percent / 100.0).clamp(0.0, 1.0),
                                        )
                                        .desired_width(180.0)
                                        .text(format!("{:.1}%", process.percent)),
                                    );
                                    ui.label(
                                        RichText::new(&process.name).monospace().size(10.5),
                                    );
                                });
                            }
                        });
                }
                crate::studio::ProfilerTab::Memory => {
                    let Some(memory) = &studio.profiler_sample.memory else {
                        ui.label(
                            RichText::new(
                                "No memory data - enter the app package and refresh.",
                            )
                            .size(11.0)
                            .color(MUTED),
                        );
                        return;
                    };
                    let rows = [
                        ("Java Heap", memory.java_heap_kb),
                        ("Native Heap", memory.native_heap_kb),
                        ("Code", memory.code_kb),
                        ("Stack", memory.stack_kb),
                        ("Graphics", memory.graphics_kb),
                        ("Private Other", memory.private_other_kb),
                        ("System", memory.system_kb),
                        ("Total PSS", memory.total_pss_kb),
                    ];
                    egui::Grid::new("profiler-memory")
                        .striped(true)
                        .show(ui, |ui| {
                            for (label, value) in rows {
                                ui.label(RichText::new(label).size(11.0));
                                match value {
                                    Some(kb) => ui.label(
                                        RichText::new(format!("{:.1} MB", kb as f64 / 1024.0))
                                            .monospace()
                                            .size(11.0),
                                    ),
                                    None => ui.label(
                                        RichText::new("-").size(11.0).color(MUTED),
                                    ),
                                };
                                ui.end_row();
                            }
                        });
                }
                crate::studio::ProfilerTab::Frames => {
                    let frames = &studio.profiler_sample.frames;
                    if frames.is_empty() {
                        ui.label(
                            RichText::new(
                                "No frame data - enter the app package and refresh.",
                            )
                            .size(11.0)
                            .color(MUTED),
                        );
                    } else {
                        let janky = frames.iter().filter(|frame| frame.janky).count();
                        ui.label(
                            RichText::new(format!(
                                "{} frames, {} janky",
                                frames.len(),
                                janky
                            ))
                            .size(11.0)
                            .color(if janky > 0 { WARNING } else { RUN_GREEN }),
                        );
                        egui::ScrollArea::vertical()
                            .id_salt("profiler-frames")
                            .show(ui, |ui| {
                                for frame in frames.iter().rev().take(200) {
                                    ui.label(
                                        RichText::new(format!(
                                            "#{}  {:.2} ms",
                                            frame.index, frame.duration_ms
                                        ))
                                        .monospace()
                                        .size(10.5)
                                        .color(if frame.janky { WARNING } else { TEXT }),
                                    );
                                }
                            });
                    }
                }
                crate::studio::ProfilerTab::Network => {
                    let interfaces = &studio.profiler_sample.interfaces;
                    let traffic = &studio.profiler_sample.network;
                    if interfaces.is_empty() && traffic.is_empty() {
                        ui.label(
                            RichText::new("No network data - select a device and refresh.")
                                .size(11.0)
                                .color(MUTED),
                        );
                    } else {
                        ui.label(RichText::new("Interfaces").size(11.0).color(MUTED));
                        egui::Grid::new("profiler-network-interfaces")
                            .striped(true)
                            .show(ui, |ui| {
                                for header in ["Interface", "Received", "Sent"] {
                                    ui.label(RichText::new(header).size(10.5).color(MUTED));
                                }
                                ui.end_row();
                                for interface in interfaces {
                                    ui.label(
                                        RichText::new(&interface.name).monospace().size(10.5),
                                    );
                                    ui.label(
                                        RichText::new(crate::netstats::human_bytes(
                                            interface.rx_bytes,
                                        ))
                                        .monospace()
                                        .size(10.5),
                                    );
                                    ui.label(
                                        RichText::new(crate::netstats::human_bytes(
                                            interface.tx_bytes,
                                        ))
                                        .monospace()
                                        .size(10.5),
                                    );
                                    ui.end_row();
                                }
                            });
                        ui.separator();
                        ui.label(RichText::new("Top UID traffic").size(11.0).color(MUTED));
                        let top = crate::studio::top_uid_traffic(traffic, 12);
                        if top.is_empty() {
                            ui.label(
                                RichText::new("No per-uid counters reported.")
                                    .size(10.5)
                                    .color(MUTED),
                            );
                        }
                        for entry in top {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("uid {}", entry.uid))
                                        .monospace()
                                        .size(10.5),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "RX {}",
                                        crate::netstats::human_bytes(entry.rx_bytes)
                                    ))
                                    .monospace()
                                    .size(10.5)
                                    .color(ACCENT),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "TX {}",
                                        crate::netstats::human_bytes(entry.tx_bytes)
                                    ))
                                    .monospace()
                                    .size(10.5)
                                    .color(RUN_GREEN),
                                );
                            });
                        }
                    }
                }
            }
        });
    if !open {
        studio.profiler_open = false;
    }
}

/// Surround With (Ctrl+Alt+T): wrap the selection in a template.
fn surround_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.surround_open {
        return;
    }
    let templates: Vec<(usize, &'static str)> = crate::surround::templates()
        .iter()
        .enumerate()
        .map(|(index, template)| (index, template.label))
        .collect();
    let mut chosen = None;
    let mut close = false;
    egui::Window::new("Surround With")
        .collapsible(false)
        .resizable(false)
        .default_width(320.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            for (index, label) in &templates {
                if ui.selectable_label(false, *label).clicked() {
                    chosen = Some(*index);
                }
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
        });
    if let Some(index) = chosen {
        studio.apply_surround(index);
    } else if close {
        studio.surround_open = false;
    }
}

/// Alt+Enter: local intentions plus the language server's quick fixes.
fn intentions_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.intentions_open {
        return;
    }
    let intentions = studio.intentions.clone();
    let actions = studio.code_actions.clone();
    let mut choice = None;
    let mut close = false;
    egui::Window::new("Intention Actions")
        .collapsible(false)
        .resizable(true)
        .default_width(460.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            for (index, intention) in intentions.iter().enumerate() {
                if ui.selectable_label(false, intention.label()).clicked() {
                    choice = Some(index);
                }
            }
            if !intentions.is_empty() && !actions.is_empty() {
                ui.separator();
            }
            for (index, action) in actions.iter().enumerate() {
                let label = match &action.kind {
                    Some(kind) => format!("{}  ({kind})", action.title),
                    None => action.title.clone(),
                };
                if ui.selectable_label(false, label).clicked() {
                    choice = Some(intentions.len() + index);
                }
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
        });
    if let Some(index) = choice {
        studio.run_intention_entry(index);
    } else if close {
        studio.intentions_open = false;
        studio.code_actions.clear();
    }
}

/// Generate code (Ctrl+Shift+G): the chooser over constructors, accessors and
/// override/implement sets.
fn generate_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.generate_open {
        return;
    }
    let mut choice = None;
    let mut close = false;
    egui::Window::new("Generate")
        .collapsible(false)
        .resizable(false)
        .default_width(260.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            for (index, action) in crate::studio::GenerateAction::ALL.iter().enumerate() {
                if ui.selectable_label(false, action.label()).clicked() {
                    choice = Some(index);
                }
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
        });
    if let Some(index) = choice {
        studio.run_generate_action(index);
    } else if close {
        studio.generate_open = false;
    }
}

/// The Override/Implement chooser opened from the Generate menu.
fn generate_methods_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.generate_methods_open {
        return;
    }
    let candidates = studio.generate_methods.clone();
    let mut choice = None;
    let mut close = false;
    egui::Window::new("Choose Methods")
        .collapsible(false)
        .resizable(true)
        .default_width(420.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            for (index, candidate) in candidates.iter().enumerate() {
                let label = format!("{}  -  {}", candidate.label(), candidate.origin);
                if ui.selectable_label(false, label).clicked() {
                    choice = Some(index);
                }
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
        });
    if let Some(index) = choice {
        if let Err(message) = studio.generate_method(index) {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.generate_methods_open = false;
    }
}

/// Extract Variable/Method and Change Signature share one name field.
fn refactor_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.refactor_open {
        return;
    }
    let (title, hint) = match studio.refactor_kind {
        crate::studio::RefactorKind::ExtractVariable => ("Extract Variable", "New variable name"),
        crate::studio::RefactorKind::ExtractMethod => ("Extract Method", "New method name"),
        crate::studio::RefactorKind::ChangeSignature => (
            "Change Signature",
            "Parameter list, e.g. a: Int, b: String = \"\"",
        ),
    };
    let mut apply = false;
    let mut close = false;
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .default_width(380.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new(hint).size(11.0).color(MUTED));
            let response = ui.text_edit_singleline(&mut studio.refactor_query);
            if studio.refactor_focus {
                response.request_focus();
                studio.refactor_focus = false;
            }
            let enter = response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                if ui.button("Apply").clicked() || enter {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if apply {
        if let Err(message) = studio.apply_refactor() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.refactor_open = false;
    }
}

/// Unified diff window opened from Local History.
fn diff_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    let Some(view) = studio.diff_view.clone() else {
        return;
    };
    let mut open = true;
    egui::Window::new("Diff")
        .collapsible(false)
        .resizable(true)
        .default_width(760.0)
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
            ui.label(RichText::new(&view.title).size(10.5).color(MUTED));
            ui.separator();
            egui::ScrollArea::both()
                .max_height(420.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for line in &view.lines {
                        let (marker, color) = match line.kind {
                            crate::diff::DiffKind::Equal => (" ", TEXT),
                            crate::diff::DiffKind::Insert => ("+", RUN_GREEN),
                            crate::diff::DiffKind::Delete => ("-", ERROR),
                        };
                        ui.label(
                            RichText::new(format!(
                                "{marker} {}",
                                line.text.trim_end_matches(['\n', '\r'])
                            ))
                            .monospace()
                            .size(11.0)
                            .color(color),
                        );
                    }
                });
        });
    if !open {
        studio.diff_view = None;
    }
}

/// Go to Class (Ctrl+N): local declaration index when no language server is
/// running.
fn class_search_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.class_search_open {
        return;
    }
    let mut open = true;
    let mut chosen: Option<usize> = None;
    egui::Window::new("Go to Class")
        .collapsible(false)
        .resizable(true)
        .default_width(540.0)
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
                egui::TextEdit::singleline(&mut studio.class_search_query)
                    .id(ui.make_persistent_id("class-search-field"))
                    .desired_width(f32::INFINITY)
                    .hint_text("Class or symbol name"),
            );
            if studio.class_search_focus {
                response.request_focus();
                studio.class_search_focus = false;
            }
            ui.label(RichText::new("Ctrl+N").size(10.0).color(MUTED));
            ui.separator();
            let results = studio.class_search_results();
            let enter =
                response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if results.is_empty() {
                        ui.label(
                            RichText::new("No matching symbols")
                                .size(11.0)
                                .color(MUTED),
                        );
                    }
                    for (index, declaration) in results.iter().enumerate() {
                        let badge = match declaration.kind {
                            crate::symbolindex::SymbolKind::Class => "C",
                            crate::symbolindex::SymbolKind::Interface => "I",
                            crate::symbolindex::SymbolKind::Enum => "E",
                            crate::symbolindex::SymbolKind::Function => "M",
                            crate::symbolindex::SymbolKind::Field => "F",
                        };
                        let name = declaration
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default();
                        let label = format!(
                            "{badge} {}  ({name}:{})",
                            declaration.name, declaration.line
                        );
                        if ui.selectable_label(false, label).clicked() {
                            chosen = Some(index);
                        }
                    }
                });
            if enter && !results.is_empty() {
                chosen = Some(0);
            }
        });
    if let Some(index) = chosen {
        studio.open_class_search_result(index);
    } else if !open {
        studio.class_search_open = false;
    }
}

/// Markdown preview (Ctrl+Shift+M): headings, paragraphs, bullets, quotes and
/// code blocks rendered with the editor's palette.
fn markdown_preview_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.markdown_preview_open {
        return;
    }
    let blocks = studio
        .doc()
        .map(|doc| crate::markdown::blocks(&doc.text))
        .unwrap_or_default();
    let mut open = true;
    egui::Window::new("Markdown Preview")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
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
            egui::ScrollArea::vertical()
                .max_height(520.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if blocks.is_empty() {
                        ui.label(RichText::new("Empty document").size(11.0).color(MUTED));
                    }
                    for block in &blocks {
                        match block.kind {
                            crate::markdown::BlockKind::Heading(level) => {
                                let size = match level {
                                    1 => 20.0,
                                    2 => 17.0,
                                    3 => 15.0,
                                    _ => 13.0,
                                };
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(&block.text)
                                        .size(size)
                                        .strong()
                                        .color(BRIGHT),
                                );
                            }
                            crate::markdown::BlockKind::Paragraph => {
                                ui.label(RichText::new(&block.text).size(11.5).color(TEXT));
                                ui.add_space(4.0);
                            }
                            crate::markdown::BlockKind::Bullet => {
                                ui.label(
                                    RichText::new(format!("• {}", block.text))
                                        .size(11.5)
                                        .color(TEXT),
                                );
                            }
                            crate::markdown::BlockKind::Quote => {
                                ui.label(
                                    RichText::new(format!("▏ {}", block.text))
                                        .size(11.5)
                                        .italics()
                                        .color(MUTED),
                                );
                            }
                            crate::markdown::BlockKind::Code => {
                                ui.label(
                                    RichText::new(&block.text)
                                        .monospace()
                                        .size(11.0)
                                        .color(ACCENT),
                                );
                                ui.add_space(4.0);
                            }
                        }
                    }
                });
        });
    if !open {
        studio.markdown_preview_open = false;
    }
}

/// Settings (Ctrl+Alt+S): editor preferences, persisted on Close.
fn settings_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.settings_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Settings")
        .collapsible(false)
        .resizable(false)
        .default_width(380.0)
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
            ui.label(RichText::new("Editor").size(12.0).strong().color(BRIGHT));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Font size").size(11.5));
                ui.add(egui::Slider::new(&mut studio.editor_settings.font_size, 8.0..=28.0));
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Tab size").size(11.5));
                ui.add(egui::Slider::new(&mut studio.editor_settings.tab_size, 1..=8));
            });
            ui.checkbox(
                &mut studio.editor_settings.soft_wrap,
                RichText::new("Soft wrap").size(11.5),
            );
            ui.checkbox(
                &mut studio.editor_settings.show_line_numbers,
                RichText::new("Show line numbers").size(11.5),
            );
            ui.checkbox(
                &mut studio.editor_settings.highlight_current_line,
                RichText::new("Highlight current line").size(11.5),
            );
            ui.checkbox(
                &mut studio.editor_settings.format_on_save,
                RichText::new("Format on save").size(11.5),
            );
            ui.checkbox(
                &mut studio.save_actions.trim_trailing_whitespace,
                RichText::new("Trim trailing whitespace on save").size(11.5),
            );
            ui.checkbox(
                &mut studio.save_actions.ensure_final_newline,
                RichText::new("Ensure final newline on save").size(11.5),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Apply").clicked() {
                    studio.apply_editor_settings();
                }
                if ui.button("Keymap…").clicked() {
                    studio.open_keymap();
                }
                if ui.button("Close").clicked() {
                    studio.apply_editor_settings();
                    studio.settings_open = false;
                }
            });
        });
    if !open {
        studio.apply_editor_settings();
        studio.settings_open = false;
    }
}

/// Keymap editor: rebind shortcuts, reset, export/import as JSON.
fn keymap_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.keymap_open {
        return;
    }
    let mut open = true;
    let mut reset_all = false;
    let mut export = false;
    let mut import = false;
    egui::Window::new("Keymap")
        .collapsible(false)
        .resizable(true)
        .default_width(520.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .open(&mut open)
        .show(ui.ctx(), |ui| {
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for action in studio.keymap.action_ids() {
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                [190.0, 20.0],
                                egui::Label::new(RichText::new(&action).size(11.5)),
                            );
                            let mut text = studio
                                .keymap
                                .binding(&action)
                                .unwrap_or_default()
                                .to_string();
                            let response = ui.add_sized(
                                [150.0, 20.0],
                                egui::TextEdit::singleline(&mut text)
                                    .id(egui::Id::unique(("keymap", &action))),
                            );
                            if response.changed() {
                                studio.keymap_error = None;
                                if let Err(message) = studio.keymap.set(&action, &text) {
                                    studio.keymap_error = Some(message);
                                }
                            }
                            let customized = studio.keymap.is_customized(&action);
                            if ui
                                .add_enabled(customized, egui::Button::new("Reset"))
                                .clicked()
                            {
                                studio.keymap.reset(&action);
                            }
                        });
                    }
                });
            if let Some(error) = &studio.keymap_error {
                ui.label(RichText::new(error).size(10.5).color(ERROR));
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Reset All").clicked() {
                    reset_all = true;
                }
                if ui
                    .button("Export")
                    .on_hover_text("Copy the keymap JSON to the clipboard")
                    .clicked()
                {
                    export = true;
                }
                if ui.button("Import").clicked() {
                    import = true;
                }
            });
            ui.add(
                egui::TextEdit::multiline(&mut studio.keymap_import)
                    .id(ui.make_persistent_id("keymap-import"))
                    .desired_rows(3)
                    .hint_text("Paste keymap JSON here, then press Import"),
            );
        });
    if reset_all {
        studio.keymap.reset_all();
    }
    if export {
        ui.ctx().copy_text(studio.keymap.export_json());
        studio.keymap_error = None;
    }
    if import {
        let text = studio.keymap_import.clone();
        match studio.keymap.import_json(&text) {
            Ok(count) => {
                studio.keymap_error = None;
                studio.keymap_import.clear();
                studio.banner = Some(Banner::Info(format!("Imported {count} shortcut(s).")));
            }
            Err(message) => studio.keymap_error = Some(message),
        }
    }
    if !open {
        studio.apply_keymap();
        studio.keymap_open = false;
    }
}

/// Clipboard ring (Ctrl+Shift+V): paste an earlier copy.
fn clipboard_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.clipboard_open {
        return;
    }
    let entries = studio.clip_history.entries().to_vec();
    let mut open = true;
    let mut chosen = None;
    let mut clear = false;
    egui::Window::new("Clipboard History")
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
                RichText::new("Ctrl+Shift+V - click an entry to paste it")
                    .size(10.0)
                    .color(MUTED),
            );
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if entries.is_empty() {
                        ui.label(
                            RichText::new("Nothing copied yet")
                                .size(11.0)
                                .color(MUTED),
                        );
                    }
                    for (index, entry) in entries.iter().enumerate() {
                        let preview: String =
                            entry.lines().next().unwrap_or("").chars().take(80).collect();
                        if ui
                            .selectable_label(false, preview)
                            .on_hover_text(entry)
                            .clicked()
                        {
                            chosen = Some(index);
                        }
                    }
                });
            if ui.button("Clear").clicked() {
                clear = true;
            }
        });
    if let Some(index) = chosen {
        studio.paste_clipboard_entry(index);
    } else if clear {
        studio.clip_history.clear();
    } else if !open {
        studio.clipboard_open = false;
    }
}

/// Gradle tool window: filter the parsed `gradlew tasks --all` output and run
/// the chosen task.
fn gradle_tasks_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.gradle_tasks_open {
        return;
    }
    let loading = studio.gradle_tasks_loading();
    let tasks: Vec<crate::gradletasks::GradleTask> =
        crate::gradletasks::matching(&studio.gradle_tasks, &studio.gradle_tasks_query)
            .into_iter()
            .cloned()
            .collect();
    let mut open = true;
    let mut chosen: Option<String> = None;
    let mut reload = false;
    egui::Window::new("Gradle Tasks")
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
            ui.add(
                egui::TextEdit::singleline(&mut studio.gradle_tasks_query)
                    .id(ui.make_persistent_id("gradle-task-filter"))
                    .desired_width(f32::INFINITY)
                    .hint_text("Filter tasks"),
            );
            if loading {
                ui.label(
                    RichText::new("Loading tasks from Gradle...")
                        .size(11.0)
                        .color(ACCENT),
                );
            } else if studio.gradle_tasks.is_empty() {
                ui.label(RichText::new("No tasks loaded").size(11.0).color(MUTED));
            }
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(360.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for task in &tasks {
                        let label = if task.description.is_empty() {
                            task.name.clone()
                        } else {
                            format!("{}  - {}", task.name, task.description)
                        };
                        if ui
                            .selectable_label(false, label)
                            .on_hover_text(&task.group)
                            .clicked()
                        {
                            chosen = Some(task.name.clone());
                        }
                    }
                });
            if ui.button("Reload").clicked() {
                reload = true;
            }
        });
    if reload {
        studio.reload_gradle_tasks();
    }
    if let Some(name) = chosen {
        if let Err(message) = studio.run_gradle_task(&name) {
            studio.banner = Some(Banner::Error(message));
        }
    } else if !open {
        studio.gradle_tasks_open = false;
    }
}

/// Resource Manager: every `res/` resource grouped by kind, plus the unused,
/// missing-translation and duplicate analyses. Rows open their declaring file.
fn resource_manager_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.resource_manager_open {
        return;
    }
    let groups: Vec<(&'static str, Vec<crate::resourceindex::Resource>)> = studio
        .resource_groups()
        .into_iter()
        .map(|(kind, list)| (kind, list.into_iter().cloned().collect()))
        .collect();
    let unused = studio.resource_unused.clone();
    let missing = studio.resource_missing_translations.clone();
    let duplicates = studio.resource_duplicates.clone();
    let base_strings: Vec<(String, PathBuf)> = studio
        .resources
        .iter()
        .filter(|resource| {
            resource.kind == crate::resourceindex::ResourceKind::String
                && resource.qualifiers.is_empty()
        })
        .map(|resource| (resource.name.clone(), resource.path.clone()))
        .collect();
    let indexed = studio.resources.len();

    let mut open = true;
    let mut rescan = false;
    let mut jump: Option<PathBuf> = None;
    egui::Window::new("Resource Manager")
        .collapsible(false)
        .resizable(true)
        .default_width(620.0)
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
                ui.add(
                    egui::TextEdit::singleline(&mut studio.resource_filter)
                        .id(ui.make_persistent_id("resource-filter"))
                        .desired_width(260.0)
                        .hint_text("Filter resources"),
                );
                if ui.button("Rescan").clicked() {
                    rescan = true;
                }
            });
            ui.label(
                RichText::new(format!(
                    "{indexed} resources - {} unused - {} missing translations - {} duplicates",
                    unused.len(),
                    missing.len(),
                    duplicates.len()
                ))
                .size(10.5)
                .color(MUTED),
            );
            ui.separator();
            let filtered: usize = groups.iter().map(|(_, list)| list.len()).sum();
            egui::ScrollArea::vertical()
                .max_height(460.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::CollapsingHeader::new(format!("Resources ({filtered})"))
                        .default_open(true)
                        .show(ui, |ui| {
                            for (kind, list) in &groups {
                                ui.add_space(2.0);
                                ui.label(
                                    RichText::new(*kind).size(10.5).strong().color(BRIGHT),
                                );
                                for resource in list {
                                    ui.horizontal(|ui| {
                                        ui.add_space(10.0);
                                        let qualifiers = if resource.qualifiers.is_empty() {
                                            String::new()
                                        } else {
                                            format!("  [{}]", resource.qualifiers)
                                        };
                                        let row = ui.add(
                                            egui::Label::new(
                                                RichText::new(format!(
                                                    "{}{qualifiers}",
                                                    resource.name
                                                ))
                                                .size(11.0)
                                                .color(TEXT),
                                            )
                                            .sense(egui::Sense::click()),
                                        );
                                        if row.hovered() {
                                            ui.ctx()
                                                .set_cursor_icon(egui::CursorIcon::PointingHand);
                                        }
                                        if row
                                            .on_hover_text(
                                                studio.relative_display(&resource.path),
                                            )
                                            .clicked()
                                        {
                                            jump = Some(resource.path.clone());
                                        }
                                    });
                                }
                            }
                        });
                    egui::CollapsingHeader::new(format!("Unused ({})", unused.len()))
                        .default_open(false)
                        .show(ui, |ui| {
                            for resource in &unused {
                                ui.horizontal(|ui| {
                                    let row = ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "{}/{}",
                                                resource.kind.as_str(),
                                                resource.name
                                            ))
                                            .size(11.0)
                                            .color(TEXT),
                                        )
                                        .sense(egui::Sense::click()),
                                    );
                                    if row
                                        .on_hover_text(
                                            studio.relative_display(&resource.path),
                                        )
                                        .clicked()
                                    {
                                        jump = Some(resource.path.clone());
                                    }
                                });
                            }
                        });
                    egui::CollapsingHeader::new(format!(
                        "Missing translations ({})",
                        missing.len()
                    ))
                    .default_open(false)
                    .show(ui, |ui| {
                        for name in &missing {
                            let row = ui.add(
                                egui::Label::new(RichText::new(name).size(11.0).color(TEXT))
                                    .sense(egui::Sense::click()),
                            );
                            if row
                                .on_hover_text(
                                    "Declared in the base values but absent from a locale",
                                )
                                .clicked()
                            {
                                if let Some((_, path)) =
                                    base_strings.iter().find(|(base, _)| base == name)
                                {
                                    jump = Some(path.clone());
                                }
                            }
                        }
                    });
                    egui::CollapsingHeader::new(format!(
                        "Duplicates ({})",
                        duplicates.len()
                    ))
                    .default_open(false)
                    .show(ui, |ui| {
                        for duplicate in &duplicates {
                            ui.label(RichText::new(duplicate).size(11.0).color(TEXT));
                        }
                    });
                });
        });
    if rescan {
        studio.rescan_resources();
    }
    if let Some(path) = jump {
        studio.open_at_line(&path, 1);
    }
    if !open {
        studio.resource_manager_open = false;
    }
}

/// APK Analyzer: entry sizes from the ZIP central directory, largest first.
fn apk_analyzer_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.apk_analyzer_open {
        return;
    }
    let title = studio
        .apk_path
        .as_ref()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let entries = studio.apk_entries.clone();
    let total = crate::apkentries::total_uncompressed(&entries);
    let mut rows = entries.clone();
    rows.sort_by(|a, b| b.uncompressed.cmp(&a.uncompressed));
    let mut open = true;
    egui::Window::new(format!("APK Analyzer - {title}"))
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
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
                RichText::new(format!(
                    "{} entries - {} bytes uncompressed",
                    entries.len(),
                    total
                ))
                .size(10.5)
                .color(MUTED),
            );
            ui.horizontal(|ui| {
                if ui
                    .button("Share over Wi-Fi")
                    .on_hover_text("Temporary LAN download link for this APK")
                    .clicked()
                {
                    if let Some(path) = studio.apk_path.clone() {
                        if let Err(message) = studio.share_apk(&path) {
                            studio.banner = Some(Banner::Error(message));
                        }
                    }
                }
                if studio.share_info.is_some() && ui.button("Stop sharing").clicked() {
                    studio.stop_share();
                }
            });
            if let Some(share) = studio.share_info.clone() {
                ui.label(
                    RichText::new(format!("Sharing {} ({} bytes)", share.url, share.bytes))
                        .monospace()
                        .size(10.5)
                        .color(ACCENT),
                );
                ui.label(
                    RichText::new(format!("SHA-256 {}", share.sha256))
                        .monospace()
                        .size(9.5)
                        .color(MUTED),
                );
                ui.label(
                    RichText::new(format!("Downloads: {}", studio.share_downloads()))
                        .size(10.5)
                        .color(MUTED),
                );
            }
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for entry in rows.iter().take(500) {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{:>12}", entry.uncompressed))
                                    .monospace()
                                    .size(10.5)
                                    .color(MUTED),
                            );
                            ui.label(
                                RichText::new(&entry.name)
                                    .monospace()
                                    .size(11.0)
                                    .color(TEXT),
                            );
                        });
                    }
                });
        });
    if !open {
        studio.apk_analyzer_open = false;
    }
}

/// Device Manager: SDK status, physical devices, virtual devices with
/// launch/stop, and a wireless pairing entry point.
fn device_manager_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.device_manager_open {
        return;
    }
    if studio.sdk_location.is_none() && studio.sdk_error.is_none() {
        studio.refresh_device_manager();
    }
    let mut open = true;
    let mut refresh = false;
    let mut pair = false;
    let mut create = false;
    let mut launch: Option<String> = None;
    let mut stop: Option<String> = None;
    egui::Window::new("Device Manager")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .frame(
            egui::Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(12)),
        )
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                if ui.button("Refresh").clicked() {
                    refresh = true;
                }
                if ui.button("Create Virtual Device").clicked() {
                    create = true;
                }
                if ui.button("Pair Devices Using Wi-Fi").clicked() {
                    pair = true;
                }
            });
            match (&studio.sdk_location, &studio.sdk_error) {
                (Some(sdk), _) => {
                    ui.label(
                        RichText::new(format!("SDK: {}", sdk.root.display()))
                            .size(10.0)
                            .color(MUTED),
                    );
                }
                (None, Some(error)) => {
                    ui.label(RichText::new(error).size(10.5).color(ERROR));
                }
                _ => {}
            }
            if let Some(error) = studio.device_manager_error.clone() {
                ui.label(RichText::new(error).size(10.5).color(ERROR));
            }
            ui.add(
                egui::TextEdit::singleline(&mut studio.device_manager_filter)
                    .hint_text("Search devices")
                    .desired_width(f32::INFINITY),
            );
            let filter = studio.device_manager_filter.to_lowercase();
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.label(RichText::new("Physical devices").strong().size(12.0));
                    let physical: Vec<crate::devices::DeviceInfo> = studio
                        .device_infos
                        .iter()
                        .filter(|device| device.kind == crate::devices::DeviceKind::Physical)
                        .filter(|device| {
                            filter.is_empty()
                                || device.serial.to_lowercase().contains(&filter)
                                || device.model.to_lowercase().contains(&filter)
                        })
                        .cloned()
                        .collect();
                    if physical.is_empty() {
                        ui.label(RichText::new("None connected").size(11.0).color(MUTED));
                    }
                    for device in physical {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&device.model).size(11.5).color(TEXT));
                            ui.label(RichText::new(&device.serial).size(10.5).color(MUTED));
                            let (state, color) = device_state_label(device.state);
                            ui.label(RichText::new(state).size(10.5).color(color));
                        });
                    }
                    ui.add_space(6.0);
                    ui.label(RichText::new("Virtual devices").strong().size(12.0));
                    let avds = studio.avd_names.clone();
                    if avds.is_empty() {
                        ui.label(RichText::new("No AVDs installed").size(11.0).color(MUTED));
                    }
                    for avd in avds {
                        if !filter.is_empty() && !avd.to_lowercase().contains(&filter) {
                            continue;
                        }
                        let state = studio.emulator_state(&avd);
                        let running = studio.emulator_running(&avd);
                        let serial = studio
                            .device_infos
                            .iter()
                            .find(|device| device.avd.as_deref() == Some(avd.as_str()))
                            .map(|device| device.serial.clone());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&avd).size(11.5).color(TEXT));
                            let (label, color) = match state {
                                Some(crate::emulator::EmulatorState::Ready) => ("Ready", RUN_GREEN),
                                Some(crate::emulator::EmulatorState::Starting)
                                | Some(crate::emulator::EmulatorState::WaitingForAdb)
                                | Some(crate::emulator::EmulatorState::Booting) => {
                                    ("Starting…", ACCENT)
                                }
                                Some(crate::emulator::EmulatorState::Stopping) => {
                                    ("Stopping…", WARNING)
                                }
                                Some(crate::emulator::EmulatorState::Failed) => ("Failed", ERROR),
                                Some(crate::emulator::EmulatorState::Disconnected) => {
                                    ("Disconnected", ERROR)
                                }
                                Some(crate::emulator::EmulatorState::Stopped) => ("Stopped", MUTED),
                                None if running => ("Running", RUN_GREEN),
                                None => ("Stopped", MUTED),
                            };
                            ui.label(RichText::new(label).size(10.5).color(color));
                            if let Some(serial) = serial {
                                ui.label(RichText::new(serial).size(10.0).color(MUTED));
                            }
                            if running {
                                if ui.small_button("Stop").clicked() {
                                    stop = Some(avd.clone());
                                }
                            } else if ui.small_button("Launch").clicked() {
                                launch = Some(avd.clone());
                            }
                        });
                    }
                });
        });
    if refresh {
        studio.refresh_device_manager();
    }
    if pair {
        studio.open_wireless_pairing();
    }
    if create {
        studio.open_avd_wizard();
    }
    if let Some(avd) = launch {
        if let Err(message) = studio.launch_avd(&avd) {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if let Some(avd) = stop {
        if let Err(message) = studio.stop_avd(&avd) {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if !open {
        studio.device_manager_open = false;
    }
}

fn device_state_label(state: crate::devices::DeviceState) -> (&'static str, egui::Color32) {
    use crate::devices::DeviceState::*;
    match state {
        Online => ("Online", RUN_GREEN),
        Offline => ("Offline", WARNING),
        Unauthorized => ("Unauthorized", ERROR),
        Booting => ("Booting", ACCENT),
        Disconnected => ("Disconnected", MUTED),
    }
}

/// Wireless debugging: pair with the code (password field, never logged) and
/// connect on the adb port.
fn wireless_pairing_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.wireless_open {
        return;
    }
    let mut open = true;
    let mut qr_generate = false;
    let mut qr_pair = false;
    egui::Window::new("Pair Devices Using Wi-Fi")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(460.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .frame(
            egui::Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(12)),
        )
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(
                    "On the device: Developer options > Wireless debugging > Pair device with pairing code.",
                )
                .size(10.5)
                .color(MUTED),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("IP address");
                ui.add(
                    egui::TextEdit::singleline(&mut studio.wireless_host)
                        .desired_width(150.0)
                        .hint_text("192.168.1.5"),
                );
                if ui
                    .small_button("Discover")
                    .on_hover_text("Look for wireless debugging services (adb mDNS)")
                    .clicked()
                {
                    if let Err(message) = studio.discover_wireless() {
                        studio.banner = Some(Banner::Error(message));
                    }
                }
            });
            if !studio.mdns_services.is_empty() {
                for service in studio.mdns_services.clone() {
                    ui.label(
                        RichText::new(format!(
                            "{}  {}  {}",
                            service.name, service.service_type, service.address
                        ))
                        .monospace()
                        .size(10.0)
                        .color(TEXT),
                    );
                }
            }
            ui.horizontal(|ui| {
                ui.label("Pairing port");
                ui.add(egui::TextEdit::singleline(&mut studio.wireless_pair_port).desired_width(70.0));
                ui.label("Code");
                ui.add(
                    egui::TextEdit::singleline(&mut studio.wireless_code)
                        .password(true)
                        .desired_width(70.0),
                );
            });
            if ui.button("Pair").clicked() {
                if let Err(message) = studio.pair_wireless() {
                    studio.banner = Some(Banner::Error(message));
                }
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Pair using QR code").clicked() {
                    qr_generate = true;
                }
                if studio.qr_modules.is_some() {
                    if ui.button("Regenerate").clicked() {
                        qr_generate = true;
                    }
                    if ui
                        .add_enabled(studio.qr_ready, egui::Button::new("Pair with QR"))
                        .clicked()
                    {
                        qr_pair = true;
                    }
                }
            });
            if let Some(modules) = studio.qr_modules.clone() {
                qr_view(ui, &modules);
                ui.label(
                    RichText::new(format!("Service: {}", studio.qr_service))
                        .monospace()
                        .size(10.0)
                        .color(MUTED),
                );
                ui.label(
                    RichText::new(if studio.qr_ready {
                        "Pairing service found - ready to pair"
                    } else {
                        "Scan the code on the phone, then press Discover"
                    })
                    .size(10.5)
                    .color(if studio.qr_ready { RUN_GREEN } else { MUTED }),
                );
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Connection port");
                ui.add(
                    egui::TextEdit::singleline(&mut studio.wireless_connect_port)
                        .desired_width(70.0),
                );
                if ui.button("Connect").clicked() {
                    if let Err(message) = studio.connect_wireless() {
                        studio.banner = Some(Banner::Error(message));
                    }
                }
            });
            let (label, color) = match &studio.wireless_state {
                crate::wireless::PairState::Idle => ("Idle", MUTED),
                crate::wireless::PairState::Pairing => ("Pairing…", ACCENT),
                crate::wireless::PairState::Paired => ("Paired", RUN_GREEN),
                crate::wireless::PairState::Connecting => ("Connecting…", ACCENT),
                crate::wireless::PairState::Connected => ("Connected", RUN_GREEN),
                crate::wireless::PairState::Failed(message) => (message.as_str(), ERROR),
            };
            ui.label(RichText::new(label).size(11.0).color(color));
        });
    if qr_generate {
        if let Err(message) = studio.start_qr_pairing() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if qr_pair {
        if let Err(message) = studio.pair_with_qr() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if !open {
        studio.wireless_open = false;
    }
}

/// Draw a QR matrix (true = dark) with a white quiet zone.
fn qr_view(ui: &mut egui::Ui, modules: &[Vec<bool>]) {
    const SCALE: f32 = 3.0;
    const QUIET: usize = 4;
    let rows = modules.len();
    let cols = modules.iter().map(Vec::len).max().unwrap_or(0);
    if rows == 0 || cols == 0 {
        return;
    }
    let side = (rows.max(cols) + QUIET * 2) as f32 * SCALE;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, Color32::WHITE);
    let origin = rect.min + egui::vec2(QUIET as f32 * SCALE, QUIET as f32 * SCALE);
    for (y, row) in modules.iter().enumerate() {
        for (x, dark) in row.iter().enumerate() {
            if *dark {
                painter.rect_filled(
                    egui::Rect::from_min_size(
                        origin + egui::vec2(x as f32 * SCALE, y as f32 * SCALE),
                        egui::vec2(SCALE, SCALE),
                    ),
                    0.0,
                    Color32::BLACK,
                );
            }
        }
    }
}

/// Create Virtual Device wizard: name, installed system image, hardware
/// profile, RAM and cores. Writes a new AVD only after validation.
fn avd_wizard_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.avd_wizard_open {
        return;
    }
    let mut open = true;
    let mut create = false;
    egui::Window::new("Create Virtual Device")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(520.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .frame(
            egui::Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(12)),
        )
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("AVD name").size(11.0).color(MUTED));
            ui.add(
                egui::TextEdit::singleline(&mut studio.avd_wizard_name)
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(6.0);
            ui.label(RichText::new("System image").size(11.0).color(MUTED));
            let images: Vec<(usize, String)> = studio
                .avd_wizard_images
                .iter()
                .enumerate()
                .map(|(index, image)| {
                    (
                        index,
                        format!("{} {} {}", image.api, image.variant, image.abi),
                    )
                })
                .collect();
            egui::ComboBox::from_id_salt("avd-wizard-image")
                .selected_text(
                    images
                        .get(studio.avd_wizard_image)
                        .map(|(_, label)| label.clone())
                        .unwrap_or_else(|| "No images installed".to_string()),
                )
                .width(380.0)
                .show_ui(ui, |ui| {
                    for (index, label) in &images {
                        ui.selectable_value(&mut studio.avd_wizard_image, *index, label);
                    }
                });
            ui.add_space(6.0);
            ui.label(RichText::new("Hardware profile").size(11.0).color(MUTED));
            let profiles: Vec<(usize, String)> = studio
                .avd_wizard_profiles
                .iter()
                .enumerate()
                .map(|(index, profile)| {
                    (
                        index,
                        format!(
                            "{} - {}x{} @ {}",
                            profile.name, profile.width, profile.height, profile.density
                        ),
                    )
                })
                .collect();
            egui::ComboBox::from_id_salt("avd-wizard-profile")
                .selected_text(
                    profiles
                        .get(studio.avd_wizard_profile)
                        .map(|(_, label)| label.clone())
                        .unwrap_or_else(|| "No profiles".to_string()),
                )
                .width(380.0)
                .show_ui(ui, |ui| {
                    for (index, label) in &profiles {
                        ui.selectable_value(&mut studio.avd_wizard_profile, *index, label);
                    }
                });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("RAM (MB)").size(11.0));
                ui.add(egui::Slider::new(&mut studio.avd_wizard_ram, 256..=8192));
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("CPU cores").size(11.0));
                ui.add(egui::Slider::new(&mut studio.avd_wizard_cores, 1..=8));
            });
            if let Some(error) = studio.avd_wizard_error.clone() {
                ui.label(RichText::new(error).size(11.0).color(ERROR));
            }
            ui.horizontal(|ui| {
                if ui.button("Create").clicked() {
                    create = true;
                }
                if ui.button("Cancel").clicked() {
                    studio.avd_wizard_open = false;
                }
            });
        });
    if create {
        if let Err(message) = studio.create_avd() {
            studio.avd_wizard_error = Some(message);
        }
    }
    if !open {
        studio.avd_wizard_open = false;
    }
}

/// Convert the selection (or the whole file) with one text transformation.
fn convert_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.convert_open {
        return;
    }
    use crate::textconvert::Conversion;
    let conversions = [
        Conversion::Base64Encode,
        Conversion::Base64Decode,
        Conversion::UrlEncode,
        Conversion::UrlDecode,
        Conversion::HexEncode,
        Conversion::HexDecode,
        Conversion::JsonEscape,
        Conversion::JsonUnescape,
    ];
    let mut open = true;
    let mut chosen = None;
    egui::Window::new("Convert")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(320.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Applies to the selection, or to the whole file")
                    .size(10.0)
                    .color(MUTED),
            );
            for conversion in conversions {
                if ui.selectable_label(false, conversion.label()).clicked() {
                    chosen = Some(conversion);
                }
            }
        });
    if let Some(conversion) = chosen {
        match studio.convert_selection(conversion) {
            Ok(()) => studio.convert_open = false,
            Err(message) => studio.banner = Some(Banner::Error(message)),
        }
    }
    if !open {
        studio.convert_open = false;
    }
}

/// Status bar -> encoding switch. Reinterprets the file on disk; never saves.
fn encoding_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.encoding_open {
        return;
    }
    let Some(doc) = studio.doc() else {
        studio.encoding_open = false;
        return;
    };
    let current = doc.encoding;
    let file_name = doc.file_name();
    let error = studio.encoding_error.clone();
    let mut open = true;
    let mut chosen = None;
    egui::Window::new("File Encoding")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(300.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(format!("Reinterpret {file_name} with:"))
                    .size(11.5)
                    .color(TEXT),
            );
            ui.add_space(4.0);
            for &(label, encoding) in crate::encoding::label_choices() {
                if ui.selectable_label(encoding == current, label).clicked() {
                    chosen = Some(encoding);
                }
            }
            if let Some(error) = &error {
                ui.add_space(6.0);
                ui.label(RichText::new(error).size(11.0).color(ERROR));
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new("The buffer stays unsaved; Save writes the new encoding.")
                    .size(10.0)
                    .color(MUTED),
            );
        });
    if let Some(encoding) = chosen {
        match studio.switch_encoding(encoding) {
            Ok(()) => {
                studio.encoding_error = None;
                studio.encoding_open = false;
            }
            Err(message) => studio.encoding_error = Some(message),
        }
    }
    if !open {
        studio.encoding_open = false;
    }
}

/// Insert Live Template (Ctrl+J): filter the template table and insert.
fn live_templates_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.templates_open {
        return;
    }
    let mut open = true;
    let mut chosen: Option<&'static str> = None;
    egui::Window::new("Insert Live Template")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(460.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut studio.templates_query)
                    .id(ui.make_persistent_id("live-template-field"))
                    .desired_width(f32::INFINITY)
                    .hint_text("Template prefix"),
            );
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let matches = crate::livetemplates::matching(&studio.templates_query);
                    if matches.is_empty() {
                        ui.label(
                            RichText::new("No matching template")
                                .size(11.0)
                                .color(MUTED),
                        );
                    }
                    for template in matches {
                        let label =
                            format!("{}  -  {}", template.abbrev, template.description);
                        if ui.selectable_label(false, label).clicked() {
                            chosen = Some(template.abbrev);
                        }
                    }
                });
        });
    if let Some(abbrev) = chosen {
        if let Some(index) = crate::livetemplates::templates()
            .iter()
            .position(|template| template.abbrev == abbrev)
        {
            studio.insert_live_template(index);
        }
    }
    if !open {
        studio.templates_open = false;
    }
}

/// Git Blame (Ctrl+Alt+B): per-line author and commit summary.
fn blame_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.blame_open {
        return;
    }
    let mut open = true;
    let lines = studio.blame_lines.clone();
    egui::Window::new("Git Blame")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if lines.is_empty() {
                        ui.label(
                            RichText::new("No blame yet (is this a git repository?)")
                                .size(11.0)
                                .color(MUTED),
                        );
                    }
                    for line in &lines {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{:>4}", line.line))
                                    .monospace()
                                    .size(10.5)
                                    .color(MUTED),
                            );
                            ui.label(RichText::new(&line.author).size(11.0).color(TEXT));
                            ui.label(
                                RichText::new(&line.summary).size(10.5).color(MUTED),
                            );
                        });
                    }
                });
        });
    if !open {
        studio.blame_open = false;
    }
}

/// Emoji picker (Ctrl+Alt+Shift+E): search by name, click to insert.
fn emoji_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.emojis_open {
        return;
    }
    let mut open = true;
    let mut chosen: Option<&'static str> = None;
    egui::Window::new("Emoji")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(420.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut studio.emoji_query)
                    .id(ui.make_persistent_id("emoji-field"))
                    .desired_width(f32::INFINITY)
                    .hint_text("Search emoji"),
            );
            ui.separator();
            let matches = crate::emojipicker::matching(&studio.emoji_query);
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for emoji in matches {
                            if ui
                                .button(RichText::new(emoji.glyph).size(18.0))
                                .on_hover_text(emoji.name)
                                .clicked()
                            {
                                chosen = Some(emoji.glyph);
                            }
                        }
                    });
                });
        });
    if let Some(glyph) = chosen {
        studio.insert_emoji(glyph);
    }
    if !open {
        studio.emojis_open = false;
    }
}

/// Coverage results (Ctrl+Alt+F11): JaCoCo line coverage per class.
fn coverage_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.coverage_open {
        return;
    }
    let Some(report) = studio.coverage_report.clone() else {
        return;
    };
    let mut open = true;
    egui::Window::new(format!("Coverage - {}", studio.coverage_title))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            let total = crate::coverage::percent(&report.line);
            ui.label(
                RichText::new(format!(
                    "Line coverage {total:.1}%  ({} covered, {} missed)",
                    report.line.covered, report.line.missed
                ))
                .size(11.5)
                .color(BRIGHT),
            );
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(400.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for class in &report.classes {
                        let percent = crate::coverage::percent(&class.line);
                        let color = if percent >= 80.0 {
                            RUN_GREEN
                        } else if percent >= 50.0 {
                            WARNING
                        } else {
                            ERROR
                        };
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{percent:>5.1}%"))
                                    .monospace()
                                    .size(11.0)
                                    .color(color),
                            );
                            ui.label(
                                RichText::new(&class.name).monospace().size(11.0).color(TEXT),
                            );
                        });
                    }
                });
        });
    if !open {
        studio.coverage_open = false;
    }
}

/// Filter Lines (Ctrl+Alt+Shift+L): keep or remove lines matching a query.
fn line_filter_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.line_filter_open {
        return;
    }
    let mut open = true;
    let mut keep = false;
    let mut remove = false;
    egui::Window::new("Filter Lines")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(380.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Applies to the selection, or the whole file")
                    .size(10.0)
                    .color(MUTED),
            );
            let response = ui.add(
                egui::TextEdit::singleline(&mut studio.line_filter_query)
                    .id(ui.make_persistent_id("line-filter-field"))
                    .desired_width(f32::INFINITY)
                    .hint_text("Text to match"),
            );
            let enter =
                response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                if ui.button("Keep matching").clicked() || enter {
                    keep = true;
                }
                if ui.button("Remove matching").clicked() {
                    remove = true;
                }
                if ui.button("Cancel").clicked() {
                    studio.line_filter_open = false;
                }
            });
        });
    if keep {
        studio.filter_lines(true);
    }
    if remove {
        studio.filter_lines(false);
    }
    if !open {
        studio.line_filter_open = false;
    }
}

/// Code / Split / Design switch for XML layout files.
fn layout_mode_bar(ui: &mut egui::Ui, studio: &mut Studio) {
    ui.horizontal(|ui| {
        for (mode, label) in [
            (crate::studio::LayoutMode::Code, "Code"),
            (crate::studio::LayoutMode::Split, "Split"),
            (crate::studio::LayoutMode::Design, "Design"),
        ] {
            if ui
                .selectable_label(studio.layout_mode == mode, RichText::new(label).size(11.0))
                .clicked()
            {
                studio.layout_mode = mode;
            }
        }
        ui.separator();
        ui.label(RichText::new("Layout editor").size(10.0).color(MUTED));
    });
    ui.separator();
}

fn flatten_view(
    node: &crate::layout_preview::ViewNode,
    depth: usize,
    out: &mut Vec<(String, usize)>,
) {
    let label = match &node.id {
        Some(id) => format!("{}#{}", node.tag, id),
        None => node.tag.clone(),
    };
    out.push((label, depth));
    for child in &node.children {
        flatten_view(child, depth + 1, out);
    }
}

/// Design mode: component tree, clickable preview and the attribute panel.
/// All three share one selection through `layout_editor`.
fn design_panel(ui: &mut egui::Ui, studio: &mut Studio) {
    let Some(text) = studio.doc().map(|doc| doc.text.clone()) else {
        return;
    };
    studio.refresh_layout_elements();
    if studio.layout_editor.elements().is_empty() {
        ui.label(
            RichText::new("No XML elements found")
                .size(11.0)
                .color(MUTED),
        );
        return;
    }

    let root = crate::layout_preview::parse_layout(&text);
    let mut flat: Vec<(String, usize)> = Vec::new();
    flatten_view(&root, 0, &mut flat);
    let selected = studio.layout_editor.selected_index();

    ui.label(RichText::new("Component tree").strong().size(11.5));
    let mut choose: Option<usize> = None;
    egui::ScrollArea::vertical()
        .id_salt("layout-tree")
        .max_height(150.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (index, (label, depth)) in flat.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.add_space(*depth as f32 * 10.0);
                    if ui
                        .selectable_label(selected == Some(index), label)
                        .clicked()
                    {
                        choose = Some(index);
                    }
                });
            }
        });

    ui.separator();
    let placed = crate::layout_preview::layout(&root, 360, 640);
    let scale = (ui.available_width() / 360.0f32).min(200.0 / 640.0).max(0.05);
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(360.0 * scale, 640.0 * scale),
        egui::Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, Color32::from_rgb(0x1E, 0x1E, 0x1E));
    let mut preview_choice: Option<usize> = None;
    for (index, item) in placed.iter().enumerate() {
        let min = rect.min + egui::vec2(item.rect.x as f32 * scale, item.rect.y as f32 * scale);
        let box_rect = egui::Rect::from_min_size(
            min,
            egui::vec2(item.rect.width as f32 * scale, item.rect.height as f32 * scale),
        );
        let is_selected = selected == Some(index);
        painter.rect_stroke(
            box_rect,
            2.0,
            egui::Stroke::new(
                if is_selected { 2.0 } else { 1.0 },
                if is_selected { WARNING } else { ACCENT },
            ),
            egui::StrokeKind::Inside,
        );
        painter.text(
            box_rect.min + egui::vec2(2.0, 1.0),
            egui::Align2::LEFT_TOP,
            &item.label,
            egui::FontId::monospace(8.0),
            TEXT,
        );
        let response = ui.interact(
            box_rect,
            egui::Id::unique(("layout-box", index)),
            egui::Sense::click(),
        );
        if response.clicked() {
            preview_choice = Some(index);
        }
    }

    ui.separator();
    ui.label(RichText::new("Attributes").strong().size(11.5));
    if studio.layout_editor.selected().is_none() {
        ui.label(RichText::new("Select a component").size(10.5).color(MUTED));
    } else {
        let tag = studio
            .layout_editor
            .selected()
            .map(|element| element.tag.clone())
            .unwrap_or_default();
        ui.label(RichText::new(format!("Selected: {tag}")).size(10.0).color(MUTED));
        // Resolved value of a string reference while the reference is kept.
        let resolved_text: Option<String> = {
            let reference = studio.layout_attr_text.clone();
            let name = reference.strip_prefix("@string/").map(str::to_string);
            match (name, studio.active_variant().cloned(), &studio.sync) {
                (Some(name), Some(variant), crate::studio::SyncState::Ready { model, .. }) => {
                    let model = model.clone();
                    let resolution = crate::resources::resolve_string(&model, &variant, &name);
                    if matches!(&resolution, crate::resources::Resolution::Found(_)) {
                        Some(resolution.summary(&name))
                    } else {
                        None
                    }
                }
                _ => None,
            }
        };
        let properties = crate::layout_props::editable_for(&tag);
        let mut apply: Option<(&'static str, String)> = None;
        for property in properties {
            let buffer = match property.name {
                "android:text" => &mut studio.layout_attr_text,
                "android:padding" => &mut studio.layout_attr_padding,
                "android:orientation" => &mut studio.layout_attr_orientation,
                _ => continue,
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(property.label).size(10.5).color(MUTED));
                let response = ui.add(egui::TextEdit::singleline(buffer).desired_width(120.0));
                let enter =
                    response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.small_button("Apply").clicked() || enter {
                    apply = Some((property.name, buffer.clone()));
                }
            });
            if property.name == "android:text" {
                if let Some(resolved) = resolved_text.as_ref() {
                    ui.label(RichText::new(format!("= {resolved}")).size(9.5).color(MUTED));
                }
            }
        }
        if let Some((name, value)) = apply {
            if let Err(message) = studio.apply_layout_attribute(name, &value) {
                studio.banner = Some(Banner::Error(message));
            }
        }
    }

    if let Some(index) = choose {
        studio.select_layout_element(index);
    }
    if let Some(index) = preview_choice {
        studio.select_layout_element(index);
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
                    for template in crate::newproject::templates() {
                        let selected = studio.new_project_template == template.kind;
                        let fill = if selected {
                            Color32::from_rgb(0x4A, 0x6F, 0xB5)
                        } else {
                            HEADER
                        };
                        let stroke = if selected {
                            Stroke::new(1.0, ACCENT)
                        } else {
                            Stroke::new(1.0, BORDER)
                        };
                        let card = egui::Frame::NONE
                            .fill(fill)
                            .stroke(stroke)
                            .corner_radius(CornerRadius::same(4))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(template.name)
                                        .size(12.5)
                                        .strong()
                                        .color(Color32::WHITE),
                                );
                                ui.add_space(2.0);
                                ui.label(
                                    RichText::new(template.description)
                                        .size(10.5)
                                        .color(if selected {
                                            Color32::from_rgb(0xD7, 0xE3, 0xF7)
                                        } else {
                                            MUTED
                                        }),
                                );
                                if template.kind
                                    == crate::newproject::TemplateKind::EmptyActivity
                                {
                                    ui.label(
                                        RichText::new(TEMPLATE_NAME)
                                            .size(9.5)
                                            .color(if selected {
                                                Color32::from_rgb(0xD7, 0xE3, 0xF7)
                                            } else {
                                                MUTED
                                            }),
                                    );
                                }
                            });
                        let response = ui
                            .interact(
                                card.response.rect,
                                egui::Id::unique(("new-project-template", template.name)),
                                egui::Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if response.clicked() {
                            studio.new_project_template = template.kind;
                        }
                        ui.add_space(6.0);
                    }
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Every template generates a working project with the shared Gradle and manifest structure.",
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
                    let template_name = crate::newproject::templates()
                        .iter()
                        .find(|template| template.kind == studio.new_project_template)
                        .map(|template| template.name)
                        .unwrap_or(TEMPLATE_NAME);
                    ui.label(
                        RichText::new(template_name)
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

            ui.horizontal(|ui| {
                ui.label(RichText::new("Mask").size(11.0).color(MUTED));
                let response = ui.add_sized(
                    [(ui.available_width() - 12.0).max(120.0), 20.0],
                    egui::TextEdit::singleline(&mut studio.find_in_files.masks)
                        .id(ui.make_persistent_id("find-in-files-masks"))
                        .hint_text("*.kt,*.java  !build/**"),
                );
                if response.changed() {
                    query_changed = true;
                }
            });

            ui.horizontal(|ui| {
                ui.label(RichText::new("Replace").size(11.0).color(MUTED));
                let response = ui.add_sized(
                    [(ui.available_width() - 170.0).max(120.0), 20.0],
                    egui::TextEdit::singleline(&mut studio.find_in_files.replace_with)
                        .id(ui.make_persistent_id("find-in-files-replace"))
                        .hint_text("Replacement"),
                );
                if response.changed() {
                    studio.find_in_files.replace_preview.clear();
                }
                let can_preview = !studio.find_in_files.query.is_empty()
                    && !studio.find_in_files.searching
                    && !studio.find_in_files.results.is_empty();
                if ui
                    .add_enabled(
                        can_preview,
                        egui::Button::new(RichText::new("Preview").size(11.0)),
                    )
                    .on_hover_text("Show what Replace All would change")
                    .clicked()
                {
                    studio.preview_replace_in_files();
                }
                if ui
                    .add_enabled(
                        !studio.find_in_files.replace_preview.is_empty(),
                        egui::Button::new(RichText::new("Replace All").size(11.0)),
                    )
                    .on_hover_text("Write the previewed replacement to every file")
                    .clicked()
                {
                    match studio.apply_replace_in_files() {
                        Ok(count) => {
                            studio.banner = Some(Banner::Info(format!(
                                "Replaced {count} occurrence(s) across the project."
                            )))
                        }
                        Err(message) => {
                            studio.banner = Some(Banner::Error(format!(
                                "Replace finished with errors: {message}"
                            )))
                        }
                    }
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

            if !studio.find_in_files.replace_preview.is_empty() {
                let files = studio.find_in_files.replace_preview.len();
                let total: usize = studio
                    .find_in_files
                    .replace_preview
                    .iter()
                    .map(|entry| entry.occurrences)
                    .sum();
                ui.label(
                    RichText::new(format!(
                        "Preview: {total} replacement(s) in {files} file(s)"
                    ))
                    .size(11.0)
                    .color(ACCENT),
                );
                egui::ScrollArea::vertical()
                    .max_height(160.0)
                    .id_salt("replace-preview")
                    .show(ui, |ui| {
                        for entry in &studio.find_in_files.replace_preview {
                            ui.label(
                                RichText::new(&entry.relative)
                                    .size(11.0)
                                    .strong()
                                    .color(BRIGHT),
                            );
                            for line in entry.lines.iter().take(10) {
                                ui.label(
                                    RichText::new(format!("- {}", line.old))
                                        .monospace()
                                        .size(10.5)
                                        .color(ERROR),
                                );
                                ui.label(
                                    RichText::new(format!("+ {}", line.new))
                                        .monospace()
                                        .size(10.5)
                                        .color(RUN_GREEN),
                                );
                            }
                            if entry.lines.len() > 10 {
                                ui.label(
                                    RichText::new(format!(
                                        "… {} more changed line(s)",
                                        entry.lines.len() - 10
                                    ))
                                    .size(10.5)
                                    .color(MUTED),
                                );
                            }
                        }
                    });
            }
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
        if self.studio.is_running()
            || self.studio.sync.is_running()
            || self.studio.logcat_running()
        {
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }
        draw(ui, &mut self.studio);
    }
}
