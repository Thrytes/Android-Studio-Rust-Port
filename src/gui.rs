//! The Rust Studio window, laid out like Android Studio: compact toolbar with the
//! project menu, run configuration and Run; tool-window rail and Project pane on
//! the left; tabbed editor in the centre; collapsible Build at the bottom; slim
//! status bar with breadcrumbs and cursor position.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use eframe::egui;
use egui::{Color32, CornerRadius, FontId, Margin, RichText, Stroke};

use crate::history::Caret;
use crate::newproject::{Field, WizardStep, MIN_SDKS, TEMPLATE_NAME};
use crate::device_tools_panel::device_tools_dialog;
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
pub(crate) const MUTED: Color32 = Color32::from_rgb(0x8A, 0x8F, 0x94);
const GUTTER: Color32 = Color32::from_rgb(0x60, 0x64, 0x68);
const ACCENT: Color32 = Color32::from_rgb(0x58, 0x9D, 0xF6);
pub(crate) const RUN_GREEN: Color32 = Color32::from_rgb(0x39, 0x7D, 0x3C);
pub(crate) const ERROR: Color32 = Color32::from_rgb(0xF2, 0x7B, 0x72);
pub(crate) const WARNING: Color32 = Color32::from_rgb(0xE5, 0xC0, 0x7B);
const EDITOR_FONT: f32 = 13.0;

// Welcome screen palette, close to the supplied Android Studio screenshot.
const WELCOME_SIDE: Color32 = Color32::from_rgb(0x2B, 0x2D, 0x2E);
const WELCOME_MAIN: Color32 = Color32::from_rgb(0x3C, 0x3F, 0x41);
const WELCOME_SELECT: Color32 = Color32::from_rgb(0x4A, 0x6F, 0xB5);
const WELCOME_TILE: Color32 = Color32::from_rgb(0x4A, 0x6F, 0xB5);
const WELCOME_TILE_OFF: Color32 = Color32::from_rgb(0x45, 0x48, 0x4A);
const WELCOME_OFF_TEXT: Color32 = Color32::from_rgb(0x7A, 0x7E, 0x81);

pub fn apply_theme(ctx: &egui::Context) {
    apply_theme_mode(ctx, false);
}

/// Apply the reduce-motion setting to egui's transition time (RS-772).
pub fn apply_motion(ctx: &egui::Context, motion: &crate::reducemotion::Motion) {
    ctx.global_style_mut(|style| {
        style.animation_time = crate::reducemotion::animation_seconds(motion);
    });
}

/// Apply the high-contrast palette: colors collapse, shape cues remain.
pub fn apply_high_contrast(ctx: &egui::Context) {
    let palette = crate::highcontrast::parse("");
    let rgb = |(r, g, b): (u8, u8, u8)| Color32::from_rgb(r, g, b);
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = rgb(palette.background);
    visuals.window_fill = rgb(palette.background);
    visuals.extreme_bg_color = rgb(palette.background);
    visuals.faint_bg_color = Color32::from_gray(24);
    visuals.override_text_color = Some(rgb(palette.foreground));
    visuals.selection.bg_fill = rgb(palette.accent);
    visuals.selection.stroke = Stroke::new(2.0, rgb(palette.foreground));
    visuals.window_stroke = Stroke::new(2.0, rgb(palette.foreground));
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, rgb(palette.foreground));
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, rgb(palette.foreground));
    visuals.widgets.hovered.bg_stroke = Stroke::new(2.0, rgb(palette.accent));
    visuals.widgets.active.bg_stroke = Stroke::new(2.0, rgb(palette.accent));
    ctx.set_visuals(visuals);
}

/// Lines describing the high-contrast palette and its shape cues.
fn high_contrast_cues() -> Vec<String> {
    let palette = crate::highcontrast::parse("");
    let mut lines = vec![crate::highcontrast::summary(&palette)];
    for kind in ["selection", "focus", "error"] {
        let (_, cue) = crate::highcontrast::element(kind, &palette);
        lines.push(format!("{kind}: {cue}"));
    }
    lines
}

/// Apply the editor theme: `light` switches to egui's light visuals.
pub fn apply_theme_mode(ctx: &egui::Context, light: bool) {
    let mut visuals = if light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    if !light {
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
    }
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
    // One icon model for every file type; the GUI only adds colours.
    let icon = crate::fileicons::for_path(name);
    let color = match icon.badge {
        "K" => Color32::from_rgb(0xA9, 0x7B, 0xE0),
        "J" => Color32::from_rgb(0x6E, 0x9B, 0xD1),
        "X" => Color32::from_rgb(0xE0, 0x9A, 0x4A),
        "G" => Color32::from_rgb(0x7F, 0xB8, 0x6A),
        "M" => Color32::from_rgb(0xB0, 0xB0, 0xB0),
        "I" => Color32::from_rgb(0xD1, 0x7B, 0xA9),
        "A" | "B" => Color32::from_rgb(0xC9, 0xA2, 0x6B),
        "{}" | "P" | "T" | "Y" => Color32::from_rgb(0x8A, 0xB4, 0xB8),
        _ => MUTED,
    };
    (icon.badge, color)
}

pub fn draw(ui: &mut egui::Ui, studio: &mut Studio) {
    studio.poll_logcat();
    studio.poll_location_replay();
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
    change_signature_dialog(ui, studio);
    move_class_dialog(ui, studio);
    extract_method_dialog(ui, studio);
    style_preview_dialog(ui, studio);
    inline_var_dialog(ui, studio);
    introduce_var_dialog(ui, studio);
    safe_delete_dialog(ui, studio);
    generate_overrides_dialog(ui, studio);
    implement_members_dialog(ui, studio);
    getters_setters_dialog(ui, studio);
    auto_import_dialog(ui, studio);
    gradle_home_dialog(ui, studio);
    sensor_dialog(ui, studio);
    vehicle_dialog(ui, studio);
    dex_dialog(ui, studio);
    rerun_proof_dialog(ui, studio);
    artifacts_dialog(ui, studio);
    build_field_dialog(ui, studio);
    toolchain_dialog(ui, studio);
    extract_catalog_dialog(ui, studio);
    wrapper_upgrade_dialog(ui, studio);
    variant_matching_dialog(ui, studio);
    convention_plugins_dialog(ui, studio);
    manifest_placeholder_dialog(ui, studio);
    file_history_dialog(ui, studio);
    gradle_jdk_dialog(ui, studio);
    build_analyzer_dialog(ui, studio);
    deprecation_dialog(ui, studio);
    user_uninstall_dialog(ui, studio);
    source_roots_dialog(ui, studio);
    config_cache_dialog(ui, studio);
    overlay_provenance_dialog(ui, studio);
    composite_builds_dialog(ui, studio);
    build_type_dialog(ui, studio);
    agp_upgrade_dialog(ui, studio);
    add_dependency_dialog(ui, studio);
    verification_dialog(ui, studio);
    lockfile_dialog(ui, studio);
    cellular_dialog(ui, studio);
    task_output_dialog(ui, studio);
    maven_publish_dialog(ui, studio);
    render_failures_dialog(ui, studio);
    port_forward_dialog(ui, studio);
    compose_preview_dialog(ui, studio);
    abi_list_dialog(ui, studio);
    preview_run_dialog(ui, studio);
    signing_wizard_dialog(ui, studio);
    ui_check_dialog(ui, studio);
    package_version_dialog(ui, studio);
    recomposition_dialog(ui, studio);
    native_alloc_dialog(ui, studio);
    heap_dump_dialog(ui, studio);
    cpu_profile_dialog(ui, studio);
    method_trace_dialog(ui, studio);
    device_tools_dialog(ui, studio);
    r8_mapping_dialog(ui, studio);
    bundle_targeting_dialog(ui, studio);
    compose_animations_dialog(ui, studio);
    seam_lint_dialog(ui, studio);
    device_users_dialog(ui, studio);
    live_edit_dialog(ui, studio);
    bug_report_dialog(ui, studio);
    artifact_dialog(ui, studio);
    foreground_service_dialog(ui, studio);
    resource_browser_dialog(ui, studio);
    anim_vector_dialog(ui, studio);
    res_rename_dialog(ui, studio);
    manifest_inspector_dialog(ui, studio);
    merged_manifest_dialog(ui, studio);
    density_override_dialog(ui, studio);
    vector_asset_dialog(ui, studio);
    standby_bucket_dialog(ui, studio);
    translations_dialog(ui, studio);
    validation_grid_dialog(ui, studio);
    launcher_icon_dialog(ui, studio);
    res_create_dialog(ui, studio);
    extract_string_dialog(ui, studio);
    guidelines_dialog(ui, studio);
    widget_palette_dialog(ui, studio);
    ninepatch_dialog(ui, studio);
    constraint_editor_dialog(ui, studio);
    signature_popup(ui, studio);
    symbol_search_dialog(ui, studio);
    bookmarks_dialog(ui, studio);
    implementation_picker(ui, studio);
    definition_preview_dialog(ui, studio);
    goto_line_dialog(ui, studio);
    local_history_dialog(ui, studio);
    recent_locations_dialog(ui, studio);
    new_file_dialog(ui, studio);
    delete_file_dialog(ui, studio);
    new_module_dialog(ui, studio);
    surround_dialog(ui, studio);
    diff_dialog(ui, studio);
    revert_window(ui, studio);
    review_checks_dialog(ui, studio);
    class_search_dialog(ui, studio);
    markdown_preview_dialog(ui, studio);
    settings_dialog(ui, studio);
    clipboard_dialog(ui, studio);
    gradle_tasks_dialog(ui, studio);
    dependency_scope_dialog(ui, studio);
    dependencies_dialog(ui, studio);
    apk_analyzer_dialog(ui, studio);
    dex_inspector_dialog(ui, studio);
    device_manager_dialog(ui, studio);
    wireless_pairing_dialog(ui, studio);
    avd_wizard_dialog(ui, studio);
    ignore_rules_dialog(ui, studio);
    convert_dialog(ui, studio);
    theme_explorer_dialog(ui, studio);
    live_templates_dialog(ui, studio);
    blame_dialog(ui, studio);
    emoji_dialog(ui, studio);
    dircompare_dialog(ui, studio);
    coverage_dialog(ui, studio);
    patch_create_window(ui, studio);
    line_filter_dialog(ui, studio);
    hex_view_dialog(ui, studio);
    sync_scroll_dialog(ui, studio);
    json_path_dialog(ui, studio);
    color_picker_dialog(ui, studio);
    command_palette_dialog(ui, studio);
    pending_dialog(ui, studio);
    save_conflict_dialog(ui, studio);
    close_others_dialog(ui, studio);
    goto_file_dialog(ui, studio);
    file_structure_dialog(ui, studio);
    type_hierarchy_dialog(ui, studio);
    call_hierarchy_dialog(ui, studio);
    project_intelligence_dialog(ui, studio);
    change_impact_dialog(ui, studio);
    debugger_window(ui, studio);
    recent_files_dialog(ui, studio);
    find_in_files_dialog(ui, studio);
    new_project_dialog(ui, studio);
    shrink_report_dialog(ui, studio);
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
        if let Err(message) = studio.complete_at_caret() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    // Linked editing of a live template owns Tab, Shift+Tab and Escape.
    if studio.live_template.is_some() {
        let backward = ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab));
        let forward =
            !backward && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab));
        if backward || forward {
            studio.live_template_tab(backward);
        } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            studio.finish_live_template();
        }
    }
    // Shift+Enter in the editor opens an indented blank line above.
    if let Some(path) = studio.doc().map(|d| d.path.clone()) {
        let editor_id = egui::Id::unique(("code-editor", &path));
        if ctx.memory(|m| m.has_focus(editor_id))
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::Enter))
        {
            studio.insert_line_above();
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
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F6)) {
        studio.open_change_signature();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F6)) {
        studio.open_move_class();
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
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::R)) {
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
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::S,
        )
    }) {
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
    // Reverse the selected lines, or the whole document without a selection.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::R,
        )
    }) {
        studio.reverse_lines();
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::T,
        )
    }) {
        studio.open_surround();
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::O,
        )
    }) {
        studio.optimize_imports_active();
    }
    // Rearrange Code: regroup class members by the configured order.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::R,
        )
    }) {
        studio.rearrange_code();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::O)) {
        studio.open_generate_overrides();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::I)) {
        studio.open_implement_members();
    }
    // Resource overlay provenance: competing versions and the winner.
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::O)) {
        studio.overlay_open = true;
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
    // Expand the postfix template at the caret (`value.if` -> `if (value) { }`).
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::P,
        )
    }) {
        studio.expand_postfix_template();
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
        studio.goto_implementation_at_caret();
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::B,
        )
    }) {
        studio.open_blame();
    }
    // Create a style from the selected view's attributes (RS-527).
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::G)) {
        studio.style_open = true;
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
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::M,
        )
    }) {
        studio.open_extract_method();
    }
    // Editor macro: Alt+M records, Alt+Shift+M replays on the active file.
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::M)) {
        let on = studio.toggle_macro_recording();
        studio.banner = Some(Banner::Info(if on {
            "Macro recording started.".to_string()
        } else {
            format!("Macro recorded: {}", studio.macro_summary())
        }));
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::ALT.plus(egui::Modifiers::SHIFT),
            egui::Key::M,
        )
    }) {
        let actions = studio.replay_macro();
        studio.banner = Some(Banner::Info(if actions == 0 {
            "No macro to replay.".to_string()
        } else {
            format!("Replayed {actions} macro action(s).")
        }));
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::N,
        )
    }) {
        studio.open_inline_var();
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::V,
        )
    }) {
        studio.open_introduce_var();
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
            egui::Key::A,
        )
    }) {
        studio.command_palette_open = true;
        studio.command_palette_focus = true;
        studio.command_palette_query.clear();
        studio.refresh_search_index();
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
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::Insert)) {
        studio.open_new_file();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::Delete)) {
        // Android Studio binds Alt+Delete to Safe Delete of the symbol.
        if let Err(message) = studio.safe_delete_at_caret() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    // View binding: jump from a binding field to its XML view (RS-524).
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::B)) {
        if let Err(message) = studio.goto_binding_view() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    // View binding: jump from a binding field to its XML view (RS-524).
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::B)) {
        if let Err(message) = studio.goto_binding_view() {
            studio.banner = Some(Banner::Error(message));
        }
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
    // Quick Definition.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::I,
        )
    }) {
        studio.quick_definition_at_caret();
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
    // Select the caret's whole logical line, soft-wrapped or not.
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::L)) {
        studio.select_current_line();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::G)) {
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
    // Type Hierarchy for the type at the caret (Ctrl+H).
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::H)) {
        studio.open_type_hierarchy();
    }
    // Theme inheritance explorer for the active preview theme.
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::H)) {
        studio.theme_explorer_open = true;
    }
    // Call Hierarchy for the function at the caret (Ctrl+Alt+C).
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::C,
        )
    }) {
        studio.open_call_hierarchy();
    }
    // Project Intelligence (Ctrl+Alt+P).
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::P,
        )
    }) {
        studio.open_project_intelligence();
    }
    // Change Impact for the symbol at the caret (Ctrl+Alt+I).
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::I,
        )
    }) {
        studio.open_change_impact();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::D)) {
        studio.duplicate_line();
    }
    // Join Lines (Ctrl+Shift+J), the Android Studio binding.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::J,
        )
    }) {
        studio.join_lines();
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

    // Layout validation grid: the active layout on every screen configuration.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::V,
        )
    }) {
        let report = studio.layout_validation_summary();
        studio.validation_open = true;
        studio.validation_report = report;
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
    // Resource shrinker report: explain why a resource survived (RS-525).
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::S)) {
        studio.shrink_open = true;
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
    // Move the whole statement, not just the line (Ctrl+Shift+Up/Down).
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::ArrowUp,
        )
    }) {
        studio.move_statement_up();
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::ArrowDown,
        )
    }) {
        studio.move_statement_down();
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
    // Android Studio bindings: Ctrl+W extends the selection (Ctrl+F4 closes
    // the tab), Ctrl+Shift+W shrinks it.
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F4)) {
        studio.request_close_tab(studio.active_tab);
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::W)) {
        studio.extend_selection();
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::W,
        )
    }) {
        studio.shrink_selection();
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::T,
        )
    }) {
        if let Err(message) = studio.reopen_closed_tab() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::Backspace,
        )
    }) {
        studio.go_to_last_edit();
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
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F9)) {
        if let Err(message) = studio.run_active() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::F9,
        )
    }) {
        if let Err(message) = studio.rebuild_active() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F2)) {
        studio.cancel_run();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F11)) {
        studio.toggle_bookmark();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F11)) {
        studio.open_bookmarks();
    }
    // Workbench zoom: menus and tool panels scale, while the editor font is
    // divided back out so it stays at its configured size (RS-771).
    // Ctrl+Alt+0 returns to the configured size after zooming.
    if ctx.input_mut(|i| {
        i.consume_key(egui::Modifiers::COMMAND, egui::Key::Plus)
            || i.consume_key(egui::Modifiers::COMMAND, egui::Key::Equals)
    }) {
        ctx.set_zoom_factor(crate::zoomfit::step(ctx.zoom_factor(), 0.1));
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Minus)) {
        ctx.set_zoom_factor(crate::zoomfit::step(ctx.zoom_factor(), -0.1));
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
            egui::Key::Num0,
        )
    }) {
        ctx.set_zoom_factor(crate::zoomfit::UI_ZOOM_RESET);
    }
    // Ctrl+M jumps to the matching bracket.
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::M)) {
        studio.jump_to_matching_bracket();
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
    // Animated vector timeline preview (RS-530).
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::A)) {
        studio.anim_open = true;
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
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::J,
        )
    }) {
        studio.json_path_open = true;
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::K,
        )
    }) {
        studio.color_picker_open = true;
    }
    // Nine-patch regions: markers, patch map and corner preservation.
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::N)) {
        studio.ninepatch_open = true;
    }
    // ConstraintLayout anchor editor for the selected view.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::Q,
        )
    }) {
        studio.open_constraint_editor();
    }
    // Nine-patch seam lint: uneven stretch regions in marker text (RS-532).
    if ctx.input_mut(|i| {
        i.consume_key(egui::Modifiers::ALT.plus(egui::Modifiers::SHIFT), egui::Key::P)
    }) {
        studio.seam_open = true;
    }
    // RS-392: Copy Reference. Ctrl+Alt+Shift+C is already consumed by the
    // Convert dialog above, so this action uses Ctrl+Alt+Shift+R; otherwise
    // it could never run.
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::R,
        )
    }) {
        if let Some(doc) = studio.doc() {
            let symbol = qualified_symbol_at(&doc.text, doc.caret);
            if !symbol.is_empty() {
                ctx.copy_text(symbol);
            }
        }
    }
    // Insert toggles overwrite mode; typed text then replaces existing text.
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Insert)) {
        studio.toggle_overwrite_mode();
    }
    if studio.overwrite_mode {
        let editor_id = studio.doc().map(|d| egui::Id::unique(("code-editor", &d.path)));
        if editor_id.map(|id| ctx.memory(|m| m.has_focus(id))).unwrap_or(false) {
            let typed: Vec<String> = ctx.input_mut(|i| {
                let mut typed = Vec::new();
                i.events.retain(|event| match event {
                    egui::Event::Text(text) => {
                        typed.push(text.clone());
                        false
                    }
                    _ => true,
                });
                typed
            });
            for text in typed {
                studio.type_overwrite(&text);
            }
        }
    }
    // Insert toggles overwrite mode; typed text then replaces existing text.
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Insert)) {
        studio.toggle_overwrite_mode();
    }
    if studio.overwrite_mode {
        let editor_id = studio.doc().map(|d| egui::Id::unique(("code-editor", &d.path)));
        if editor_id.map(|id| ctx.memory(|m| m.has_focus(id))).unwrap_or(false) {
            let typed: Vec<String> = ctx.input_mut(|i| {
                let mut typed = Vec::new();
                i.events.retain(|event| match event {
                    egui::Event::Text(text) => {
                        typed.push(text.clone());
                        false
                    }
                    _ => true,
                });
                typed
            });
            for text in typed {
                studio.type_overwrite(&text);
            }
        }
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::T,
        )
    }) {
        if let Some(path) = studio.doc().map(|doc| doc.path.clone()) {
            let files: Vec<String> = studio
                .tree
                .iter()
                .filter(|node| !node.is_dir)
                .map(|node| node.path.display().to_string())
                .collect();
            match related_class(&path.display().to_string(), &files) {
                Some(target) => studio.open_at_line(std::path::Path::new(&target), 1),
                None => {
                    studio.banner = Some(Banner::Info(
                        "No related test or production class.".to_string(),
                    ))
                }
            }
        }
    }
    if ctx.input_mut(|i| {
        i.consume_key(
            egui::Modifiers::COMMAND
                .plus(egui::Modifiers::ALT)
                .plus(egui::Modifiers::SHIFT),
            egui::Key::Z,
        )
    }) {        let active_id = egui::Id::unique("distraction-free-active");
        let saved_id = egui::Id::unique("distraction-free-saved");
        let active = ctx.data(|data| data.get_temp::<bool>(active_id)).unwrap_or(false);
        let saved: (bool, bool, bool, Option<egui::Id>) = ctx
            .data(|data| data.get_temp(saved_id))
            .unwrap_or((true, true, true, None));
        if active {
            // Returning: bring back the previous arrangement and focus.
            (studio.show_project, studio.show_build, studio.show_structure) =
                distraction_layout(true, (saved.0, saved.1, saved.2));
            if let Some(id) = saved.3 {
                ctx.memory_mut(|memory| memory.request_focus(id));
            }
        } else {
            // Entering: remember the arrangement, then leave only the editor.
            let focus = ctx.memory(|memory| memory.focused());
            ctx.data_mut(|data| {
                data.insert_temp(
                    saved_id,
                    (
                        studio.show_project,
                        studio.show_build,
                        studio.show_structure,
                        focus,
                    ),
                )
            });
            studio.show_project = false;
            studio.show_build = false;
            studio.show_structure = false;
            if let Some(doc) = studio.doc() {
                let id = egui::Id::unique(("code-editor", &doc.path));
                ctx.memory_mut(|memory| memory.request_focus(id));
            }
        }
        ctx.data_mut(|data| data.insert_temp(active_id, !active));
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
        studio.new_module_open = false;
        studio.surround_open = false;
        studio.diff_view = None;
        studio.class_search_open = false;
        studio.markdown_preview_open = false;
        studio.blame_open = false;
        studio.emojis_open = false;
        studio.coverage_open = false;
        studio.settings_open = false;
        studio.line_filter_open = false;
        studio.json_path_open = false;
        studio.color_picker_open = false;
        studio.command_palette_open = false;
        studio.clipboard_open = false;
        studio.gradle_tasks_open = false;
        studio.apk_analyzer_open = false;
        studio.wireless_open = false;
        studio.avd_wizard_open = false;
        // RS-779: dismissing a popup returns focus to the editor with the
        // selection it had, so typing resumes exactly where it left off.
        let selection = studio
            .doc()
            .map(|doc| (doc.path.clone(), doc.caret, doc.anchor));
        if let Some((path, primary, secondary)) = selection {
            let id = egui::Id::unique(("code-editor", &path));
            ctx.memory_mut(|memory| memory.request_focus(id));
            let mut state =
                egui::text_edit::TextEditState::load(&ctx, id).unwrap_or_default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange {
                primary: egui::text::CCursor::new(primary),
                secondary: egui::text::CCursor::new(secondary),
                h_pos: None,
            }));
            state.store(&ctx, id);
            if let Some(doc) = studio.doc_mut() {
                doc.set_caret(primary, secondary);
            }
        }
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

                // RS-777: Alt+letter invokes the command carrying that
                // access key; the action dialogs restore editor focus.
                if let Some(key) = alt_mnemonic(ui.ctx()) {
                    match key {
                        'f' => {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                studio.pending = None;
                                studio.request_project(&dir);
                            }
                        }
                        'g' => studio.open_goto_file(),
                        'n' => studio.open_new_module(),
                        'r' => studio.open_recent_files(),
                        'd' => studio.refresh_devices(),
                        's' => {
                            if studio.project.is_some() && !studio.sync.is_running() {
                                studio.start_sync();
                            }
                        }
                        'b' => studio.toggle_build(),
                        'u' => {
                            if let Err(message) = studio.run_active() {
                                studio.banner = Some(Banner::Error(message));
                            }
                        }
                        _ => {}
                    }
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
                    if ui.button("Open Project in Another Window…").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            let app_data = std::env::var_os("APPDATA")
                                .map(PathBuf::from)
                                .unwrap_or_else(|| std::env::temp_dir());
                            let workspace = crate::multiwindow::settings_file(&app_data, &dir);
                            if let Ok(exe) = std::env::current_exe() {
                                let _ = std::process::Command::new(exe)
                                    .args(crate::multiwindow::spawn_args(&dir))
                                    .env(crate::multiwindow::WORKSPACE_ENV, workspace)
                                    .spawn();
                            }
                        }
                        ui.close();
                    }
                    if ui.button("Open Project in Another Window…").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            let app_data = std::env::var_os("APPDATA")
                                .map(PathBuf::from)
                                .unwrap_or_else(|| std::env::temp_dir());
                            let workspace = crate::multiwindow::settings_file(&app_data, &dir);
                            if let Ok(exe) = std::env::current_exe() {
                                let _ = std::process::Command::new(exe)
                                    .args(crate::multiwindow::spawn_args(&dir))
                                    .env(crate::multiwindow::WORKSPACE_ENV, workspace)
                                    .spawn();
                            }
                        }
                        ui.close();
                    }
                    if ui.button("Open Project in Another Window…").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            let app_data = std::env::var_os("APPDATA")
                                .map(PathBuf::from)
                                .unwrap_or_else(|| std::env::temp_dir());
                            let workspace = crate::multiwindow::settings_file(&app_data, &dir);
                            if let Ok(exe) = std::env::current_exe() {
                                let _ = std::process::Command::new(exe)
                                    .args(crate::multiwindow::spawn_args(&dir))
                                    .env(crate::multiwindow::WORKSPACE_ENV, workspace)
                                    .spawn();
                            }
                        }
                        ui.close();
                    }
                    if ui.button("Open Project in Another Window…").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            let (args, workspace) = second_window_command(&dir);
                            match std::env::current_exe() {
                                Ok(executable) => {
                                    let mut command = std::process::Command::new(executable);
                                    command
                                        .args(args)
                                        .env(crate::multiwindow::WORKSPACE_ENV, workspace);
                                    // The child is a GUI binary; never flash a console.
                                    crate::processext::hide_window(&mut command);
                                    match command.spawn() {
                                        Ok(_) => {
                                            studio.banner = Some(Banner::Info(format!(
                                                "Opened {} in another window.",
                                                dir.display()
                                            )))
                                        }
                                        Err(error) => {
                                            studio.banner = Some(Banner::Error(format!(
                                                "Could not open another window: {error}"
                                            )))
                                        }
                                    }
                                }
                                Err(error) => {
                                    studio.banner = Some(Banner::Error(format!(
                                        "Could not locate the application: {error}"
                                    )))
                                }
                            }
                        }
                        ui.close();
                    }
                    if ui.button("Go to File…").clicked() {
                        studio.open_goto_file();
                        ui.close();
                    }
                    if ui.button("New Module…").clicked() {
                        studio.open_new_module();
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
                menu.response.on_hover_text(if full_path.is_empty() {
                    "Alt+F".to_string()
                } else {
                    format!("{full_path}\nAlt+F")
                });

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
                        "Ask Gradle for this project's modules and runnable variants (Alt+S)",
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
                                studio.select_config(index);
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
                    if ui.button("Packages…").clicked() {
                        studio.open_package_list();
                        ui.close();
                    }
                    if ui.button("Connect Phone…").clicked() {
                        studio.open_wireless_pairing();
                        ui.close();
                    }
                    if ui.button("Standby bucket…").clicked() {
                        studio.open_standby_bucket();
                        ui.close();
                    }
                    if ui.button("Refresh devices").clicked() {
                        studio.refresh_devices();
                    }
                    if ui.button("Bug reportΓÇª").clicked() {
                        studio.open_bug_report();
                        ui.close();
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
                    .on_hover_text("Shift+F10 or Alt+U — build and launch the selected configuration");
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
                        .on_hover_text("Show or hide the Build tool window (Alt+B)")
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
    let mut copy_path: Option<PathBuf> = None;
    let mut copy_content_path: Option<PathBuf> = None;
    let mut terminal_dir: Option<PathBuf> = None;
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
            let sources_only_id = ui.make_persistent_id("project-sources-only");
            let mut sources_only: bool = ui
                .ctx()
                .data(|data| data.get_temp(sources_only_id))
                .unwrap_or(false);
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
                        ui.checkbox(&mut sources_only, RichText::new("Sources").size(10.0))
                            .on_hover_text("Hide compiled outputs, keep source files");
                        ui.menu_button(RichText::new("Sets").size(10.0), |ui| {
                            working_sets_menu(ui, studio);
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if named_close_button(ui, "Hide Project").clicked() {
                                studio.show_project = false;
                            }
                        });
                    });
                });
            ui.ctx()
                .data_mut(|data| data.insert_temp(sources_only_id, sources_only));
            ui.separator();
            // RS-397: speed search activates on demand; typing a name reveals
            // and opens the first matching file.
            let speed_id = ui.make_persistent_id("project-speed-search");
            let speed_seen_id = ui.make_persistent_id("project-speed-search-seen");
            let speed_active_id = ui.make_persistent_id("project-speed-search-active");
            let speed_field_id = ui.make_persistent_id("project-speed-search-field");
            let speed_index_id = ui.make_persistent_id("project-speed-search-index");
            let speed_focus_id = ui.make_persistent_id("project-speed-search-focus");
            let mut speed_active: bool = ui
                .ctx()
                .data(|data| data.get_temp(speed_active_id))
                .unwrap_or(false);
            let mut speed_focus: bool = ui
                .ctx()
                .data(|data| data.get_temp(speed_focus_id))
                .unwrap_or(false);
            let mut speed: String =
                ui.ctx().data(|data| data.get_temp(speed_id)).unwrap_or_default();
            let speed_seen: String = ui
                .ctx()
                .data(|data| data.get_temp(speed_seen_id))
                .unwrap_or_default();
            let mut speed_index: usize = ui
                .ctx()
                .data(|data| data.get_temp(speed_index_id))
                .unwrap_or(0);
            // RS-409: arrow keys move the tree selection and the editor follows.
            // Handled before the field renders so the TextEdit does not consume
            // them for caret movement.
            let field_focused =
                ui.ctx().memory(|memory| memory.has_focus(speed_field_id));
            if speed_active && field_focused {
                let matches_list: Vec<PathBuf> = studio
                    .tree
                    .iter()
                    .filter(|node| !node.is_dir && speed_search_matches(&node.name, &speed))
                    .map(|node| node.path.clone())
                    .collect();
                if !matches_list.is_empty() {
                    let mut moved = false;
                    if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
                        speed_index = (speed_index + 1) % matches_list.len();
                        moved = true;
                    } else if ui
                        .input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp))
                    {
                        speed_index = (speed_index + matches_list.len() - 1) % matches_list.len();
                        moved = true;
                    }
                    if moved {
                        studio.request_file(&matches_list[speed_index]);
                        // Keep the keyboard in the tree: the editor must not
                        // steal focus after the file opens.
                        studio.restore_editor = None;
                        ui.ctx()
                            .memory_mut(|memory| memory.request_focus(speed_field_id));
                    }
                }
            }
            ui.horizontal(|ui| {
                if ui.small_button("Find file").clicked() {
                    speed_active = true;
                    // The field is added later this frame; focus it there.
                    speed_focus = true;
                }
                if speed_active {
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut speed)
                            .id(speed_field_id)
                            .hint_text("file name")
                            .desired_width(170.0),
                    );
                    if speed_focus {
                        field.request_focus();
                        speed_focus = false;
                    }
                    field.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::accesskit::Role::TextInput,
                            true,
                            "Speed search",
                        )
                    });
                    if named_close_button(ui, "Close speed search").clicked() {
                        speed_active = false;
                        speed.clear();
                    }
                }
            });
            if speed_active && speed != speed_seen {
                speed_index = 0;
                if !speed.trim().is_empty() {
                    if let Some(path) = studio
                        .tree
                        .iter()
                        .filter(|node| !node.is_dir)
                        .find(|node| speed_search_matches(&node.name, &speed))
                        .map(|node| node.path.clone())
                    {
                        studio.request_file(&path);
                    }
                }
                ui.ctx()
                    .data_mut(|data| data.insert_temp(speed_seen_id, speed.clone()));
            }
            ui.ctx().data_mut(|data| {
                data.insert_temp(speed_id, speed.clone());
                data.insert_temp(speed_active_id, speed_active);
                data.insert_temp(speed_index_id, speed_index);
                data.insert_temp(speed_focus_id, speed_focus);
            });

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

                    // RS-408: when the open file changes, unfold its folders
                    // and scroll its row into view once.
                    let active_path = studio.doc().map(|doc| doc.path.clone());
                    let revealed_id = ui.make_persistent_id("revealed-project-file");
                    let last_revealed: Option<PathBuf> = ui
                        .ctx()
                        .data(|data| data.get_temp::<Option<PathBuf>>(revealed_id))
                        .flatten();
                    let reveal = active_path.is_some() && last_revealed != active_path;
                    if reveal {
                        if let Some(path) = &active_path {
                            reveal_ancestors(&mut studio.collapsed, path);
                        }
                        ui.ctx()
                            .data_mut(|data| data.insert_temp(revealed_id, active_path.clone()));
                    }

                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (path, name, depth, is_dir, flag, opened) in nodes {
                        if !is_dir && sources_only && is_compiled_file(&name) {
                            continue;
                        }
                        ui.horizontal(|ui| {
                            ui.add_space(4.0 + depth as f32 * 12.0);
                            if is_dir {
                                let arrow = if flag { ">" } else { "v" };
                                let response =
                                    ui.selectable_label(false, format!("{arrow} {name}"));
                                if response.clicked() {
                                    if flag {
                                        studio.collapsed.remove(&path);
                                    } else {
                                        studio.collapsed.insert(path.clone());
                                    }
                                }
                                // RS-419: keyboard expand is one level only, so a
                                // collapsed grandchild stays collapsed.
                                if response.has_focus() {
                                    if ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                                        studio.set_tree_expanded(&path, true);
                                    } else if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                                        studio.set_tree_expanded(&path, false);
                                    }
                                }
                                // RS-419: keyboard expand is one level only, so a
                                // collapsed grandchild stays collapsed.
                                if response.has_focus() {
                                    if ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                                        studio.set_tree_expanded(&path, true);
                                    } else if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                                        studio.set_tree_expanded(&path, false);
                                    }
                                }
                                response.context_menu(|ui| {
                                    if ui.button("Open in Terminal").clicked() {
                                        terminal_dir = Some(path.clone());
                                        ui.close();
                                    }
                                    if ui.button("Copy path").clicked() {
                                        copy_path = Some(path.clone());
                                        ui.close();
                                    }
                                    if ui.button("Copy path from content root").clicked() {
                                        copy_content_path = Some(path.clone());
                                        ui.close();
                                    }
                                });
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
                                if reveal && active_path.as_deref() == Some(path.as_path()) {
                                    response.scroll_to_me(Some(egui::Align::Center));
                                }
                                if response.clicked() {
                                    studio.request_file(&path);
                                }
                                response.context_menu(|ui| {
                                    if ui.button("Copy path").clicked() {
                                        copy_path = Some(path.clone());
                                        ui.close();
                                    }
                                    if ui.button("Copy path from content root").clicked() {
                                        copy_content_path = Some(path.clone());
                                        ui.close();
                                    }
                                });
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
    if let Some(path) = copy_path {
        ui.ctx().copy_text(project_relative_path(
            studio.project.as_deref(),
            &path,
        ));
    }
    if let Some(path) = copy_content_path {
        ui.ctx()
            .copy_text(studio.copy_path_from_content_root(&path));
    }
    // RS-418: a terminal scoped to the selected folder, not just the root.
    if let Some(dir) = terminal_dir {
        let (program, args) = terminal_command();
        let mut command = std::process::Command::new(program);
        command.args(args);
        match crate::terminal::Terminal::start(command, &dir) {
            Ok(terminal) => {
                studio.terminal = Some(terminal);
                studio.terminal_focus = true;
                studio.show_build = true;
                studio.build_tab = crate::studio::BuildTab::Terminal;
            }
            Err(message) => studio.banner = Some(Banner::Error(message)),
        }
    }
}

/// "Sets" menu for the project pane (RS-403).
///
/// A working set is a named view over unrelated project entries. Choosing one
/// unfolds its entries in the tree; the open file's folder can be saved as a
/// new set, and a set can be deleted. The menu only stages actions and applies
/// them after the iteration, so the store is never borrowed twice.
fn working_sets_menu(ui: &mut egui::Ui, studio: &mut Studio) {
    let mut reveal: Option<Vec<String>> = None;
    let mut remove: Option<String> = None;
    for set in studio.working_sets.sets() {
        ui.horizontal(|ui| {
            if ui
                .button(set.name.as_str())
                .on_hover_text(set.entries.join("\n"))
                .clicked()
            {
                reveal = Some(set.entries.clone());
            }
            if ui
                .small_button("x")
                .on_hover_text("Delete working set")
                .clicked()
            {
                remove = Some(set.name.clone());
            }
        });
    }
    if studio.working_sets.sets().is_empty() {
        ui.label(RichText::new("No working sets yet").color(MUTED).size(10.0));
    }
    for error in studio.working_sets.errors() {
        ui.label(RichText::new(error).color(MUTED).size(10.0));
    }
    ui.separator();
    let open_folder = studio
        .doc()
        .and_then(|doc| doc.path.parent().map(|parent| parent.to_path_buf()))
        .and_then(|parent| {
            let project = studio.project.as_ref()?;
            parent
                .strip_prefix(project)
                .ok()
                .map(|relative| relative.display().to_string())
        });
    match open_folder {
        Some(folder) => {
            if ui
                .button(format!("Save \"{folder}\" as a set"))
                .on_hover_text("Add the open file's folder to the working sets")
                .clicked()
            {
                let name = folder
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or("set")
                    .to_string();
                let _ = studio.create_working_set(&name, &[folder.as_str()]);
            }
        }
        None => {
            ui.label(
                RichText::new("Open a file to save its folder")
                    .color(MUTED)
                    .size(10.0),
            );
        }
    }
    if let Some(entries) = reveal {
        if let Some(project) = studio.project.clone() {
            for entry in entries {
                let path = project.join(entry.replace('/', std::path::MAIN_SEPARATOR_STR));
                reveal_ancestors(&mut studio.collapsed, &path);
            }
        }
    }
    if let Some(name) = remove {
        let _ = studio.remove_working_set(&name);
    }
}

/// Drop the collapsed ancestors of `path` so its tree row becomes visible.
fn reveal_ancestors(
    collapsed: &mut std::collections::HashSet<PathBuf>,
    path: &std::path::Path,
) {
    collapsed.retain(|dir| !path.starts_with(dir));
}

/// Project-relative path for the clipboard, or the absolute one outside it.
fn project_relative_path(
    project: Option<&std::path::Path>,
    path: &std::path::Path,
) -> String {
    project
        .map(|project| crate::pathactions::relative_display(project, path))
        .unwrap_or_else(|| path.display().to_string())
}

/// Whether a file name is a compiled output rather than source.
fn is_compiled_file(name: &str) -> bool {
    const COMPILED: [&str; 12] = [
        "class",
        "jar",
        "dex",
        "apk",
        "aab",
        "so",
        "dll",
        "exe",
        "o",
        "a",
        "pyc",
        "kotlin_module",
    ];
    name.rsplit_once('.')
        .map(|(_, extension)| {
            COMPILED
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
        .unwrap_or(false)
}

/// Whether a project-tree row matches the speed-search query.
fn speed_search_matches(name: &str, query: &str) -> bool {
    let query = query.trim();
    query.is_empty() || name.to_lowercase().contains(&query.to_lowercase())
}

/// Shell command for an integrated terminal on this platform.
fn terminal_command() -> (String, Vec<String>) {
    if cfg!(windows) {
        ("cmd.exe".to_string(), vec!["/Q".to_string()])
    } else {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "sh".to_string());
        (shell, Vec::new())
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
                    if named_close_button(ui, "Hide Structure").clicked() {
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
                                studio.build_tab == BuildTab::TestResults,
                                RichText::new("Tests").size(11.5),
                            )
                            .on_hover_text("JUnit test reports")
                            .clicked()
                        {
                            studio.build_tab = BuildTab::TestResults;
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
                                    let elapsed = run
                                        .started
                                        .map(|at| at.elapsed().as_secs() as u32)
                                        .unwrap_or(0);
                                    (
                                        format!(
                                            "Running {} ({})",
                                            run.task,
                                            crate::durationfmt::clock(elapsed)
                                        ),
                                        ACCENT,
                                    )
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
                                RunPhase::Cancelled => ("Run cancelled".to_string(), MUTED),
                            },
                        };
                        ui.label(RichText::new(status).size(11.0).color(color));
                        if ui
                            .small_button("Sign")
                            .on_hover_text("Signed release artifact")
                            .clicked()
                        {
                            studio.open_signing_wizard();
                        }

                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if named_close_button(ui, "Hide Build panel").clicked() {
                                    studio.show_build = false;
                                }
                                if ui
                                    .small_button("New type")
                                    .on_hover_text("Create a build type")
                                    .clicked()
                                {
                                    studio.open_build_type();
                                }
                                ui.checkbox(
                                    &mut studio.autoscroll,
                                    RichText::new("Follow").size(10.5),
                                );
                                if ui
                                    .small_button("Placeholders")
                                    .on_hover_text("Manifest placeholders")
                                    .clicked()
                                {
                                    studio.open_manifest_placeholders();
                                }
                                if ui
                                    .small_button("Gradle")
                                    .on_hover_text("Task list")
                                    .clicked()
                                {
                                    studio.open_gradle_tasks();
                                }
                                if ui
                                    .small_button("Publish")
                                    .on_hover_text("Maven publication")
                                    .clicked()
                                {
                                    studio.open_maven_publish();
                                }
                                if ui
                                    .small_button("Deps")
                                    .on_hover_text("Dependency list")
                                    .clicked()
                                {
                                    studio.open_dependencies();
                                }
                                if ui
                                    .small_button("Locks")
                                    .on_hover_text("Dependency locking")
                                    .clicked()
                                {
                                    studio.open_lockfile_dialog();
                                }
                                if ui
                                    .small_button("Cellular")
                                    .on_hover_text("Simulate the cellular radio state")
                                    .clicked()
                                {
                                    studio.open_cellular_dialog();
                                }
                                if ui
                                    .small_button("Verify")
                                    .on_hover_text("Dependency verification metadata")
                                    .clicked()
                                {
                                    studio.open_verification_dialog();
                                }
                                if ui
                                    .small_button("Plugins")
                                    .on_hover_text("Convention plugin implementations")
                                    .clicked()
                                {
                                    studio.convention_plugins_open = true;
                                }
                                if ui
                                    .small_button("Variants")
                                    .on_hover_text("Variant matching diagnostics")
                                    .clicked()
                                {
                                    studio.open_variant_matching();
                                }
                                if ui
                                    .small_button("Wrapper")
                                    .on_hover_text("Upgrade the Gradle wrapper")
                                    .clicked()
                                {
                                    studio.open_wrapper_upgrade();
                                }
                                if ui
                                    .small_button("Catalog")
                                    .on_hover_text("Extract this line into libs.versions.toml")
                                    .clicked()
                                {
                                    studio.open_extract_catalog();
                                }
                                if ui
                                    .small_button("Toolchain")
                                    .on_hover_text("Compiler JDK chosen per task")
                                    .clicked()
                                {
                                    studio.open_toolchain_dialog();
                                }
                                if ui
                                    .small_button("BuildConfig")
                                    .on_hover_text("Add a typed BuildConfig field")
                                    .clicked()
                                {
                                    studio.open_build_field_dialog();
                                }
                                if ui
                                    .small_button("Artifacts")
                                    .on_hover_text("Outgoing artifacts of a module")
                                    .clicked()
                                {
                                    studio.open_artifacts_dialog();
                                }
                                if ui
                                    .small_button("Rerun")
                                    .on_hover_text("Prove a forced rerun re-executed a task")
                                    .clicked()
                                {
                                    studio.open_rerun_dialog();
                                }
                                if ui
                                    .small_button("DEX")
                                    .on_hover_text("Method counts and the 64K limit")
                                    .clicked()
                                {
                                    studio.open_dex_dialog();
                                }
                                if ui
                                    .small_button("Vehicle")
                                    .on_hover_text("Simulate a vehicle property")
                                    .clicked()
                                {
                                    studio.open_vehicle_dialog();
                                }
                                if ui
                                    .small_button("Sensor")
                                    .on_hover_text("Tilt the virtual device")
                                    .clicked()
                                {
                                    studio.open_sensor_dialog();
                                }
                                if ui.small_button("Clear").clicked() {
                                    if studio.build_tab == BuildTab::Logcat {
                                        studio.logcat_log.clear();
                                        studio.logcat_error = None;
                                    } else if let Some(run) = studio.run.as_mut() {
                                        run.log.clear();
                                    }
                                }
                                if ui
                                    .small_button("Cache")
                                    .on_hover_text("Configuration-cache report")
                                    .clicked()
                                {
                                    studio.open_config_cache_report();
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
            if studio.build_tab == BuildTab::RunningDevices {
                running_devices_view(ui, studio);
                return;
            }
            if studio.build_tab == BuildTab::Preview {
                layout_preview_view(ui, studio);
                return;
            }
            if studio.build_tab == BuildTab::TestResults {
                test_results_view(ui, studio);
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
                    let selection_id = ui.make_persistent_id("build-output-selection");
                    let mut selection: std::collections::BTreeSet<usize> =
                        ui.ctx().data(|data| data.get_temp(selection_id)).unwrap_or_default();
                    // Rows removed by Clear or by the log cap cannot stay selected.
                    selection.retain(|row| *row < total);
                    ui.horizontal(|ui| {
                        if ui
                            .small_button("Copy diagnostics")
                            .on_hover_text("Copy error/warning lines with their paths")
                            .clicked()
                        {
                            let text = crate::buildoutput::copy_text(&run.log.text());
                            ui.ctx().copy_text(text);
                        }
                        if ui
                            .small_button("Copy selected")
                            .on_hover_text("Copy the checked lines with their paths")
                            .clicked()
                        {
                            let rows: Vec<&String> = run.log.iter().collect();
                            ui.ctx().copy_text(copy_selected_rows(&rows, &selection));
                        }
                    });
                    let project = studio.project.clone();
                    let mut jump: Option<(PathBuf, usize)> = None;
                    for (index, line) in lines.iter().enumerate() {
                        let absolute = skip + index;
                        ui.horizontal(|ui| {
                            let mut checked = selection.contains(&absolute);
                            let response = ui.checkbox(&mut checked, "");
                            response.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::accesskit::Role::CheckBox,
                                    true,
                                    format!("line {}", absolute + 1),
                                )
                            });
                            if response
                                .on_hover_text("Select this line for Copy selected")
                                .changed()
                            {
                                toggle_row(&mut selection, absolute);
                            }
                            // Any log line that names a source file and line becomes a
                            // link into the editor.
                            if let Some((path, number)) =
                                crate::studio::error_location(line, project.as_deref())
                            {
                                let response = ui.add(
                                    egui::Label::new(
                                        RichText::new(line)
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
                            } else {
                                let is_error = line.contains("error:")
                                    || line.contains("FAILED")
                                    || line.contains("error[")
                                    || line.starts_with("rstudio:");
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(line)
                                            .monospace()
                                            .size(11.5)
                                            .color(if is_error { ERROR } else { TEXT }),
                                    )
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                );
                            }
                        });
                    }
                    ui.ctx().data_mut(|data| data.insert_temp(selection_id, selection));
                    if let Some((path, number)) = jump {
                        studio.open_at_line(&path, number);
                    }
                });
        });
    remember_build_height(ui, studio, &shown);
}

/// Toggle one row in a build-output multi-selection.
fn toggle_row(selection: &mut BTreeSet<usize>, row: usize) {
    if !selection.remove(&row) {
        selection.insert(row);
    }
}

/// Clipboard text for the checked rows of a build log, in row order.
fn copy_selected_rows(rows: &[&String], selection: &BTreeSet<usize>) -> String {
    let indexes: Vec<usize> = selection.iter().copied().collect();
    crate::buildoutput::copy_rows(rows, &indexes)
}

/// Compact "x" close button announced with `name` instead of "x".
fn named_close_button(ui: &mut egui::Ui, name: &str) -> egui::Response {
    let response = ui.small_button("x").on_hover_text(name);
    let name = name.to_string();
    response.widget_info(move || {
        egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, &name)
    });
    response
}

/// Accessible name for a colour swatch, e.g. `Color #F27B72`.
fn color_name(color: Color32) -> String {
    format!(
        "Color #{:02X}{:02X}{:02X}",
        color.r(),
        color.g(),
        color.b()
    )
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
    let mut crash_jump = false;
    // Each tab keeps its own filter and retained lines, so two views of the
    // same stream stay readable at once.
    ui.horizontal_wrapped(|ui| {
        let names: Vec<String> = studio
            .logcat_tabs
            .views()
            .iter()
            .map(|view| view.tab.name.clone())
            .collect();
        let active = studio
            .logcat_tabs
            .active()
            .map(|view| view.tab.name.clone());
        for name in names {
            let selected = active.as_deref() == Some(name.as_str());
            if ui
                .selectable_label(selected, RichText::new(&name).size(11.0))
                .on_hover_text("Show this Logcat view")
                .clicked()
            {
                studio.logcat_tabs.select(&name);
                studio.logcat_filter = studio
                    .logcat_tabs
                    .active()
                    .map(|view| view.tab.filter.clone())
                    .unwrap_or_default();
            }
            if ui
                .small_button("x")
                .on_hover_text("Close this Logcat view")
                .clicked()
            {
                studio.logcat_tabs.close(&name);
                studio.logcat_filter = studio
                    .logcat_tabs
                    .active()
                    .map(|view| view.tab.filter.clone())
                    .unwrap_or_default();
            }
        }
        if ui
            .small_button("+")
            .on_hover_text("Open another Logcat view")
            .clicked()
        {
            let name = format!("Logcat {}", studio.logcat_tabs.views().len() + 1);
            let filter = studio.logcat_filter.clone();
            studio.logcat_tabs.open(&name, &filter);
        }
    });
    let filter_result_id = ui.make_persistent_id("logcat-filter-result");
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
        let filter_response = ui.add(
            egui::TextEdit::singleline(&mut studio.logcat_filter)
                .hint_text("Filter")
                .desired_width(170.0),
        );
        if filter_response.changed() {
            if let Some(view) = studio.logcat_tabs.active() {
                let name = view.tab.name.clone();
                let filter = studio.logcat_filter.clone();
                studio.logcat_tabs.set_filter(&name, &filter);
            }
        }
        ui.add(
            egui::TextEdit::singleline(&mut studio.logcat_tag)
                .hint_text("Tag")
                .desired_width(80.0),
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
        if ui
            .small_button(logcat_pause_label(studio.logcat_paused))
            .on_hover_text("Freeze the view; new lines keep arriving")
            .clicked()
        {
            studio.logcat_paused = !studio.logcat_paused;
        }
        if ui.small_button("Clear").clicked() {
            studio.clear_logcat();
        }
        if ui
            .add_enabled(
                !studio.logcat_ps_output.trim().is_empty(),
                egui::Button::new("Filter to app"),
            )
            .on_hover_text("Keep only lines of the app package (needs adb ps output)")
            .clicked()
        {
            let removed = studio.filter_logcat_to_package();
            ui.ctx().data_mut(|data| {
                data.insert_temp(filter_result_id, logcat_filter_text(removed))
            });
        }
        if let Some(text) = ui
            .ctx()
            .data(|data| data.get_temp::<String>(filter_result_id))
        {
            ui.label(RichText::new(text).size(9.5).color(MUTED));
        }
        ui.label(
            RichText::new(format!("gen {}", studio.logcat_generation))
                .size(9.0)
                .color(MUTED),
        );
        if ui
            .small_button("Crash source")
            .on_hover_text("Open the first app frame of a crash in the log")
            .clicked()
        {
            crash_jump = true;
        }
    });

    if crash_jump {
        let text = studio.logcat_log.text();
        let packages: Vec<String> = studio
            .active_variant()
            .map(|variant| vec![variant.application_id.clone()])
            .unwrap_or_default();
        let (target, summary) = crash_source(&text, &packages);
        match target {
            Some((file, line)) => {
                if let Err(message) = studio.open_file_by_name(&file, line) {
                    studio.banner = Some(Banner::Error(message));
                }
            }
            None => studio.banner = Some(Banner::Info(format!("{summary}; no app frame to open."))),
        }
    }

    if let Some(error) = studio.logcat_error.clone() {
        ui.label(RichText::new(error).size(11.0).color(ERROR));
    }
    // The filter box is the compound query language; the Tag field and the
    // level selector stay as extra conditions in the same query.
    let mut query_text = studio.logcat_filter.clone();
    if !studio.logcat_tag.trim().is_empty() {
        query_text.push_str(&format!(" tag:{}", studio.logcat_tag.trim()));
    }
    if studio.logcat_level != crate::adb::LogLevel::Verbose {
        query_text.push_str(&format!(" level:{}", studio.logcat_level.label()));
    }
    let query = crate::logcatfilter::Query::parse(&query_text);
    // Resolve `proc:`/`app:` conditions against the process list captured
    // when the stream started; Studio keeps it in `logcat_processes`.
    if (!query.processes.is_empty() || !query.packages.is_empty())
        && studio.logcat_processes.is_empty()
    {
        ui.label(
            RichText::new("Process/package filters need adb ps output; press Start to load it.")
                .size(9.5)
                .color(MUTED),
        );
    }
    let active_lines: Vec<String> = studio
        .logcat_tabs
        .active()
        .map(|view| view.lines().cloned().collect())
        .unwrap_or_default();
    ui.separator();

    if studio.logcat.is_none() && active_lines.is_empty() {
        ui.add_space(8.0);
        let message = if studio.selected_device.is_some() {
            "Logcat is stopped. Press Start to stream this device."
        } else {
            "No devices attached. Connect a device or start an emulator, then press Start."
        };
        ui.label(RichText::new(message).size(11.0).color(MUTED));
        return;
    }

    let kept: Vec<String> = logcat_kept_lines(active_lines.iter(), &query, &studio.logcat_processes)
        .into_iter()
        .cloned()
        .collect();
    let rows: Vec<crate::adb::LogRow> = kept
        .iter()
        .map(|line| crate::adb::LogRow::parse(line.clone()))
        .collect();
    let nav_id = ui.make_persistent_id("logcat-source-nav");
    let mut nav_index: usize = ui.ctx().data(|data| data.get_temp(nav_id)).unwrap_or(0);
    let mut go_source: Option<crate::adb::SourceLink> = None;
    ui.horizontal(|ui| {
        if ui.small_button("Prev source").clicked() {
            if let Some((index, source)) = crate::adb::previous_source(&rows, nav_index) {
                nav_index = index;
                go_source = Some(source);
            }
        }
        if ui.small_button("Next source").clicked() {
            if let Some((index, source)) =
                crate::adb::next_source(&rows, nav_index.saturating_add(1))
            {
                nav_index = index;
                go_source = Some(source);
            }
        }
        ui.label(
            RichText::new(format!("{} row(s)", rows.len()))
                .size(9.5)
                .color(MUTED),
        );
    });
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .stick_to_bottom(studio.autoscroll)
        .show(ui, |ui| {
            if rows.is_empty() {
                ui.add_space(6.0);
                let message = if active_lines.is_empty() {
                    "Waiting for log output…"
                } else {
                    "No lines match the filter."
                };
                ui.label(RichText::new(message).size(11.0).color(MUTED));
                return;
            }
            for row in &rows {
                let entry = crate::logcatfilter::parse_threadtime(&row.line);
                let color = match entry.as_ref().map(|entry| &entry.level) {
                    Some(crate::logcatfilter::Level::Error) |
                    Some(crate::logcatfilter::Level::Fatal) => ERROR,
                    Some(crate::logcatfilter::Level::Warn) => WARNING,
                    Some(crate::logcatfilter::Level::Info) => TEXT,
                    _ => logcat_color(row.level),
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(&row.line)
                            .monospace()
                            .size(11.0)
                            .color(color),
                    )
                    .wrap_mode(egui::TextWrapMode::Extend),
                );
                // A row that names a source file gets a link into the editor.
                if let Some(source) = &row.source {
                    if ui
                        .add(
                            egui::Label::new(
                                RichText::new(source.location())
                                    .size(9.5)
                                    .color(ACCENT)
                                    .underline(),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text("Open the source location")
                        .clicked()
                    {
                        go_source = Some(source.clone());
                    }
                }
            }
        });
    if let Some(source) = go_source {
        if let Err(message) = studio.open_file_by_name(&source.file, source.line) {
            studio.banner = Some(Banner::Error(message));
        }
    }
    ui.ctx().data_mut(|data| data.insert_temp(nav_id, nav_index));
}

/// Method Trace: ART capture details and the hottest methods (RS-243).
fn method_trace_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.method_trace_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Method Trace")
        .open(&mut open)
        .default_width(520.0)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                if ui.button("Open trace...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("ART method trace", &["trace"])
                        .pick_file()
                    {
                        studio.load_method_trace(&path);
                    }
                }
                if !studio.method_trace_title.is_empty() {
                    ui.label(
                        RichText::new(&studio.method_trace_title)
                            .size(10.5)
                            .color(MUTED),
                    );
                }
            });
            if !studio.method_trace_summary.is_empty() {
                ui.label(
                    RichText::new(&studio.method_trace_summary)
                        .size(10.5)
                        .color(MUTED),
                );
            }
            if !studio.method_trace_hottest.is_empty() {
                ui.separator();
                ui.label(RichText::new("Hottest methods (inclusive)").strong().size(11.0));
                egui::ScrollArea::vertical()
                    .id_salt("method-trace-hot")
                    .max_height(240.0)
                    .show(ui, |ui| {
                        for (name, us) in &studio.method_trace_hottest {
                            ui.label(
                                RichText::new(format!("{us:>8} us  {name}"))
                                    .monospace()
                                    .size(10.5),
                            );
                        }
                    });
            }
        });
    if !open {
        studio.method_trace_open = false;
    }
}

/// CPU Profile: folded stacks attributed to methods and a flame tree (RS-242).
fn cpu_profile_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.cpu_profile_open {
        return;
    }
    let mut open = true;
    egui::Window::new("CPU Profile")
        .open(&mut open)
        .default_width(560.0)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(
                    "Folded stacks, one per line: frames root-first separated by ';', optional count",
                )
                .size(10.5)
                .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.cpu_sample_text)
                    .desired_rows(6)
                    .desired_width(f32::INFINITY)
                    .hint_text("com.app.Main;com.app.Work 12"),
            );
            if ui.button("Attribute samples").clicked() {
                studio.load_cpu_samples();
            }
            if !studio.cpu_sample_rows.is_empty() {
                ui.separator();
                ui.label(RichText::new("Self time by method").strong().size(11.0));
                for (name, count) in &studio.cpu_sample_rows {
                    ui.label(
                        RichText::new(format!("{count:>6}  {name}"))
                            .monospace()
                            .size(10.5),
                    );
                }
            }
            if !studio.cpu_flame.is_empty() {
                ui.separator();
                ui.label(RichText::new("Flame tree (inclusive)").strong().size(11.0));
                egui::ScrollArea::vertical()
                    .id_salt("cpu-flame")
                    .max_height(200.0)
                    .show(ui, |ui| {
                        for line in &studio.cpu_flame {
                            ui.label(RichText::new(line).monospace().size(10.0));
                        }
                    });
            }
            if !studio.cpu_edges.is_empty() {
                ui.separator();
                ui.label(
                    RichText::new(crate::stackviews::summary(&studio.cpu_edges))
                        .size(10.0)
                        .color(MUTED),
                );
                egui::CollapsingHeader::new(
                    RichText::new("Top-down (from entry)").strong().size(11.0),
                )
                .default_open(true)
                .show(ui, |ui| {
                    for (depth, frame, count) in &studio.cpu_top_down {
                        ui.label(
                            RichText::new(format!("{}{frame} {count}", "  ".repeat(*depth)))
                                .monospace()
                                .size(10.0),
                        );
                    }
                });
                egui::CollapsingHeader::new(
                    RichText::new("Bottom-up (from hottest leaf)").strong().size(11.0),
                )
                .default_open(true)
                .show(ui, |ui| {
                    for (depth, frame, count) in &studio.cpu_bottom_up {
                        ui.label(
                            RichText::new(format!("{}{frame} {count}", "  ".repeat(*depth)))
                                .monospace()
                                .size(10.0),
                        );
                    }
                });
            }
        });
    if !open {
        studio.cpu_profile_open = false;
    }
}

/// Heap Dump: HPROF class histogram, largest shallow size first (RS-244).
fn heap_dump_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.heap_dump_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Heap Dump")
        .open(&mut open)
        .default_width(560.0)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                if ui.button("Open dump...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("HPROF heap dump", &["hprof"])
                        .pick_file()
                    {
                        studio.load_heap_dump(&path);
                    }
                }
                if !studio.heap_dump_title.is_empty() {
                    ui.label(RichText::new(&studio.heap_dump_title).size(10.5).color(MUTED));
                }
            });
            if !studio.heap_dump_summary.is_empty() {
                ui.label(RichText::new(&studio.heap_dump_summary).size(10.5).color(MUTED));
            }
            if !studio.heap_dump_classes.is_empty() {
                ui.separator();
                ui.label(RichText::new("Classes by shallow size").strong().size(11.0));
                egui::ScrollArea::vertical()
                    .id_salt("heap-dump-classes")
                    .max_height(280.0)
                    .show(ui, |ui| {
                        egui::Grid::new("heap-dump-grid").striped(true).show(ui, |ui| {
                            ui.label(RichText::new("Class").strong().size(10.5));
                            ui.label(RichText::new("Instances").strong().size(10.5));
                            ui.label(RichText::new("Shallow").strong().size(10.5));
                            ui.end_row();
                            for entry in &studio.heap_dump_classes {
                                ui.label(RichText::new(&entry.class_name).monospace().size(10.5));
                                ui.label(RichText::new(entry.instances.to_string()).monospace().size(10.5));
                                ui.label(
                                    RichText::new(crate::byteunit::human(entry.shallow_bytes))
                                        .monospace()
                                        .size(10.5),
                                );
                                ui.end_row();
                            }
                        });
                    });
            }
        });
    if !open {
        studio.heap_dump_open = false;
    }
}

/// Native Allocations: folded allocation stacks attributed per library (RS-246).
fn native_alloc_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.native_alloc_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Native Allocations")
        .open(&mut open)
        .default_width(560.0)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(
                    "Folded allocation stacks: frames 'module!symbol' separated by ';', trailing bytes",
                )
                .size(10.5)
                .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.native_alloc_text)
                    .desired_rows(6)
                    .desired_width(f32::INFINITY)
                    .hint_text("libfoo.so!malloc;libbar.so!new 4096"),
            );
            if ui.button("Attribute allocations").clicked() {
                studio.load_native_allocs();
            }
            if !studio.native_alloc_summary.is_empty() {
                ui.separator();
                ui.label(RichText::new(&studio.native_alloc_summary).size(10.5).color(MUTED));
            }
            if !studio.native_alloc_libraries.is_empty() {
                egui::Grid::new("native-alloc-libraries")
                    .striped(true)
                    .show(ui, |ui| {
                        ui.label(RichText::new("Library").strong().size(10.5));
                        ui.label(RichText::new("Bytes").strong().size(10.5));
                        ui.end_row();
                        for (library, bytes) in &studio.native_alloc_libraries {
                            ui.label(RichText::new(library).monospace().size(10.5));
                            ui.label(RichText::new(bytes.to_string()).monospace().size(10.5));
                            ui.end_row();
                        }
                    });
            }
        });
    if !open {
        studio.native_alloc_open = false;
    }
}

/// Toolbar text for the logcat pause toggle.
fn logcat_pause_label(paused: bool) -> &'static str {
    if paused {
        "Resume"
    } else {
        "Pause"
    }
}

/// Status line after filtering logcat to the app package.
fn logcat_filter_text(removed: usize) -> String {
    format!("{removed} unrelated line(s) removed")
}

/// First app frame of a crash as `(file, line)`, with the one-line summary.
fn crash_source(text: &str, packages: &[String]) -> (Option<(String, usize)>, String) {
    let frames = crate::crashsource::parse_crash(text);
    let summary = crate::crashsource::summary(&frames);
    let target = crate::crashsource::first_app_frame(&frames, packages)
        .map(|frame| (frame.file.clone(), frame.line));
    (target, summary)
}

/// Raw log lines that survive the compound Logcat query.
///
/// Parsed threadtime lines are checked with the query's `apply`; lines that
/// do not parse (adb separators) survive only an empty query.
fn logcat_kept_lines<'a>(
    lines: impl IntoIterator<Item = &'a String>,
    query: &crate::logcatfilter::Query,
    processes: &crate::logcatfilter::ProcessTable,
) -> Vec<&'a String> {
    let lines: Vec<&'a String> = lines.into_iter().collect();
    let mut entries = Vec::new();
    let mut parsed_at = Vec::new();
    for line in &lines {
        match crate::logcatfilter::parse_threadtime(line) {
            Some(entry) => {
                entries.push(entry);
                parsed_at.push(true);
            }
            None => parsed_at.push(false),
        }
    }
    // `apply` keeps entry order, so one forward walk maps each kept entry
    // back to the line it came from.
    let mut keep = vec![false; entries.len()];
    let mut cursor = 0;
    for entry in query.apply(&entries, processes) {
        while &entries[cursor] != entry {
            cursor += 1;
        }
        keep[cursor] = true;
        cursor += 1;
    }
    let empty = query == &crate::logcatfilter::Query::new();
    let mut out = Vec::new();
    let mut entry_index = 0;
    for (index, line) in lines.iter().enumerate() {
        if parsed_at[index] {
            if keep[entry_index] {
                out.push(*line);
            }
            entry_index += 1;
        } else if empty {
            out.push(*line);
        }
    }
    out
}

/// Compile errors located in the build log, deduplicated by file and line.
fn collect_problems(studio: &Studio) -> Vec<(PathBuf, usize, String, crate::lsp::Severity)> {
    let mut found = Vec::new();
    if let Some(run) = studio.run.as_ref() {
        if run.phase == RunPhase::Failed {
            let project = studio.project.clone();
            let mut seen: Vec<(PathBuf, usize)> = Vec::new();
            // Structured javac/kotlinc locations first.
            for issue in crate::builderror::parse_log(&run.log.text()) {
                let raw = PathBuf::from(issue.path.replace('/', "\\"));
                let path = if raw.is_absolute() {
                    raw
                } else if let Some(root) = project.as_deref() {
                    root.join(raw)
                } else {
                    raw
                };
                if seen.contains(&(path.clone(), issue.line)) {
                    continue;
                }
                seen.push((path.clone(), issue.line));
                found.push((
                    path,
                    issue.line,
                    issue.message,
                    match issue.severity {
                        crate::builderror::Severity::Error => crate::lsp::Severity::Error,
                        crate::builderror::Severity::Warning => crate::lsp::Severity::Warning,
                    },
                ));
                if found.len() >= 200 {
                    break;
                }
            }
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

/// Catalog problems for Next/Previous navigation, in the module's order.
fn problems_for_navigation(
    problems: &[(PathBuf, usize, String, crate::lsp::Severity)],
) -> Vec<crate::problemnext::Problem> {
    let mut catalog: Vec<crate::problemnext::Problem> = problems
        .iter()
        .map(|(path, number, message, severity)| crate::problemnext::Problem {
            path: path.display().to_string(),
            line: *number,
            severity: match severity {
                crate::lsp::Severity::Error => "error",
                crate::lsp::Severity::Warning => "warning",
                crate::lsp::Severity::Info => "info",
                crate::lsp::Severity::Hint => "hint",
            }
            .to_string(),
            message: message.clone(),
        })
        .collect();
    catalog.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then(a.line.cmp(&b.line))
            .then(
                crate::problemnext::rank(&a.severity)
                    .cmp(&crate::problemnext::rank(&b.severity)),
            )
    });
    catalog
}

/// Device bug report: open the saved zip and browse its index or one section.
fn bug_report_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.bugreport_open {
        return;
    }
    let mut load = false;
    let mut close = false;
    egui::Window::new("Device Bug Report")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Saved zip").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.bugreport_zip)
                        .hint_text("bugreport-2024-01-01-120000.zip")
                        .desired_width(f32::INFINITY),
                );
                if ui.button("Open").clicked() {
                    load = true;
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Section").size(11.0).color(MUTED));
                let response = ui.add(
                    egui::TextEdit::singleline(&mut studio.bugreport_query)
                        .hint_text("empty = index")
                        .desired_width(220.0),
                );
                if response.changed() {
                    studio.refresh_bug_report_view();
                }
            });
            if !studio.bugreport_message.is_empty() {
                ui.label(RichText::new(&studio.bugreport_message).size(11.0));
            }
            egui::ScrollArea::vertical()
                .max_height(360.0)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(&studio.bugreport_output)
                            .monospace()
                            .size(10.0),
                    );
                });
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if load {
        studio.load_bug_report();
    }
    if close {
        studio.bugreport_open = false;
    }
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
    let navigation = problems_for_navigation(problems);
    let nav_id = ui.make_persistent_id("problems-next-cursor");
    let mut cursor: Option<(String, usize)> = ui.ctx().data(|data| data.get_temp(nav_id));
    let mut nav_jump: Option<(PathBuf, usize)> = None;
    ui.horizontal(|ui| {
        if ui.small_button("Next problem").clicked() {
            if let Some(next) = crate::problemnext::next(
                &navigation,
                cursor.as_ref().map(|(path, line)| (path.as_str(), *line)),
                "info",
            ) {
                cursor = Some((next.path.clone(), next.line));
                nav_jump = Some((PathBuf::from(&next.path), next.line));
            }
        }
        if ui.small_button("Previous problem").clicked() {
            if let Some(previous) = crate::problemnext::previous(
                &navigation,
                cursor.as_ref().map(|(path, line)| (path.as_str(), *line)),
                "info",
            ) {
                cursor = Some((previous.path.clone(), previous.line));
                nav_jump = Some((PathBuf::from(&previous.path), previous.line));
            }
        }
        ui.label(
            RichText::new(crate::problemnext::summary(&navigation))
                .size(9.5)
                .color(MUTED),
        );
    });
    ui.ctx()
        .data_mut(|data| data.insert_temp(nav_id, cursor.clone()));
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
    if let Some((path, number)) = jump.or(nav_jump) {
        studio.open_at_line(&path, number);
    }
}

/// TODO/FIXME comments found in the project, scanned on first show.
/// Packages for one device user: origin and enabled-state filters.
fn package_list_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.pkglist_open {
        return;
    }
    let mut refresh = false;
    let mut close = false;
    egui::Window::new("Packages")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("User").size(11.0).color(MUTED));
                ui.add(egui::TextEdit::singleline(&mut studio.pkglist_user).desired_width(60.0));
                ui.label(
                    RichText::new(studio.package_list_command())
                        .monospace()
                        .size(9.5)
                        .color(MUTED),
                );
                if ui.small_button("Copy").clicked() {
                    ui.ctx().copy_text(studio.package_list_command());
                }
            });
            ui.label(RichText::new("pm list packages output").size(11.0).color(MUTED));
            ui.add(
                egui::TextEdit::multiline(&mut studio.pkglist_output)
                    .code_editor()
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Origin").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.pkglist_origin)
                        .hint_text("all / system / third-party")
                        .desired_width(180.0),
                );
                ui.checkbox(
                    &mut studio.pkglist_show_disabled,
                    RichText::new("Show disabled").size(10.5),
                );
            });
            if !studio.pkglist_message.is_empty() {
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        ui.label(RichText::new(&studio.pkglist_message).monospace().size(10.0));
                    });
            }
            ui.horizontal(|ui| {
                if ui.button("Refresh list").clicked() {
                    refresh = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if refresh {
        studio.refresh_package_list();
    }
    if close {
        studio.pkglist_open = false;
    }
}

fn todo_view(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.todos_scanned {
        studio.scan_todos();
        studio.todos_scanned = true;
    }
    let todos = studio.todos.clone();
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(crate::pluralize::plural_auto(todos.len(), "TODO comment"))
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

/// Interactive shell in the Build window.
/// App standby bucket: request one bucket and show the read-back value.
fn standby_bucket_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.standby_open {
        return;
    }
    let mut apply = false;
    let mut close = false;
    egui::Window::new("App Standby Bucket")
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Package").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.standby_package)
                        .hint_text("com.app")
                        .desired_width(220.0),
                );
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Bucket").size(11.0).color(MUTED));
                egui::ComboBox::from_id_salt("standby-bucket")
                    .selected_text(crate::standbybucket::summary(studio.standby_bucket))
                    .show_ui(ui, |ui| {
                        for (name, value) in crate::standbybucket::bucket_choices() {
                            ui.selectable_value(
                                &mut studio.standby_bucket,
                                value,
                                format!("{name} ({value})"),
                            );
                        }
                    });
            });
            if !studio.standby_message.is_empty() {
                ui.label(RichText::new(&studio.standby_message).size(11.0));
            }
            if !studio.standby_read_text.is_empty() {
                ui.label(
                    RichText::new(&studio.standby_read_text)
                        .monospace()
                        .size(10.0)
                        .color(MUTED),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Set and read back").clicked() {
                    apply = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if apply {
        if let Err(error) = studio.apply_standby_bucket() {
            studio.standby_message = error;
        }
    }
    if close {
        studio.standby_open = false;
    }
}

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
        let response = ui.add(
            egui::TextEdit::singleline(&mut studio.terminal_input)
                .id(ui.make_persistent_id("terminal-input"))
                .desired_width((ui.available_width() - 190.0).max(80.0))
                .hint_text("Command"),
        );
        if studio.terminal_focus {
            response.request_focus();
            studio.terminal_focus = false;
        }
        if response.has_focus() {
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
        let enter = response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.button("Run").clicked() || enter {
            if let Err(message) = studio.send_terminal_line() {
                studio.banner = Some(Banner::Error(message));
            }
        }
        // Ctrl+C stops the command but keeps the shell alive.
        if ui.small_button("Ctrl+C").clicked() {
            if let Err(message) = studio.interrupt_terminal() {
                studio.banner = Some(Banner::Error(message));
            }
        }
        if ui.small_button("Stop").clicked() {
            if let Err(message) = studio.stop_terminal() {
                studio.banner = Some(Banner::Error(message));
            }
        }
    });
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
                    format!("      {}  ({})", file.name, crate::byteunit::human(file.size))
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

/// RS-302: three-way merge editor with base, left and right panes.
fn merge_editor_window(ui: &mut egui::Ui, studio: &mut Studio) {
    if studio.merge_editor.is_none() {
        return;
    }
    let title = studio
        .merge_editor_path
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "Merge".to_string());
    let mut save = false;
    let mut close = false;
    {
        let session = studio.merge_editor.as_mut().expect("checked above");
        egui::Window::new(format!("Merge Editor - {title}"))
            .collapsible(false)
            .resizable(true)
            .default_width(960.0)
            .show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(session.summary()).size(10.5).color(MUTED));
                    if ui.small_button("◀").clicked() {
                        session.prev_pending();
                    }
                    if ui.small_button("▶").clicked() {
                        session.next_pending();
                    }
                });
                if let Some(index) = session.active() {
                    if let Some(hunk) = session.hunk(index) {
                        ui.columns(3, |columns| {
                            let panes = [
                                (crate::mergethree::Pane::Base, &hunk.conflict.base),
                                (crate::mergethree::Pane::Left, &hunk.conflict.left),
                                (crate::mergethree::Pane::Right, &hunk.conflict.right),
                            ];
                            for (column, (pane, lines)) in columns.iter_mut().zip(panes) {
                                column.label(RichText::new(pane.label()).strong().size(11.0));
                                egui::ScrollArea::vertical()
                                    .id_salt(format!("merge-pane-{index}-{}", pane.label()))
                                    .max_height(200.0)
                                    .show(column, |ui| {
                                        for line in lines {
                                            ui.label(RichText::new(line).monospace().size(10.5));
                                        }
                                    });
                            }
                        });
                    }
                }
                ui.horizontal(|ui| {
                    if ui.button("Use Left").clicked() {
                        session.resolve_active("left");
                    }
                    if ui.button("Use Right").clicked() {
                        session.resolve_active("right");
                    }
                    if ui.button("Use Base").clicked() {
                        session.resolve_active("base");
                    }
                    if ui.button("Reset Hunk").clicked() {
                        if let Some(index) = session.active() {
                            session.reset(index);
                        }
                    }
                    if ui.button("Resolve All Left").clicked() {
                        session.resolve_all("left");
                    }
                });
                ui.separator();
                ui.label(RichText::new("Merged").strong().size(11.0));
                egui::ScrollArea::vertical()
                    .id_salt("merge-editor-output")
                    .max_height(240.0)
                    .show(ui, |ui| {
                        ui.label(RichText::new(session.merged()).monospace().size(10.5));
                    });
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(session.all_resolved(), egui::Button::new("Save"))
                        .clicked()
                    {
                        save = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
    }
    if save {
        match studio.save_merge_editor() {
            Ok(()) => studio.banner = Some(Banner::Info("Merge saved.".to_string())),
            Err(message) => studio.banner = Some(Banner::Error(message)),
        }
    } else if close {
        studio.merge_editor = None;
        studio.merge_editor_path = None;
    }
}

/// VCS panel: changed files from `git status`, click to open.
/// Shelves (RS-307): named local change sets, stored outside the project.
fn shelves_window(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.shelves_open {
        return;
    }
    let mut open = true;
    let mut unshelve: Option<(String, bool)> = None;
    let mut drop_shelf: Option<String> = None;
    let shelves = crate::shelf::list_with_counts(&studio.shelf_entries);
    egui::Window::new("Shelves")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(420.0)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Name").size(10.5).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.shelf_name)
                        .id(ui.make_persistent_id("shelf-name"))
                        .desired_width(150.0)
                        .hint_text("default"),
                );
                let changed = studio.git_files.len();
                if ui
                    .add_enabled(
                        changed > 0,
                        egui::Button::new(format!("Shelf {changed} Changed File(s)")),
                    )
                    .on_hover_text("Capture the changed files shown in the Git panel")
                    .clicked()
                {
                    if let Err(message) = studio.shelve_changes() {
                        studio.shelf_note = Some(message);
                    }
                }
            });
            if let Some(note) = studio.shelf_note.clone() {
                ui.label(RichText::new(note).size(10.5).color(MUTED));
            }
            ui.separator();
            if shelves.is_empty() {
                ui.label(RichText::new("No shelves yet.").size(11.0).color(MUTED));
            }
            for (name, count) in &shelves {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{name} - {count} file(s)"))
                            .size(11.0)
                            .color(TEXT),
                    );
                    if ui
                        .small_button("Unshelve")
                        .on_hover_text("Refuse when a file has local edits")
                        .clicked()
                    {
                        unshelve = Some((name.clone(), false));
                    }
                    if ui
                        .small_button("Force")
                        .on_hover_text("Replace local edits with the shelved text")
                        .clicked()
                    {
                        unshelve = Some((name.clone(), true));
                    }
                    if ui.small_button("Drop").clicked() {
                        drop_shelf = Some(name.clone());
                    }
                });
            }
        });
    if let Some((name, force)) = unshelve {
        if let Err(message) = studio.unshelve(&name, force) {
            studio.shelf_note = Some(message);
        }
    }
    if let Some(name) = drop_shelf {
        if let Err(message) = studio.drop_shelf(&name) {
            studio.shelf_note = Some(message);
        }
    }
    if !open {
        studio.shelves_open = false;
    }
}

fn git_view(ui: &mut egui::Ui, studio: &mut Studio) {
    stage_lines_window(ui, studio);
    ui.horizontal(|ui| {
        if ui
            .small_button("Fetch…")
            .on_hover_text("Update remote-tracking refs without touching files")
            .clicked()
        {
            studio.open_fetch();
        }
        if ui
            .small_button("Sync Scroll")
            .on_hover_text("Scroll two unequal diff sides together")
            .clicked()
        {
            studio.open_sync_scroll();
        }
        if ui.small_button("Refresh").clicked() {
            studio.refresh_git_status();
        }
        if ui
            .small_button("Patch…")
            .on_hover_text("Export the changed files as a patch and verify it")
            .clicked()
        {
            studio.open_patch_create();
        }
        if ui
            .small_button("Commit…")
            .on_hover_text("Review changes, choose files and create a local commit")
            .clicked()
        {
            studio.open_commit();
        }
        if ui
            .small_button("Amend")
            .on_hover_text("Edit the tip commit's message and verify its parent stays fixed")
            .clicked()
        {
            studio.open_amend();
        }
        if ui.small_button("Branches").clicked() {
            studio.refresh_branches();
        }
        if ui.small_button("Log").clicked() {
            studio.refresh_log();
        }
        // RS-316: revisions of the file in the active editor.
        if ui
            .small_button("File History")
            .on_hover_text("List revisions affecting the active file")
            .clicked()
        {
            studio.open_file_history();
        }
        // RS-303: reorder, squash or reword commits above the upstream.
        if ui
            .small_button("Rebase…")
            .on_hover_text("Reorder, squash or reword commits above the upstream")
            .clicked()
        {
            studio.open_rebase();
        }
        // RS-690: classify two directory listings.
        if ui
            .small_button("Compare Dirs")
            .on_hover_text("Classify files of two directory listings")
            .clicked()
        {
            studio.open_dircompare();
        }
        // RS-307: named local change sets.
        if ui
            .small_button("Shelves╬ô├▓┬╝Γö£Γöñ╬ô├╢┬úΓö£┬║╬ô├╢┬╝Γö¼┬╝")
            .on_hover_text("Save changed files under a name and restore them later")
            .clicked()
        {
            studio.open_shelves();
        }
        ui.label(
            RichText::new(crate::pluralize::plural_auto(
                studio.git_files.len(),
                "changed file",
            ))
            .size(10.5)
            .color(MUTED),
        );
        if ui.small_button("Next File").clicked() {
            if let Err(message) = studio.jump_changed_file(true) {
                studio.banner = Some(Banner::Error(message));
            }
        }
        if ui.small_button("Prev File").clicked() {
            if let Err(message) = studio.jump_changed_file(false) {
                studio.banner = Some(Banner::Error(message));
            }
        }
        if ui
            .small_button("Verify Sigs")
            .on_hover_text("Classify recent commit signatures as trusted, unknown or unsigned")
            .clicked()
        {
            studio.open_sigverify();
        }
    });
    fetch_window(ui, studio);
    sigverify_window(ui, studio);
    if let Some(error) = studio.git_error.clone() {
        ui.label(RichText::new(error).size(11.0).color(ERROR));
    }
    shelves_window(ui, studio);
    merge_editor_window(ui, studio);
    amend_window(ui, studio);
    if studio.commit_open {
        egui::Window::new("Commit Changes")
            .collapsible(false)
            .resizable(true)
            .default_width(520.0)
            .show(ui.ctx(), |ui| {
                let changes = studio.commit_changes.clone();
                if changes.is_empty() {
                    ui.label(
                        RichText::new("No changed files. Refresh the Git panel.")
                            .size(10.5)
                            .color(MUTED),
                    );
                }
                for change in &changes {
                    let mut selected = change.selected;
                    if ui.checkbox(&mut selected, change.path.as_str()).changed() {
                        studio.commit_toggle(&change.path);
                    }
                }
                ui.add_space(4.0);
                ui.add(
                    egui::TextEdit::multiline(&mut studio.commit_message)
                        .hint_text("Commit message")
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                );
                ui.checkbox(
                    &mut studio.commit_sign,
                    RichText::new("Sign commit").size(10.5),
                );
                if let Some(note) = studio.signing_note.clone() {
                    ui.label(RichText::new(note).size(10.0).color(MUTED));
                }
                let planned = studio.commit_plan();
                match &planned {
                    Ok(command) => {
                        ui.label(RichText::new(command).monospace().size(9.5).color(MUTED));
                    }
                    Err(reason) => {
                        ui.label(RichText::new(reason).size(10.0).color(WARNING));
                    }
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(planned.is_ok(), egui::Button::new("Commit"))
                        .clicked()
                    {
                        match studio.run_commit() {
                            Ok(message) => studio.banner = Some(Banner::Info(message)),
                            Err(message) => studio.banner = Some(Banner::Error(message)),
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        studio.commit_open = false;
                    }
                });
            });
    }
    let files = studio.git_files.clone();
    let project = studio.project.clone();
    let mut open = None;
    let mut merge_request: Option<String> = None;
    let mut diff_request: Option<String> = None;
    let mut untracked_diff: Option<String> = None;
    let mut copy_hash: Option<String> = None;
    let mut compare: Option<(String, String, Option<String>)> = None;
    let mut parents_request: Option<String> = None;
    let mut parent_diff: Option<(String, String)> = None;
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
                    if ui.small_button("Diff").clicked() {
                        // `git diff` is empty for an untracked file.
                        if file.status == crate::gitparse::GitStatus::Untracked {
                            untracked_diff = Some(file.path.clone());
                        } else {
                            diff_request = Some(file.path.clone());
                        }
                    }
                    // RS-302: a conflicted path has base/left/right stages.
                    if file.status == crate::gitparse::GitStatus::Conflict
                        && ui.small_button("Merge").clicked()
                    {
                        merge_request = Some(file.path.clone());
                    }
                    // RS-319: ignore an untracked path from the panel.
                    if file.status == crate::gitparse::GitStatus::Untracked
                        && ui.small_button("Ignore").clicked()
                    {
                        studio.open_ignore(&file.path);
                    }
                    // Owner hints come from CODEOWNERS, when the repo has one.
                    let owners = studio.codeowners_for(&file.path);
                    if !owners.is_empty() {
                        ui.label(RichText::new(owners.join(", ")).size(9.5).color(MUTED));
                    }
                    if ui
                        .small_button("Stage…")
                        .on_hover_text("Choose lines of this file to stage")
                        .clicked()
                    {
                        studio.open_stage(&file.path);
                    }
                });
            }
        });
    if let Some(path) = merge_request {
        studio.open_merge_editor(&path);
    }
    if !studio.git_branches.is_empty() {
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Branches").strong().size(11.0));
            if ui
                .small_button("New Branch…")
                .on_hover_text("Create a branch at a selected revision")
                .clicked()
            {
                studio.open_new_branch();
            }
            if ui
                .small_button("Carry")
                .on_hover_text("Move uncommitted changes to another branch")
                .clicked()
            {
                studio.open_carry();
            }
        });
        if studio.carry_open {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Carry to").size(10.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.carry_target)
                        .id(ui.make_persistent_id("carry-target"))
                        .desired_width(120.0)
                        .hint_text("branch"),
                );
                if ui
                    .add_enabled(
                        !studio.carry_target.trim().is_empty(),
                        egui::Button::new("Carry"),
                    )
                    .clicked()
                {
                    if let Err(message) = studio.run_carry() {
                        studio.banner = Some(Banner::Error(message));
                    }
                }
                if ui.small_button("Cancel").clicked() {
                    studio.carry_open = false;
                }
            });
            if let Some(note) = studio.carry_note.clone() {
                ui.label(RichText::new(note).size(10.0).color(MUTED));
            }
        }
        let mut create = false;
        let mut cancel = false;
        if let Some(mut dialog) = studio.new_branch_dialog.clone() {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Name").size(10.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut dialog.name)
                        .id(ui.make_persistent_id("new-branch-name"))
                        .desired_width(150.0),
                );
                egui::ComboBox::from_id_salt("new-branch-base")
                    .selected_text(if dialog.base.is_empty() {
                        "HEAD".to_string()
                    } else {
                        dialog.base.clone()
                    })
                    .show_ui(ui, |ui| {
                        let mut chosen: Option<usize> = None;
                        for (index, branch) in dialog.branches.iter().enumerate() {
                            if ui
                                .selectable_label(
                                    dialog.base == branch.commit,
                                    format!("{} ({})", branch.name, branch.commit),
                                )
                                .clicked()
                            {
                                chosen = Some(index);
                            }
                        }
                        if let Some(index) = chosen {
                            dialog.select_base(index);
                        }
                    });
            });
            ui.label(RichText::new(dialog.status()).size(10.0).color(MUTED));
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(dialog.can_create(), egui::Button::new("Create Branch"))
                    .clicked()
                {
                    create = true;
                }
                if ui.small_button("Cancel").clicked() {
                    cancel = true;
                }
            });
            if create {
                studio.new_branch_dialog = Some(dialog.clone());
                if let Err(message) = studio.create_new_branch() {
                    studio.banner = Some(Banner::Error(message));
                    studio.new_branch_dialog = Some(dialog);
                }
            } else if cancel {
                studio.new_branch_dialog = None;
            } else {
                studio.new_branch_dialog = Some(dialog);
            }
        }
        for branch in &studio.git_branches {
            let prefix = if branch.current {
                "* "
            } else if branch.remote {
                "  remote: "
            } else {
                "  "
            };
            ui.label(
                RichText::new(format!("{prefix}{}", branch.name))
                    .size(10.5)
                    .color(if branch.current { RUN_GREEN } else { TEXT }),
            );
        }
    }
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Graph").strong().size(11.0));
        if ui
            .small_button("Show graph")
            .on_hover_text("Branch topology and parent relationships across merges")
            .clicked()
        {
            if let Err(message) = studio.open_git_graph() {
                studio.banner = Some(Banner::Error(message));
            }
        }
    });
    git_graph_window(ui, studio);
    if !studio.git_commits.is_empty() {
        ui.separator();
        ui.label(RichText::new("Recent commits").strong().size(11.0));
        for commit in &studio.git_commits {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(commit_row_text(
                        &commit.short,
                        &commit.author,
                        &commit.message,
                    ))
                    .size(10.5)
                    .color(TEXT),
                );
                if ui.small_button("Copy hash").clicked() {
                    copy_hash = Some(commit.hash.clone());
                }
            });
        }
    }
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Switch branch").strong().size(11.0));
        let branches = studio.git_branches.clone();
        egui::ComboBox::from_id_salt("switch-branch")
            .selected_text(if studio.branch_switch_target.is_empty() {
                "choose".to_string()
            } else {
                studio.branch_switch_target.clone()
            })
            .show_ui(ui, |ui| {
                for branch in &branches {
                    ui.selectable_value(
                        &mut studio.branch_switch_target,
                        branch.name.clone(),
                        format!(
                            "{}{}",
                            if branch.current { "* " } else { "" },
                            branch.name
                        ),
                    );
                }
            });
        if ui
            .small_button("Switch")
            .on_hover_text("Check out the chosen branch and keep unrelated edits")
            .clicked()
        {
            if let Err(message) = studio.run_branch_switch() {
                studio.banner = Some(Banner::Error(message));
            }
        }
    });
    if let Some(note) = studio.branch_switch_note.clone() {
        ui.label(RichText::new(note).size(10.0).color(MUTED));
    }
    // Commit history with files and refs, from one decorated log.
    let entries_id = ui.make_persistent_id("git-history-entries");
    let filter_id = ui.make_persistent_id("git-history-filter");
    let selected_id = ui.make_persistent_id("git-history-selected");
    let mut entries: Vec<crate::gitlog::CommitEntry> =
        ui.ctx().data(|data| data.get_temp(entries_id)).unwrap_or_default();
    let mut filter: crate::gitlog::Filter =
        ui.ctx().data(|data| data.get_temp(filter_id)).unwrap_or_default();
    let mut selected: Option<String> =
        ui.ctx().data(|data| data.get_temp(selected_id)).unwrap_or(None);
    let base_id = ui.make_persistent_id("git-history-base");
    let mut compare_base: Option<String> =
        ui.ctx().data(|data| data.get_temp(base_id)).unwrap_or(None);
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(RichText::new("History").strong().size(11.0));
        if ui.small_button("Load history").clicked() {
            match load_git_history(studio.project.as_deref()) {
                Ok(loaded) => {
                    entries = loaded;
                    selected = None;
                }
                Err(message) => studio.banner = Some(Banner::Error(message)),
            }
        }
        if ui
            .small_button("Cherry-pick╬ô├▓┬╝Γö£Γöñ╬ô├╢┬úΓö£┬║╬ô├╢┬╝Γö¼┬╝")
            .on_hover_text("Apply the selected commit onto the current branch")
            .clicked()
        {
            studio.open_cherry_pick(selected.as_deref().unwrap_or(""));
        }
        ui.label(
            RichText::new(format!("{} commit(s)", entries.len()))
                .size(10.0)
                .color(MUTED),
        );
    });
    cherry_pick_window(ui, studio);
    ui.horizontal(|ui| {
        if ui
            .small_button("Push…")
            .on_hover_text("Show the outgoing commits before pushing")
            .clicked()
        {
            studio.open_push_preview();
        }
        if let Some(note) = studio.push_note.clone() {
            ui.label(RichText::new(note).size(10.0).color(MUTED));
        }
    });
    push_window(ui, studio);
    ui.horizontal(|ui| {
        for (label, field) in [
            ("Path", &mut filter.path),
            ("Author", &mut filter.author),
            ("Branch", &mut filter.branch),
        ] {
            ui.label(RichText::new(label).size(10.0).color(MUTED));
            ui.add(
                egui::TextEdit::singleline(field.get_or_insert_with(String::new))
                    .desired_width(90.0),
            );
        }
    });
    ui.horizontal(|ui| {
        if ui.small_button("Changelists…").clicked() {
            studio.open_changelists();
        }
        if let Some(note) = studio.changelist_note.clone() {
            ui.label(RichText::new(note).size(10.0).color(MUTED));
        }
    });
    changelists_window(ui, studio);
    let matches: Vec<&crate::gitlog::CommitEntry> = crate::gitlog::filter(&entries, &filter);
    egui::ScrollArea::vertical()
        .id_salt("git-history")
        .max_height(140.0)
        .show(ui, |ui| {
            for entry in &matches {
                let label = format!(
                    "{} {} - {}",
                    entry.commit.short, entry.commit.author, entry.commit.message
                );
                let is_selected = selected.as_deref() == Some(entry.commit.hash.as_str());
                ui.horizontal(|ui| {
                    if ui.selectable_label(is_selected, label).clicked() {
                        selected = Some(entry.commit.hash.clone());
                    }
                    if ui.small_button("Base").clicked() {
                        compare_base = Some(entry.commit.hash.clone());
                    }
                });
            }
        });
    if let Some(base) = compare_base.clone() {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("Base {}", &base[..base.len().min(7)]))
                    .size(9.5)
                    .color(MUTED),
            );
            if ui.small_button("Clear").clicked() {
                compare_base = None;
            }
            if let Some(target) = &selected {
                if base != *target
                    && ui
                        .button("Compare")
                        .on_hover_text("Diff base..selected (path filter applies)")
                        .clicked()
                {
                    compare = Some((base.clone(), target.clone(), filter.path.clone()));
                }
            }
        });
    }
    if let Some(entry) = selected
        .as_ref()
        .and_then(|hash| entries.iter().find(|entry| &entry.commit.hash == hash))
    {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(&entry.commit.hash)
                    .monospace()
                    .size(9.5)
                    .color(MUTED),
            );
            if ui.small_button("Copy hash").clicked() {
                copy_hash = Some(entry.commit.hash.clone());
            }
        });
        ui.label(
            RichText::new(format!(
                "refs: {}",
                if entry.refs.is_empty() {
                    "-".to_string()
                } else {
                    entry.refs.join(", ")
                }
            ))
            .size(9.5)
            .color(MUTED),
        );
        // RS-696: parents of a merge commit, each with its tree.
        ui.horizontal(|ui| {
            if ui.small_button("Parents").clicked() {
                parents_request = Some(entry.commit.hash.clone());
            }
            if studio.commit_parents_hash == entry.commit.hash {
                ui.label(
                    RichText::new(format!("{} parent(s)", studio.commit_parents.len()))
                        .size(9.5)
                        .color(MUTED),
                );
            }
        });
        if studio.commit_parents_hash == entry.commit.hash {
            for parent in studio.commit_parents.clone() {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&parent.hash)
                            .monospace()
                            .size(9.5)
                            .color(MUTED),
                    );
                    ui.label(
                        RichText::new(format!("tree {}", parent.tree))
                            .monospace()
                            .size(9.5)
                            .color(MUTED),
                    );
                    if parent.differs {
                        ui.label(RichText::new("differs").size(9.0).color(WARNING));
                    }
                    if ui.small_button("Diff vs merge").clicked() {
                        parent_diff = Some((entry.commit.hash.clone(), parent.hash.clone()));
                    }
                });
            }
        }
        for file in &entry.files {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&file.status).monospace().size(10.0).color(ACCENT));
                if ui
                    .add(
                        egui::Label::new(
                            RichText::new(&file.path).size(10.5).color(TEXT).underline(),
                        )
                        .sense(egui::Sense::click()),
                    )
                    .clicked()
                {
                    open = Some(file.path.clone());
                }
            });
        }
    }
    ui.ctx().data_mut(|data| {
        data.insert_temp(entries_id, entries);
        data.insert_temp(filter_id, filter);
        data.insert_temp(selected_id, selected);
        data.insert_temp(base_id, compare_base);
    });
    if let Some(hash) = parents_request {
        studio.open_commit_parents(&hash);
    }
    if let Some((merge, parent)) = parent_diff {
        match studio.project.as_deref() {
            Some(project) => match compare_revisions(project, &merge, &parent, None) {
                Ok(view) => studio.diff_view = Some(view),
                Err(message) => studio.banner = Some(Banner::Error(message)),
            },
            None => {
                studio.banner = Some(Banner::Error("Open a project first.".to_string()))
            }
        }
    }
    if let Some(path) = untracked_diff {
        let full = project
            .clone()
            .map(|project| project.join(&path))
            .unwrap_or_else(|| PathBuf::from(&path));
        match std::fs::read_to_string(&full) {
            Ok(text) => {
                studio.diff_view = Some(crate::studio::DiffView {
                    title: format!("untracked - {path}"),
                    lines: untracked_diff_lines(&text),
                });
            }
            Err(error) => {
                studio.banner = Some(Banner::Error(format!("{path}: {error}")));
            }
        }
    }
    if let Some(path) = open {
        let full = project
            .map(|project| project.join(&path))
            .unwrap_or_else(|| PathBuf::from(&path));
        studio.open_at_line(&full, 1);
    }
    if let Some(path) = diff_request {
        if let Err(message) = studio.open_git_diff(&path) {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if let Some((base, target, path)) = compare {
        match studio.project.as_deref() {
            Some(project) => match compare_revisions(project, &base, &target, path.as_deref()) {
                Ok(view) => studio.diff_view = Some(view),
                Err(message) => studio.banner = Some(Banner::Error(message)),
            },
            None => {
                studio.banner = Some(Banner::Error("Open a project first.".to_string()))
            }
        }
    }
    if let Some(hash) = copy_hash {
        ui.ctx().copy_text(hash);
    }
    rebase_window(ui, studio);
}

/// RS-303: edit and run an interactive rebase plan.
fn rebase_window(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.rebase_open {
        return;
    }
    let mut close = false;
    let mut start = false;
    let mut recover: Option<&'static str> = None;
    egui::Window::new("Interactive Rebase")
        .collapsible(false)
        .resizable(true)
        .default_width(720.0)
        .show(ui.ctx(), |ui| {
            let output = studio.rebase_output.clone();
            let Some(plan) = studio.rebase_plan.as_mut() else {
                return;
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(plan.summary()).size(10.5).color(MUTED));
                if ui.small_button("▲").on_hover_text("Move up").clicked() {
                    plan.move_up();
                }
                if ui.small_button("▼").on_hover_text("Move down").clicked() {
                    plan.move_down();
                }
                if ui.small_button("Cycle op").clicked() {
                    if let Some(index) = plan.active() {
                        plan.cycle_op(index);
                    }
                }
            });
            let mut select = None;
            for (index, step) in plan.steps().iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(plan.active() == Some(index), format!("{:>2}", index + 1))
                        .clicked()
                    {
                        select = Some(index);
                    }
                    ui.label(RichText::new(step.commit.clone()).monospace().size(10.5));
                    ui.label(RichText::new(step.op.word()).size(10.5).color(MUTED));
                    ui.label(
                        RichText::new(step.message.lines().next().unwrap_or(""))
                            .size(10.5)
                            .color(TEXT),
                    );
                });
            }
            if let Some(index) = select {
                plan.select(index);
            }
            if let Some(index) = plan.active() {
                let (commit, op, mut message) = {
                    let step = &plan.steps()[index];
                    (step.commit.clone(), step.op, step.message.clone())
                };
                if matches!(
                    op,
                    crate::interactiverebase::Op::Reword | crate::interactiverebase::Op::Squash
                ) {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("Message for {commit}"))
                            .size(10.5)
                            .color(MUTED),
                    );
                    if ui
                        .add(
                            egui::TextEdit::multiline(&mut message)
                                .desired_rows(2)
                                .desired_width(f32::INFINITY),
                        )
                        .changed()
                    {
                        plan.set_message(index, &message);
                    }
                }
            }
            let problems = plan.problems();
            for problem in &problems {
                ui.label(RichText::new(problem).size(10.0).color(WARNING));
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(problems.is_empty() && !plan.steps().is_empty(), egui::Button::new("Start Rebase"))
                    .clicked()
                {
                    start = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
            if !output.is_empty() {
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("rebase-output")
                    .max_height(180.0)
                    .show(ui, |ui| {
                        ui.label(RichText::new(&output).monospace().size(10.0));
                    });
                ui.horizontal(|ui| {
                    if ui.button("Continue").clicked() {
                        recover = Some("continue");
                    }
                    if ui.button("Skip").clicked() {
                        recover = Some("skip");
                    }
                    if ui.button("Abort").clicked() {
                        recover = Some("abort");
                    }
                });
            }
        });
    if start {
        if let Err(message) = studio.run_rebase() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if let Some(action) = recover {
        if let Err(message) = studio.rebase_recover(action) {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.rebase_open = false;
        studio.rebase_plan = None;
        studio.rebase_output.clear();
    }
}

/// Run the decorated history log (hidden) and parse it into commit entries.
fn load_git_history(
    project: Option<&std::path::Path>,
) -> Result<Vec<crate::gitlog::CommitEntry>, String> {
    let project = project.ok_or_else(|| "Open a project first.".to_string())?;
    let mut command = std::process::Command::new("git");
    command
        .arg("log")
        .arg("--decorate")
        .arg("--name-status")
        .current_dir(project);
    crate::processext::hide_window(&mut command);
    let output = command
        .output()
        .map_err(|error| format!("Could not run git: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git log failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(parse_commit_entries(&String::from_utf8_lossy(
        &output.stdout,
    )))
}

/// Cherry-pick (RS-308): pick a commit, show conflicts, continue or abort.
fn cherry_pick_window(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.cherry_open {
        return;
    }
    let mut open = true;
    let mut pick = false;
    let mut abort = false;
    let mut cont = false;
    let mut resolve: Option<String> = None;
    egui::Window::new("Cherry-pick")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(480.0)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Commit").size(10.5).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.cherry_session.commit)
                        .id(ui.make_persistent_id("cherry-commit"))
                        .desired_width(220.0)
                        .hint_text("abc1234 or HEAD~1"),
                );
                let ready = !studio.cherry_session.commit.trim().is_empty()
                    && !studio.cherry_session.in_progress;
                if ui
                    .add_enabled(ready, egui::Button::new("Cherry-pick"))
                    .clicked()
                {
                    pick = true;
                }
            });
            ui.label(
                RichText::new(studio.cherry_session.status_line())
                    .size(10.5)
                    .color(MUTED),
            );
            if studio.cherry_session.in_progress {
                ui.label(
                    RichText::new(studio.cherry_session.abort_hint())
                        .size(10.0)
                        .color(MUTED),
                );
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            studio.cherry_session.can_continue(),
                            egui::Button::new("Continue"),
                        )
                        .clicked()
                    {
                        cont = true;
                    }
                    if ui
                        .add_enabled(
                            studio.cherry_session.can_abort(),
                            egui::Button::new("Abort"),
                        )
                        .clicked()
                    {
                        abort = true;
                    }
                });
                for conflict in &studio.cherry_session.conflicts {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(conflict).size(10.5).color(ERROR));
                        if ui.small_button("Resolved").clicked() {
                            resolve = Some(conflict.clone());
                        }
                    });
                }
            }
            if !studio.cherry_session.output.is_empty() {
                egui::ScrollArea::vertical()
                    .id_salt("cherry-output")
                    .max_height(180.0)
                    .show(ui, |ui| {
                        for line in &studio.cherry_session.output {
                            ui.label(
                                RichText::new(line).monospace().size(10.0).color(TEXT),
                            );
                        }
                    });
            }
        });
    if pick {
        if let Err(message) = studio.run_cherry_pick() {
            studio.cherry_session.output.push(message);
        }
    }
    if let Some(conflict) = resolve {
        studio.cherry_session.resolve(&conflict);
    }
    if cont {
        if let Err(message) = studio.continue_cherry_pick() {
            studio.cherry_session.output.push(message);
        }
    }
    if abort {
        if let Err(message) = studio.abort_cherry_pick() {
            studio.cherry_session.output.push(message);
        }
    }
    if !open {
        studio.cherry_open = false;
    }
}

/// Parse `git log --decorate --name-status` into commit entries.
///
/// The medium format gives one `commit <hash> (<refs>)` header, an `Author:`
/// and `Date:` line, the indented subject and then tab-separated name-status
/// rows until the next header.
fn parse_commit_entries(text: &str) -> Vec<crate::gitlog::CommitEntry> {
    use crate::gitlog::{parse_name_status, parse_refs, Commit, CommitEntry};

    let mut entries: Vec<CommitEntry> = Vec::new();
    let mut current: Option<CommitEntry> = None;
    let mut in_files = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("commit ") {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            let hash = rest.split_whitespace().next().unwrap_or("").to_string();
            current = Some(CommitEntry {
                commit: Commit {
                    short: hash.chars().take(7).collect(),
                    hash,
                    author: String::new(),
                    date: String::new(),
                    message: String::new(),
                },
                files: Vec::new(),
                refs: parse_refs(line),
            });
            in_files = false;
            continue;
        }
        let Some(entry) = current.as_mut() else {
            continue;
        };
        if let Some(rest) = line.strip_prefix("Author: ") {
            entry.commit.author = rest
                .split('<')
                .next()
                .unwrap_or(rest)
                .trim()
                .to_string();
        } else if let Some(rest) = line.strip_prefix("Date:") {
            entry.commit.date = rest.trim().to_string();
        } else if line.trim().is_empty() {
            if !entry.commit.message.is_empty() {
                in_files = true;
            }
        } else if let Some(message) = line.strip_prefix("    ") {
            if !in_files && entry.commit.message.is_empty() && !message.trim().is_empty() {
                entry.commit.message = message.trim().to_string();
            }
        } else if in_files {
            if let Some((status, _)) = line.split_once('\t') {
                if !status.is_empty()
                    && status
                        .chars()
                        .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit())
                {
                    entry.files.extend(parse_name_status(line));
                }
            }
        }
    }
    if let Some(entry) = current {
        entries.push(entry);
    }
    entries
}

/// Git graph (RS-310): branch topology and parent relationships.
fn git_graph_window(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.git_graph_open {
        return;
    }
    let mut open = true;
    let mut selected: Option<String> = None;
    let topology = studio.git_topology.clone();
    egui::Window::new("Git Graph")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new(topology.summary()).size(10.5).color(MUTED));
            egui::ScrollArea::vertical()
                .id_salt("git-graph-rows")
                .max_height(300.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for commit in &studio.git_graph {
                        let active = studio.git_graph_selected.as_deref()
                            == Some(commit.hash.as_str());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&commit.graph)
                                    .monospace()
                                    .size(11.0)
                                    .color(ACCENT),
                            );
                            if ui
                                .selectable_label(
                                    active,
                                    RichText::new(&commit.hash).monospace().size(10.5),
                                )
                                .clicked()
                            {
                                selected = Some(commit.hash.clone());
                            }
                            let refs = crate::gitgraph::pretty_refs(commit);
                            if !refs.is_empty() {
                                ui.label(RichText::new(refs).size(9.5).color(RUN_GREEN));
                            }
                            ui.label(RichText::new(&commit.subject).size(10.5).color(TEXT));
                        });
                    }
                });
            if let Some(hash) = studio.git_graph_selected.clone() {
                ui.separator();
                ui.label(
                    RichText::new(format!("Selected {hash}"))
                        .size(11.0)
                        .strong(),
                );
                for (label, value) in [
                    ("parents", topology.parents(&hash).join(", ")),
                    ("children", topology.children(&hash).join(", ")),
                    (
                        "depth / merge",
                        format!(
                            "{} / {}",
                            topology.depth(&hash),
                            topology.is_merge(&hash)
                        ),
                    ),
                ] {
                    ui.label(
                        RichText::new(format!(
                            "{label}: {}",
                            if value.is_empty() { "-" } else { value.as_str() }
                        ))
                        .size(10.0)
                        .color(MUTED),
                    );
                }
            }
        });
    if let Some(hash) = selected {
        studio.git_graph_selected = Some(hash);
    }
    if !open {
        studio.git_graph_open = false;
    }
}

/// Diff lines for an untracked file: every line is an insertion.
fn untracked_diff_lines(text: &str) -> Vec<crate::diff::DiffLine> {
    text.lines()
        .enumerate()
        .map(|(index, line)| crate::diff::DiffLine {
            kind: crate::diff::DiffKind::Insert,
            text: line.to_string(),
            left_line: None,
            right_line: Some(index + 1),
        })
        .collect()
}

/// Changelists (RS-681): named lists of uncommitted files, submit one.
fn changelists_window(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.changelists_open {
        return;
    }
    let mut open = true;
    let mut activate: Option<String> = None;
    let mut remove: Option<String> = None;
    let mut submit: Option<String> = None;
    let mut assign: Option<(String, String)> = None;
    let lists = studio.changelists.clone();
    let changed: Vec<String> = studio.git_files.iter().map(|file| file.path.clone()).collect();
    egui::Window::new("Changelists")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(520.0)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(crate::changelist::summary(&lists))
                    .size(10.5)
                    .color(MUTED),
            );
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut studio.changelist_name)
                        .id(ui.make_persistent_id("changelist-name"))
                        .desired_width(140.0)
                        .hint_text("new list"),
                );
                if ui.small_button("Create").clicked() {
                    if let Err(message) = studio.create_changelist() {
                        studio.changelist_note = Some(message);
                    }
                }
            });
            for list in &lists {
                ui.horizontal(|ui| {
                    let marker = if list.active { "* " } else { "  " };
                    ui.label(
                        RichText::new(format!(
                            "{marker}[{}] {} file(s)",
                            list.name,
                            list.files.len()
                        ))
                        .size(11.0)
                        .color(if list.active { RUN_GREEN } else { TEXT }),
                    );
                    if ui.small_button("Active").clicked() {
                        activate = Some(list.name.clone());
                    }
                    if ui
                        .add_enabled(!list.files.is_empty(), egui::Button::new("Submit"))
                        .clicked()
                    {
                        submit = Some(list.name.clone());
                    }
                    if ui.small_button("Drop").clicked() {
                        remove = Some(list.name.clone());
                    }
                });
                for file in &list.files {
                    ui.label(
                        RichText::new(format!("    {file}"))
                            .monospace()
                            .size(10.0)
                            .color(MUTED),
                    );
                }
            }
            ui.separator();
            let pending = crate::changelist::unassigned(&lists, &changed);
            ui.label(
                RichText::new(format!("{} unassigned changed file(s)", pending.len()))
                    .size(10.5)
                    .color(MUTED),
            );
            for file in &pending {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(file).monospace().size(10.0).color(TEXT));
                    for list in &lists {
                        if ui.small_button(format!("-> {}", list.name)).clicked() {
                            assign = Some((list.name.clone(), file.clone()));
                        }
                    }
                });
            }
            if let Some(note) = studio.changelist_note.clone() {
                ui.label(RichText::new(note).size(10.5).color(MUTED));
            }
        });
    if let Some(name) = activate {
        let _ = studio.activate_changelist(&name);
    }
    if let Some(name) = remove {
        let _ = studio.remove_changelist(&name);
    }
    if let Some((list, file)) = assign {
        if let Err(message) = studio.assign_changelist_file(&list, &file) {
            studio.changelist_note = Some(message);
        }
    }
    if let Some(name) = submit {
        if let Err(message) = studio.submit_changelist(&name) {
            studio.changelist_note = Some(message);
        }
    }
    if !open {
        studio.changelists_open = false;
    }
}

/// One commit row: `short author - message`.
fn commit_row_text(short: &str, author: &str, message: &str) -> String {
    format!("{short} {author} - {message}")
}

/// Resource shrinker report (RS-525): load `resources.txt` and explain why a
/// resource survived.
fn shrink_report_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.shrink_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Shrinker report")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(520.0)
        .show(ui.ctx(), |ui| {
            if ui.button("Open report...").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Shrinker report", &["txt"])
                    .pick_file()
                {
                    if let Err(message) = studio.load_shrink_report(&path) {
                        studio.banner = Some(Banner::Error(message));
                    }
                }
            }
            ui.horizontal(|ui| {
                ui.label("Resource");
                ui.text_edit_singleline(&mut studio.shrink_query);
            });
            ui.separator();
            ui.label(egui::RichText::new(studio.shrink_explain()).monospace());
        });
    if !open {
        studio.shrink_open = false;
    }
}

/// Push preview (RS-314): outgoing commits before `git push`.
fn push_window(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.push_open {
        return;
    }
    let Some(preview) = studio.push_preview.clone() else {
        studio.push_open = false;
        return;
    };
    let mut open = true;
    let mut run = false;
    egui::Window::new("Push Preview")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(460.0)
        .show(ui.ctx(), |ui| {
            for row in crate::pushpreview::display(&preview) {
                ui.label(RichText::new(row).monospace().size(10.5).color(TEXT));
            }
            if crate::pushpreview::needs_pull(&preview) {
                ui.label(
                    RichText::new("The remote has newer commits: pull or rebase first.")
                        .size(10.5)
                        .color(ERROR),
                );
            }
            ui.checkbox(&mut studio.push_force, "Force with lease");
            if studio.push_force {
                ui.label(
                    RichText::new(
                        "--force-with-lease refuses to overwrite commits pushed meanwhile.",
                    )
                    .size(10.0)
                    .color(MUTED),
                );
            }
            ui.horizontal(|ui| {
                let ready = !preview.remote.is_empty() && !preview.branch.is_empty();
                if ui.add_enabled(ready, egui::Button::new("Push")).clicked() {
                    run = true;
                }
                if let Some(note) = studio.push_note.clone() {
                    ui.label(RichText::new(note).size(10.0).color(MUTED));
                }
            });
        });
    if run {
        if let Err(message) = studio.run_push() {
            studio.push_note = Some(message);
        }
    }
    if !open {
        studio.push_open = false;
    }
}

/// Run a hidden `git diff base target` and open it as a diff view.
fn compare_revisions(
    project: &std::path::Path,
    base: &str,
    target: &str,
    path: Option<&str>,
) -> Result<crate::studio::DiffView, String> {
    let mut command = std::process::Command::new("git");
    command
        .arg("diff")
        .arg("--no-color")
        .arg(base)
        .arg(target);
    if let Some(path) = path.filter(|path| !path.trim().is_empty()) {
        command.arg("--").arg(path);
    }
    command.current_dir(project);
    crate::processext::hide_window(&mut command);
    let output = command
        .output()
        .map_err(|error| format!("Could not run git: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git diff failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let lines = diff_lines_from_patch(&String::from_utf8_lossy(&output.stdout));
    if lines.is_empty() {
        return Err("No changes between those revisions.".to_string());
    }
    Ok(crate::studio::DiffView {
        title: format!("{}..{}", &base[..base.len().min(7)], &target[..target.len().min(7)]),
        lines,
    })
}

/// Fetch (RS-313): update remote-tracking refs without touching files.
fn fetch_window(ui: &mut egui::Ui, studio: &mut Studio) {
    if studio.fetch_session.is_none() {
        return;
    }
    let mut open = true;
    let mut run = false;
    let remotes = studio
        .fetch_session
        .as_ref()
        .map(|session| session.remotes.clone())
        .unwrap_or_default();
    let mut selected = studio
        .fetch_session
        .as_ref()
        .map(|session| session.selected.clone())
        .unwrap_or_default();
    egui::Window::new("Fetch Remotes")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(380.0)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Updates remote-tracking refs only; working files stay untouched.")
                    .size(10.0)
                    .color(MUTED),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Remote").size(10.5).color(MUTED));
                egui::ComboBox::from_id_salt("fetch-remote")
                    .selected_text(if selected.is_empty() {
                        "none".to_string()
                    } else {
                        selected.clone()
                    })
                    .show_ui(ui, |ui| {
                        for remote in &remotes {
                            ui.selectable_value(
                                &mut selected,
                                remote.name.clone(),
                                format!("{} ({})", remote.name, remote.url),
                            );
                        }
                    });
                if ui
                    .add_enabled(!remotes.is_empty(), egui::Button::new("Fetch"))
                    .clicked()
                {
                    run = true;
                }
            });
            if let Some(note) = studio.fetch_note.clone() {
                ui.label(RichText::new(note).size(10.5).color(MUTED));
            }
        });
    if let Some(session) = studio.fetch_session.as_mut() {
        session.selected = selected;
    }
    if run {
        if let Err(message) = studio.run_fetch() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if !open {
        studio.fetch_session = None;
    }
}

/// Flatten a unified patch into diff-viewer lines.
fn diff_lines_from_patch(text: &str) -> Vec<crate::diff::DiffLine> {
    let mut lines = Vec::new();
    for file in crate::patchparser::parse(text) {
        for hunk in &file.hunks {
            for line in &hunk.lines {
                let (kind, text) = match line {
                    crate::patchparser::PatchLine::Context(text) => {
                        (crate::diff::DiffKind::Equal, text)
                    }
                    crate::patchparser::PatchLine::Add(text) => {
                        (crate::diff::DiffKind::Insert, text)
                    }
                    crate::patchparser::PatchLine::Remove(text) => {
                        (crate::diff::DiffKind::Delete, text)
                    }
                };
                lines.push(crate::diff::DiffLine {
                    kind,
                    text: text.clone(),
                    left_line: None,
                    right_line: None,
                });
            }
        }
    }
    lines
}

/// Git patch creation (RS-682): export a multi-file change and verify it.
fn patch_create_window(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.patch_create_open {
        return;
    }
    let mut open = true;
    let mut verify = false;
    let mut copy = false;
    egui::Window::new("Create Patch")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(720.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            if let Some(note) = studio.patch_note.clone() {
                ui.label(RichText::new(note).size(10.5).color(MUTED));
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!studio.patch_text.is_empty(), egui::Button::new("Verify"))
                    .on_hover_text("Replay the patch against the captured clean texts")
                    .clicked()
                {
                    verify = true;
                }
                if ui
                    .add_enabled(!studio.patch_text.is_empty(), egui::Button::new("Copy"))
                    .clicked()
                {
                    copy = true;
                }
            });
            egui::ScrollArea::both()
                .id_salt("patch-text")
                .max_height(420.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for line in studio.patch_text.lines() {
                        let color = match line.chars().next() {
                            Some('+') if !line.starts_with("+++") => RUN_GREEN,
                            Some('-') if !line.starts_with("---") => ERROR,
                            Some('@') => ACCENT,
                            _ => TEXT,
                        };
                        ui.label(RichText::new(line).monospace().size(10.5).color(color));
                    }
                });
        });
    if verify {
        if let Err(message) = studio.verify_patch() {
            studio.patch_note = Some(message);
        }
    }
    if copy {
        ui.ctx().copy_text(studio.patch_text.clone());
    }
    if !open {
        studio.patch_create_open = false;
    }
}

/// Render spaces and tabs visibly for the diff viewer.
fn visible_whitespace(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            ' ' => '·',
            '\t' => '→',
            other => other,
        })
        .collect()
}

/// Drop delete/insert runs whose non-whitespace content is unchanged.
fn ignore_whitespace_changes(
    lines: &[crate::diff::DiffLine],
) -> Vec<crate::diff::DiffLine> {
    use crate::diff::DiffKind;

    let mut out = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        if lines[index].kind == DiffKind::Equal {
            out.push(lines[index].clone());
            index += 1;
            continue;
        }
        let start = index;
        while index < lines.len() && lines[index].kind == DiffKind::Delete {
            index += 1;
        }
        let removed = &lines[start..index];
        let insert_start = index;
        while index < lines.len() && lines[index].kind == DiffKind::Insert {
            index += 1;
        }
        let added = &lines[insert_start..index];
        if removed.is_empty() || added.is_empty() {
            // Not a replacement pair: keep it as it is.
            out.extend_from_slice(&lines[start..index]);
            continue;
        }
        let squeeze = |line: &crate::diff::DiffLine| {
            line.text.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let before: Vec<String> = removed.iter().map(squeeze).collect();
        let after: Vec<String> = added.iter().map(squeeze).collect();
        if before != after {
            out.extend_from_slice(&lines[start..index]);
        }
    }
    out
}

/// Running Devices: the selected device plus Android navigation controls.
/// Display density override: plan, apply and restore for the selected device.
fn density_override_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.density_open {
        return;
    }
    let mut plan = false;
    let mut apply = false;
    let mut restore = false;
    let mut close = false;
    egui::Window::new("Display Density")
        .collapsible(false)
        .resizable(true)
        .default_width(620.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Device").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.density_serial).desired_width(200.0),
                );
                ui.label(RichText::new("Density").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.density_target)
                        .hint_text("420")
                        .desired_width(80.0),
                );
            });
            if !studio.density_state_text.is_empty() {
                ui.label(
                    RichText::new(&studio.density_state_text)
                        .monospace()
                        .size(10.0)
                        .color(MUTED),
                );
            }
            if !studio.density_message.is_empty() {
                ui.label(RichText::new(&studio.density_message).size(11.0));
            }
            if let Some(plan) = &studio.density_plan {
                for (label, command) in [("Apply", &plan.apply), ("Restore", &plan.restore)] {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(label).size(10.5).color(MUTED));
                        ui.label(RichText::new(command).monospace().size(10.0));
                    });
                }
            }
            ui.horizontal(|ui| {
                if ui.button("Read and plan").clicked() {
                    plan = true;
                }
                if ui
                    .add_enabled(studio.density_plan.is_some(), egui::Button::new("Apply"))
                    .clicked()
                {
                    apply = true;
                }
                if ui
                    .add_enabled(studio.density_plan.is_some(), egui::Button::new("Restore"))
                    .clicked()
                {
                    restore = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if plan {
        studio.plan_density_override();
    }
    if apply {
        if let Err(error) = studio.apply_density_override() {
            studio.density_message = error;
        }
    }
    if restore {
        if let Err(error) = studio.restore_density_override() {
            studio.density_message = error;
        }
    }
    if close {
        studio.density_open = false;
    }
}

fn running_devices_view(ui: &mut egui::Ui, studio: &mut Studio) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(studio.device_label()).size(11.5).color(BRIGHT));
        if let Some(serial) = studio.selected_device.clone() {
            ui.label(RichText::new(serial).size(10.5).color(MUTED));
        }
    });
    ui.separator();
    let mut action: Option<&str> = None;
    let mut users = false;
    let mut screenshot = false;
    let mut version = false;
    let mut mirror = false;
    let mut embedded_toggle = false;
    let mut density = false;
    ui.horizontal(|ui| {
        if ui
            .small_button("Home")
            .on_hover_text("KEYCODE_HOME")
            .clicked()
        {
            action = Some("HOME");
        }
        if ui
            .small_button("Back")
            .on_hover_text("KEYCODE_BACK")
            .clicked()
        {
            action = Some("BACK");
        }
        if ui
            .small_button("Recents")
            .on_hover_text("KEYCODE_APP_SWITCH")
            .clicked()
        {
            action = Some("APP_SWITCH");
        }
        ui.separator();
        if ui.small_button("Vol -").clicked() {
            action = Some("VOLUME_DOWN");
        }
        if ui.small_button("Vol +").clicked() {
            action = Some("VOLUME_UP");
        }
        if ui
            .small_button("Density")
            .on_hover_text("Override display density and restore it")
            .clicked()
        {
            density = true;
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
        if ui
            .small_button("Version")
            .on_hover_text("Compare the installed package version with a fixture")
            .clicked()
        {
            version = true;
        }
    });
    if let Some(code) = action {
        if let Err(message) = studio.device_key_named(code) {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if density {
        studio.open_density_override();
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
    if version {
        studio.open_package_version();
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
        if ui
            .small_button("Users")
            .on_hover_text("Choose a device user for package queries")
            .clicked()
        {
            users = true;
        }
    });
    if users {
        studio.open_device_users();
    }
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
///
/// Pointer gestures and key presses are routed to the selected serial through
/// the mirror's public input API.
fn embedded_view(ui: &mut egui::Ui, studio: &mut Studio) {
    let (sized, device) = {
        let Some(frame) = studio.mirror_frame.as_ref() else {
            return;
        };
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [frame.width, frame.height],
            &frame.rgba,
        );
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
        (
            egui::load::SizedTexture::new(handle.id(), size),
            (frame.width as u32, frame.height as u32),
        )
    };
    let response = ui.add(
        egui::Image::new(sized).sense(egui::Sense::click_and_drag()),
    );
    studio.mirror_view = (response.rect.width(), response.rect.height());
    studio.mirror_device = device;

    // Touch / drag gestures go to the selected serial.
    if let Some(phase) = mirror_phase(
        response.drag_started(),
        response.dragged(),
        response.drag_stopped(),
    ) {
        if let Some(pointer) = response.interact_pointer_pos() {
            let position = mirror_input_position(response.rect, pointer);
            if let Err(message) = studio.forward_mirror_input(position, phase) {
                studio.banner = Some(Banner::Error(message));
            }
        }
    }

    // Key presses go to the same serial while the mirrored view has focus.
    if response.has_focus() {
        let keys: Vec<egui::Key> = ui.input(|input| {
            input
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::Key {
                        key, pressed: true, ..
                    } => Some(*key),
                    _ => None,
                })
                .collect()
        });
        for key in keys {
            if let Some(name) = mirror_key_name(key) {
                if let Err(message) = studio.device_key_named(name) {
                    studio.banner = Some(Banner::Error(message));
                }
            }
        }
    }
}

/// Pointer phase for one drag interaction.
fn mirror_phase(
    started: bool,
    dragged: bool,
    stopped: bool,
) -> Option<crate::studio::MirrorPointerPhase> {
    use crate::studio::MirrorPointerPhase;
    if started {
        Some(MirrorPointerPhase::Down)
    } else if dragged {
        Some(MirrorPointerPhase::Move)
    } else if stopped {
        Some(MirrorPointerPhase::Up)
    } else {
        None
    }
}

/// Pointer position inside the painted view, clamped to it.
fn mirror_input_position(rect: egui::Rect, pointer: egui::Pos2) -> (f32, f32) {
    let offset = pointer - rect.min;
    (
        offset.x.clamp(0.0, rect.width()),
        offset.y.clamp(0.0, rect.height()),
    )
}

/// Android key name for one egui key, when the mirror can forward it.
fn mirror_key_name(key: egui::Key) -> Option<&'static str> {
    Some(match key {
        egui::Key::Escape => "BACK",
        egui::Key::Enter => "ENTER",
        egui::Key::Backspace => "DEL",
        egui::Key::ArrowUp => "DPAD_UP",
        egui::Key::ArrowDown => "DPAD_DOWN",
        egui::Key::ArrowLeft => "DPAD_LEFT",
        egui::Key::ArrowRight => "DPAD_RIGHT",
        egui::Key::Home => "HOME",
        egui::Key::Space => "DPAD_CENTER",
        egui::Key::MediaPlayPause => "MEDIA_PLAY_PAUSE",
        _ => return None,
    })
}

/// Preview: the active layout XML rendered as a phone-sized box tree.
fn layout_preview_view(ui: &mut egui::Ui, studio: &mut Studio) {
    let Some(doc) = studio.doc() else {
        ui.label(RichText::new("Open an XML layout file.").size(11.0).color(MUTED));
        return;
    };
    let extension = doc.extension();
    let text = doc.text.clone();
    // CSV gets a table view here; the layout preview is XML-specific.
    if extension == "csv" {
        let table = crate::csvtable::parse_csv(&text);
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Grid::new("csv-preview").striped(true).show(ui, |ui| {
                    for header in &table.headers {
                        ui.label(RichText::new(header).size(11.0).strong().color(BRIGHT));
                    }
                    ui.end_row();
                    for row in &table.rows {
                        for cell in row {
                            ui.label(RichText::new(cell).size(11.0).color(TEXT));
                        }
                        ui.end_row();
                    }
                });
            });
        return;
    }
    // .env files show their expanded values.
    if doc.file_name() == ".env" {
        let entries = crate::dotenv::parse(&text);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for entry in &entries {
                    ui.label(
                        RichText::new(format!(
                            "{} = {}",
                            entry.key,
                            crate::dotenv::expand(&entry.value, &entries)
                        ))
                        .size(10.5)
                        .color(TEXT),
                    );
                }
            });
        return;
    }
    // ProGuard rule files get a parsed summary.
    if doc.file_name().ends_with("proguard-rules.pro") || extension == "pro" {
        let (keep, dontwarn, other) = crate::proguardparse::summarize(&text);
        let rules = crate::proguardparse::parse(&text);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.label(
                    RichText::new(format!(
                        "{keep} keep, {dontwarn} dontwarn, {other} other directives"
                    ))
                    .size(11.5)
                    .color(BRIGHT),
                );
                ui.separator();
                for rule in &rules {
                    let directive = if rule.keep { "-keep" } else { "-rule" };
                    ui.label(
                        RichText::new(format!(
                            "{directive} {}   (line {})",
                            rule.classes.join(", "),
                            rule.line
                        ))
                        .size(10.5)
                        .color(TEXT),
                    );
                }
            });
        return;
    }
    if extension != "xml" {
        ui.label(
            RichText::new("Open an XML layout or CSV file to preview it.")
                .size(11.0)
                .color(MUTED),
        );
        return;
    }
    // styles.xml gets a resolved view instead of a box preview.
    if doc.file_name() == "styles.xml" {
        let styles = crate::styleparser::parse_styles(&text);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for style in &styles {
                    ui.label(RichText::new(&style.name).strong().size(12.0).color(BRIGHT));
                    for (key, value) in crate::styleparser::resolved_items(&styles, &style.name) {
                        ui.label(
                            RichText::new(format!("  {key} = {value}")).size(10.5).color(TEXT),
                        );
                    }
                    ui.add_space(4.0);
                }
            });
        return;
    }
    // The manifest gets its summary instead of a box preview.
    if doc.file_name() == "AndroidManifest.xml" {
        let manifest = crate::manifestinfo::parse(&text);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.label(
                    RichText::new(crate::manifestinfo::summary(&manifest))
                        .size(11.5)
                        .color(BRIGHT),
                );
                ui.separator();
                if !manifest.permissions.is_empty() {
                    ui.label(RichText::new("Permissions").strong().size(11.0));
                    for permission in &manifest.permissions {
                        ui.label(RichText::new(permission).size(10.5).color(TEXT));
                    }
                }
                if !manifest.activities.is_empty() {
                    ui.label(RichText::new("Activities").strong().size(11.0));
                    for activity in &manifest.activities {
                        ui.label(RichText::new(activity).size(10.5).color(TEXT));
                    }
                }
            });
        return;
    }
    // Gradle files show their android block settings.
    if doc.file_name().starts_with("build.gradle") {
        let assignments = crate::gradleparser::android_block(&text);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.label(RichText::new("android {}").strong().size(12.0).color(BRIGHT));
                if assignments.is_empty() {
                    ui.label(RichText::new("No android block").size(11.0).color(MUTED));
                }
                for assignment in &assignments {
                    ui.label(
                        RichText::new(format!(
                            "{} = {}   (line {})",
                            assignment.key, assignment.value, assignment.line
                        ))
                        .size(10.5)
                        .color(TEXT),
                    );
                }
            });
        return;
    }
    let root = crate::layout_preview::parse_layout(&text);
    // A phone-ish canvas in dp; the preview scales to the panel.
    let (screen_width, screen_height) = (360u32, 800u32);
    let density_dpi = 420u32; // Pixel_10a
    ui.label(
        RichText::new(format!(
            "{}x{} dp · {} dpi ({}), {}x{} px",
            screen_width,
            screen_height,
            density_dpi,
            crate::density::bucket(density_dpi),
            crate::density::dp_to_px(screen_width as f32, density_dpi) as u32,
            crate::density::dp_to_px(screen_height as f32, density_dpi) as u32,
        ))
        .size(9.5)
        .color(MUTED),
    );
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
    // RS-766: a finished background build is announced politely, without
    // taking focus or moving the caret. The text stays in egui memory so the
    // live region below changes exactly once per finished run.
    let announce_id = ui.make_persistent_id("task-announcement");
    let phase_id = ui.make_persistent_id("task-announcement-phase");
    let phase = studio.run.as_ref().map(|run| run.phase);
    let previous: Option<RunPhase> = ui.ctx().data(|data| data.get_temp(phase_id));
    if previous == Some(RunPhase::Running)
        && matches!(phase, Some(RunPhase::Succeeded | RunPhase::Failed))
    {
        if let Some(run) = &studio.run {
            let event = crate::a11ybackground::TaskEvent {
                name: run.task.clone(),
                status: if run.phase == RunPhase::Succeeded {
                    "succeeded"
                } else {
                    "failed"
                }
                .to_string(),
                duration_ms: run
                    .started
                    .map(|started| started.elapsed().as_millis() as u64)
                    .unwrap_or(0),
            };
            ui.ctx().data_mut(|data| {
                data.insert_temp(announce_id, crate::a11ybackground::announcement(&event))
            });
        }
    }
    ui.ctx()
        .data_mut(|data| data.insert_temp(phase_id, phase));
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
                ui.separator();
                // Readiness is tracked separately for each subsystem, so an
                // unavailable provider never looks like a failed sync.
                let attached = studio.selected_device.as_ref().is_some_and(|serial| {
                    studio.devices.iter().any(|device| &device.serial == serial)
                });
                let provider_status = studio.lsp_status();
                let chips = [
                    sync_readiness(&studio.sync),
                    index_readiness(
                        studio.symbol_index_scanned,
                        studio.search_symbols().len(),
                    ),
                    provider_readiness(studio.lsp.is_some(), provider_status.as_deref()),
                    device_readiness(
                        studio.devices_loaded,
                        studio.devices.len(),
                        studio.selected_device.as_deref(),
                        attached,
                        studio.device_error.as_deref(),
                    ),
                ];
                for (text, color) in chips {
                    ui.label(RichText::new(text).size(9.5).color(color));
                }
                if let Some(text) = ui
                    .ctx()
                    .data(|data| data.get_temp::<String>(announce_id))
                {
                    let response = ui.label(RichText::new(text).size(9.5).color(MUTED));
                    ui.ctx().accesskit_node_builder(response.id, |node| {
                        node.set_live(egui::accesskit::Live::Polite);
                    });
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
                                crate::selectionhighlight::symbol_usages(&doc.text, doc.caret);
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
                        ui.label(
                            RichText::new(crate::encoding::label(doc.encoding))
                                .size(10.5)
                                .color(MUTED),
                        );
                        ui.label(
                            RichText::new(crate::mime::for_path(&doc.path.to_string_lossy()))
                                .size(10.5)
                                .color(MUTED),
                        );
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
}

/// Readiness chip for Gradle sync.
fn sync_readiness(state: &crate::studio::SyncState) -> (String, Color32) {
    use crate::studio::SyncState;
    match state {
        SyncState::Never => ("Sync: not run".to_string(), MUTED),
        SyncState::Running { .. } => ("Sync: running".to_string(), ACCENT),
        SyncState::Ready { .. } => ("Sync: ready".to_string(), RUN_GREEN),
        SyncState::Failed { .. } => ("Sync: failed".to_string(), ERROR),
        SyncState::Canceled { .. } => ("Sync: canceled".to_string(), WARNING),
    }
}

/// Readiness chip for the symbol index.
fn index_readiness(scanned: bool, symbols: usize) -> (String, Color32) {
    if !scanned {
        // A never-built and an invalidated index look the same from outside.
        ("Index: stale".to_string(), WARNING)
    } else if symbols == 0 {
        ("Index: empty".to_string(), MUTED)
    } else {
        (format!("Index: {symbols} symbol(s)"), RUN_GREEN)
    }
}

/// Readiness chip for the Kotlin provider.
fn provider_readiness(running: bool, status: Option<&str>) -> (String, Color32) {
    if running {
        let text = status.unwrap_or("Kotlin LSP");
        (format!("Provider: {text}"), RUN_GREEN)
    } else if let Some(error) = status {
        (format!("Provider: {error}"), ERROR)
    } else {
        ("Provider: off".to_string(), MUTED)
    }
}

/// Readiness chip for device selection; `attached` is false for a stale serial.
fn device_readiness(
    loaded: bool,
    devices: usize,
    selected: Option<&str>,
    attached: bool,
    error: Option<&str>,
) -> (String, Color32) {
    if let Some(error) = error {
        return (format!("Device: {error}"), ERROR);
    }
    if !loaded {
        return ("Device: unknown".to_string(), MUTED);
    }
    match selected {
        Some(serial) if attached => (format!("Device: {serial}"), RUN_GREEN),
        Some(serial) => (format!("Device: {serial} (stale)"), WARNING),
        None if devices == 0 => ("Device: none".to_string(), WARNING),
        None => (format!("Device: {devices} available"), ACCENT),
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
                            if named_close_button(ui, "Close file").clicked() {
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
    let crumbs = studio.breadcrumb_crumbs();
    let mut jump: Option<(String, usize)> = None;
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
                    if last {
                        ui.label(RichText::new(&crumb.label).size(10.0).color(TEXT));
                    } else if ui
                        .add(
                            egui::Label::new(
                                RichText::new(&crumb.label).size(10.0).color(MUTED),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text(crumb
                            .target
                            .as_ref()
                            .map(|(path, _)| path.clone())
                            .unwrap_or_default())
                        .clicked()
                    {
                        jump = crumb.target.clone();
                    }
                }
            });
        });
    if let Some((path, line)) = jump {
        studio.open_at_line(&PathBuf::from(path), line);
    }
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
                ui.checkbox(&mut studio.find.whole_words, RichText::new("W").size(11.0))
                    .on_hover_text("Whole words");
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
                    if named_close_button(ui, "Close find").clicked() {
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
                    ui.checkbox(
                        &mut studio.find.preserve_case,
                        RichText::new("Case").size(10.0),
                    )
                    .on_hover_text("Keep each occurrence's capitalization");
                });
            }
        });
}

/// Create style from view attributes (RS-527): moves the selected view's
/// attributes into a style and shows the rewritten tag.
fn style_preview_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.style_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Create style")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(520.0)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label("Style name");
                ui.text_edit_singleline(&mut studio.style_name);
            });
            ui.separator();
            let Some((style, _, report)) = studio.style_preview() else {
                ui.label("Select a view with attributes in a layout.");
                return;
            };
            for line in report {
                ui.label(egui::RichText::new(line).monospace().size(10.0));
            }
            if ui.button("Copy style XML").clicked() {
                ui.ctx().copy_text(style.clone());
            }
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(style).monospace().size(10.0));
                });
        });
    if !open {
        studio.style_open = false;
    }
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

/// Source-text size in points after dividing out the workbench zoom, so
/// enlarging menus and tool panels never changes the editor font (RS-771).
fn editor_font_points(size: f32, workbench_zoom: f32) -> f32 {
    if workbench_zoom > 0.0 {
        size / workbench_zoom
    } else {
        size
    }
}

fn editor_body(ui: &mut egui::Ui, studio: &mut Studio) {
    // Workbench zoom scales every point size in egui; dividing it back out
    // keeps the source text at the size configured in the editor settings.
    let editor_font = editor_font_points(studio.editor_settings.font_size, ui.ctx().zoom_factor());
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
    let gutter_width = 14.0 + digits as f32 * 7.5 + 12.0;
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

    // Matching bracket under the caret, highlighted with the same painter.
    let bracket_marks: Vec<usize> = studio
        .doc()
        .and_then(|doc| {
            crate::bracketmatch::matching_bracket(&doc.text, doc.caret)
                .map(|target| vec![doc.caret, target])
        })
        .unwrap_or_default();

    // RS-080: occurrences of the symbol under the caret in this document.
    let usage_marks: Vec<(usize, usize)> = studio
        .doc()
        .map(|doc| usage_ranges(&doc.text, doc.caret))
        .unwrap_or_default();

    // Breakpoints for the active file, for the gutter dots.
    let breakpoints: Vec<usize> = studio
        .doc()
        .map(|doc| studio.breakpoints_for(&doc.path))
        .unwrap_or_default();
    // Per-line coverage of the active file, when a JaCoCo report is loaded.
    // Paths match by package suffix, and a report from another revision is
    // flagged instead of painted blindly.
    let (coverage_marks, coverage_stale): (Vec<String>, bool) = studio
        .doc()
        .map(|doc| {
            let file = studio.coverage_marks_for(
                &doc.path.display().to_string(),
                doc.text.lines().count().max(1),
            );
            (file.marks, file.stale)
        })
        .unwrap_or_default();
    // Runnable test/main markers for the gutter run action, enabled only for
    // test sources.
    let gutter_markers: Vec<(usize, &'static str)> = studio
        .doc()
        .map(|doc| gutter_run_rows(&doc.text))
        .unwrap_or_default();
    // RS-458: method boundaries drawn above each declaration after the first.
    let method_separators: Vec<usize> = studio.method_separator_lines();
    let run_path = active_path.display().to_string();
    let doc_is_test = crate::testpair::is_test(&run_path);

    if coverage_stale {
        ui.label(
            RichText::new("Coverage report may be from another revision")
                .size(10.5)
                .color(WARNING),
        );
    }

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
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                // Covered/missed lines get a thin left strip,
                                // like the coverage view in Android Studio.
                                if let Some(color) = coverage_marks
                                    .get(line - 1)
                                    .and_then(|mark| coverage_color(mark))
                                {
                                    let strip = egui::Rect::from_min_size(
                                        egui::pos2(ui.cursor().left(), ui.cursor().top()),
                                        egui::vec2(3.0, row_height),
                                    );
                                    ui.painter().rect_filled(strip, 0.0, color);
                                }
                                if let Some(swatch) = color_swatches.get(&(line - 1)) {
                                    let response =
                                        ui.label(RichText::new("  ").background_color(*swatch));
                                    let name = color_name(*swatch);
                                    response.widget_info(move || {
                                        egui::WidgetInfo::labeled(
                                            egui::accesskit::Role::Image,
                                            true,
                                            &name,
                                        )
                                    });
                                }
                                let has_breakpoint = breakpoints.contains(&line);
                                let (dot, response) = ui.allocate_exact_size(
                                    egui::vec2(10.0, row_height),
                                    egui::Sense::click(),
                                );
                                response.widget_info(move || {
                                    egui::WidgetInfo::labeled(
                                        egui::accesskit::Role::Button,
                                        true,
                                        format!(
                                            "Breakpoint on line {line}: {}",
                                            if has_breakpoint { "set" } else { "not set" }
                                        ),
                                    )
                                });
                                if has_breakpoint {
                                    ui.painter().circle_filled(dot.center(), 4.0, ERROR);
                                }
                                if response.clicked() {
                                    studio.toggle_breakpoint_at_line(line);
                                }
                                ui.label(
                                    RichText::new(line.to_string())
                                        .monospace()
                                        .size(editor_font)
                                        .color(color),
                                );
                                if let Some((_, icon_text)) =
                                    gutter_markers.iter().find(|(marker_line, _)| *marker_line == line)
                                {
                                    let icon = RichText::new(*icon_text)
                                        .monospace()
                                        .size(9.0)
                                        .color(if doc_is_test { RUN_GREEN } else { MUTED });
                                    let response = ui.add(
                                        egui::Label::new(icon).sense(if doc_is_test {
                                            egui::Sense::click()
                                        } else {
                                            egui::Sense::hover()
                                        }),
                                    );
                                    if doc_is_test
                                        && response.on_hover_text("Run this test").clicked()
                                    {
                                        match studio.run_test_file(&run_path) {
                                            Ok(()) => {
                                                studio.banner = Some(Banner::Info(format!(
                                                    "Launched tests for {run_path}"
                                                )))
                                            }
                                            Err(message) => {
                                                studio.banner = Some(Banner::Error(message))
                                            }
                                        }
                                    }
                                }
                            });
                        }
                    },
                );

                ui.add_space(6.0);

                // Tokenise incrementally: only the lines changed since the
                // last frame are re-scanned, and the editor reuses the rest.
                studio.refresh_highlight();
                let extension = studio.doc().map(|d| d.extension()).unwrap_or_default();
                let highlight_tokens = studio.highlight_tokens.clone();
                let mut layouter =
                    move |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, _wrap: f32| {
                        let job = crate::highlight::layout_tokens(
                            &highlight_tokens,
                            buffer.as_str(),
                            &extension,
                            font.clone(),
                        );
                        ui.ctx().fonts_mut(|f| f.layout_job(job))
                    };

                let mut ctrl_click: Option<usize> = None;
                let (editor_id, buffer_path, buffer_name, cursor_now, _caret_range, typed) = {
                    let doc = studio.doc_mut().unwrap();
                    let buffer_name = doc.file_name();
                    let buffer_path = doc.path.clone();
                    let editor_id = egui::Id::unique(("code-editor", &buffer_path));
                    let output = egui::TextEdit::multiline(&mut doc.text)
                        .id(editor_id)
                        .code_editor()
                        .frame(egui::Frame::NONE)
                        .desired_width(if soft_wrap {
                            ui.available_width()
                        } else {
                            f32::INFINITY
                        })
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
                    for (start, end) in &usage_marks {
                        paint_underline(
                            ui,
                            &output.galley,
                            output.galley_pos,
                            *start,
                            *end,
                            crate::lsp::Severity::Hint,
                        );
                    }
                    // RS-458: a thin ruler above every method after the first.
                    // Soft wrap breaks the line-to-row mapping, so only paint
                    // when each source line is one row.
                    if !soft_wrap {
                        let width = output.response.response.rect.width();
                        for line in &method_separators {
                            let y = output.galley_pos.y + row_height * (*line as f32 - 1.0);
                            ui.painter().line_segment(
                                [
                                    egui::pos2(output.galley_pos.x, y),
                                    egui::pos2(output.galley_pos.x + width, y),
                                ],
                                egui::Stroke::new(1.0, BORDER),
                            );
                        }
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
                    let typed = doc.record_typed_change(before, after);
                    if let Some((primary, secondary)) = caret_range {
                        doc.set_caret(primary, secondary);
                    }
                    (editor_id, buffer_path, buffer_name, cursor_now, caret_range, typed)
                };
                let _ = buffer_name;
                // Feed the frame's edit to the macro recorder (no-op unless recording).
                studio.capture_macro_step();
                // Typing this frame may have changed the buffer; the server
                // only hears about real changes.
                studio.lsp_did_change(&buffer_path);
                if typed {
                    // Typing is what Go to Last Edit returns to.
                    studio.note_edit_location();
                }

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
    let semantic = studio.lsp.is_some();
    egui::Window::new(if semantic {
        "Usages"
    } else {
        "Usages (local text search)"
    })
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(if semantic {
                    format!("{} usages", references.len())
                } else {
                    format!(
                        "{} matches: no language server, scope-filtered text search",
                        references.len()
                    )
                })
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

/// Override Members (Ctrl+O): pick inherited members and insert typed
/// overrides into the class body.
fn generate_overrides_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.generate_overrides_open {
        return;
    }
    let mut apply = false;
    let mut close = false;
    egui::Window::new("Override Members")
        .collapsible(false)
        .resizable(false)
        .default_width(620.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for (index, member) in studio.generate_overrides_members.iter().enumerate() {
                        let mut checked = studio
                            .generate_overrides_selected
                            .get(index)
                            .copied()
                            .unwrap_or(false);
                        let label = format!("{}  [{}]", member.signature, member.origin);
                        if ui.checkbox(&mut checked, label).changed() {
                            if let Some(slot) = studio.generate_overrides_selected.get_mut(index) {
                                *slot = checked;
                            }
                        }
                    }
                });
            ui.horizontal(|ui| {
                if ui.button("Generate").clicked() {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if apply {
        if let Err(message) = studio.apply_generate_overrides() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.generate_overrides_open = false;
    }
}

/// Implement Methods (Ctrl+I): pick abstract members and insert stubs.
fn implement_members_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.implement_members_open {
        return;
    }
    let mut apply = false;
    let mut close = false;
    egui::Window::new("Implement Members")
        .collapsible(false)
        .resizable(false)
        .default_width(620.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for (index, member) in studio.implement_members_members.iter().enumerate() {
                        let mut checked = studio
                            .implement_members_selected
                            .get(index)
                            .copied()
                            .unwrap_or(false);
                        let label = format!("{}  [{}]", member.signature, member.kind);
                        if ui.checkbox(&mut checked, label).changed() {
                            if let Some(slot) = studio.implement_members_selected.get_mut(index) {
                                *slot = checked;
                            }
                        }
                    }
                });
            ui.horizontal(|ui| {
                if ui.button("Implement").clicked() {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if apply {
        if let Err(message) = studio.apply_implement_members() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.implement_members_open = false;
    }
}

/// File History (RS-316): revisions affecting the active file.
fn file_history_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.file_history_open {
        return;
    }
    let mut open = true;
    let mut copy_request: Option<String> = None;
    egui::Window::new(format!("File History - {}", studio.file_history_title))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            if studio.file_history_commits.is_empty() {
                ui.label(
                    RichText::new("No revisions found for this file.")
                        .size(11.0)
                        .color(MUTED),
                );
            }
            egui::ScrollArea::vertical()
                .id_salt("file-history")
                .max_height(360.0)
                .show(ui, |ui| {
                    for commit in &studio.file_history_commits {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&commit.short)
                                    .monospace()
                                    .size(10.5)
                                    .color(ACCENT),
                            );
                            ui.label(RichText::new(&commit.author).size(10.5).color(MUTED));
                            ui.label(RichText::new(&commit.message).size(10.5));
                            // RS-695: the complete file at this revision.
                            if ui
                                .small_button("Copy Contents")
                                .on_hover_text("Copy the whole file, including lines deleted locally")
                                .clicked()
                            {
                                copy_request = Some(commit.hash.clone());
                            }
                        });
                        ui.add_space(2.0);
                    }
                });
        });
    if let Some(hash) = copy_request {
        match studio.file_contents_at(&hash) {
            Ok(text) => ui.ctx().copy_text(text),
            Err(message) => studio.banner = Some(Banner::Error(message)),
        }
    }
    if !open {
        studio.file_history_open = false;
    }
}

/// Auto Import prompt: several types share the short name, so the user picks.
fn auto_import_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.auto_import_open {
        return;
    }
    let symbol = studio.auto_import_symbol.clone();
    let labels = crate::autoimport::prompt(&studio.auto_import_candidates);
    let mut chosen = None;
    let mut close = false;
    egui::Window::new(format!("Import {symbol}"))
        .collapsible(false)
        .resizable(false)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            for (index, label) in labels.iter().enumerate() {
                if ui.selectable_label(false, label).clicked() {
                    chosen = Some(index);
                }
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
        });
    if let Some(index) = chosen {
        studio.apply_auto_import(index);
    } else if close {
        studio.auto_import_open = false;
    }
}

/// Gradle JDK selector: which Java installation runs the wrapper.
/// New Build Type: derive one from an existing type and assemble it.
fn build_type_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.buildtype_open {
        return;
    }
    let mut preview = false;
    let mut run = false;
    let mut close = false;
    egui::Window::new("New Build Type")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("build.gradle(.kts)").size(11.0).color(MUTED));
            ui.add(
                egui::TextEdit::multiline(&mut studio.buildtype_script)
                    .code_editor()
                    .desired_rows(10)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Name").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.buildtype_name)
                        .hint_text("staging")
                        .desired_width(120.0),
                );
                ui.label(RichText::new("Derive from").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.buildtype_base).desired_width(120.0),
                );
            });
            if let Some(error) = &studio.buildtype_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if !studio.buildtype_preview.is_empty() {
                ui.label(RichText::new("Preview").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::multiline(&mut studio.buildtype_preview)
                        .code_editor()
                        .desired_rows(10)
                        .desired_width(f32::INFINITY),
                );
                ui.label(
                    RichText::new(studio.build_type_task())
                        .monospace()
                        .size(10.5)
                        .color(MUTED),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Preview").clicked() {
                    preview = true;
                }
                if ui
                    .add_enabled(
                        !studio.buildtype_preview.is_empty(),
                        egui::Button::new("Run assemble task"),
                    )
                    .clicked()
                {
                    run = true;
                }
                if ui.button("Copy script").clicked() {
                    ui.ctx().copy_text(studio.buildtype_preview.clone());
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_build_type();
    }
    if run {
        if let Err(error) = studio.run_build_type_task() {
            studio.buildtype_error = Some(error);
        }
    }
    if close {
        studio.buildtype_open = false;
    }
}

fn gradle_jdk_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.gradle_jdk_open {
        return;
    }
    let mut apply = false;
    let mut close = false;
    egui::Window::new("Gradle JDK")
        .collapsible(false)
        .resizable(false)
        .default_width(520.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            match &studio.gradle_jdk_choice {
                Some(choice) => {
                    ui.label(
                        RichText::new(crate::gradlejdk::describe(choice))
                            .size(11.5)
                            .strong(),
                    );
                    ui.label(
                        RichText::new(format!(
                            "source: {}   path: {}",
                            choice.source, choice.path
                        ))
                        .size(10.5)
                        .color(MUTED),
                    );
                }
                None => {
                    ui.label(
                        RichText::new(
                            "No JDK found. Set JAVA_HOME or org.gradle.java.home in gradle.properties.",
                        )
                        .size(11.0)
                        .color(ERROR),
                    );
                }
            }
            if let Some(version) = &studio.gradle_jdk_wrapper {
                ui.label(
                    RichText::new(format!("Gradle wrapper {version}"))
                        .size(10.5)
                        .color(MUTED),
                );
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(RichText::new("Gradle JDK").size(11.0).color(MUTED));
                let combo = egui::ComboBox::from_id_salt("gradle-jdk-choice")
                    .width(400.0)
                    .selected_text(if studio.gradle_jdk_chosen.is_empty() {
                        "Clear (use JAVA_HOME)".to_string()
                    } else {
                        studio.gradle_jdk_chosen.clone()
                    })
                    .show_ui(ui, |ui| {
                        for option in &studio.gradle_jdk_options {
                            let label = if option.current {
                                format!("{}  (current)", option.path)
                            } else {
                                option.path.clone()
                            };
                            ui.selectable_value(
                                &mut studio.gradle_jdk_chosen,
                                option.path.clone(),
                                label,
                            );
                        }
                        ui.selectable_value(
                            &mut studio.gradle_jdk_chosen,
                            String::new(),
                            "Clear (use JAVA_HOME)",
                        );
                    });
                combo.response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::accesskit::Role::ComboBox,
                        true,
                        "Gradle JDK selector",
                    )
                });
            });
            ui.horizontal(|ui| {
                if ui.button("Apply").clicked() {
                    apply = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if apply {
        if let Err(message) = studio.apply_gradle_jdk() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.gradle_jdk_open = false;
    }
}

/// Built Artifact: the APKs for the active variant, with Reveal.
/// Signed release artifact: plan, commands and signature verification.
fn signing_wizard_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.signing_open {
        return;
    }
    let mut plan = false;
    let mut verify = false;
    let mut run = false;
    let mut close = false;
    egui::Window::new("Signed Release Artifact")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(
                    "Signing configuration (storeFile=..., storePassword=..., keyAlias=..., keyPassword=...)",
                )
                .size(11.0)
                .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.signing_config_text)
                    .code_editor()
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Module").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.signing_module)
                        .hint_text("app")
                        .desired_width(120.0),
                );
            });
            if let Some(steps) = &studio.signing_plan {
                for (label, command) in [
                    ("Block", &steps.block),
                    ("Build", &steps.build),
                    ("Output", &steps.output),
                    ("Verify", &steps.verify),
                    ("Keystore", &steps.keystore),
                ] {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(label).size(10.5).color(MUTED));
                        ui.label(RichText::new(command).monospace().size(10.0));
                        if ui.small_button("Copy").clicked() {
                            ui.ctx().copy_text(command.clone());
                        }
                    });
                }
            }
            if !studio.signing_message.is_empty() {
                ui.label(RichText::new(&studio.signing_message).size(11.0));
            }
            ui.label(
                RichText::new("apksigner verify output")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.signing_verify_output)
                    .code_editor()
                    .desired_rows(4)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                if ui.button("Plan").clicked() {
                    plan = true;
                }
                if ui.button("Verify signature").clicked() {
                    verify = true;
                }
                if ui
                    .add_enabled(studio.signing_plan.is_some(), egui::Button::new("Run build"))
                    .clicked()
                {
                    run = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if plan {
        studio.plan_signing();
    }
    if verify {
        studio.verify_signing_output();
    }
    if run {
        if let Err(error) = studio.run_signing_build() {
            studio.signing_message = error;
        }
    }
    if close {
        studio.signing_open = false;
    }
}

fn artifact_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.artifact_open {
        return;
    }
    let artifacts = studio.artifacts.clone();
    let mut reveal: Option<String> = None;
    let mut close = false;
    let mut r8 = false;
    egui::Window::new("Built Artifacts")
        .collapsible(false)
        .resizable(false)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            for artifact in &artifacts {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(crate::builtartifact::display(artifact))
                            .monospace()
                            .size(10.5),
                    );
                    if ui.small_button("Reveal").clicked() {
                        reveal = Some(artifact.path.clone());
                    }
                });
            }
            if ui.button("R8 mapping").clicked() {
                r8 = true;
            }
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if r8 {
        studio.open_r8_mapping();
    }
    if let Some(path) = reveal {
        let (program, args) = crate::pathactions::explorer_command(std::path::Path::new(&path));
        let _ = std::process::Command::new(program).args(args).spawn();
    }
    if close {
        studio.artifact_open = false;
    }
}

/// One merged-manifest element; attribute tooltips name their origin.
fn manifest_element_ui(ui: &mut egui::Ui, element: &crate::manifestmerge::Element) {
    egui::CollapsingHeader::new(RichText::new(&element.tag).monospace().size(11.0))
        .default_open(element.tag == "manifest" || element.tag == "application")
        .show(ui, |ui| {
            for attribute in &element.attributes {
                ui.label(
                    RichText::new(format!("{} = \"{}\"", attribute.name, attribute.value))
                        .monospace()
                        .size(10.5),
                )
                .on_hover_text(format!("from {}", attribute.origin));
            }
            for child in &element.children {
                manifest_element_ui(ui, child);
            }
        });
}

/// Binary manifest inspection: decode the shipped AndroidManifest.xml.
fn manifest_inspector_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.manifest_inspect_open {
        return;
    }
    let mut inspect = false;
    let mut close = false;
    egui::Window::new("Binary Manifest")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Manifest path").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.manifest_inspect_source)
                        .hint_text("...\\intermediates\\merged_manifest\\...\\AndroidManifest.xml")
                        .desired_width(f32::INFINITY),
                );
            });
            if !studio.manifest_inspect_message.is_empty() {
                ui.label(RichText::new(&studio.manifest_inspect_message).size(11.0));
            }
            if !studio.manifest_inspect_text.is_empty() {
                ui.label(RichText::new("Decoded").size(11.0).color(MUTED));
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(&studio.manifest_inspect_text)
                                .monospace()
                                .size(10.0),
                        );
                    });
            }
            ui.horizontal(|ui| {
                if ui.button("Inspect").clicked() {
                    inspect = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if inspect {
        studio.inspect_manifest();
    }
    if close {
        studio.manifest_inspect_open = false;
    }
}

/// Merged Manifest: the variant's final manifest with attribute origins.
/// Device ABIs: parse getprop output and show it in the reported order.
fn abi_list_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.abilist_open {
        return;
    }
    let mut refresh = false;
    let mut close = false;
    egui::Window::new("Device ABIs")
        .collapsible(false)
        .resizable(true)
        .default_width(600.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(studio.abi_list_command())
                        .monospace()
                        .size(9.5)
                        .color(MUTED),
                );
                if ui.small_button("Copy").clicked() {
                    ui.ctx().copy_text(studio.abi_list_command());
                }
            });
            ui.label(RichText::new("getprop output").size(11.0).color(MUTED));
            ui.add(
                egui::TextEdit::multiline(&mut studio.abilist_props)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
            if !studio.abilist_message.is_empty() {
                ui.label(
                    RichText::new(&studio.abilist_message)
                        .monospace()
                        .size(10.5),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Read ABIs").clicked() {
                    refresh = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if refresh {
        studio.refresh_abi_list();
    }
    if close {
        studio.abilist_open = false;
    }
}

fn merged_manifest_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.manifest_merge_open {
        return;
    }
    let merged = studio.merged_manifest.clone();
    let conflicts = studio.manifest_conflicts.clone();
    let mut close = false;
    egui::Window::new("Merged Manifest")
        .collapsible(false)
        .resizable(true)
        .default_width(720.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            if !conflicts.is_empty() {
                ui.label(
                    RichText::new(format!("{} attribute conflict(s)", conflicts.len()))
                        .size(11.0)
                        .color(ERROR),
                );
                for (name, values) in &conflicts {
                    ui.label(
                        RichText::new(format!("{name}: {}", values.join(" | ")))
                            .monospace()
                            .size(10.0),
                    );
                }
                ui.separator();
            }
            egui::ScrollArea::vertical()
                .id_salt("merged-manifest")
                .max_height(420.0)
                .show(ui, |ui| {
                    if let Some(merged) = &merged {
                        manifest_element_ui(ui, merged);
                    }
                });
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if close {
        studio.manifest_merge_open = false;
    }
}

/// Vector Asset Studio: paste SVG artwork and write a vector drawable.
/// Foreground service fixture: start it and verify notification and state.
fn foreground_service_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.fgservice_open {
        return;
    }
    let mut start = false;
    let mut verify = false;
    let mut close = false;
    egui::Window::new("Foreground Service Fixture")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Package").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.fgservice_package)
                        .hint_text("com.example.fixture")
                        .desired_width(220.0),
                );
                ui.label(RichText::new("Service").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.fgservice_service)
                        .hint_text(".FixtureService")
                        .desired_width(180.0),
                );
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Target SDK").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.fgservice_target_sdk)
                        .desired_width(60.0),
                );
                ui.checkbox(
                    &mut studio.fgservice_has_type,
                    RichText::new("Declares a foreground service type").size(10.5),
                );
            });
            if !studio.fgservice_message.is_empty() {
                egui::ScrollArea::vertical()
                    .max_height(120.0)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(&studio.fgservice_message)
                                .monospace()
                                .size(9.5),
                        );
                    });
            }
            ui.collapsing(RichText::new("Dumps").size(10.5), |ui| {
                ui.label(RichText::new("dumpsys notification --noredact").size(10.0).color(MUTED));
                ui.add(
                    egui::TextEdit::multiline(&mut studio.fgservice_notification_dump)
                        .code_editor()
                        .desired_rows(4)
                        .desired_width(f32::INFINITY),
                );
                ui.label(RichText::new("dumpsys activity services").size(10.0).color(MUTED));
                ui.add(
                    egui::TextEdit::multiline(&mut studio.fgservice_service_dump)
                        .code_editor()
                        .desired_rows(4)
                        .desired_width(f32::INFINITY),
                );
            });
            ui.horizontal(|ui| {
                if ui.button("Start and verify").clicked() {
                    start = true;
                }
                if ui.button("Verify dumps").clicked() {
                    verify = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if start {
        if let Err(error) = studio.start_foreground_service() {
            studio.fgservice_message = error;
        }
    }
    if verify {
        studio.verify_foreground_service();
    }
    if close {
        studio.fgservice_open = false;
    }
}

fn vector_asset_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.vector_asset_open {
        return;
    }
    let mut generate = false;
    let mut close = false;
    egui::Window::new("Vector Asset Studio")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                let caption = ui.label(RichText::new("Name").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.vector_asset_name)
                        .desired_width(220.0),
                )
                .labelled_by(caption.id);
            });
            let svg_caption = ui.label(RichText::new("SVG artwork").size(11.0).color(MUTED));
            ui.add(
                egui::TextEdit::multiline(&mut studio.vector_asset_svg)
                    .desired_rows(12)
                    .code_editor()
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(svg_caption.id);
            ui.horizontal(|ui| {
                if ui.button("Generate…").clicked() {
                    generate = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if generate {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Android drawable", &["xml"])
            .set_file_name(&studio.vector_asset_name)
            .save_file()
        {
            if let Err(message) = studio.save_vector_asset(&path) {
                studio.banner = Some(Banner::Error(message));
            }
        }
    }
    if close {
        studio.vector_asset_open = false;
    }
}

/// Translations editor: one row per string key, one editable cell per locale.
fn translations_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.translations_open {
        return;
    }
    let mut save = false;
    let mut close = false;
    egui::Window::new("Translations Editor")
        .collapsible(false)
        .resizable(true)
        .default_width(760.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Filter locale").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.translation_filter)
                        .desired_width(160.0)
                        .hint_text("de"),
                );
            });
            // Missing keys for the locale the filter selects, one row each, with
            // the translations that do exist so a key can be filled in context.
            let locales = crate::translations::locales(&studio.translation_table);
            let filter = studio.translation_filter.trim().to_lowercase();
            let selected_locale = if filter.is_empty() {
                String::new()
            } else {
                locales
                    .iter()
                    .find(|locale| {
                        locale.eq_ignore_ascii_case(&filter)
                            || locale.to_lowercase().contains(&filter)
                    })
                    .cloned()
                    .unwrap_or_default()
            };
            let locale_label = if selected_locale.is_empty() {
                "default".to_string()
            } else {
                selected_locale.clone()
            };
            let missing =
                crate::translations::filter_missing(&studio.translation_table, &selected_locale);
            if missing.is_empty() {
                ui.label(
                    RichText::new(format!("No missing keys for {locale_label}"))
                        .size(10.0)
                        .color(MUTED),
                );
            } else {
                ui.label(
                    RichText::new(format!(
                        "Missing {} key(s) for {locale_label}",
                        missing.len()
                    ))
                    .size(10.0)
                    .color(ERROR),
                );
                egui::ScrollArea::vertical()
                    .id_salt("translations-missing")
                    .max_height(120.0)
                    .show(ui, |ui| {
                        for row in &missing {
                            let existing = row
                                .values
                                .iter()
                                .filter(|(code, value)| {
                                    !value.is_empty() && code != &selected_locale
                                })
                                .map(|(code, value)| {
                                    format!(
                                        "{}={value}",
                                        if code.is_empty() { "default" } else { code }
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join("  ");
                            ui.label(
                                RichText::new(format!("{}  {existing}", row.key))
                                    .monospace()
                                    .size(10.0)
                                    .color(MUTED),
                            );
                        }
                    });
            }
            egui::ScrollArea::both()
                .id_salt("translations-table")
                .max_height(460.0)
                .show(ui, |ui| {
                    // The default column stays visible next to the filtered
                    // language, so a translation can be read beside its source.
                    let visible = crate::translations::visible_locales(
                        &studio.translation_table,
                        &studio.translation_filter,
                    );
                    for row_index in 0..studio.translation_table.len() {
                        let key = studio.translation_table[row_index].key.clone();
                        let columns = studio.translation_table[row_index].values.len();
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&key)
                                    .monospace()
                                    .size(10.5)
                                    .strong(),
                            );
                            for column in 0..columns {
                                let locale =
                                    studio.translation_table[row_index].values[column].0.clone();
                                if !visible.contains(&locale) {
                                    continue;
                                }
                                ui.label(
                                    RichText::new(if locale.is_empty() {
                                        "default".to_string()
                                    } else {
                                        locale.clone()
                                    })
                                    .size(9.5)
                                    .color(MUTED),
                                );
                                let edit = ui.add(
                                    egui::TextEdit::singleline(
                                        &mut studio.translation_table[row_index].values[column].1,
                                    )
                                    .desired_width(130.0),
                                );
                                // A bare locale label is ambiguous for screen
                                // readers, so name the field with key + locale.
                                edit.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::accesskit::Role::TextInput,
                                        true,
                                        format!(
                                            "{key} {}",
                                            if locale.is_empty() { "default" } else { &locale }
                                        ),
                                    )
                                });
                            }
                        });
                    }
                });
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    save = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if save {
        if let Err(message) = studio.save_translations() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.translations_open = false;
    }
}

/// Widget Palette: search and insert a widget at the caret.
fn widget_palette_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.widget_palette_open {
        return;
    }
    let mut chosen: Option<String> = None;
    let mut close = false;
    egui::Window::new("Widget Palette")
        .collapsible(false)
        .resizable(false)
        .default_width(520.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                let caption = ui.label(RichText::new("Search").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.widget_palette_query)
                        .desired_width(240.0),
                )
                .labelled_by(caption.id);
            });
            let catalog = crate::widgetpalette::catalog();
            let filtered = crate::widgetpalette::filter(&catalog, &studio.widget_palette_query);
            egui::ScrollArea::vertical()
                .id_salt("widget-palette")
                .max_height(360.0)
                .show(ui, |ui| {
                    for (group, widgets) in crate::widgetpalette::groups(&filtered) {
                        egui::CollapsingHeader::new(
                            RichText::new(group).strong().size(11.0),
                        )
                        .default_open(true)
                        .show(ui, |ui| {
                            for widget in widgets {
                                if ui
                                    .selectable_label(false, &widget.name)
                                    .on_hover_text(&widget.description)
                                    .clicked()
                                {
                                    chosen = Some(widget.tag.clone());
                                }
                            }
                        });
                    }
                });
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if let Some(tag) = chosen {
        if let Err(message) = studio.insert_widget(&tag) {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.widget_palette_open = false;
    }
}

/// ConstraintLayout anchors (RS-123): add a constraint from the selected view
/// and show the solved positions.
fn constraint_editor_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.constraints_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Constraint anchors")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(380.0)
        .show(ui.ctx(), |ui| {
            ui.label("Selected view -> target. Sides: start, end, top, bottom.");
            egui::Grid::new("constraint-editor-grid")
                .num_columns(2)
                .show(ui, |ui| {
                    ui.label("View side");
                    ui.text_edit_singleline(&mut studio.constraint_side);
                    ui.end_row();
                    ui.label("Target");
                    ui.text_edit_singleline(&mut studio.constraint_target);
                    ui.end_row();
                    ui.label("Target side");
                    ui.text_edit_singleline(&mut studio.constraint_target_side);
                    ui.end_row();
                    ui.label("Margin (dp)");
                    ui.text_edit_singleline(&mut studio.constraint_margin);
                    ui.end_row();
                });
            if ui.button("Add constraint").clicked() {
                let target = studio.constraint_target.clone();
                let side = studio.constraint_side.clone();
                let target_side = studio.constraint_target_side.clone();
                let margin = studio.constraint_margin.trim().parse().unwrap_or(0.0);
                match studio.add_constraint(&target, &side, &target_side, margin) {
                    Ok(()) => studio.banner = Some(Banner::Info("Constraint added.".to_string())),
                    Err(message) => studio.banner = Some(Banner::Error(message)),
                }
            }
            ui.separator();
            let positions = studio.constraint_positions();
            if positions.is_empty() {
                ui.label("No constrained views in this layout.");
            }
            for (id, left, top, right, bottom) in positions {
                ui.label(format!("{id}: ({left}, {top}) - ({right}, {bottom})"));
            }
        });
    if !open {
        studio.constraints_open = false;
    }
}

/// Guidelines and Barriers: helpers in the active layout.
fn guidelines_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.guidelines_open {
        return;
    }
    let mut add = false;
    let mut close = false;
    egui::Window::new("Guidelines and Barriers")
        .collapsible(false)
        .resizable(false)
        .default_width(500.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            if studio.guidelines.is_empty() {
                ui.label(
                    RichText::new("No guidelines in this layout.")
                        .size(11.0)
                        .color(MUTED),
                );
            } else {
                for guideline in &studio.guidelines {
                    ui.label(
                        RichText::new(format!(
                            "{}  {}  {}",
                            guideline.id, guideline.orientation, guideline.position
                        ))
                        .monospace()
                        .size(10.5),
                    );
                }
            }
            ui.separator();
            field_row(ui, "Id", &mut studio.guideline_id, "guideline");
            field_row(ui, "Orientation", &mut studio.guideline_orientation, "vertical");
            field_row(ui, "Position", &mut studio.guideline_position, "50%");
            ui.horizontal(|ui| {
                if ui.button("Add").clicked() {
                    add = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if add {
        if let Err(message) = studio.add_guideline() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.guidelines_open = false;
    }
}

/// Layout validation grid (RS-124): the active layout against the screen
/// matrix, with clipping per configuration.
fn validation_grid_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.validation_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Layout validation")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(420.0)
        .show(ui.ctx(), |ui| {
            if ui.button("Refresh").clicked() {
                let report = studio.layout_validation_summary();
                studio.validation_report = report;
            }
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(&studio.validation_report).monospace());
                });
        });
    if !open {
        studio.validation_open = false;
    }
}

/// Extract String Resource: name the selection and declare it in strings.xml.
fn extract_string_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.extract_string_open {
        return;
    }
    let mut extract = false;
    let mut close = false;
    egui::Window::new("Extract String Resource")
        .collapsible(false)
        .resizable(false)
        .default_width(380.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            field_row(ui, "Name", &mut studio.extract_string_key, "app_name");
            ui.horizontal(|ui| {
                if ui.button("Extract").clicked() {
                    extract = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if extract {
        if let Err(message) = studio.apply_extract_string() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.extract_string_open = false;
    }
}

/// Launcher Icon: adaptive foreground/background and density plan.
fn launcher_icon_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.launcher_icon_open {
        return;
    }
    let mut generate = false;
    let mut close = false;
    egui::Window::new("Launcher Icon")
        .collapsible(false)
        .resizable(false)
        .default_width(460.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            field_row(ui, "Foreground", &mut studio.launcher_icon_foreground, "ic_launcher_foreground");
            field_row(ui, "Background", &mut studio.launcher_icon_background, "ic_launcher_background");
            field_row(ui, "Color", &mut studio.launcher_icon_color, "#3DDC84");
            ui.checkbox(&mut studio.launcher_icon_round, "Round icon");
            field_row(ui, "Monochrome", &mut studio.launcher_icon_monochrome, "ic_launcher_monochrome");
            if ui.button("Add monochrome layer to open icon").clicked() {
                match studio.add_monochrome_layer() {
                    Ok(summary) => studio.banner = Some(Banner::Info(summary)),
                    Err(message) => studio.banner = Some(Banner::Error(message)),
                }
            }
            ui.horizontal(|ui| {
                if ui.button("Generate").clicked() {
                    generate = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if generate {
        if let Err(message) = studio.generate_launcher_icon() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.launcher_icon_open = false;
    }
}

/// One label + text field row shared by the resource dialogs.
pub(crate) fn field_row(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(11.0).color(MUTED));
        ui.add(
            egui::TextEdit::singleline(value)
                .desired_width(260.0)
                .hint_text(hint),
        );
    });
}

/// Animated vector timeline (RS-530): scrub a vector path animation.
fn anim_vector_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.anim_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Animated vector")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(480.0)
        .show(ui.ctx(), |ui| {
            if ui.button("Open animation...").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Animated vector", &["xml"])
                    .pick_file()
                {
                    if let Err(message) = studio.load_anim_vector(&path) {
                        studio.banner = Some(Banner::Error(message));
                    }
                }
            }
            let duration = studio.anim_duration();
            ui.add(egui::Slider::new(&mut studio.anim_time_ms, 0..=duration).text("time (ms)"));
            let (path, label) = studio.anim_frame();
            ui.label(RichText::new(label).size(10.0).color(MUTED));
            ui.separator();
            ui.label(egui::RichText::new(path).monospace().size(10.5));
        });
    if !open {
        studio.anim_open = false;
    }
}

/// New Resource: file, values entry or qualified directory.
fn res_create_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.res_create_open {
        return;
    }
    let title = match studio.res_create_mode.as_str() {
        "values" => "New Values Resource",
        "qualified" => "New Qualified Resource",
        _ => "New Resource File",
    };
    let mut create = false;
    let mut close = false;
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .default_width(460.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            match studio.res_create_mode.as_str() {
                "file" => {
                    field_row(ui, "Directory", &mut studio.res_create_dir, "res/values");
                    field_row(ui, "Name", &mut studio.res_create_name, "colors");
                    field_row(ui, "Extension", &mut studio.res_create_extension, "xml");
                }
                "values" => {
                    field_row(ui, "Kind", &mut studio.res_create_kind, "string");
                    field_row(ui, "Name", &mut studio.res_create_name, "app_name");
                    field_row(ui, "Value", &mut studio.res_create_value, "My App");
                }
                "qualified" => {
                    field_row(ui, "Kind", &mut studio.res_create_kind, "values");
                    field_row(ui, "Qualifiers", &mut studio.res_create_qualifiers, "night");
                    field_row(ui, "Name", &mut studio.res_create_name, "colors");
                    field_row(ui, "Extension", &mut studio.res_create_extension, "xml");
                }
                _ => {}
            }
            ui.horizontal(|ui| {
                if ui.button("Create").clicked() {
                    create = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if create {
        if let Err(message) = studio.apply_res_create() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.res_create_open = false;
    }
}

/// Text and colour for a banner message, for dialogs that repeat the outcome.
pub(crate) fn banner_line(banner: &Banner) -> Option<(String, Color32)> {
    match banner {
        Banner::Info(message) => Some((message.clone(), RUN_GREEN)),
        Banner::Error(message) => Some((message.clone(), ERROR)),
    }
}

/// A completed AVD wipe as one line.
pub(crate) fn wipe_outcome_text(outcome: &crate::avdwipe::WipeOutcome) -> String {
    format!(
        "{} file(s) removed, {}",
        outcome.removed,
        if outcome.verified {
            "verified"
        } else {
            "leftovers remain"
        }
    )
}

/// (start, retry save, play) enabled for a recording phase.
pub(crate) fn recording_actions(phase: crate::sessionrecord::Phase) -> (bool, bool, bool) {
    use crate::sessionrecord::Phase;
    match phase {
        Phase::Pulled => (false, true, false),
        Phase::Saved => (false, false, true),
        Phase::Idle | Phase::Recording | Phase::Stopped => (true, false, false),
    }
}

/// Outcome line of the last battery simulation: error first, then restore.
pub(crate) fn battery_outcome_text(
    captured: Option<&crate::batterycontrol::Snapshot>,
    error: Option<&str>,
) -> Option<(String, bool)> {
    if let Some(error) = error {
        return Some((error.to_string(), false));
    }
    captured.map(|snapshot| {
        (
            format!("Restored to original {}%", snapshot.battery.level),
            true,
        )
    })
}

/// Count line for the AVD wizard's API/ABI filters.
fn avd_image_match_text(images: &[crate::avd::SystemImage], api: &str, abi: &str) -> String {
    let count = crate::avd::filter_images(images, api, abi).len();
    format!("{count} matching image(s)")
}

/// One multi-device install result as a row.
pub(crate) fn multi_outcome_text(outcome: &crate::multidevice::Outcome) -> String {
    format!("{}  {}  {}", outcome.serial, outcome.status, outcome.detail)
}

/// Resolved launch component and the command behind it.
pub(crate) fn launch_plan_text(plan: Option<&crate::launchactivity::LaunchPlan>) -> Option<String> {
    plan.map(|plan| format!("{}  [{}]", plan.component, plan.command()))
}

/// Delivery line plus whether the resumed activity was the expected handler.
pub(crate) fn deep_link_result_text(
    delivery: Option<&crate::deeplink::Delivery>,
    check: Option<&crate::deeplink::DeliveryCheck>,
) -> Option<(String, bool)> {
    use crate::deeplink::DeliveryCheck;
    let delivery = delivery?;
    let (detail, handled) = match check {
        Some(DeliveryCheck::Handled) => ("handled".to_string(), true),
        Some(DeliveryCheck::OtherActivity(activity)) => {
            (format!("opened {activity} instead"), false)
        }
        Some(DeliveryCheck::Unknown) => ("unverified".to_string(), false),
        None => ("not checked".to_string(), false),
    };
    Some((format!("{}  {detail}", delivery.uri), handled))
}

/// One install-only result as a line.
pub(crate) fn deploy_only_text(result: &crate::deployonly::Deployed) -> String {
    format!("Installed {} ({})", result.package, result.artifact)
}

/// Panel layout after a distraction-free toggle: saved when leaving, empty
/// while entering.
fn distraction_layout(active: bool, saved: (bool, bool, bool)) -> (bool, bool, bool) {
    if active {
        saved
    } else {
        (false, false, false)
    }
}

/// Whether snapshot actions have an emulator target.
pub(crate) fn snapshot_target_ready(
    serial: Option<&str>,
    device_infos: &[crate::devices::DeviceInfo],
) -> bool {
    let Some(serial) = serial else {
        return false;
    };
    serial.starts_with("emulator-")
        || device_infos.iter().any(|info| {
            info.serial == serial && info.kind == crate::devices::DeviceKind::Emulator
        })
}

/// Result line colour: green for OK, red for a KO reason.
pub(crate) fn snapshot_result_color(success: bool) -> Color32 {
    if success {
        RUN_GREEN
    } else {
        ERROR
    }
}

/// Session line for the remote device section.
pub(crate) fn remote_session_text(signed_in: bool, devices: usize) -> String {
    let state = if signed_in {
        "Signed in"
    } else {
        "Not signed in"
    };
    format!("{state} · {devices} device(s) reserved")
}

/// Recomposition: which composables recomposed and which skipped, from the
/// last run's log.
/// Per-user uninstall: plan the command and verify the owner copy survived.
fn user_uninstall_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.useruninstall_open {
        return;
    }
    let mut plan = false;
    let mut verify = false;
    let mut close = false;
    egui::Window::new("Uninstall for User")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("pm list packages --user <id> output (User <id>: headers)")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.useruninstall_list)
                    .code_editor()
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Package").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.useruninstall_package)
                        .hint_text("com.app")
                        .desired_width(200.0),
                );
                ui.label(RichText::new("User").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.useruninstall_user)
                        .desired_width(60.0),
                );
            });
            if !studio.useruninstall_message.is_empty() {
                ui.label(
                    RichText::new(&studio.useruninstall_message)
                        .monospace()
                        .size(10.5),
                );
            }
            ui.label(
                RichText::new("After uninstall (paste the new listing to verify)")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.useruninstall_after)
                    .code_editor()
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                if ui.button("Plan command").clicked() {
                    plan = true;
                }
                if ui.button("Verify owner copy").clicked() {
                    verify = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if plan {
        studio.plan_user_uninstall();
    }
    if verify {
        studio.verify_user_uninstall();
    }
    if close {
        studio.useruninstall_open = false;
    }
}

fn recomposition_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.recomposition_open {
        return;
    }
    let mut close = false;
    egui::Window::new("Recomposition")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new(&studio.recomposition_summary).size(11.0));
            egui::ScrollArea::vertical()
                .id_salt("recomposition")
                .max_height(360.0)
                .show(ui, |ui| {
                    egui::Grid::new("recomposition-grid")
                        .striped(true)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Composable").strong().size(10.5));
                            ui.label(RichText::new("Recomposed").strong().size(10.5));
                            ui.label(RichText::new("Skipped").strong().size(10.5));
                            ui.label(RichText::new("Skip ratio").strong().size(10.5));
                            ui.label(RichText::new("State").strong().size(10.5));
                            ui.end_row();
                            for row in &studio.recomposition_rows {
                                ui.label(RichText::new(row.label()).monospace().size(10.5));
                                ui.label(row.recompositions().to_string());
                                ui.label(row.skips().to_string());
                                ui.label(skip_ratio_text(row));
                                match skip_badge(row) {
                                    Some(badge) => {
                                        ui.label(RichText::new(badge).size(9.5).color(WARNING));
                                    }
                                    None => {
                                        ui.label(RichText::new("-").size(9.5).color(MUTED));
                                    }
                                }
                                ui.end_row();
                            }
                        });
                });
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if close {
        studio.recomposition_open = false;
    }
}

/// Skip share for one tree row, e.g. `50%`; `-` when it never appeared.
fn skip_ratio_text(row: &crate::recomposition::TreeRow) -> String {
    let total = row.recompositions() + row.skips();
    if total == 0 {
        return "-".to_string();
    }
    format!("{:.0}%", row.skips() as f32 / total as f32 * 100.0)
}

/// Badge for a tree row that was skipped at least once.
fn skip_badge(row: &crate::recomposition::TreeRow) -> Option<&'static str> {
    row.skipped().then_some("skipped")
}

/// UI Check: accessibility and layout issues in the active layout.
/// Installed package version: compare code and name with a fixture.
fn package_version_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.pkgversion_open {
        return;
    }
    let mut check = false;
    let mut close = false;
    egui::Window::new("Installed Package Version")
        .collapsible(false)
        .resizable(true)
        .default_width(620.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Installed metadata (dumpsys package / aapt badging)")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.pkgversion_text)
                    .code_editor()
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            ui.label(
                RichText::new("Expected fixture (versionCode=... versionName=...)")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::singleline(&mut studio.pkgversion_expected)
                    .desired_width(f32::INFINITY),
            );
            if !studio.pkgversion_message.is_empty() {
                ui.label(
                    RichText::new(&studio.pkgversion_message)
                        .monospace()
                        .size(10.5),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Compare").clicked() {
                    check = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if check {
        studio.check_package_version();
    }
    if close {
        studio.pkgversion_open = false;
    }
}

fn ui_check_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.ui_check_open {
        return;
    }
    // Compose files get the preview-aware checker; layout XML keeps the
    // existing XML path that `run_ui_check` already filled in.
    let compose = studio
        .doc()
        .map(|doc| doc.extension() == "kt")
        .unwrap_or(false);
    let (issues, summary) = if compose {
        let issues = compose_ui_check(studio);
        let summary = crate::uicheck::summary(&issues);
        (issues, summary)
    } else {
        (studio.ui_check_issues.clone(), studio.ui_check_summary.clone())
    };
    let mut close = false;
    let mut open_line: Option<usize> = None;
    egui::Window::new("UI Check")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new(&summary).size(11.0));
            egui::ScrollArea::vertical()
                .id_salt("ui-check")
                .max_height(360.0)
                .show(ui, |ui| {
                    for (severity, issues) in crate::uicheck::by_severity(&issues) {
                        egui::CollapsingHeader::new(
                            RichText::new(format!("{severity} ({})", issues.len()))
                                .strong()
                                .size(11.0),
                        )
                        .default_open(true)
                        .show(ui, |ui| {
                            for issue in issues {
                                let color = match severity.as_str() {
                                    "error" => ERROR,
                                    "warning" => WARNING,
                                    _ => MUTED,
                                };
                                if ui
                                    .selectable_label(
                                        false,
                                        RichText::new(finding_label(issue)).color(color),
                                    )
                                    .on_hover_text(&issue.rule)
                                    .clicked()
                                {
                                    open_line = Some(issue.line);
                                }
                            }
                        });
                    }
                });
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if let Some(line) = open_line {
        if let Some(path) = studio.doc().map(|doc| doc.path.clone()) {
            studio.open_at_line(&path, line);
        }
    }
    if close {
        studio.ui_check_open = false;
    }
}

/// One finding as shown in the dialog: `Element:line  message`.
fn finding_label(issue: &crate::uicheck::Issue) -> String {
    format!("{}:{}  {}", issue.element, issue.line, issue.message)
}

/// Compose UI-check findings for the active file.
///
/// The selected preview target supplies its parameters and resolved resource
/// strings; the preview device supplies the surface size.
fn compose_ui_check(studio: &Studio) -> Vec<crate::uicheck::Issue> {
    let Some(doc) = studio.doc() else {
        return Vec::new();
    };
    let path = doc.path.display().to_string();
    let params = studio
        .compose_selected
        .and_then(|index| studio.compose_targets.get(index))
        .or_else(|| {
            studio
                .compose_targets
                .iter()
                .find(|target| target.path == path)
        })
        .map(|target| target.annotation.params.clone())
        .unwrap_or_default();
    let (width_dp, height_dp) = crate::previewdevice::find(
        &crate::previewdevice::profiles(),
        &studio.preview_device,
    )
    .map(|profile| {
        let (width, height) = crate::previewdevice::dp(&profile);
        crate::previewrotate::device_bounds(
            width as u32,
            height as u32,
            studio.preview_orientation,
        )
    })
    .unwrap_or((360, 640));
    let config = compose_preview_config(&params, width_dp, height_dp);
    let resources = compose_resource_pairs(&studio.compose_strings);
    crate::uicheck::check_preview(&doc.text, &resources, &config)
}

/// Preview settings for the Compose UI check.
fn compose_preview_config(
    params: &[(String, String)],
    width_dp: u32,
    height_dp: u32,
) -> crate::uicheck::PreviewConfig {
    crate::uicheck::PreviewConfig {
        width_dp,
        height_dp,
        font_scale: crate::fontscale::of(params),
    }
}

/// `(name, value)` pairs from the preview's resolved `name=value` strings.
fn compose_resource_pairs(compose_strings: &[String]) -> Vec<(String, String)> {
    compose_strings
        .iter()
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

/// Run Preview: the deployment steps for one composable preview.
/// Device users: list profiles and scope the package query to one.
fn device_users_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.userchoice_open {
        return;
    }
    let users = studio.device_users();
    let mut scope = false;
    let mut close = false;
    egui::Window::new("Device Users")
        .collapsible(false)
        .resizable(true)
        .default_width(620.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            let serial = studio.selected_device.clone().unwrap_or_default();
            ui.label(
                RichText::new(crate::userchoice::users_command(&serial))
                    .monospace()
                    .size(9.5)
                    .color(MUTED),
            );
            ui.label(
                RichText::new("pm list users / dumpsys user output")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.userchoice_listing)
                    .code_editor()
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            if !users.is_empty() {
                ui.label(RichText::new(crate::userchoice::summary(&users)).size(10.5));
                ui.horizontal(|ui| {
                    ui.label(RichText::new("User").size(11.0).color(MUTED));
                    for user in &users {
                        let selected = studio.userchoice_selected.trim() == user.id.to_string();
                        if ui
                            .selectable_label(selected, format!("{} {}", user.id, user.name))
                            .clicked()
                        {
                            studio.userchoice_selected = user.id.to_string();
                        }
                    }
                });
            }
            if !studio.userchoice_message.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&studio.userchoice_message)
                            .monospace()
                            .size(10.0),
                    );
                    if ui.small_button("Copy").clicked() {
                        ui.ctx().copy_text(studio.userchoice_message.clone());
                    }
                });
            }
            ui.horizontal(|ui| {
                if ui.button("Scope package query").clicked() {
                    scope = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if scope {
        studio.scope_user_query();
    }
    if close {
        studio.userchoice_open = false;
    }
}

fn preview_run_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.preview_run_open {
        return;
    }
    let plan = studio.preview_run_plan.clone();
    let mut close = false;
    let mut copy: Option<String> = None;
    egui::Window::new("Run Preview")
        .collapsible(false)
        .resizable(false)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            if let Some(plan) = &plan {
                ui.label(RichText::new(&plan.task).monospace().strong().size(11.0));
                for (index, step) in plan.steps.iter().enumerate() {
                    ui.label(
                        RichText::new(format!("{}. {step}", index + 1))
                            .monospace()
                            .size(10.5),
                    );
                }
                if ui.button("Copy steps").clicked() {
                    copy = Some(plan.steps.join("\n"));
                }
            }
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if let Some(text) = copy {
        ui.ctx().copy_text(text);
    }
    if close {
        studio.preview_run_open = false;
    }
}

/// Compose Preview: preview targets, their configuration and remembered
/// state that can be toggled like taps in the interactive preview.
/// Configuration-cache report: parse build output and locate the main blocker.
fn config_cache_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.config_cache_open {
        return;
    }
    let mut parse_report = false;
    let mut close = false;
    egui::Window::new("Configuration Cache Report")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Build output with the configuration-cache report")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.config_cache_report)
                    .code_editor()
                    .desired_rows(10)
                    .desired_width(f32::INFINITY),
            );
            if !studio.config_cache_message.is_empty() {
                ui.label(RichText::new(&studio.config_cache_message).size(11.0));
            }
            if let Some(blocker) = studio.config_cache_main_blocker() {
                ui.label(
                    RichText::new(format!("Main blocker: {blocker}"))
                        .monospace()
                        .size(10.5)
                        .color(ERROR),
                );
            }
            for problem in crate::configcache::incompatible(&studio.config_cache_problems) {
                let mut line = format!(
                    "[{}] {}",
                    problem.kind,
                    crate::configcache::target(problem)
                );
                if let Some((file, line_number)) = crate::configcache::source(problem) {
                    line.push_str(&format!(" - {file}:{line_number}"));
                }
                if !problem.message.is_empty() {
                    line.push('\n');
                    line.push_str(&problem.message);
                }
                ui.label(RichText::new(line).monospace().size(10.0));
                ui.label(
                    RichText::new(crate::configcache::fix_hint(&problem.kind))
                        .size(10.0)
                        .color(MUTED),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Parse report").clicked() {
                    parse_report = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if parse_report {
        studio.parse_config_cache_report();
    }
    if close {
        studio.config_cache_open = false;
    }
}

fn compose_preview_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.compose_preview_open {
        return;
    }
    let mut select: Option<usize> = None;
    let mut open_source: Option<usize> = None;
    let mut plan_run: Option<usize> = None;
    let mut reset = false;
    let mut toggle: Option<usize> = None;
    let mut set_state: Option<(usize, String)> = None;
    let mut close = false;
    egui::Window::new("Compose Preview")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            if studio.compose_targets.is_empty() {
                ui.label(
                    RichText::new("No @Preview functions found.")
                        .size(11.0)
                        .color(MUTED),
                );
            }
            // Group selector: filters the list, and the same selection drives
            // the render plan, so a group can be inspected on its own.
            let grouped: Vec<(String, Option<String>)> = studio
                .compose_targets
                .iter()
                .map(|target| {
                    (
                        crate::previewlabel::card_label(
                            &target.function,
                            &target.annotation.name,
                            &target.annotation.params,
                        ),
                        crate::previewgroups::group_of(&target.annotation.params),
                    )
                })
                .collect();
            let group_names = crate::previewgroups::selector(&grouped);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Group").size(10.5).color(MUTED));
                let group_combo = egui::ComboBox::from_id_salt("compose-group")
                    .selected_text(crate::previewgroups::selector_label(&studio.compose_group))
                    .show_ui(ui, |ui| {
                        for name in &group_names {
                            if ui
                                .selectable_label(
                                    *name == studio.compose_group,
                                    crate::previewgroups::selector_label(name),
                                )
                                .clicked()
                            {
                                studio.compose_group = name.clone();
                            }
                        }
                    });
                group_combo.response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::accesskit::Role::ComboBox,
                        true,
                        "preview group",
                    )
                });
                if !studio.compose_group.is_empty() && ui.small_button("Clear").clicked() {
                    studio.compose_group.clear();
                }
            });
            egui::ScrollArea::vertical()
                .id_salt("compose-targets")
                .max_height(220.0)
                .show(ui, |ui| {
                    for (index, target) in studio.compose_targets.iter().enumerate() {
                        let group =
                            crate::previewgroups::group_of(&target.annotation.params);
                        let matches = studio.compose_group.is_empty()
                            || match (&group, studio.compose_group.as_str()) {
                                (Some(name), selected) => name == selected,
                                (None, selected) => selected == "Ungrouped",
                            };
                        if !matches {
                            continue;
                        }
                        let selected = studio.compose_selected == Some(index);
                        if ui
                            .selectable_label(
                                selected,
                                crate::previewlabel::card_label(
                                    &target.function,
                                    &target.annotation.name,
                                    &target.annotation.params,
                                ),
                            )
                            .on_hover_text(crate::composepreview::render_plan(target))
                            .clicked()
                        {
                            select = Some(index);
                        }
                    }
                });
            if let Some(index) = studio.compose_selected {
                if let Some(target) = studio.compose_targets.get(index) {
                    ui.separator();
                    let function = target.function.clone();
                    let mode = crate::composepreview::ui_mode(&target.annotation);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("State of {function} ({mode} mode)"))
                                .size(10.5)
                                .color(MUTED),
                        );
                        if ui.small_button("Open source").clicked() {
                            open_source = Some(index);
                        }
                        if ui.small_button("Run plan").clicked() {
                            plan_run = Some(index);
                        }
                    });
                    // How the renderer would see this configuration.
                    for line in studio.compose_config(index) {
                        ui.label(RichText::new(line).size(9.5).color(MUTED));
                    }
                }
                for (state_index, state) in studio.compose_states.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(false, format!("{} = {}", state.name, state.value))
                            .on_hover_text("Click to toggle, like tapping in the preview")
                            .clicked()
                        {
                            toggle = Some(state_index);
                        }
                        // Typing or a slider move writes the value; the button
                        // (or Enter) delivers it to the composition.
                        let id = egui::Id::new(("compose-state-value", state_index));
                        let mut draft: String = ui
                            .ctx()
                            .data(|data| data.get_temp(id))
                            .unwrap_or_else(|| state.value.clone());
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut draft)
                                .desired_width(90.0)
                                .hint_text("value"),
                        );
                        if response.changed() {
                            ui.ctx().data_mut(|data| data.insert_temp(id, draft.clone()));
                        }
                        if ui.small_button("Set value").clicked()
                            || (response.has_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        {
                            set_state = Some((state_index, draft));
                        }
                    });
                }
                if !studio.compose_samples.is_empty() {
                    ui.label(
                        RichText::new(format!(
                            "Samples: {}",
                            studio.compose_samples.join(", ")
                        ))
                        .size(10.0)
                        .color(MUTED),
                    );
                }
                if ui.small_button("Reset state").clicked() {
                    reset = true;
                }
            }
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if let Some(index) = select {
        studio.select_compose_target(index);
    }
    if let Some(index) = toggle {
        studio.toggle_compose_state(index);
    }
    if let Some((index, value)) = set_state {
        studio.set_compose_state_value(index, &value);
    }
    if reset {
        studio.reset_compose_states();
    }
    if let Some(index) = open_source {
        studio.open_compose_target(index);
    }
    if let Some(index) = plan_run {
        studio.plan_preview_run(index);
    }
    if close {
        studio.compose_preview_open = false;
    }
}

/// Compose Animations: timeline scrubbing for animateFloatAsState calls.
fn compose_animations_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.compose_animations_open {
        return;
    }
    let mut close = false;
    let position_id = ui.make_persistent_id("compose-animation-position");
    let easing_id = ui.make_persistent_id("compose-animation-easing");
    // The scrub position and easing survive frames; Studio has no field for
    // them and the dialog is the only consumer.
    let mut position: f32 = ui
        .ctx()
        .data(|data| data.get_temp(position_id))
        .unwrap_or(0.0);
    let mut easing: String = ui
        .ctx()
        .data(|data| data.get_temp(easing_id))
        .unwrap_or_else(|| "linear".to_string());
    egui::Window::new("Compose Animations")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::Slider::new(&mut position, 0.0..=1.0)
                        .text("position")
                        .fixed_decimals(2),
                );
                let easing_combo = egui::ComboBox::from_id_salt("compose-animation-easing")
                    .selected_text(&easing)
                    .show_ui(ui, |ui| {
                        for option in ["linear", "easeIn", "easeOut", "easeInOut"] {
                            ui.selectable_value(&mut easing, option.to_string(), option);
                        }
                    });
                easing_combo.response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::accesskit::Role::ComboBox, true, "easing")
                });
            });
            ui.separator();
            if studio.compose_animations.is_empty() {
                ui.label(
                    RichText::new("No animateFloatAsState calls in this file.")
                        .size(11.0)
                        .color(MUTED),
                );
            }
            egui::ScrollArea::vertical()
                .id_salt("compose-animations")
                .max_height(360.0)
                .show(ui, |ui| {
                    for animation in &studio.compose_animations {
                        ui.label(
                            RichText::new(format!("{}  {} ms", animation.name, animation.duration_ms))
                                .strong()
                                .size(11.0),
                        );
                        ui.label(
                            RichText::new(crate::composeanim::timeline_at(
                                animation, 48, position,
                            ))
                            .monospace()
                            .size(10.5),
                        );
                        let frame = crate::composeanim::frame_at(animation, position, &easing);
                        ui.label(
                            RichText::new(format!(
                                "{} ms  linear {:.3}  {} {:.3}",
                                frame.ms, frame.linear, easing, frame.eased
                            ))
                            .monospace()
                            .size(10.0)
                            .color(MUTED),
                        );
                    }
                });
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    ui.ctx().data_mut(|data| {
        data.insert_temp(position_id, position);
        data.insert_temp(easing_id, easing);
    });
    if close {
        studio.compose_animations_open = false;
    }
}

/// Live Edit: the patches an editor change would push to a running app, with
/// unsupported edits called out before anything is sent.
/// Manifest placeholders: change one value per flavor and expand the manifest.
fn manifest_placeholder_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.manifestplace_open {
        return;
    }
    let mut apply = false;
    let mut close = false;
    egui::Window::new("Manifest Placeholders")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("build.gradle(.kts)").size(11.0).color(MUTED));
            ui.add(
                egui::TextEdit::multiline(&mut studio.manifestplace_gradle)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
            ui.label(
                RichText::new("AndroidManifest.xml (merged)")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.manifestplace_manifest)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Flavor").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.manifestplace_flavor)
                        .hint_text("free (empty = global)")
                        .desired_width(140.0),
                );
                ui.label(RichText::new("Key").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.manifestplace_key).desired_width(120.0),
                );
                ui.label(RichText::new("Value").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.manifestplace_value)
                        .desired_width(160.0),
                );
            });
            if !studio.manifestplace_message.is_empty() {
                ui.label(RichText::new(&studio.manifestplace_message).size(11.0));
            }
            if !studio.manifestplace_expanded.is_empty() {
                ui.label(RichText::new("Expanded manifest").size(11.0).color(MUTED));
                ui.label(
                    RichText::new(&studio.manifestplace_expanded)
                        .monospace()
                        .size(10.0),
                );
            }
            if !studio.manifestplace_unresolved.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "Unresolved: {}",
                        studio.manifestplace_unresolved.join(", ")
                    ))
                    .size(10.5)
                    .color(ERROR),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Apply and expand").clicked() {
                    apply = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if apply {
        studio.update_manifest_placeholders();
    }
    if close {
        studio.manifestplace_open = false;
    }
}

fn live_edit_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.live_edit_open {
        return;
    }
    let patches = studio.live_edit_patches();
    let mut close = false;
    egui::Window::new("Live Edit")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            if patches.is_empty() {
                ui.label(
                    RichText::new("No unsaved changes to push.")
                        .size(11.0)
                        .color(MUTED),
                );
            } else {
                ui.label(RichText::new(crate::liveedit::summary(&patches)).size(11.0));
                egui::ScrollArea::vertical()
                    .id_salt("live-edit-patches")
                    .max_height(380.0)
                    .show(ui, |ui| {
                        for patch in &patches {
                            let supported = crate::liveedit::is_supported(patch);
                            ui.label(
                                RichText::new(format!(
                                    "{} [{}..{}]",
                                    patch.path, patch.start, patch.end
                                ))
                                .monospace()
                                .size(10.5)
                                .color(if supported { TEXT } else { ERROR }),
                            );
                            if let Some(reason) = crate::liveedit::unsupported_reason(patch) {
                                ui.label(RichText::new(reason).size(10.0).color(ERROR));
                            }
                            for line in patch.replacement.lines() {
                                ui.label(
                                    RichText::new(format!("+ {line}"))
                                        .monospace()
                                        .size(10.0),
                                );
                            }
                        }
                    });
            }
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if close {
        studio.live_edit_open = false;
    }
}

/// Rename Resource: update XML, code and file references together.
fn res_rename_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.res_rename_open {
        return;
    }
    let mut preview = false;
    let mut apply = false;
    let mut close = false;
    let refs = studio.res_rename_refs.len();
    let edits = studio.res_rename_plan.len();
    egui::Window::new("Rename Resource")
        .collapsible(false)
        .resizable(false)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                let kind = ui.label(RichText::new("Kind").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.res_rename_kind).desired_width(110.0),
                )
                .labelled_by(kind.id);
                let old = ui.label(RichText::new("Old").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.res_rename_old).desired_width(150.0),
                )
                .labelled_by(old.id);
                let new = ui.label(RichText::new("New").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.res_rename_new).desired_width(150.0),
                )
                .labelled_by(new.id);
            });
            if refs > 0 {
                ui.label(
                    RichText::new(format!("{refs} reference(s), {edits} edit(s)"))
                        .size(10.5)
                        .color(MUTED),
                );
                egui::ScrollArea::vertical()
                    .id_salt("res-rename-refs")
                    .max_height(200.0)
                    .show(ui, |ui| {
                        for reference in &studio.res_rename_refs {
                            ui.label(
                                RichText::new(format!(
                                    "{}:{}  [{}]",
                                    reference.path, reference.line, reference.kind
                                ))
                                .monospace()
                                .size(10.0),
                            );
                        }
                    });
            }
            ui.horizontal(|ui| {
                if ui.button("Preview").clicked() {
                    preview = true;
                }
                if ui.button("Rename").clicked() {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_res_rename();
    }
    if apply {
        if let Err(message) = studio.apply_res_rename() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.res_rename_open = false;
    }
}

/// Last clicked resource row and its cached preview (`None` = no preview).
type ResourceSelection = Option<(
    crate::resourcebrowser::Resource,
    Option<crate::resourcebrowser::Preview>,
)>;

/// Resource Browser: resources grouped by type, name and qualifier.
fn resource_browser_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.resource_browser_open {
        return;
    }
    let groups: Vec<(String, Vec<(String, String, String, usize)>)> =
        crate::resourcebrowser::group(&studio.browser_resources)
            .into_iter()
            .map(|(kind, items)| {
                (
                    kind,
                    items
                        .into_iter()
                        .map(|resource| {
                            (
                                resource.name.clone(),
                                resource.qualifier.clone(),
                                resource.path.clone(),
                                resource.line,
                            )
                        })
                        .collect(),
                )
            })
            .collect();
    let mut open: Option<(String, usize)> = None;
    let mut close = false;
    let preview_id = ui.make_persistent_id("resource-browser-preview");
    // A bitmap header is read once on click, not every frame.
    let mut selection: ResourceSelection = ui.ctx().data(|data| {
        let stored: Option<ResourceSelection> = data.get_temp(preview_id);
        stored.flatten()
    });
    let mut preview_changed = false;
    egui::Window::new("Resources")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("resource-browser")
                .max_height(420.0)
                .show(ui, |ui| {
                    for (kind, items) in &groups {
                        egui::CollapsingHeader::new(
                            RichText::new(format!("{kind} ({})", items.len()))
                                .strong()
                                .size(11.0),
                        )
                        .default_open(true)
                        .show(ui, |ui| {
                            for (name, qualifier, path, line) in items {
                                let label = if qualifier.is_empty() {
                                    name.clone()
                                } else {
                                    format!("{name}  [{qualifier}]")
                                };
                                if ui
                                    .selectable_label(false, label)
                                    .on_hover_text(format!("{path}:{line}"))
                                    .clicked()
                                {
                                    open = Some((path.clone(), *line));
                                    let resource = crate::resourcebrowser::Resource {
                                        kind: kind.clone(),
                                        name: name.clone(),
                                        qualifier: qualifier.clone(),
                                        path: path.clone(),
                                        line: *line,
                                    };
                                    let preview = if matches!(
                                        resource.kind.as_str(),
                                        "drawable" | "mipmap"
                                    ) {
                                        std::fs::read(&resource.path).ok().and_then(|bytes| {
                                            crate::resourcebrowser::preview(&resource, &bytes)
                                        })
                                    } else {
                                        None
                                    };
                                    selection = Some((resource, preview));
                                    preview_changed = true;
                                }
                            }
                        });
                    }
                });
            if let Some((resource, Some(preview))) = &selection {
                ui.separator();
                ui.label(RichText::new(&preview.summary).strong().size(11.0));
                for line in &preview.paths {
                    ui.label(RichText::new(line).monospace().size(10.0).color(MUTED));
                }
                ui.label(RichText::new(&resource.path).size(9.5).color(MUTED));
            }
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if preview_changed {
        ui.ctx().data_mut(|data| data.insert_temp(preview_id, selection));
    }
    if let Some((path, line)) = open {
        studio.open_at_line(std::path::Path::new(&path), line);
    }
    if close {
        studio.resource_browser_open = false;
    }
}

/// Render Failures: layout inflation errors from the last run, linked to
/// their class or resource.
/// Maven publication: coordinates, publish task and consumer repository.
fn maven_publish_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.maven_publish_open {
        return;
    }
    let mut plan = false;
    let mut publish = false;
    let mut close = false;
    egui::Window::new("Maven Publication")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("publishing { } block").size(11.0).color(MUTED));
            ui.add(
                egui::TextEdit::multiline(&mut studio.maven_publish_script)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Module").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.maven_publish_module)
                        .hint_text("lib")
                        .desired_width(120.0),
                );
                ui.label(RichText::new("Repository root").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.maven_publish_repo_root)
                        .desired_width(260.0),
                );
            });
            if !studio.maven_publish_message.is_empty() {
                ui.label(
                    RichText::new(&studio.maven_publish_message)
                        .size(11.0)
                        .color(ERROR),
                );
            }
            if let Some(plan) = &studio.maven_publish_plan {
                ui.label(
                    RichText::new(format!("Coordinates: {}", plan.coordinates))
                        .monospace()
                        .size(10.5),
                );
                ui.label(
                    RichText::new(format!("Publish task: {}", plan.task))
                        .monospace()
                        .size(10.5),
                );
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&plan.consumer).monospace().size(10.5).color(MUTED));
                    if ui.small_button("Copy repository").clicked() {
                        ui.ctx().copy_text(plan.consumer.clone());
                    }
                });
                ui.label(
                    RichText::new(format!("JAR: {}", plan.jar.display()))
                        .monospace()
                        .size(10.0)
                        .color(MUTED),
                );
                ui.label(
                    RichText::new(format!("POM: {}", plan.pom.display()))
                        .monospace()
                        .size(10.0)
                        .color(MUTED),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Plan").clicked() {
                    plan = true;
                }
                if ui
                    .add_enabled(
                        studio.maven_publish_plan.is_some(),
                        egui::Button::new("Run publish task"),
                    )
                    .clicked()
                {
                    publish = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if plan {
        studio.plan_maven_publish();
    }
    if publish {
        if let Err(error) = studio.run_maven_publish() {
            studio.maven_publish_message = error;
        } else {
            studio.maven_publish_open = false;
        }
    }
    if close {
        studio.maven_publish_open = false;
    }
}

fn render_failures_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.render_failures_open {
        return;
    }
    let failures = studio.render_failures.clone();
    let mut open: Option<usize> = None;
    let mut close = false;
    egui::Window::new("Render Failures")
        .collapsible(false)
        .resizable(false)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("render-failures")
                .max_height(360.0)
                .show(ui, |ui| {
                    for (index, failure) in failures.iter().enumerate() {
                        if ui
                            .selectable_label(false, &failure.message)
                            .on_hover_text(crate::renderfailure::link(failure))
                            .clicked()
                        {
                            open = Some(index);
                        }
                    }
                });
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if let Some(index) = open {
        if let Err(message) = studio.open_render_failure(index) {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.render_failures_open = false;
    }
}

/// Task Output: the failed task's log, isolated from the rest of the build.
/// Cellular radio: change the voice state and show the callback it fires.
fn cellular_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.cellular_open {
        return;
    }
    let mut preview = false;
    let mut send = false;
    let mut close = false;
    egui::Window::new("Cellular Radio")
        .collapsible(false)
        .resizable(true)
        .default_width(600.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Serial").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.cellular_serial)
                        .desired_width(150.0),
                );
                ui.label(RichText::new("Voice state").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.cellular_voice)
                        .desired_width(140.0)
                        .hint_text("in-service"),
                );
            });
            ui.label(
                RichText::new("Paste the fixture's dumpsys service-state line (optional)")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.cellular_dump_text)
                    .code_editor()
                    .desired_rows(4)
                    .desired_width(f32::INFINITY),
            );
            if let Some(error) = &studio.cellular_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(change) = &studio.cellular_change {
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "{} -> {}",
                        crate::cellular::summary(&change.before),
                        crate::cellular::summary(&change.after)
                    ))
                    .size(11.0),
                );
                ui.label(
                    RichText::new(&change.callback)
                        .monospace()
                        .size(10.5)
                        .color(RUN_GREEN),
                );
                if change.changed.is_empty() {
                    ui.label(
                        RichText::new("The state did not change.")
                            .size(10.5)
                            .color(WARNING),
                    );
                }
                ui.label(RichText::new(&change.command).monospace().size(10.0));
            }
            ui.horizontal(|ui| {
                if ui.button("Preview").clicked() {
                    preview = true;
                }
                if ui.button("Send").clicked() {
                    send = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_cellular();
    }
    if send {
        if let Err(message) = studio.send_cellular_change() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.cellular_open = false;
    }
}
fn task_output_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.task_output_open {
        return;
    }
    let lines: Vec<String> = studio
        .run
        .as_ref()
        .map(|run| run.log.iter().cloned().collect())
        .unwrap_or_default();
    let sections = crate::taskoutput::parse(&lines);
    let mut close = false;
    egui::Window::new("Task Output")
        .collapsible(false)
        .resizable(true)
        .default_width(720.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            if sections.is_empty() {
                ui.label(
                    RichText::new("No build output yet. Run a build first.")
                        .size(11.0)
                        .color(MUTED),
                );
            }
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .id_salt("task-output-sections")
                .show(ui, |ui| {
                    for section in &sections {
                        let title = if section.task.is_empty() {
                            "(build output)".to_string()
                        } else {
                            section.task.clone()
                        };
                        let color = if section.failed { ERROR } else { MUTED };
                        egui::CollapsingHeader::new(
                            RichText::new(title).size(11.0).color(color),
                        )
                        .default_open(section.failed)
                        .show(ui, |ui| {
                            for line in &section.lines {
                                ui.label(RichText::new(line).monospace().size(10.5));
                            }
                        });
                    }
                });
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if close {
        studio.task_output_open = false;
    }
}

/// Build Analyzer: where build time goes, from a loaded Gradle profile.
fn build_analyzer_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.build_analyzer_open {
        return;
    }
    let mut close = false;
    let mut load = false;
    egui::Window::new("Build Analyzer")
        .collapsible(false)
        .resizable(false)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                if ui.button("Load report…").clicked() {
                    load = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
            if studio.build_analyzer_tasks.is_empty() {
                ui.label(
                    RichText::new("Load a Gradle profile or build log to see where time goes.")
                        .size(11.0)
                        .color(MUTED),
                );
            } else {
                ui.label(
                    RichText::new(crate::buildanalyzer::summary(&studio.build_analyzer_tasks))
                        .size(11.0),
                );
                ui.separator();
                ui.label(RichText::new("Slowest tasks").strong().size(11.0));
                for timing in crate::buildanalyzer::slowest(&studio.build_analyzer_tasks, 12) {
                    ui.label(
                        RichText::new(format!(
                            "{:>8} ms  {}  [{}]",
                            timing.duration_ms, timing.name, timing.outcome
                        ))
                        .monospace()
                        .size(10.5),
                    );
                }
                ui.separator();
                ui.label(RichText::new("By module").strong().size(11.0));
                for (module, total) in crate::buildanalyzer::by_module(&studio.build_analyzer_tasks)
                {
                    ui.label(
                        RichText::new(format!("{total:>8} ms  {module}"))
                            .monospace()
                            .size(10.5),
                    );
                }
            }
        });
    if load {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Gradle profile or log", &["txt", "log", "html", "out"])
            .pick_file()
        {
            if let Err(message) = studio.load_build_profile(&path) {
                studio.banner = Some(Banner::Error(message));
            }
        }
    }
    if close {
        studio.build_analyzer_open = false;
    }
}

/// AGP Upgrade Assistant: current plugin version and the planned edits.
fn agp_upgrade_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.agp_upgrade_open {
        return;
    }
    let mut apply = false;
    let mut close = false;
    egui::Window::new("AGP Upgrade Assistant")
        .collapsible(false)
        .resizable(false)
        .default_width(620.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            if let Some((path, line, version)) = &studio.agp_current {
                ui.label(
                    RichText::new(format!(
                        "Current: Android Gradle Plugin {} ({}:{})",
                        version.raw, path, line
                    ))
                    .size(11.0)
                    .strong(),
                );
            }
            ui.label(RichText::new(&studio.agp_note).size(10.5).color(MUTED));
            if !studio.agp_plan.is_empty() {
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(280.0)
                    .show(ui, |ui| {
                        for index in 0..studio.agp_plan.len() {
                            ui.horizontal(|ui| {
                                if let Some(chosen) = studio.agp_upgrade_selected.get_mut(index) {
                                    let response = ui.checkbox(chosen, "");
                                    response.widget_info(|| {
                                        egui::WidgetInfo::labeled(
                                            egui::accesskit::Role::CheckBox,
                                            true,
                                            format!("edit {}", index + 1),
                                        )
                                    });
                                }
                                ui.label(
                                    RichText::new(format!(
                                        "{}:{}",
                                        studio.agp_plan[index].path,
                                        studio.agp_plan[index].line
                                    ))
                                    .size(10.0)
                                    .color(MUTED),
                                );
                            });
                            let edit = &studio.agp_plan[index];
                            ui.label(
                                RichText::new(format!("- {}", edit.before))
                                    .monospace()
                                    .size(10.5),
                            );
                            ui.label(
                                RichText::new(format!("+ {}", edit.after))
                                    .monospace()
                                    .size(10.5),
                            );
                        }
                    });
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!studio.agp_plan.is_empty(), egui::Button::new("Upgrade"))
                    .clicked()
                {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if apply {
        if let Err(message) = studio.apply_agp_upgrade() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.agp_upgrade_open = false;
    }
}

/// Add Library Dependency: coordinate + configuration, previewed before write.
/// Variant matching: explain why a consumer cannot select each producer.
fn variant_matching_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.variantmatch_open {
        return;
    }
    let mut explain = false;
    let mut close = false;
    egui::Window::new("Variant Matching")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Requested attributes (consumer)")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::singleline(&mut studio.variantmatch_consumer)
                    .hint_text("buildType=debug, abi=arm64-v8a")
                    .desired_width(f32::INFINITY),
            );
            ui.label(
                RichText::new("Producers (one variant per line: name key=value, ...)")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.variantmatch_producers)
                    .code_editor()
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
            if let Some(error) = &studio.variantmatch_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(report) = &studio.variantmatch_report {
                ui.label(RichText::new(&report.summary).size(11.0));
                for line in &report.lines {
                    let color = if line.starts_with("compatible:") {
                        RUN_GREEN
                    } else {
                        ERROR
                    };
                    ui.label(RichText::new(line).monospace().size(10.5).color(color));
                }
            }
            ui.horizontal(|ui| {
                if ui.button("Explain").clicked() {
                    explain = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if explain {
        studio.explain_variant_matching();
    }
    if close {
        studio.variantmatch_open = false;
    }
}

fn add_dependency_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.add_dependency_open {
        return;
    }
    let mut preview = false;
    let mut apply = false;
    let mut close = false;
    egui::Window::new("Add Library Dependency")
        .collapsible(false)
        .resizable(false)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Coordinate").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.add_dependency_coordinate)
                        .desired_width(300.0)
                        .hint_text("androidx.core:core-ktx:1.12.0"),
                );
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Configuration").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.add_dependency_configuration)
                        .desired_width(220.0)
                        .hint_text("implementation"),
                );
            });
            if let Some(edit) = &studio.add_dependency_edit {
                ui.separator();
                ui.label(
                    RichText::new(format!("{}:{}", edit.path, edit.line))
                        .size(10.0)
                        .color(MUTED),
                );
                ui.label(
                    RichText::new(format!("+ {}", edit.after))
                        .monospace()
                        .size(10.5),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Preview").clicked() {
                    preview = true;
                }
                if ui
                    .add_enabled(
                        studio.add_dependency_edit.is_some(),
                        egui::Button::new("Add"),
                    )
                    .clicked()
                {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        if let Err(message) = studio.preview_add_dependency() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if apply {
        if let Err(message) = studio.apply_add_dependency() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.add_dependency_open = false;
    }
}

/// Dependency locking: edit one pin, preview the exact lock diff, run Gradle.
fn lockfile_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.lockfile_open {
        return;
    }
    let mut preview = false;
    let mut apply = false;
    let mut update = false;
    let mut generate = false;
    let mut close = false;
    egui::Window::new("Dependency Locks")
        .collapsible(false)
        .resizable(true)
        .default_width(620.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("gradle.lockfile").size(11.0).color(MUTED));
            ui.add(
                egui::TextEdit::multiline(&mut studio.lockfile_text)
                    .code_editor()
                    .desired_rows(10)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Module").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.lockfile_module)
                        .desired_width(260.0)
                        .hint_text("androidx.core:core"),
                );
                ui.label(RichText::new("Version").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.lockfile_version)
                        .desired_width(110.0)
                        .hint_text("1.13.0"),
                );
            });
            if let Some(error) = &studio.lockfile_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(plan) = &studio.lockfile_plan {
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "{}: {} -> {} ({})",
                        plan.module, plan.from, plan.to, plan.summary
                    ))
                    .size(11.0),
                );
                for line in &plan.diff {
                    ui.label(RichText::new(line).monospace().size(10.5));
                }
                ui.label(
                    RichText::new(plan.command.as_str())
                        .monospace()
                        .size(10.0)
                        .color(MUTED),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Preview upgrade").clicked() {
                    preview = true;
                }
                if ui
                    .add_enabled(
                        studio.lockfile_plan.is_some(),
                        egui::Button::new("Apply to text"),
                    )
                    .clicked()
                {
                    apply = true;
                }
                if ui.button("Write locks (Gradle)").clicked() {
                    generate = true;
                }
                if ui
                    .add_enabled(
                        !studio.lockfile_module.trim().is_empty(),
                        egui::Button::new("Update module (Gradle)"),
                    )
                    .clicked()
                {
                    update = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_lock_upgrade();
    }
    if apply {
        studio.apply_lock_upgrade();
    }
    if generate {
        if let Err(message) = studio.run_lock_generation() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if update {
        if let Err(message) = studio.run_lock_update() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.lockfile_open = false;
    }
}

/// Dependency verification: compare metadata with resolved checksums or parse
/// a failed build log.
fn verification_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.verify_open {
        return;
    }
    let mut check = false;
    let mut parse_log = false;
    let mut close = false;
    egui::Window::new("Dependency Verification")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("gradle/verification-metadata.xml")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.verify_metadata_text)
                    .code_editor()
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
            ui.label(
                RichText::new("Resolved checksums (module:version sha256) or a failed build log")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.verify_actual_text)
                    .code_editor()
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
            if let Some(error) = &studio.verify_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if !studio.verify_message.is_empty() {
                ui.label(RichText::new(&studio.verify_message).size(11.0));
            }
            for problem in &studio.verify_problems {
                ui.label(RichText::new(problem).monospace().size(10.5).color(ERROR));
            }
            for failure in &studio.verify_failures {
                let name = if failure.module.is_empty() {
                    failure.reason.clone()
                } else {
                    format!("{}:{}", failure.module, failure.version)
                };
                ui.label(RichText::new(name).monospace().size(10.5).color(ERROR));
                if let (Some(expected), Some(actual)) = (&failure.expected, &failure.actual) {
                    ui.label(
                        RichText::new(format!("expected {expected}\nactual   {actual}"))
                            .monospace()
                            .size(9.5)
                            .color(MUTED),
                    );
                }
            }
            let command = crate::verifymeta::generate_command("");
            ui.horizontal(|ui| {
                ui.label(RichText::new(&command).monospace().size(10.0).color(MUTED));
                if ui.small_button("Copy command").clicked() {
                    ui.ctx().copy_text(command.clone());
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Check checksums").clicked() {
                    check = true;
                }
                if ui.button("Parse build log").clicked() {
                    parse_log = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if check {
        studio.check_verification();
    }
    if parse_log {
        studio.parse_verification_failure();
    }
    if close {
        studio.verify_open = false;
    }
}

/// Convention plugins applied in the project and where they are implemented.
fn convention_plugins_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.convention_plugins_open {
        return;
    }
    let rows = studio.convention_plugin_rows();
    let mut open_target: Option<(String, usize)> = None;
    let mut close = false;
    egui::Window::new("Convention Plugins")
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            if rows.is_empty() {
                ui.label(
                    RichText::new("No convention plugin applications found.")
                        .size(11.0)
                        .color(MUTED),
                );
            }
            for (plugin, location) in &rows {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&plugin.id).monospace().size(10.5));
                    ui.label(
                        RichText::new(format!(
                            "{} -> {}:{}",
                            plugin.class, location.path, location.line
                        ))
                        .size(10.0)
                        .color(MUTED),
                    );
                    if ui.small_button("Go to").clicked() {
                        open_target = Some((location.path.clone(), location.line));
                    }
                });
            }
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if let Some((path, line)) = open_target {
        if let Err(message) = studio.open_convention_plugin(&path, line) {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.convention_plugins_open = false;
    }
}

/// Gradle wrapper: preview the new distribution and run the wrapper task.
fn wrapper_upgrade_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.wrapper_upgrade_open {
        return;
    }
    let mut preview = false;
    let mut run = false;
    let mut close = false;
    egui::Window::new("Gradle Wrapper")
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("gradle/wrapper/gradle-wrapper.properties")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.wrapper_properties_text)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("New version").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.wrapper_new_version)
                        .desired_width(120.0)
                        .hint_text("8.9"),
                );
                if ui.button("Preview").clicked() {
                    preview = true;
                }
                if ui.button("Run wrapper task").clicked() {
                    run = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
            if let Some(error) = &studio.wrapper_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(plan) = &studio.wrapper_plan {
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "{} -> {}",
                        plan.current.version, plan.next.version
                    ))
                    .size(11.0),
                );
                ui.label(
                    RichText::new(plan.command.as_str())
                        .monospace()
                        .size(10.5),
                );
                ui.label(RichText::new(plan.summary.as_str()).size(10.0).color(MUTED));
            }
        });
    if preview {
        studio.preview_wrapper_upgrade();
    }
    if run {
        if let Err(message) = studio.run_wrapper_upgrade() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.wrapper_upgrade_open = false;
    }
}

/// Extract the careted dependency line into `gradle/libs.versions.toml`.
fn extract_catalog_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.extract_catalog_open {
        return;
    }
    let mut preview = false;
    let mut apply = false;
    let mut close = false;
    egui::Window::new("Extract to Version Catalog")
        .collapsible(false)
        .resizable(true)
        .default_width(600.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("Build script line").size(11.0).color(MUTED));
            ui.add(
                egui::TextEdit::singleline(&mut studio.extract_catalog_line)
                    .code_editor()
                    .desired_width(f32::INFINITY),
            );
            ui.label(
                RichText::new("gradle/libs.versions.toml")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.extract_catalog_text)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
            if let Some(error) = &studio.extract_catalog_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(result) = &studio.extract_catalog_result {
                ui.separator();
                ui.label(
                    RichText::new(format!("{} -> {}", result.module, result.accessor))
                        .size(11.0),
                );
                ui.label(
                    RichText::new(format!("    {}", result.line.trim_start()))
                        .monospace()
                        .size(10.5),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Preview").clicked() {
                    preview = true;
                }
                if ui
                    .add_enabled(
                        studio.extract_catalog_result.is_some(),
                        egui::Button::new("Apply"),
                    )
                    .clicked()
                {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_extract_catalog();
    }
    if apply {
        if let Err(message) = studio.apply_extract_catalog() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.extract_catalog_open = false;
    }
}

/// Java toolchain: which compiler JDK a task pins vs. the Gradle JVM.
fn toolchain_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.toolchain_open {
        return;
    }
    let mut preview = false;
    let mut close = false;
    egui::Window::new("Java Toolchain")
        .collapsible(false)
        .resizable(true)
        .default_width(620.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Gradle JVM major version")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::singleline(&mut studio.toolchain_gradle_jvm)
                    .desired_width(80.0)
                    .hint_text("21"),
            );
            ui.label(RichText::new("Build scripts").size(11.0).color(MUTED));
            ui.add(
                egui::TextEdit::multiline(&mut studio.toolchain_scripts_text)
                    .code_editor()
                    .desired_rows(10)
                    .desired_width(f32::INFINITY),
            );
            if let Some(error) = &studio.toolchain_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(report) = &studio.toolchain_report {
                ui.separator();
                ui.label(
                    RichText::new(&report.description)
                        .size(11.5)
                        .color(if report.differs { WARNING } else { MUTED }),
                );
                ui.label(RichText::new(&report.summary).size(10.5).color(MUTED));
                if let Some(toolchain) = &report.chosen {
                    let vendor = toolchain.vendor.as_deref().unwrap_or("any vendor");
                    ui.label(
                        RichText::new(format!(
                            "{} {} ({vendor})",
                            toolchain.language, toolchain.version
                        ))
                        .monospace()
                        .size(10.5),
                    );
                }
            }
            ui.horizontal(|ui| {
                if ui.button("Preview").clicked() {
                    preview = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_toolchain();
    }
    if close {
        studio.toolchain_open = false;
    }
}

/// Typed BuildConfig field: declare it and insert the Kotlin reference.
fn build_field_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.build_field_open {
        return;
    }
    let mut preview = false;
    let mut apply = false;
    let mut insert = false;
    let mut close = false;
    egui::Window::new("BuildConfig Field")
        .collapsible(false)
        .resizable(false)
        .default_width(520.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Name").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.build_field_name)
                        .desired_width(180.0)
                        .hint_text("API_URL"),
                );
                ui.label(RichText::new("Type").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.build_field_type)
                        .desired_width(90.0)
                        .hint_text("String"),
                );
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Value").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.build_field_value)
                        .desired_width(320.0)
                        .hint_text("\"https://example.test\""),
                );
            });
            if let Some(error) = &studio.build_field_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(plan) = &studio.build_field_plan {
                ui.separator();
                ui.label(RichText::new(&plan.summary).size(11.0));
                ui.label(
                    RichText::new(format!("Reference: {}", plan.reference))
                        .monospace()
                        .size(10.5),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Preview").clicked() {
                    preview = true;
                }
                if ui.button("Apply").clicked() {
                    apply = true;
                }
                if ui
                    .add_enabled(
                        studio.build_field_plan.is_some(),
                        egui::Button::new("Insert reference"),
                    )
                    .clicked()
                {
                    insert = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_build_field();
    }
    if apply {
        if let Err(message) = studio.apply_build_field() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if insert {
        if let Err(message) = studio.insert_build_reference() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.build_field_open = false;
    }
}

/// Outgoing artifacts: locate a variant's published file in a listing.
fn artifacts_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.artifacts_open {
        return;
    }
    let mut preview = false;
    let mut close = false;
    egui::Window::new("Outgoing Artifacts")
        .collapsible(false)
        .resizable(true)
        .default_width(600.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Listing: one `module variant file kind` per line")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.artifacts_listing)
                    .code_editor()
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Module").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.artifacts_module)
                        .desired_width(120.0)
                        .hint_text(":app"),
                );
                ui.label(RichText::new("Variant").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.artifacts_variant)
                        .desired_width(100.0)
                        .hint_text("debug"),
                );
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Outputs dir").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.artifacts_outputs_dir)
                        .desired_width(320.0)
                        .hint_text("build/outputs"),
                );
            });
            if let Some(error) = &studio.artifacts_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(report) = &studio.artifacts_report {
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "{} {} {}",
                        report.artifact.module, report.artifact.variant, report.artifact.kind
                    ))
                    .size(11.0),
                );
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&report.path).monospace().size(10.5));
                    if ui.small_button("Copy path").clicked() {
                        ui.ctx().copy_text(report.path.clone());
                    }
                });
                ui.label(RichText::new(&report.summary).size(10.0).color(MUTED));
            }
            ui.horizontal(|ui| {
                if ui.button("Locate").clicked() {
                    preview = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_artifacts();
    }
    if close {
        studio.artifacts_open = false;
    }
}

/// Forced rerun: compare before/after logs and show the re-executed tasks.
fn rerun_proof_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.rerun_open {
        return;
    }
    let mut preview = false;
    let mut run = false;
    let mut close = false;
    egui::Window::new("Forced Rerun")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Tasks").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.rerun_tasks)
                        .desired_width(260.0)
                        .hint_text("assembleDebug"),
                );
            });
            let tasks: Vec<String> = studio
                .rerun_tasks
                .split_whitespace()
                .map(str::to_string)
                .collect();
            let command = crate::reruntasks::rerun_command(&tasks);
            ui.horizontal(|ui| {
                ui.label(RichText::new(&command).monospace().size(10.0).color(MUTED));
                if ui.small_button("Copy command").clicked() {
                    ui.ctx().copy_text(command.clone());
                }
            });
            ui.columns(2, |columns| {
                columns[0].label(RichText::new("Before").size(11.0).color(MUTED));
                columns[0].add(
                    egui::TextEdit::multiline(&mut studio.rerun_before)
                        .code_editor()
                        .desired_rows(8)
                        .desired_width(f32::INFINITY),
                );
                columns[1].label(RichText::new("After").size(11.0).color(MUTED));
                columns[1].add(
                    egui::TextEdit::multiline(&mut studio.rerun_after)
                        .code_editor()
                        .desired_rows(8)
                        .desired_width(f32::INFINITY),
                );
            });
            if let Some(error) = &studio.rerun_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(proof) = &studio.rerun_proof {
                ui.separator();
                ui.label(
                    RichText::new(if proof.proven {
                        "Rerun proven: a task re-executed and a fresh marker appeared."
                    } else {
                        "Not proven: need a re-executed task and a fresh marker."
                    })
                    .size(11.0)
                    .color(if proof.proven { RUN_GREEN } else { WARNING }),
                );
                ui.label(RichText::new(&proof.summary).size(10.5).color(MUTED));
                for task in &proof.reexecuted {
                    ui.label(RichText::new(task).monospace().size(10.5));
                }
                if let Some(marker) = &proof.marker {
                    ui.label(
                        RichText::new(format!("Output marker: {marker}"))
                            .monospace()
                            .size(10.5),
                    );
                }
            }
            ui.horizontal(|ui| {
                if ui.button("Check logs").clicked() {
                    preview = true;
                }
                if ui.button("Run forced rerun").clicked() {
                    run = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_rerun_proof();
    }
    if run {
        if let Err(message) = studio.run_forced_rerun() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.rerun_open = false;
    }
}

/// Compare two APK entry listings and explain the size change.
fn apk_compare_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.apk_compare_open {
        return;
    }
    let mut preview = false;
    let mut close = false;
    egui::Window::new("Compare APKs")
        .collapsible(false)
        .resizable(true)
        .default_width(760.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Entry listing: one `path size [compressed]` per line")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.columns(2, |columns| {
                let old_label = columns[0].label(RichText::new("Old build").size(11.0).color(MUTED));
                columns[0]
                    .add(
                        egui::TextEdit::multiline(&mut studio.apk_compare_old)
                            .code_editor()
                            .desired_rows(8)
                            .desired_width(f32::INFINITY),
                    )
                    .labelled_by(old_label.id);
                let new_label = columns[1].label(RichText::new("New build").size(11.0).color(MUTED));
                columns[1]
                    .add(
                        egui::TextEdit::multiline(&mut studio.apk_compare_new)
                            .code_editor()
                            .desired_rows(8)
                            .desired_width(f32::INFINITY),
                    )
                    .labelled_by(new_label.id);
            });
            if let Some(error) = &studio.apk_compare_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(report) = &studio.apk_compare_report {
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&report.summary).size(11.5));
                    if ui.small_button("Copy summary").clicked() {
                        ui.ctx().copy_text(report.summary.clone());
                    }
                });
                ui.label(
                    RichText::new(format!(
                        "{} changed, {} added, {} removed",
                        report.changed, report.added, report.removed
                    ))
                    .size(10.5)
                    .color(MUTED),
                );
                egui::ScrollArea::vertical()
                    .max_height(220.0)
                    .show(ui, |ui| {
                        for (path, size, compressed) in report.rows.iter().take(100) {
                            if *size == 0 && *compressed == 0 {
                                continue;
                            }
                            ui.label(
                                RichText::new(format!(
                                    "{size:+} B ({compressed:+} compressed) {path}"
                                ))
                                .monospace()
                                .size(10.0),
                            );
                        }
                    });
            }
            ui.horizontal(|ui| {
                if ui.button("Compare").clicked() {
                    preview = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_apk_compare();
    }
    if close {
        studio.apk_compare_open = false;
    }
}

/// DEX method counts per file and the multidex limit.
fn dex_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.dex_open {
        return;
    }
    let mut preview = false;
    let mut close = false;
    egui::Window::new("DEX Method Counts")
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("dexcount output: `name defined referenced` per line")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.dex_output_text)
                    .code_editor()
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Method limit").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.dex_limit)
                        .desired_width(90.0),
                );
            });
            if let Some(error) = &studio.dex_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(report) = &studio.dex_report {
                ui.separator();
                ui.label(
                    RichText::new(&report.summary)
                        .size(11.0)
                        .color(if report.needs_multidex { WARNING } else { MUTED }),
                );
                egui::Grid::new("dex-rows").num_columns(4).show(ui, |ui| {
                    for header in ["DEX", "Defined", "Referenced", "Headroom"] {
                        ui.label(RichText::new(header).size(10.0).color(MUTED));
                    }
                    ui.end_row();
                    for row in &report.rows {
                        ui.label(RichText::new(&row.dex).monospace().size(10.0));
                        ui.label(RichText::new(row.defined.to_string()).size(10.0));
                        ui.label(RichText::new(row.referenced.to_string()).size(10.0));
                        ui.label(
                            RichText::new(if row.over_limit {
                                "over limit".to_string()
                            } else {
                                row.headroom.to_string()
                            })
                            .size(10.0)
                            .color(if row.over_limit { ERROR } else { MUTED }),
                        );
                        ui.end_row();
                    }
                });
            }
            ui.horizontal(|ui| {
                if ui.button("Count").clicked() {
                    preview = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_dex();
    }
    if close {
        studio.dex_open = false;
    }
}

/// Vehicle properties: change one value and name the Car API callback.
fn vehicle_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.vehicle_open {
        return;
    }
    let mut preview = false;
    let mut apply = false;
    let mut close = false;
    egui::Window::new("Vehicle Properties")
        .collapsible(false)
        .resizable(true)
        .default_width(600.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Car service listing: `0xID NAME value=`")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.vehicle_text)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Property id").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.vehicle_id)
                        .desired_width(120.0)
                        .hint_text("0x11400400"),
                );
                ui.label(RichText::new("Value").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.vehicle_value)
                        .desired_width(120.0)
                        .hint_text("26"),
                );
            });
            if let Some(error) = &studio.vehicle_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(update) = &studio.vehicle_update {
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "{}: {} -> {}",
                        update.name, update.before, update.after
                    ))
                    .size(11.0),
                );
                ui.label(
                    RichText::new(if update.callback.is_empty() {
                        "No Car API callback for this property.".to_string()
                    } else {
                        format!("Car API callback: {}", update.callback)
                    })
                    .size(10.5)
                    .color(if update.callback.is_empty() { WARNING } else { RUN_GREEN }),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Preview").clicked() {
                    preview = true;
                }
                if ui
                    .add_enabled(studio.vehicle_update.is_some(), egui::Button::new("Apply"))
                    .clicked()
                {
                    apply = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_vehicle_update();
    }
    if apply {
        studio.apply_vehicle_update();
    }
    if close {
        studio.vehicle_open = false;
    }
}

/// Virtual sensor: tilt the device and inject the gravity sample.
fn sensor_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.sensor_open {
        return;
    }
    let mut rotation: Option<&str> = None;
    let mut send = false;
    let mut close = false;
    egui::Window::new("Virtual Sensor")
        .collapsible(false)
        .resizable(false)
        .default_width(360.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(&studio.sensor_summary)
                    .monospace()
                    .size(11.0),
            );
            ui.label(
                RichText::new(&studio.sensor_command)
                    .monospace()
                    .size(10.0)
                    .color(MUTED),
            );
            ui.separator();
            ui.horizontal(|ui| {
                for (label, delta) in [
                    ("Up", "up"), ("Down", "down"), ("Left", "left"), ("Right", "right"),
                ] {
                    if ui.button(label).clicked() {
                        rotation = Some(delta);
                    }
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Send sample").clicked() {
                    send = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if let Some(delta) = rotation {
        studio.sensor_rotate(delta);
    }
    if send {
        if let Err(message) = studio.send_sensor_pose() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.sensor_open = false;
    }
}

/// Gradle user home: precedence, the isolated-cache command and its check.
fn gradle_home_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.gradle_home_open {
        return;
    }
    let mut recompute = false;
    let mut verify = false;
    let mut close = false;
    egui::Window::new("Gradle User Home")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            for (label, value) in [
                ("Command line (-g)", &mut studio.gradle_home_cli),
                ("GRADLE_USER_HOME", &mut studio.gradle_home_env),
                ("Default", &mut studio.gradle_home_default),
            ] {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(label).size(11.0).color(MUTED));
                    ui.add(egui::TextEdit::singleline(value).desired_width(380.0));
                });
            }
            ui.label(RichText::new("gradle.properties").size(11.0).color(MUTED));
            ui.add(
                egui::TextEdit::multiline(&mut studio.gradle_home_properties)
                    .code_editor()
                    .desired_rows(4)
                    .desired_width(f32::INFINITY),
            );
            if let Some(error) = &studio.gradle_home_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if !studio.gradle_home_message.is_empty() {
                ui.label(RichText::new(&studio.gradle_home_message).size(11.0));
            }
            let command = crate::gradlehome::command(&studio.gradle_home_effective, "help");
            ui.horizontal(|ui| {
                ui.label(RichText::new(&command).monospace().size(10.0).color(MUTED));
                if ui.small_button("Copy command").clicked() {
                    ui.ctx().copy_text(command.clone());
                }
            });
            ui.label(
                RichText::new("Captured Gradle output (to verify the effective home)")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.gradle_home_output)
                    .code_editor()
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                if ui.button("Recompute").clicked() {
                    recompute = true;
                }
                if ui.button("Verify output").clicked() {
                    verify = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if recompute {
        studio.recompute_gradle_home();
    }
    if verify {
        studio.verify_gradle_home();
    }
    if close {
        studio.gradle_home_open = false;
    }
}

/// Packaged resources: IDs, names and every configuration value.
fn restable_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.restable_open {
        return;
    }
    let mut preview = false;
    let mut close = false;
    egui::Window::new("Packaged Resources")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Paste `aapt2 dump resources` output")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.restable_dump_text)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Filter").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.restable_query)
                        .desired_width(260.0)
                        .hint_text("name, kind or 0x7f... id"),
                );
            });
            if let Some(error) = &studio.restable_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if !studio.restable_message.is_empty() {
                ui.label(RichText::new(&studio.restable_message).size(11.0));
            }
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .show(ui, |ui| {
                    for set in &studio.restable_variants {
                        ui.label(
                            RichText::new(format!(
                                "{:#010x} {}/{}",
                                set.id, set.kind, set.name
                            ))
                            .monospace()
                            .size(10.5),
                        );
                        for (config, value) in &set.values {
                            ui.label(
                                RichText::new(format!("    {config}: {value}"))
                                    .monospace()
                                    .size(10.0)
                                    .color(MUTED),
                            );
                        }
                    }
                });
            ui.horizontal(|ui| {
                if ui.button("Show values").clicked() {
                    preview = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_restable();
    }
    if close {
        studio.restable_open = false;
    }
}

/// Keystore creation: validated fields and the keytool commands to copy.
fn keystore_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.keystore_open {
        return;
    }
    let mut preview = false;
    let mut close = false;
    egui::Window::new("Create Keystore")
        .collapsible(false)
        .resizable(true)
        .default_width(620.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            egui::Grid::new("keystore-fields")
                .num_columns(2)
                .show(ui, |ui| {
                    for (label, value) in [
                        ("Path", &mut studio.keystore_path),
                        ("Alias", &mut studio.keystore_alias),
                        ("DName", &mut studio.keystore_dname),
                        ("Validity (days)", &mut studio.keystore_validity),
                        ("Key size", &mut studio.keystore_key_size),
                    ] {
                        ui.label(RichText::new(label).size(11.0).color(MUTED));
                        ui.add(egui::TextEdit::singleline(value).desired_width(360.0));
                        ui.end_row();
                    }
                    ui.label(RichText::new("Password").size(11.0).color(MUTED));
                    ui.add(
                        egui::TextEdit::singleline(&mut studio.keystore_password)
                            .password(true)
                            .desired_width(360.0),
                    );
                    ui.end_row();
                    ui.label(RichText::new("Key password").size(11.0).color(MUTED));
                    ui.add(
                        egui::TextEdit::singleline(&mut studio.keystore_key_password)
                            .password(true)
                            .desired_width(360.0),
                    );
                    ui.end_row();
                });
            if let Some(error) = &studio.keystore_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(plan) = &studio.keystore_plan {
                ui.separator();
                ui.label(RichText::new(&plan.summary).size(11.0));
                for command in [&plan.create, &plan.inspect, &plan.export] {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(command).monospace().size(10.0));
                        if ui.small_button("Copy").clicked() {
                            ui.ctx().copy_text(command.to_string());
                        }
                    });
                }
                ui.label(
                    RichText::new("keytool prompts for the passwords; they stay out of the command line.")
                        .size(9.5)
                        .color(MUTED),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Prepare commands").clicked() {
                    preview = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_keystore();
    }
    if close {
        studio.keystore_open = false;
    }
}

/// Bundle deployment: filter the splits for one device and install them.
fn bundle_deploy_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.bundle_deploy_open {
        return;
    }
    let mut preview = false;
    let mut install = false;
    let mut close = false;
    egui::Window::new("Bundle Deployment")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Split listing from bundletool (one APK path per line)")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.bundle_splits_text)
                    .code_editor()
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                for (label, value, width) in [
                    ("Serial", &mut studio.bundle_serial, 140.0),
                    ("ABI", &mut studio.bundle_abi, 80.0),
                    ("Density", &mut studio.bundle_density, 70.0),
                    ("Language", &mut studio.bundle_language, 50.0),
                    ("SDK", &mut studio.bundle_sdk, 40.0),
                ] {
                    ui.label(RichText::new(label).size(11.0).color(MUTED));
                    ui.add(egui::TextEdit::singleline(value).desired_width(width));
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new(".apks").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.bundle_apks_path)
                        .desired_width(300.0),
                );
            });
            if let Some(error) = &studio.bundle_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(plan) = &studio.bundle_plan {
                ui.separator();
                ui.label(RichText::new(&plan.summary).size(11.0));
                for command in [&plan.install, &plan.bundletool] {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(command).monospace().size(10.0));
                        if ui.small_button("Copy").clicked() {
                            ui.ctx().copy_text(command.to_string());
                        }
                    });
                }
                ui.label(
                    RichText::new(&plan.device_spec)
                        .monospace()
                        .size(9.5)
                        .color(MUTED),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Preview").clicked() {
                    preview = true;
                }
                if ui
                    .add_enabled(
                        studio
                            .bundle_plan
                            .as_ref()
                            .map(|plan| !plan.apks.is_empty())
                            .unwrap_or(false),
                        egui::Button::new("Install"),
                    )
                    .clicked()
                {
                    install = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_bundle_deploy();
    }
    if install {
        if let Err(message) = studio.run_bundle_install() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.bundle_deploy_open = false;
    }
}

/// DEX classes narrowed to one package namespace and drawn as a tree.
fn dex_filter_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.dex_filter_open {
        return;
    }
    let mut preview = false;
    let mut close = false;
    egui::Window::new("DEX Packages")
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Class listing: `fully.qualified.Class method-count`")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.dex_filter_text)
                    .code_editor()
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Namespace").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.dex_filter_namespace)
                        .desired_width(260.0)
                        .hint_text("com.example.app"),
                );
            });
            if let Some(error) = &studio.dex_filter_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(view) = &studio.dex_filter_view {
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "{} class(es), {} method(s) in {}",
                        view.classes,
                        view.methods,
                        if view.namespace.is_empty() {
                            "all packages"
                        } else {
                            view.namespace.as_str()
                        }
                    ))
                    .size(11.0),
                );
                egui::ScrollArea::vertical()
                    .max_height(240.0)
                    .show(ui, |ui| {
                        for (_, row) in &view.rows {
                            ui.label(RichText::new(row).monospace().size(10.0));
                        }
                    });
            }
            ui.horizontal(|ui| {
                if ui.button("Filter").clicked() {
                    preview = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_dex_filter();
    }
    if close {
        studio.dex_filter_open = false;
    }
}

/// Final SDK declarations from the packaged manifest.
fn sdkdecls_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.sdkdecls_open {
        return;
    }
    let mut preview = false;
    let mut close = false;
    egui::Window::new("Final SDK Declarations")
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Packaged AndroidManifest.xml")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.sdkdecls_text)
                    .code_editor()
                    .desired_rows(10)
                    .desired_width(f32::INFINITY),
            );
            if let Some(error) = &studio.sdkdecls_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(report) = &studio.sdkdecls_report {
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "{} - effective target {}",
                        report.summary, report.effective_target
                    ))
                    .size(11.0),
                );
                if report.min_above_target {
                    ui.label(
                        RichText::new("minSdk is above targetSdk.")
                            .size(10.5)
                            .color(WARNING),
                    );
                }
                if report.target_above_compile {
                    ui.label(
                        RichText::new("targetSdk is above compileSdk.")
                            .size(10.5)
                            .color(WARNING),
                    );
                }
            }
            ui.horizontal(|ui| {
                if ui.button("Read declarations").clicked() {
                    preview = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_sdkdecls();
    }
    if close {
        studio.sdkdecls_open = false;
    }
}

/// Packaged XML: show a compiled entry as readable text.
fn xml_preview_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.xml_preview_open {
        return;
    }
    let mut preview = false;
    let mut close = false;
    egui::Window::new("Packaged XML")
        .collapsible(false)
        .resizable(true)
        .default_width(600.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Paste `aapt2 dump xmltree` output for one entry")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.xml_preview_text)
                    .code_editor()
                    .desired_rows(10)
                    .desired_width(f32::INFINITY),
            );
            match &studio.xml_preview {
                Some(crate::packagedxmlpreview::Preview::Binary) => {
                    ui.label(
                        RichText::new(
                            "Binary XML: run `aapt2 dump xmltree` and paste the text.",
                        )
                        .size(11.0)
                        .color(WARNING),
                    );
                }
                Some(crate::packagedxmlpreview::Preview::Readable {
                    tree, summary, ..
                }) => {
                    ui.separator();
                    ui.label(RichText::new(summary).size(11.0));
                    egui::ScrollArea::vertical()
                        .max_height(240.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new(tree).monospace().size(10.0));
                        });
                }
                None => {}
            }
            ui.horizontal(|ui| {
                if ui.button("Preview").clicked() {
                    preview = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_xml_entry();
    }
    if close {
        studio.xml_preview_open = false;
    }
}

/// APK size: exact on-disk bytes and the labelled download estimate.
fn size_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.size_open {
        return;
    }
    let mut preview = false;
    let mut close = false;
    egui::Window::new("APK Size")
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Entries: `path size [compressed]` per line")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.size_entries_text)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
            if let Some(error) = &studio.size_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(report) = &studio.size_report {
                ui.separator();
                ui.label(RichText::new(crate::downloadsize::label(report)).size(11.5));
                ui.label(
                    RichText::new(crate::downloadsize::summary(report))
                        .size(10.5)
                        .color(MUTED),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Estimate").clicked() {
                    preview = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_size();
    }
    if close {
        studio.size_open = false;
    }
}

/// Backup/restore: token lookup and the SharedPreferences verdict.
fn backup_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.backup_open {
        return;
    }
    let mut preview = false;
    let mut close = false;
    egui::Window::new("Backup and Restore")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Package").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.backup_package)
                        .desired_width(260.0)
                        .hint_text("com.example.app"),
                );
                ui.label(RichText::new("Header").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.backup_header_text)
                        .desired_width(160.0)
                        .hint_text("ANDROID BACKUP"),
                );
            });
            ui.label(
                RichText::new("`bmgr list sets` output")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.backup_sets)
                    .code_editor()
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );
            ui.columns(2, |columns| {
                columns[0].label(RichText::new("Preferences before").size(11.0).color(MUTED));
                columns[0].add(
                    egui::TextEdit::multiline(&mut studio.backup_prefs_before)
                        .code_editor()
                        .desired_rows(5)
                        .desired_width(f32::INFINITY),
                );
                columns[1].label(RichText::new("Preferences after").size(11.0).color(MUTED));
                columns[1].add(
                    egui::TextEdit::multiline(&mut studio.backup_prefs_after)
                        .code_editor()
                        .desired_rows(5)
                        .desired_width(f32::INFINITY),
                );
            });
            if let Some(error) = &studio.backup_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(plan) = &studio.backup_plan {
                ui.separator();
                ui.label(
                    RichText::new(&plan.summary)
                        .size(11.0)
                        .color(if plan.restored { RUN_GREEN } else { WARNING }),
                );
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&plan.command).monospace().size(10.5));
                    if ui.small_button("Copy restore").clicked() {
                        ui.ctx().copy_text(plan.command.clone());
                    }
                });
                for difference in &plan.differences {
                    ui.label(RichText::new(difference).monospace().size(10.0).color(ERROR));
                }
            }
            ui.horizontal(|ui| {
                if ui.button("Check").clicked() {
                    preview = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_backup_plan();
    }
    if close {
        studio.backup_open = false;
    }
}

/// Reverse port mapping: create a tunnel, then remove it exactly once.
fn reverse_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.reverse_open {
        return;
    }
    let mut preview = false;
    let mut create = false;
    let mut remove = false;
    let mut close = false;
    egui::Window::new("Reverse Port Mapping")
        .collapsible(false)
        .resizable(true)
        .default_width(600.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Current `adb reverse --list` output")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.reverse_listing)
                    .code_editor()
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Serial").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.reverse_serial)
                        .desired_width(130.0),
                );
                ui.label(RichText::new("Device port").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.reverse_remote)
                        .desired_width(60.0),
                );
                ui.label(RichText::new("Host port").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.reverse_local)
                        .desired_width(60.0),
                );
            });
            if let Some(error) = &studio.reverse_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if !studio.reverse_message.is_empty() {
                ui.label(
                    RichText::new(&studio.reverse_message)
                        .monospace()
                        .size(10.5)
                        .color(MUTED),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Preview").clicked() {
                    preview = true;
                }
                if ui
                    .add_enabled(studio.reverse_tunnel.is_some(), egui::Button::new("Create"))
                    .clicked()
                {
                    create = true;
                }
                if ui
                    .add_enabled(
                        studio
                            .reverse_tunnel
                            .as_ref()
                            .map(|tunnel| tunnel.active)
                            .unwrap_or(false),
                        egui::Button::new("Remove"),
                    )
                    .clicked()
                {
                    remove = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_reverse();
    }
    if create {
        if let Err(message) = studio.run_reverse_create() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if remove {
        if let Err(message) = studio.run_reverse_remove() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.reverse_open = false;
    }
}

/// Persistent device shell: the working directory survives between commands.
fn devshell_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.devshell_open {
        return;
    }
    let mut run = false;
    let mut clear = false;
    let mut close = false;
    egui::Window::new("Device Shell")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(format!("cwd {}", studio.devshell_cwd))
                    .monospace()
                    .size(11.0)
                    .color(MUTED),
            );
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(&studio.devshell_output)
                            .monospace()
                            .size(10.0),
                    );
                });
            ui.horizontal(|ui| {
                let response = ui.add(
                    egui::TextEdit::singleline(&mut studio.devshell_input)
                        .hint_text("ls -l /sdcard")
                        .desired_width(420.0),
                );
                if ui.button("Run").clicked()
                    || (response.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                {
                    run = true;
                }
                if ui.button("Clear").clicked() {
                    clear = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if run {
        if let Err(message) = studio.run_devshell_command() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if clear {
        studio.clear_devshell();
    }
    if close {
        studio.devshell_open = false;
    }
}

/// Runtime permissions: the revoke commands and the policy-blocked ones.
fn perms_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.perms_open {
        return;
    }
    let mut preview = false;
    let mut close = false;
    egui::Window::new("Runtime Permissions")
        .collapsible(false)
        .resizable(true)
        .default_width(600.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Package").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.perms_package)
                        .desired_width(300.0)
                        .hint_text("dev.rstudio.fixture.free"),
                );
            });
            ui.label(
                RichText::new("Fixture dump: `permission granted=true policy=false`")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.perms_dump_text)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
            if let Some(error) = &studio.perms_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if !studio.perms_commands.is_empty() {
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} revoke command(s)",
                            studio.perms_commands.len()
                        ))
                        .size(11.0),
                    );
                    if ui.small_button("Copy all").clicked() {
                        ui.ctx().copy_text(studio.perms_commands.join("\n"));
                    }
                });
                for command in &studio.perms_commands {
                    ui.label(RichText::new(command).monospace().size(10.0));
                }
            }
            for blocked in &studio.perms_blocked {
                ui.label(
                    RichText::new(format!("{blocked}: fixed by device policy"))
                        .size(10.5)
                        .color(WARNING),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Prepare").clicked() {
                    preview = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_perms();
    }
    if close {
        studio.perms_open = false;
    }
}

/// Dumpsys viewer: one service, narrowed to a section or a search term.
fn dumpsys_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.dumpsys_open {
        return;
    }
    let mut preview = false;
    let mut close = false;
    egui::Window::new("Device State Dump")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Paste a combined `adb shell dumpsys` report")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.dumpsys_report_text)
                    .code_editor()
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Service").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.dumpsys_service)
                        .desired_width(130.0)
                        .hint_text("activity"),
                );
                ui.label(RichText::new("Section").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.dumpsys_section)
                        .desired_width(130.0)
                        .hint_text("optional"),
                );
                ui.label(RichText::new("Search").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.dumpsys_needle)
                        .desired_width(130.0)
                        .hint_text("optional"),
                );
            });
            if let Some(error) = &studio.dumpsys_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(view) = &studio.dumpsys_view {
                ui.separator();
                ui.label(RichText::new(&view.summary).size(11.0));
                egui::ScrollArea::vertical()
                    .max_height(240.0)
                    .show(ui, |ui| {
                        for line in &view.lines {
                            ui.label(RichText::new(line).monospace().size(10.0));
                        }
                    });
            }
            ui.horizontal(|ui| {
                if ui.button("Show").clicked() {
                    preview = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_dumpsys();
    }
    if close {
        studio.dumpsys_open = false;
    }
}

/// Clear application data: destructive commands plus the relaunch verdict.
fn appdata_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.appdata_open {
        return;
    }
    let mut clear = false;
    let mut uninstall = false;
    let mut check = false;
    let mut close = false;
    egui::Window::new("Application Data")
        .collapsible(false)
        .resizable(true)
        .default_width(620.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Serial").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.appdata_serial)
                        .desired_width(150.0),
                );
                ui.label(RichText::new("Package").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.appdata_package)
                        .desired_width(280.0)
                        .hint_text("com.example.fixture"),
                );
            });
            if let Some(error) = &studio.appdata_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            ui.label(
                RichText::new("`pm clear` output")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::singleline(&mut studio.appdata_output)
                    .desired_width(f32::INFINITY),
            );
            ui.columns(2, |columns| {
                columns[0].label(RichText::new("Preferences before").size(11.0).color(MUTED));
                columns[0].add(
                    egui::TextEdit::multiline(&mut studio.appdata_before)
                        .code_editor()
                        .desired_rows(5)
                        .desired_width(f32::INFINITY),
                );
                columns[1].label(RichText::new("Preferences after").size(11.0).color(MUTED));
                columns[1].add(
                    egui::TextEdit::multiline(&mut studio.appdata_after)
                        .code_editor()
                        .desired_rows(5)
                        .desired_width(f32::INFINITY),
                );
            });
            if let Some(outcome) = &studio.appdata_outcome {
                ui.separator();
                ui.label(
                    RichText::new(&outcome.summary)
                        .size(11.0)
                        .color(if outcome.verified { RUN_GREEN } else { WARNING }),
                );
                for (key, value) in &outcome.remaining {
                    ui.label(
                        RichText::new(format!("{key}={value}"))
                            .monospace()
                            .size(10.0)
                            .color(ERROR),
                    );
                }
            }
            ui.horizontal(|ui| {
                if ui
                    .button("Clear data")
                    .on_hover_text("pm clear: deletes this package's data")
                    .clicked()
                {
                    clear = true;
                }
                if ui.button("Uninstall").clicked() {
                    uninstall = true;
                }
                if ui.button("Check result").clicked() {
                    check = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if clear {
        if let Err(message) = studio.run_clear_appdata() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if uninstall {
        if let Err(message) = studio.run_uninstall_appdata() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if check {
        studio.check_appdata();
    }
    if close {
        studio.appdata_open = false;
    }
}

/// Application info: the settings intent and the installed version it shows.
fn appinfo_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.appinfo_open {
        return;
    }
    let mut preview = false;
    let mut open = false;
    let mut close = false;
    egui::Window::new("Application Info")
        .collapsible(false)
        .resizable(true)
        .default_width(600.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Serial").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.appinfo_serial)
                        .desired_width(150.0),
                );
                ui.label(RichText::new("Package").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.appinfo_package)
                        .desired_width(280.0)
                        .hint_text("com.example.app"),
                );
            });
            ui.label(
                RichText::new("Paste `adb shell dumpsys package <package>` (optional)")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.appinfo_dump)
                    .code_editor()
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
            if let Some(error) = &studio.appinfo_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(plan) = &studio.appinfo_plan {
                ui.separator();
                ui.label(
                    RichText::new(&plan.summary)
                        .size(11.0)
                        .color(if plan.system { WARNING } else { MUTED }),
                );
                ui.label(RichText::new(&plan.command).monospace().size(10.0));
            }
            ui.horizontal(|ui| {
                if ui.button("Preview").clicked() {
                    preview = true;
                }
                if ui
                    .add_enabled(studio.appinfo_plan.is_some(), egui::Button::new("Open on device"))
                    .clicked()
                {
                    open = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if preview {
        studio.preview_appinfo();
    }
    if open {
        if let Err(message) = studio.open_appinfo_on_device() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if close {
        studio.appinfo_open = false;
    }
}

/// Installed APK paths: base and splits, plus the pull commands.
fn apkpaths_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.apkpaths_open {
        return;
    }
    let mut locate = false;
    let mut preview = false;
    let mut close = false;
    egui::Window::new("Installed APK Paths")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Serial").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.apkpaths_serial)
                        .desired_width(150.0),
                );
                ui.label(RichText::new("Package").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.apkpaths_package)
                        .desired_width(280.0)
                        .hint_text("com.example.app"),
                );
            });
            ui.label(
                RichText::new("`pm path` output")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.apkpaths_output)
                    .code_editor()
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
            if let Some(error) = &studio.apkpaths_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(located) = &studio.apkpaths_located {
                ui.separator();
                ui.label(RichText::new(&located.summary).size(11.0));
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} pulls for {}",
                            located.pull.len(),
                            located.package
                        ))
                        .size(10.5)
                        .color(MUTED),
                    );
                    if ui.small_button("Copy pulls").clicked() {
                        ui.ctx().copy_text(located.pull.join("\n"));
                    }
                });
                for command in &located.pull {
                    ui.label(RichText::new(command).monospace().size(10.0));
                }
            }
            ui.horizontal(|ui| {
                if ui.button("Locate").clicked() {
                    locate = true;
                }
                if ui.button("Parse output").clicked() {
                    preview = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if locate {
        if let Err(message) = studio.run_apkpaths_locate() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if preview {
        studio.preview_apkpaths();
    }
    if close {
        studio.apkpaths_open = false;
    }
}

/// Device storage: `df /data`, labelled apart from the host disk.
fn storage_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.storage_open {
        return;
    }
    let mut read = false;
    let mut parse = false;
    let mut close = false;
    egui::Window::new("Device Storage")
        .collapsible(false)
        .resizable(true)
        .default_width(620.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Serial").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.storage_serial)
                        .desired_width(160.0),
                );
                ui.label(RichText::new("Low below").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.storage_threshold)
                        .desired_width(70.0)
                        .hint_text("1G"),
                );
            });
            ui.label(
                RichText::new("`adb shell df /data` output")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.storage_text)
                    .code_editor()
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            if let Some(error) = &studio.storage_error {
                ui.label(RichText::new(error.as_str()).size(11.0).color(ERROR));
            }
            if let Some(reading) = &studio.storage_reading {
                ui.separator();
                ui.label(
                    RichText::new(&reading.summary)
                        .size(11.5)
                        .color(if reading.low { WARNING } else { MUTED }),
                );
                ui.label(
                    RichText::new(format!(
                        "source: {}, {:.1}% free{}",
                        reading.source,
                        reading.percent,
                        if reading.low { " - low space" } else { "" }
                    ))
                    .size(10.5)
                    .color(MUTED),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Read from device").clicked() {
                    read = true;
                }
                if ui.button("Parse").clicked() {
                    parse = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if read {
        if let Err(message) = studio.run_storage_read() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if parse {
        studio.parse_storage();
    }
    if close {
        studio.storage_open = false;
    }
}

/// Virtual scene camera: move and look with the same inputs as the preview.
fn vcam_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.vcam_open {
        return;
    }
    let mut movement: Option<&str> = None;
    let mut reset = false;
    let mut close = false;
    egui::Window::new("Virtual Camera")
        .collapsible(false)
        .resizable(false)
        .default_width(320.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(&studio.vcam_summary)
                    .monospace()
                    .size(11.0),
            );
            ui.separator();
            for (label, input) in [
                ("W", "w"), ("S", "s"), ("A", "a"), ("D", "d"), ("Q", "q"), ("E", "e"),
            ] {
                ui.horizontal(|ui| {
                    if ui.button(format!("{label} move")).clicked() {
                        movement = Some(input);
                    }
                });
            }
            ui.horizontal(|ui| {
                for (label, input) in [
                    ("Left", "left"), ("Right", "right"), ("Up", "up"), ("Down", "down"),
                ] {
                    if ui.button(label).clicked() {
                        movement = Some(input);
                    }
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Reset").clicked() {
                    reset = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if let Some(input) = movement {
        studio.vcam_move(input);
    }
    if reset {
        studio.vcam_reset();
    }
    if close {
        studio.vcam_open = false;
    }
}

/// Composite Builds: included builds from the settings script.
fn composite_builds_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.composite_builds_open {
        return;
    }
    let builds = studio.composite_builds();
    let mut close = false;
    egui::Window::new("Composite Builds")
        .collapsible(false)
        .resizable(false)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            if builds.is_empty() {
                ui.label(
                    RichText::new("No included builds in settings.gradle(.kts).")
                        .size(11.0)
                        .color(MUTED),
                );
            } else {
                for line in crate::compositebuild::import_summary(&builds).lines() {
                    ui.label(RichText::new(line).monospace().size(10.5));
                }
            }
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if close {
        studio.composite_builds_open = false;
    }
}

/// Source Roots: handwritten and generated directories of the project.
fn source_roots_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.source_roots_open {
        return;
    }
    let mut close = false;
    egui::Window::new("Source Roots")
        .collapsible(false)
        .resizable(false)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new(crate::sourceroots::summary(&studio.source_roots)).size(11.0));
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for root in &studio.source_roots {
                        let tag = if root.generated { "generated" } else { "handwritten" };
                        let variant = match &root.variant {
                            Some(variant) => format!(", {variant}"),
                            None => String::new(),
                        };
                        ui.label(
                            RichText::new(format!(
                                "[{tag}] {}  {}{variant}",
                                root.kind, root.path
                            ))
                            .monospace()
                            .size(10.5),
                        );
                    }
                });
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if close {
        studio.source_roots_open = false;
    }
}

/// Generate Getters and Setters: pick fields, then insert accessors.
fn getters_setters_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.getters_setters_open {
        return;
    }
    let mut action: Option<(bool, bool)> = None;
    let mut close = false;
    egui::Window::new("Generate Getters and Setters")
        .collapsible(false)
        .resizable(false)
        .default_width(520.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    for (index, field) in studio.getters_setters_fields.iter().enumerate() {
                        let mut checked = studio
                            .getters_setters_selected
                            .get(index)
                            .copied()
                            .unwrap_or(false);
                        let label = format!("{} {}", field.ty, field.name);
                        if ui.checkbox(&mut checked, label).changed() {
                            if let Some(slot) = studio.getters_setters_selected.get_mut(index) {
                                *slot = checked;
                            }
                        }
                    }
                });
            ui.horizontal(|ui| {
                if ui.button("Getter").clicked() {
                    action = Some((true, false));
                }
                if ui.button("Setter").clicked() {
                    action = Some((false, true));
                }
                if ui.button("Getter and Setter").clicked() {
                    action = Some((true, true));
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if let Some((getters, setters)) = action {
        if let Err(message) = studio.apply_getters_setters(getters, setters) {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.getters_setters_open = false;
    }
}

/// Safe Delete (Alt+Delete): remaining usages and incomplete scan coverage
/// block the deletion and are listed so they can be reviewed first.
fn safe_delete_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.safe_delete_open {
        return;
    }
    let mut close = false;
    let mut force = false;
    let usages = studio.safe_delete_usages.clone();
    let symbol = studio.safe_delete_symbol.clone();
    let scan = studio.safe_delete_scan.clone();
    let verdict = scan.as_ref().map(|scan| scan.verdict());
    let can_force = scan
        .as_ref()
        .map(|scan| scan.allows_delete(true))
        .unwrap_or(false);
    let summary = scan
        .as_ref()
        .map(|scan| scan.summary())
        .unwrap_or_else(|| crate::safedelete::report(&usages));
    egui::Window::new("Safe Delete")
        .collapsible(false)
        .resizable(false)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            let (headline, color) = match verdict {
                Some(crate::safedelete::DeleteVerdict::Used) => (
                    format!(
                        "{symbol} is still used {} time(s); it was not deleted.",
                        usages.len()
                    ),
                    ERROR,
                ),
                Some(crate::safedelete::DeleteVerdict::Uncertain) => (
                    format!("{symbol} was not deleted: the usage scan was incomplete."),
                    WARNING,
                ),
                _ => (format!("{symbol} was not deleted."), ERROR),
            };
            ui.label(RichText::new(headline).size(11.0).color(color));
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    ui.label(RichText::new(summary.clone()).monospace().size(10.5));
                });
            ui.horizontal(|ui| {
                if can_force && ui.button("Delete anyway").clicked() {
                    force = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if force {
        if let Err(message) = studio.safe_delete_force() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.dismiss_safe_delete();
    }
}

/// Inline Variable (Ctrl+Alt+N): substitute the value and drop the declaration.
fn inline_var_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.inline_var_open {
        return;
    }
    let mut apply = false;
    let mut close = false;
    egui::Window::new("Inline Variable")
        .collapsible(false)
        .resizable(false)
        .default_width(360.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("Variable").size(11.0).color(MUTED));
            ui.text_edit_singleline(&mut studio.inline_var_name);
            ui.horizontal(|ui| {
                if ui.button("Inline").clicked() {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if apply {
        if let Err(message) = studio.apply_inline_var() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.inline_var_open = false;
    }
}

/// Introduce Variable (Ctrl+Alt+V): the selection becomes a named local.
fn introduce_var_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.introduce_var_open {
        return;
    }
    let mut apply = false;
    let mut close = false;
    egui::Window::new("Introduce Variable")
        .collapsible(false)
        .resizable(false)
        .default_width(360.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("Variable name").size(11.0).color(MUTED));
            ui.text_edit_singleline(&mut studio.introduce_var_name);
            ui.horizontal(|ui| {
                if ui.button("Introduce").clicked() {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if apply {
        if let Err(message) = studio.apply_introduce_var() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.introduce_var_open = false;
    }
}

/// Extract Method (Ctrl+Alt+M): the selection becomes a call to a generated
/// method appended after the enclosing function.
fn extract_method_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.extract_method_open {
        return;
    }
    let mut apply = false;
    let mut close = false;
    egui::Window::new("Extract Method")
        .collapsible(false)
        .resizable(false)
        .default_width(360.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("Method name").size(11.0).color(MUTED));
            ui.text_edit_singleline(&mut studio.extract_method_name);
            if let Some(preview) = studio.extract_method_preview() {
                ui.add_space(4.0);
                match preview {
                    Ok(extraction) => {
                        ui.label(RichText::new("Preview").size(11.0).color(MUTED));
                        ui.label(
                            RichText::new(&extraction.call)
                                .monospace()
                                .size(11.0)
                                .color(TEXT),
                        );
                        ui.label(
                            RichText::new(&extraction.method)
                                .monospace()
                                .size(11.0)
                                .color(TEXT),
                        );
                    }
                    Err(reason) => {
                        ui.label(RichText::new(reason).size(11.0).color(MUTED));
                    }
                }
            }
            ui.horizontal(|ui| {
                if ui.button("Extract").clicked() {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if apply {
        if let Err(message) = studio.apply_extract_method() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.extract_method_open = false;
    }
}

/// Move Class (F6): move a type to another package and repair its imports.
fn move_class_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.move_class_open {
        return;
    }
    let mut preview = false;
    let mut apply = false;
    let mut close = false;
    let plan = studio.move_class_plan.clone();
    egui::Window::new("Move Class")
        .collapsible(false)
        .resizable(false)
        .default_width(480.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                let caption = ui.label(RichText::new("Type").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.move_class_type)
                        .desired_width(200.0),
                )
                .labelled_by(caption.id);
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Target package").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.move_class_target)
                        .desired_width(260.0)
                        .hint_text("com.example.core"),
                );
            });
            if let Some(plan) = &plan {
                ui.label(
                    RichText::new(format!("{} -> {}", plan.source, plan.target))
                        .size(10.5)
                        .color(MUTED),
                );
                egui::ScrollArea::vertical()
                    .max_height(220.0)
                    .show(ui, |ui| {
                        for edit in &plan.edits {
                            ui.label(
                                RichText::new(format!("{}:{}", edit.path, edit.line))
                                    .size(10.0)
                                    .color(MUTED),
                            );
                            ui.label(
                                RichText::new(format!("- {}", edit.before))
                                    .monospace()
                                    .size(10.5),
                            );
                            ui.label(
                                RichText::new(format!("+ {}", edit.after))
                                    .monospace()
                                    .size(10.5),
                            );
                        }
                    });
            }
            ui.horizontal(|ui| {
                let semantic = studio.lsp.is_some();
                if ui.button("Preview").clicked() {
                    preview = true;
                }
                if ui.add_enabled(semantic, egui::Button::new("Apply")).clicked() {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
            if studio.lsp.is_none() {
                ui.label(
                    RichText::new(
                        "Move Class needs a Kotlin language server; the name-only plan is previewed but never applied.",
                    )
                    .size(10.5)
                    .color(MUTED),
                );
            }
        });
    if preview {
        studio.preview_move_class();
    }
    if apply {
        if let Err(message) = studio.apply_move_class() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.move_class_open = false;
    }
}

/// Change Signature (Ctrl+F6): add or remove a parameter, preview the call
/// sites, then rewrite the declaration and every call in one apply.
fn change_signature_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.change_signature_open {
        return;
    }
    let mut preview = false;
    let mut apply = false;
    let mut close = false;
    let count = studio.change_signature_preview.len();
    egui::Window::new("Change Signature")
        .collapsible(false)
        .resizable(false)
        .default_width(520.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                let caption = ui.label(RichText::new("Method").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.change_signature_method)
                        .desired_width(220.0),
                )
                .labelled_by(caption.id);
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Parameter").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.change_signature_param)
                        .desired_width(220.0)
                        .hint_text("name: Type = default"),
                );
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Index").size(11.0).color(MUTED));
                let index = ui.add(egui::Slider::new(
                    &mut studio.change_signature_index,
                    0..=32,
                ));
                index.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::accesskit::Role::Slider,
                        true,
                        "Parameter index",
                    )
                });
                ui.label(
                    RichText::new("empty parameter removes the index")
                        .size(10.0)
                        .color(MUTED),
                );
            });
            ui.horizontal(|ui| {
                if ui.button("Preview").clicked() {
                    preview = true;
                }
                if ui.button("Apply").clicked() {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
            if count > 0 {
                ui.label(
                    RichText::new(format!("{count} call site(s)"))
                        .size(10.5)
                        .color(MUTED),
                );
                egui::ScrollArea::vertical()
                    .max_height(240.0)
                    .show(ui, |ui| {
                        for site in &studio.change_signature_preview {
                            ui.label(
                                RichText::new(format!("{}:{}", site.path, site.line))
                                    .size(10.0)
                                    .color(MUTED),
                            );
                            ui.label(
                                RichText::new(format!("- {}", site.before))
                                    .monospace()
                                    .size(10.5),
                            );
                            ui.label(
                                RichText::new(format!("+ {}", site.after))
                                    .monospace()
                                    .size(10.5),
                            );
                        }
                    });
            }
        });
    if preview {
        studio.preview_change_signature();
    }
    if apply {
        if let Err(message) = studio.apply_change_signature() {
            studio.banner = Some(Banner::Error(message));
        }
    } else if close {
        studio.change_signature_open = false;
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
            let semantic = studio.lsp.is_some();
            ui.horizontal(|ui| {
                if ui.add_enabled(semantic, egui::Button::new("Rename")).clicked()
                    || (semantic && enter)
                {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
            if !semantic {
                ui.label(
                    RichText::new(
                        "Rename needs a Kotlin language server; no textual rewrite is performed without it.",
                    )
                    .size(10.5)
                    .color(MUTED),
                );
            }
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

/// Go to Implementation chooser (Ctrl+Alt+B) when more than one override
/// exists. A single result jumps straight there instead.
fn implementation_picker(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.impl_open {
        return;
    }
    let sites: Vec<(String, String, String, usize)> = studio
        .impl_sites()
        .iter()
        .map(|site| {
            (
                site.type_name.clone(),
                site.method.clone(),
                site.path.clone(),
                site.line,
            )
        })
        .collect();
    let mut chosen = None;
    egui::Window::new("Choose Implementation")
        .collapsible(false)
        .resizable(false)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            for (index, (type_name, method, path, line)) in sites.iter().enumerate() {
                let label = format!("{type_name}  ·  {method}");
                if ui.selectable_label(false, label).clicked() {
                    chosen = Some(index);
                }
                ui.label(
                    RichText::new(format!("{path}:{line}"))
                        .size(10.0)
                        .color(MUTED),
                );
            }
        });
    if let Some(index) = chosen {
        studio.open_impl_site(index);
    }
}

/// Quick Definition popup (Ctrl+Shift+I): the declaration without leaving the
/// call site.
fn definition_preview_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.definition_preview_open {
        return;
    }
    let Some(preview) = studio.definition_preview.clone() else {
        studio.definition_preview_open = false;
        return;
    };
    let mut close = false;
    egui::Window::new("Quick Definition")
        .collapsible(false)
        .resizable(false)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(format!("{}:{}", preview.path, preview.line))
                    .size(10.0)
                    .color(MUTED),
            );
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    ui.label(RichText::new(&preview.text).monospace().size(11.0));
                });
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if close {
        studio.definition_preview_open = false;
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
                            "{}  ({})",
                            crate::studio::format_timestamp(entry.stamp),
                            crate::byteunit::human(entry.bytes as u64)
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

/// New Module (RS-005): an Android library module, written and included.
fn new_module_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.new_module_open {
        return;
    }
    let mut create = false;
    let mut close = false;
    egui::Window::new("New Module")
        .collapsible(false)
        .resizable(false)
        .default_width(460.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("Android library module").size(10.5).color(MUTED));
            ui.horizontal(|ui| {
                ui.label(RichText::new("Module name").size(11.0));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.new_module_name)
                        .desired_width(260.0)
                        .hint_text("core_ui"),
                );
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Namespace").size(11.0));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.new_module_namespace)
                        .desired_width(260.0)
                        .hint_text("com.example.core_ui"),
                );
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Minimum SDK").size(11.0));
                ui.add(egui::Slider::new(&mut studio.new_module_min_sdk, 1..=99));
            });
            if let Some(error) = studio.new_module_error.clone() {
                ui.label(RichText::new(error).size(11.0).color(ERROR));
            }
            ui.horizontal(|ui| {
                if ui.button("Create").clicked() {
                    create = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if create {
        if let Err(message) = studio.create_module() {
            studio.new_module_error = Some(message);
        }
    }
    if close {
        studio.new_module_open = false;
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
                RichText::new(format!("Delete {name}? This cannot be undone."))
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

/// Hosted review checks (RS-684): one revision, failing jobs, their logs.
fn review_checks_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.review_open {
        return;
    }
    let review = crate::checkstatus::Review::new(
        &studio.review_revision,
        &studio.review_remote,
        &studio.review_text,
    );
    let mut open = true;
    let mut copy_url: Option<String> = None;
    egui::Window::new("Review Checks")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Revision").size(10.5).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.review_revision)
                        .desired_width(90.0),
                );
                ui.label(RichText::new("Remote").size(10.5).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.review_remote)
                        .desired_width(180.0),
                );
            });
            ui.label(RichText::new(review.summary()).size(10.5).color(MUTED));
            if !review.provider().is_empty() {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(review.provider())
                            .monospace()
                            .size(9.5)
                            .color(ACCENT),
                    );
                    if ui.small_button("Copy provider page").clicked() {
                        copy_url = Some(review.provider());
                    }
                });
            }
            ui.label(
                RichText::new("Paste the provider's check lines (name status [log url]):")
                    .size(10.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.review_text)
                    .desired_rows(6)
                    .desired_width(f32::INFINITY)
                    .font(egui::TextStyle::Monospace),
            );
            ui.separator();
            for check in &review.checks {
                ui.horizontal(|ui| {
                    let color = match check.status.as_str() {
                        "pass" => RUN_GREEN,
                        "fail" => ERROR,
                        "skipped" => MUTED,
                        _ => ACCENT,
                    };
                    ui.label(
                        RichText::new(&check.name)
                            .monospace()
                            .size(10.5)
                            .color(TEXT),
                    );
                    ui.label(RichText::new(&check.status).size(10.0).color(color));
                    match review.check_url(&check.name) {
                        Some(url) => {
                            ui.label(RichText::new(&url).monospace().size(9.5).color(MUTED));
                            if ui.small_button("Copy").clicked() {
                                copy_url = Some(url);
                            }
                        }
                        None => {
                            ui.label(RichText::new("no log").size(9.5).color(MUTED));
                        }
                    }
                });
            }
            if let Some(note) = studio.review_note.clone() {
                ui.label(RichText::new(note).size(10.0).color(MUTED));
            }
        });
    if let Some(url) = copy_url {
        ui.ctx().copy_text(url);
    }
    if !open {
        studio.review_open = false;
    }
}

/// Add to ignore rules (RS-319): one untracked path, one `.gitignore` rule.
fn ignore_rules_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    let Some(plan) = studio.ignore_plan.clone() else {
        return;
    };
    let mut open = true;
    let mut add = false;
    let mut cancel = false;
    egui::Window::new(format!("Add to Ignore Rules - {}", studio.ignore_path))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(420.0)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(format!("rule: {}", plan.pattern))
                    .monospace()
                    .size(11.0)
                    .color(TEXT),
            );
            ui.label(
                RichText::new(format!("kind: {}", plan.kind))
                    .size(10.5)
                    .color(MUTED),
            );
            ui.label(
                RichText::new(plan.summary())
                    .size(10.5)
                    .color(if plan.is_noop() { MUTED } else { RUN_GREEN }),
            );
            if let Some(rule) = &plan.covered_by {
                ui.label(
                    RichText::new(format!("Existing rule {rule} already matches this path."))
                        .size(10.0)
                        .color(MUTED),
                );
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!plan.is_noop(), egui::Button::new("Add Rule"))
                    .clicked()
                {
                    add = true;
                }
                if ui.small_button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
    if add {
        if let Err(message) = studio.apply_ignore() {
            studio.ignore_note = Some(message);
        }
    }
    if !open || cancel {
        studio.ignore_plan = None;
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
            if let Some(path) = view.title.strip_prefix("git diff - ").map(str::to_string) {
                if ui
                    .small_button("Revert Lines…")
                    .on_hover_text("Undo selected lines of this file's unstaged diff")
                    .clicked()
                {
                    if let Err(message) = studio.open_revert_session(&path) {
                        studio.banner = Some(Banner::Error(message));
                    }
                }
            }
            let show_id = ui.make_persistent_id("diff-show-whitespace");
            let ignore_id = ui.make_persistent_id("diff-ignore-whitespace");
            let word_id = ui.make_persistent_id("diff-word-level");
            let mut show: bool = ui.ctx().data(|data| data.get_temp(show_id)).unwrap_or(true);
            let mut ignore: bool =
                ui.ctx().data(|data| data.get_temp(ignore_id)).unwrap_or(false);
            let mut word: bool = ui.ctx().data(|data| data.get_temp(word_id)).unwrap_or(false);
            ui.horizontal(|ui| {
                ui.checkbox(&mut show, RichText::new("Show whitespace").size(10.5));
                ui.checkbox(
                    &mut ignore,
                    RichText::new("Ignore whitespace-only").size(10.5),
                );
                ui.checkbox(&mut word, RichText::new("Word-level").size(10.5))
                    .on_hover_text("Mark the exact changed words inside replaced lines");
            });
            ui.ctx().data_mut(|data| {
                data.insert_temp(show_id, show);
                data.insert_temp(ignore_id, ignore);
                data.insert_temp(word_id, word);
            });
            if let Some(merge_path) = view.title.strip_prefix("git diff - ").map(str::to_string) {
                ui.horizontal(|ui| {
                    if ui.small_button("Prepare Merge Tool").clicked() {
                        if let Err(message) = studio.open_external_merge(&merge_path) {
                            studio.merge_tool_note = Some(message);
                        }
                    }
                    if ui
                        .add_enabled(
                            studio.merge_tool_session.is_some(),
                            egui::Button::new("Launch Tool"),
                        )
                        .clicked()
                    {
                        if let Err(message) = studio.run_external_merge() {
                            studio.merge_tool_note = Some(message);
                        }
                    }
                    if ui
                        .add_enabled(
                            studio.merge_tool_session.is_some(),
                            egui::Button::new("Consume Resolved"),
                        )
                        .clicked()
                    {
                        if let Err(message) = studio.consume_external_merge() {
                            studio.merge_tool_note = Some(message);
                        }
                    }
                });
                if let Some(note) = studio.merge_tool_note.clone() {
                    ui.label(RichText::new(note).size(10.0).color(MUTED));
                }
            }
            let collapse_id = ui.make_persistent_id("diff-collapse-context");
            let mut collapse: bool =
                ui.ctx().data(|data| data.get_temp(collapse_id)).unwrap_or(false);
            ui.checkbox(&mut collapse, RichText::new("Collapse context").size(10.5))
                .on_hover_text("Fold long unchanged regions to one row");
            ui.ctx().data_mut(|data| {
                data.insert_temp(collapse_id, collapse);
            });
            let lines = if ignore {
                ignore_whitespace_changes(&view.lines)
            } else {
                view.lines.clone()
            };
            let lines = if collapse {
                let rows: Vec<crate::collapsecontext::Row> = lines
                    .iter()
                    .map(|line| crate::collapsecontext::Row {
                        kind: match line.kind {
                            crate::diff::DiffKind::Equal => "context",
                            crate::diff::DiffKind::Insert => "added",
                            crate::diff::DiffKind::Delete => "removed",
                        }
                        .to_string(),
                        text: line.text.clone(),
                    })
                    .collect();
                crate::collapsecontext::collapse(&rows, 2)
                    .into_iter()
                    .map(|row| crate::diff::DiffLine {
                        kind: match row.kind.as_str() {
                            "added" => crate::diff::DiffKind::Insert,
                            "removed" => crate::diff::DiffKind::Delete,
                            _ => crate::diff::DiffKind::Equal,
                        },
                        text: row.text,
                        left_line: None,
                        right_line: None,
                    })
                    .collect()
            } else {
                lines
            };
            ui.separator();
            egui::ScrollArea::both()
                .max_height(420.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut index = 0;
                    while index < lines.len() {
                        let line = &lines[index];
                        // A replaced line pair is narrowed to its changed words.
                        let paired = word
                            && line.kind == crate::diff::DiffKind::Delete
                            && lines.get(index + 1).map(|next| next.kind)
                                == Some(crate::diff::DiffKind::Insert);
                        if paired {
                            let next = &lines[index + 1];
                            let left = line.text.trim_end_matches(['\n', '\r']);
                            let right = next.text.trim_end_matches(['\n', '\r']);
                            let (left, right) = crate::diffwords::render_sides(left, right);
                            ui.label(
                                RichText::new(format!("- {left}"))
                                    .monospace()
                                    .size(11.0)
                                    .color(ERROR),
                            );
                            ui.label(
                                RichText::new(format!("+ {right}"))
                                    .monospace()
                                    .size(11.0)
                                    .color(RUN_GREEN),
                            );
                            index += 2;
                            continue;
                        }
                        let (marker, color) = match line.kind {
                            crate::diff::DiffKind::Equal => (" ", TEXT),
                            crate::diff::DiffKind::Insert => ("+", RUN_GREEN),
                            crate::diff::DiffKind::Delete => ("-", ERROR),
                        };
                        let text = line.text.trim_end_matches(['\n', '\r']);
                        let text = if show {
                            visible_whitespace(text)
                        } else {
                            text.to_string()
                        };
                        ui.label(
                            RichText::new(format!("{marker} {text}"))
                                .monospace()
                                .size(11.0)
                                .color(color),
                        );
                        index += 1;
                    }
                });
        });
    if !open {
        studio.diff_view = None;
    }
}

/// Line-level revert of the unstaged diff (RS-318).
fn revert_window(ui: &mut egui::Ui, studio: &mut Studio) {
    let Some(session) = studio.revert_session.clone() else {
        return;
    };
    let mut open = true;
    let mut apply = false;
    let mut cancel = false;
    let mut toggle: Option<(usize, usize)> = None;
    let mut select_all: Option<usize> = None;
    let mut clear: Option<usize> = None;
    egui::Window::new(format!("Revert Lines - {}", session.path()))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new(session.summary()).size(10.5).color(MUTED));
            egui::ScrollArea::vertical()
                .id_salt("revert-hunks")
                .max_height(360.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (hunk_index, hunk) in session.hunks().iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("@@ hunk {} @@", hunk_index + 1))
                                    .monospace()
                                    .size(10.5)
                                    .color(ACCENT),
                            );
                            if ui.small_button("All").clicked() {
                                select_all = Some(hunk_index);
                            }
                            if ui.small_button("Clear").clicked() {
                                clear = Some(hunk_index);
                            }
                        });
                        for (line_index, line) in hunk.lines.iter().enumerate() {
                            let marker = line.chars().next().unwrap_or(' ');
                            let body = line.get(1..).unwrap_or("");
                            let (color, changed) = match marker {
                                '+' => (RUN_GREEN, true),
                                '-' => (ERROR, true),
                                _ => (MUTED, false),
                            };
                            let label = RichText::new(format!("{marker} {body}"))
                                .monospace()
                                .size(10.5)
                                .color(color);
                            if changed {
                                if ui
                                    .selectable_label(
                                        session.is_selected(hunk_index, line_index),
                                        label,
                                    )
                                    .clicked()
                                {
                                    toggle = Some((hunk_index, line_index));
                                }
                            } else {
                                ui.label(label);
                            }
                        }
                        ui.separator();
                    }
                });
            if let Some(error) = studio.revert_error.clone() {
                ui.label(RichText::new(error).size(10.5).color(ERROR));
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        session.selected_count() > 0,
                        egui::Button::new("Revert Selected"),
                    )
                    .clicked()
                {
                    apply = true;
                }
                if ui.small_button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
    if let Some((hunk, line)) = toggle {
        studio.revert_toggle(hunk, line);
    }
    if let Some(hunk) = select_all {
        studio.revert_select_all(hunk);
    }
    if let Some(hunk) = clear {
        studio.revert_clear(hunk);
    }
    if apply {
        if let Err(message) = studio.apply_revert() {
            studio.revert_error = Some(message);
        }
    }
    if !open || cancel {
        studio.revert_session = None;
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
    let mut generated_chosen: Option<String> = None;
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
            // Generated sources live under build/, which the symbol index does
            // not scan; the source-root model can still resolve them by name.
            let generated = if studio.class_search_query.trim().is_empty() {
                None
            } else {
                studio.find_source_class(&studio.class_search_query)
            };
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
                    if let Some(entry) = &generated {
                        let file = std::path::Path::new(&entry.path)
                            .file_name()
                            .map(|name| name.to_string_lossy().to_string())
                            .unwrap_or_else(|| entry.path.clone());
                        let label = format!("C {}  (generated)  ({file})", entry.name);
                        if ui
                            .selectable_label(false, label)
                            .on_hover_text(&entry.path)
                            .clicked()
                        {
                            generated_chosen = Some(entry.path.clone());
                        }
                    }
                });
            if enter && !results.is_empty() {
                chosen = Some(0);
            }
        });
    if let Some(path) = generated_chosen {
        studio.open_at_line(std::path::Path::new(&path), 1);
        studio.class_search_open = false;
    } else if let Some(index) = chosen {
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
    let document = studio
        .doc()
        .map(|doc| doc.path.display().to_string())
        .unwrap_or_default();
    let blocks = studio
        .doc()
        .map(|doc| crate::markdown::blocks(&doc.text))
        .unwrap_or_default();
    let mut open_local: Option<String> = None;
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
                                ui.label(
                                    RichText::new(crate::htmlentities::decode(&block.text))
                                        .size(11.5)
                                        .color(TEXT),
                                );
                                ui.add_space(4.0);
                            }
                            crate::markdown::BlockKind::Bullet => {
                                ui.label(
                                    RichText::new(format!(
                                        "• {}",
                                        crate::htmlentities::decode(&block.text)
                                    ))
                                    .size(11.5)
                                    .color(TEXT),
                                );
                            }
                            crate::markdown::BlockKind::Quote => {
                                ui.label(
                                    RichText::new(format!(
                                        "▏ {}",
                                        crate::htmlentities::decode(&block.text)
                                    ))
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
                        // Inline links: a local target opens the project file,
                        // an external one stays plain text.
                        for link in crate::markdown::links(&block.text) {
                            let local = crate::markdown::local_path(&document, &link.target);
                            let text = markdown_link_text(&link, local.as_deref());
                            match &local {
                                Some(path) => {
                                    if ui
                                        .add(
                                            egui::Label::new(
                                                RichText::new(text)
                                                    .size(10.0)
                                                    .color(ACCENT)
                                                    .underline(),
                                            )
                                            .sense(egui::Sense::click()),
                                        )
                                        .on_hover_text(path)
                                        .clicked()
                                    {
                                        open_local = Some(path.clone());
                                    }
                                }
                                None => {
                                    ui.label(RichText::new(text).size(10.0).color(MUTED));
                                }
                            }
                        }
                    }
                });
        });
    if let Some(path) = open_local {
        studio.open_at_line(std::path::Path::new(&path), 1);
    }
    if !open {
        studio.markdown_preview_open = false;
    }
}

/// Nine-patch seam lint (RS-532): locate uneven stretch regions.
fn seam_lint_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.seam_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Nine-patch seams")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(440.0)
        .show(ui.ctx(), |ui| {
            ui.label("WxH then black border pixels, e.g. 9x9 2,0 3,0 0,4");
            ui.text_edit_singleline(&mut studio.seam_border);
            ui.separator();
            for line in studio.seam_report() {
                ui.label(egui::RichText::new(line).monospace().size(10.5));
            }
        });
    if !open {
        studio.seam_open = false;
    }
}

/// Settings (Ctrl+Alt+S): editor preferences, persisted on Close.
/// Signing alias: list a keystore's signable aliases and select one.
fn signing_alias_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.signing_alias_open {
        return;
    }
    let mut refresh = false;
    let mut close = false;
    egui::Window::new("Signing Alias")
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("Keystore").size(11.0).color(MUTED));
            ui.add(
                egui::TextEdit::singleline(&mut studio.signing_alias_store)
                    .hint_text("release.jks")
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(studio.signing_alias_command())
                        .monospace()
                        .size(9.5)
                        .color(MUTED),
                );
                if ui.small_button("Copy").clicked() {
                    ui.ctx().copy_text(studio.signing_alias_command());
                }
            });
            ui.label(
                RichText::new("keytool -list -v output")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.signing_alias_listing)
                    .code_editor()
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
            if !studio.signing_alias_available.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Alias").size(11.0).color(MUTED));
                    egui::ComboBox::from_id_salt("signing-alias")
                        .selected_text(studio.signing_alias_selected.clone())
                        .show_ui(ui, |ui| {
                            for alias in studio.signing_alias_available.clone() {
                                ui.selectable_value(
                                    &mut studio.signing_alias_selected,
                                    alias.clone(),
                                    alias,
                                );
                            }
                        });
                });
            }
            if !studio.signing_alias_message.is_empty() {
                ui.label(RichText::new(&studio.signing_alias_message).size(11.0));
            }
            ui.horizontal(|ui| {
                if ui.button("List aliases").clicked() {
                    refresh = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if refresh {
        studio.refresh_signing_aliases();
    }
    if close {
        studio.signing_alias_open = false;
    }
}

fn settings_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.settings_open {
        return;
    }
    let mut open = true;
    let mut export_settings = false;
    let mut import_settings = false;
    let mut signing = false;
    let portable_path_id = ui.make_persistent_id("settings-portable-path");
    let portable_imported_id = ui.make_persistent_id("settings-portable-imported");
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
            let search_id = ui.make_persistent_id("settings-search");
            let seen_id = ui.make_persistent_id("settings-search-seen");
            let mut search: String = ui
                .ctx()
                .data(|data| data.get_temp(search_id))
                .unwrap_or_default();
            let seen: String = ui
                .ctx()
                .data(|data| data.get_temp(seen_id))
                .unwrap_or_default();
            let changed = search != seen;
            ui.horizontal(|ui| {
                let caption = ui.label(RichText::new("Search").size(11.5));
                ui.add(
                    egui::TextEdit::singleline(&mut search)
                        .hint_text("font size, zoom, wrap...")
                        .desired_width(f32::INFINITY),
                )
                .labelled_by(caption.id);
            });
            ui.add_space(4.0);
            let query = search.trim().to_lowercase();
            let matches = |label: &str| settings_match(&query, label);
            // Direct navigation: the first matching control takes focus and
            // scrolls into view once per query change.
            let mut landed = false;
            let mut land = |response: egui::Response| {
                if changed && !landed {
                    response.request_focus();
                    response.scroll_to_me(Some(egui::Align::Center));
                    landed = true;
                }
            };
            ui.label(RichText::new("Editor").size(12.0).strong().color(BRIGHT));
            ui.add_space(4.0);
            if matches("Font size") {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Font size").size(11.5));
                    let response =
                        ui.add(egui::Slider::new(&mut studio.editor_settings.font_size, 8.0..=28.0));
                    land(response);
                });
            }
            if matches("Interface zoom") {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Interface zoom").size(11.5));
                    let mut zoom = ui.ctx().zoom_factor();
                    let response =
                        ui.add(egui::Slider::new(&mut zoom, 0.5..=2.0).step_by(0.1));
                    if response.changed() {
                        ui.ctx().set_zoom_factor(zoom);
                    }
                    land(response);
                    ui.label(RichText::new(zoom_percent(zoom)).size(9.5).color(MUTED));
                });
                ui.label(
                    RichText::new("Menus and tool panels scale; the editor font size stays as set.")
                        .size(9.5)
                        .color(MUTED),
                );
            }
            if matches("Tab size") {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Tab size").size(11.5));
                    let response =
                        ui.add(egui::Slider::new(&mut studio.editor_settings.tab_size, 1..=8));
                    land(response);
                });
            }
            if matches("Soft wrap") {
                let response = ui.checkbox(
                    &mut studio.editor_settings.soft_wrap,
                    RichText::new("Soft wrap").size(11.5),
                );
                land(response);
            }
            if matches("File associations") {
                ui.label(
                    RichText::new("File associations")
                        .size(12.0)
                        .strong()
                        .color(BRIGHT),
                );
                let ext_id = ui.make_persistent_id("assoc-extension");
                let editor_id = ui.make_persistent_id("assoc-editor");
                let mut extension: String =
                    ui.ctx().data(|data| data.get_temp(ext_id)).unwrap_or_default();
                let mut editor: String =
                    ui.ctx().data(|data| data.get_temp(editor_id)).unwrap_or_default();
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut extension)
                            .hint_text("extension")
                            .desired_width(70.0),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut editor)
                            .hint_text("editor, e.g. xml")
                            .desired_width(100.0),
                    );
                    if ui.button("Associate").clicked()
                        && !extension.trim().is_empty()
                        && !editor.trim().is_empty()
                    {
                        studio.associate_file_type(extension.trim(), editor.trim());
                        extension.clear();
                        editor.clear();
                    }
                });
                ui.ctx().data_mut(|data| {
                    data.insert_temp(ext_id, extension);
                    data.insert_temp(editor_id, editor);
                });
                for (extension, editor) in studio.file_associations.clone() {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(".{extension} -> {editor}"))
                                .size(10.5)
                                .color(MUTED),
                        );
                        if ui.small_button("Remove").clicked() {
                            studio.disassociate_file_type(&extension);
                        }
                    });
                }
            }
            if matches("Method separators") {
                let response = ui.checkbox(
                    &mut studio.editor_settings.show_method_separators,
                    RichText::new("Method separators").size(11.5),
                );
                land(response);
            }
            if matches("Trim trailing whitespace") {
                ui.checkbox(
                    &mut studio.save_actions.trim_trailing_whitespace,
                    RichText::new("Trim trailing whitespace on save").size(11.5),
                );
            }
            if matches("Interface animations") {
                let mut animations = studio.motion.animations;
                if ui
                    .checkbox(
                        &mut animations,
                        RichText::new("Interface animations").size(11.5),
                    )
                    .changed()
                {
                    studio.set_interface_animations(animations);
                }
            }
            if matches("Ensure final newline") {
                ui.checkbox(
                    &mut studio.save_actions.ensure_final_newline,
                    RichText::new("Ensure final newline on save").size(11.5),
                );
            }
            if matches("High contrast") {
                let contrast_id = ui.make_persistent_id("high-contrast");
                let mut high_contrast: bool =
                    ui.ctx().data(|data| data.get_temp(contrast_id)).unwrap_or(false);
                if ui
                    .checkbox(
                        &mut high_contrast,
                        RichText::new("High contrast (shape cues)").size(11.5),
                    )
                    .changed()
                {
                    if high_contrast {
                        apply_high_contrast(ui.ctx());
                    } else {
                        apply_theme_mode(ui.ctx(), studio.editor_light_theme);
                    }
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(contrast_id, high_contrast));
                }
                if high_contrast {
                    for line in high_contrast_cues() {
                        ui.label(RichText::new(line).size(9.5).color(MUTED));
                    }
                }
            }
            ui.ctx().data_mut(|data| {
                data.insert_temp(search_id, search.clone());
                data.insert_temp(seen_id, search);
            });
            ui.add_space(8.0);
            ui.label(RichText::new("Keymap").size(12.0).strong().color(BRIGHT));
            // RS-774: saved profiles; the same chord can differ per profile.
            let profile_names: Vec<String> = studio
                .keymap_profiles
                .names()
                .iter()
                .map(|name| name.to_string())
                .collect();
            let active_profile = studio.keymap.name.clone();
            ui.horizontal(|ui| {
                ui.label(RichText::new("Profile").size(10.0).color(MUTED));
                egui::ComboBox::from_id_salt("keymap-profile")
                    .selected_text(active_profile.clone())
                    .show_ui(ui, |ui| {
                        for name in &profile_names {
                            if ui
                                .selectable_label(active_profile == name.as_str(), name.as_str())
                                .clicked()
                            {
                                studio.keymap_switch_profile(name);
                            }
                        }
                    });
                ui.add(
                    egui::TextEdit::singleline(&mut studio.keymap_profile_name)
                        .desired_width(120.0)
                        .hint_text("New profile"),
                );
                if ui.button("Save profile").clicked() && !studio.keymap_save_profile() {
                    studio.banner = Some(Banner::Error("Invalid profile name.".to_string()));
                }
            });
            let chord_search_id = ui.make_persistent_id("keymap-chord-search");
            let mut chord_search: String = ui
                .ctx()
                .data(|data| data.get_temp(chord_search_id))
                .unwrap_or_default();
            ui.horizontal(|ui| {
                ui.label(RichText::new("Find action by shortcut").size(10.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut chord_search)
                        .hint_text("Ctrl+Shift+F")
                        .desired_width(140.0),
                );
                let bound = actions_for_chord(&studio.keymap.bindings, &chord_search);
                let (text, color) = if chord_search.trim().is_empty() {
                    (String::new(), MUTED)
                } else if bound.is_empty() {
                    ("Unbound".to_string(), WARNING)
                } else {
                    (bound.join(", "), RUN_GREEN)
                };
                ui.label(RichText::new(text).size(9.5).color(color));
                ui.ctx().data_mut(|data| {
                    data.insert_temp(chord_search_id, chord_search.clone())
                });
            });
            let bindings: Vec<(String, String)> = studio
                .keymap
                .bindings
                .iter()
                .map(|binding| {
                    (
                        binding.action.clone(),
                        crate::keymap::format_chord(&binding.chord),
                    )
                })
                .collect();
            for (action, chord) in &bindings {
                // The Settings search also narrows the keymap list.
                if !matches("Keymap") && !matches(action) && !matches(chord) {
                    continue;
                }
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{:<28} {}", action, chord))
                            .monospace()
                            .size(10.0)
                            .color(TEXT),
                    );
                    if ui.small_button("Rebind").clicked() {
                        studio.keymap_edit_action = action.clone();
                        studio.keymap_edit_chord = chord.clone();
                    }
                    if ui.small_button("Reset").clicked() {
                        studio.keymap_reset(action);
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new("Chord").size(10.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.keymap_edit_chord)
                        .desired_width(120.0)
                        .hint_text("Ctrl+Shift+F"),
                );
                let selected = !studio.keymap_edit_action.is_empty();
                if ui.add_enabled(selected, egui::Button::new("Set")).clicked()
                    && !studio.keymap_rebind()
                {
                    studio.banner = Some(Banner::Error("Invalid chord.".to_string()));
                }
                if ui.button("Reset all").clicked() {
                    studio.keymap_reset_all();
                }
            });
            if !studio.keymap_edit_action.is_empty() {
                ui.label(
                    RichText::new(format!("Editing: {}", studio.keymap_edit_action))
                        .size(10.0)
                        .color(MUTED),
                );
            }
            for (chord, actions) in studio.keymap_conflicts() {
                ui.label(
                    RichText::new(format!("Conflict {}: {}", chord, actions.join(", ")))
                        .size(10.0)
                        .color(ERROR),
                );
            }
            if matches("Portable settings") {
                ui.add_space(8.0);
                ui.label(RichText::new("Portable settings").size(12.0).strong().color(BRIGHT));
                let mut path: String = ui
                    .ctx()
                    .data(|data| data.get_temp(portable_path_id))
                    .unwrap_or_default();
                ui.horizontal(|ui| {
                    ui.label(RichText::new("File").size(10.5).color(MUTED));
                    ui.add(
                        egui::TextEdit::singleline(&mut path)
                            .hint_text("settings.txt")
                            .desired_width(220.0),
                    );
                });
                ui.horizontal(|ui| {
                    if ui.button("Export").clicked() {
                        export_settings = true;
                    }
                    if ui.button("Import").clicked() {
                        import_settings = true;
                    }
                    if ui.button("Signing").clicked() {
                        signing = true;
                    }
                });
                let imported: Option<Vec<String>> =
                    ui.ctx().data(|data| data.get_temp(portable_imported_id));
                if let Some(keys) = imported {
                    ui.label(
                        RichText::new(portable_import_text(&keys))
                            .size(9.5)
                            .color(MUTED),
                    );
                }
                ui.ctx()
                    .data_mut(|data| data.insert_temp(portable_path_id, path));
            }
            if matches("Monitor") {
                ui.add_space(8.0);
                ui.label(RichText::new("Monitor").size(12.0).strong().color(BRIGHT));
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Mode: {}",
                            studio.performance_mode.name()
                        ))
                        .size(10.5),
                    );
                    if ui.small_button("Cycle").clicked() {
                        studio.cycle_performance_mode();
                    }
                });
                ui.label(
                    RichText::new(monitor_status_text(
                        studio.performance_mode,
                        &studio.performance_settings,
                    ))
                    .size(9.5)
                    .color(MUTED),
                );
                for line in monitor_usage_text(&studio.resource_usage(), studio.active_workers()) {
                    ui.label(RichText::new(line).size(9.5).color(TEXT));
                }
                let building = studio
                    .run
                    .as_ref()
                    .map(|run| run.is_running())
                    .unwrap_or(false);
                if building {
                    ui.label(
                        RichText::new("Active build: background services stay protected.")
                            .size(9.5)
                            .color(WARNING),
                    );
                }
                if studio.suspended_services.is_empty() {
                    ui.label(RichText::new("No paused functions.").size(9.5).color(MUTED));
                }
                for service in studio.suspended_services.clone() {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("Paused: {service:?}"))
                                .size(10.0)
                                .color(WARNING),
                        );
                        if ui.small_button("Resume").clicked() {
                            studio.resume_service(service);
                        }
                    });
                }
                for service in studio.suspendable_services() {
                    if studio.suspended_services.contains(&service) {
                        continue;
                    }
                    if ui.small_button(format!("Pause {service:?}")).clicked() {
                        if let Err(message) = studio.suspend_service(service) {
                            studio.banner = Some(Banner::Error(message));
                        }
                    }
                }
            }
            if matches("Follow system appearance") {
                let follow_id = egui::Id::unique("follow-system-theme");
                let at_id = egui::Id::unique("follow-system-theme-at");
                let summary_id = egui::Id::unique("follow-system-theme-summary");
                let mut follow: bool =
                    ui.ctx().data(|data| data.get_temp(follow_id)).unwrap_or(false);
                if ui
                    .checkbox(
                        &mut follow,
                        RichText::new("Follow system appearance").size(11.5),
                    )
                    .changed()
                {
                    ui.ctx().data_mut(|data| data.insert_temp(follow_id, follow));
                    // Read once immediately after opting in.
                    ui.ctx().data_mut(|data| data.insert_temp(at_id, std::time::Instant::now()));
                }
                if follow {
                    let due = ui
                        .ctx()
                        .data(|data| data.get_temp::<std::time::Instant>(at_id))
                        .map(|at| at.elapsed() >= std::time::Duration::from_secs(2))
                        .unwrap_or(true);
                    if due {
                        if let Some(light) = system_light(system_appearance(), true) {
                            if light != studio.editor_light_theme {
                                studio.editor_light_theme = light;
                                studio.theme_dirty = true;
                                apply_theme_mode(ui.ctx(), light);
                            }
                        }
                        if let Some(appearance) = system_appearance() {
                            ui.ctx().data_mut(|data| {
                                data.insert_temp(
                                    summary_id,
                                    crate::systemtheme::summary(&appearance, true),
                                )
                            });
                        }
                        ui.ctx()
                            .data_mut(|data| data.insert_temp(at_id, std::time::Instant::now()));
                    }
                    let summary: Option<String> =
                        ui.ctx().data(|data| data.get_temp(summary_id));
                    if let Some(summary) = summary {
                        ui.label(RichText::new(summary).size(9.5).color(MUTED));
                    }
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Apply").clicked() {
                    studio.apply_editor_settings();
                }
                if ui.button("Close").clicked() {
                    studio.apply_editor_settings();
                    studio.settings_open = false;
                }
            });
        });
    if signing {
        studio.open_signing_alias();
    }
    if export_settings || import_settings {
        let path = ui
            .ctx()
            .data(|data| data.get_temp::<String>(portable_path_id))
            .unwrap_or_default();
        let path = PathBuf::from(path.trim());
        if path.as_os_str().is_empty() {
            studio.banner = Some(Banner::Error("Enter a settings file path.".to_string()));
        } else if export_settings {
            match studio.export_portable_settings(&path) {
                Ok(()) => {
                    studio.banner = Some(Banner::Info(format!(
                        "Exported portable settings to {}.",
                        path.display()
                    )));
                }
                Err(message) => studio.banner = Some(Banner::Error(message)),
            }
        } else {
            match studio.import_portable_settings(&path) {
                Ok(keys) => {
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(portable_imported_id, keys));
                }
                Err(message) => studio.banner = Some(Banner::Error(message)),
            }
        }
    }
    if !open {
        studio.apply_editor_settings();
        studio.settings_open = false;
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
/// ADB port forwards: add mappings per device and remove one by local port.
fn port_forward_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.portforward_open {
        return;
    }
    let forwards = studio.port_forwards();
    let mut add = false;
    let mut refresh = false;
    let mut remove: Option<u16> = None;
    let mut close = false;
    egui::Window::new("Port Forwards")
        .collapsible(false)
        .resizable(true)
        .default_width(620.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("adb forward --list").size(11.0).color(MUTED));
            egui::ScrollArea::vertical()
                .max_height(160.0)
                .show(ui, |ui| {
                    for forward in &forwards {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{} tcp:{} tcp:{}",
                                    forward.serial, forward.local, forward.remote
                                ))
                                .monospace()
                                .size(10.5),
                            );
                            if ui.small_button("Remove").clicked() {
                                remove = Some(forward.local);
                            }
                        });
                    }
                });
            if !studio.portforward_message.is_empty() {
                ui.label(RichText::new(&studio.portforward_message).size(10.5));
            }
            ui.label(
                RichText::new("Add: serial local remote, one per line")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.portforward_targets)
                    .code_editor()
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                if ui.button("Add forwards").clicked() {
                    add = true;
                }
                if ui.button("Refresh").clicked() {
                    refresh = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if refresh {
        if let Err(error) = studio.refresh_port_forwards() {
            studio.portforward_message = error;
        }
    }
    if add {
        if let Err(error) = studio.add_port_forwards() {
            studio.portforward_message = error;
        }
    }
    if let Some(local) = remove {
        if let Err(error) = studio.remove_port_forward(local) {
            studio.portforward_message = error;
        }
    }
    if close {
        studio.portforward_open = false;
    }
}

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
    let mut open_deprecations = false;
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
            if ui
                .button("Deprecations")
                .on_hover_text("Gradle deprecation warnings")
                .clicked()
            {
                open_deprecations = true;
            }
        });
    if reload {
        studio.reload_gradle_tasks();
    }
    if open_deprecations {
        studio.open_deprecations();
    }
    if let Some(name) = chosen {
        if let Err(message) = studio.run_gradle_task(&name) {
            studio.banner = Some(Banner::Error(message));
        }
    } else if !open {
        studio.gradle_tasks_open = false;
    }
}

/// Dependency scope: api vs implementation reach for a build script.
fn dependency_scope_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.dependency_scope_open {
        return;
    }
    let mut explain = false;
    let mut close = false;
    egui::Window::new("Dependency Scope")
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("dependencies { } block")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.dependency_scope_script)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Module filter").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.dependency_scope_module)
                        .hint_text("group:artifact")
                        .desired_width(220.0),
                );
            });
            if !studio.dependency_scope_message.is_empty() {
                ui.label(RichText::new(&studio.dependency_scope_message).size(11.0));
            }
            for line in &studio.dependency_scope_answers {
                ui.label(RichText::new(line).monospace().size(10.5));
            }
            if !studio.dependency_scope_exports.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "Exported: {}",
                        studio.dependency_scope_exports.join(", ")
                    ))
                    .size(10.5)
                    .color(MUTED),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Explain").clicked() {
                    explain = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if explain {
        studio.explain_dependency_scope();
    }
    if close {
        studio.dependency_scope_open = false;
    }
}

/// Dependency list parsed from `gradlew dependencies`.
fn dependencies_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.dependencies_open {
        return;
    }
    let lines = studio.dependency_lines.clone();
    let loading = studio.dependencies_loading();
    let mut open = true;
    let mut explain_scope = false;
    egui::Window::new("Dependencies")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            if loading {
                ui.label(
                    RichText::new("Loading dependency list…")
                        .size(11.0)
                        .color(MUTED),
                );
            } else if lines.is_empty() {
                ui.label(RichText::new("No dependencies found").size(11.0).color(MUTED));
            }
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for line in &lines {
                        ui.label(RichText::new(line).monospace().size(11.0).color(TEXT));
                    }
                });
            if ui
                .small_button("Explain scope")
                .on_hover_text("api vs implementation reach")
                .clicked()
            {
                explain_scope = true;
            }
        });
    if explain_scope {
        studio.open_dependency_scope();
    }
    if !open {
        studio.dependencies_open = false;
    }
}

/// Gradle deprecations: expand each warning and locate its origin or plugin.
fn deprecation_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.deprecation_open {
        return;
    }
    let mut parse_log = false;
    let mut close = false;
    egui::Window::new("Gradle Deprecations")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("Gradle output").size(11.0).color(MUTED));
            ui.add(
                egui::TextEdit::multiline(&mut studio.deprecation_log)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
            ui.label(
                RichText::new("Plugin map (id=script path, one per line)")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.deprecation_plugins)
                    .code_editor()
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );
            if !studio.deprecation_message.is_empty() {
                ui.label(RichText::new(&studio.deprecation_message).size(11.0));
            }
            for line in studio.deprecation_lines() {
                ui.label(RichText::new(line).monospace().size(10.5));
            }
            ui.horizontal(|ui| {
                if ui.button("Parse output").clicked() {
                    parse_log = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if parse_log {
        studio.parse_deprecations();
    }
    if close {
        studio.deprecation_open = false;
    }
}

/// One APK component group as a line: entries, APK bytes, raw bytes, share.
fn component_line(group: &crate::apkentries::ComponentSize, total: u64) -> String {
    format!(
        "{:<10} {:>4} entry(s)  {:>10} in APK  {:>10} raw  {:>5.1}%",
        group.component,
        group.entries,
        crate::byteunit::human(group.compressed),
        crate::byteunit::human(group.uncompressed),
        group.share(total),
    )
}

/// Raw and APK sizes of every entry, paired for the size-column helper.
fn apk_size_columns(entries: &[crate::apkentries::ApkEntry]) -> Vec<crate::sizecolumns::SizeRow> {
    entries
        .iter()
        .map(|entry| crate::sizecolumns::SizeRow {
            path: entry.name.clone(),
            raw: entry.uncompressed,
            compressed: entry.compressed,
        })
        .collect()
}

/// DEX inspection: classes, methods and references from dexdump text.
fn dex_inspector_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.dex_open {
        return;
    }
    let mut parse_dump = false;
    let mut close = false;
    egui::Window::new("DEX Inspector")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("dexdump -d output").size(11.0).color(MUTED));
            ui.add(
                egui::TextEdit::multiline(&mut studio.dex_dump)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
            ui.label(
                RichText::new("ProGuard/R8 mapping (optional)")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.dex_mapping)
                    .code_editor()
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Class filter").size(11.0).color(MUTED));
                ui.add(egui::TextEdit::singleline(&mut studio.dex_query).desired_width(220.0));
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Known constant").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.dex_export_constant)
                        .desired_width(120.0),
                );
                if ui.button("Export").clicked() {
                    studio.export_dex_class();
                }
            });
            if !studio.dex_export_output.is_empty() {
                egui::ScrollArea::vertical()
                    .max_height(160.0)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(&studio.dex_export_output)
                                .monospace()
                                .size(9.5),
                        );
                    });
            }
            if !studio.dex_message.is_empty() {
                ui.label(RichText::new(&studio.dex_message).size(11.0));
            }
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .show(ui, |ui| {
                    for line in studio.dex_matches() {
                        ui.label(RichText::new(line).monospace().size(10.0));
                    }
                });
            ui.horizontal(|ui| {
                if ui.button("Parse dump").clicked() {
                    parse_dump = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    if parse_dump {
        studio.parse_dex_dump();
    }
    if close {
        studio.dex_open = false;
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
    // The size-column helper owns the compressed/raw pairing, ratios and
    // savings ordering; this dialog only renders its rows.
    let size_rows = apk_size_columns(&entries);
    let rows = crate::sizecolumns::sort_by_savings(&size_rows);
    let mut open = true;
    let mut extract = false;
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
            ui.label(
                RichText::new(crate::sizecolumns::summary(&size_rows))
                    .size(10.5)
                    .color(MUTED),
            );
            if ui
                .button("Inspect manifest")
                .on_hover_text("Decode the shipped AndroidManifest.xml")
                .clicked()
            {
                studio.open_manifest_inspector();
            }
            if !studio.apk_page_alignment.is_empty() {
                ui.label(
                    RichText::new(&studio.apk_page_alignment)
                        .size(10.5)
                        .color(MUTED),
                );
            }
            let groups = crate::apkentries::by_component(&entries);
            egui::CollapsingHeader::new(RichText::new("By component").strong().size(11.0))
                .default_open(true)
                .show(ui, |ui| {
                    for group in &groups {
                        ui.label(
                            RichText::new(component_line(group, total))
                                .monospace()
                                .size(10.0)
                                .color(TEXT),
                        );
                    }
                });
            egui::CollapsingHeader::new(RichText::new("Size details").strong().size(11.0))
                .default_open(false)
                .show(ui, |ui| {
                    let (compressed, uncompressed) = crate::apkentries::apk_totals(&entries);
                    ui.label(
                        RichText::new(format!(
                            "APK {} - raw {} - saved {}",
                            crate::byteunit::human(compressed),
                            crate::byteunit::human(uncompressed),
                            crate::byteunit::human(uncompressed.saturating_sub(compressed)),
                        ))
                        .size(10.0)
                        .color(TEXT),
                    );
                    for row in crate::apkentries::compression_rows(&entries)
                        .iter()
                        .take(200)
                    {
                        ui.label(RichText::new(row).monospace().size(9.5).color(MUTED));
                    }
                });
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
            if ui
                .button("Inspect DEX")
                .on_hover_text("Classes, methods and references")
                .clicked()
            {
                studio.open_dex_inspector();
            }
            if let Some(share) = studio.share_info.clone() {
                ui.label(
                    RichText::new(format!(
                        "Sharing {} ({})",
                        share.url,
                        crate::byteunit::human(share.bytes)
                    ))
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
            ui.horizontal(|ui| {
                ui.label(RichText::new("Save entry").size(10.5).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.apk_extract_name)
                        .hint_text("classes.dex")
                        .desired_width(180.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut studio.apk_extract_path)
                        .hint_text("target path")
                        .desired_width(220.0),
                );
                if ui.small_button("Extract").clicked() {
                    extract = true;
                }
            });
            if !studio.apk_extract_message.is_empty() {
                ui.label(RichText::new(&studio.apk_extract_message).size(10.5));
            }
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for row in rows.iter().take(500) {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{:>12}",
                                    crate::byteunit::human(row.compressed)
                                ))
                                .monospace()
                                .size(10.5)
                                .color(ACCENT),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{:>12}",
                                    crate::byteunit::human(row.raw)
                                ))
                                .monospace()
                                .size(10.5)
                                .color(MUTED),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{:>3.0}%",
                                    crate::sizecolumns::ratio(row) * 100.0
                                ))
                                .monospace()
                                .size(10.5)
                                .color(MUTED),
                            );
                            ui.label(
                                RichText::new(&row.path)
                                    .monospace()
                                    .size(11.0)
                                    .color(TEXT),
                            )
                            .on_hover_text(crate::sizecolumns::explain(row));
                        });
                    }
                });
        });
    if extract {
        studio.extract_apk_entry();
    }
    if !open {
        studio.apk_analyzer_open = false;
    }
}

/// R8 mapping: retrace an obfuscated trace and resolve class names.
fn r8_mapping_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.r8_open {
        return;
    }
    let mut retrace = false;
    let mut lookup = false;
    let mut close = false;
    egui::Window::new("R8 Mapping")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(RichText::new("mapping.txt").size(11.0).color(MUTED));
            ui.add(
                egui::TextEdit::multiline(&mut studio.r8_mapping_text)
                    .code_editor()
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
            ui.label(
                RichText::new("Obfuscated stack trace")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.r8_trace_text)
                    .code_editor()
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                if ui.button("Retrace").clicked() {
                    retrace = true;
                }
                ui.label(RichText::new("Class").size(11.0).color(MUTED));
                ui.add(egui::TextEdit::singleline(&mut studio.r8_class).desired_width(200.0));
                if ui.button("Look up").clicked() {
                    lookup = true;
                }
            });
            if !studio.r8_message.is_empty() {
                ui.label(RichText::new(&studio.r8_message).size(11.0));
            }
            if !studio.r8_retraced.is_empty() {
                egui::ScrollArea::vertical()
                    .max_height(240.0)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(&studio.r8_retraced)
                                .monospace()
                                .size(10.0),
                        );
                    });
            }
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if retrace {
        studio.retrace_r8();
    }
    if lookup {
        studio.lookup_r8_class();
    }
    if close {
        studio.r8_open = false;
    }
}

/// Bundle targeting: which configuration splits two device specs receive.
fn bundle_targeting_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.bundle_targeting_open {
        return;
    }
    let mut explain = false;
    let mut close = false;
    egui::Window::new("Bundle Targeting")
        .collapsible(false)
        .resizable(true)
        .default_width(680.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("Splits (one per line: name: condition ...)")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.bundle_target_splits)
                    .code_editor()
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Device A").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.bundle_target_spec_a)
                        .desired_width(300.0),
                );
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Device B").size(11.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut studio.bundle_target_spec_b)
                        .desired_width(300.0),
                );
            });
            if ui.button("Explain").clicked() {
                explain = true;
            }
            if !studio.bundle_target_report.is_empty() {
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for line in &studio.bundle_target_report {
                            ui.label(RichText::new(line).monospace().size(10.0));
                        }
                    });
            }
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if explain {
        studio.explain_bundle_targeting();
    }
    if close {
        studio.bundle_targeting_open = false;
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
                if ui.button("Uninstall for user╬ô├▓┬╝Γö£Γöñ╬ô├╢┬úΓö£┬║╬ô├╢┬╝Γö¼┬╝").clicked() {
                    studio.open_user_uninstall();
                }
                if ui.button("Create Virtual Device").clicked() {
                    create = true;
                }
                if ui.button("Foreground service…").clicked() {
                    studio.open_foreground_service();
                }
                if ui.button("Bundle targeting...").clicked() {
                    studio.open_bundle_targeting();
                }
                if ui.button("Pair Devices Using Wi-Fi").clicked() {
                    pair = true;
                }
                if ui.button("Port Forwards").clicked() {
                    studio.open_port_forwards();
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
            if ui
                .button("Secondary display…")
                .on_hover_text("Attach, launch on and detach a virtual display")
                .clicked()
            {
                studio.open_secondary_display();
            }
            let filter = studio.device_manager_filter.to_lowercase();
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Physical devices").strong().size(12.0));
                        if ui
                            .small_button("ABIs")
                            .on_hover_text("Supported ABIs of the selected device")
                            .clicked()
                        {
                            studio.open_abi_list();
                        }
                    });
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
                let port = ui.label("Pairing port");
                let port_field =
                    ui.add(egui::TextEdit::singleline(&mut studio.wireless_pair_port)
                        .hint_text("pairing port")
                        .desired_width(70.0))
                        .labelled_by(port.id);
                port_field.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::accesskit::Role::TextInput,
                        true,
                        "Pairing port",
                    )
                });
                let code = ui.label("Code");
                let code_field = ui
                    .add(
                        egui::TextEdit::singleline(&mut studio.wireless_code)
                            .password(true)
                            .hint_text("pairing code")
                            .desired_width(70.0),
                    )
                    .labelled_by(code.id);
                code_field.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::accesskit::Role::TextInput,
                        true,
                        "Pairing code",
                    )
                });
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
    let mut refresh = false;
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
            let caption = ui.label(RichText::new("AVD name").size(11.0).color(MUTED));
            ui.add(
                egui::TextEdit::singleline(&mut studio.avd_wizard_name)
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(caption.id);
            ui.add_space(6.0);
            ui.label(RichText::new("System image").size(11.0).color(MUTED));
            ui.horizontal(|ui| {
                ui.label(RichText::new("API").size(11.0).color(MUTED));
                let apis = crate::avd::api_levels(&studio.avd_wizard_images);
                let api_combo = egui::ComboBox::from_id_salt("avd-wizard-api")
                    .selected_text(if studio.avd_wizard_api.is_empty() {
                        "Any".to_string()
                    } else {
                        studio.avd_wizard_api.clone()
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut studio.avd_wizard_api, String::new(), "Any");
                        for api in apis {
                            ui.selectable_value(&mut studio.avd_wizard_api, api.clone(), api);
                        }
                    });
                api_combo.response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::accesskit::Role::ComboBox, true, "API")
                });
                ui.label(RichText::new("ABI").size(11.0).color(MUTED));
                let abis = crate::avd::abis(&studio.avd_wizard_images, &studio.avd_wizard_api);
                let abi_combo = egui::ComboBox::from_id_salt("avd-wizard-abi")
                    .selected_text(if studio.avd_wizard_abi.is_empty() {
                        "Any".to_string()
                    } else {
                        studio.avd_wizard_abi.clone()
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut studio.avd_wizard_abi, String::new(), "Any");
                        for abi in abis {
                            ui.selectable_value(&mut studio.avd_wizard_abi, abi.clone(), abi);
                        }
                    });
                abi_combo.response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::accesskit::Role::ComboBox, true, "ABI")
                });
                if ui.button("Refresh").clicked() {
                    refresh = true;
                }
            });
            ui.label(
                RichText::new(avd_image_match_text(
                    &studio.avd_wizard_images,
                    &studio.avd_wizard_api,
                    &studio.avd_wizard_abi,
                ))
                .size(9.5)
                .color(MUTED),
            );
            let images: Vec<(usize, String)> = studio
                .avd_wizard_images
                .iter()
                .enumerate()
                .map(|(index, image)| {
                    // "android-37.0" -> API 37, shown with its Android name.
                    let api: u32 = image
                        .api
                        .rsplit('-')
                        .next()
                        .and_then(|text| text.split('.').next())
                        .and_then(|text| text.parse().ok())
                        .unwrap_or(0);
                    let version = if api == 0 {
                        image.api.clone()
                    } else {
                        format!("{} (API {api})", crate::apilevels::version_name(api))
                    };
                    (
                        index,
                        format!("{version} {} {}", image.variant, image.abi),
                    )
                })
                .collect();
            let image_combo = egui::ComboBox::from_id_salt("avd-wizard-image")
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
            image_combo.response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::accesskit::Role::ComboBox, true, "System image")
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
            let profile_combo = egui::ComboBox::from_id_salt("avd-wizard-profile")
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
            profile_combo.response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::accesskit::Role::ComboBox,
                    true,
                    "Hardware profile",
                )
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("RAM (MB)").size(11.0));
                let ram = ui.add(egui::Slider::new(&mut studio.avd_wizard_ram, 256..=8192));
                ram.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::accesskit::Role::Slider, true, "RAM (MB)")
                });
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("CPU cores").size(11.0));
                let cores =
                    ui.add(egui::Slider::new(&mut studio.avd_wizard_cores, 1..=8));
                cores.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::accesskit::Role::Slider,
                        true,
                        "CPU cores",
                    )
                });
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
    if refresh {
        studio.open_avd_wizard();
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
    let mut line_action = None;
    let mut document_action: Option<u8> = None;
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
            ui.separator();
            ui.label(RichText::new("Lines").size(10.0).color(MUTED));
            for (operation, label) in [
                (crate::studio::LineOperation::TabsToSpaces, "Tabs to spaces"),
                (crate::studio::LineOperation::SpacesToTabs, "Spaces to tabs"),
                (crate::studio::LineOperation::Wrap, "Wrap at 80"),
                (crate::studio::LineOperation::Unwrap, "Unwrap"),
                (
                    crate::studio::LineOperation::AlignAssignments,
                    "Align assignments",
                ),
            ] {
                if ui.selectable_label(false, label).clicked() {
                    line_action = Some(operation);
                }
            }
            ui.separator();
            ui.label(RichText::new("Documents").size(10.0).color(MUTED));
            for (id, label) in [
                (0u8, "Canonical JSON"),
                (1, "Minify XML"),
                (2, "Format SQL"),
            ] {
                if ui.selectable_label(false, label).clicked() {
                    document_action = Some(id);
                }
            }
        });
    if let Some(conversion) = chosen {
        match studio.convert_selection(conversion) {
            Ok(()) => studio.convert_open = false,
            Err(message) => studio.banner = Some(Banner::Error(message)),
        }
    }
    if let Some(operation) = line_action {
        studio.apply_line_operation(operation);
        studio.convert_open = false;
    }
    if let Some(id) = document_action {
        let result = match id {
            0 => studio.canonical_json_selection(),
            1 => studio.minify_xml_selection(),
            _ => studio.format_sql_selection(),
        };
        match result {
            Ok(()) => studio.convert_open = false,
            Err(message) => studio.banner = Some(Banner::Error(message)),
        }
    }
    if !open {
        studio.convert_open = false;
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
/// Whether a debug session has controls to show.
fn debugger_active(state: crate::debugger::SessionState) -> bool {
    use crate::debugger::SessionState;
    matches!(
        state,
        SessionState::Attaching
            | SessionState::WaitingForVm
            | SessionState::Running
            | SessionState::Paused
            | SessionState::Suspended
            | SessionState::Stopping
    )
}

/// Which debugger commands are usable in one session state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DebugControls {
    step: bool,
    resume: bool,
    pause: bool,
    detach: bool,
}

fn debug_controls(state: crate::debugger::SessionState) -> DebugControls {
    use crate::debugger::SessionState;
    let paused = matches!(state, SessionState::Paused | SessionState::Suspended);
    let running = state == SessionState::Running;
    DebugControls {
        step: paused,
        resume: paused,
        pause: running
            || matches!(state, SessionState::WaitingForVm | SessionState::Attaching),
        detach: debugger_active(state) || state == SessionState::Failed,
    }
}

/// Name of one JDWP command pair.
fn debug_command_name(command: &crate::debugger::JdwpCommand) -> String {
    format!("JDWP {}/{}", command.command_set, command.command)
}

/// Display text for a sent command: request id or error.
fn debug_send_text(
    command: Option<&crate::debugger::JdwpCommand>,
    result: &Result<u32, String>,
) -> String {
    let Some(command) = command else {
        return "No command prepared".to_string();
    };
    match result {
        Ok(request_id) => format!("{}: request {request_id}", debug_command_name(command)),
        Err(message) => format!("{} failed: {message}", debug_command_name(command)),
    }
}

/// Send a prepared command through the live session and remember the outcome.
fn transmit_debug(
    ctx: &egui::Context,
    command_id: egui::Id,
    studio: &mut Studio,
    command: Option<crate::debugger::JdwpCommand>,
) {
    let result = match &command {
        Some(command) => studio.send_debug_command(command),
        None => Err("No command prepared".to_string()),
    };
    let text = debug_send_text(command.as_ref(), &result);
    if let Err(message) = &result {
        studio.banner = Some(Banner::Error(message.clone()));
    }
    ctx.data_mut(|data| data.insert_temp(command_id, text));
}

/// One stack-frame row, with a marker for the selected frame.
fn debug_frame_label(frame: &crate::debugger::StackFrame, selected: bool) -> String {
    let location = match (frame.file.as_deref(), frame.line) {
        (Some(file), Some(line)) => format!("{file}:{line}"),
        (Some(file), None) => file.to_string(),
        _ => "unknown source".to_string(),
    };
    format!(
        "{} {}.{}  {location}",
        if selected { ">" } else { " " },
        frame.class,
        frame.method
    )
}

/// Debugger tool window: transport controls, threads, frames and variables.
fn debugger_window(ui: &mut egui::Ui, studio: &mut Studio) {
    use crate::debugger::SessionState;
    if !debugger_active(studio.debug.state) && studio.debug.state != SessionState::Failed {
        return;
    }
    let controls = debug_controls(studio.debug.state);
    let command_id = egui::Id::unique("debugger-prepared-command");
    let watch_id = egui::Id::unique("debugger-watch-expression");
    egui::Window::new("Debugger")
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-20.0, 80.0))
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{:?}", studio.debug.state))
                        .size(10.5)
                        .color(MUTED),
                );
                if ui
                    .add_enabled(controls.step, egui::Button::new("Step Over"))
                    .clicked()
                {
                    let command = studio.debug_step(crate::debugger::StepKind::Over);
                    transmit_debug(ui.ctx(), command_id, studio, command);
                }
                if ui
                    .add_enabled(controls.step, egui::Button::new("Step Into"))
                    .clicked()
                {
                    let command = studio.debug_step(crate::debugger::StepKind::Into);
                    transmit_debug(ui.ctx(), command_id, studio, command);
                }
                if ui
                    .add_enabled(controls.step, egui::Button::new("Step Out"))
                    .clicked()
                {
                    let command = studio.debug_step(crate::debugger::StepKind::Out);
                    transmit_debug(ui.ctx(), command_id, studio, command);
                }
                if ui
                    .add_enabled(controls.resume, egui::Button::new("Resume"))
                    .clicked()
                {
                    let command = studio.debug_resume();
                    transmit_debug(ui.ctx(), command_id, studio, command);
                }
                if ui
                    .add_enabled(controls.pause, egui::Button::new("Pause"))
                    .clicked()
                {
                    let command = studio.debug_pause();
                    transmit_debug(ui.ctx(), command_id, studio, command);
                }
                if ui
                    .add_enabled(controls.detach, egui::Button::new("Detach"))
                    .clicked()
                {
                    studio.stop_debug_session();
                    ui.ctx().data_mut(|data| {
                        data.insert_temp(command_id, "Detached.".to_string())
                    });
                }
                if studio.debug.state == SessionState::Suspended {
                    if let Some(thread) = studio.debug.paused_thread {
                        if ui.button("Accept suspension").clicked() {
                            studio.accept_debug_suspension(thread);
                        }
                    }
                }
            });

            // Thread selector.
            let threads: Vec<(usize, String, bool)> = studio
                .debug
                .threads
                .iter()
                .enumerate()
                .map(|(index, thread)| (index, thread.name.clone(), thread.suspended))
                .collect();
            if !threads.is_empty() {
                let mut choose_thread = None;
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Thread").size(10.0).color(MUTED));
                    let combo = egui::ComboBox::from_id_salt("debug-thread")
                        .selected_text(
                            threads
                                .get(studio.debug.selected_thread)
                                .map(|(_, name, _)| name.clone())
                                .unwrap_or_default(),
                        )
                        .show_ui(ui, |ui| {
                            for (index, name, suspended) in &threads {
                                let label =
                                    format!("{} {name}", if *suspended { "*" } else { " " });
                                if ui
                                    .selectable_label(
                                        *index == studio.debug.selected_thread,
                                        label,
                                    )
                                    .clicked()
                                {
                                    choose_thread = Some(*index);
                                }
                            }
                        });
                    combo.response.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::accesskit::Role::ComboBox,
                            true,
                            "debug thread",
                        )
                    });
                });
                if let Some(index) = choose_thread {
                    studio.select_debug_thread(index);
                    // Ask the VM for the new thread's stack.
                    let command = studio.debug_thread_frames_request();
                    transmit_debug(ui.ctx(), command_id, studio, command);
                }
            }

            // Frame list.
            let frames = studio.debug.frames.clone();
            if !frames.is_empty() {
                ui.separator();
                ui.label(RichText::new("Frames").size(11.0).strong());
                let mut choose_frame = None;
                for (index, frame) in frames.iter().enumerate() {
                    let selected = index == studio.debug.selected_frame;
                    if ui
                        .selectable_label(
                            selected,
                            RichText::new(debug_frame_label(frame, selected))
                                .monospace()
                                .size(10.0),
                        )
                        .clicked()
                    {
                        choose_frame = Some((index, frame.file.clone(), frame.line));
                    }
                }
                if let Some((index, file, line)) = choose_frame {
                    studio.select_debug_frame(index);
                    if let Some(file) = file {
                        let _ = studio.open_file_by_name(&file, line.unwrap_or(1));
                    }
                }
            }

            // Variables and the last decoded evaluation.
            if !studio.debug.variables.is_empty() {
                ui.separator();
                ui.label(RichText::new("Variables").size(11.0).strong());
                for variable in &studio.debug.variables {
                    ui.label(
                        RichText::new(format!("{} = {}", variable.name, variable.value))
                            .monospace()
                            .size(10.0),
                    );
                }
            }
            if let Some(evaluation) = &studio.debug.evaluation {
                ui.label(
                    RichText::new(format!("= {evaluation}"))
                        .monospace()
                        .size(10.0)
                        .color(RUN_GREEN),
                );
            }

            // Watches: evaluate through the session API.
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(RichText::new("Watch").size(10.0).color(MUTED));
                let mut expression: String = ui
                    .ctx()
                    .data(|data| data.get_temp(watch_id))
                    .unwrap_or_default();
                let watch = ui.add(
                    egui::TextEdit::singleline(&mut expression)
                        .desired_width(240.0)
                        .hint_text("expression"),
                );
                watch.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::accesskit::Role::TextInput,
                        true,
                        "watch expression",
                    )
                });
                if ui.button("Evaluate").clicked() {
                    // Answer what the static frame can answer; only the rest
                    // goes to the JDWP Evaluate command.
                    if studio.debug_evaluate_local(&expression).is_err() {
                        let thread = studio
                            .debug
                            .threads
                            .get(studio.debug.selected_thread)
                            .map(|thread| thread.id);
                        if let Some(thread) = thread {
                            let command = studio.debug.evaluate(
                                studio.debug.selected_frame,
                                thread,
                                &expression,
                                8,
                            );
                            transmit_debug(ui.ctx(), command_id, studio, command);
                        }
                    }
                }
                ui.ctx()
                    .data_mut(|data| data.insert_temp(watch_id, expression));
            });

            // Exception breakpoints: class pattern and suspend policy.
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(RichText::new("Exception").size(10.0).color(MUTED));
                let class_id = egui::Id::unique("debugger-exception-class");
                let policy_id = egui::Id::unique("debugger-exception-policy");
                let mut class: String = ui
                    .ctx()
                    .data(|data| data.get_temp(class_id))
                    .unwrap_or_default();
                let mut policy: usize = ui
                    .ctx()
                    .data(|data| data.get_temp(policy_id))
                    .unwrap_or(0);
                let class_edit = ui.add(
                    egui::TextEdit::singleline(&mut class)
                        .desired_width(180.0)
                        .hint_text("exception class"),
                );
                class_edit.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::accesskit::Role::TextInput,
                        true,
                        "exception class",
                    )
                });
                const POLICIES: [&str; 3] = ["caught", "uncaught", "both"];
                let policy_combo = egui::ComboBox::from_id_salt("debug-exception-policy")
                    .selected_text(POLICIES[policy])
                    .show_ui(ui, |ui| {
                        for (index, name) in POLICIES.iter().enumerate() {
                            ui.selectable_value(&mut policy, index, *name);
                        }
                    });
                policy_combo.response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::accesskit::Role::ComboBox,
                        true,
                        "exception policy",
                    )
                });
                if ui.button("Set exception breakpoint").clicked() {
                    match studio.debug_exception_command(&class, POLICIES[policy]) {
                        Ok(command) => {
                            transmit_debug(ui.ctx(), command_id, studio, Some(command))
                        }
                        Err(message) => {
                            studio.banner = Some(Banner::Error(message.clone()));
                            ui.ctx().data_mut(|data| {
                                data.insert_temp(
                                    command_id,
                                    format!("Exception breakpoint rejected: {message}"),
                                )
                            });
                        }
                    }
                }
                ui.ctx().data_mut(|data| {
                    data.insert_temp(class_id, class);
                    data.insert_temp(policy_id, policy);
                });
            });

            // Breakpoints known to the session, with their request ids.
            if !studio.debug.breakpoints.is_empty() {
                ui.separator();
                ui.label(RichText::new("Breakpoints").size(11.0).strong());
                let rows: Vec<(String, Option<u32>)> = studio
                    .debug
                    .breakpoints
                    .iter()
                    .map(|breakpoint| {
                        (
                            format!(
                                "{}:{}  {:?}",
                                breakpoint.path.display(),
                                breakpoint.line,
                                breakpoint.state
                            ),
                            breakpoint.request_id,
                        )
                    })
                    .collect();
                for (label, request) in rows {
                    ui.label(
                        RichText::new(format!(
                            "{label}  request {}",
                            request
                                .map(|id| id.to_string())
                                .unwrap_or_else(|| "-".to_string())
                        ))
                        .monospace()
                        .size(9.5)
                        .color(MUTED),
                    );
                }
                if ui.button("Clear breakpoint requests").clicked() {
                    for command in studio.debug.clear_breakpoint_requests() {
                        transmit_debug(ui.ctx(), command_id, studio, Some(command));
                    }
                }
            }

            let prepared: Option<String> =
                ui.ctx().data(|data| data.get_temp(command_id));
            if let Some(prepared) = prepared {
                ui.label(RichText::new(prepared).size(9.5).color(WARNING));
            }
        });
}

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

/// Directory compare (RS-690): classify two listings, filter by kind.
fn dircompare_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.dircompare_open {
        return;
    }
    let session =
        crate::dircompare::Session::new(&studio.dircompare_left, &studio.dircompare_right);
    let mut open = true;
    egui::Window::new("Compare Directories")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(620.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("One file per line: path size hash (from a tree walk)")
                    .size(10.0)
                    .color(MUTED),
            );
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Left").size(10.5).color(MUTED));
                    ui.add(
                        egui::TextEdit::multiline(&mut studio.dircompare_left)
                            .desired_rows(4)
                            .desired_width(280.0)
                            .font(egui::TextStyle::Monospace),
                    );
                });
                ui.vertical(|ui| {
                    ui.label(RichText::new("Right").size(10.5).color(MUTED));
                    ui.add(
                        egui::TextEdit::multiline(&mut studio.dircompare_right)
                            .desired_rows(4)
                            .desired_width(280.0)
                            .font(egui::TextStyle::Monospace),
                    );
                });
            });
            ui.horizontal(|ui| {
                let mut filter = studio.dircompare_filter.clone().unwrap_or_default();
                egui::ComboBox::from_id_salt("dircompare-filter")
                    .selected_text(if filter.is_empty() {
                        "all".to_string()
                    } else {
                        filter.clone()
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut filter, String::new(), "all");
                        for kind in ["changed", "identical", "left-only", "right-only"] {
                            ui.selectable_value(&mut filter, kind.to_string(), kind);
                        }
                    });
                studio.dircompare_filter = if filter.is_empty() {
                    None
                } else {
                    Some(filter)
                };
                ui.label(RichText::new(session.summary()).size(10.5).color(MUTED));
            });
            egui::ScrollArea::vertical()
                .id_salt("dircompare-rows")
                .max_height(280.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut filtered = session.clone();
                    filtered.set_filter(studio.dircompare_filter.as_deref());
                    for (path, kind) in filtered.visible() {
                        let color = match kind.as_str() {
                            "changed" => WARNING,
                            "identical" => MUTED,
                            "left-only" => ERROR,
                            _ => RUN_GREEN,
                        };
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(path).monospace().size(10.0).color(TEXT),
                            );
                            ui.label(RichText::new(kind).size(9.5).color(color));
                        });
                    }
                });
        });
    if !open {
        studio.dircompare_open = false;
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

/// Parse #RRGGBB or #AARRGGBB into an egui colour.
fn egui_color(hex: &str) -> Option<Color32> {
    let hex = hex.trim().trim_start_matches('#');
    let value = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        6 => Some(Color32::from_rgb(
            (value >> 16) as u8,
            (value >> 8) as u8,
            value as u8,
        )),
        8 => Some(Color32::from_rgba_premultiplied(
            (value >> 16) as u8,
            (value >> 8) as u8,
            value as u8,
            (value >> 24) as u8,
        )),
        _ => None,
    }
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

/// Display text for one Markdown link: local targets show their resolved path.
fn markdown_link_text(link: &crate::markdown::Link, local: Option<&str>) -> String {
    match local {
        Some(path) => format!("{} -> {path}", link.label),
        None => format!("{} -> {} (external)", link.label, link.target),
    }
}

/// Qualified symbol at `caret`: package + enclosing container + word.
fn qualified_symbol_at(text: &str, caret: usize) -> String {
    let package = text
        .lines()
        .find_map(|line| {
            let line = line.trim();
            line.strip_prefix("package ")
                .map(|rest| rest.trim_end_matches(';').trim().to_string())
        })
        .unwrap_or_default();
    let container = enclosing_container(text, caret);
    let symbol = word_at(text, caret).unwrap_or_default();
    crate::pathactions::qualified_symbol(&package, &container, &symbol)
}

/// Identifier under, or immediately before, one char offset.
fn word_at(text: &str, offset: usize) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mut index = offset.min(chars.len());
    if index >= chars.len() || !is_word(chars[index]) {
        if index == 0 || !is_word(chars[index - 1]) {
            return None;
        }
        index -= 1;
    }
    let mut start = index;
    while start > 0 && is_word(chars[start - 1]) {
        start -= 1;
    }
    let mut end = index;
    while end < chars.len() && is_word(chars[end]) {
        end += 1;
    }
    Some(chars[start..end].iter().collect())
}

/// Nearest `class` / `interface` / `object` / `enum` / `record` above the caret.
fn enclosing_container(text: &str, caret: usize) -> String {
    let prefix: String = text.chars().take(caret).collect();
    for line in prefix.lines().rev() {
        for keyword in ["class ", "interface ", "object ", "enum ", "record "] {
            if let Some(position) = line.find(keyword) {
                let rest = &line[position + keyword.len()..];
                let name: String = rest
                    .chars()
                    .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
                    .collect();
                if !name.is_empty() {
                    return name;
                }
            }
        }
    }
    String::new()
}

/// Density conversion line, or which field is malformed.
fn density_line(text: &str, density: &str) -> Result<String, String> {
    crate::density::describe(text, density).ok_or_else(|| {
        if crate::density::parse_density(density).is_none() {
            format!("Unknown density {density:?}")
        } else {
            format!("Unknown dimension {text:?}")
        }
    })
}

/// Windows appearance preference from the Personalize registry key.
///
/// `None` outside Windows or when the query fails.
fn system_appearance() -> Option<crate::systemtheme::Appearance> {
    #[cfg(windows)]
    {
        let mut command = std::process::Command::new("reg");
        command.args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "/v",
            "AppsUseLightTheme",
        ]);
        crate::processext::hide_window(&mut command);
        let output = command.output().ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let value = text
            .lines()
            .find(|line| line.contains("AppsUseLightTheme"))?
            .split_whitespace()
            .last()?
            .trim_start_matches("0x");
        Some(crate::systemtheme::parse(&format!(
            "AppsUseLightTheme={value}"
        )))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Light-mode decision when following the system preference.
fn system_light(
    appearance: Option<crate::systemtheme::Appearance>,
    opted_in: bool,
) -> Option<bool> {
    match crate::systemtheme::follow(appearance?, opted_in) {
        "light" => Some(true),
        "dark" => Some(false),
        _ => None,
    }
}

/// Percentage label for the workbench zoom control.
fn zoom_percent(zoom: f32) -> String {
    format!("{:.0}%", zoom * 100.0)
}

/// Whether a settings row matches the search query (empty matches all).
fn settings_match(query: &str, label: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty() || label.to_lowercase().contains(&query)
}

/// Status line for the monitor section: mode plus its derived summary.
fn monitor_status_text(
    mode: crate::perfmode::Mode,
    settings: &crate::perfmode::Settings,
) -> String {
    format!("{}: {}", mode.name(), crate::perfmode::summary(settings))
}

/// Memory and worker lines for the monitor section.
fn monitor_usage_text(
    usage: &crate::studio::ResourceUsage,
    workers: usize,
) -> Vec<String> {
    vec![
        format!(
            "IDE memory: {} private / {} working set",
            crate::byteunit::human(usage.ide_private_bytes),
            crate::byteunit::human(usage.ide_working_set_bytes)
        ),
        format!(
            "Helpers: {} process(es), {}",
            usage.helper_processes,
            crate::byteunit::human(usage.helper_working_set_bytes)
        ),
        format!("Workers: {workers}"),
    ]
}

/// First Alt+letter key press this frame (RS-777).
///
/// Windows menus mark one letter per item; holding Alt and pressing it invokes
/// that item. Non-letter keys and plain letters are ignored.
fn alt_mnemonic(ctx: &egui::Context) -> Option<char> {
    ctx.input(|input| {
        if !input.modifiers.alt {
            return None;
        }
        input.events.iter().find_map(|event| match event {
            egui::Event::Key { key, pressed: true, .. } => {
                let name = key.name();
                let mut chars = name.chars();
                match chars.next() {
                    Some(ch) if ch.is_ascii_alphabetic() && chars.next().is_none() => {
                        Some(ch.to_ascii_lowercase())
                    }
                    _ => None,
                }
            }
            _ => None,
        })
    })
}

/// Actions bound to `chord` in the active keymap, in binding order.
fn actions_for_chord(bindings: &[crate::keymap::Binding], chord: &str) -> Vec<String> {
    let Some(parsed) = crate::keymap::parse_chord(chord) else {
        return Vec::new();
    };
    let wanted = crate::keymap::format_chord(&parsed);
    bindings
        .iter()
        .filter(|binding| crate::keymap::format_chord(&binding.chord) == wanted)
        .map(|binding| binding.action.clone())
        .collect()
}

/// One line naming the settings an import transferred.
fn portable_import_text(keys: &[String]) -> String {
    if keys.is_empty() {
        "Imported no settings.".to_string()
    } else {
        format!("Imported {} setting(s): {}", keys.len(), keys.join(", "))
    }
}

/// Character ranges of the symbol under the caret, for usage painting.
fn usage_ranges(text: &str, caret: usize) -> Vec<(usize, usize)> {
    crate::selectionhighlight::symbol_usages(text, caret)
        .into_iter()
        .map(|range| (range.start, range.end))
        .collect()
}

/// One-line AVD list for the maintenance section.
pub(crate) fn avd_list_text(names: &[String]) -> String {
    if names.is_empty() {
        "AVDs: none".to_string()
    } else {
        format!("AVDs: {}", names.join(", "))
    }
}

/// Rotation status line and whether it is a confirmed state.
pub(crate) fn rotation_line(name: &str, error: Option<&str>) -> (String, bool) {
    match error {
        Some(error) => (error.to_string(), false),
        None => (format!("Verified rotation: {name}"), true),
    }
}

/// Button text for installing `count` selected splits.
pub(crate) fn split_install_text(count: usize) -> String {
    if count == 0 {
        "No splits selected".to_string()
    } else {
        format!("Install {count} split(s)")
    }
}

/// Runnable gutter rows as `(line, icon)`.
fn gutter_run_rows(text: &str) -> Vec<(usize, &'static str)> {
    crate::gutterrun::markers(text)
        .into_iter()
        .map(|marker| (marker.line, crate::gutterrun::icon(&marker)))
        .collect()
}

/// Gutter colour for one covered/missed source line.
fn coverage_color(mark: &str) -> Option<Color32> {
    match mark {
        "+" => Some(RUN_GREEN),
        "-" => Some(ERROR),
        _ => None,
    }
}

/// Why a probable test is affected: it references the symbol or is named after it.
fn test_impact_reason(path: &str, symbol: &str, affected_paths: &[String]) -> String {
    if affected_paths.iter().any(|affected| affected == path) {
        format!("references {symbol}")
    } else {
        format!("named after {symbol}")
    }
}

/// Explanation shown for a low-confidence impact result.
fn low_confidence_note(confidence: crate::impact::Confidence) -> Option<&'static str> {
    (confidence == crate::impact::Confidence::Low).then_some(
        "Low confidence: no exact symbol match; the list is a broad fallback - verify by running the tests manually.",
    )
}

/// The paired test or production file for `path` among `files`.
///
/// A test file maps to its production subject, any other file to its test;
/// the result keeps the spelling of the matching tree entry.
fn related_class(path: &str, files: &[String]) -> Option<String> {
    let wanted = if crate::testpair::is_test(path) {
        crate::testpair::production_for(path)
    } else {
        crate::testpair::test_for(path)
    }?;
    let key = crate::pathactions::normalize(std::path::Path::new(&wanted));
    files
        .iter()
        .find(|file| {
            crate::pathactions::normalize(std::path::Path::new(file))
                .eq_ignore_ascii_case(&key)
        })
        .cloned()
}

/// Base directory for per-window workspace settings (`%APPDATA%`).
fn workspace_app_data() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// Command line and workspace file for a second window on `project`.
fn second_window_command(project: &std::path::Path) -> (Vec<String>, PathBuf) {
    (
        crate::multiwindow::spawn_args(project),
        crate::multiwindow::settings_file(&workspace_app_data(), project),
    )
}

/// Resource overlay provenance (RS-526): competing versions of one resource
/// and the winner for the active variant.
fn overlay_provenance_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.overlay_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Overlay provenance")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(520.0)
        .show(ui.ctx(), |ui| {
            egui::Grid::new("overlay-provenance-grid")
                .num_columns(2)
                .show(ui, |ui| {
                    ui.label("Resource type");
                    ui.text_edit_singleline(&mut studio.overlay_kind);
                    ui.end_row();
                    ui.label("Name");
                    ui.text_edit_singleline(&mut studio.overlay_name);
                    ui.end_row();
                });
            ui.separator();
            let kind = studio.overlay_kind.clone();
            let name = studio.overlay_name.clone();
            for line in studio.resource_overlay_report(&kind, &name) {
                ui.label(egui::RichText::new(line).monospace().size(10.5));
            }
        });
    if !open {
        studio.overlay_open = false;
    }
}

/// Margin sides the one-side control offers, in `MARGIN_ATTRIBUTES` order.
fn margin_sides() -> Vec<&'static str> {
    crate::layout_props::MARGIN_ATTRIBUTES
        .iter()
        .filter_map(|attribute| attribute.strip_prefix("android:layout_margin"))
        .filter_map(|suffix| match suffix {
            "Start" => Some("start"),
            "Top" => Some("top"),
            "End" => Some("end"),
            "Bottom" => Some("bottom"),
            "Left" => Some("left"),
            "Right" => Some("right"),
            "Horizontal" => Some("horizontal"),
            "Vertical" => Some("vertical"),
            // The bare `android:layout_margin` is the whole-margin row.
            _ => None,
        })
        .collect()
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
    // Preview configuration: device profile, orientation and fit scale.
    let system_ui_id = ui.make_persistent_id("layout-preview-system-ui");
    let mut show_system_ui: bool = ui
        .ctx()
        .data(|data| data.get_temp(system_ui_id))
        .unwrap_or(false);
    ui.horizontal(|ui| {
        let profiles = crate::previewdevice::profiles();
        let previous = ui.small_button("<");
        previous.widget_info(|| {
            egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, "Previous device")
        });
        if previous.clicked() {
            studio.preview_device = crate::previewdevice::previous(&profiles, &studio.preview_device);
        }
        ui.label(RichText::new(&studio.preview_device).size(10.5));
        let next = ui.small_button(">");
        next.widget_info(|| {
            egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, "Next device")
        });
        if next.clicked() {
            studio.preview_device = crate::previewdevice::next(&profiles, &studio.preview_device);
        }
        ui.separator();
        if ui
            .small_button(crate::previewrotate::label(studio.preview_orientation))
            .clicked()
        {
            studio.preview_orientation =
                crate::previewrotate::toggle(studio.preview_orientation);
        }
        ui.separator();
        let theme_names = crate::previewtheme::available(&studio.project_themes());
        let theme_combo = egui::ComboBox::from_id_salt("preview-theme")
            .selected_text(if studio.preview_theme.is_empty() {
                "Theme".to_string()
            } else {
                studio.preview_theme.clone()
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut studio.preview_theme, String::new(), "(none)");
                for name in theme_names {
                    ui.selectable_value(&mut studio.preview_theme, name.clone(), name);
                }
            });
        theme_combo.response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::accesskit::Role::ComboBox, true, "preview theme")
        });
        ui.checkbox(&mut studio.preview_night, "Night");
        ui.separator();
        ui.checkbox(&mut show_system_ui, "System UI");
    });
    ui.ctx()
        .data_mut(|data| data.insert_temp(system_ui_id, show_system_ui));

    let profile = crate::previewdevice::find(
        &crate::previewdevice::profiles(),
        &studio.preview_device,
    );
    let density = profile.as_ref().map(|profile| profile.dpi).unwrap_or(160);
    let density_value_id = ui.make_persistent_id("layout-density-value");
    let density_dpi_id = ui.make_persistent_id("layout-density-dpi");
    let mut density_value: String = ui
        .ctx()
        .data(|data| data.get_temp(density_value_id))
        .unwrap_or_else(|| "16dp".to_string());
    let mut density_dpi: String = ui
        .ctx()
        .data(|data| data.get_temp(density_dpi_id))
        .unwrap_or_else(|| density.to_string());
    ui.horizontal(|ui| {
        ui.label(RichText::new("Value").size(10.0).color(MUTED));
        ui.add(
            egui::TextEdit::singleline(&mut density_value)
                .desired_width(70.0)
                .hint_text("16dp"),
        );
        ui.label(RichText::new("Density").size(10.0).color(MUTED));
        ui.add(
            egui::TextEdit::singleline(&mut density_dpi)
                .desired_width(60.0)
                .hint_text("420"),
        );
        match density_line(&density_value, &density_dpi) {
            Ok(line) => {
                ui.label(RichText::new(line).size(10.0).color(TEXT));
            }
            Err(message) => {
                ui.label(RichText::new(message).size(10.0).color(ERROR));
            }
        };
    });
    ui.ctx().data_mut(|data| {
        data.insert_temp(density_value_id, density_value.clone());
        data.insert_temp(density_dpi_id, density_dpi.clone());
    });
    let (base_width, base_height) = profile
        .as_ref()
        .map(|profile| {
            let (width, height) = crate::previewdevice::dp(profile);
            (width as u32, height as u32)
        })
        .unwrap_or((360, 640));
    let (screen_width, screen_height) = crate::previewrotate::device_bounds(
        base_width,
        base_height,
        studio.preview_orientation,
    );
    let (pixel_width, pixel_height) = profile
        .as_ref()
        .map(|profile| {
            let (width, height) = crate::previewdevice::bounds(profile);
            crate::previewrotate::device_bounds(width, height, studio.preview_orientation)
        })
        .unwrap_or((screen_width, screen_height));
    let mut config = preview_config(studio, &text, pixel_width, pixel_height, density);
    let (draw_width, draw_height) = match &config {
        Some(_) => (pixel_width, pixel_height),
        None => (screen_width, screen_height),
    };
    // dp -> draw units: a configured preview works in pixels.
    let unit_scale = draw_width as f32 / screen_width as f32;
    let orientation = match studio.preview_orientation {
        crate::previewrotate::Orientation::Portrait => "portrait",
        crate::previewrotate::Orientation::Landscape => "landscape",
    };
    let system_params: Vec<(String, String)> = if show_system_ui {
        vec![("showSystemUi".to_string(), "true".to_string())]
    } else {
        Vec::new()
    };
    let (bars, content) = system_ui_layout(
        (screen_width, screen_height),
        &system_params,
        orientation,
        unit_scale,
    );
    if let Some(config) = config.as_mut() {
        if show_system_ui {
            // Layout measures the content region, not the bars.
            config.width = content.width().round() as u32;
            config.height = content.height().round() as u32;
        }
    }

    let root = match &config {
        Some(config) => crate::layout_preview::parse_layout_with(&text, config),
        None => crate::layout_preview::parse_layout(&text),
    };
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
    let placed = match &config {
        Some(config) => crate::layout_preview::render(&text, config),
        None => crate::layout_preview::layout(
            &root,
            content.width().round() as u32,
            content.height().round() as u32,
        ),
    };
    let available = (ui.available_width(), 200.0);
    let scale = crate::zoomfit::fit(
        available,
        (draw_width as f32, draw_height as f32),
        0.05,
        2.0,
    );
    ui.label(
        RichText::new(crate::zoomfit::zoom_to_fit_label(
            available,
            (draw_width as f32, draw_height as f32),
        ))
        .size(9.5)
        .color(MUTED),
    );
    if let Some(config) = &config {
        ui.label(
            RichText::new(format!(
                "{}x{} px · {} dpi · {} theme value(s) · {} resource(s)",
                config.width,
                config.height,
                config.density,
                config.theme.len(),
                config.resources.len()
            ))
            .size(9.5)
            .color(MUTED),
        );
    }
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(draw_width as f32 * scale, draw_height as f32 * scale),
        egui::Sense::hover(),
    );
    let painter = ui.painter();
    let background = studio
        .preview_background()
        .and_then(|hex| egui_color(&hex))
        .unwrap_or(Color32::from_rgb(0x1E, 0x1E, 0x1E));
    painter.rect_filled(rect, 3.0, background);
    for (kind, bar_rect) in &bars {
        let bar_rect = egui::Rect::from_min_size(
            rect.min + egui::vec2(bar_rect.min.x * scale, bar_rect.min.y * scale),
            egui::vec2(bar_rect.width() * scale, bar_rect.height() * scale),
        );
        let fill = match kind {
            crate::previewsystemui::BarKind::Status => Color32::from_rgb(0x20, 0x20, 0x20),
            crate::previewsystemui::BarKind::Navigation => Color32::from_rgb(0x16, 0x16, 0x16),
            crate::previewsystemui::BarKind::Cutout => Color32::BLACK,
        };
        painter.rect_filled(bar_rect, 0.0, fill);
        painter.text(
            bar_rect.center(),
            egui::Align2::CENTER_CENTER,
            kind.label(),
            egui::FontId::monospace(8.0),
            MUTED,
        );
    }
    let mut preview_choice: Option<usize> = None;
    for (index, item) in placed.iter().enumerate() {
        let min = rect.min
            + egui::vec2(
                (content.min.x + item.rect.x as f32) * scale,
                (content.min.y + item.rect.y as f32) * scale,
            );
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
        let (tag, start) = studio
            .layout_editor
            .selected()
            .map(|element| (element.tag.clone(), element.start))
            .unwrap_or_default();
        ui.label(RichText::new(format!("Selected: {tag}")).size(10.0).color(MUTED));
        // Design-time text: tools:text wins over android:text, then a sample.
        let design_attrs: Vec<(String, String)> = studio
            .doc()
            .map(|doc| {
                let read = |name: &str| {
                    crate::xmlattr::attribute(&doc.text, start, name)
                        .map(|attribute| attribute.value)
                        .unwrap_or_default()
                };
                vec![
                    ("android:text".to_string(), read("android:text")),
                    ("tools:text".to_string(), read("tools:text")),
                ]
            })
            .unwrap_or_default();
        ui.label(
            RichText::new(format!(
                "Design text: {}",
                crate::sampledata::resolve_text(&design_attrs, &tag)
            ))
            .size(9.5)
            .color(MUTED),
        );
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
        // Data binding: variables and setter-type mismatches in this layout.
        for line in studio.databinding_report() {
            ui.label(RichText::new(line).size(9.5).color(MUTED));
        }
        let properties = crate::layout_props::editable_for(&tag);
        let typed = crate::layout_props::typed_for(&tag);
        let available = studio.resource_choice_names();
        let mut apply: Option<(&'static str, String)> = None;
        let mut margin_apply: Option<(String, String)> = None;
        let mut generate_id = false;
        for property in properties {
            let buffer = match property.name {
                "android:text" => &mut studio.layout_attr_text,
                "android:padding" => &mut studio.layout_attr_padding,
                "android:orientation" => &mut studio.layout_attr_orientation,
                "android:id" => &mut studio.layout_attr_id,
                "android:layout_margin" => &mut studio.layout_attr_margin,
                "android:layout_width" => &mut studio.layout_attr_width,
                "android:layout_height" => &mut studio.layout_attr_height,
                _ => continue,
            };
            ui.horizontal(|ui| {
                let caption =
                    ui.label(RichText::new(property.label).size(10.5).color(MUTED));
                let response = ui
                    .add(egui::TextEdit::singleline(buffer).desired_width(120.0))
                    .labelled_by(caption.id);
                let enter =
                    response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.small_button("Apply").clicked() || enter {
                    apply = Some((property.name, buffer.clone()));
                }
                if property.name == "android:id" && ui.small_button("Generate").clicked() {
                    generate_id = true;
                }
            });
            let choices = typed
                .iter()
                .find(|(name, _)| name.as_str() == property.name)
                .map(|(_, ty)| crate::layout_props::resource_choices(ty, &available))
                .unwrap_or_default();
            if !choices.is_empty() {
                egui::ComboBox::from_id_salt(property.name)
                    .selected_text("resource")
                    .width(110.0)
                    .show_ui(ui, |ui| {
                        for choice in &choices {
                            if ui.selectable_label(false, choice.as_str()).clicked() {
                                apply = Some((property.name, choice.clone()));
                            }
                        }
                    });
            }
            if property.name == "android:text" {
                if let Some(resolved) = resolved_text.as_ref() {
                    ui.label(RichText::new(format!("= {resolved}")).size(9.5).color(MUTED));
                }
            }
        }
        // Any framework attribute the widget accepts, added through the typed
        // edit path (one undo step). The picker state lives in egui memory.
        let new_name_id = ui.make_persistent_id("layout-new-attribute");
        let new_value_id = ui.make_persistent_id("layout-new-attribute-value");
        let applicable: Vec<String> = crate::attrcomplete::applicable(&tag)
            .into_iter()
            .map(|attribute| attribute.name)
            .collect();
        let mut chosen: String = ui
            .ctx()
            .data(|data| data.get_temp(new_name_id))
            .unwrap_or_else(|| applicable.first().cloned().unwrap_or_default());
        let mut new_value: String = ui
            .ctx()
            .data(|data| data.get_temp(new_value_id))
            .unwrap_or_default();
        ui.horizontal(|ui| {
            ui.label(RichText::new("New attribute").size(10.5).color(MUTED));
            let attribute_picker = egui::ComboBox::from_id_salt("layout-new-attribute-picker")
                .selected_text(&chosen)
                .width(180.0)
                .show_ui(ui, |ui| {
                    for name in &applicable {
                        ui.selectable_value(&mut chosen, name.clone(), name);
                    }
                });
            attribute_picker.response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::accesskit::Role::ComboBox, true, "new attribute")
            });
            ui.add(
                egui::TextEdit::singleline(&mut new_value)
                    .hint_text("value")
                    .desired_width(110.0),
            );
            if ui.small_button("Add").clicked() {
                if let Err(message) = studio.apply_layout_attribute(&chosen, &new_value) {
                    studio.banner = Some(Banner::Error(message));
                }
            }
        });
        ui.ctx().data_mut(|data| {
            data.insert_temp(new_name_id, chosen.clone());
            data.insert_temp(new_value_id, new_value.clone());
        });
        // One margin side at a time: the whole-margin row cannot express
        // `layout_marginStart`-style overrides. Selector and value live in
        // egui memory, so Studio needs no extra field.
        let side_id = ui.make_persistent_id("layout-margin-side");
        let value_id = ui.make_persistent_id("layout-margin-value");
        let mut side: String = ui
            .ctx()
            .data(|data| data.get_temp(side_id))
            .unwrap_or_else(|| "start".to_string());
        let mut value: String = ui
            .ctx()
            .data(|data| data.get_temp(value_id))
            .unwrap_or_default();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Margin side").size(10.5).color(MUTED));
            let side_combo = egui::ComboBox::from_id_salt("layout-margin-side-picker")
                .selected_text(&side)
                .width(110.0)
                .show_ui(ui, |ui| {
                    for option in margin_sides() {
                        ui.selectable_value(&mut side, option.to_string(), option);
                    }
                });
            side_combo.response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::accesskit::Role::ComboBox, true, "margin side")
            });
            ui.add(
                egui::TextEdit::singleline(&mut value)
                    .hint_text("16dp")
                    .desired_width(90.0),
            );
            if ui.small_button("Apply margin").clicked() {
                margin_apply = Some((side.clone(), value.clone()));
            }
        });
        ui.ctx().data_mut(|data| {
            data.insert_temp(side_id, side.clone());
            data.insert_temp(value_id, value.clone());
        });
        if let Some((side, value)) = margin_apply {
            if let Err(message) = studio.set_layout_margin(&side, &value) {
                studio.banner = Some(Banner::Error(message));
            }
        }
        if let Some((name, value)) = apply {
            if let Err(message) = studio.apply_layout_attribute(name, &value) {
                studio.banner = Some(Banner::Error(message));
            }
        }
        if generate_id {
            match studio.assign_layout_id() {
                Ok(id) => studio.banner = Some(Banner::Info(format!("Assigned id {id}."))),
                Err(message) => studio.banner = Some(Banner::Error(message)),
            }
        }
        // Prefixes used in this layout but not declared on its root.
        let text = studio.doc().map(|doc| doc.text.clone()).unwrap_or_default();
        let missing = crate::xmlnsdeclare::missing(&text);
        if !missing.is_empty() {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Missing {}", missing.join(", ")))
                        .size(10.0)
                        .color(WARNING),
                );
                if ui.small_button("Declare").clicked() {
                    if let Err(message) = studio.declare_missing_namespaces() {
                        studio.banner = Some(Banner::Error(message));
                    }
                }
            });
        }
    }

    if let Some(index) = choose {
        studio.select_layout_element(index);
    }
    if let Some(index) = preview_choice {
        studio.select_layout_element(index);
    }
}

/// Bars and content rectangle for a preview, in draw units.
///
/// `bounds` is the device screen in dp and `unit_scale` converts dp to the
/// preview's draw units (1.0 for the plain dp preview, dpi/160 for a pixel
/// preview). Without `showSystemUi` the bars are empty and the content keeps
/// the whole screen.
fn system_ui_layout(
    bounds: (u32, u32),
    params: &[(String, String)],
    orientation: &str,
    unit_scale: f32,
) -> (
    Vec<(crate::previewsystemui::BarKind, egui::Rect)>,
    egui::Rect,
) {
    let bars = crate::previewsystemui::bars(bounds, params, orientation)
        .into_iter()
        .map(|bar| {
            (
                bar.kind,
                egui::Rect::from_min_size(
                    egui::pos2(bar.x * unit_scale, bar.y * unit_scale),
                    egui::vec2(bar.width * unit_scale, bar.height * unit_scale),
                ),
            )
        })
        .collect();
    let (x, y, width, height) = crate::previewsystemui::content_area(bounds, params, orientation);
    let content = egui::Rect::from_min_size(
        egui::pos2(x as f32 * unit_scale, y as f32 * unit_scale),
        egui::vec2(width as f32 * unit_scale, height as f32 * unit_scale),
    );
    (bars, content)
}

/// Preview configuration from the device size, project theme and resolved
/// string references in `text`.
///
/// `None` when the project supplies neither theme values nor resources, so the
/// caller keeps the plain, unconfigured preview.
fn preview_config(
    studio: &Studio,
    text: &str,
    width: u32,
    height: u32,
    density: u32,
) -> Option<crate::layout_preview::PreviewConfig> {
    let themes = studio.project_themes();
    let mut theme = theme_values(&themes, &studio.preview_theme);
    if let Some(background) = studio.preview_background() {
        if !theme.iter().any(|(key, _)| key == "colorBackground") {
            theme.push(("colorBackground".to_string(), background));
        }
    }
    let resources = resolved_strings(studio, text);
    if theme.is_empty() && resources.is_empty() {
        return None;
    }
    let mut config = crate::layout_preview::PreviewConfig::new(width, height, density);
    config.theme = theme;
    config.resources = resources;
    Some(config)
}

/// Nearest-wins item values along a theme's parent chain.
fn theme_values(
    themes: &[crate::previewtheme::Theme],
    name: &str,
) -> Vec<(String, String)> {
    let mut values: Vec<(String, String)> = Vec::new();
    for theme in crate::previewtheme::chain(themes, name) {
        for (key, value) in &theme.items {
            if !values.iter().any(|(existing, _)| existing == key) {
                values.push((key.clone(), value.clone()));
            }
        }
    }
    values
}

/// `(@string/name, value)` for every reference the active variant resolves.
fn resolved_strings(studio: &Studio, text: &str) -> Vec<(String, String)> {
    let Some(variant) = studio.active_variant().cloned() else {
        return Vec::new();
    };
    let crate::studio::SyncState::Ready { model, .. } = &studio.sync else {
        return Vec::new();
    };
    string_references(text)
        .into_iter()
        .filter_map(|reference| {
            let name = reference.strip_prefix("@string/")?;
            match crate::resources::resolve_string(model, &variant, name) {
                crate::resources::Resolution::Found(declaration) => {
                    Some((reference, declaration.value))
                }
                _ => None,
            }
        })
        .collect()
}

/// `@string/name` references in `text`, deduped in first-use order.
fn string_references(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("@string/") {
        let tail = &rest[start + "@string/".len()..];
        let name: String = tail
            .chars()
            .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
            .collect();
        rest = &tail[name.len()..];
        if name.is_empty() {
            continue;
        }
        let reference = format!("@string/{name}");
        if !out.contains(&reference) {
            out.push(reference);
        }
    }
    out
}

/// Read-only hex view for binary files (they never enter the text editor).
fn hex_view_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    let Some((path, text)) = studio.hex_view.clone() else {
        return;
    };
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string());
    let mut open = true;
    egui::Window::new(format!("Hex - {name}"))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(720.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(path.display().to_string())
                    .size(10.0)
                    .color(MUTED),
            );
            egui::ScrollArea::both()
                .max_height(520.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.label(RichText::new(text).monospace().size(11.0).color(TEXT));
                });
        });
    if !open {
        studio.hex_view = None;
    }
}

/// JSON Path (Ctrl+Alt+Shift+J): resolve an RFC 6901 pointer in the active
/// JSON buffer and show the selected value.
fn json_path_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.json_path_open {
        return;
    }
    let mut open = true;
    egui::Window::new("JSON Path")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(420.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new("RFC 6901 pointer, e.g. /dependencies/0/name")
                    .size(10.0)
                    .color(MUTED),
            );
            let response = ui.add(
                egui::TextEdit::singleline(&mut studio.json_path_query)
                    .id(ui.make_persistent_id("json-path-field"))
                    .desired_width(f32::INFINITY)
                    .hint_text("/path/to/value"),
            );
            let enter =
                response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button("Resolve").clicked() || enter {
                studio.resolve_json_path();
            }
            if !studio.json_path_result.is_empty() {
                ui.separator();
                ui.add(
                    egui::Label::new(
                        RichText::new(&studio.json_path_result)
                            .monospace()
                            .size(11.0)
                            .color(TEXT),
                    )
                    .wrap_mode(egui::TextWrapMode::Extend),
                );
            }
        });
    if !open {
        studio.json_path_open = false;
    }
}

/// Theme inheritance explorer (RS-522): the chain, the winning declaration and
/// the framework default for one widget attribute.
fn theme_explorer_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.theme_explorer_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Theme inheritance")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(460.0)
        .show(ui.ctx(), |ui| {
            egui::Grid::new("theme-explorer-grid")
                .num_columns(2)
                .show(ui, |ui| {
                    ui.label("Widget");
                    ui.text_edit_singleline(&mut studio.theme_explorer_widget);
                    ui.end_row();
                    ui.label("Attribute");
                    ui.text_edit_singleline(&mut studio.theme_explorer_attr);
                    ui.end_row();
                });
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(studio.theme_inheritance_report()).monospace());
                });
        });
    if !open {
        studio.theme_explorer_open = false;
    }
}

/// Color picker (Ctrl+Alt+Shift+K): hex input, preview, HSV and WCAG contrast
/// against the editor background.
fn color_picker_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.color_picker_open {
        return;
    }
    let mut open = true;
    let rgb = crate::colorconv::hex_to_rgb(&studio.color_hex);
    egui::Window::new("Color")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(320.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut studio.color_hex)
                    .desired_width(f32::INFINITY)
                    .hint_text("#RRGGBB"),
            );
            if let Some(rgb) = rgb {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 48.0),
                    egui::Sense::hover(),
                );
                ui.painter()
                    .rect_filled(rect, 3.0, Color32::from_rgb(rgb.r, rgb.g, rgb.b));
                let hsv = crate::colorconv::rgb_to_hsv(rgb);
                ui.label(
                    RichText::new(format!(
                        "RGB {}, {}, {}   HSV {:.0}°, {:.0}%, {:.0}%",
                        rgb.r,
                        rgb.g,
                        rgb.b,
                        hsv.h,
                        hsv.s * 100.0,
                        hsv.v * 100.0
                    ))
                    .size(10.5)
                    .color(MUTED),
                );
                let background = crate::colorconv::Rgb {
                    r: 0x2B,
                    g: 0x2B,
                    b: 0x2B,
                };
                let ratio = crate::colorconv::contrast(rgb, background);
                ui.label(
                    RichText::new(format!("Contrast on editor background: {ratio:.2}:1"))
                        .size(10.5)
                        .color(if ratio >= 4.5 { RUN_GREEN } else { WARNING }),
                );
            } else {
                ui.label(RichText::new("Not a valid color").size(11.0).color(ERROR));
            }
            ui.horizontal(|ui| {
                for hex in [
                    "#F27B72", "#E5C07B", "#7FB86A", "#589DF6", "#A97BE0", "#FFFFFF",
                    "#000000",
                ] {
                    let color = crate::colorconv::hex_to_rgb(hex)
                        .map(|rgb| Color32::from_rgb(rgb.r, rgb.g, rgb.b))
                        .unwrap_or(MUTED);
                    let response = ui.add(
                        egui::Button::new(" ")
                            .fill(color)
                            .min_size(egui::vec2(22.0, 18.0)),
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, hex)
                    });
                    if response.clicked() {
                        studio.color_hex = hex.to_string();
                    }
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                let can_apply = crate::colorconv::hex_to_rgb(&studio.color_hex).is_some()
                    && studio.doc().is_some();
                if ui
                    .add_enabled(can_apply, egui::Button::new("Apply"))
                    .on_hover_text("Write the color at the caret or over the selection")
                    .clicked()
                {
                    let hex = studio.color_hex.clone();
                    if apply_color(studio, &hex) {
                        studio.color_picker_open = false;
                    }
                }
            });
        });
    if !open {
        studio.color_picker_open = false;
    }
}

/// Write `hex` over the active selection (or at the caret) as one undo step.
///
/// Returns false when the value is not a color or no document is open. An
/// eight-digit ARGB literal under the selection keeps its alpha channel,
/// because Android color resources are often spelled `#AARRGGBB`.
fn apply_color(studio: &mut Studio, hex: &str) -> bool {
    let Some(rgb) = crate::colorconv::hex_to_rgb(hex) else {
        return false;
    };
    let Some(doc) = studio.doc_mut() else {
        return false;
    };
    let old = doc.text.clone();
    let before = doc.caret_state();
    let start = doc.caret.min(doc.anchor);
    let end = doc.caret.max(doc.anchor);
    let selected: String = old.chars().skip(start).take(end - start).collect();
    let replacement = argb_text(&selected, rgb);
    let mut text: String = old.chars().take(start).collect();
    text.push_str(&replacement);
    text.extend(old.chars().skip(end));
    doc.text = text;
    let caret = start + replacement.chars().count();
    doc.set_caret(caret, caret);
    let after = doc.caret_state();
    doc.record_command(&old, before, after);
    true
}

/// `#AARRGGBB` when the replaced text had an alpha channel, else `#RRGGBB`.
fn argb_text(selected: &str, rgb: crate::colorconv::Rgb) -> String {
    let hex = crate::colorconv::rgb_to_hex(rgb);
    let trimmed = selected.trim();
    let (prefix, digits) = if let Some(digits) = trimmed.strip_prefix('#') {
        ("#", digits)
    } else if let Some(digits) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        ("0x", digits)
    } else {
        return hex;
    };
    if digits.len() == 8 && digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return format!("{prefix}{}{}", &digits[..2], &hex[1..]);
    }
    hex
}

/// Find Action (Ctrl+Shift+A): fuzzy action list that runs a command.
fn command_palette_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.command_palette_open {
        return;
    }
    let registry = crate::commandpalette::actions();
    let matches: Vec<crate::commandpalette::Action> =
        crate::commandpalette::matching(&registry, &studio.command_palette_query)
            .into_iter()
            .cloned()
            .collect();
    let mut open = true;
    let mut chosen: Option<String> = None;
    let mut chosen_file: Option<String> = None;
    let mut chosen_symbol: Option<(String, usize)> = None;
    egui::Window::new("Find Action")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(460.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            let response = ui.add(
                egui::TextEdit::singleline(&mut studio.command_palette_query)
                    .id(ui.make_persistent_id("command-palette-field"))
                    .desired_width(f32::INFINITY)
                    .hint_text("Action name"),
            );
            if studio.command_palette_focus {
                response.request_focus();
                studio.command_palette_focus = false;
            }
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for action in &matches {
                        let label = match &action.shortcut {
                            Some(shortcut) => format!("{}   ({shortcut})", action.title),
                            None => action.title.clone(),
                        };
                        if ui
                            .selectable_label(false, label)
                            .on_hover_text(&action.category)
                            .clicked()
                        {
                            chosen = Some(action.id.clone());
                        }
                    }
                    // Files and symbols share the same box (Search Everywhere).
                    let files: Vec<String> = studio
                        .tree
                        .iter()
                        .filter(|node| !node.is_dir)
                        .map(|node| node.name.clone())
                        .collect();
                    let symbols = studio.search_symbols();
                    let hits = crate::search_everywhere::search(
                        &studio.command_palette_query,
                        &files,
                        &symbols,
                        &[],
                    );
                    for (kind, group) in crate::search_everywhere::group(&hits) {
                        let title = match kind {
                            crate::search_everywhere::HitKind::File => "Files",
                            crate::search_everywhere::HitKind::Symbol => "Symbols",
                            crate::search_everywhere::HitKind::Action => "Actions",
                        };
                        ui.label(RichText::new(title).strong().size(10.0).color(MUTED));
                        for hit in group {
                            if ui
                                .selectable_label(false, &hit.label)
                                .on_hover_text(&hit.detail)
                                .clicked()
                            {
                                match kind {
                                    crate::search_everywhere::HitKind::File => {
                                        chosen_file = Some(hit.label.clone())
                                    }
                                    crate::search_everywhere::HitKind::Action => {}
                                    crate::search_everywhere::HitKind::Symbol => {
                                        if let Some((path, line)) =
                                            hit.detail.rsplit_once(':')
                                        {
                                            chosen_symbol = Some((
                                                path.to_string(),
                                                line.parse().unwrap_or(1),
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }
                });
            if response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                if let Some(first) = matches.first() {
                    chosen = Some(first.id.clone());
                }
            }
        });
    if let Some(id) = chosen {
        studio.command_palette_open = false;
        run_palette_action(studio, &id);
    }
    if let Some(name) = chosen_file {
        studio.command_palette_open = false;
        if let Some(path) = studio
            .tree
            .iter()
            .find(|node| !node.is_dir && node.name == name)
            .map(|node| node.path.clone())
        {
            studio.open_goto_file_path(&path);
        }
    }
    if let Some((path, line)) = chosen_symbol {
        studio.command_palette_open = false;
        studio.open_at_line(&PathBuf::from(path), line);
    }
    if !open {
        studio.command_palette_open = false;
    }
}

/// Map a palette action id to the real command.
fn run_palette_action(studio: &mut Studio, id: &str) {
    match id {
        "open-file" => studio.open_goto_file(),
        "find-in-files" => studio.open_find_in_files(),
        "replace" => studio.open_replace(),
        "go-to-line" => studio.open_goto_line(),
        "go-to-class" => studio.open_class_search(),
        "settings" => studio.open_settings(),
        "terminal" => {
            studio.show_build = true;
            studio.build_tab = crate::studio::BuildTab::Terminal;
            studio.terminal_focus = true;
        }
        "device-manager" => studio.device_manager_open = true,
        "run" => {
            if let Err(message) = studio.run_active() {
                studio.banner = Some(Banner::Error(message));
            }
        }
        "debug" => match studio.start_debug() {
            Ok(message) => studio.banner = Some(Banner::Info(message)),
            Err(message) => studio.banner = Some(Banner::Error(message)),
        },
        "reformat-code" => {
            if let Err(message) = studio.lsp_format_active() {
                studio.banner = Some(Banner::Error(message));
            }
        }
        "optimize-imports" => studio.optimize_imports_active(),
        "toggle-case" => studio.toggle_case_selection(),
        "surround-with" => studio.open_surround(),
        "local-history" => studio.open_local_history(),
        "markdown-preview" => studio.open_markdown_preview(),
        "apk-analyzer" => {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Android package", &["apk", "aab", "zip"])
                .pick_file()
            {
                studio.load_apk(&path);
            }
        }
        "new-file" => studio.open_new_file(),
        "delete-file" => studio.open_delete_file(),
        "change-signature" => studio.open_change_signature(),
        "move-class" => studio.open_move_class(),
        "extract-method" => studio.open_extract_method(),
        "inline-variable" => studio.open_inline_var(),
        "introduce-variable" => studio.open_introduce_var(),
        "safe-delete" => {
            if let Err(message) = studio.safe_delete_at_caret() {
                studio.banner = Some(Banner::Error(message));
            }
        }
        "generate-overrides" => studio.open_generate_overrides(),
        "implement-methods" => studio.open_implement_members(),
        "generate-getters-setters" => studio.open_getters_setters(),
        "auto-import" => studio.auto_import_at_caret(),
        "toggle-offline" => studio.toggle_gradle_offline(),
        "gradle-jdk" => studio.open_gradle_jdk(),
        "build-analyzer" => studio.open_build_analyzer(),
        "source-roots" => studio.open_source_roots(),
        "toggle-theme" => {
            studio.toggle_editor_theme();
        }
        "composite-builds" => studio.composite_builds_open = true,
        "agp-upgrade" => studio.open_agp_upgrade(),
        "add-dependency" => studio.open_add_dependency(),
        "rebuild" => {
            if let Err(message) = studio.rebuild_active() {
                studio.banner = Some(Banner::Error(message));
            }
        }
        "stop-build" => studio.cancel_run(),
        "task-output" => studio.task_output_open = true,
        "render-failures" => studio.open_render_failures(),
        "compose-preview" => studio.open_compose_preview(),
        "compose-animations" => studio.open_compose_animations(),
        "live-edit" => studio.live_edit_open = true,
        "ui-check" => studio.run_ui_check(),
        "recomposition" => studio.open_recomposition(),
        "native-alloc" => studio.open_native_alloc(),
        "heap-dump" => studio.open_heap_dump(),
        "method-trace" => studio.open_method_trace(),
        "cpu-profile" => studio.open_cpu_profile(),
        "device-tools" => studio.open_device_tools(),
        "locate-artifact" => studio.open_artifact(),
        "resource-browser" => studio.open_resource_browser(),
        "rename-resource" => studio.open_res_rename(),
        "merged-manifest" => studio.open_merged_manifest(),
        "vector-asset" => studio.open_vector_asset(),
        "translations" => studio.open_translations(),
        "launcher-icon" => studio.open_launcher_icon(),
        "new-resource-file" => studio.open_res_create("file"),
        "new-values-resource" => studio.open_res_create("values"),
        "new-qualified-resource" => studio.open_res_create("qualified"),
        "extract-string" => studio.open_extract_string(),
        "mark-nontranslatable" => {
            if let Err(message) = studio.mark_nontranslatable() {
                studio.banner = Some(Banner::Error(message));
            }
        }
        "guidelines" => studio.open_guidelines(),
        "widget-palette" => studio.widget_palette_open = true,
        _ => {}
    }
}

/// Test Results: JUnit XML suites, cases, durations and failure details.
fn test_results_view(ui: &mut egui::Ui, studio: &mut Studio) {
    let mut load = false;
    let mut reopen = false;
    let mut rerun = false;
    ui.horizontal(|ui| {
        if ui.small_button("Load reports").clicked() {
            load = true;
        }
        let (passed, failed, skipped) = crate::testreport::totals(&studio.test_suites);
        ui.label(
            RichText::new(format!("{passed} passed, {failed} failed, {skipped} skipped"))
                .size(10.5)
                .color(MUTED),
        );
        let hide_id = ui.make_persistent_id("test-results-hide-passing");
        let ignored_id = ui.make_persistent_id("test-results-show-ignored");
        let mut hide_passing: bool =
            ui.ctx().data(|data| data.get_temp(hide_id)).unwrap_or(false);
        let mut show_ignored: bool =
            ui.ctx().data(|data| data.get_temp(ignored_id)).unwrap_or(true);
        if ui
            .checkbox(&mut hide_passing, RichText::new("Hide passing").size(10.0))
            .changed()
        {
            ui.ctx().data_mut(|data| data.insert_temp(hide_id, hide_passing));
        }
        if ui
            .checkbox(&mut show_ignored, RichText::new("Show ignored").size(10.0))
            .changed()
        {
            ui.ctx().data_mut(|data| data.insert_temp(ignored_id, show_ignored));
        }
        let failed = failed_tests(&studio.test_suites);
        if !failed.is_empty() && ui.button(rerun_failed_text(failed.len())).clicked() {
            rerun = true;
        }
    });
    if load {
        let directory = studio.test_results_directory();
        let started = studio.test_build_started;
        if let Err(message) = studio.load_test_results(&directory, started) {
            studio.banner = Some(Banner::Error(message));
        }
    }

    // Exported runs can be reopened straight from the build directory.
    let reports = crate::testreport::reports_in(&studio.test_results_directory());
    let report_id = ui.make_persistent_id("test-report-choice");
    let reopened_id = ui.make_persistent_id("test-report-reopened");
    let mut chosen: Option<PathBuf> = ui
        .ctx()
        .data(|data| data.get_temp::<Option<PathBuf>>(report_id))
        .flatten();
    if !reports.is_empty() {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Exported runs").size(10.0).color(MUTED));
            if ui
                .add_enabled(chosen.is_some(), egui::Button::new("Reopen"))
                .clicked()
            {
                reopen = true;
            }
        });
        ui.horizontal_wrapped(|ui| {
            for path in &reports {
                let selected = chosen.as_ref() == Some(path);
                if ui.selectable_label(selected, report_name(path)).clicked() {
                    chosen = Some(path.clone());
                }
            }
        });
    }
    ui.label(
        RichText::new(format!(
            "Selected report: {}",
            chosen
                .as_ref()
                .map(|path| report_name(path))
                .unwrap_or_else(|| "none".to_string())
        ))
        .size(9.5)
        .color(MUTED),
    );
    // The chooser is a per-frame local, so remember it for the Reopen click.
    ui.ctx()
        .data_mut(|data| data.insert_temp(report_id, chosen.clone()));
    if reopen {
        if let Some(path) = &chosen {
            match crate::testreport::reopen(path) {
                Ok(run) => {
                    studio.test_results_error = None;
                    let summary = reopened_summary(&run);
                    studio.test_suites = run.suites;
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(reopened_id, summary));
                }
                Err(message) => studio.test_results_error = Some(message),
            }
        }
    }
    let reopened: Option<String> = ui.ctx().data(|data| data.get_temp(reopened_id));
    if let Some(summary) = reopened {
        ui.label(RichText::new(summary).size(10.0).color(ACCENT));
    }
    if let Some(error) = studio.test_results_error.clone() {
        ui.label(RichText::new(error).size(11.0).color(ERROR));
    }

    // Source text for declaration lookup: one read pass over Kotlin/Java files.
    let source_files: Vec<(String, String)> = studio
        .tree
        .iter()
        .filter(|node| !node.is_dir)
        .filter(|node| {
            matches!(
                node.path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .map(|extension| extension.to_ascii_lowercase())
                    .as_deref(),
                Some("kt" | "java")
            )
        })
        .filter_map(|node| {
            let path = node.path.display().to_string();
            std::fs::read_to_string(&node.path)
                .ok()
                .map(|text| (path, text))
        })
        .collect();
    let suites = studio.test_suites.clone();
    let cases: Vec<(String, bool)> = suites
        .iter()
        .flat_map(|suite| suite.cases.iter())
        .map(|case| {
            (
                crate::testreport::identity(case),
                case.status == crate::testreport::TestStatus::Passed,
            )
        })
        .collect();
    let hide_passing: bool = ui
        .ctx()
        .data(|data| data.get_temp(ui.make_persistent_id("test-results-hide-passing")))
        .unwrap_or(false);
    let show_ignored: bool = ui
        .ctx()
        .data(|data| data.get_temp(ui.make_persistent_id("test-results-show-ignored")))
        .unwrap_or(true);
    let visible_cases: Vec<String> = crate::hidepassing::visible(&cases, hide_passing)
        .into_iter()
        .map(|(identity, _)| identity.clone())
        .collect();
    let mut jump: Option<(String, usize)> = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for suite in &suites {
                ui.label(RichText::new(&suite.name).strong().size(11.5).color(BRIGHT));
                for case in &suite.cases {
                    if !visible_cases.contains(&crate::testreport::identity(case)) {
                        continue;
                    }
                    if !show_ignored && case.status == crate::testreport::TestStatus::Skipped {
                        continue;
                    }
                    let (marker, color) = case_marker(case.status);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(marker).monospace().size(10.0).color(color));
                        ui.label(
                            RichText::new(crate::testreport::identity(case))
                                .size(11.0)
                                .color(TEXT),
                        );
                        ui.label(
                            RichText::new(crate::durationfmt::human(
                                (case.duration_ms / 1000) as u32,
                            ))
                            .size(10.0)
                            .color(MUTED),
                        );
                    });
                    // Every status is navigable: the declaration needs no
                    // failure text. A failed case without a declaration keeps
                    // its first source frame as the fallback.
                    let declaration = crate::testreport::declaration(case, &source_files);
                    let mut target = declaration
                        .map(|declaration| (declaration.path, declaration.line));
                    if target.is_none() {
                        if let Some(failure) = &case.failure {
                            let frames = crate::stacktrace::parse(failure);
                            if let Some(frame) = crate::stacktrace::first_source_frame(&frames) {
                                if let (Some(file), Some(line)) = (frame.file.clone(), frame.line) {
                                    target = Some((file, line));
                                }
                            }
                        }
                    }
                    if let Some((file, line)) = target {
                        if ui
                            .add(
                                egui::Label::new(
                                    RichText::new(format!("{file}:{line}"))
                                        .size(10.5)
                                        .color(ACCENT)
                                        .underline(),
                                )
                                .sense(egui::Sense::click()),
                            )
                            .clicked()
                        {
                            jump = Some((file, line));
                        }
                    }
                    if let Some(failure) = &case.failure {
                        match assertion_parts(failure) {
                            Some((expected, actual)) => {
                                let row = ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!("expected: {expected}"))
                                            .monospace()
                                            .size(10.0)
                                            .color(RUN_GREEN),
                                    );
                                    ui.label(
                                        RichText::new(format!("actual: {actual}"))
                                            .monospace()
                                            .size(10.0)
                                            .color(ERROR),
                                    );
                                })
                                .response;
                                row.on_hover_text(failure);
                            }
                            None => {
                                ui.label(
                                    RichText::new(failure).monospace().size(10.0).color(ERROR),
                                );
                            }
                        }
                    }
                }
            }
        });
    if rerun {
        let failed = failed_tests(&studio.test_suites);
        let module = studio
            .configs
            .get(studio.selected_config)
            .map(|config| config.module.clone())
            .unwrap_or_default();
        let variant = studio
            .active_variant()
            .map(|variant| variant.name.clone())
            .unwrap_or_default();
        let args = crate::rerunfailed::gradle_args(&failed, &module, &variant);
        if let Some((task, extra)) = args.split_first() {
            let extra: Vec<&str> = extra.iter().map(String::as_str).collect();
            match studio.run_gradle_task_args(task, &extra) {
                Ok(()) => studio.banner = Some(Banner::Info(format!("Launched {task}"))),
                Err(message) => studio.banner = Some(Banner::Error(message)),
            }
        }
    }
    if let Some((file, line)) = jump {
        if let Err(message) = studio.open_file_by_name(&file, line) {
            studio.banner = Some(Banner::Error(message));
        }
    }
}

/// Marker and colour for one test status.
fn case_marker(
    status: crate::testreport::TestStatus,
) -> (&'static str, Color32) {
    match status {
        crate::testreport::TestStatus::Passed => ("PASS", RUN_GREEN),
        crate::testreport::TestStatus::Failed => ("FAIL", ERROR),
        crate::testreport::TestStatus::Skipped => ("SKIP", WARNING),
    }
}

/// File name of one exported report, for the chooser.
fn report_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

/// Failed test identities from the loaded suites, for Rerun failed.
fn failed_tests(
    suites: &[crate::testreport::TestSuite],
) -> Vec<crate::rerunfailed::FailedTest> {
    let results: Vec<(String, String, bool)> = suites
        .iter()
        .flat_map(|suite| suite.cases.iter())
        .map(|case| {
            (
                case.class.clone(),
                case.name.clone(),
                case.status == crate::testreport::TestStatus::Passed,
            )
        })
        .collect();
    crate::rerunfailed::from_results(&results)
}

/// Label of the Rerun failed button.
fn rerun_failed_text(count: usize) -> String {
    if count == 0 {
        "No failed tests".to_string()
    } else {
        format!("Rerun failed ({count})")
    }
}

/// Expected and actual values embedded in a JUnit assertion message.
fn assertion_parts(failure: &str) -> Option<(String, String)> {
    let first = failure.lines().next().unwrap_or(failure);
    if let Some(rest) = first.split_once("expected:<").map(|(_, rest)| rest) {
        if let Some((expected, rest)) = rest.split_once("> but was:<") {
            if let Some(actual) = rest.split('>').next() {
                return Some((expected.to_string(), actual.to_string()));
            }
        }
    }
    let lower = failure.to_ascii_lowercase();
    let at = lower.find("expected:")?;
    let bt = lower.find("actual:")?;
    if bt <= at {
        return None;
    }
    let expected = failure[at + "expected:".len()..bt].trim();
    let actual = failure[bt + "actual:".len()..].trim();
    if expected.is_empty() || actual.is_empty() {
        return None;
    }
    Some((expected.to_string(), actual.to_string()))
}

/// One-line summary of a reopened exported run.
fn reopened_summary(run: &crate::testreport::ReopenedRun) -> String {
    let failures = if run.failures.is_empty() {
        String::new()
    } else {
        format!(
            " - {} failure(s): {}",
            run.failures.len(),
            run.failures.join(", ")
        )
    };
    format!(
        "Reopened: {} passed, {} failed, {} skipped{failures}",
        run.passed, run.failed, run.skipped
    )
}

fn edit_configurations_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.edit_configs_open {
        return;
    }
    let mut open = true;
    let mut close = false;
    let mut save = false;
    let project_key = studio
        .project
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let store_id = ui.make_persistent_id(("run-configurations", project_key));
    // Named configurations live in egui memory so edits survive frames; the
    // serializer writes them to the project when the user saves.
    let mut store: crate::runconfigurations::ConfigurationStore = ui
        .ctx()
        .data(|data| data.get_temp(store_id))
        .unwrap_or_else(|| seed_run_configurations(studio));
    store.selected = store.selected.min(store.configurations.len().saturating_sub(1));
    egui::Window::new("Run Configurations")
        .collapsible(false)
        .resizable(false)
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
                    studio.select_config(index);
                    store.selected = index.min(store.configurations.len().saturating_sub(1));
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
            let custom_task = ui.add_enabled(
                studio.use_custom,
                egui::TextEdit::singleline(&mut studio.custom_task)
                    .hint_text(":app:assembleDebug")
                    .desired_width(f32::INFINITY),
            );
            custom_task.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::accesskit::Role::TextInput,
                    true,
                    "custom task",
                )
            });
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

            ui.add_space(8.0);
            ui.separator();
            ui.label(RichText::new("Named configurations").size(11.0).color(MUTED));
            egui::ScrollArea::vertical()
                .id_salt("run-configuration-names")
                .max_height(90.0)
                .show(ui, |ui| {
                    for index in 0..store.configurations.len() {
                        let name = store.configurations[index].name.clone();
                        if ui.selectable_label(store.selected == index, name).clicked() {
                            store.selected = index;
                        }
                    }
                });
            if let Some(config) = store.configurations.get_mut(store.selected) {
                ui.add_space(4.0);
                config_field(ui, "Name", &mut config.name);
                config_field(ui, "Module", &mut config.module);
                config_field(ui, "Task", &mut config.task);
                let mut activity = config.activity.clone().unwrap_or_default();
                if config_field(ui, "Activity", &mut activity).changed() {
                    config.activity = non_empty(activity);
                }
                let mut device = config.device_serial.clone().unwrap_or_default();
                if config_field(ui, "Device", &mut device).changed() {
                    config.device_serial = non_empty(device);
                }
                let mut deploy = config.deploy_target.clone().unwrap_or_default();
                if config_field(ui, "Deploy APK", &mut deploy).changed() {
                    config.deploy_target = non_empty(deploy);
                }
                let mut arguments = config.arguments.join("\n");
                if config_field_lines(ui, "Arguments", &mut arguments).changed() {
                    config.arguments = config_lines(&arguments);
                }
                let mut env = config
                    .env
                    .iter()
                    .map(|(key, value)| format!("{key}={value}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                if config_field_lines(ui, "Env", &mut env).changed() {
                    config.env = env_pairs(&env);
                }
                ui.horizontal(|ui| {
                    ui.checkbox(&mut config.debug, "Wait for debugger");
                    ui.checkbox(&mut config.cold_boot, "Cold boot");
                });
                let problems = config.validate();
                if !problems.is_empty() {
                    ui.label(RichText::new(problems.join("; ")).size(10.5).color(ERROR));
                }
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Save configurations").clicked() {
                    save = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
    ui.ctx().data_mut(|data| data.insert_temp(store_id, store.clone()));
    if save {
        match save_run_configurations(studio, &store) {
            Ok(message) => studio.banner = Some(Banner::Info(message)),
            Err(message) => studio.banner = Some(Banner::Error(message)),
        }
    }
    if close || !open {
        studio.edit_configs_open = false;
    }
}

/// Named configurations for the edit dialog, seeded from Studio's synced list.
fn seed_run_configurations(studio: &Studio) -> crate::runconfigurations::ConfigurationStore {
    use crate::runconfigurations::{ConfigurationStore, RunConfiguration};

    let mut configurations: Vec<RunConfiguration> = studio
        .configs
        .iter()
        .map(|config| {
            let mut run = RunConfiguration::android_app(&config.label, &config.module);
            run.task = config.task.clone();
            if !studio.launch_activity_name.is_empty() {
                run.activity = Some(studio.launch_activity_name.clone());
            }
            run.device_serial = studio.selected_device.clone();
            run
        })
        .collect();
    let mut selected = studio.selected_config;
    if studio.use_custom {
        let mut custom = RunConfiguration::android_app("Custom", "");
        custom.task = studio.custom_task.clone();
        selected = configurations.len();
        configurations.push(custom);
    }
    ConfigurationStore {
        selected: selected.min(configurations.len().saturating_sub(1)),
        configurations,
    }
}

/// Write the named configurations and make the selected one drive Run.
fn save_run_configurations(
    studio: &mut Studio,
    store: &crate::runconfigurations::ConfigurationStore,
) -> Result<String, String> {
    let project = studio
        .project
        .clone()
        .ok_or_else(|| "Open a project first.".to_string())?;
    let path = project.join(".idea").join("runConfigurations.json");
    let json = store.to_json();
    // The serializer is the contract: never write a document the parser
    // cannot read back (duplicate names, unroundtrippable env entries).
    crate::runconfigurations::ConfigurationStore::from_json(&json)
        .map_err(|error| format!("Run configurations did not round-trip: {error}"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    std::fs::write(&path, &json).map_err(|error| format!("{}: {error}", path.display()))?;

    if let Some(config) = store.configurations.get(store.selected) {
        studio.launch_activity_name = config.activity.clone().unwrap_or_default();
        studio.selected_device = config.device_serial.clone();
        match studio.configs.iter().position(|current| current.label == config.name) {
            Some(index) => {
                studio.selected_config = index;
                studio.use_custom = false;
                if let Some(current) = studio.configs.get_mut(index) {
                    current.task = config.task.clone();
                    current.module = config.module.clone();
                }
            }
            None => {
                studio.custom_task = config.task.clone();
                studio.use_custom = true;
            }
        }
    }

    Ok(format!(
        "Saved {} run configuration(s) to {}.",
        store.configurations.len(),
        path.display()
    ))
}

/// One labelled single-line field in the run-configuration editor.
fn config_field(ui: &mut egui::Ui, label: &str, text: &mut String) -> egui::Response {
    ui.horizontal(|ui| {
        let caption = ui.add_sized(
            [86.0, 20.0],
            egui::Label::new(RichText::new(label).size(11.0)).truncate(),
        );
        ui.add(
            egui::TextEdit::singleline(text)
                .id(ui.make_persistent_id(("run-config-field", label)))
                .desired_width(f32::INFINITY),
        )
        .labelled_by(caption.id)
    })
    .inner
}

/// One labelled multi-line field (arguments, environment).
fn config_field_lines(ui: &mut egui::Ui, label: &str, text: &mut String) -> egui::Response {
    ui.horizontal(|ui| {
        let caption = ui.add_sized(
            [86.0, 20.0],
            egui::Label::new(RichText::new(label).size(11.0)).truncate(),
        );
        ui.add(
            egui::TextEdit::multiline(text)
                .id(ui.make_persistent_id(("run-config-field", label)))
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        )
        .labelled_by(caption.id)
    })
    .inner
}

fn non_empty(text: String) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

fn config_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

fn env_pairs(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim().to_string(), value.to_string()))
        .filter(|(key, _)| !key.is_empty())
        .collect()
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
/// Close Others prompt (RS-013): unsaved siblings get Save all, Discard or
/// Cancel instead of a flat refusal.
fn close_others_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    let Some(keep) = studio.close_others_pending() else {
        return;
    };
    let keep_name = studio
        .tabs
        .get(keep)
        .map(|doc| doc.file_name())
        .unwrap_or_default();
    let dirty = studio
        .tabs
        .iter()
        .enumerate()
        .filter(|(index, doc)| *index != keep && doc.dirty())
        .count();
    let mut choice: Option<bool> = None;
    let mut cancel = false;
    egui::Window::new("Close Other Tabs")
        .collapsible(false)
        .resizable(false)
        .default_width(380.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            ui.label(
                RichText::new(format!(
                    "{dirty} other tab(s) have unsaved changes. Keep only {keep_name}?"
                ))
                .size(11.0),
            );
            ui.horizontal(|ui| {
                if ui.button("Save All").clicked() {
                    choice = Some(true);
                }
                if ui.button("Discard").clicked() {
                    choice = Some(false);
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
    if let Some(save) = choice {
        studio.resolve_close_others(save);
    } else if cancel {
        studio.close_others_prompt = None;
    }
}

/// RS-306: stage individual lines of one changed file.
fn stage_lines_window(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.stage_open {
        return;
    }
    let path = studio.stage_path.clone().unwrap_or_default();
    let mut close = false;
    let mut apply = false;
    let mut toggled: Option<(usize, usize)> = None;
    let mut select_all: Option<usize> = None;
    egui::Window::new(format!("Stage Lines - {path}"))
        .collapsible(false)
        .resizable(true)
        .default_width(760.0)
        .show(ui.ctx(), |ui| {
            let Some(session) = studio.stage_session.as_ref() else {
                return;
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(session.summary()).size(10.5).color(MUTED));
            });
            if let Some(error) = &studio.stage_error {
                ui.label(RichText::new(error).size(10.0).color(ERROR));
            }
            egui::ScrollArea::vertical()
                .id_salt("stage-lines")
                .max_height(360.0)
                .show(ui, |ui| {
                    for (hunk_index, hunk) in session.hunks().iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&hunk.header).monospace().size(10.5).color(ACCENT),
                            );
                            if ui.small_button("All").clicked() {
                                select_all = Some(hunk_index);
                            }
                        });
                        for (line_index, line) in hunk.lines.iter().enumerate() {
                            let mut selected = session.is_selected(hunk_index, line_index);
                            let changed = !line.starts_with(' ');
                            let color = match line.chars().next() {
                                Some('+') => RUN_GREEN,
                                Some('-') => ERROR,
                                _ => MUTED,
                            };
                            ui.horizontal(|ui| {
                                if ui.add_enabled(changed, egui::Checkbox::without_text(&mut selected)).changed() {
                                    toggled = Some((hunk_index, line_index));
                                }
                                ui.label(RichText::new(line).monospace().size(10.0).color(color));
                            });
                        }
                    }
                });
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!session.is_empty(), egui::Button::new("Stage Selected"))
                    .clicked()
                {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    if let Some((hunk, line)) = toggled {
        if let Err(message) = studio.stage_toggle(hunk, line) {
            studio.stage_error = Some(message);
        }
    }
    if let Some(hunk) = select_all {
        if let Some(session) = studio.stage_session.as_mut() {
            session.select_all(hunk);
        }
    }
    if apply {
        match studio.run_stage() {
            Ok(()) => close = true,
            Err(message) => studio.stage_error = Some(message),
        }
    }
    if close {
        studio.stage_open = false;
        studio.stage_session = None;
        studio.stage_path = None;
        studio.stage_error = None;
    }
}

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

/// Navigable supertype/subtype tree for the type at the caret.
fn type_hierarchy_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.type_hierarchy_open {
        return;
    }
    let mut open = true;
    let mut chosen: Option<usize> = None;
    egui::Window::new(format!("Type Hierarchy - {}", studio.type_hierarchy_name))
        .collapsible(false)
        .resizable(true)
        .default_width(420.0)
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
            ui.label(RichText::new("Ctrl+H").size(10.0).color(MUTED));
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if studio.type_hierarchy_nodes.is_empty() {
                        ui.label(
                            RichText::new("No supertypes or subtypes")
                                .size(11.0)
                                .color(MUTED),
                        );
                    }
                    for (index, node) in studio.type_hierarchy_nodes.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add_space((node.depth.saturating_sub(1)) as f32 * 14.0);
                            let arrow = if node.depth == 0 { "•" } else { "↳" };
                            let label = format!("{arrow} {}", node.name);
                            if ui
                                .selectable_label(false, RichText::new(label).size(11.5))
                                .clicked()
                            {
                                chosen = Some(index);
                            }
                            if let Some(decl) = crate::typehierarchy::declaration(
                                &studio.type_hierarchy_decls,
                                &node.name,
                            ) {
                                let file = decl
                                    .path
                                    .rsplit(['\\', '/'])
                                    .next()
                                    .unwrap_or(&decl.path);
                                ui.label(
                                    RichText::new(format!("{file}:{}", decl.line))
                                        .size(9.5)
                                        .color(MUTED),
                                );
                            }
                        });
                    }
                });
        });
    if let Some(index) = chosen {
        studio.open_type_hierarchy_node(index);
    } else if !open {
        studio.type_hierarchy_open = false;
    }
}

/// Navigable caller/callee tree for the function at the caret.
fn call_hierarchy_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.call_hierarchy_open {
        return;
    }
    let mut open = true;
    let mut chosen: Option<usize> = None;
    let mut flip = false;
    egui::Window::new(format!("Call Hierarchy - {}", studio.call_hierarchy_name))
        .collapsible(false)
        .resizable(true)
        .default_width(420.0)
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
            ui.horizontal(|ui| {
                ui.label(RichText::new("Ctrl+Alt+C").size(10.0).color(MUTED));
                if ui
                    .selectable_label(
                        studio.call_hierarchy_show_callers,
                        RichText::new("Callers").size(10.5),
                    )
                    .clicked()
                {
                    flip = true;
                }
                if ui
                    .selectable_label(
                        !studio.call_hierarchy_show_callers,
                        RichText::new("Callees").size(10.5),
                    )
                    .clicked()
                {
                    flip = true;
                }
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if studio.call_hierarchy_nodes.is_empty() {
                        ui.label(
                            RichText::new("No callers or callees")
                                .size(11.0)
                                .color(MUTED),
                        );
                    }
                    for (index, node) in studio.call_hierarchy_nodes.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add_space((node.depth.saturating_sub(1)) as f32 * 14.0);
                            let arrow = if node.depth <= 1 { "ΓÇó" } else { "Γå│" };
                            let label = format!("{arrow} {}", node.name);
                            if ui
                                .selectable_label(false, RichText::new(label).size(11.5))
                                .clicked()
                            {
                                chosen = Some(index);
                            }
                            let file = node.path.rsplit(['\\', '/']).next().unwrap_or(&node.path);
                            ui.label(
                                RichText::new(format!("{file}:{}", node.line))
                                    .size(9.5)
                                    .color(MUTED),
                            );
                        });
                    }
                });
        });
    if flip {
        studio.toggle_call_hierarchy_direction();
    }
    if let Some(index) = chosen {
        studio.open_call_hierarchy_node(index);
    } else if !open {
        studio.call_hierarchy_open = false;
    }
}

/// Grouped, searchable project map with collapsible sections.
fn project_intelligence_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    use crate::projectintel::Group;

    if !studio.project_intel_open {
        return;
    }
    let mut open = true;
    let mut chosen: Option<usize> = None;
    let mut toggled: Option<Group> = None;

    egui::Window::new("Project Intelligence")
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
            ui.add(
                egui::TextEdit::singleline(&mut studio.project_intel_query)
                    .id(ui.make_persistent_id("project-intel-field"))
                    .desired_width(f32::INFINITY)
                    .hint_text("Search modules, types, screens, resources, tests"),
            );
            ui.label(RichText::new("Ctrl+Alt+P").size(10.0).color(MUTED));
            ui.separator();

            // One row list for headers and items, so the scroll area can draw
            // only the visible rows of a large project.
            let groups = studio.project_intel_groups();
            let mut rows: Vec<(Option<Group>, usize)> = Vec::new();
            for (group, items) in &groups {
                rows.push((Some(*group), items.len()));
                if !studio.project_intel_collapsed.contains(group) {
                    for index in items {
                        rows.push((None, *index));
                    }
                }
            }
            let flat: Vec<usize> = rows
                .iter()
                .filter_map(|(header, value)| header.is_none().then_some(*value))
                .collect();
            let total = flat.len();
            if total == 0 {
                studio.project_intel_selected = 0;
            } else {
                if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                    studio.project_intel_selected = (studio.project_intel_selected + 1) % total;
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                    studio.project_intel_selected =
                        (studio.project_intel_selected + total - 1) % total;
                }
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    chosen = flat.get(studio.project_intel_selected).copied();
                }
            }
            let selected = flat.get(studio.project_intel_selected).copied();

            let row_height = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
            egui::ScrollArea::vertical()
                .max_height(380.0)
                .auto_shrink([false, false])
                .show_rows(ui, row_height, rows.len(), |ui, range| {
                    for (header, value) in &rows[range] {
                        match header {
                            Some(group) => {
                                let collapsed = studio.project_intel_collapsed.contains(group);
                                let arrow = if collapsed { "▶" } else { "▼" };
                                let label = format!("{arrow} {} ({value})", group.label());
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(label).size(11.0).strong(),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    toggled = Some(*group);
                                }
                            }
                            None => {
                                let item = &studio.project_intel_items[*value];
                                let file = item
                                    .path
                                    .rsplit(['\\', '/'])
                                    .next()
                                    .unwrap_or_default();
                                let label = if item.navigable() {
                                    format!("{}   {file}:{}", item.name, item.line)
                                } else {
                                    item.name.clone()
                                };
                                if ui
                                    .selectable_label(
                                        selected == Some(*value),
                                        RichText::new(label).size(11.0),
                                    )
                                    .clicked()
                                {
                                    chosen = Some(*value);
                                }
                            }
                        }
                    }
                });
            ui.separator();
            ui.label(
                RichText::new(crate::projectintel::summary(&studio.project_intel_items))
                    .size(9.5)
                    .color(MUTED),
            );
        });

    if let Some(group) = toggled {
        studio.toggle_project_intel_group(group);
    } else if let Some(index) = chosen {
        studio.open_project_intel_item(index);
    } else if !open {
        studio.project_intel_open = false;
    }
}

/// Dependents, affected modules and probable tests for one symbol.
fn change_impact_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.impact_open {
        return;
    }
    let mut open = true;
    let mut chosen_reference: Option<usize> = None;
    let mut chosen_test: Option<usize> = None;

    egui::Window::new("Change Impact")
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
            ui.label(RichText::new("Ctrl+Alt+I").size(10.0).color(MUTED));
            let Some(impact) = studio.impact.as_ref() else {
                ui.label(RichText::new("No impact analysis").size(11.0).color(MUTED));
                return;
            };
            ui.horizontal(|ui| {
                ui.heading(RichText::new(&impact.symbol).size(14.0));
                let color = match impact.confidence {
                    crate::impact::Confidence::High => {
                        Color32::from_rgb(0x7F, 0xB8, 0x6A)
                    }
                    crate::impact::Confidence::Medium => {
                        Color32::from_rgb(0xE0, 0xBF, 0x6A)
                    }
                    crate::impact::Confidence::Low => ERROR,
                };
                ui.label(
                    RichText::new(format!("{} confidence", impact.confidence.label()))
                        .size(10.0)
                        .color(color),
                );
            });
            ui.label(RichText::new(impact.summary()).size(10.5).color(MUTED));
            if let Some(note) = low_confidence_note(impact.confidence) {
                ui.label(RichText::new(note).size(9.5).color(ERROR));
            }
            ui.separator();

            egui::ScrollArea::vertical()
                .max_height(280.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (index, reference) in impact.references.iter().enumerate() {
                        let file = reference
                            .path
                            .rsplit(['\\', '/'])
                            .next()
                            .unwrap_or(&reference.path);
                        let label = format!(
                            "{}:{}  [{}]  {}",
                            file, reference.line, reference.kind, reference.text
                        );
                        if ui
                            .selectable_label(false, RichText::new(label).size(10.5))
                            .on_hover_text(&reference.path)
                            .clicked()
                        {
                            chosen_reference = Some(index);
                        }
                    }
                    if impact.references.is_empty() {
                        ui.label(
                            RichText::new("No dependents - consider broader testing.")
                                .size(11.0)
                                .color(MUTED),
                        );
                    }
                });

            if !impact.modules.is_empty() {
                ui.separator();
                ui.label(
                    RichText::new(format!("Affected modules: {}", impact.modules.join(", ")))
                        .size(10.5)
                        .color(MUTED),
                );
            }
            if !impact.tests.is_empty() {
                ui.separator();
                ui.label(RichText::new("Probable tests").size(11.0).strong());
                let affected: Vec<String> = impact
                    .references
                    .iter()
                    .map(|reference| reference.path.clone())
                    .collect();
                for (index, path) in impact.tests.iter().enumerate() {
                    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
                    let reason = test_impact_reason(path, &impact.symbol, &affected);
                    if ui
                        .selectable_label(
                            false,
                            RichText::new(format!("{file}  ({reason})")).size(10.5),
                        )
                        .on_hover_text(path)
                        .clicked()
                    {
                        chosen_test = Some(index);
                    }
                }
            }
        });

    if let Some(index) = chosen_reference {
        studio.open_impact_reference(index);
    } else if let Some(index) = chosen_test {
        studio.open_impact_test(index);
    } else if !open {
        studio.impact_open = false;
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
                ui.label(RichText::new("With").size(11.0).color(MUTED));
                ui.add_sized(
                    [(ui.available_width() - 200.0).max(120.0), 20.0],
                    egui::TextEdit::singleline(&mut studio.find_in_files.replace_with)
                        .id(ui.make_persistent_id("find-in-files-replace"))
                        .hint_text("Replacement"),
                );
                if ui
                    .button("Preview")
                    .on_hover_text("Show which lines would change")
                    .clicked()
                {
                    studio.preview_replace_in_files();
                }
                if ui.button("Replace checked").clicked() {
                    match studio.apply_checked_replace_in_files() {
                        Ok((files, count)) => {
                            studio.banner = Some(Banner::Info(format!(
                                "Replaced {count} occurrence(s) in {files} file(s)."
                            )))
                        }
                        Err(message) => studio.banner = Some(Banner::Error(message)),
                    }
                }
            });

            if !studio.find_in_files.replace_preview.is_empty() {
                ui.separator();
                let mut cursor = 0usize;
                let mut toggles: Vec<(usize, bool)> = Vec::new();
                egui::ScrollArea::vertical()
                    .max_height(140.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for preview in &studio.find_in_files.replace_preview {
                            ui.label(
                                RichText::new(format!(
                                    "{} ({})",
                                    preview.relative, preview.occurrences
                                ))
                                .size(10.5)
                                .color(BRIGHT)
                                .strong(),
                            );
                            if preview.lines.is_empty() {
                                let mut value = studio
                                    .find_in_files_checked
                                    .get(cursor)
                                    .copied()
                                    .unwrap_or(true);
                                if ui
                                    .checkbox(
                                        &mut value,
                                        RichText::new("replace whole file").size(10.0),
                                    )
                                    .changed()
                                {
                                    toggles.push((cursor, value));
                                }
                                cursor += 1;
                            } else {
                                for replace_line in &preview.lines {
                                    let mut value = studio
                                        .find_in_files_checked
                                        .get(cursor)
                                        .copied()
                                        .unwrap_or(true);
                                    ui.horizontal(|ui| {
                                        if ui.checkbox(&mut value, "").changed() {
                                            toggles.push((cursor, value));
                                        }
                                        ui.label(
                                            RichText::new(format!(
                                                "{}: {}",
                                                replace_line.line,
                                                replace_line.old.trim_end()
                                            ))
                                            .size(9.5)
                                            .color(MUTED),
                                        );
                                    });
                                    ui.label(
                                        RichText::new(format!("   → {}", replace_line.new.trim_end()))
                                            .size(9.5)
                                            .color(RUN_GREEN),
                                    );
                                    cursor += 1;
                                }
                            }
                        }
                    });
                for (index, value) in toggles {
                    if let Some(slot) = studio.find_in_files_checked.get_mut(index) {
                        *slot = value;
                    }
                }
            }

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
                    "{} in {}",
                    crate::pluralize::plural_auto(total, "match"),
                    crate::pluralize::plural_auto(studio.find_in_files.results.len(), "file")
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
                        for (name, distance) in studio.file_suggestions(&studio.goto_file_query)
                        {
                            ui.label(
                                RichText::new(format!("Did you mean {name}? ({distance})"))
                                    .size(10.5)
                                    .color(MUTED),
                            );
                        }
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
        studio.open_goto_query(&path);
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

/// Paths from an Explorer drop, normalized like the drop text they mimic.
///
/// Directories are skipped: a drop opens files in the current editor group.
/// Duplicate entries keep their first occurrence, matching
/// `dropopen::parse_drop`.
fn dropped_paths(files: &[egui::DroppedFileHandle]) -> Vec<String> {
    let raw: Vec<String> = files
        .iter()
        .map(|file| file.path())
        .filter(|path| path.is_file())
        .map(|path| path.display().to_string())
        .collect();
    crate::dropopen::parse_drop(&raw.join("\n"))
}

impl eframe::App for StudioApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.studio.poll();
        self.studio.sync_tool_windows();
        // RS-411: files dropped from Explorer open as tabs in the current
        // editor group; a drop never changes the project root.
        let dropped = dropped_paths(
            ui.ctx()
                .input(|input| input.raw.dropped_files.clone())
                .as_slice(),
        );
        if !dropped.is_empty() {
            let root = self
                .studio
                .project
                .as_ref()
                .map(|project| project.display().to_string())
                .unwrap_or_default();
            let (opened, rejected) = crate::dropopen::open_plan(&dropped, &root);
            for path in opened {
                self.studio.request_file(std::path::Path::new(&path));
            }
            if !rejected.is_empty() {
                self.studio.banner = Some(Banner::Info(format!(
                    "{} empty drop entr(ies) ignored",
                    rejected.len()
                )));
            }
        }
        // RS-017: re-apply the visuals only when the preferred theme changed,
        // so switching does not restyle every frame.
        if self.studio.theme_dirty {
            apply_theme_mode(ui.ctx(), self.studio.editor_light_theme);
            self.studio.theme_dirty = false;
        }
        if self.studio.motion_dirty {
            apply_motion(ui.ctx(), &self.studio.motion);
            self.studio.motion_dirty = false;
        }
        if self.studio.is_running() || self.studio.sync.is_running() {
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }
        draw(ui, &mut self.studio);
    }
}

/// Nine-patch regions (RS-521): markers, the ASCII patch map and whether an
/// enlarged fixture keeps the content box.
fn ninepatch_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.ninepatch_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Nine-patch regions")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(460.0)
        .show(ui.ctx(), |ui| {
            ui.label("Original: WxH then black border pixels, e.g. 9x9 2,0 3,0 0,3");
            ui.text_edit_singleline(&mut studio.ninepatch_border);
            ui.label("Enlarged fixture (same format)");
            ui.text_edit_singleline(&mut studio.ninepatch_enlarged);
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(studio.ninepatch_report()).monospace());
                });
        });
    if !open {
        studio.ninepatch_open = false;
    }
}

/// Commit signature verification (RS-685): trusted, unknown signer, unsigned.
fn sigverify_window(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.sigverify_open {
        return;
    }
    let commits = studio.sigverify_commits.clone();
    let trusted = studio.sigverify_trusted.clone();
    let mut open = true;
    egui::Window::new("Commit Signatures")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            if let Some(note) = studio.sigverify_note.clone() {
                ui.label(RichText::new(note).size(10.5).color(MUTED));
            }
            ui.label(
                RichText::new(format!("{} trusted signer(s)", trusted.len()))
                    .size(10.0)
                    .color(MUTED),
            );
            egui::ScrollArea::vertical()
                .id_salt("sigverify-rows")
                .max_height(320.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if commits.is_empty() {
                        ui.label(
                            RichText::new("No signed log loaded (is this a git repository?)")
                                .size(11.0)
                                .color(MUTED),
                        );
                    }
                    for commit in &commits {
                        let class = crate::sigverify::classify(commit, &trusted);
                        let color = match class {
                            "trusted" => RUN_GREEN,
                            "unknown signer" => WARNING,
                            _ => MUTED,
                        };
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&commit.hash)
                                    .monospace()
                                    .size(10.5)
                                    .color(TEXT),
                            );
                            ui.label(RichText::new(class).size(10.0).color(color));
                            ui.label(
                                RichText::new(commit.signer.as_deref().unwrap_or("-"))
                                    .size(10.0)
                                    .color(MUTED),
                            );
                        });
                    }
                });
        });
    if !open {
        studio.sigverify_open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_font_is_independent_of_workbench_zoom() {
        for zoom in [0.5f32, 1.0, 1.25, 1.5, 2.0] {
            let points = editor_font_points(13.0, zoom);
            // Points times zoom is the pixel size: it must not change.
            assert!((points * zoom - 13.0).abs() < 1e-4, "zoom {zoom}");
        }
        assert_eq!(editor_font_points(13.0, 1.0), 13.0);
        // A degenerate zoom never divides by zero.
        assert_eq!(editor_font_points(13.0, 0.0), 13.0);
    }

    #[test]
    fn build_output_selection_toggles_rows() {
        let mut selection = BTreeSet::new();
        toggle_row(&mut selection, 2);
        toggle_row(&mut selection, 0);
        toggle_row(&mut selection, 2);
        assert_eq!(selection.iter().copied().collect::<Vec<_>>(), vec![0]);
    }

    #[test]
    fn copy_selected_rows_keeps_paths_for_the_checked_subset() {
        let rows = vec![
            "BUILD FAILED".to_string(),
            "e: file:///C:/A.kt:1:1: error: bad".to_string(),
            "w: /h/B.kt:2: warning: unused".to_string(),
        ];
        let refs: Vec<&String> = rows.iter().collect();
        // A checked diagnostic wins over checked plain rows, and keeps its path.
        let selection: BTreeSet<usize> = [2, 0].into_iter().collect();
        assert_eq!(
            copy_selected_rows(&refs, &selection),
            "/h/B.kt:2:1: warning: unused"
        );
        // Nothing diagnostic checked: plain rows are copied verbatim.
        let plain: BTreeSet<usize> = [0].into_iter().collect();
        assert_eq!(copy_selected_rows(&refs, &plain), "BUILD FAILED");
        assert_eq!(copy_selected_rows(&refs, &BTreeSet::new()), "");
    }

    #[test]
    fn argb_text_keeps_an_existing_alpha_channel() {
        let rgb = crate::colorconv::Rgb {
            r: 0x58,
            g: 0x9D,
            b: 0xF6,
        };
        assert_eq!(argb_text("", rgb), "#589DF6");
        assert_eq!(argb_text("#FF123456", rgb), "#FF589DF6");
        assert_eq!(argb_text("0x80123456", rgb), "0x80589DF6");
        // Six digits have no alpha to preserve; embedded text is not a color.
        assert_eq!(argb_text("#123456", rgb), "#589DF6");
        assert_eq!(argb_text("color = #80123456", rgb), "#589DF6");
    }

    #[test]
    fn theme_values_follow_the_parent_chain_nearest_first() {
        let themes = vec![
            crate::previewtheme::Theme {
                name: "App".to_string(),
                parent: Some("Base".to_string()),
                items: vec![
                    ("colorPrimary".to_string(), "#111111".to_string()),
                    ("textColor".to_string(), "#222222".to_string()),
                ],
            },
            crate::previewtheme::Theme {
                name: "Base".to_string(),
                parent: None,
                items: vec![
                    ("colorPrimary".to_string(), "#000000".to_string()),
                    ("colorAccent".to_string(), "#333333".to_string()),
                ],
            },
        ];
        assert_eq!(
            theme_values(&themes, "App"),
            vec![
                ("colorPrimary".to_string(), "#111111".to_string()),
                ("textColor".to_string(), "#222222".to_string()),
                ("colorAccent".to_string(), "#333333".to_string()),
            ]
        );
        assert!(theme_values(&themes, "").is_empty());
    }

    #[test]
    fn string_references_are_deduped_in_order() {
        let text = "<TextView android:text=\"@string/title\" \
                    android:hint=\"@string/hint\" \
                    tools:text=\"@string/title\" />";
        assert_eq!(
            string_references(text),
            vec!["@string/title".to_string(), "@string/hint".to_string()]
        );
        assert!(string_references("@string/ ").is_empty());
    }

    #[test]
    fn system_ui_layout_scales_bars_and_content() {
        let params = vec![("showSystemUi".to_string(), "true".to_string())];

        // Portrait, plain dp preview: status on top, navigation at the bottom.
        let (bars, content) = system_ui_layout((1080, 2400), &params, "portrait", 1.0);
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[0].0, crate::previewsystemui::BarKind::Status);
        assert_eq!(bars[0].1.min, egui::pos2(0.0, 0.0));
        assert_eq!(bars[0].1.size(), egui::vec2(1080.0, 24.0));
        assert_eq!(bars[1].0, crate::previewsystemui::BarKind::Navigation);
        assert_eq!(bars[1].1.min, egui::pos2(0.0, 2400.0 - 48.0));
        assert_eq!(content.min, egui::pos2(0.0, 24.0));
        assert_eq!(content.size(), egui::vec2(1080.0, 2400.0 - 24.0 - 48.0));

        // A pixel preview (dpi/160) scales every dp value.
        let (bars, content) = system_ui_layout((1080, 2400), &params, "portrait", 2.0);
        assert_eq!(bars[1].1.min, egui::pos2(0.0, (2400.0 - 48.0) * 2.0));
        assert_eq!(content.min, egui::pos2(0.0, 48.0));

        // No request: no bars, content keeps the whole screen.
        let (bars, content) = system_ui_layout((1080, 2400), &[], "portrait", 1.0);
        assert!(bars.is_empty());
        assert_eq!(content.min, egui::pos2(0.0, 0.0));
        assert_eq!(content.size(), egui::vec2(1080.0, 2400.0));
    }

    #[test]
    fn logcat_compound_query_keeps_the_right_rows() {
        let lines: Vec<String> = vec![
            "12-06 10:00:00.000  1  1 I Foo: hello world".to_string(),
            "12-06 10:00:01.000  2  2 W Foo: careful text".to_string(),
            "12-06 10:00:02.000  3  3 E Bar: boom text".to_string(),
            "12-06 10:00:03.000  4  4 I Foo: quiet".to_string(),
            "--------- beginning of main".to_string(),
        ];
        let processes = crate::logcatfilter::ProcessTable::new();

        // Tag, minimum severity and message text all have to hold.
        let query = crate::logcatfilter::Query::parse("tag:Foo level:W text");
        assert_eq!(
            logcat_kept_lines(lines.iter(), &query, &processes),
            vec![&lines[1]]
        );

        // No conditions: every line, including adb's separator.
        let all = crate::logcatfilter::Query::parse("");
        assert_eq!(logcat_kept_lines(lines.iter(), &all, &processes).len(), 5);

        // Process filters need ps data; the empty table matches nothing.
        let proc_query = crate::logcatfilter::Query::parse("proc:foo");
        assert!(logcat_kept_lines(lines.iter(), &proc_query, &processes).is_empty());
        let mut table = crate::logcatfilter::ProcessTable::new();
        table.add(crate::logcatfilter::ProcessInfo {
            pid: 1,
            name: "foo".to_string(),
            package: Some("com.example.foo".to_string()),
        });
        assert_eq!(
            logcat_kept_lines(lines.iter(), &proc_query, &table),
            vec![&lines[0]]
        );
    }

    #[test]
    fn logcat_malformed_token_falls_back_to_text() {
        let lines: Vec<String> = vec![
            "12-06 10:00:00.000  1  1 I Foo: level: retry".to_string(),
            "12-06 10:00:01.000  2  2 I Foo: retry".to_string(),
        ];
        let processes = crate::logcatfilter::ProcessTable::new();
        // `level:` has no value, so the token is message text instead.
        let query = crate::logcatfilter::Query::parse("tag:Foo level:");
        assert_eq!(
            logcat_kept_lines(lines.iter(), &query, &processes),
            vec![&lines[0]]
        );
    }

    #[test]
    fn margin_sides_cover_every_side_attribute() {
        let sides = margin_sides();
        assert_eq!(
            sides,
            vec![
                "start",
                "top",
                "end",
                "bottom",
                "left",
                "right",
                "horizontal",
                "vertical",
            ]
        );
        for side in &sides {
            assert!(
                crate::layout_props::margin_attribute(side).is_some(),
                "{side} has no attribute"
            );
        }
        // The bare whole-margin attribute is not a side.
        assert!(!sides.contains(&"margin"));
    }

    #[test]
    fn ui_check_finding_label_names_element_line_and_message() {
        let issue = crate::uicheck::Issue {
            severity: "warning".to_string(),
            rule: "small-text".to_string(),
            message: "fontSize 10.sp is 10sp at font scale 1".to_string(),
            element: "Text".to_string(),
            line: 12,
        };
        assert_eq!(
            finding_label(&issue),
            "Text:12  fontSize 10.sp is 10sp at font scale 1"
        );
    }

    #[test]
    fn ui_check_compose_preview_helpers_read_params_and_resources() {
        let params = vec![("fontScale".to_string(), "1.5".to_string())];
        let config = compose_preview_config(&params, 411, 891);
        assert_eq!(config.width_dp, 411);
        assert_eq!(config.height_dp, 891);
        assert_eq!(config.font_scale, 1.5);
        // No parameter: the default scale.
        assert_eq!(compose_preview_config(&[], 360, 640).font_scale, 1.0);

        assert_eq!(
            compose_resource_pairs(&[
                "greeting=Day".to_string(),
                "broken".to_string(),
                "empty=".to_string(),
            ]),
            vec![
                ("greeting".to_string(), "Day".to_string()),
                ("empty".to_string(), String::new()),
            ]
        );
        assert!(compose_resource_pairs(&[]).is_empty());
    }

    #[test]
    fn recomposition_row_columns_show_counts_ratio_and_badge() {
        let row = |recompositions, skips| crate::recomposition::TreeRow {
            node: crate::recomposition::TreeNode {
                name: "MainScreen".to_string(),
                depth: 0,
            },
            counters: Some(crate::recomposition::Recomposition {
                name: "MainScreen".to_string(),
                recompositions,
                skips,
            }),
        };
        let half = row(2, 2);
        assert_eq!(half.label(), "MainScreen (2 recomposed, 2 skipped)");
        assert_eq!(skip_ratio_text(&half), "50%");
        assert_eq!(skip_badge(&half), Some("skipped"));

        let clean = row(3, 0);
        assert_eq!(skip_ratio_text(&clean), "0%");
        assert_eq!(skip_badge(&clean), None);

        // A node the log never mentioned has no observations to report.
        let unseen = crate::recomposition::TreeRow {
            node: crate::recomposition::TreeNode {
                name: "Unseen".to_string(),
                depth: 1,
            },
            counters: None,
        };
        assert_eq!(skip_ratio_text(&unseen), "-");
        assert_eq!(skip_badge(&unseen), None);
    }

    #[test]
    fn remote_session_text_names_state_and_reserved_devices() {
        assert_eq!(
            remote_session_text(false, 0),
            "Not signed in · 0 device(s) reserved"
        );
        assert_eq!(
            remote_session_text(true, 2),
            "Signed in · 2 device(s) reserved"
        );
    }

    #[test]
    fn snapshot_result_color_and_target_readiness() {
        assert_eq!(snapshot_result_color(true), RUN_GREEN);
        assert_eq!(snapshot_result_color(false), ERROR);

        assert!(!snapshot_target_ready(None, &[]));
        assert!(!snapshot_target_ready(Some("R5CT1234"), &[]));
        // Emulator serials are recognized without a device list.
        assert!(snapshot_target_ready(Some("emulator-5554"), &[]));

        let physical = crate::devices::DeviceInfo {
            serial: "R5CT1234".to_string(),
            kind: crate::devices::DeviceKind::Physical,
            state: crate::devices::DeviceState::Online,
            model: "Pixel".to_string(),
            android_version: "14".to_string(),
            api_level: Some(34),
            avd: None,
        };
        assert!(!snapshot_target_ready(
            Some("R5CT1234"),
            std::slice::from_ref(&physical)
        ));
        let emulator = crate::devices::DeviceInfo {
            kind: crate::devices::DeviceKind::Emulator,
            ..physical
        };
        assert!(snapshot_target_ready(
            Some("R5CT1234"),
            std::slice::from_ref(&emulator)
        ));
    }

    #[test]
    fn banner_line_keeps_text_and_severity() {
        assert_eq!(
            banner_line(&Banner::Info("guest confirmed".to_string())),
            Some(("guest confirmed".to_string(), RUN_GREEN))
        );
        assert_eq!(
            banner_line(&Banner::Error("not shown".to_string())),
            Some(("not shown".to_string(), ERROR))
        );
    }

    #[test]
    fn wipe_outcome_text_reports_removed_and_verification() {
        assert_eq!(
            wipe_outcome_text(&crate::avdwipe::WipeOutcome {
                removed: 3,
                verified: true
            }),
            "3 file(s) removed, verified"
        );
        assert_eq!(
            wipe_outcome_text(&crate::avdwipe::WipeOutcome {
                removed: 1,
                verified: false
            }),
            "1 file(s) removed, leftovers remain"
        );
    }

    #[test]
    fn recording_actions_follow_the_phase() {
        use crate::sessionrecord::Phase;
        assert_eq!(recording_actions(Phase::Idle), (true, false, false));
        assert_eq!(recording_actions(Phase::Recording), (true, false, false));
        assert_eq!(recording_actions(Phase::Stopped), (true, false, false));
        assert_eq!(recording_actions(Phase::Pulled), (false, true, false));
        assert_eq!(recording_actions(Phase::Saved), (false, false, true));
    }

    #[test]
    fn battery_outcome_text_prefers_the_error() {
        let snapshot = crate::batterycontrol::Snapshot {
            battery: crate::batterycontrol::Battery {
                level: 42,
                ac_powered: false,
                status: "Discharging".to_string(),
            },
            charging: false,
        };
        assert_eq!(
            battery_outcome_text(Some(&snapshot), None),
            Some(("Restored to original 42%".to_string(), true))
        );
        assert_eq!(
            battery_outcome_text(Some(&snapshot), Some("command failed")),
            Some(("command failed".to_string(), false))
        );
        assert_eq!(battery_outcome_text(None, None), None);
    }

    #[test]
    fn avd_image_match_text_counts_the_filters() {
        let images = vec![
            crate::avd::SystemImage {
                api: "android-34".to_string(),
                variant: "google_apis".to_string(),
                abi: "x86_64".to_string(),
                path: std::path::PathBuf::from("images/android-34/x86_64"),
            },
            crate::avd::SystemImage {
                api: "android-34".to_string(),
                variant: "google_apis".to_string(),
                abi: "arm64-v8a".to_string(),
                path: std::path::PathBuf::from("images/android-34/arm64-v8a"),
            },
            crate::avd::SystemImage {
                api: "android-35".to_string(),
                variant: "google_apis".to_string(),
                abi: "x86_64".to_string(),
                path: std::path::PathBuf::from("images/android-35/x86_64"),
            },
        ];
        assert_eq!(avd_image_match_text(&images, "", ""), "3 matching image(s)");
        assert_eq!(avd_image_match_text(&images, "34", ""), "2 matching image(s)");
        assert_eq!(
            avd_image_match_text(&images, "android-34", "arm64-v8a"),
            "1 matching image(s)"
        );
        assert_eq!(avd_image_match_text(&images, "36", ""), "0 matching image(s)");
    }

    #[test]
    fn multi_outcome_text_names_device_status_and_detail() {
        let outcome = crate::multidevice::Outcome {
            serial: "emulator-5554".to_string(),
            status: "failed".to_string(),
            detail: "install failed".to_string(),
        };
        assert_eq!(
            multi_outcome_text(&outcome),
            "emulator-5554  failed  install failed"
        );
    }

    #[test]
    fn launch_plan_text_names_the_component() {
        assert_eq!(launch_plan_text(None), None);
        let plan = crate::launchactivity::LaunchPlan {
            declared: ".MainActivity".to_string(),
            component: "com.example/.MainActivity".to_string(),
            args: vec!["shell".to_string(), "am".to_string(), "start".to_string()],
        };
        assert_eq!(
            launch_plan_text(Some(&plan)),
            Some("com.example/.MainActivity  [adb shell am start]".to_string())
        );
    }

    #[test]
    fn deep_link_result_text_maps_the_check() {
        use crate::deeplink::DeliveryCheck;
        let delivery = crate::deeplink::Delivery {
            uri: "demo://app/item".to_string(),
            command: "adb shell am start -a android.intent.action.VIEW".to_string(),
            activity: Some("com.example/.ItemActivity".to_string()),
            explicit: false,
        };
        assert_eq!(
            deep_link_result_text(Some(&delivery), Some(&DeliveryCheck::Handled)),
            Some(("demo://app/item  handled".to_string(), true))
        );
        assert_eq!(
            deep_link_result_text(
                Some(&delivery),
                Some(&DeliveryCheck::OtherActivity("com.example/.Other".to_string()))
            ),
            Some((
                "demo://app/item  opened com.example/.Other instead".to_string(),
                false
            ))
        );
        assert_eq!(
            deep_link_result_text(Some(&delivery), Some(&DeliveryCheck::Unknown)),
            Some(("demo://app/item  unverified".to_string(), false))
        );
        assert_eq!(deep_link_result_text(None, None), None);
    }

    #[test]
    fn deploy_only_text_names_package_and_artifact() {
        let deployed = crate::deployonly::Deployed {
            package: "com.example".to_string(),
            artifact: "Success".to_string(),
        };
        assert_eq!(
            deploy_only_text(&deployed),
            "Installed com.example (Success)"
        );
    }

    #[test]
    fn apk_component_line_shows_apk_and_raw_sizes() {
        let group = crate::apkentries::ComponentSize {
            component: "dex".to_string(),
            entries: 2,
            compressed: 600,
            uncompressed: 1000,
        };
        let line = component_line(&group, 2000);
        assert!(line.starts_with("dex "), "{line}");
        assert!(line.contains("600 B in APK"), "{line}");
        assert!(line.contains("1000 B raw"), "{line}");
        assert!(line.contains("50.0%"), "{line}");
    }

    #[test]
    fn apk_size_columns_feed_the_analyzer_summary() {
        let entries = vec![
            crate::apkentries::ApkEntry {
                name: "classes.dex".to_string(),
                compressed: 40,
                uncompressed: 100,
            },
            crate::apkentries::ApkEntry {
                name: "assets/logo.png".to_string(),
                compressed: 50,
                uncompressed: 50,
            },
        ];
        let rows = apk_size_columns(&entries);
        assert_eq!(rows.len(), 2);
        let summary = crate::sizecolumns::summary(&rows);
        assert!(summary.contains("2 entr(ies)"), "{summary}");
        assert!(summary.contains("150 B raw"), "{summary}");
        assert!(summary.contains("90 B in the APK"), "{summary}");
        // Largest saving first, and a stored entry explains itself.
        let sorted = crate::sizecolumns::sort_by_savings(&rows);
        assert_eq!(sorted[0].path, "classes.dex");
        assert!(
            crate::sizecolumns::explain(sorted[1]).contains("stored"),
            "{}",
            crate::sizecolumns::explain(sorted[1])
        );
    }

    #[test]
    fn test_report_helpers_name_and_summarize() {
        assert_eq!(
            report_name(std::path::Path::new(
                "app/build/test-results/TEST-Com.example.xml"
            )),
            "TEST-Com.example.xml"
        );
        let run = crate::testreport::ReopenedRun {
            suites: Vec::new(),
            passed: 3,
            failed: 2,
            skipped: 1,
            failures: vec!["A.adds".to_string(), "B.removes".to_string()],
        };
        assert_eq!(
            reopened_summary(&run),
            "Reopened: 3 passed, 2 failed, 1 skipped - 2 failure(s): A.adds, B.removes"
        );
        let clean = crate::testreport::ReopenedRun {
            suites: Vec::new(),
            passed: 1,
            failed: 0,
            skipped: 0,
            failures: Vec::new(),
        };
        assert_eq!(
            reopened_summary(&clean),
            "Reopened: 1 passed, 0 failed, 0 skipped"
        );
        assert_eq!(
            case_marker(crate::testreport::TestStatus::Failed).0,
            "FAIL"
        );
    }

    #[test]
    fn git_history_parse_builds_commit_entries() {
        let text = concat!(
            "commit aaaa (HEAD -> main, origin/main)\n",
            "Author: Ada <ada@example.com>\n",
            "Date:   Thu Dec 18 10:00:00 2025 +0530\n",
            "\n",
            "    Add widget\n",
            "\n",
            "M\tsrc/A.kt\n",
            "A\tsrc/B.kt\n",
            "\n",
            "commit bbbb\n",
            "Author: Bob <bob@example.com>\n",
            "Date:   Wed Dec 17 09:00:00 2025 +0530\n",
            "\n",
            "    Fix widget\n",
            "\n",
            "R100\told/C.kt\tnew/C.kt\n",
        );
        let entries = parse_commit_entries(text);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].commit.hash, "aaaa");
        assert_eq!(entries[0].commit.short, "aaaa");
        assert_eq!(entries[0].commit.author, "Ada");
        assert_eq!(entries[0].commit.message, "Add widget");
        assert_eq!(entries[0].refs, vec!["main", "origin/main"]);
        assert_eq!(entries[0].files.len(), 2);
        assert_eq!(entries[0].files[0].path, "src/A.kt");
        assert_eq!(entries[1].commit.author, "Bob");
        assert_eq!(entries[1].files[0].path, "new/C.kt");
        assert!(parse_commit_entries("").is_empty());
    }

    #[test]
    fn markdown_link_text_marks_external_targets() {
        let link = crate::markdown::Link {
            label: "docs".to_string(),
            target: "guide.md".to_string(),
        };
        let local = crate::markdown::local_path("C:/proj/README.md", &link.target);
        assert_eq!(local.as_deref(), Some("C:/proj/guide.md"));
        assert_eq!(
            markdown_link_text(&link, local.as_deref()),
            "docs -> C:/proj/guide.md"
        );
        let external = crate::markdown::Link {
            label: "site".to_string(),
            target: "https://example.com".to_string(),
        };
        assert_eq!(
            markdown_link_text(&external, None),
            "site -> https://example.com (external)"
        );
    }

    #[test]
    fn qualified_symbol_joins_package_container_and_caret_word() {
        let source = "package com.example.app\n\nclass MainActivity {\n    fun onCreate() {}\n}\n";
        let caret = source.find("onCreate").unwrap();
        assert_eq!(
            qualified_symbol_at(source, caret),
            "com.example.app.MainActivity.onCreate"
        );

        // Outside a class only the package and the word remain.
        let top = "package com.example\n\nfun topLevel() {}\n";
        let caret = top.find("topLevel").unwrap();
        assert_eq!(qualified_symbol_at(top, caret), "com.example.topLevel");
    }

    #[test]
    fn density_line_describes_or_names_the_bad_field() {
        assert_eq!(density_line("24dp", "xhdpi").unwrap(), "24dp at xhdpi = 48px");
        assert_eq!(
            density_line("16dp", "420").unwrap(),
            "16dp at xxhdpi = 42px"
        );
        assert_eq!(
            density_line("wide", "420").unwrap_err(),
            "Unknown dimension \"wide\""
        );
        assert_eq!(
            density_line("16dp", "nope").unwrap_err(),
            "Unknown density \"nope\""
        );
    }

    #[test]
    fn mirror_input_helpers_map_pointer_and_keys() {
        use crate::studio::MirrorPointerPhase;
        assert_eq!(
            mirror_phase(true, true, false),
            Some(MirrorPointerPhase::Down)
        );
        assert_eq!(
            mirror_phase(false, true, false),
            Some(MirrorPointerPhase::Move)
        );
        assert_eq!(mirror_phase(false, false, true), Some(MirrorPointerPhase::Up));
        assert_eq!(mirror_phase(false, false, false), None);

        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(100.0, 200.0));
        assert_eq!(
            mirror_input_position(rect, egui::pos2(30.0, 40.0)),
            (20.0, 20.0)
        );
        assert_eq!(
            mirror_input_position(rect, egui::pos2(0.0, 0.0)),
            (0.0, 0.0)
        );
        assert_eq!(
            mirror_input_position(rect, egui::pos2(500.0, 500.0)),
            (100.0, 200.0)
        );

        assert_eq!(mirror_key_name(egui::Key::Escape), Some("BACK"));
        assert_eq!(mirror_key_name(egui::Key::Backspace), Some("DEL"));
        assert_eq!(mirror_key_name(egui::Key::A), None);
    }

    #[test]
    fn logcat_rows_keep_source_links() {
        let rows: Vec<crate::adb::LogRow> = vec![
            "12-06 10:00:00.000  1  1 I Tag: no source".to_string(),
            "12-06 10:00:01.000  2  2 E Tag: at com.example.Main.run(Main.kt:42)"
                .to_string(),
        ]
        .into_iter()
        .map(crate::adb::LogRow::parse)
        .collect();
        assert!(!rows[0].navigable());
        let source = rows[1].source.as_ref().expect("source link");
        assert_eq!(source.file, "Main.kt");
        assert_eq!(source.line, 42);
        assert_eq!(
            crate::adb::next_source(&rows, 0).map(|(index, _)| index),
            Some(1)
        );
        assert!(crate::adb::previous_source(&rows, 0).is_none());
    }

    #[test]
    fn zoom_percent_reads_the_workbench_scale() {
        assert_eq!(zoom_percent(1.0), "100%");
        assert_eq!(zoom_percent(1.25), "125%");
        assert_eq!(zoom_percent(0.5), "50%");
    }

    #[test]
    fn avd_list_text_lists_names_or_none() {
        assert_eq!(avd_list_text(&[]), "AVDs: none");
        assert_eq!(
            avd_list_text(&["Pixel_10a".to_string(), "Tablet".to_string()]),
            "AVDs: Pixel_10a, Tablet"
        );
    }

    #[test]
    fn rotation_line_reports_confirmed_or_failed() {
        assert_eq!(
            rotation_line("Portrait", None),
            ("Verified rotation: Portrait".to_string(), true)
        );
        assert_eq!(
            rotation_line("Portrait", Some("the sensor owns rotation")),
            ("the sensor owns rotation".to_string(), false)
        );
    }

    #[test]
    fn split_install_text_counts_the_selection() {
        assert_eq!(split_install_text(0), "No splits selected");
        assert_eq!(split_install_text(3), "Install 3 split(s)");
    }

    #[test]
    fn coverage_color_marks_covered_and_missed_lines() {
        assert_eq!(coverage_color("+"), Some(RUN_GREEN));
        assert_eq!(coverage_color("-"), Some(ERROR));
        assert_eq!(coverage_color(" "), None);
    }

    #[test]
    fn usage_ranges_mark_every_occurrence_of_the_caret_symbol() {
        let text = "fun main() {\n    val count = 1\n    println(count)\n    count += 1\n}\n";
        let caret = text.find("count = 1").unwrap();
        let ranges = usage_ranges(text, caret);
        assert_eq!(ranges.len(), 3, "{ranges:?}");
        let chars: Vec<char> = text.chars().collect();
        for (start, end) in ranges {
            assert_eq!(
                chars[start..end].iter().collect::<String>(),
                "count",
                "range {start}..{end} is not the symbol"
            );
        }
    }

    #[test]
    fn status_readiness_chips_name_each_subsystem() {
        use crate::studio::SyncState;

        assert_eq!(
            sync_readiness(&SyncState::Never),
            ("Sync: not run".to_string(), MUTED)
        );
        assert_eq!(
            sync_readiness(&SyncState::Running {
                started: std::time::Instant::now()
            })
            .0,
            "Sync: running"
        );
        assert_eq!(
            sync_readiness(&SyncState::Failed {
                message: "boom".to_string()
            })
            .0,
            "Sync: failed"
        );
        assert_eq!(
            sync_readiness(&SyncState::Canceled {
                reason: "user".to_string()
            }),
            ("Sync: canceled".to_string(), WARNING)
        );
        assert_eq!(
            sync_readiness(&SyncState::Ready {
                model: crate::sync::ProjectModel {
                    gradle: "9.5".to_string(),
                    agp: None,
                    variants: Vec::new(),
                    library_modules: Vec::new(),
                },
                at: std::time::SystemTime::now(),
                elapsed: std::time::Duration::from_secs(1),
            }),
            ("Sync: ready".to_string(), RUN_GREEN)
        );

        assert_eq!(
            index_readiness(false, 10),
            ("Index: stale".to_string(), WARNING)
        );
        assert_eq!(index_readiness(true, 0), ("Index: empty".to_string(), MUTED));
        assert_eq!(index_readiness(true, 7).0, "Index: 7 symbol(s)");

        assert_eq!(
            provider_readiness(false, None),
            ("Provider: off".to_string(), MUTED)
        );
        assert_eq!(
            provider_readiness(false, Some("boom")),
            ("Provider: boom".to_string(), ERROR)
        );
        assert_eq!(
            provider_readiness(true, Some("Kotlin LSP: diagnostics")).0,
            "Provider: Kotlin LSP: diagnostics"
        );

        assert_eq!(
            device_readiness(false, 0, None, false, None),
            ("Device: unknown".to_string(), MUTED)
        );
        assert_eq!(
            device_readiness(true, 0, None, false, None),
            ("Device: none".to_string(), WARNING)
        );
        assert_eq!(
            device_readiness(true, 2, None, false, None).0,
            "Device: 2 available"
        );
        assert_eq!(
            device_readiness(true, 2, Some("emulator-5554"), true, None),
            ("Device: emulator-5554".to_string(), RUN_GREEN)
        );
        // A selected serial that vanished from the device list is stale.
        assert_eq!(
            device_readiness(true, 2, Some("gone"), false, None),
            ("Device: gone (stale)".to_string(), WARNING)
        );
        assert_eq!(
            device_readiness(true, 2, Some("gone"), false, Some("adb missing")).0,
            "Device: adb missing"
        );
    }

    #[test]
    fn git_untracked_diff_lines_are_all_insertions() {
        let lines = untracked_diff_lines("one\ntwo\n");
        assert_eq!(lines.len(), 2);
        assert!(
            lines
                .iter()
                .all(|line| line.kind == crate::diff::DiffKind::Insert)
        );
        assert_eq!(lines[1].text, "two");
        assert_eq!(lines[1].right_line, Some(2));
        assert!(untracked_diff_lines("").is_empty());
    }

    #[test]
    fn reveal_ancestors_unfolds_only_the_files_chain() {
        let mut collapsed = std::collections::HashSet::from([
            PathBuf::from("C:/project/app"),
            PathBuf::from("C:/project/app/src"),
            PathBuf::from("C:/project/other"),
        ]);
        reveal_ancestors(
            &mut collapsed,
            std::path::Path::new("C:/project/app/src/Main.kt"),
        );
        assert_eq!(
            collapsed,
            std::collections::HashSet::from([PathBuf::from("C:/project/other")])
        );
    }

    #[test]
    fn project_relative_path_prefers_the_short_form() {
        let project = std::path::Path::new("C:/project");
        assert_eq!(
            project_relative_path(
                Some(project),
                std::path::Path::new("C:/project/app/src/Main.kt")
            ),
            "app/src/Main.kt"
        );
        assert_eq!(
            project_relative_path(Some(project), std::path::Path::new("D:/elsewhere/X.kt")),
            "D:/elsewhere/X.kt"
        );
        assert_eq!(
            project_relative_path(None, std::path::Path::new("C:/project/A.kt")),
            "C:/project/A.kt"
        );
    }

    #[test]
    fn speed_search_matches_names_case_insensitively() {
        assert!(speed_search_matches("MainActivity.kt", ""));
        assert!(speed_search_matches("MainActivity.kt", "activity"));
        assert!(speed_search_matches("MainActivity.kt", " MA "));
        assert!(!speed_search_matches("MainActivity.kt", "settings"));
    }

    #[test]
    fn terminal_command_names_a_shell() {
        let (program, args) = terminal_command();
        assert!(!program.is_empty());
        if cfg!(windows) {
            assert_eq!(program, "cmd.exe");
            assert_eq!(args, vec!["/Q".to_string()]);
        }
    }

    #[test]
    fn settings_search_matches_option_wording() {
        assert!(settings_match("", "Font size"));
        assert!(settings_match("FONT", "Font size"));
        assert!(settings_match("zoom", "Interface zoom"));
        assert!(!settings_match("keymap", "Font size"));
    }

    #[test]
    fn actions_for_chord_lists_every_binding() {
        let bindings = vec![
            crate::keymap::Binding {
                action: "save".to_string(),
                chord: crate::keymap::parse_chord("Ctrl+S").unwrap(),
            },
            crate::keymap::Binding {
                action: "saveAll".to_string(),
                chord: crate::keymap::parse_chord("Ctrl+S").unwrap(),
            },
            crate::keymap::Binding {
                action: "find".to_string(),
                chord: crate::keymap::parse_chord("Ctrl+F").unwrap(),
            },
        ];
        assert_eq!(
            actions_for_chord(&bindings, "ctrl+s"),
            vec!["save", "saveAll"]
        );
        assert_eq!(actions_for_chord(&bindings, "Ctrl+F"), vec!["find"]);
        assert!(actions_for_chord(&bindings, "Alt+X").is_empty());
        assert!(actions_for_chord(&bindings, "not a chord").is_empty());
    }

    #[test]
    fn portable_import_text_lists_the_transferred_settings() {
        assert_eq!(portable_import_text(&[]), "Imported no settings.");
        assert_eq!(
            portable_import_text(&["editor.font_size".to_string(), "keymap.save".to_string()]),
            "Imported 2 setting(s): editor.font_size, keymap.save"
        );
    }

    #[test]
    fn commit_row_text_names_hash_author_and_message() {
        assert_eq!(
            commit_row_text("abc1234", "Ada", "Add widget"),
            "abc1234 Ada - Add widget"
        );
    }

    #[test]
    fn revision_diff_lines_keep_patch_kinds() {
        let patch = concat!(
            "diff --git a/A.kt b/A.kt\n",
            "index 1111111..2222222 100644\n",
            "--- a/A.kt\n",
            "+++ b/A.kt\n",
            "@@ -1,2 +1,3 @@\n",
            " val a = 1\n",
            "-val b = 2\n",
            "+val b = 3\n",
            "+val c = 4\n",
        );
        let lines = diff_lines_from_patch(patch);
        let kinds: Vec<crate::diff::DiffKind> = lines.iter().map(|line| line.kind).collect();
        assert_eq!(
            kinds,
            vec![
                crate::diff::DiffKind::Equal,
                crate::diff::DiffKind::Delete,
                crate::diff::DiffKind::Insert,
                crate::diff::DiffKind::Insert,
            ]
        );
        assert_eq!(lines[0].text, "val a = 1");
        assert_eq!(lines[2].text, "val b = 3");
        assert!(diff_lines_from_patch("").is_empty());
    }

    #[test]
    fn whitespace_helpers_mark_and_ignore_diffs() {
        assert_eq!(visible_whitespace("a b\tc"), "a·b→c");

        let line = |kind, text: &str| crate::diff::DiffLine {
            kind,
            text: text.to_string(),
            left_line: None,
            right_line: None,
        };
        let lines = vec![
            line(crate::diff::DiffKind::Equal, "fun main() {"),
            line(crate::diff::DiffKind::Delete, "    val x = 1"),
            line(crate::diff::DiffKind::Insert, "  val x = 1"),
            line(crate::diff::DiffKind::Delete, "    val y = 2"),
            line(crate::diff::DiffKind::Insert, "    val y = 3"),
            line(crate::diff::DiffKind::Equal, "}"),
        ];
        let kept = ignore_whitespace_changes(&lines);
        // Only the indentation-only change disappears.
        assert_eq!(kept.len(), 4, "{kept:?}");
        assert!(kept.iter().any(|line| line.text == "    val y = 2"));
        assert!(kept.iter().any(|line| line.text == "    val y = 3"));
        assert!(!kept.iter().any(|line| line.text == "  val x = 1"));
    }

    #[test]
    fn high_contrast_cues_name_shape_states() {
        let lines = high_contrast_cues();
        assert!(lines[0].starts_with("contrast 21.00"), "{lines:?}");
        assert!(lines.iter().any(|line| line == "selection: border 2px"));
        assert!(lines.iter().any(|line| line == "focus: focus ring 2px"));
        assert!(lines
            .iter()
            .any(|line| line.contains("error underline + icon")));
        for line in &lines[1..] {
            let cue = line.split_once(": ").map(|(_, cue)| cue).unwrap_or(line);
            assert!(crate::highcontrast::not_by_hue(cue), "{line}");
        }
    }

    #[test]
    fn compiled_files_are_hidden_but_sources_stay() {
        for name in [
            "MainActivity.kt",
            "App.java",
            "layout.xml",
            "strings.arsc",
            "README.md",
        ] {
            assert!(!is_compiled_file(name), "{name}");
        }
        for name in [
            "Main.class",
            "lib.jar",
            "classes.dex",
            "app.apk",
            "bundle.aab",
            "libx.so",
            "native.dll",
            "rs.exe",
            "unit.o",
            "static.a",
            "cache.pyc",
            "META.kotlin_module",
            "Upper.PYC",
        ] {
            assert!(is_compiled_file(name), "{name}");
        }
    }

    #[test]
    fn distraction_free_hides_and_restores_the_panels() {
        let saved = (true, false, true);
        assert_eq!(distraction_layout(false, saved), (false, false, false));
        assert_eq!(distraction_layout(true, saved), saved);
    }

    #[test]
    fn impact_ui_explains_reasons_and_low_confidence() {
        let affected = vec!["src/Main.kt".to_string()];
        assert_eq!(
            test_impact_reason("src/MainTest.kt", "add", &affected),
            "named after add"
        );
        assert_eq!(
            test_impact_reason("src/Main.kt", "add", &affected),
            "references add"
        );
        use crate::impact::Confidence;
        assert!(low_confidence_note(Confidence::Low)
            .unwrap()
            .contains("broad fallback"));
        assert_eq!(low_confidence_note(Confidence::High), None);
        assert_eq!(low_confidence_note(Confidence::Medium), None);
    }

    #[test]
    fn related_class_pairs_tests_and_subjects() {
        let files = vec![
            "C:/project/app/src/main/java/com/app/Foo.kt".to_string(),
            "C:/project/app/src/test/java/com/app/FooTest.kt".to_string(),
            "C:/project/app/src/main/java/com/app/Bar.kt".to_string(),
        ];
        assert_eq!(
            related_class(
                "C:\\project\\app\\src\\test\\java\\com\\app\\FooTest.kt",
                &files
            ),
            Some("C:/project/app/src/main/java/com/app/Foo.kt".to_string())
        );
        // And back from the subject to the test.
        assert_eq!(
            related_class("C:/project/app/src/main/java/com/app/Foo.kt", &files),
            Some("C:/project/app/src/test/java/com/app/FooTest.kt".to_string())
        );
        // A subject without a test has no target.
        assert_eq!(
            related_class("C:/project/app/src/main/java/com/app/Bar.kt", &files),
            None
        );
    }

    #[test]
    fn monitor_status_names_mode_and_summary() {
        use crate::perfmode::Mode;
        let settings = crate::perfmode::settings(Mode::Lite);
        let text = monitor_status_text(Mode::Lite, &settings);
        assert!(text.starts_with(&format!("{}: ", Mode::Lite.name())), "{text}");
        assert!(text.contains(&crate::perfmode::summary(&settings)), "{text}");
    }

    #[test]
    fn monitor_usage_text_formats_memory_and_workers() {
        let usage = crate::studio::ResourceUsage {
            ide_private_bytes: 512 * 1024 * 1024,
            ide_working_set_bytes: 1024 * 1024 * 1024,
            helper_processes: 3,
            helper_working_set_bytes: 256 * 1024 * 1024,
        };
        assert_eq!(
            monitor_usage_text(&usage, 2),
            vec![
                "IDE memory: 512 MB private / 1.0 GB working set".to_string(),
                "Helpers: 3 process(es), 256 MB".to_string(),
                "Workers: 2".to_string(),
            ]
        );
    }

    #[test]
    fn system_light_only_when_opted_in() {
        let dark = crate::systemtheme::Appearance { dark: true };
        let light = crate::systemtheme::Appearance { dark: false };
        assert_eq!(system_light(Some(dark), true), Some(false));
        assert_eq!(system_light(Some(light), true), Some(true));
        // Not opted in: the IDE keeps its own theme.
        assert_eq!(system_light(Some(dark), false), None);
        assert_eq!(system_light(None, true), None);
    }

    #[test]
    fn debug_controls_follow_the_session_state() {
        use crate::debugger::SessionState;
        let paused = debug_controls(SessionState::Paused);
        assert!(paused.step && paused.resume && !paused.pause && paused.detach);
        let running = debug_controls(SessionState::Running);
        assert!(!running.step && !running.resume && running.pause && running.detach);
        assert!(!debugger_active(SessionState::Stopped));
        assert!(debugger_active(SessionState::Paused));
    }

    #[test]
    fn debug_labels_name_frames_and_prepared_commands() {
        let frame = crate::debugger::StackFrame {
            id: 7,
            class: "com.example.Main".to_string(),
            method: "run".to_string(),
            file: Some("Main.kt".to_string()),
            line: Some(12),
        };
        assert_eq!(
            debug_frame_label(&frame, true),
            "> com.example.Main.run  Main.kt:12"
        );
        assert_eq!(
            debug_frame_label(&frame, false),
            "  com.example.Main.run  Main.kt:12"
        );
        assert_eq!(debug_send_text(None, &Ok(1)), "No command prepared");
        let command = crate::debugger::JdwpCommand {
            command_set: 1,
            command: 2,
            data: vec![0, 1],
        };
        assert_eq!(debug_send_text(Some(&command), &Ok(7)), "JDWP 1/2: request 7");
        assert_eq!(
            debug_send_text(Some(&command), &Err("No debugger attached.".to_string())),
            "JDWP 1/2 failed: No debugger attached."
        );
    }

    #[test]
    fn crash_source_picks_the_first_app_frame() {
        let text = concat!(
            "E/AndroidRuntime: FATAL EXCEPTION: main\n",
            "java.lang.IllegalStateException: boom\n",
            "\tat com.example.app.Main.run(Main.kt:42)\n",
            "\tat androidx.core.Helper.call(Helper.kt:7)\n",
        );
        let packages = vec!["com.example.app".to_string()];
        let (target, summary) = crash_source(text, &packages);
        assert_eq!(target, Some(("Main.kt".to_string(), 42)));
        assert!(summary.contains("Main.kt"), "{summary}");
        // A library-only package selection has no app frame.
        let (target, _) = crash_source(text, &["org.other".to_string()]);
        assert_eq!(target, None);
    }

    #[test]
    fn assertion_parts_reads_junit_and_plain_messages() {
        assert_eq!(
            assertion_parts("java.lang.AssertionError: expected:<2> but was:<3>\n at Foo.kt:1"),
            Some(("2".to_string(), "3".to_string()))
        );
        assert_eq!(
            assertion_parts("Expected: Hello\nActual: Hollo"),
            Some(("Hello".to_string(), "Hollo".to_string()))
        );
        assert_eq!(assertion_parts("boom"), None);
        assert_eq!(assertion_parts("Actual: x\nExpected: y"), None);
    }

    #[test]
    fn problem_navigation_catalog_orders_by_location_and_severity() {
        let problems = vec![
            (
                PathBuf::from("b/B.kt"),
                3,
                "warn".to_string(),
                crate::lsp::Severity::Warning,
            ),
            (
                PathBuf::from("a/A.kt"),
                9,
                "err".to_string(),
                crate::lsp::Severity::Error,
            ),
            (
                PathBuf::from("a/A.kt"),
                2,
                "hint".to_string(),
                crate::lsp::Severity::Hint,
            ),
        ];
        let catalog = problems_for_navigation(&problems);
        let order: Vec<(&str, usize)> = catalog
            .iter()
            .map(|problem| (problem.path.as_str(), problem.line))
            .collect();
        assert_eq!(order, vec![("a/A.kt", 2), ("a/A.kt", 9), ("b/B.kt", 3)]);
        let first = crate::problemnext::next(&catalog, None, "info").unwrap();
        assert_eq!((first.path.as_str(), first.line), ("a/A.kt", 9));
        let wrapped =
            crate::problemnext::next(&catalog, Some(("b/B.kt", 3)), "info").unwrap();
        assert_eq!((wrapped.path.as_str(), wrapped.line), ("a/A.kt", 9));
    }

    #[test]
    fn hidden_passing_cases_disappear_from_the_visible_set() {
        let cases = vec![("A.ok".to_string(), true), ("B.bad".to_string(), false)];
        let visible: Vec<&str> = crate::hidepassing::visible(&cases, true)
            .into_iter()
            .map(|(identity, _)| identity.as_str())
            .collect();
        assert_eq!(visible, vec!["B.bad"]);
        assert!(!crate::hidepassing::toggle(true));
    }

    #[test]
    fn rerun_failed_text_counts_the_failures() {
        assert_eq!(rerun_failed_text(0), "No failed tests");
        assert_eq!(rerun_failed_text(2), "Rerun failed (2)");
    }

    #[test]
    fn failed_tests_keeps_only_failures() {
        let suite = crate::testreport::TestSuite {
            name: "Suite".to_string(),
            cases: vec![
                crate::testreport::TestCase {
                    class: "com.example.FooTest".to_string(),
                    name: "ok".to_string(),
                    status: crate::testreport::TestStatus::Passed,
                    duration_ms: 1,
                    failure: None,
                    output: String::new(),
                },
                crate::testreport::TestCase {
                    class: "com.example.FooTest".to_string(),
                    name: "bad".to_string(),
                    status: crate::testreport::TestStatus::Failed,
                    duration_ms: 1,
                    failure: Some("boom".to_string()),
                    output: String::new(),
                },
            ],
            timestamp: None,
        };
        let failed = failed_tests(&[suite]);
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].class, "com.example.FooTest");
        assert_eq!(failed[0].method, "bad");
    }

    #[test]
    fn gutter_run_rows_mark_test_functions() {
        let source = "class MainTest {\n    @Test\n    fun testAdds() {\n    }\n}\n";
        let rows = gutter_run_rows(source);
        assert!(rows.iter().any(|(_, icon)| *icon == "T"), "{rows:?}");
        assert!(gutter_run_rows("fun helper() {}\n").is_empty());
    }

    #[test]
    fn logcat_toolbar_labels_follow_state() {
        assert_eq!(logcat_pause_label(false), "Pause");
        assert_eq!(logcat_pause_label(true), "Resume");
        assert_eq!(logcat_filter_text(0), "0 unrelated line(s) removed");
        assert_eq!(logcat_filter_text(12), "12 unrelated line(s) removed");
    }

    #[test]
    fn second_window_uses_a_per_project_workspace() {
        let project = PathBuf::from("C:/work/app");
        let (args, workspace) = second_window_command(&project);
        assert_eq!(args, vec!["--open".to_string(), project.display().to_string()]);
        let text = workspace.to_string_lossy();
        assert!(text.contains("workspace-"), "{text}");
        assert!(text.ends_with(".json"), "{text}");
        // Different projects never share a workspace file.
        assert_ne!(
            workspace,
            second_window_command(&PathBuf::from("C:/work/other")).1
        );
    }
}

/// Synchronised diff pane scrolling (RS-693): both sides at one scroll top.
fn sync_scroll_dialog(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.sync_open {
        return;
    }
    let left: Vec<String> = studio.sync_left.lines().map(str::to_string).collect();
    let right: Vec<String> = studio.sync_right.lines().map(str::to_string).collect();
    let alignment = crate::syncscroll::align(&left, &right);
    let mut open = true;
    egui::Window::new("Sync Scroll")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Left").size(10.5).color(MUTED));
                    ui.add(
                        egui::TextEdit::multiline(&mut studio.sync_left)
                            .desired_rows(6)
                            .desired_width(290.0)
                            .font(egui::TextStyle::Monospace),
                    );
                });
                ui.vertical(|ui| {
                    ui.label(RichText::new("Right").size(10.5).color(MUTED));
                    ui.add(
                        egui::TextEdit::multiline(&mut studio.sync_right)
                            .desired_rows(6)
                            .desired_width(290.0)
                            .font(egui::TextStyle::Monospace),
                    );
                });
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Top").size(10.0).color(MUTED));
                let mut top = studio.sync_top as u32;
                if ui
                    .add(egui::Slider::new(&mut top, 0..=left.len().max(1) as u32))
                    .changed()
                {
                    studio.sync_top = top as usize;
                }
                ui.label(RichText::new("Height").size(10.0).color(MUTED));
                let mut height = studio.sync_height as u32;
                if ui
                    .add(egui::Slider::new(&mut height, 1..=20))
                    .changed()
                {
                    studio.sync_height = height as usize;
                }
            });
            ui.label(
                RichText::new(crate::syncscroll::summary(&alignment))
                    .size(10.5)
                    .color(MUTED),
            );
            let (left_window, right_window) = crate::syncscroll::aligned_visible(
                &left,
                &right,
                &alignment,
                studio.sync_top,
                studio.sync_height,
            );
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    for line in &left_window {
                        ui.label(
                            RichText::new(format!("L {line}"))
                                .monospace()
                                .size(10.0)
                                .color(TEXT),
                        );
                    }
                });
                ui.vertical(|ui| {
                    for line in &right_window {
                        ui.label(
                            RichText::new(format!("R {line}"))
                                .monospace()
                                .size(10.0)
                                .color(RUN_GREEN),
                        );
                    }
                });
            });
        });
    if !open {
        studio.sync_open = false;
    }
}


/// Amend the tip commit (RS-687): message edit plus a parent-fixed check.
fn amend_window(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.amend_open {
        return;
    }
    let before = studio.amend_commit.clone();
    let mut open = true;
    let mut cancel = false;
    let mut run = false;
    egui::Window::new("Amend Commit")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(520.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            if let Some(before) = &before {
                ui.label(
                    RichText::new(crate::amendcommit::summary(before))
                        .size(10.5)
                        .color(MUTED),
                );
            }
            ui.label(
                RichText::new(crate::amendcommit::warning(studio.amend_ahead))
                    .size(10.0)
                    .color(if crate::amendcommit::is_local_only(studio.amend_ahead) {
                        RUN_GREEN
                    } else {
                        ERROR
                    }),
            );
            ui.add(
                egui::TextEdit::multiline(&mut studio.amend_message)
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            if let Some(note) = studio.amend_note.clone() {
                ui.label(RichText::new(note).size(10.5).color(MUTED));
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(before.is_some(), egui::Button::new("Amend"))
                    .clicked()
                {
                    run = true;
                }
                if ui.small_button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
    if run {
        if let Err(message) = studio.run_amend() {
            studio.banner = Some(Banner::Error(message));
        }
    }
    if !open || cancel {
        studio.amend_open = false;
    }
}
