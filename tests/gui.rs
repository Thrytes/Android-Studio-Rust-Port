//! GUI tests that drive the real Rust Studio widget tree with egui_kittest.
//!
//! These are not screenshots: they build the same `StudioApp` the window builds,
//! click the same buttons, and type into the same text editor, with no display.
//! `tests/gui_real_run.rs` covers the same path with a real Gradle build.

#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use rstudio::gui::{apply_theme, StudioApp};
use rstudio::studio::{BuildTab, Studio};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-gui-{}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst),
        name
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn project_with(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = scratch(name);
    for (relative, contents) in files {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, contents).unwrap();
    }
    root
}

fn harness_for(studio: Studio) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size(egui::Vec2::new(1366.0, 816.0))
        .build_eframe(move |cc| {
            apply_theme(&cc.egui_ctx);
            StudioApp::new(studio)
        })
}

fn harness(project: &Path) -> Harness<'static, StudioApp> {
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.load_project(project);
    harness_for(studio)
}

fn editor_text(h: &Harness<'static, StudioApp>) -> String {
    h.state()
        .studio
        .doc()
        .map(|d| d.text.clone())
        .unwrap_or_default()
}

#[test]
fn window_shows_the_android_studio_layout() {
    let root = project_with(
        "chrome",
        &[
            ("app/src/main/res/values/strings.xml", "<resources/>"),
            ("app/src/main/java/dev/rstudio/fixture/MainActivity.java", "class A {}"),
        ],
    );
    let mut h = harness(&root);
    h.run();

    // Toolbar: project menu on the left, configuration and Run beside it.
    let project_menu = root.file_name().unwrap().to_string_lossy().to_string();
    assert!(
        h.query_by_label(&format!("{project_menu} v")).is_some(),
        "project menu missing from the toolbar"
    );
    assert!(h.query_by_label("Run").is_some(), "Run button missing");
    assert!(h.query_by_label("Save").is_some(), "Save button missing");
    assert!(
        h.query_by_label("Free Debug").is_some(),
        "run configuration dropdown missing"
    );

    // Tool windows: rail buttons plus a collapsed Build.
    assert!(h.query_by_label("P").is_some(), "project rail button missing");
    assert!(h.query_by_label("B").is_some(), "build rail button missing");
    assert!(h.query_by_label("Build").is_some(), "Build toolbar toggle missing");
    assert!(
        !h.state().studio.show_build,
        "Build must start collapsed"
    );
    assert!(
        h.query_by_label("Run the app to see build output here.").is_none(),
        "collapsed Build should not paint its empty state"
    );

    // Project tree with a compacted package row.
    assert!(
        h.query_by_label("v app").is_some(),
        "project tree root missing"
    );

    // Status bar.
    assert!(h.query_by_label("No file selected").is_some());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn run_configuration_dropdown_lists_variants_and_opens_the_dialog() {
    let root = project_with("configs", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();

    h.get_by_label("Free Debug").click();
    h.run();
    assert!(
        h.query_by_label("Pro Debug  (:app:assembleProDebug)").is_some(),
        "Pro Debug variant missing from the dropdown"
    );
    assert!(
        h.query_by_label("Edit Configurations…").is_some(),
        "Edit Configurations entry missing"
    );

    h.get_by_label("Pro Debug  (:app:assembleProDebug)").click();
    h.run();
    assert_eq!(h.state().studio.selected_config, 1);
    assert!(h.query_by_label("Pro Debug").is_some());

    h.get_by_label("Pro Debug").click();
    h.run();
    h.get_by_label("Edit Configurations…").click();
    h.run();
    assert!(h.state().studio.edit_configs_open);
    assert!(
        h.query_by_label("Included project configurations").is_some(),
        "configuration dialog did not open"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn generated_directories_are_not_in_the_tree() {
    let root = project_with(
        "skip",
        &[
            ("app/src/Main.java", "class Main {}"),
            ("app/build/outputs/apk/free/debug/x.apk", "apk"),
            (".gradle/config.properties", "x"),
        ],
    );
    let mut h = harness(&root);
    h.run();

    assert!(
        h.query_by_label("v src").is_some(),
        "source folder missing from the tree"
    );
    assert!(
        h.query_by_label("v build").is_none(),
        "generated build directory must not be listed"
    );
    assert!(
        h.query_by_label("v .gradle").is_none(),
        ".gradle must not be listed"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn edit_save_through_the_widgets_writes_the_file() {
    let root = project_with(
        "edit-save",
        &[("app/src/main/res/values/strings.xml", "<string name=\"greeting\">Hello</string>")],
    );
    let mut h = harness(&root);
    h.run();

    // Open the file from the Project tool window.
    h.get_by_label("strings.xml").click();
    h.run();
    assert_eq!(
        h.state().studio.doc().map(|d| d.file_name()),
        Some("strings.xml".to_string()),
        "clicking the tree should open the file"
    );

    // Edit it through the real text widget.
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .set_text_value_accesskit("<string name=\"greeting\">Hello from Rust Studio</string>");
    h.run();
    assert!(h.state().studio.doc().unwrap().dirty());

    // The tab shows the unsaved marker and the status bar flags the change.
    assert!(
        h.query_by_label("strings.xml *").is_some(),
        "dirty marker missing from the editor tab"
    );
    assert!(h.query_by_label("Modified").is_some());

    // Save with the toolbar button.
    h.get_by_label("Save").click();
    h.run();
    assert!(!h.state().studio.doc().unwrap().dirty());
    let on_disk = fs::read_to_string(root.join("app/src/main/res/values/strings.xml")).unwrap();
    assert_eq!(
        on_disk,
        "<string name=\"greeting\">Hello from Rust Studio</string>"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn tabs_keep_independent_buffers_and_mark_the_active_one() {
    let root = project_with(
        "tabs",
        &[("a.txt", "alpha"), ("b.txt", "beta")],
    );
    let mut h = harness(&root);
    h.run();

    h.get_by_label("a.txt").click();
    h.run();
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .set_text_value_accesskit("alpha edited");
    h.run();

    // Opening a second file must add a tab, not replace the buffer.
    h.get_by_label("b.txt").click();
    h.run();
    assert_eq!(h.state().studio.tabs.len(), 2);
    assert_eq!(editor_text(&h), "beta");
    assert!(h.query_by_label("alpha.txt *").is_none());
    assert!(
        h.query_by_label("a.txt *").is_some(),
        "the background tab should keep its dirty marker"
    );

    // Switch back and confirm the edit survived.
    h.get_by_label("a.txt *").click();
    h.run();
    assert_eq!(editor_text(&h), "alpha edited");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn closing_a_dirty_tab_offers_save_discard_cancel() {
    let root = project_with("close", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();

    h.get_by_label("a.txt").click();
    h.run();
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .set_text_value_accesskit("alpha edited");
    h.run();

    h.state_mut().studio.request_close_tab(0);
    h.run();
    assert!(h.query_by_label("Unsaved changes").is_some());
    assert!(h.query_by_label("Save and continue").is_some());
    assert!(h.query_by_label("Discard changes").is_some());

    h.get_by_label("Cancel").click();
    h.run();
    assert_eq!(h.state().studio.tabs.len(), 1);
    assert_eq!(editor_text(&h), "alpha edited");

    h.state_mut().studio.request_close_tab(0);
    h.run();
    h.get_by_label("Save and continue").click();
    h.run();
    assert!(h.state().studio.tabs.is_empty());
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "alpha edited");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn switching_project_with_unsaved_edits_asks_first() {
    let root = project_with("unsaved", &[("a.txt", "alpha")]);
    let other = project_with("unsaved-other", &[("b.txt", "beta")]);
    let mut h = harness(&root);
    h.run();

    h.get_by_label("a.txt").click();
    h.run();
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .set_text_value_accesskit("alpha edited");
    h.run();

    h.state_mut().studio.request_project(&other);
    h.run();
    assert!(h.query_by_label("Unsaved changes").is_some());
    h.get_by_label("Discard changes").click();
    h.run();

    assert_eq!(
        h.state().studio.project.as_ref().unwrap().file_name().unwrap(),
        other.file_name().unwrap()
    );
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "alpha");

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&other);
}

#[test]
fn editor_shows_a_line_number_gutter() {
    let root = project_with("gutter", &[("a.java", "class A {\n  int x = 1;\n}\n")]);
    let mut h = harness(&root);
    h.run();
    h.get_by_label("a.java").click();
    h.run();

    for line in 1..=4 {
        assert!(
            h.query_by_label(&line.to_string()).is_some(),
            "gutter line {line} missing"
        );
    }
    assert!(
        h.query_by_label("Ln 1, Col 1").is_some(),
        "status bar cursor position missing"
    );
    assert!(
        h.query_by_label("UTF-8").is_some() && h.query_by_label("Spaces: 4").is_some(),
        "status bar file details missing"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn build_toolbar_toggle_reopens_the_collapsed_output() {
    let root = project_with("build-toggle", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();

    h.get_by_label("Build").click();
    h.run();
    assert!(h.state().studio.show_build);
    assert!(
        h.query_by_label("Run the app to see build output here.").is_some(),
        "Build tool window did not appear"
    );

    h.get_by_label("Hide Build").click();
    h.run();
    assert!(!h.state().studio.show_build);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn ctrl_s_saves_the_active_buffer() {
    let root = project_with("shortcut-save", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();

    h.get_by_label("a.txt").click();
    h.run();
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .set_text_value_accesskit("alpha via shortcut");
    h.run();
    assert!(h.state().studio.doc().unwrap().dirty());

    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    h.run();

    assert!(!h.state().studio.doc().unwrap().dirty());
    assert_eq!(
        fs::read_to_string(root.join("a.txt")).unwrap(),
        "alpha via shortcut"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn alt_1_toggles_the_project_tool_window() {
    let root = project_with("shortcut-alt1", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(h.state().studio.show_project);

    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::Num1);
    h.run();
    assert!(!h.state().studio.show_project, "Alt+1 did not hide Project");

    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::Num1);
    h.run();
    assert!(h.state().studio.show_project, "Alt+1 did not restore Project");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn invalid_task_is_refused_by_the_window() {
    let root = project_with("bad-task", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();

    h.state_mut().studio.use_custom = true;
    h.state_mut().studio.custom_task = "clean".to_string();
    h.run();

    h.get_by_label("Run").click();
    h.run();

    assert!(
        h.state().studio.run.is_none(),
        "a non-assemble task must not start a run"
    );
    let banner = format!("{:?}", h.state().studio.banner);
    assert!(banner.contains("assemble<Variant>"), "banner was {banner}");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn run_without_a_project_is_refused() {
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.project = None;
    let mut h = harness_for(studio);
    h.run();

    h.get_by_label("Run").click();
    h.run();
    assert!(h.state().studio.run.is_none());
    let banner = format!("{:?}", h.state().studio.banner);
    assert!(banner.contains("Open a project first"), "banner was {banner}");
}

#[test]
fn structure_tool_window_lists_methods_and_jumps() {
    let root = project_with(
        "structure-ui",
        &[(
            "app/src/main/java/dev/rstudio/fixture/MainActivity.java",
            "package dev.rstudio.fixture;\n\npublic class MainActivity {\n    protected void onCreate() {\n    }\n\n    int add(int a, int b) {\n        return a + b;\n    }\n}\n",
        )],
    );
    let mut h = harness(&root);
    h.run();
    h.get_by_label("MainActivity.java").click();
    h.run();

    h.get_by_label("S").click();
    h.run();
    assert!(h.state().studio.show_structure);
    assert!(
        h.query_by_label("Structure").is_some(),
        "Structure tool window did not open"
    );
    assert!(
        h.query_by_label("onCreate()").is_some(),
        "method missing from the outline"
    );

    h.get_by_label("onCreate()").click();
    h.run();
    assert_eq!(h.state().studio.cursor.0, 4, "outline click did not jump");

    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::Num7);
    h.run();
    assert!(!h.state().studio.show_structure, "Alt+7 did not hide Structure");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn ctrl_f_finds_and_steps_through_matches() {
    let root = project_with("find-ui", &[("a.txt", "alpha beta alpha")]);
    let mut h = harness(&root);
    h.run();
    h.get_by_label("a.txt").click();
    h.run();

    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    h.run();
    assert!(h.state().studio.find.open, "Ctrl+F did not open the find bar");

    h.state_mut().studio.find.query = "alpha".to_string();
    h.run();
    assert!(
        h.query_by_label("1/2").is_some(),
        "match counter missing"
    );

    h.get_by_label("Next").click();
    h.run();
    assert_eq!(h.state().studio.cursor, (1, 12));
    h.get_by_label("Next").click();
    h.run();
    assert_eq!(h.state().studio.cursor, (1, 1), "find did not wrap");

    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!h.state().studio.find.open, "Escape did not close find");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn go_to_file_searches_the_project_and_opens_the_choice() {
    let root = project_with(
        "goto-ui",
        &[
            ("app/src/main/res/values/strings.xml", "<resources/>"),
            ("app/src/Main.java", "class Main {}"),
        ],
    );
    let mut h = harness(&root);
    h.run();

    h.key_press_modifiers(
        egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
        egui::Key::N,
    );
    h.run();
    assert!(h.state().studio.goto_file_open, "Ctrl+Shift+N did not open search");

    h.state_mut().studio.goto_file_query = "strings".to_string();
    h.run();
    let candidate = "app/src/main/res/values/strings.xml";
    assert!(
        h.query_by_label(candidate).is_some(),
        "matching project file missing from the dialog"
    );
    h.get_by_label(candidate).click();
    h.run();

    assert!(!h.state().studio.goto_file_open);
    assert_eq!(
        h.state().studio.doc().map(|d| d.file_name()),
        Some("strings.xml".to_string())
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn problems_tab_reports_no_problems_when_idle() {
    let root = project_with("problems-ui", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Problems").click();
    h.run();

    assert_eq!(h.state().studio.build_tab, BuildTab::Problems);
    assert!(h.query_by_label("No problems").is_some());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn welcome_screen_replaces_the_editor_until_a_project_is_open() {
    let studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    assert!(studio.project.is_none());
    let mut h = harness_for(studio);
    h.run();

    assert!(
        h.query_by_label("Android projects, built with Gradle").is_some(),
        "welcome screen missing"
    );
    assert!(
        h.query_by_label("Open Project…").is_some(),
        "welcome screen has no Open Project button"
    );
    assert!(
        h.query_by_label("Open a file from the Project pane to start editing").is_none(),
        "the editor placeholder should not show on the welcome screen"
    );
}

#[test]
fn toolbar_back_and_forward_walk_the_edit_history() {
    let root = project_with("nav-ui", &[("a.txt", "alpha"), ("b.txt", "beta")]);
    let mut h = harness(&root);
    h.run();

    h.get_by_label("a.txt").click();
    h.run();
    h.get_by_label("b.txt").click();
    h.run();
    assert_eq!(h.state().studio.doc().map(|d| d.file_name()), Some("b.txt".to_string()));

    h.get_by_label("Back").click();
    h.run();
    assert_eq!(
        h.state().studio.doc().map(|d| d.file_name()),
        Some("a.txt".to_string()),
        "Back did not return to the previous file"
    );

    h.get_by_label("Forward").click();
    h.run();
    assert_eq!(h.state().studio.doc().map(|d| d.file_name()), Some("b.txt".to_string()));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn logcat_tab_offers_start_and_explains_missing_devices() {
    let root = project_with("logcat-ui", &[("a.txt", "alpha")]);
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.load_project(&root);
    studio.show_build = true;
    studio.build_tab = BuildTab::Logcat;
    let mut h = harness_for(studio);
    h.run();

    assert!(
        h.query_by_label("No devices attached. Connect a device or start an emulator, then press Start.").is_some(),
        "logcat should explain that no device is attached"
    );
    assert!(
        h.query_by_label("Start").is_some(),
        "logcat has no Start control"
    );
    assert!(
        h.query_by_label("Refresh devices").is_some(),
        "logcat cannot refresh the device list"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn ctrl_f12_file_structure_filters_and_jumps() {
    let source = "class MainActivity {\n    void onCreate() {\n    }\n\n    void onStart() {\n    }\n}\n";
    let root = project_with("file-structure-ui", &[("MainActivity.java", source)]);
    let mut h = harness(&root);
    h.get_by_label("MainActivity.java").click();
    h.run();

    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F12);
    h.run();
    assert!(
        h.state().studio.file_structure_open,
        "Ctrl+F12 did not open File Structure"
    );

    h.state_mut().studio.file_structure_query = "onStart".to_string();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(
        !h.state().studio.file_structure_open,
        "choosing a member did not close the popup"
    );
    assert_eq!(
        h.state().studio.cursor.0,
        5,
        "File Structure did not jump to onStart"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn ctrl_e_recent_files_reopens_the_last_edited_file() {
    let root = project_with("recent-ui", &[("a.txt", "alpha"), ("b.txt", "beta")]);
    let mut h = harness(&root);
    h.get_by_label("a.txt").click();
    h.run();
    h.get_by_label("b.txt").click();
    h.run();

    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::E);
    h.run();
    assert!(
        h.state().studio.recent_files_open,
        "Ctrl+E did not open Recent Files"
    );

    h.state_mut().studio.recent_files_query = "a.txt".to_string();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(!h.state().studio.recent_files_open);
    assert_eq!(
        h.state().studio.doc().map(|d| d.file_name()),
        Some("a.txt".to_string()),
        "Recent Files did not reopen a.txt"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn ctrl_d_duplicates_the_caret_line() {
    let root = project_with("duplicate-line-ui", &[("a.txt", "alpha\nbeta\n")]);
    let mut h = harness(&root);
    h.get_by_label("a.txt").click();
    h.run();

    h.state_mut().studio.cursor = (1, 1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::D);
    h.run();

    assert_eq!(
        h.state().studio.doc().unwrap().text,
        "alpha\nalpha\nbeta\n",
        "Ctrl+D did not duplicate the line"
    );
    assert!(h.state().studio.doc().unwrap().dirty());

    let _ = fs::remove_dir_all(&root);
}
