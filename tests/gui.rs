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
use rstudio::newproject::WizardStep;
use rstudio::studio::{Banner, BuildTab, RunConfig, Studio, SyncState, WelcomePage};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch(name: &str) -> PathBuf {
    // Keep every test scratch folder inside the project tree.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("tmp")
        .join(format!(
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

fn mobile_configs() -> Vec<RunConfig> {
    vec![
        RunConfig {
            label: "mobile · demoDebug".to_string(),
            task: ":mobile:assembleDemoDebug".to_string(),
            module: ":mobile".to_string(),
            variant: "demoDebug".to_string(),
            module_dir: PathBuf::from("products/android-client"),
            application_id: "com.example.mobile.demo".to_string(),
            plugin_run: None,
        },
        RunConfig {
            label: "mobile · fullDebug".to_string(),
            task: ":mobile:assembleFullDebug".to_string(),
            module: ":mobile".to_string(),
            variant: "fullDebug".to_string(),
            module_dir: PathBuf::from("products/android-client"),
            application_id: "com.example.mobile.full".to_string(),
            plugin_run: None,
        },
    ]
}

fn harness(project: &Path) -> Harness<'static, StudioApp> {
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    // Save actions are a user preference; these tests assert exact file
    // contents, so keep the no-op default here (the model tests cover them).
    studio.save_actions.ensure_final_newline = false;
    studio.load_project(project);
    harness_for(studio)
}

/// Wide harness for the build action row: the row lives in a horizontal
/// ScrollArea, so at the default 1366 px some toolbar buttons are clipped and
/// absent from the accessibility tree.
fn wide_harness(project: &Path) -> Harness<'static, StudioApp> {
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.save_actions.ensure_final_newline = false;
    studio.load_project(project);
    Harness::builder()
        .with_size(egui::Vec2::new(2600.0, 900.0))
        .build_eframe(move |cc| {
            apply_theme(&cc.egui_ctx);
            StudioApp::new(studio)
        })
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
            (
                "app/src/main/java/dev/rstudio/fixture/MainActivity.java",
                "class A {}",
            ),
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
        h.query_by_label("No configurations — Sync").is_some(),
        "an unsynced project must not show a fixture configuration"
    );
    assert!(
        h.query_by_label("Sync Project").is_some(),
        "Sync action missing from the toolbar"
    );

    // Tool windows: rail buttons plus a collapsed Build.
    assert!(
        h.query_by_label("P").is_some(),
        "project rail button missing"
    );
    assert!(h.query_by_label("B").is_some(), "build rail button missing");
    assert!(
        h.query_by_label("Build").is_some(),
        "Build toolbar toggle missing"
    );
    assert!(!h.state().studio.show_build, "Build must start collapsed");
    assert!(
        h.query_by_label("Run the app to see build output here.")
            .is_none(),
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
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.load_project(&root);
    studio.configs = mobile_configs();
    let mut h = harness_for(studio);
    h.run();

    h.get_by_label("mobile · demoDebug").click();
    h.run();
    assert!(
        h.query_by_label("mobile · fullDebug  (:mobile:assembleFullDebug)")
            .is_some(),
        "fullDebug variant missing from the dropdown"
    );
    assert!(
        h.query_by_label("Edit Configurations…").is_some(),
        "Edit Configurations entry missing"
    );

    h.get_by_label("mobile · fullDebug  (:mobile:assembleFullDebug)")
        .click();
    h.run();
    assert_eq!(h.state().studio.selected_config, 1);
    assert!(h.query_by_label("mobile · fullDebug").is_some());

    h.get_by_label("mobile · fullDebug").click();
    h.run();
    h.get_by_label("Edit Configurations…").click();
    h.run();
    assert!(h.state().studio.edit_configs_open);
    assert!(
        h.query_by_label("Included project configurations")
            .is_some(),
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
        &[(
            "app/src/main/res/values/strings.xml",
            "<string name=\"greeting\">Hello</string>",
        )],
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
    let root = project_with("tabs", &[("a.txt", "alpha"), ("b.txt", "beta")]);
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
    assert_eq!(
        fs::read_to_string(root.join("a.txt")).unwrap(),
        "alpha edited"
    );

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
        h.state()
            .studio
            .project
            .as_ref()
            .unwrap()
            .file_name()
            .unwrap(),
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
        h.query_by_label("UTF-8").is_some() && h.query_by_label("Spaces: 2").is_some(),
        "status bar file details missing"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn editor_exposes_the_caret_line_to_screen_readers() {
    use egui_kittest::kittest::NodeT;

    let root = project_with(
        "accessible-editor",
        &[(
            "src/Main.kt",
            "val alpha = 1\nval beta = 2\nval gamma = 3\n",
        )],
    );
    let file = root.join("src/Main.kt");
    let mut h = harness(&root);
    h.run();
    h.state_mut().studio.request_file(&file);
    h.run();

    // Select `beta` on line 2; the editor restores the caret from this request.
    let text = h.state().studio.doc().unwrap().text.clone();
    let start = text.find("beta").unwrap();
    let end = start + "beta".len();
    h.state_mut().studio.restore_editor = Some((file, end, start));
    h.run();
    // The restore is applied after the editor body, so read the next frame.
    h.run();

    let editor = h.get_by_role(egui::accesskit::Role::MultilineTextInput);
    let description = editor
        .accesskit_node()
        .description()
        .unwrap_or_default()
        .to_string();
    assert!(
        description.contains("line 2"),
        "caret line missing from description: {description}"
    );
    assert!(
        description.contains("val beta = 2"),
        "caret line text missing from description: {description}"
    );
    assert!(
        description.contains("selected characters"),
        "selection missing from description: {description}"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn stale_coverage_report_is_flagged_in_the_editor() {
    // The JaCoCo path is package-relative, so the source must sit under the
    // report's package for the suffix match the gutter uses.
    let root = project_with(
        "coverage-stale",
        &[("app/src/main/java/com/example/a.kt", "fun a() {\n}\n")],
    );
    let mut h = harness(&root);
    h.run();
    h.get_by_label("a.kt").click();
    h.run();

    // A report with a line past the two-line source cannot belong to it.
    let report = root.join("jacoco.xml");
    fs::write(
        &report,
        "<report><package name=\"com/example\"><sourcefile name=\"a.kt\"><line nr=\"99\" mi=\"0\" ci=\"1\"/></sourcefile></package></report>",
    )
    .unwrap();
    h.state_mut().studio.load_coverage(&report);
    h.state_mut().studio.coverage_open = false;
    h.run();

    assert!(
        h.query_by_label("Coverage report may be from another revision")
            .is_some(),
        "stale coverage report was not flagged"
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
        h.query_by_label("Run the app to see build output here.")
            .is_some(),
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
    assert!(
        h.state().studio.show_project,
        "Alt+1 did not restore Project"
    );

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
fn welcome_new_project_wizard_keeps_values_when_going_back() {
    let root = scratch("new-project-ui");
    let studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    let mut h = harness_for(studio);
    h.run();

    h.get_by_label("New Project").click();
    h.run();
    assert!(
        h.query_by_label("Choose a project template").is_some(),
        "the template page did not open"
    );
    assert!(
        h.query_by_label("Empty Views Activity").is_some(),
        "the supported template is missing"
    );

    h.get_by_label("Next").click();
    h.run();
    let wizard = h.state().studio.new_project.as_ref().expect("wizard");
    assert_eq!(wizard.step, WizardStep::Configure);
    assert_eq!(wizard.app_name, "My Application");
    assert_eq!(wizard.language.label(), "Java");
    assert!(
        h.query_by_label("Package name").is_some()
            && h.query_by_label("Minimum SDK").is_some()
            && h.query_by_label("Finish").is_some(),
        "configuration fields or Finish are missing"
    );

    {
        let wizard = h.state_mut().studio.new_project.as_mut().unwrap();
        wizard.app_name = "Space & Co".into();
        wizard.location = root.display().to_string();
    }
    h.run();
    h.get_by_label("Back").click();
    h.run();
    assert!(
        h.query_by_label("Choose a project template").is_some(),
        "Back did not return to the template page"
    );
    h.get_by_label("Next").click();
    h.run();
    let wizard = h.state().studio.new_project.as_ref().expect("wizard");
    assert_eq!(wizard.app_name, "Space & Co", "Back lost the name");
    assert_eq!(wizard.location, root.display().to_string());

    h.get_by_label("Cancel").click();
    h.run();
    assert!(h.state().studio.new_project.is_none());
    assert!(h.state().studio.project.is_none());
    assert!(
        h.query_by_label("Welcome to Rust Studio").is_some(),
        "Cancel should return to Welcome"
    );
    assert!(!root.join("Space & Co").exists(), "Cancel wrote files");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn welcome_sidebar_navigation_switches_between_working_pages() {
    let studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    let mut h = harness_for(studio);
    h.run();

    assert_eq!(h.state().studio.welcome_page, WelcomePage::Projects);
    assert!(
        h.query_by_label("Welcome to Rust Studio").is_some(),
        "Projects page missing"
    );
    for (label, page, heading) in [
        ("Customize", WelcomePage::Customize, "Customize Rust Studio"),
        ("Plugins", WelcomePage::Plugins, "Plugin manager"),
        ("Learn Rust Studio", WelcomePage::Learn, "Quick start guide"),
        ("My Courses", WelcomePage::Courses, "Guided courses"),
    ] {
        assert!(
            h.query_by_label(label).is_some(),
            "sidebar entry {label} is missing"
        );
        h.get_by_label(label).click();
        h.run();
        assert_eq!(
            h.state().studio.welcome_page,
            page,
            "clicking {label} did not switch page"
        );
        assert!(
            h.query_by_label(heading).is_some(),
            "{heading} heading missing after clicking {label}"
        );
        // The selected entry stays a live button, so hidden "not available"
        // placeholders are truly gone.
        assert!(
            h.query_by_label_contains("Not available yet").is_none(),
            "placeholder tooltip/notice still present on {heading}"
        );
    }

    h.get_by_label("Projects").click();
    h.run();
    assert_eq!(h.state().studio.welcome_page, WelcomePage::Projects);
    assert!(
        h.query_by_label("Welcome to Rust Studio").is_some(),
        "Projects did not restore the welcome page"
    );
}

#[test]
fn welcome_customize_page_edits_theme_editor_and_keymap_without_a_project() {
    let studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    let mut h = harness_for(studio);
    h.run();
    h.get_by_label("Customize").click();
    h.run();

    // Theme switches immediately, before any project is open.
    assert!(!h.state().studio.editor_light_theme);
    h.get_by_label("Light").click();
    h.run();
    assert!(
        h.state().studio.editor_light_theme,
        "Light did not switch the editor theme"
    );
    h.get_by_label("Dark").click();
    h.run();
    assert!(
        !h.state().studio.editor_light_theme,
        "Dark did not switch the editor theme back"
    );

    // Editor controls live under the Editor category.
    h.get_by_label("Editor").click();
    h.run();
    let soft_wrap = h.state().studio.editor_settings.soft_wrap;
    h.get_by_label("Soft wrap").click();
    h.run();
    assert_ne!(
        h.state().studio.editor_settings.soft_wrap,
        soft_wrap,
        "Soft wrap checkbox did not toggle"
    );

    h.get_by_label("Keymap").click();
    h.run();
    let action = h.state().studio.keymap.bindings[0].action.clone();
    let default_chord = rstudio::keymap::default_keymap()
        .bindings
        .iter()
        .find(|binding| binding.action == action)
        .map(|binding| rstudio::keymap::format_chord(&binding.chord))
        .expect("default binding");
    h.state_mut().studio.keymap_edit_action = action.clone();
    h.state_mut().studio.keymap_edit_chord = "Ctrl+Alt+Shift+F9".to_string();
    h.run();
    h.get_by_label("Set shortcut").click();
    h.run();
    let rebound = h
        .state()
        .studio
        .keymap
        .bindings
        .iter()
        .find(|binding| binding.action == action)
        .map(|binding| rstudio::keymap::format_chord(&binding.chord))
        .unwrap();
    assert_eq!(rebound, "Ctrl+Alt+Shift+F9", "Set shortcut did not rebind");

    h.get_by_label("Reset all shortcuts").click();
    h.run();
    let reset = h
        .state()
        .studio
        .keymap
        .bindings
        .iter()
        .find(|binding| binding.action == action)
        .map(|binding| rstudio::keymap::format_chord(&binding.chord))
        .unwrap();
    assert_eq!(reset, default_chord, "Reset all shortcuts did not restore");

    // The route to the full Settings window renders over Welcome.
    h.get_by_label("Tools").click();
    h.run();
    h.get_by_label("Open all settings").click();
    h.run();
    assert!(h.state().studio.settings_open);
    assert!(
        h.query_all_by_label("Apply").count() >= 1,
        "Settings dialog did not render over Welcome"
    );
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!h.state().studio.settings_open);
    assert_eq!(
        h.state().studio.welcome_page,
        WelcomePage::Customize,
        "closing Settings must keep the Customize page"
    );
}

#[test]
fn welcome_plugins_page_opens_manager_marketplace_and_reloads() {
    let studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    let mut h = harness_for(studio);
    h.run();
    h.get_by_label("Plugins").click();
    h.run();
    assert_eq!(h.state().studio.welcome_page, WelcomePage::Plugins);

    h.get_by_label("Reload plugins").click();
    h.run();
    // Other GUI tests temporarily point APPDATA at their scratch folders, so a
    // parallel run can make this read miss the plugin folder. Either outcome
    // still proves the button reloads and reports its result.
    match &h.state().studio.banner {
        Some(Banner::Info(message)) if message == "Plugins reloaded." => {}
        Some(Banner::Error(message))
            if message.contains("APPDATA")
                || message.contains("plugins")
                || message.contains("os error") => {}
        other => panic!("Reload plugins banner was {other:?}"),
    }

    h.get_by_label("Open plugin manager").click();
    h.run();
    assert!(
        h.state().studio.plugins_open,
        "Open plugin manager did not open the registry dialog"
    );
    assert!(
        h.query_by_label("Catalog").is_some(),
        "Plugin manager dialog missing over Welcome"
    );
    h.get_by_label("Close").click_accesskit();
    h.run();
    assert!(
        !h.state().studio.plugins_open,
        "Plugin manager Close did not dismiss the dialog"
    );

    h.get_by_label("Open marketplace").click();
    h.run();
    assert!(
        h.state().studio.marketplace_open,
        "Open marketplace did not open the marketplace dialog"
    );
    assert!(
        h.query_by_label_contains("Search plugins and install them in one click")
            .is_some(),
        "Marketplace dialog missing over Welcome"
    );
    h.get_by_label("Close").click_accesskit();
    h.run();
    assert!(!h.state().studio.marketplace_open);
}

#[test]
fn welcome_learn_and_courses_pages_route_into_workflows() {
    let studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    let mut h = harness_for(studio);
    h.run();
    h.get_by_label("Learn Rust Studio").click();
    h.run();
    assert_eq!(h.state().studio.welcome_page, WelcomePage::Learn);

    h.get_by_label("New Project").click();
    h.run();
    assert!(h.state().studio.new_project.is_some());
    assert!(
        h.query_by_label("Choose a project template").is_some(),
        "New Project from Learn did not open the wizard"
    );
    h.get_by_label("Cancel").click();
    h.run();
    assert!(h.state().studio.new_project.is_none());
    assert_eq!(h.state().studio.welcome_page, WelcomePage::Learn);

    h.get_by_label("Open Customize").click();
    h.run();
    assert_eq!(h.state().studio.welcome_page, WelcomePage::Customize);

    h.get_by_label("Learn Rust Studio").click();
    h.run();
    h.get_by_label("Open Plugins").click();
    h.run();
    assert_eq!(h.state().studio.welcome_page, WelcomePage::Plugins);

    h.get_by_label("Learn Rust Studio").click();
    h.run();
    h.get_by_label("Open Settings").click();
    h.run();
    assert!(h.state().studio.settings_open);
    assert!(
        h.query_all_by_label("Apply").count() >= 1,
        "Open Settings from Learn did not render Settings"
    );
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!h.state().studio.settings_open);

    h.get_by_label("My Courses").click();
    h.run();
    assert_eq!(h.state().studio.welcome_page, WelcomePage::Courses);

    h.get_by_label("Start first project").click();
    h.run();
    assert!(h.state().studio.new_project.is_some());
    h.get_by_label("Cancel").click();
    h.run();

    h.get_by_label("Start customize course").click();
    h.run();
    assert_eq!(h.state().studio.welcome_page, WelcomePage::Customize);

    h.get_by_label("My Courses").click();
    h.run();
    h.get_by_label("Start plugin course").click();
    h.run();
    assert_eq!(h.state().studio.welcome_page, WelcomePage::Plugins);

    h.get_by_label("My Courses").click();
    h.run();
    // The fourth course card sits below the fold at the 816 px harness height;
    // the accesskit click reaches the scrolled button, the pointer click does not.
    h.get_by_label("Start navigation course").click_accesskit();
    h.run();
    assert_eq!(h.state().studio.welcome_page, WelcomePage::Learn);
}

#[test]
fn welcome_learn_page_shows_detailed_guides() {
    let studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    let mut h = harness_for(studio);
    h.run();
    h.get_by_label("Learn Rust Studio").click();
    h.run();

    // The shared action panel and the first detailed guide render above the
    // fold, so the route buttons stay reachable without scrolling.
    assert!(
        h.query_by_label("Jump straight in").is_some(),
        "Learn action panel missing"
    );
    assert!(
        h.query_by_label("Start your first project").is_some(),
        "First Learn guide missing"
    );
    assert!(
        h.query_by_label_contains("New Project opens a wizard")
            .is_some(),
        "Guide step text missing"
    );
    assert!(
        h.query_by_label_contains("Save the active file").is_some(),
        "Guide shortcut chip missing"
    );
    // All route buttons remain present on the page.
    for label in [
        "New Project",
        "Back to Projects",
        "Open Customize",
        "Open Plugins",
        "Open Settings",
        "Open plugin manager",
        "Open marketplace",
    ] {
        assert!(
            h.query_by_label(label).is_some(),
            "Learn action button missing: {label}"
        );
    }
}

#[test]
fn welcome_settings_gear_opens_settings_over_the_welcome_screen() {
    let studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    let mut h = harness_for(studio);
    h.run();
    assert!(!h.state().studio.settings_open);
    assert_eq!(h.query_all_by_label("Settings").count(), 1);

    h.get_by_label("Settings").click();
    h.run();
    assert!(
        h.state().studio.settings_open,
        "Welcome gear did not open Settings"
    );
    assert!(
        h.query_all_by_label("Apply").count() >= 1,
        "Settings window missing over Welcome"
    );
    assert!(
        h.query_all_by_label("Settings").count() >= 2,
        "Settings window title missing"
    );

    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!h.state().studio.settings_open);
    assert_eq!(h.state().studio.welcome_page, WelcomePage::Projects);
    assert!(h.query_by_label("Welcome to Rust Studio").is_some());
}

#[test]
fn welcome_wizard_lists_a_plugin_template() {
    let root = project_with("wizard-plugin-template", &[("a.txt", "alpha")]);
    let plugins = scratch("wizard-plugin-template-plugins");
    let folder = plugins.join("dart-flutter");
    fs::create_dir_all(&folder).unwrap();
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/plugins/dart-flutter/plugin.toml"),
        folder.join("plugin.toml"),
    )
    .unwrap();

    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.load_plugins(&plugins);
    let mut h = harness_for(studio);
    h.run();

    h.get_by_label("New Project").click();
    h.run();
    assert!(
        h.query_by_label("Flutter App").is_some(),
        "plugin template missing from the wizard"
    );

    h.get_by_label("Flutter App").click();
    h.run();
    h.get_by_label("Next").click();
    h.run();
    let wizard = h.state().studio.new_project.as_ref().expect("wizard");
    assert_eq!(
        wizard
            .plugin_template
            .as_ref()
            .map(|template| template.key.as_str()),
        Some("flutter_app")
    );
    assert!(
        h.query_by_label("Minimum SDK").is_none(),
        "the Android SDK picker must not show for a Flutter template"
    );

    h.get_by_label("Cancel").click();
    h.run();
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&plugins);
}

#[test]
fn flutter_wizard_offers_a_one_click_catalog_update_for_a_stale_plugin() {
    let root = project_with("wizard-stale-plugin", &[("a.txt", "alpha")]);
    let appdata = scratch("wizard-stale-plugin-appdata");
    let plugins = appdata.join("RustStudio").join("plugins");
    let folder = plugins.join("dart-flutter");
    fs::create_dir_all(&folder).unwrap();
    // An installation from before the catalog gained `project-write`.
    fs::write(
        folder.join("plugin.toml"),
        "id = \"dart-flutter\"\nname = \"Dart & Flutter\"\nversion = \"0.1.0\"\napi = 305\n\
         capabilities = [\"spawn\", \"project-read\"]\n\
         [contributes.templates.flutter_app]\nlabel = \"Flutter App\"\ncommand = \"flutter create --org {org} {name}\"\n",
    )
    .unwrap();

    let previous_appdata = std::env::var("APPDATA").ok();
    std::env::set_var("APPDATA", &appdata);
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.save_actions.ensure_final_newline = false;
    studio.load_plugins(&plugins);
    let mut h = harness_for(studio);
    h.run();

    h.get_by_label("New Project").click();
    h.run();
    h.get_by_label("Flutter App").click();
    h.run();
    h.get_by_label("Next").click();
    h.run();
    {
        // A missing folder keeps the retry after the update from spawning a
        // real `flutter create`, while still exercising the capability gate.
        let wizard = h.state_mut().studio.new_project.as_mut().unwrap();
        wizard.location = root.join("missing-save-folder").display().to_string();
    }
    h.get_by_label("Finish").click_accesskit();
    h.run();
    let error = h
        .state()
        .studio
        .new_project
        .as_ref()
        .and_then(|wizard| wizard.error.clone())
        .expect("Finish should report the missing project-write capability");
    assert!(error.contains("project-write"), "{error}");
    assert!(
        h.query_by_label("Update Dart & Flutter plugin").is_some(),
        "the wizard should offer the catalog update"
    );

    h.get_by_label("Update Dart & Flutter plugin").click();
    h.run();
    let manifest = fs::read_to_string(folder.join("plugin.toml")).unwrap();
    assert!(manifest.contains("project-write"), "{manifest}");
    assert!(h
        .state()
        .studio
        .plugin_registry
        .capabilities_of("dart-flutter")
        .iter()
        .any(|capability| capability == "project-write"));
    let error = h
        .state()
        .studio
        .new_project
        .as_ref()
        .and_then(|wizard| wizard.error.clone())
        .unwrap_or_default();
    assert!(
        error.contains("does not exist") && !error.contains("project-write"),
        "the retry should get past the capability gate, error was {error:?}"
    );

    match previous_appdata {
        Some(path) => std::env::set_var("APPDATA", path),
        None => std::env::remove_var("APPDATA"),
    }
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&appdata);
}

#[test]
fn run_without_a_project_is_refused() {
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.project = None;
    let mut h = harness_for(studio);
    h.run();

    // Welcome has no Run control; starting a run from the model must refuse.
    assert!(
        h.query_by_label("Run").is_none(),
        "the pre-project screen must not show the editor toolbar"
    );
    let error = h.state_mut().studio.run_active().unwrap_err();
    assert!(error.contains("Open a project first"), "error was {error}");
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
    assert!(
        !h.state().studio.show_structure,
        "Alt+7 did not hide Structure"
    );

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
    assert!(
        h.state().studio.find.open,
        "Ctrl+F did not open the find bar"
    );

    h.state_mut().studio.find.query = "alpha".to_string();
    h.run();
    assert!(h.query_by_label("1/2").is_some(), "match counter missing");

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
    assert!(
        h.state().studio.goto_file_open,
        "Ctrl+Shift+N did not open search"
    );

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
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    assert!(studio.project.is_none());
    // Keep the user's real recent-project list out of this assertion.
    studio.recent_projects.clear();
    let mut h = harness_for(studio);
    h.run();

    // The supplied screenshot's layout: product name and version in the
    // sidebar, Projects selected, and the three action tiles.
    assert!(
        h.query_by_label("Welcome to Rust Studio").is_some(),
        "welcome heading missing"
    );
    assert!(
        h.query_by_label("Rust Studio").is_some(),
        "product name missing"
    );
    assert!(
        h.query_by_label(env!("CARGO_PKG_VERSION")).is_some(),
        "actual version missing"
    );
    assert!(
        h.query_by_label("Projects").is_some(),
        "Projects entry missing from the sidebar"
    );
    assert!(h.query_by_label("New Project").is_some());
    assert!(h.query_by_label("Open").is_some());
    assert!(h.query_by_label("Import from VS Code").is_some());
    assert!(h.query_by_label("More Actions v").is_some());

    // All three tiles share one row, in order, inside the window. A tile that
    // grows to fill the row (which hid Open and Import from VS Code) fails this.
    let new = h.query_by_label("New Project").unwrap().rect();
    let open_tile = h.query_by_label("Open").unwrap().rect();
    let vcs = h.query_by_label("Import from VS Code").unwrap().rect();
    assert!(
        new.left() < open_tile.left() && open_tile.left() < vcs.left(),
        "action tiles are not laid out left to right: {new:?} {open_tile:?} {vcs:?}"
    );
    assert!(
        vcs.right() <= 1366.0 && new.left() >= 0.0,
        "action tiles overflow the window: {new:?} {vcs:?}"
    );
    assert!(
        (new.center().y - vcs.center().y).abs() < 1.0,
        "action tiles are not on the same row"
    );

    // The sidebar is a real left column, and the welcome content sits to its
    // right (not on top of it).
    let projects = h.query_by_label("Projects").unwrap().rect();
    let heading = h.query_by_label("Welcome to Rust Studio").unwrap().rect();
    assert!(
        projects.left() < 320.0 && projects.width() > 100.0,
        "Projects is not inside the left sidebar: {projects:?}"
    );
    assert!(
        heading.left() > projects.right(),
        "the welcome heading overlaps the sidebar: heading={heading:?} projects={projects:?}"
    );

    // No editor chrome behind the welcome screen.
    assert!(
        h.query_by_label("P").is_none() && h.query_by_label("B").is_none(),
        "tool window rail must not show on Welcome"
    );
    assert!(
        h.query_by_label("Build").is_none(),
        "Build toggle must not show on Welcome"
    );
    assert!(
        h.query_by_label("Open a file from the Project pane to start editing")
            .is_none(),
        "the editor placeholder should not show on the welcome screen"
    );
}

#[test]
fn welcome_import_from_vscode_tile_opens_the_wizard_without_a_project() {
    let root = scratch("welcome-vscode-tile");
    let user = root.join("Code").join("User");
    fs::create_dir_all(&user).unwrap();
    fs::write(
        user.join("settings.json"),
        "{\n  \"editor.fontSize\": 15,\n  \"editor.tabSize\": 3,\n  \"editor.wordWrap\": \"on\"\n}\n",
    )
    .unwrap();
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    assert!(studio.project.is_none());
    studio.restore_session = false;
    studio.recent_projects.clear();
    studio.vscode_import_path = user.display().to_string();
    let mut h = harness_for(studio);
    h.run();

    // The previously disabled Welcome tile must be enabled and open the
    // existing import wizard, with no project open and no VS Code install
    // detected through the environment (the user folder is supplied above).
    h.get_by_label("Import from VS Code").click();
    h.run();

    let studio = &h.state().studio;
    assert!(
        studio.vscode_import_open,
        "clicking the Welcome tile must open the Import from VS Code wizard"
    );
    assert!(
        studio.vscode_import_error.is_none(),
        "unexpected import error: {:?}",
        studio.vscode_import_error
    );
    let plan = studio
        .vscode_import_plan
        .as_ref()
        .expect("the wizard must preview the detected folder");
    assert_eq!(plan.settings.applied.len(), 2);
    assert!(
        h.query_by_label_contains("Settings: 2 mapped, 1 skipped")
            .is_some(),
        "the wizard preview is not shown after clicking the tile"
    );
    assert!(h.query_by_label("Detect").is_some());
    assert!(h.query_by_label("Preview").is_some());
    assert!(h.query_by_label("Apply selected").is_some());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn welcome_import_from_vscode_tile_keeps_manual_entry_when_folder_is_missing() {
    let root = scratch("welcome-vscode-missing");
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    assert!(studio.project.is_none());
    studio.restore_session = false;
    studio.recent_projects.clear();
    studio.vscode_import_path = root.join("missing-vscode-folder").display().to_string();
    let mut h = harness_for(studio);
    h.run();

    h.get_by_label("Import from VS Code").click();
    h.run();

    let studio = &h.state().studio;
    assert!(
        studio.vscode_import_open,
        "the wizard must open even when the VS Code folder is missing"
    );
    assert!(studio.vscode_import_plan.is_none());
    assert!(
        studio
            .vscode_import_error
            .as_deref()
            .is_some_and(|error| error.contains("not found")),
        "missing-folder error: {:?}",
        studio.vscode_import_error
    );
    assert!(h.query_by_label_contains("not found").is_some());
    assert!(h.query_by_label("Detect").is_some());
    assert!(h.query_by_label("Preview").is_some());
    assert!(h.query_by_label("Apply selected").is_some());

    // Cancel is safe: nothing is applied and the wizard closes.
    h.get_by_label("Close").click_accesskit();
    h.run();
    assert!(
        !h.state().studio.vscode_import_open,
        "Close must cancel the wizard without applying"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn launcher_defaults_to_welcome_and_opens_a_project_only_when_passed_one() {
    let bat = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("RustStudio.bat"))
        .expect("RustStudio.bat must exist at the project root");

    assert!(
        !bat.contains("fixtures"),
        "the launcher must not force the demo fixture; that bypassed Welcome"
    );

    // Single-instance guard: a running window is detected before building.
    assert!(
        bat.contains("tasklist") && bat.contains("findstr"),
        "the launcher must look for a running window"
    );
    assert!(
        bat.contains("already running"),
        "the launcher must explain why it refuses a second window"
    );

    // The build and the artifact are checked before anything starts.
    assert!(
        bat.contains("cargo build --release"),
        "the launcher must build the release window"
    );
    assert!(
        bat.contains("if errorlevel 1"),
        "a failed build must stop the launcher"
    );
    assert!(
        bat.contains("set \"RS_EXE="),
        "the window path must live in one quoted variable"
    );
    assert!(
        bat.contains("if not exist \"%RS_EXE%\""),
        "the launcher must verify the built executable exists"
    );

    // Exactly two launch lines: bare for Welcome, --open for a passed folder.
    let start_lines: Vec<&str> = bat
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("start "))
        .collect();
    assert_eq!(
        start_lines.len(),
        2,
        "unexpected launch lines: {start_lines:?}"
    );
    assert!(
        start_lines.contains(&"start \"\" \"%RS_EXE%\""),
        "the no-argument branch must start the window with no project: {start_lines:?}"
    );
    assert!(
        start_lines
            .iter()
            .any(|line| line.contains("--open \"%~1\"") && line.contains("\"%RS_EXE%\"")),
        "an explicit folder argument must still open that project: {start_lines:?}"
    );
}

#[test]
fn undo_in_one_tab_leaves_the_saved_file_clean_and_the_other_dirty() {
    let java =
        "package dev.rstudio.fixture;\n\npublic class MainActivity {\n    int value = 1;\n}\n";
    let xml = "<resources>\n    <string name=\"greeting\">one</string>\n</resources>\n";
    let root = project_with(
        "undo-two-files",
        &[("MainActivity.java", java), ("strings.xml", xml)],
    );
    let mut h = harness(&root);
    h.run();

    h.get_by_label("MainActivity.java").click();
    h.run();
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .set_text_value_accesskit("package dev.rstudio.fixture;\n\n// saved edit\npublic class MainActivity {\n    int value = 1;\n}\n");
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    h.run();
    let saved_java = h.state().studio.doc().unwrap().text.clone();
    assert!(!h.state().studio.doc().unwrap().dirty());

    // Duplicate the first line, then switch away and edit the XML file.
    let java_path = root.join("MainActivity.java");
    h.state_mut().studio.restore_editor = Some((java_path, 0, 0));
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::D);
    h.run();
    assert_ne!(h.state().studio.doc().unwrap().text, saved_java);

    h.get_by_label("strings.xml").click();
    h.run();
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .set_text_value_accesskit(
            "<resources>\n    <string name=\"greeting\">two</string>\n</resources>\n",
        );
    h.run();
    assert!(h.state().studio.doc().unwrap().dirty());

    // Back to Java, undo the duplicate through the keyboard.
    h.get_by_label("MainActivity.java").click();
    h.run();
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run();

    let java_doc = h.state().studio.doc().unwrap();
    assert_eq!(
        java_doc.text, saved_java,
        "undo did not revert the duplicate"
    );
    assert!(
        !java_doc.dirty(),
        "undoing back to the saved version must clear the dirty marker"
    );
    assert_eq!(
        h.state().studio.cursor,
        (1, 1),
        "undo must return the caret to where the edit started"
    );

    // The XML tab keeps its own history and its own unsaved change.
    h.get_by_label("strings.xml *").click();
    h.run();
    assert!(
        h.state().studio.doc().unwrap().dirty(),
        "the XML tab must still be dirty"
    );
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run();
    assert_eq!(
        h.state().studio.doc().unwrap().text,
        xml,
        "the XML tab's undo history must be its own"
    );
    assert!(!h.state().studio.doc().unwrap().dirty());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn ctrl_z_in_the_find_field_does_not_undo_the_file() {
    let root = project_with("undo-find-focus", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    h.get_by_label("a.txt").click();
    h.run();
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .set_text_value_accesskit("alpha edited");
    h.run();
    let edited = h.state().studio.doc().unwrap().text.clone();

    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    h.run();
    // Click into the Find field, then press Ctrl+Z there.
    h.get_by_role(egui::accesskit::Role::TextInput).click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run();

    assert_eq!(
        h.state().studio.doc().unwrap().text,
        edited,
        "Ctrl+Z while Find has focus must not undo the editor buffer"
    );

    let _ = fs::remove_dir_all(&root);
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
    assert_eq!(
        h.state().studio.doc().map(|d| d.file_name()),
        Some("b.txt".to_string())
    );

    h.get_by_label("Back").click();
    h.run();
    assert_eq!(
        h.state().studio.doc().map(|d| d.file_name()),
        Some("a.txt".to_string()),
        "Back did not return to the previous file"
    );

    h.get_by_label("Forward").click();
    h.run();
    assert_eq!(
        h.state().studio.doc().map(|d| d.file_name()),
        Some("b.txt".to_string())
    );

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
        h.query_by_label(
            "No devices attached. Connect a device or start an emulator, then press Start."
        )
        .is_some(),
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
    let source =
        "class MainActivity {\n    void onCreate() {\n    }\n\n    void onStart() {\n    }\n}\n";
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

#[test]
fn close_project_asks_about_dirty_tabs_and_returns_to_welcome() {
    let root = project_with("close-project-ui", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    h.get_by_label("a.txt").click();
    h.run();
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .set_text_value_accesskit("alpha edited");
    h.run();

    h.state_mut().studio.request_close_project();
    h.run();
    assert!(
        h.query_by_label("Save changes before closing the project?")
            .is_some(),
        "Close Project must prompt for dirty tabs"
    );

    h.get_by_label("Cancel").click();
    h.run();
    assert!(
        h.state().studio.project.is_some(),
        "Cancel must keep the project open"
    );
    assert!(h.query_by_label("Welcome to Rust Studio").is_none());

    h.state_mut().studio.request_close_project();
    h.run();
    h.get_by_label("Discard changes").click();
    h.run();

    assert!(h.state().studio.project.is_none(), "project did not close");
    assert!(
        h.query_by_label("Welcome to Rust Studio").is_some(),
        "Welcome must come back after Close Project"
    );
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "alpha");
    assert!(
        h.state().studio.recent_projects.iter().any(|p| p == &root),
        "recent project history must survive closing the project"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn toolbar_home_saves_dirty_tabs_and_returns_to_welcome() {
    let root = project_with("home-button-ui", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    h.get_by_label("a.txt").click();
    h.run();
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .set_text_value_accesskit("alpha edited");
    h.run();

    // The Home button lives in the editor toolbar.
    h.get_by_label("Home").click();
    h.run();

    assert!(
        h.state().studio.project.is_none(),
        "Home did not close the project"
    );
    assert!(
        h.query_by_label("Welcome to Rust Studio").is_some(),
        "Welcome must come back after Home"
    );
    // Home saves the dirty buffer automatically (no Discard prompt).
    assert_eq!(
        fs::read_to_string(root.join("a.txt")).unwrap(),
        "alpha edited"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn back_returns_to_the_caret_remembered_for_that_tab() {
    let source = "class A {\n  int a;\n  int b;\n  int c;\n}\n";
    let root = project_with("nav-caret", &[("A.java", source), ("b.txt", "beta")]);
    let mut h = harness(&root);
    h.run();
    h.get_by_label("A.java").click();
    h.run();

    // Land on line 3, then leave the file.
    let path = root.join("A.java");
    let offset = rstudio::studio::offset_of(source, 3, 1);
    h.state_mut().studio.restore_editor = Some((path, offset, offset));
    h.run();
    assert_eq!(h.state().studio.cursor.0, 3);

    h.get_by_label("b.txt").click();
    h.run();
    h.get_by_label("Back").click();
    h.run();
    assert_eq!(
        h.state().studio.cursor.0,
        3,
        "Back must return to the recorded caret line"
    );
    assert_eq!(
        h.state().studio.doc().map(|d| d.file_name()),
        Some("A.java".to_string())
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn redo_after_undo_marks_the_saved_buffer_dirty_again() {
    let root = project_with("redo-dirty", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    h.get_by_label("a.txt").click();
    h.run();

    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .set_text_value_accesskit("alpha B");
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    h.run();
    assert!(!h.state().studio.doc().unwrap().dirty());

    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .set_text_value_accesskit("alpha B C");
    h.run();
    assert!(h.state().studio.doc().unwrap().dirty());

    assert!(h.state_mut().studio.undo(), "nothing to undo");
    h.run();
    assert_eq!(h.state().studio.doc().unwrap().text, "alpha B");
    assert!(
        !h.state().studio.doc().unwrap().dirty(),
        "undoing to the saved text must clear the dirty marker"
    );

    assert!(h.state_mut().studio.redo(), "nothing to redo");
    h.run();
    assert_eq!(h.state().studio.doc().unwrap().text, "alpha B C");
    assert!(
        h.state().studio.doc().unwrap().dirty(),
        "redoing away from the saved text must be dirty"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn synced_model_populates_configurations_and_the_run_target() {
    use rstudio::sync::{ProjectModel, Variant};

    let root = project_with("sync-apply", &[("settings.gradle.kts", "")]);
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.load_project(&root);

    // Unsynced: no fixture fallback, and Run explains what to do.
    assert!(studio.configs.is_empty());
    let error = studio.task().unwrap_err();
    assert!(error.contains("Sync"), "unexpected error: {error}");

    studio.apply_sync(ProjectModel {
        gradle: "9.5.0".to_string(),
        agp: Some("9.3.1".to_string()),
        library_modules: vec!["shared".to_string()],
        variants: vec![
            Variant {
                module_path: ":mobile".to_string(),
                module_name: "mobile".to_string(),
                module_dir: PathBuf::from("products/android-client"),
                name: "demoDebug".to_string(),
                build_type: "debug".to_string(),
                flavors: vec!["demo".to_string()],
                application_id: "com.example.mobile.demo".to_string(),
                resource_dirs: Vec::new(),
                java_dirs: Vec::new(),
                manifests: Vec::new(),
            },
            Variant {
                module_path: ":mobile".to_string(),
                module_name: "mobile".to_string(),
                module_dir: PathBuf::from("products/android-client"),
                name: "fullDebug".to_string(),
                build_type: "debug".to_string(),
                flavors: vec!["full".to_string()],
                application_id: "com.example.mobile.full".to_string(),
                resource_dirs: Vec::new(),
                java_dirs: Vec::new(),
                manifests: Vec::new(),
            },
        ],
    });

    assert_eq!(
        studio.configs.len(),
        2,
        "only application variants become Run configurations"
    );
    assert_eq!(studio.task_label(), "mobile · demoDebug");
    assert_eq!(studio.task().unwrap(), ":mobile:assembleDemoDebug");
    assert_eq!(
        studio.module_dir().unwrap(),
        PathBuf::from("products/android-client"),
        "the real module directory must be handed to the build runner"
    );
    assert_eq!(studio.configs[1].application_id, "com.example.mobile.full");
    assert!(matches!(studio.sync, SyncState::Ready { .. }));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn android_view_and_ctrl_b_follow_the_selected_variant() {
    use rstudio::sync::{ProjectModel, Variant};

    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("variants-app");
    let dir = project.join("products").join("client");
    let make = |name: &str, flavor: &str, id: &str| Variant {
        module_path: ":mobile".to_string(),
        module_name: "mobile".to_string(),
        module_dir: dir.clone(),
        name: name.to_string(),
        build_type: "debug".to_string(),
        flavors: vec![flavor.to_string()],
        application_id: id.to_string(),
        resource_dirs: vec![
            dir.join("src/debug/res"),
            dir.join(format!("src/{flavor}/res")),
            dir.join("src/main/res"),
        ],
        java_dirs: vec![dir.join("src/main/java")],
        manifests: vec![dir.join("src/main/AndroidManifest.xml")],
    };
    let model = ProjectModel {
        gradle: "9.5.0".to_string(),
        agp: Some("9.3.1".to_string()),
        variants: vec![
            make("freeDebug", "free", "com.example.variants.free"),
            make("proDebug", "pro", "com.example.variants.pro"),
        ],
        library_modules: vec![],
    };
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.load_project(&project);
    studio.apply_sync(model);
    let mut h = harness_for(studio);
    h.run();

    assert!(h.query_by_label("mobile · freeDebug").is_some());
    h.get_by_label("Android").click();
    h.run();
    assert_eq!(
        h.state().studio.project_view,
        rstudio::studio::ProjectView::Android
    );
    for label in [
        "v manifests",
        "v layout",
        "v values",
        "v com.example.variants",
    ] {
        assert!(
            h.query_by_label(label).is_some(),
            "Android view is missing {label}"
        );
    }
    assert!(
        h.query_by_label("settings.gradle.kts").is_none(),
        "Android view must not just repeat the filesystem tree"
    );

    h.get_by_label("activity_main.xml").click();
    h.run();
    let layout = dir.join("src/main/res/layout/activity_main.xml");
    assert_eq!(
        h.state().studio.doc().map(|d| d.path.clone()),
        Some(layout.clone())
    );

    let offset = h
        .state()
        .studio
        .doc()
        .unwrap()
        .text
        .find("@string/app_name")
        .unwrap()
        + 4;
    h.state_mut().studio.restore_editor = Some((layout.clone(), offset, offset));
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::B);
    h.run();
    assert!(
        h.state()
            .studio
            .doc()
            .unwrap()
            .path
            .ends_with(Path::new("src/free/res/values/overlay.xml")),
        "Go to Declaration did not open the free declaration"
    );

    h.state_mut().studio.selected_config = 1;
    h.state_mut().studio.request_file(&layout);
    h.run();
    h.state_mut().studio.restore_editor = Some((layout.clone(), offset, offset));
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::B);
    h.run();
    let doc = h.state().studio.doc().unwrap();
    assert!(
        doc.path
            .ends_with(Path::new("src/pro/res/values/overlay.xml")),
        "Ctrl+B did not follow the pro variant: {:?}",
        doc.path
    );
    let selected: String = {
        let start = doc.caret.min(doc.anchor);
        let end = doc.caret.max(doc.anchor);
        doc.text.chars().skip(start).take(end - start).collect()
    };
    assert_eq!(selected, "app_name");

    h.get_by_label("Project").click();
    h.run();
    assert!(
        h.query_by_label("settings.gradle.kts").is_some(),
        "filesystem view must still be available"
    );
}

#[test]
fn ambiguous_declarations_show_a_chooser_that_opens_the_picked_file() {
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("variants-app");
    let overlay = project.join("products/client/src/free/res/values/overlay.xml");
    let text = std::fs::read_to_string(&overlay).unwrap();
    let declarations = rstudio::resources::parse_declarations(&overlay, &text, false);
    assert_eq!(declarations.len(), 1);

    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.load_project(&project);
    studio.declaration_candidates = declarations;
    studio.declaration_candidates_open = true;
    let mut h = harness_for(studio);
    h.run();

    let label = format!("{}:2", overlay.display());
    assert!(h.query_by_label("Choose declaration").is_some());
    h.get_by_label(&label).click();
    h.run();
    assert!(!h.state().studio.declaration_candidates_open);
    assert_eq!(
        h.state().studio.doc().map(|d| d.path.clone()),
        Some(overlay)
    );
    let doc = h.state().studio.doc().unwrap();
    let start = doc.caret.min(doc.anchor);
    let end = doc.caret.max(doc.anchor);
    let selected: String = doc.text.chars().skip(start).take(end - start).collect();
    assert_eq!(selected, "app_name");
}

#[test]
fn find_in_files_groups_results_and_enter_opens_the_exact_match() {
    let root = project_with(
        "find-in-files-ui",
        &[
            ("src/Saved.java", "// needleSaved\nclass Saved {}\n"),
            ("src/Buffer.java", "// needleOnDisk\n"),
            ("build/Generated.java", "// needleBuild\n"),
        ],
    );
    let mut h = harness(&root);
    h.run();
    h.get_by_label("Buffer.java").click();
    h.run();
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .set_text_value_accesskit("// héllo wörld needleUnsaved\n");
    h.run();
    assert!(h.state().studio.doc().unwrap().dirty());

    h.key_press_modifiers(
        egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
        egui::Key::F,
    );
    h.run();
    assert!(
        h.state().studio.find_in_files.open,
        "Ctrl+Shift+F did not open Find in Files"
    );
    assert!(h.query_by_label("Find in Files").is_some());

    {
        let field = h
            .get_all_by_role(egui::accesskit::Role::TextInput)
            .next()
            .expect("find query field");
        field.set_text_value_accesskit("needle");
    }
    h.run();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h.state().studio.find_in_files.searching && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run();
    }
    h.run();
    assert_eq!(
        h.state().studio.find_in_files.total_matches(),
        2,
        "saved + unsaved hits, build/ excluded"
    );
    assert!(h.query_by_label("src/Buffer.java").is_some());
    assert!(h.query_by_label("src/Saved.java").is_some());
    assert!(
        h.query_by_label("build/Generated.java").is_none(),
        "generated directory leaked into results"
    );
    let rows = h.query_all_by_label_contains("needle");
    assert_eq!(rows.count(), 2, "each matching line needs one result row");

    h.key_press(egui::Key::ArrowDown);
    h.run();
    assert_eq!(h.state().studio.find_in_files.selected, 1);
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(
        !h.state().studio.find_in_files.open,
        "Enter must close the dialog"
    );
    assert_eq!(
        h.state().studio.doc().map(|d| d.file_name()),
        Some("Saved.java".to_string())
    );
    let doc = h.state().studio.doc().unwrap();
    let start = doc.caret.min(doc.anchor);
    let end = doc.caret.max(doc.anchor);
    let selected: String = doc.text.chars().skip(start).take(end - start).collect();
    assert_eq!(selected, "needle");

    h.get_by_label("Back").click();
    h.run();
    assert_eq!(
        h.state().studio.doc().map(|d| d.file_name()),
        Some("Buffer.java".to_string()),
        "Back must return to the original buffer"
    );

    h.key_press_modifiers(
        egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
        egui::Key::F,
    );
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(
        !h.state().studio.find_in_files.open,
        "Escape must dismiss the dialog"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn occurrence_counter_highlights_only_the_caret_symbol() {
    let kotlin = "\
class Widget {
    val value = 0
    fun set(value: Int) {
        println(value)
    }
}
";
    let root = project_with("highlight-scope", &[("Widget.kt", kotlin)]);
    let mut h = harness(&root);
    h.run();
    h.get_by_label("Widget.kt").click();
    h.run();

    let path = root.join("Widget.kt");
    let text = h.state().studio.doc().unwrap().text.clone();
    let byte = text.find("fun set(value").unwrap() + "fun set(".len();
    let caret = text[..byte].chars().count();
    h.state_mut().studio.restore_editor = Some((path, caret, caret));
    h.run();
    // The status bar draws before the editor applies the restored caret, so
    // one more frame is needed before the counter reflects it.
    h.run();

    let doc = h.state().studio.doc().unwrap();
    assert_eq!(doc.caret, caret, "the caret was not restored");
    let hits = rstudio::selectionhighlight::symbol_usages(&doc.text, doc.caret);
    assert_eq!(hits.len(), 2, "scope-aware usages of the parameter");

    // The parameter shadows the member property, so only the parameter and
    // its use count. Whole-word matching would report 3 occurrences.
    assert!(
        h.query_by_label("2 occurrences").is_some(),
        "the counter must follow the parameter, not every same-spelled word"
    );
    assert!(
        h.query_by_label("3 occurrences").is_none(),
        "the member property leaked into the parameter's highlight"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn color_picker_apply_writes_the_color_as_one_undo_step() {
    let root = project_with(
        "color-picker",
        &[("src/Main.kt", "val color = #80123456\n")],
    );
    let file = root.join("src/Main.kt");
    let mut h = harness(&root);
    h.run();
    h.state_mut().studio.request_file(&file);
    h.run();

    // Select the ARGB literal and apply a picked color over it.
    let text = h.state().studio.doc().unwrap().text.clone();
    let start = text.find('#').unwrap();
    let end = start + "#80123456".len();
    h.state_mut().studio.restore_editor = Some((file.clone(), end, start));
    h.run();
    h.state_mut().studio.color_hex = "#F27B72".to_string();
    h.state_mut().studio.color_picker_open = true;
    h.run();
    h.get_by_label("Apply").click();
    h.run();

    // Alpha is preserved, RGB comes from the picker, and the dialog closes.
    assert_eq!(
        h.state().studio.doc().unwrap().text,
        "val color = #80F27B72\n"
    );
    assert!(!h.state().studio.color_picker_open);

    // The whole replacement is one undo step.
    h.state_mut().studio.doc_mut().unwrap().undo();
    assert_eq!(
        h.state().studio.doc().unwrap().text,
        "val color = #80123456\n"
    );

    // With no selection the color is inserted at the caret.
    let end = h.state().studio.doc().unwrap().text.chars().count();
    h.state_mut().studio.restore_editor = Some((file, end, end));
    h.run();
    h.state_mut().studio.color_hex = "#589DF6".to_string();
    h.state_mut().studio.color_picker_open = true;
    h.run();
    h.get_by_label("Apply").click();
    h.run();
    assert_eq!(
        h.state().studio.doc().unwrap().text,
        "val color = #80123456\n#589DF6"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn class_search_offers_generated_classes() {
    let root = project_with(
        "class-search-generated",
        &[
            ("app/src/main/kotlin/dev/rstudio/Hand.kt", "class Hand {}\n"),
            (
                "build/generated/kotlin/com/example/GeneratedWidget.kt",
                "class GeneratedWidget {}\n",
            ),
        ],
    );
    let mut h = harness(&root);
    h.run();
    h.state_mut().studio.open_class_search();
    h.run();
    assert!(h.query_by_label("Go to Class").is_some());

    h.get_all_by_role(egui::accesskit::Role::TextInput)
        .next()
        .expect("class search field")
        .set_text_value_accesskit("GeneratedWidget");
    h.run();

    // The class exists only under build/generated/kotlin, which the symbol
    // index skips; the generated row comes from the source-root model.
    h.get_by_label_contains("(generated)").click();
    h.run();
    assert_eq!(
        h.state().studio.doc().map(|doc| doc.file_name()),
        Some("GeneratedWidget.kt".to_string())
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn resource_browser_previews_vector_drawables_and_falls_back() {
    let root = project_with(
        "resource-browser-preview",
        &[
            (
                "res/drawable/ic_box.xml",
                r#"<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:viewportWidth="24" android:viewportHeight="24">
    <path android:pathData="M0,0 L10,10"/>
    <path android:pathData="M10,10 L20,20"/>
</vector>
"#,
            ),
            (
                "res/drawable/shape.xml",
                r##"<shape xmlns:android="http://schemas.android.com/apk/res/android">
    <solid android:color="#FF0000"/>
</shape>
"##,
            ),
        ],
    );
    let drawable = root.join("res/drawable/ic_box.xml");
    let shape = root.join("res/drawable/shape.xml");
    let mut h = harness(&root);
    h.state_mut().studio.browser_resources = vec![
        rstudio::resourcebrowser::Resource {
            kind: "drawable".to_string(),
            name: "ic_box".to_string(),
            qualifier: String::new(),
            path: drawable.display().to_string(),
            line: 1,
        },
        rstudio::resourcebrowser::Resource {
            kind: "drawable".to_string(),
            name: "shape".to_string(),
            qualifier: String::new(),
            path: shape.display().to_string(),
            line: 1,
        },
    ];
    h.state_mut().studio.resource_browser_open = true;
    h.run();

    h.get_by_label("ic_box").click();
    h.run();

    // The preview pane shows the summary and the vector path lines.
    assert!(h.query_by_label_contains("vector 24x24").is_some());
    assert!(h.query_by_label("viewport: 24x24").is_some());
    assert!(h.query_by_label_contains("path 1: M0,0 L10,10").is_some());
    // Opening the source on click still works.
    assert_eq!(
        h.state().studio.doc().map(|doc| doc.file_name()),
        Some("ic_box.xml".to_string())
    );

    // A drawable with no preview falls back to source-only: the pane is gone
    // but the file still opens.
    h.get_by_label("shape").click();
    h.run();
    assert!(h.query_by_label_contains("vector 24x24").is_none());
    assert_eq!(
        h.state().studio.doc().map(|doc| doc.file_name()),
        Some("shape.xml".to_string())
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn compose_animation_dialog_scrubs_with_the_position_slider() {
    let root = project_with("compose-anim-scrub", &[("src/Anim.kt", "")]);
    let mut h = harness(&root);
    h.state_mut().studio.compose_animations = vec![rstudio::composeanim::Animation {
        name: "alpha".to_string(),
        duration_ms: 1000,
        keyframes: vec![
            rstudio::composeanim::Keyframe {
                at_ms: 0,
                value: 0.0,
            },
            rstudio::composeanim::Keyframe {
                at_ms: 1000,
                value: 1.0,
            },
        ],
    }];
    h.state_mut().studio.compose_animations_open = true;
    h.run();

    // Start: the marked timeline and the frame beside it.
    assert!(h.query_by_label_contains("alpha 1000ms").is_some());
    assert!(h.query_by_label_contains("0 ms  linear 0.000").is_some());

    // Halfway through the 1 s animation.
    h.get_by_role(egui::accesskit::Role::Slider)
        .set_value_accesskit(0.5);
    h.run();
    assert!(h.query_by_label_contains("500 ms  linear 0.500").is_some());

    // Positions past the end are clamped.
    h.get_by_role(egui::accesskit::Role::Slider)
        .set_value_accesskit(2.0);
    h.run();
    assert!(h.query_by_label_contains("1000 ms  linear 1.000").is_some());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn compose_preview_delivers_typed_state_values() {
    let root = project_with("compose-state-typing", &[("src/Home.kt", "")]);
    let mut h = harness(&root);
    h.state_mut().studio.compose_preview_open = true;
    h.state_mut().studio.compose_targets = vec![rstudio::composepreview::PreviewTarget {
        function: "Home".to_string(),
        path: root.join("src/Home.kt").display().to_string(),
        line: 1,
        annotation: rstudio::composepreview::PreviewAnnotation {
            name: "@Preview".to_string(),
            params: Vec::new(),
        },
    }];
    h.state_mut().studio.compose_selected = Some(0);
    h.state_mut().studio.compose_states = vec![rstudio::composeinteract::StateSnapshot {
        name: "query".to_string(),
        value: String::new(),
    }];
    h.run();

    // Typing in the state field and setting it delivers a value gesture.
    let field = h.get_by_role(egui::accesskit::Role::TextInput);
    field.click();
    field.type_text("hello");
    h.run();
    h.get_by_label("Set value").click();
    h.run();

    assert_eq!(h.state().studio.compose_states[0].value, "hello");
    assert_eq!(h.state().studio.compose_recompositions, 1);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn translations_dialog_lists_missing_keys_for_the_filtered_locale() {
    let root = project_with("translations-missing", &[("src/Main.kt", "")]);
    let mut h = harness(&root);
    h.state_mut().studio.translation_table = vec![
        rstudio::translations::KeyRow {
            key: "app_name".to_string(),
            values: vec![
                (String::new(), "Demo".to_string()),
                ("de".to_string(), "Demo DE".to_string()),
            ],
        },
        rstudio::translations::KeyRow {
            key: "title".to_string(),
            values: vec![
                (String::new(), "Hello".to_string()),
                ("de".to_string(), String::new()),
            ],
        },
        rstudio::translations::KeyRow {
            key: "orphan".to_string(),
            values: vec![("de".to_string(), "Waisen".to_string())],
        },
    ];
    h.state_mut().studio.translations_open = true;
    h.run();

    // No filter: the default locale is listed key by key with existing values.
    assert!(h
        .query_by_label_contains("Missing 1 key(s) for default")
        .is_some());
    assert!(h.query_by_label("orphan  de=Waisen").is_some());
    assert!(h.query_by_label("title  default=Hello").is_none());

    // Filtering to `de` switches the list to that locale.
    h.state_mut().studio.translation_filter = "de".to_string();
    h.run();
    assert!(h
        .query_by_label_contains("Missing 1 key(s) for de")
        .is_some());
    assert!(h.query_by_label("title  default=Hello").is_some());
    assert!(h.query_by_label("orphan  de=Waisen").is_none());
    // The default column stays visible next to the filtered language.
    let column_values: Vec<String> = h
        .get_all_by_role(egui::accesskit::Role::TextInput)
        .filter_map(|node| node.value())
        .collect();
    assert_eq!(
        column_values
            .iter()
            .filter(|value| value.as_str() == "Demo")
            .count(),
        1,
        "default column hidden by the locale filter: {column_values:?}"
    );
    assert_eq!(
        column_values
            .iter()
            .filter(|value| value.as_str() == "Demo DE")
            .count(),
        1
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn agp_upgrade_dialog_applies_only_checked_rows() {
    let root = project_with(
        "agp-upgrade-checkboxes",
        &[
            (
                "app/build.gradle.kts",
                "plugins {\n    id(\"com.android.application\") version \"8.2.0\"\n}\n",
            ),
            (
                "feature/build.gradle.kts",
                "plugins {\n    id(\"com.android.library\") version \"8.2.0\"\n}\n",
            ),
        ],
    );
    let app = root.join("app/build.gradle.kts");
    let feature = root.join("feature/build.gradle.kts");

    let mut h = harness(&root);
    h.state_mut().studio.open_agp_upgrade();
    h.run();

    // Locate the two planned edits in the real plan.
    let app_index = h
        .state()
        .studio
        .agp_plan
        .iter()
        .position(|edit| std::path::Path::new(&edit.path) == app.as_path())
        .expect("app edit in plan");
    let feature_index = h
        .state()
        .studio
        .agp_plan
        .iter()
        .position(|edit| std::path::Path::new(&edit.path) == feature.as_path())
        .expect("feature edit in plan");
    assert_ne!(app_index, feature_index);

    // Uncheck the app row, then apply with the dialog's Upgrade action.
    h.get_by_label(&format!("edit {}", app_index + 1)).click();
    h.run();
    assert!(!h.state().studio.agp_upgrade_selected[app_index]);
    assert!(h.state().studio.agp_upgrade_selected[feature_index]);
    h.get_by_label("Upgrade").click();
    h.run();

    assert!(
        !h.state().studio.agp_upgrade_open,
        "dialog still open, banner: {:?}",
        h.state().studio.banner
    );
    let app_after = fs::read_to_string(&app).unwrap();
    assert!(
        app_after.contains("8.2.0"),
        "unchecked row changed: {app_after}"
    );
    let latest = rstudio::agpupgrade::latest_known().raw;
    let feature_after = fs::read_to_string(&feature).unwrap();
    assert!(
        feature_after.contains(&latest),
        "checked row not applied ({latest}): {feature_after}"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn gradle_jdk_dialog_applies_the_selected_installation() {
    let root = project_with("gradle-jdk-choice", &[("src/Main.kt", "")]);
    let first = "C:\\Program Files\\Java\\jdk-17";
    let second = "C:\\Program Files\\Java\\jdk-21";

    let mut h = harness(&root);
    h.state_mut().studio.gradle_jdk_choice = Some(rstudio::gradlejdk::JdkChoice {
        source: "JAVA_HOME".to_string(),
        path: first.to_string(),
    });
    h.state_mut().studio.gradle_jdk_options = vec![
        rstudio::gradlejdk::JdkOption {
            path: first.to_string(),
            current: true,
        },
        rstudio::gradlejdk::JdkOption {
            path: second.to_string(),
            current: false,
        },
    ];
    h.state_mut().studio.gradle_jdk_chosen = first.to_string();
    h.state_mut().studio.gradle_jdk_open = true;
    h.run();

    // The selector marks the current installation and offers the other one.
    h.get_by_label("Gradle JDK selector").click();
    h.run();
    assert!(
        h.query_by_label(&format!("{first}  (current)")).is_some(),
        "current JDK not marked"
    );
    h.get_by_label(second).click();
    h.run();
    assert_eq!(h.state().studio.gradle_jdk_chosen, second);

    h.get_by_label("Apply").click();
    h.run();
    let properties = fs::read_to_string(root.join("gradle.properties")).unwrap();
    assert!(
        properties.contains(&format!("org.gradle.java.home={second}")),
        "{properties}"
    );
    match &h.state().studio.banner {
        Some(rstudio::studio::Banner::Info(message)) => {
            assert!(message.contains(second), "{message}");
        }
        other => panic!("expected info banner, got {other:?}"),
    }

    // "Clear (use JAVA_HOME)" removes the pin again.
    h.get_by_label("Gradle JDK selector").click();
    h.run();
    h.get_by_label("Clear (use JAVA_HOME)").click();
    h.run();
    h.get_by_label("Apply").click();
    h.run();
    let properties = fs::read_to_string(root.join("gradle.properties")).unwrap();
    assert!(!properties.contains("org.gradle.java.home"), "{properties}");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn edit_configurations_persists_named_run_configurations() {
    let root = project_with("run-configurations", &[("src/Main.kt", "")]);
    let mut h = harness(&root);
    h.state_mut().studio.configs = vec![
        RunConfig {
            label: "mobile · demoDebug".to_string(),
            task: ":mobile:assembleDemoDebug".to_string(),
            module: ":mobile".to_string(),
            variant: "demoDebug".to_string(),
            module_dir: PathBuf::from("mobile"),
            application_id: "com.example.demo".to_string(),
            plugin_run: None,
        },
        RunConfig {
            label: "wear · debug".to_string(),
            task: ":wear:assembleDebug".to_string(),
            module: ":wear".to_string(),
            variant: "debug".to_string(),
            module_dir: PathBuf::from("wear"),
            application_id: "com.example.wear".to_string(),
            plugin_run: None,
        },
    ];
    h.state_mut().studio.selected_config = 1;
    h.state_mut().studio.launch_activity_name = ".MainActivity".to_string();
    h.state_mut().studio.selected_device = Some("emulator-5554".to_string());
    h.state_mut().studio.edit_configs_open = true;
    h.run();

    // Edit the selected (wear) configuration through the dialog fields.
    h.get_by_label("Activity")
        .set_text_value_accesskit("com.example.wear/.WearActivity");
    h.run();
    h.get_by_label("Wait for debugger").click();
    h.run();
    h.get_by_label("Save configurations").click();
    h.run();

    let path = root.join(".idea/runConfigurations.json");
    let json = fs::read_to_string(&path).unwrap();
    let store = rstudio::runconfigurations::ConfigurationStore::from_json(&json).unwrap();
    assert_eq!(store.configurations.len(), 2);
    let wear = &store.configurations[1];
    assert_eq!(wear.name, "wear · debug");
    assert_eq!(wear.module, ":wear");
    assert_eq!(wear.task, ":wear:assembleDebug");
    assert_eq!(
        wear.activity.as_deref(),
        Some("com.example.wear/.WearActivity")
    );
    assert_eq!(wear.device_serial.as_deref(), Some("emulator-5554"));
    assert!(wear.debug);
    assert!(!wear.cold_boot);

    // The selected configuration drives the existing run fields.
    assert_eq!(
        h.state().studio.launch_activity_name,
        "com.example.wear/.WearActivity"
    );
    assert_eq!(h.state().studio.selected_config, 1);
    assert!(!h.state().studio.use_custom);
    match &h.state().studio.banner {
        Some(rstudio::studio::Banner::Info(message)) => {
            assert!(message.contains("runConfigurations.json"), "{message}");
        }
        other => panic!("expected info banner, got {other:?}"),
    }

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn design_panel_previews_with_project_theme_and_device_density() {
    let root = project_with(
        "layout-preview-config",
        &[
            (
                "app/src/main/res/values/styles.xml",
                "<resources>\n  <style name=\"AppTheme\">\n    <item name=\"colorPrimary\">#336699</item>\n  </style>\n</resources>\n",
            ),
            (
                "app/src/main/res/layout/activity_main.xml",
                "<LinearLayout xmlns:android=\"http://schemas.android.com/apk/res/android\"\n    android:layout_width=\"match_parent\"\n    android:layout_height=\"match_parent\">\n    <TextView android:layout_width=\"wrap_content\" android:layout_height=\"wrap_content\" android:text=\"Hi\" />\n</LinearLayout>\n",
            ),
        ],
    );
    let mut h = harness(&root);
    h.run();
    h.get_by_label("activity_main.xml").click();
    h.run();
    h.state_mut().studio.layout_mode = rstudio::studio::LayoutMode::Design;
    h.state_mut().studio.preview_theme = "AppTheme".to_string();
    h.run();

    // The project theme turns on the configured preview: the device's pixel
    // size and density plus the resolved theme values are named.
    assert!(
        h.query_by_label_contains("theme value(s)").is_some(),
        "configured preview not used"
    );
    assert!(h.query_by_label_contains("420 dpi").is_some());
    assert!(h.query_by_label_contains("1080x2400 px").is_some());

    // No selected theme and no resolvable resources: fall back to the plain
    // preview, which has no configuration line.
    h.state_mut().studio.preview_theme = String::new();
    h.run();
    assert!(h.query_by_label_contains("theme value(s)").is_none());
    assert!(h.query_by_label_contains("420 dpi").is_none());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn device_tools_snapshot_result_and_refusal_are_shown() {
    let root = project_with("snapshot-dialog", &[("src/Main.kt", "")]);
    let mut h = harness(&root);
    h.state_mut().studio.device_tools_open = true;
    h.state_mut().studio.selected_device = Some("emulator-5554".to_string());
    h.state_mut().studio.snapshot_avd = "Pixel_10a".to_string();
    h.state_mut().studio.snapshot_name = String::new();
    h.state_mut().studio.snapshot_result = Some(rstudio::emulatorsnapshot::SnapshotResult {
        action: rstudio::emulatorsnapshot::SnapshotAction::Save,
        name: "quickboot".to_string(),
        success: false,
        message: "Could not save quickboot: disk full".to_string(),
    });
    h.run();

    h.get_by_label("Snapshots").scroll_to_me();
    h.run();
    h.get_by_label("Snapshots").click();
    h.run();
    assert!(h
        .query_by_label_contains("Could not save quickboot")
        .is_some());

    // An empty name is refused before any adb call.
    h.get_by_label("Save snapshot").click();
    h.run();
    match &h.state().studio.banner {
        Some(rstudio::studio::Banner::Error(message)) => {
            assert!(message.contains("snapshot name"), "{message}");
        }
        other => panic!("expected error banner, got {other:?}"),
    }

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_results_chooser_reopens_an_exported_run() {
    let root = project_with("test-results-reopen", &[("app/src/Main.kt", "")]);
    let mut h = harness(&root);
    h.state_mut().studio.configs = vec![RunConfig {
        label: "app · debug".to_string(),
        task: ":app:assembleDebug".to_string(),
        module: ":app".to_string(),
        variant: "debug".to_string(),
        module_dir: root.join("app"),
        application_id: "com.example".to_string(),
        plugin_run: None,
    }];
    h.state_mut().studio.selected_config = 0;
    let reports = root.join("app/build/test-results");
    fs::create_dir_all(&reports).unwrap();
    fs::write(
        reports.join("TEST-MainTest.xml"),
        "<testsuite name=\"com.example.MainTest\" tests=\"2\" failures=\"1\" skipped=\"0\" time=\"0.2\">\n  <testcase classname=\"com.example.MainTest\" name=\"adds\" time=\"0.1\"/>\n  <testcase classname=\"com.example.MainTest\" name=\"fails\" time=\"0.1\"><failure message=\"boom\">at com.example.MainTest.fails(MainTest.kt:12)</failure></testcase>\n</testsuite>\n",
    )
    .unwrap();
    h.state_mut().studio.show_build = true;
    h.state_mut().studio.build_tab = BuildTab::TestResults;
    h.run();

    h.get_by_label("TEST-MainTest.xml").click();
    h.run();
    // The chooser value is stored at the end of the click frame, so the
    // Reopen button updates one frame later.
    h.run();
    assert!(
        h.query_by_label_contains("Selected report: TEST-MainTest.xml")
            .is_some(),
        "the report row click did not stick"
    );
    h.get_by_label("Reopen").click();
    h.run();

    assert_eq!(
        h.state().studio.test_suites.len(),
        1,
        "error: {:?}, banner: {:?}",
        h.state().studio.test_results_error,
        h.state().studio.banner
    );
    assert!(h
        .query_by_label_contains("Reopened: 1 passed, 1 failed, 0 skipped")
        .is_some());
    assert!(
        h.query_all_by_label_contains("MainTest.fails").count() >= 1,
        "the failure row is not listed"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn apk_analyzer_shows_component_groups_and_size_columns() {
    let root = project_with("apk-analyzer-groups", &[("src/Main.kt", "")]);
    let mut h = harness(&root);
    h.state_mut().studio.apk_entries = vec![
        rstudio::apkentries::ApkEntry {
            name: "classes.dex".to_string(),
            compressed: 100,
            uncompressed: 200,
        },
        rstudio::apkentries::ApkEntry {
            name: "res/layout/main.xml".to_string(),
            compressed: 50,
            uncompressed: 100,
        },
    ];
    h.state_mut().studio.apk_analyzer_open = true;
    h.run();

    // One aggregate line per component (read-only dialog: no action to click).
    assert_eq!(h.query_all_by_label_contains("in APK").count(), 2);
    assert!(h.query_by_label_contains("classes.dex").is_some());
    // Compressed and raw columns are both painted.
    let column = |text: &str| format!("{:>12}", text);
    assert_eq!(h.query_all_by_label(&column("200 B")).count(), 1);
    assert_eq!(h.query_all_by_label(&column("100 B")).count(), 2);
    assert_eq!(h.query_all_by_label(&column("50 B")).count(), 1);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn markdown_preview_opens_local_links() {
    let root = project_with(
        "markdown-links",
        &[
            ("README.md", "# Docs\n\nSee [guide](guide.md).\n"),
            ("guide.md", "# Guide\n"),
        ],
    );
    let readme = root.join("README.md");
    let mut h = harness(&root);
    h.run();
    h.state_mut().studio.request_file(&readme);
    h.state_mut().studio.markdown_preview_open = true;
    h.run();

    h.get_by_label_contains("guide -> ").click();
    h.run();
    assert_eq!(
        h.state().studio.doc().map(|doc| doc.file_name()),
        Some("guide.md".to_string())
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn audited_widgets_expose_accessible_names() {
    let root = project_with(
        "a11y-names",
        &[
            ("src/Color.kt", "val brand = 0xFF336699\n"),
            (
                "res/layout/activity_main.xml",
                "<LinearLayout><TextView /></LinearLayout>\n",
            ),
        ],
    );
    let mut h = harness(&root);
    h.run();

    // Finding 1: panel close buttons.
    h.state_mut().studio.show_project = true;
    h.state_mut().studio.show_structure = true;
    h.state_mut().studio.show_build = true;
    h.run();
    assert!(h.query_by_label("Hide Project").is_some());
    assert!(h.query_by_label("Hide Structure").is_some());
    assert!(h.query_by_label("Hide Build panel").is_some());

    // Findings 4-5: gutter breakpoint state and colour swatch.
    h.state_mut()
        .studio
        .request_file(&root.join("src/Color.kt"));
    h.run();
    assert!(h.query_by_label("Color #336699").is_some());
    h.get_by_label("Breakpoint on line 1: not set").click();
    h.run();
    assert!(h.query_by_label("Breakpoint on line 1: set").is_some());

    // Finding 1: close file and close find.
    assert!(h.query_by_label("Close file").is_some());
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    h.run();
    assert!(h.query_by_label("Close find").is_some());

    // Finding 2: device arrows in the design panel.
    let layout = root.join("res/layout/activity_main.xml");
    h.state_mut().studio.request_file(&layout);
    h.state_mut().studio.layout_mode = rstudio::studio::LayoutMode::Design;
    h.run();
    assert!(h.query_by_label("Previous device").is_some());
    assert!(h.query_by_label("Next device").is_some());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn audited_form_inputs_expose_accessible_names() {
    let root = project_with("a11y-inputs", &[("src/Main.kt", "")]);
    let mut h = harness(&root);
    h.run();

    h.state_mut().studio.vector_asset_open = true;
    h.run();
    assert!(h.query_by_label("Name").is_some(), "vector asset name");
    h.state_mut().studio.vector_asset_open = false;

    h.state_mut().studio.avd_wizard_open = true;
    h.run();
    assert!(h.query_by_label("AVD name").is_some(), "AVD name");
    h.state_mut().studio.avd_wizard_open = false;

    h.state_mut().studio.widget_palette_open = true;
    h.run();
    assert!(
        h.query_by_label("Search").is_some(),
        "widget palette search"
    );
    h.state_mut().studio.widget_palette_open = false;

    h.state_mut().studio.res_rename_open = true;
    h.run();
    assert!(h.query_by_label("Kind").is_some(), "rename kind");
    assert!(h.query_by_label("Old").is_some(), "rename old");
    assert!(h.query_by_label("New").is_some(), "rename new");
    h.state_mut().studio.res_rename_open = false;

    h.state_mut().studio.move_class_open = true;
    h.run();
    assert!(h.query_by_label("Type").is_some(), "move class type");
    h.state_mut().studio.move_class_open = false;

    h.state_mut().studio.change_signature_open = true;
    h.run();
    assert!(
        h.query_by_label("Method").is_some(),
        "change signature method"
    );
    h.state_mut().studio.change_signature_open = false;

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn escape_returns_focus_to_the_editor_selection() {
    let source = "val alpha = 1\nval beta = 2\n";
    let root = project_with("focus-restore", &[("src/Main.kt", source)]);
    let file = root.join("src/Main.kt");
    let mut h = harness(&root);
    h.run();
    h.state_mut().studio.request_file(&file);
    h.run();

    // Select `alpha` in the editor.
    let text = h.state().studio.doc().unwrap().text.clone();
    let start = text.find("alpha").unwrap();
    let end = start + "alpha".len();
    h.state_mut().studio.restore_editor = Some((file, end, start));
    h.run();
    {
        let doc = h.state().studio.doc().unwrap();
        assert_eq!((doc.caret, doc.anchor), (end, start), "selection not set");
    }

    // A popup takes focus; Escape dismisses it.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    h.run();
    assert!(h.state().studio.find.open, "find did not open");
    {
        let doc = h.state().studio.doc().unwrap();
        assert_eq!(
            (doc.caret, doc.anchor),
            (end, start),
            "selection lost on popup open"
        );
    }
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!h.state().studio.find.open, "Escape did not close find");
    {
        let doc = h.state().studio.doc().unwrap();
        assert_eq!(
            (doc.caret, doc.anchor),
            (end, start),
            "selection lost on dismiss"
        );
    }

    // Focus is back on the editor, so typing replaces the selection.
    let editor = h.get_by_role(egui::accesskit::Role::MultilineTextInput);
    assert!(editor.is_focused(), "Escape did not restore editor focus");
    editor.type_text("gamma");
    h.run();
    let text = h.state().studio.doc().unwrap().text.clone();
    assert!(text.contains("val gamma = 1"), "{text}");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn speed_search_opens_the_first_matching_file() {
    let root = project_with(
        "speed-search",
        &[("Alpha.kt", "class Alpha\n"), ("Beta.kt", "class Beta\n")],
    );
    let mut h = harness(&root);
    h.run();

    h.get_by_label("Find file").click();
    h.run();
    h.get_by_label("Speed search")
        .set_text_value_accesskit("Beta");
    h.run();
    h.run();

    assert_eq!(
        h.state().studio.doc().map(|doc| doc.file_name()),
        Some("Beta.kt".to_string())
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn arrow_keys_move_the_tree_selection_into_the_editor() {
    let root = project_with(
        "tree-arrows",
        &[("Alpha.kt", "class Alpha\n"), ("Beta.kt", "class Beta\n")],
    );
    let mut h = harness(&root);
    h.run();

    h.get_by_label("Find file").click();
    h.run();
    h.get_by_label("Speed search")
        .set_text_value_accesskit("Kt");
    h.run();
    h.run();
    assert_eq!(
        h.state().studio.doc().map(|doc| doc.file_name()),
        Some("Alpha.kt".to_string())
    );

    // Click into the field like a user would, then walk with the arrows.
    h.get_by_label("Speed search").focus();
    h.run();
    h.key_press(egui::Key::ArrowDown);
    h.run();
    assert_eq!(
        h.state().studio.doc().map(|doc| doc.file_name()),
        Some("Beta.kt".to_string())
    );

    // It wraps and Up walks back.
    h.key_press(egui::Key::ArrowDown);
    h.run();
    assert_eq!(
        h.state().studio.doc().map(|doc| doc.file_name()),
        Some("Alpha.kt".to_string())
    );
    h.key_press(egui::Key::ArrowUp);
    h.run();
    assert_eq!(
        h.state().studio.doc().map(|doc| doc.file_name()),
        Some("Beta.kt".to_string())
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn debugger_window_lists_controls_threads_frames_and_variables() {
    let root = project_with("debugger-panel", &[("src/Main.kt", "")]);
    let mut h = harness(&root);
    {
        let debug = &mut h.state_mut().studio.debug;
        debug.state = rstudio::debugger::SessionState::Paused;
        debug.threads = vec![rstudio::debugger::ThreadInfo {
            id: 1,
            name: "main".to_string(),
            suspended: true,
        }];
        debug.frames = vec![rstudio::debugger::StackFrame {
            id: 7,
            class: "com.example.Main".to_string(),
            method: "run".to_string(),
            file: Some("Main.kt".to_string()),
            line: Some(3),
        }];
        debug.variables = vec![rstudio::debugger::LocalVariable {
            name: "count".to_string(),
            value: "2".to_string(),
        }];
    }
    h.run();

    for label in [
        "Step Over",
        "Step Into",
        "Step Out",
        "Resume",
        "Pause",
        "Detach",
        "count = 2",
    ] {
        assert!(
            h.query_all_by_label_contains(label).count() >= 1,
            "{label} missing"
        );
    }
    // The thread selector shows its choice as the widget value.
    assert!(
        h.query_all_by_value("main").count() >= 1,
        "thread name missing"
    );
    assert!(h.query_by_label_contains("com.example.Main.run").is_some());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn debugger_exception_breakpoint_reports_its_outcome() {
    let root = project_with("debugger-exception", &[("src/Main.kt", "")]);
    let mut h = harness(&root);
    h.state_mut().studio.debug.state = rstudio::debugger::SessionState::Paused;
    h.run();

    // An empty class is rejected by the rule validator before any command.
    h.get_by_label("Set exception breakpoint").click();
    h.run();
    assert!(
        h.query_by_label_contains("Exception breakpoint rejected")
            .is_some(),
        "an invalid exception rule should be reported"
    );

    // A valid rule prepares JDWP 15/1; with no client it fails visibly.
    h.get_by_label("exception class")
        .set_text_value_accesskit("java.lang.IllegalStateException");
    h.run();
    h.get_by_label("Set exception breakpoint").click();
    h.run();
    assert!(
        h.query_by_label_contains("JDWP 15/1 failed").is_some(),
        "the prepared exception request should reach the transport"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn watch_evaluates_a_supported_expression_against_the_suspended_frame() {
    let root = project_with("debugger-watch", &[("src/Main.kt", "")]);
    let mut h = harness(&root);
    {
        let debug = &mut h.state_mut().studio.debug;
        debug.state = rstudio::debugger::SessionState::Paused;
        debug.threads = vec![rstudio::debugger::ThreadInfo {
            id: 1,
            name: "main".to_string(),
            suspended: true,
        }];
        debug.frames = vec![rstudio::debugger::StackFrame {
            id: 7,
            class: "com.example.Main".to_string(),
            method: "run".to_string(),
            file: Some("Main.kt".to_string()),
            line: Some(3),
        }];
        debug.variables = vec![rstudio::debugger::LocalVariable {
            name: "count".to_string(),
            value: "41".to_string(),
        }];
    }
    h.run();

    h.get_by_label("watch expression")
        .set_text_value_accesskit("count + 1");
    h.run();
    h.get_by_label("Evaluate").click();
    h.run();

    assert!(
        h.query_by_label_contains("int 42").is_some(),
        "a supported expression should evaluate against the suspended frame"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn restore_deleted_file_palette_action_brings_the_file_and_tab_back() {
    let root = project_with("restore-deleted-gui", &[("Notes.kt", "fun main() {}\n")]);
    let path = root.join("Notes.kt");
    let mut h = harness(&root);
    h.run();
    h.state_mut().studio.request_file(&path);
    h.run();
    h.state_mut().studio.delete_active_file().unwrap();
    h.run();
    assert!(!path.exists(), "the file should be deleted first");
    assert!(
        rstudio::commandpalette::actions()
            .iter()
            .any(|action| action.id == "restore-deleted-file"),
        "Restore Deleted File must be a registered palette action"
    );

    h.state_mut().studio.command_palette_open = true;
    h.state_mut().studio.command_palette_query = "Restore Deleted File".to_string();
    h.run();
    h.get_by_label("Restore Deleted File").click();
    h.run();

    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "fun main() {}\n",
        "the exact bytes must come back from the backup"
    );
    assert!(
        h.state().studio.tabs.iter().any(|doc| doc.path == path),
        "the restored file should be open again"
    );
    assert!(!h.state().studio.command_palette_open);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn restore_recovered_files_palette_action_reopens_dirty_buffers() {
    let root = project_with("recovery-gui", &[("Main.kt", "fun main() {}\n")]);
    let path = root.join("Main.kt");
    let recovery_root = root.join("recovery-root");

    // A previous session left a dirty buffer snapshot on disk.
    let mut previous = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    previous.restore_session = false;
    previous.recovery_root = recovery_root.clone();
    previous.load_project(&root);
    previous.open_tab(&path);
    previous.tabs[previous.active_tab].text = "fun main() { println(1) }\n".to_string();
    assert_eq!(previous.snapshot_dirty_buffers(), 1);

    // Restart: the new Studio finds the snapshot and the palette restores it.
    let mut restarted = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    restarted.restore_session = false;
    restarted.recovery_root = recovery_root;
    restarted.load_project(&root);
    assert_eq!(
        restarted.recovered_buffers.len(),
        1,
        "the snapshot should be offered after a restart"
    );
    assert!(
        rstudio::commandpalette::actions()
            .iter()
            .any(|action| action.id == "restore-recovered-files"),
        "Restore Recovered Files must be a registered palette action"
    );
    restarted.command_palette_open = true;
    restarted.command_palette_query = "Restore Recovered Files".to_string();
    let mut h = harness_for(restarted);
    h.run();
    h.get_by_label("Restore Recovered Files").click();
    h.run();

    let studio = &h.state().studio;
    let doc = studio
        .tabs
        .iter()
        .find(|doc| doc.path == path)
        .expect("the recovered buffer should be open");
    assert_eq!(doc.text, "fun main() { println(1) }\n");
    assert!(doc.dirty(), "the restored buffer keeps its unsaved edits");
    assert!(studio.recovered_buffers.is_empty());
    let _ = fs::remove_dir_all(&root);
}

type DialogFlag = fn(&Studio) -> bool;

/// "One dialog per flag": the toolbar button opens its own window, leaves
/// every other dialog closed, and its Close button hides it again.
fn assert_dialog_opens_and_closes(
    h: &mut Harness<'static, StudioApp>,
    button: &str,
    window: &str,
    own_flag: DialogFlag,
    others: &[(&str, DialogFlag)],
) {
    h.get_by_label("Build").click();
    h.run();
    // Sensor dialogs were consolidated into the "Sensors v" overflow menu in
    // the Build bar so the bar stays legible without horizontal sprawl.
    if matches!(
        button,
        "Temperature"
            | "Fingerprint"
            | "Call"
            | "SMS"
            | "Mic"
            | "Proxy"
            | "Latency"
            | "Throughput"
            | "Proximity"
            | "Pressure"
            | "DPad"
            | "Charger"
            | "Media"
            | "Pinch"
            | "Cellular"
    ) {
        h.get_by_label("Sensors v").click_accesskit();
        h.run();
    }
    // The action row is a horizontal ScrollArea; the accesskit click reaches
    // a button that is scrolled out of view, the pointer click would not.
    h.get_by_label(button).click_accesskit();
    h.run();

    assert!(own_flag(&h.state().studio), "{button}: open flag not set");
    assert!(
        h.query_by_label(window).is_some(),
        "{button}: {window} window not open"
    );
    for &(other_window, other_flag) in others {
        assert!(
            !other_flag(&h.state().studio),
            "{button}: {other_window} shares the flag"
        );
        assert!(
            h.query_by_label(other_window).is_none(),
            "{button}: {other_window} window also opened"
        );
    }

    h.get_by_label("Close").click();
    h.run();
    assert!(
        !own_flag(&h.state().studio),
        "{button}: Close left the flag set"
    );
    assert!(
        h.query_by_label(window).is_none(),
        "{button}: {window} window still open after Close"
    );
}

#[test]
fn temperature_button_opens_only_its_dialog() {
    let root = project_with("dialog-temperature", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert_dialog_opens_and_closes(
        &mut h,
        "Temperature",
        "Ambient Temperature",
        |s| s.temperature_open,
        &[
            ("Cellular Radio", |s: &Studio| s.cellular_open),
            ("Incoming Call", |s: &Studio| s.call_open),
            ("Compare APKs", |s: &Studio| s.apk_compare_open),
            ("Packaged Resources", |s: &Studio| s.restable_open),
        ],
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn cellular_button_opens_only_its_dialog() {
    let root = project_with("dialog-cellular", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert_dialog_opens_and_closes(
        &mut h,
        "Cellular",
        "Cellular Radio",
        |s| s.cellular_open,
        &[
            ("Ambient Temperature", |s: &Studio| s.temperature_open),
            ("Incoming Call", |s: &Studio| s.call_open),
            ("Compare APKs", |s: &Studio| s.apk_compare_open),
            ("Packaged Resources", |s: &Studio| s.restable_open),
        ],
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn call_button_opens_only_its_dialog() {
    let root = project_with("dialog-call", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert_dialog_opens_and_closes(
        &mut h,
        "Call",
        "Incoming Call",
        |s| s.call_open,
        &[
            ("Cellular Radio", |s: &Studio| s.cellular_open),
            ("Ambient Temperature", |s: &Studio| s.temperature_open),
            ("Compare APKs", |s: &Studio| s.apk_compare_open),
            ("Packaged Resources", |s: &Studio| s.restable_open),
        ],
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn compare_apk_button_opens_only_its_dialog() {
    let root = project_with("dialog-compare-apk", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert_dialog_opens_and_closes(
        &mut h,
        "CompareAPK",
        "Compare APKs",
        |s| s.apk_compare_open,
        &[
            ("Cellular Radio", |s: &Studio| s.cellular_open),
            ("Incoming Call", |s: &Studio| s.call_open),
            ("Ambient Temperature", |s: &Studio| s.temperature_open),
            ("Packaged Resources", |s: &Studio| s.restable_open),
        ],
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn packaged_resources_button_opens_only_its_dialog() {
    let root = project_with("dialog-resources", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert_dialog_opens_and_closes(
        &mut h,
        "Resources",
        "Packaged Resources",
        |s| s.restable_open,
        &[
            ("Cellular Radio", |s: &Studio| s.cellular_open),
            ("Incoming Call", |s: &Studio| s.call_open),
            ("Compare APKs", |s: &Studio| s.apk_compare_open),
            ("Ambient Temperature", |s: &Studio| s.temperature_open),
        ],
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn watchpoint_rejects_a_malformed_spec_and_reports_a_missing_session() {
    let root = project_with("debugger-watchpoint", &[("src/Main.kt", "")]);
    let mut h = harness(&root);
    h.state_mut().studio.debug.state = rstudio::debugger::SessionState::Paused;
    h.run();

    h.get_by_label("watchpoint field")
        .set_text_value_accesskit("watch count");
    h.run();
    h.get_by_label("Set watchpoint").click();
    h.run();
    assert!(
        h.query_by_label_contains("not a dotted name").is_some(),
        "a field without a class should be rejected before any command"
    );

    h.get_by_label("watchpoint field")
        .set_text_value_accesskit("watch access com.example.Main.count");
    h.run();
    h.get_by_label("Set watchpoint").click();
    h.run();
    assert!(
        h.query_by_label_contains("No debugger attached").is_some(),
        "without an attached VM the request cannot be prepared"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn copy_reference_shortcut_copies_the_qualified_symbol() {
    let kotlin = "\
package com.example

class Widget {
    fun set(value: Int) {
        println(value)
    }
}
";
    let root = project_with("shortcut-copy-reference", &[("Widget.kt", kotlin)]);
    let mut h = harness(&root);
    h.run();
    h.get_by_label("Widget.kt").click();
    h.run();

    let path = root.join("Widget.kt");
    let text = h.state().studio.doc().unwrap().text.clone();
    let byte = text.find("fun set").unwrap() + "fun ".len();
    let caret = text[..byte].chars().count();
    h.state_mut().studio.restore_editor = Some((path, caret, caret));
    h.run();
    h.run();
    assert_eq!(h.state().studio.doc().unwrap().caret, caret);

    // One key-press event, one frame, so the frame's clipboard command is
    // still in the output when it is inspected.
    h.event(egui::Event::Key {
        key: egui::Key::Y,
        pressed: true,
        modifiers: egui::Modifiers::COMMAND
            .plus(egui::Modifiers::ALT)
            .plus(egui::Modifiers::SHIFT),
        repeat: false,
        physical_key: None,
    });
    h.step();

    let copied = h
        .output()
        .platform_output
        .commands
        .iter()
        .find_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        });
    assert_eq!(
        copied.as_deref(),
        Some("com.example.Widget.set"),
        "Ctrl+Alt+Shift+Y must copy the qualified symbol"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn ctrl_o_opens_the_file_picker() {
    let root = project_with("shortcut-open-file", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.goto_file_open);

    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::O);
    h.run();

    assert!(
        h.state().studio.goto_file_open,
        "Ctrl+O did not open Go to File"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn override_members_shortcut_opens_the_generate_dialog() {
    let base = "\
package demo

open class Base {
    open fun greet(): String = \"hi\"
}
";
    let child = "\
package demo

class Child : Base() {
    val x = 1
}
";
    let root = project_with(
        "shortcut-override-members",
        &[("Base.kt", base), ("Child.kt", child)],
    );
    let mut h = harness(&root);
    h.run();
    h.get_by_label("Child.kt").click();
    h.run();

    let path = root.join("Child.kt");
    let text = h.state().studio.doc().unwrap().text.clone();
    let byte = text.find("val x").unwrap();
    let caret = text[..byte].chars().count();
    h.state_mut().studio.restore_editor = Some((path, caret, caret));
    h.run();
    h.run();

    h.key_press_modifiers(
        egui::Modifiers::COMMAND
            .plus(egui::Modifiers::ALT)
            .plus(egui::Modifiers::SHIFT),
        egui::Key::G,
    );
    h.run();

    assert!(
        h.state().studio.generate_overrides_open,
        "Ctrl+Alt+Shift+G did not open Override Members: {:?}",
        h.state().studio.banner
    );
    let _ = fs::remove_dir_all(&root);
}

/// Minimal PNG header: signature plus an IHDR chunk with the given size.
fn png_header(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
    bytes.extend_from_slice(&[0, 0, 0, 0]);
    bytes
}

#[test]
fn paste_inside_a_string_literal_is_escaped_and_undoes_once() {
    let source = "fun main() {\n    val message = \"hello\"\n}\n";
    let root = project_with("paste-literal", &[("Main.kt", source)]);
    let mut h = harness(&root);
    h.run();
    h.get_by_label("Main.kt").click();
    h.run();

    let path = root.join("Main.kt");
    let text = h.state().studio.doc().unwrap().text.clone();
    let caret = text.find("hello").unwrap() + "hello".len();
    h.state_mut().studio.restore_editor = Some((path, caret, caret));
    h.run();
    h.run();
    assert_eq!(h.state().studio.doc().unwrap().caret, caret);

    // One paste event, one frame: the shortcut must intercept it before the
    // text widget inserts the clipboard verbatim and breaks the literal.
    h.event(egui::Event::Paste("say \"hi\"\nnext\tline".to_string()));
    h.step();

    assert_eq!(
        h.state().studio.doc().unwrap().text,
        "fun main() {\n    val message = \"hellosay \\\"hi\\\"\\nnext\\tline\"\n}\n",
        "the paste must be escaped into the string literal"
    );

    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run();
    assert_eq!(
        h.state().studio.doc().unwrap().text,
        source,
        "Ctrl+Z must undo the whole paste in one step"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn alt_d_opens_the_bitmap_density_inspector() {
    let root = scratch("density-inspector");
    fs::create_dir_all(root.join("app/src/main/res/drawable-hdpi")).unwrap();
    fs::write(
        root.join("app/src/main/res/drawable-hdpi/icon.png"),
        png_header(48, 48),
    )
    .unwrap();
    fs::create_dir_all(root.join("app/src/main/res/drawable-xxhdpi")).unwrap();
    fs::write(
        root.join("app/src/main/res/drawable-xxhdpi/icon.png"),
        png_header(96, 96),
    )
    .unwrap();

    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.density_inspect_open);

    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::D);
    h.run();
    assert!(
        h.state().studio.density_inspect_open,
        "Alt+D did not open the density inspector"
    );
    assert!(
        h.query_by_label("Bitmap densities").is_some(),
        "Bitmap densities window missing"
    );

    h.state_mut().studio.density_name = "icon".to_string();
    h.run();
    assert!(
        h.query_by_label_contains("drawable-hdpi: 48x48 px = 32.0x32.0 dp")
            .is_some(),
        "hdpi variant row missing"
    );
    assert!(
        h.query_by_label_contains("drawable-xxhdpi: 96x96 px = 32.0x32.0 dp")
            .is_some(),
        "xxhdpi variant row missing"
    );
    assert!(
        h.query_by_label_contains("2 variant(s), 0 mismatch")
            .is_some(),
        "summary row missing"
    );

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.density_inspect_open);
    assert!(h.query_by_label("Bitmap densities").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn new_build_type_dialog_previews_the_derived_script_and_assemble_task() {
    let script = concat!(
        "android {\n",
        "    buildTypes {\n",
        "        debug {\n",
        "            isMinifyEnabled = false\n",
        "        }\n",
        "    }\n",
        "}\n",
    );
    let root = project_with("buildtype-preview", &[("app/build.gradle.kts", script)]);
    let mut h = harness(&root);
    h.run();

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("New type").click_accesskit();
    h.run();
    assert!(h.state().studio.buildtype_open, "New type did not open");
    assert!(
        h.query_by_label("New Build Type").is_some(),
        "New Build Type window missing"
    );
    // The Build panel's own "Preview" tab would make the dialog button ambiguous.
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.buildtype_script = script.to_string();
    h.state_mut().studio.buildtype_name = "staging".to_string();
    h.state_mut().studio.buildtype_base = "debug".to_string();
    h.run();
    h.get_by_label("Preview").click();
    h.run();

    let studio = &h.state().studio;
    assert_eq!(studio.buildtype_error, None);
    assert!(
        studio.buildtype_preview.contains("create(\"staging\")"),
        "preview missing the new build type: {}",
        studio.buildtype_preview
    );
    assert!(
        h.query_by_label(":assembleStaging").is_some(),
        "assemble task row missing"
    );
    assert!(
        h.query_by_label("Run assemble task").is_some(),
        "run button missing after a preview"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.buildtype_open);
    assert!(h.query_by_label("New Build Type").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn create_build_type_dialog_previews_the_plan_and_its_tasks() {
    let script = concat!(
        "android {\n",
        "    buildTypes {\n",
        "        debug {\n",
        "            isMinifyEnabled = false\n",
        "        }\n",
        "    }\n",
        "}\n",
    );
    let root = project_with("buildtype-plan", &[("app/build.gradle.kts", script)]);
    let mut h = harness(&root);
    h.run();

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("BuildType").click_accesskit();
    h.run();
    assert!(h.state().studio.build_type_open, "BuildType did not open");
    assert!(
        h.query_by_label("Create Build Type").is_some(),
        "Create Build Type window missing"
    );
    // The Build panel's own "Preview" tab would make the dialog button ambiguous.
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.build_type_name = "staging".to_string();
    h.state_mut().studio.build_type_base = "debug".to_string();
    h.state_mut().studio.build_type_flavors = "demo".to_string();
    h.run();
    h.get_by_label("Preview").click();
    h.run();

    let studio = &h.state().studio;
    assert_eq!(studio.build_type_error, None);
    assert!(studio.build_type_plan.is_some(), "no plan after Preview");
    assert!(
        h.query_by_label("2 build type(s): debug, staging")
            .is_some(),
        "plan summary row missing"
    );
    assert!(
        h.query_by_label(":assembleDemoStaging").is_some(),
        "new assemble task row missing"
    );
    assert!(
        h.query_by_label("Run assemble").is_some(),
        "run button missing after a plan"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.build_type_open);
    assert!(h.query_by_label("Create Build Type").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn alt_shift_p_opens_the_nine_patch_seam_lint() {
    let root = project_with("seam-lint", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.seam_open);

    h.key_press_modifiers(
        egui::Modifiers::ALT.plus(egui::Modifiers::SHIFT),
        egui::Key::P,
    );
    h.run();
    assert!(
        h.state().studio.seam_open,
        "Alt+Shift+P did not open the seam lint"
    );
    assert!(
        h.query_by_label("Nine-patch seams").is_some(),
        "Nine-patch seams window missing"
    );

    // Two separate top stretches and one left stretch: uneven horizontally.
    h.state_mut().studio.seam_border = "9x9 2,0 3,0 6,0 7,0 0,4".to_string();
    h.run();
    assert!(
        h.query_by_label_contains("uneven horizontal stretch (2 region(s))")
            .is_some(),
        "horizontal seam issue missing"
    );
    assert!(h
        .query_by_label_contains("stretch region at x 2..3")
        .is_some());
    assert!(h
        .query_by_label_contains("stretch region at y 4..4")
        .is_some());
    assert!(h.query_by_label_contains("1 issue(s)").is_some());

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.seam_open);
    assert!(h.query_by_label("Nine-patch seams").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn alt_h_opens_the_theme_inheritance_explorer() {
    let root = project_with(
        "theme-explorer",
        &[(
            "app/src/main/res/values/styles.xml",
            "<resources>\n    <style name=\"Theme.Child\" parent=\"Theme.Parent\">\n        <item name=\"background\">#111111</item>\n    </style>\n    <style name=\"Theme.Parent\">\n        <item name=\"android:textColor\">#222222</item>\n    </style>\n</resources>\n",
        )],
    );
    let mut h = harness(&root);
    h.state_mut().studio.preview_theme = "Theme.Child".to_string();
    h.run();
    assert!(!h.state().studio.theme_explorer_open);

    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::H);
    h.run();
    assert!(
        h.state().studio.theme_explorer_open,
        "Alt+H did not open the theme explorer"
    );
    assert!(
        h.query_by_label("Theme inheritance").is_some(),
        "Theme inheritance window missing"
    );
    assert!(
        h.query_by_label_contains("Theme.Child (parent Theme.Parent)")
            .is_some(),
        "theme chain row missing"
    );
    assert!(
        h.query_by_label_contains("TextView.background = #111111 (from theme)")
            .is_some(),
        "resolved attribute row missing"
    );

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.theme_explorer_open);
    assert!(h.query_by_label("Theme inheritance").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn alt_s_opens_the_shrinker_report_dialog() {
    let root = project_with("shrinker-report", &[("a.txt", "alpha")]);
    let report = root.join("resources.txt");
    fs::write(
        &report,
        "app/src/main/res/drawable/icon.png 1.5K referenced from com.app.Main\n- app/src/main/res/drawable/gone.png 800\n",
    )
    .unwrap();
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.shrink_open);

    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::S);
    h.run();
    assert!(
        h.state().studio.shrink_open,
        "Alt+S did not open the shrinker report"
    );
    assert!(
        h.query_by_label("Shrinker report").is_some(),
        "Shrinker report window missing"
    );

    let report_text = fs::read_to_string(&report).unwrap();
    h.state_mut().studio.shrink_entries = rstudio::shrinkreport::parse(&report_text);
    h.run();
    assert!(
        h.query_by_label_contains("2 resource(s): 1 kept (1.5 KB), 1 removed (800 B)")
            .is_some(),
        "report summary row missing"
    );
    h.state_mut().studio.shrink_query = "drawable/icon.png".to_string();
    h.run();
    assert!(
        h.query_by_label_contains("drawable/icon.png: referenced from com.app.Main")
            .is_some(),
        "keep reason row missing"
    );

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.shrink_open);
    assert!(h.query_by_label("Shrinker report").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn alt_shift_t_opens_the_bitmap_tiling_dialog() {
    let root = project_with("bitmap-tiling", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.tile_open);

    h.key_press_modifiers(
        egui::Modifiers::ALT.plus(egui::Modifiers::SHIFT),
        egui::Key::T,
    );
    h.run();
    assert!(
        h.state().studio.tile_open,
        "Alt+Shift+T did not open the bitmap tiling dialog"
    );
    assert!(
        h.query_by_label("Bitmap tiling").is_some(),
        "Bitmap tiling window missing"
    );

    h.state_mut().studio.tile_source = "tile".to_string();
    h.state_mut().studio.tile_surface = "100x50".to_string();
    h.state_mut().studio.tile_size = "30x20".to_string();
    h.run();
    assert!(
        h.query_by_label_contains("android:tileMode=\"repeat\"")
            .is_some(),
        "wrapped drawable row missing"
    );
    assert!(
        h.query_by_label_contains("100x50 surface, 30x20 tile: 4x3 tiles")
            .is_some(),
        "tile count row missing"
    );

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.tile_open);
    assert!(h.query_by_label("Bitmap tiling").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn pinch_button_opens_the_two_finger_pinch_dialog() {
    let root = project_with("dialog-pinch", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.pinch_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sensors v").click_accesskit();
    h.run();
    h.get_by_label("Pinch").click_accesskit();
    h.run();
    assert!(h.state().studio.pinch_open, "Pinch did not open");
    assert!(
        h.query_by_label("Two-finger Pinch").is_some(),
        "Two-finger Pinch window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    // The dialog opens with a symmetric spread: 200 px -> 300 px is zoom 1.5.
    h.get_by_label("Preview").click();
    h.run();
    assert!(
        h.query_by_label("zoom 1.50").is_some(),
        "zoom row missing: {:?}",
        h.state().studio.pinch_message
    );
    assert!(
        h.query_by_label_contains("(zoom in, center stable)")
            .is_some(),
        "gesture direction row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.pinch_open);
    assert!(h.query_by_label("Two-finger Pinch").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn proximity_button_opens_the_proximity_sensor_dialog() {
    let root = project_with("dialog-proximity", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.proximity_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sensors v").click_accesskit();
    h.run();
    h.get_by_label("Proximity").click_accesskit();
    h.run();
    assert!(h.state().studio.proximity_open, "Proximity did not open");
    assert!(
        h.query_by_label("Proximity Sensor").is_some(),
        "Proximity Sensor window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.proximity_log_text = "proximity=0\nproximity=5\nproximity=0\n".to_string();
    h.run();
    h.get_by_label("Preview").click();
    h.run();
    assert!(
        h.query_by_label_contains("3 value(s): near, far, near")
            .is_some(),
        "proximity summary row missing"
    );
    assert!(
        h.query_by_label_contains("expected: near -> far -> near")
            .is_some(),
        "expected listener sequence missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.proximity_open);
    assert!(h.query_by_label("Proximity Sensor").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn pressure_button_opens_the_atmospheric_pressure_dialog() {
    let root = project_with("dialog-pressure", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.pressure_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sensors v").click_accesskit();
    h.run();
    h.get_by_label("Pressure").click_accesskit();
    h.run();
    assert!(h.state().studio.pressure_open, "Pressure did not open");
    assert!(
        h.query_by_label("Atmospheric Pressure").is_some(),
        "Atmospheric Pressure window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.pressure_set = "1013.25".to_string();
    h.run();
    h.get_by_label("Compare reading").click();
    h.run();
    assert!(
        h.query_by_label_contains("1013.25 hPa (sea level) set, no delivered reading")
            .is_some(),
        "pressure check row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.pressure_open);
    assert!(h.query_by_label("Atmospheric Pressure").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn fingerprint_button_opens_the_fingerprint_dialog() {
    let root = project_with("dialog-fingerprint", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.fingerprint_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sensors v").click_accesskit();
    h.run();
    h.get_by_label("Fingerprint").click_accesskit();
    h.run();
    assert!(
        h.state().studio.fingerprint_open,
        "Fingerprint did not open"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_by_label("Fingerprint").is_some(),
        "Fingerprint window missing"
    );

    // Finger 1 is the default id and nothing is enrolled: the touch is a
    // reject and the fixture logs the error callback, never success.
    h.get_by_label("Preview").click();
    h.run();
    assert!(
        h.query_by_label_contains("finger 1 not enrolled").is_some(),
        "not-enrolled row missing"
    );
    assert!(
        h.query_by_label_contains("Fixture callback: onAuthenticationError")
            .is_some(),
        "error callback row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.fingerprint_open);
    assert!(h.query_by_label("Fingerprint").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn sms_button_opens_the_incoming_sms_dialog() {
    let root = project_with("dialog-sms", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.sms_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sensors v").click_accesskit();
    h.run();
    h.get_by_label("SMS").click_accesskit();
    h.run();
    assert!(h.state().studio.sms_open, "SMS did not open");
    assert!(
        h.query_by_label("Incoming SMS").is_some(),
        "Incoming SMS window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.sms_from = "+12345".to_string();
    h.state_mut().studio.sms_body = "hello".to_string();
    h.run();
    h.get_by_label("Preview").click();
    h.run();
    assert!(
        h.query_by_label_contains("emu sms send +12345 \"hello\"")
            .is_some(),
        "injection command row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.sms_open);
    assert!(h.query_by_label("Incoming SMS").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn charger_button_opens_the_charger_connection_dialog() {
    let root = project_with("dialog-charger", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.charger_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sensors v").click_accesskit();
    h.run();
    h.get_by_label("Charger").click_accesskit();
    h.run();
    assert!(h.state().studio.charger_open, "Charger did not open");
    assert!(
        h.query_by_label("Charger Connection").is_some(),
        "Charger Connection window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    // The two battery dumps are the dialog's editable state.
    assert!(
        h.query_by_label("Before").is_some(),
        "Before column missing"
    );
    assert!(h.query_by_label("After").is_some(), "After column missing");

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.charger_open);
    assert!(h.query_by_label("Charger Connection").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn mic_button_opens_the_virtual_microphone_dialog() {
    let root = project_with("dialog-mic", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.mic_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sensors v").click_accesskit();
    h.run();
    h.get_by_label("Mic").click_accesskit();
    h.run();
    assert!(h.state().studio.mic_open, "Mic did not open");
    assert!(
        h.query_by_label("Virtual Microphone").is_some(),
        "Virtual Microphone window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    // Console acknowledged and the meter rose: the check must pass.
    h.state_mut().studio.mic_console_text = "OK".to_string();
    h.state_mut().studio.mic_before_text = "0".to_string();
    h.state_mut().studio.mic_after_text = "1000, 1000".to_string();
    h.run();
    h.get_by_label("Check meter").click();
    h.run();
    assert!(
        h.query_by_label_contains("microphone input verified")
            .is_some(),
        "mic check row missing: {:?}",
        h.state().studio.mic_check
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.mic_open);
    assert!(h.query_by_label("Virtual Microphone").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn proxy_button_opens_the_emulator_proxy_dialog() {
    let root = project_with("dialog-proxy", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.proxy_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sensors v").click_accesskit();
    h.run();
    h.get_by_label("Proxy").click_accesskit();
    h.run();
    assert!(h.state().studio.proxy_open, "Proxy did not open");
    assert!(
        h.query_by_label("Emulator Proxy").is_some(),
        "Emulator Proxy window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.proxy_text = "127.0.0.1:8080".to_string();
    h.run();
    h.get_by_label("Preview").click();
    h.run();
    assert!(
        h.query_by_label_contains("installed: proxy 127.0.0.1:8080 (restore pending: true)")
            .is_some(),
        "installed proxy row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.proxy_open);
    assert!(h.query_by_label("Emulator Proxy").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn latency_button_opens_the_network_latency_dialog() {
    let root = project_with("dialog-latency", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.latency_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sensors v").click_accesskit();
    h.run();
    h.get_by_label("Latency").click_accesskit();
    h.run();
    assert!(h.state().studio.latency_open, "Latency did not open");
    assert!(
        h.query_by_label("Network Latency").is_some(),
        "Network Latency window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.latency_baseline = "100".to_string();
    h.state_mut().studio.latency_measured = "500".to_string();
    h.run();
    h.get_by_label("Check").click();
    h.run();
    assert!(
        h.query_by_label_contains("round-trip increased").is_some(),
        "latency check row missing: {:?}",
        h.state().studio.latency_message
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.latency_open);
    assert!(h.query_by_label("Network Latency").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn throughput_button_opens_the_network_throughput_dialog() {
    let root = project_with("dialog-throughput", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.throughput_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sensors v").click_accesskit();
    h.run();
    h.get_by_label("Throughput").click_accesskit();
    h.run();
    assert!(h.state().studio.throughput_open, "Throughput did not open");
    assert!(
        h.query_by_label("Network Throughput").is_some(),
        "Network Throughput window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    // 100 kB at a 1 Mbps baseline takes longer once GPRS throttles it.
    h.state_mut().studio.throughput_bytes = "100000".to_string();
    h.state_mut().studio.throughput_baseline = "1000".to_string();
    h.state_mut().studio.throughput_measured = "5".to_string();
    h.run();
    h.get_by_label("Estimate").click();
    h.run();
    assert!(
        h.query_by_label_contains("transfer is slower under this profile")
            .is_some(),
        "throughput verdict row missing: {:?}",
        h.state().studio.throughput_message
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.throughput_open);
    assert!(h.query_by_label("Network Throughput").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn port_forwards_button_opens_the_port_forwards_dialog() {
    let root = project_with("dialog-port-forwards", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.portforward_open);

    // Device Manager is the host of the button; a pre-set SDK error keeps its
    // refresh from touching the machine's SDK or adb.
    h.state_mut().studio.sdk_error = Some("no sdk in test".to_string());
    h.state_mut().studio.device_manager_open = true;
    h.state_mut().studio.portforward_listing = "emulator-5554 tcp:8080 tcp:9090\n".to_string();
    h.run();
    h.get_by_label("Port Forwards").click_accesskit();
    h.run();
    assert!(
        h.state().studio.portforward_open,
        "Port Forwards did not open"
    );
    assert!(
        h.query_by_label("adb forward --list").is_some(),
        "port forward listing header missing"
    );
    assert!(
        h.query_by_label_contains("emulator-5554 tcp:8080 tcp:9090")
            .is_some(),
        "forward row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.portforward_open);
    assert!(h
        .query_by_label_contains("emulator-5554 tcp:8080 tcp:9090")
        .is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn users_button_opens_the_device_users_dialog() {
    let root = project_with("dialog-users", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.userchoice_open);

    h.get_by_label("Build").click();
    h.run();
    h.state_mut().studio.build_tab = BuildTab::RunningDevices;
    h.run();
    h.get_by_label("Users").click();
    h.run();
    assert!(
        h.state().studio.userchoice_open,
        "Users did not open the chooser"
    );
    assert!(
        h.query_by_label("Device Users").is_some(),
        "Device Users window missing"
    );

    h.state_mut().studio.userchoice_listing =
        "UserInfo{0:Owner:c13} running\nuser 10: Work profile\n".to_string();
    h.run();
    assert!(
        h.query_by_label_contains("2 user(s): 0 Owner (current), 10 Work profile")
            .is_some(),
        "user summary row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.userchoice_open);
    assert!(h.query_by_label("Device Users").is_none());
    let _ = fs::remove_dir_all(&root);
}

/// Point the studio's adb at the test stand-in binary.
fn use_fake_adb(studio: &mut Studio, root: &Path) {
    studio.sdk_location = Some(rstudio::sdk::SdkLocation {
        root: root.to_path_buf(),
        adb: Some(PathBuf::from(env!("CARGO_BIN_EXE_fake-adb"))),
        emulator: None,
        avdmanager: None,
        sdkmanager: None,
    });
}

#[test]
fn device_manager_starts_and_stops_the_remu_virtual_device() {
    let root = project_with("dialog-remu", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    use_fake_adb(&mut h.state_mut().studio, &root);
    h.state_mut().studio.remu_path = Some(PathBuf::from(env!("CARGO_BIN_EXE_fake-remu")));
    h.state_mut().studio.device_manager_open = true;
    h.run();
    assert!(
        h.query_by_label("REMU emulator").is_some(),
        "Device Manager REMU row missing"
    );

    h.get_by_label("Start REMU").click();
    h.run();
    assert_eq!(
        h.state().studio.remu_state(),
        Some(rstudio::emulator::EmulatorState::Starting),
        "banner: {:?}",
        h.state().studio.banner
    );
    h.run();
    h.get_by_label("Stop REMU").click();
    h.run();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while std::time::Instant::now() < deadline {
        h.run();
        if h.state().studio.remu_state() == Some(rstudio::emulator::EmulatorState::Stopped) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(
        h.state().studio.remu_state(),
        Some(rstudio::emulator::EmulatorState::Stopped)
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn device_manager_offers_stop_for_a_failed_launch_whose_process_is_alive() {
    let root = project_with("dialog-remu-failed", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    use_fake_adb(&mut h.state_mut().studio, &root);
    h.state_mut().studio.remu_path = Some(PathBuf::from(env!("CARGO_BIN_EXE_fake-remu")));
    h.state_mut().studio.remu_headless = true;
    h.state_mut().studio.remu_startup_timeout_secs = 1;
    // A free port keeps this test from colliding with the other Device
    // Manager test that launches fake REMU on the default bridge port.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    h.state_mut().studio.remu_port = listener.local_addr().unwrap().port();
    drop(listener);
    h.state_mut().studio.device_manager_open = true;
    h.run();

    h.get_by_label("Start REMU").click();
    h.run();
    // Fake adb never lists the REMU serial, so the launch times out while the
    // process is still alive.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        h.run();
        if h.state().studio.remu_state() == Some(rstudio::emulator::EmulatorState::Failed) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(
        h.state().studio.remu_state(),
        Some(rstudio::emulator::EmulatorState::Failed),
        "banner: {:?}",
        h.state().studio.banner
    );
    assert!(h.state().studio.remu_process_alive());
    h.run();
    assert!(
        h.query_by_label("Start REMU").is_none(),
        "Start REMU must not be offered while the process is alive"
    );
    assert!(
        h.query_by_label("Stop REMU").is_some(),
        "Stop REMU must be offered for a live failed launch"
    );

    h.get_by_label("Stop REMU").click();
    h.run();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while std::time::Instant::now() < deadline {
        h.run();
        if h.state().studio.remu_state() == Some(rstudio::emulator::EmulatorState::Stopped) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(
        h.state().studio.remu_state(),
        Some(rstudio::emulator::EmulatorState::Stopped)
    );
    assert!(!h.state().studio.remu_process_alive());
    h.run();
    assert!(h.query_by_label("Start REMU").is_some());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn storage_button_opens_the_device_storage_dialog() {
    let root = project_with("dialog-storage", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.storage_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Storage").click_accesskit();
    h.run();
    assert!(h.state().studio.storage_open, "Storage did not open");
    assert!(
        h.query_by_label("Device Storage").is_some(),
        "Device Storage window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.storage_serial = "emulator-5554".to_string();
    h.state_mut().studio.storage_text = "Filesystem 1K-blocks Used Available Use% Mounted\n\
         /dev/block/dm-60 26214400 13107200 13107200 50% /data\n"
        .to_string();
    h.run();
    h.get_by_label("Parse").click();
    h.run();
    assert!(
        h.query_by_label_contains("device 12.5 GB free of 25.0 GB (50.0%)")
            .is_some(),
        "storage reading row missing: {:?}",
        h.state().studio.storage_error
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.storage_open);
    assert!(h.query_by_label("Device Storage").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn abis_button_opens_the_device_abi_dialog() {
    let root = project_with("dialog-abis", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.abilist_open);

    // A pre-set SDK error keeps Device Manager's refresh off the machine.
    h.state_mut().studio.sdk_error = Some("no sdk in test".to_string());
    h.state_mut().studio.device_manager_open = true;
    h.run();
    h.get_by_label("ABIs").click_accesskit();
    h.run();
    assert!(h.state().studio.abilist_open, "ABIs did not open");
    assert!(
        h.query_by_label("Device ABIs").is_some(),
        "Device ABIs window missing"
    );

    h.state_mut().studio.abilist_props = "ro.build.version.sdk=34\n\
         ro.product.cpu.abilist=arm64-v8a,armeabi-v7a\n\
         ro.sf.lcd_density=420\n\
         persist.sys.locale=en-US\n"
        .to_string();
    h.run();
    h.get_by_label("Capture spec").click();
    h.run();
    assert!(
        h.query_by_label_contains("api 34, arm64-v8a, 420 dpi, en-US")
            .is_some(),
        "device spec summary row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.abilist_open);
    assert!(h.query_by_label("Device ABIs").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn dpad_button_opens_the_directional_pad_dialog() {
    let root = project_with("dialog-dpad", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    use_fake_adb(&mut h.state_mut().studio, &root);
    h.run();
    assert!(!h.state().studio.dpad_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sensors v").click_accesskit();
    h.run();
    h.get_by_label("DPad").click_accesskit();
    h.run();
    assert!(h.state().studio.dpad_open, "DPad did not open");
    assert!(
        h.query_by_label("Directional Pad").is_some(),
        "Directional Pad window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.dpad_serial = "emulator-5554".to_string();
    h.state_mut().studio.dpad_focusables_text = "Button A\nButton B\n".to_string();
    h.run();
    h.get_by_label("down").click();
    h.run();
    assert!(
        h.query_by_label_contains("2 focusable(s), focus on Button B")
            .is_some(),
        "focus summary row missing: {:?}",
        h.state().studio.dpad_message
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.dpad_open);
    assert!(h.query_by_label("Directional Pad").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn media_button_opens_the_media_buttons_dialog() {
    let root = project_with("dialog-media", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    use_fake_adb(&mut h.state_mut().studio, &root);
    h.run();
    assert!(!h.state().studio.media_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sensors v").click_accesskit();
    h.run();
    h.get_by_label("Media").click_accesskit();
    h.run();
    assert!(h.state().studio.media_open, "Media did not open");
    assert!(
        h.query_by_label("Media Buttons").is_some(),
        "Media Buttons window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.media_serial = "emulator-5554".to_string();
    h.run();
    h.get_by_label("play").click();
    h.run();
    assert!(
        h.query_by_label_contains("MEDIA_PLAY_PAUSE: play")
            .is_some(),
        "media callback row missing: {:?}",
        h.state().studio.media_last
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.media_open);
    assert!(h.query_by_label("Media Buttons").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn vehicle_button_opens_the_vehicle_properties_dialog() {
    let root = project_with("dialog-vehicle", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.vehicle_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Vehicle").click_accesskit();
    h.run();
    assert!(h.state().studio.vehicle_open, "Vehicle did not open");
    assert!(
        h.query_by_label("Vehicle Properties").is_some(),
        "Vehicle Properties window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.vehicle_text = "0x11400400 HVAC_TEMPERATURE value=22\n".to_string();
    h.state_mut().studio.vehicle_id = "0x11400400".to_string();
    h.state_mut().studio.vehicle_value = "26".to_string();
    h.run();
    h.get_by_label("Preview").click();
    h.run();
    assert!(
        h.query_by_label_contains("HVAC_TEMPERATURE: 22 -> 26")
            .is_some(),
        "vehicle update row missing: {:?}",
        h.state().studio.vehicle_error
    );
    assert!(
        h.query_by_label_contains("Car API callback: onPropertyEventChange")
            .is_some(),
        "vehicle callback row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.vehicle_open);
    assert!(h.query_by_label("Vehicle Properties").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn sensor_button_opens_the_virtual_sensor_dialog() {
    let root = project_with("dialog-sensor", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.sensor_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sensor").click_accesskit();
    h.run();
    assert!(h.state().studio.sensor_open, "Sensor did not open");
    assert!(
        h.query_by_label("Virtual Sensor").is_some(),
        "Virtual Sensor window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    assert!(
        h.query_by_label_contains("pitch 0, roll 0, |g| 9.81")
            .is_some(),
        "flat pose row missing: {:?}",
        h.state().studio.sensor_summary
    );
    h.get_by_label("Up").click();
    h.run();
    assert!(
        h.query_by_label_contains("pitch 5, roll 0, |g| 9.81")
            .is_some(),
        "pitched pose row missing: {:?}",
        h.state().studio.sensor_summary
    );
    assert!(
        h.query_by_label_contains("emu sensor set acceleration")
            .is_some(),
        "sensor command row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.sensor_open);
    assert!(h.query_by_label("Virtual Sensor").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn broadcast_button_opens_the_test_broadcast_dialog() {
    let root = project_with("dialog-broadcast", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.broadcast_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Broadcast").click_accesskit();
    h.run();
    assert!(h.state().studio.broadcast_open, "Broadcast did not open");
    assert!(
        h.query_by_label("Test Broadcast").is_some(),
        "Test Broadcast window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.broadcast_serial = "emulator-5554".to_string();
    h.state_mut().studio.broadcast_intent_text = "action=com.app.TEST extra.count=3".to_string();
    h.run();
    h.get_by_label("Preview").click();
    h.run();
    assert!(
        h.query_by_label_contains("am broadcast -a com.app.TEST --ei count 3")
            .is_some(),
        "broadcast command row missing: {:?}",
        h.state().studio.broadcast_error
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.broadcast_open);
    assert!(h.query_by_label("Test Broadcast").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn camera_button_opens_the_virtual_camera_dialog() {
    let root = project_with("dialog-camera", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.vcam_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Camera").click_accesskit();
    h.run();
    assert!(h.state().studio.vcam_open, "Camera did not open");
    assert!(
        h.query_by_label("Virtual Camera").is_some(),
        "Virtual Camera window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    assert!(
        h.query_by_label_contains("camera (0.0, 0.0, 0.0) yaw 0 pitch 0")
            .is_some(),
        "origin pose row missing: {:?}",
        h.state().studio.vcam_summary
    );
    h.get_by_label("W move").click();
    h.run();
    assert!(
        h.query_by_label_contains("camera (0.0, 0.0, 1.0) yaw 0 pitch 0")
            .is_some(),
        "moved pose row missing: {:?}",
        h.state().studio.vcam_summary
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.vcam_open);
    assert!(h.query_by_label("Virtual Camera").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn reverse_button_opens_the_reverse_port_mapping_dialog() {
    let root = project_with("dialog-reverse", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.reverse_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Reverse").click_accesskit();
    h.run();
    assert!(h.state().studio.reverse_open, "Reverse did not open");
    assert!(
        h.query_by_label("Reverse Port Mapping").is_some(),
        "Reverse Port Mapping window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.reverse_serial = "emulator-5554".to_string();
    h.state_mut().studio.reverse_remote = "8080".to_string();
    h.state_mut().studio.reverse_local = "9090".to_string();
    h.run();
    h.get_by_label("Preview").click();
    h.run();
    assert!(
        h.query_by_label_contains("adb -s emulator-5554 reverse tcp:8080 tcp:9090")
            .is_some(),
        "reverse command row missing: {:?}",
        h.state().studio.reverse_error
    );
    assert!(
        h.query_by_label_contains("http://127.0.0.1:8080").is_some(),
        "device URL row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.reverse_open);
    assert!(h.query_by_label("Reverse Port Mapping").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn dumpsys_button_opens_the_device_state_dump_dialog() {
    let root = project_with("dialog-dumpsys", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.dumpsys_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Dumpsys").click_accesskit();
    h.run();
    assert!(h.state().studio.dumpsys_open, "Dumpsys did not open");
    assert!(
        h.query_by_label("Device State Dump").is_some(),
        "Device State Dump window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.dumpsys_report_text =
        "DUMP OF SERVICE activity:\n  mResumedActivity: com.example/.Main\nDUMP OF SERVICE package:\n  Package [com.example]\n"
            .to_string();
    h.state_mut().studio.dumpsys_service = "activity".to_string();
    h.run();
    h.get_by_label("Show").click();
    h.run();
    assert!(
        h.query_by_label_contains("activity: 1 line(s) shown of 1")
            .is_some(),
        "dumpsys summary row missing: {:?}",
        h.state().studio.dumpsys_error
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.dumpsys_open);
    assert!(h.query_by_label("Device State Dump").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn permissions_button_opens_the_runtime_permissions_dialog() {
    let root = project_with("dialog-permissions", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.perms_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Permissions").click_accesskit();
    h.run();
    assert!(h.state().studio.perms_open, "Permissions did not open");
    assert!(
        h.query_by_label("Runtime Permissions").is_some(),
        "Runtime Permissions window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.perms_package = "dev.rstudio.fixture.free".to_string();
    h.state_mut().studio.perms_dump_text = "android.permission.CAMERA granted=true policy=false\n\
         android.permission.CONTACTS granted=true policy=true\n"
        .to_string();
    h.run();
    h.get_by_label("Prepare").click();
    h.run();
    assert!(
        h.query_by_label_contains("1 revoke command(s)").is_some(),
        "revoke count row missing: {:?}",
        h.state().studio.perms_error
    );
    assert!(
        h.query_by_label_contains(
            "adb shell pm revoke dev.rstudio.fixture.free android.permission.CAMERA"
        )
        .is_some(),
        "revoke command row missing"
    );
    assert!(
        h.query_by_label_contains("android.permission.CONTACTS: fixed by device policy")
            .is_some(),
        "policy-blocked row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.perms_open);
    assert!(h.query_by_label("Runtime Permissions").is_none());
    let _ = fs::remove_dir_all(&root);
}

// One-off flake in a full suite run (101/1) came from a concurrent edit of
// this checkout while it compiled, not from order or state in this test:
// open_appinfo_dialog resets the plan and error flags, and the path starts no
// threads or background work. Ten consecutive hidden reruns pass.
#[test]
fn appinfo_button_opens_the_application_info_dialog() {
    let root = project_with("dialog-appinfo", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.appinfo_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("AppInfo").click_accesskit();
    h.run();
    assert!(h.state().studio.appinfo_open, "AppInfo did not open");
    assert!(
        h.query_by_label("Application Info").is_some(),
        "Application Info window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.appinfo_serial = "emulator-5554".to_string();
    h.state_mut().studio.appinfo_package = "com.example.app".to_string();
    h.state_mut().studio.appinfo_dump =
        "Packages:\n  Package [com.example.app] (abc123):\n    versionName=1.4.2\n".to_string();
    h.run();
    h.get_by_label("Preview").click();
    h.run();
    assert!(
        h.query_by_label_contains("com.example.app 1.4.2").is_some(),
        "app info summary row missing: {:?}",
        h.state().studio.appinfo_error
    );
    assert!(
        h.query_by_label_contains(
            "adb -s emulator-5554 shell am start -a android.settings.APPLICATION_DETAILS_SETTINGS -d package:com.example.app"
        )
        .is_some(),
        "details intent row missing"
    );

    // Editing an input invalidates the preview: "Open on device" must not act
    // on the package that was previewed before the edit.
    h.get_by_label("Package")
        .set_text_value_accesskit("com.other.app");
    h.run();
    assert!(
        h.state().studio.appinfo_plan.is_none(),
        "editing the package kept the stale plan"
    );
    assert!(
        h.query_by_label_contains("com.example.app 1.4.2").is_none(),
        "stale app info summary row still shown"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.appinfo_open);
    assert!(h.query_by_label("Application Info").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn dex_inspector_opens_from_the_apk_analyzer_as_its_own_window() {
    let root = project_with("dialog-dex-inspector", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.dex_open);
    assert!(!h.state().studio.dex_inspector_open);

    h.state_mut().studio.apk_analyzer_open = true;
    h.run();
    h.get_by_label("Inspect DEX").click_accesskit();
    h.run();
    assert!(
        h.state().studio.dex_inspector_open,
        "Inspect DEX did not open the inspector"
    );
    assert!(
        h.query_by_label("DEX Inspector").is_some(),
        "DEX Inspector window missing"
    );
    // The method-count dialog is a different tool: one flag must not open both.
    assert!(
        !h.state().studio.dex_open,
        "the inspector set the method-count flag"
    );
    assert!(
        h.query_by_label("DEX Method Counts").is_none(),
        "the method-count window opened with the inspector"
    );

    // Leave only the inspector, so its Close is unambiguous.
    h.state_mut().studio.apk_analyzer_open = false;
    h.state_mut().studio.dex_dump = "\
Class #0            -
  Class descriptor  : 'Lcom/example/Main;'
  Direct methods    -
    #0              : name          : '<init>'
      type          : '()V'
      code          -
0000: invoke-direct {v0}, Ljava/lang/Object;.<init>:()V // method@0001
    #1              : name          : 'onCreate'
      type          : '(Landroid/os/Bundle;)V'
"
    .to_string();
    h.run();
    h.get_by_label("Parse dump").click_accesskit();
    h.run();
    assert!(
        h.query_by_label_contains("com.example.Main  (2 method(s), 2 reference(s))")
            .is_some(),
        "class row missing: {:?}",
        h.state().studio.dex_message
    );
    assert!(
        h.query_by_label_contains("1 class(es), 2 method(s), 2 reference(s)")
            .is_some(),
        "summary row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.dex_inspector_open);
    assert!(h.query_by_label("DEX Inspector").is_none());
    let _ = fs::remove_dir_all(&root);
}

/// Run git in `dir`; the amend action reads the real repository.
fn git_in(dir: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git must be installed for this test");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn amend_button_opens_the_amend_window() {
    let root = project_with("dialog-amend", &[("a.txt", "alpha")]);
    git_in(&root, &["init", "-q"]);
    git_in(
        &root,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--allow-empty",
            "-qm",
            "base commit",
        ],
    );
    git_in(&root, &["branch", "base"]);
    git_in(
        &root,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--allow-empty",
            "-qm",
            "tip commit",
        ],
    );
    // One commit ahead of the upstream: amending only rewrites local history.
    git_in(&root, &["branch", "--set-upstream-to=base"]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.amend_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Git").click();
    // The Git panel keeps animating its scrollbars for a few frames.
    h.run_steps(8);
    h.get_by_label("Amend").click_accesskit();
    h.run();
    assert!(
        h.state().studio.amend_open,
        "Amend did not open: {:?}",
        h.state().studio.banner
    );
    // The Amend window is hosted by the Git view, so the panel stays open.
    assert!(
        h.query_by_label("Amend Commit").is_some(),
        "Amend Commit window missing"
    );
    // One row from the tip: hash, parent and message.
    assert!(
        h.query_by_label_contains("(parent ").is_some(),
        "tip summary row missing"
    );
    assert!(
        h.query_by_label_contains("tip is local only: amending is safe")
            .is_some(),
        "local-only warning missing"
    );
    assert_eq!(h.state().studio.amend_ahead, 1);

    h.get_by_label("Cancel").click();
    h.run();
    assert!(!h.state().studio.amend_open);
    assert!(h.query_by_label("Amend Commit").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn sync_scroll_button_opens_the_aligned_scroll_window() {
    let root = project_with("dialog-sync-scroll", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.sync_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Git").click();
    // The Git panel keeps animating its scrollbars for a few frames.
    h.run_steps(8);
    h.get_by_label("Sync Scroll").click_accesskit();
    h.run();
    assert!(h.state().studio.sync_open, "Sync Scroll did not open");
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_by_label("Sync Scroll").is_some(),
        "Sync Scroll window missing"
    );

    h.state_mut().studio.sync_left = "alpha\nbeta\ngamma".to_string();
    h.state_mut().studio.sync_right = "alpha\nBETA\ngamma".to_string();
    h.run();
    assert!(
        h.query_by_label_contains("2 aligned hunk(s)").is_some(),
        "alignment summary row missing"
    );
    assert!(
        h.query_by_label("L alpha").is_some(),
        "left window row missing"
    );
    assert!(
        h.query_by_label("R alpha").is_some(),
        "right window row missing"
    );

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.sync_open);
    assert!(h.query_by_label("Sync Scroll").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn secondary_display_button_opens_the_display_window() {
    let root = project_with("dialog-secondary-display", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.secondary_open);

    // A pre-set SDK error keeps Device Manager's refresh off the machine.
    h.state_mut().studio.sdk_error = Some("no sdk in test".to_string());
    h.state_mut().studio.device_manager_open = true;
    h.run();
    h.get_by_label_contains("Secondary display")
        .click_accesskit();
    h.run();
    assert!(
        h.state().studio.secondary_open,
        "Secondary Display did not open"
    );
    h.state_mut().studio.device_manager_open = false;
    h.run();
    assert!(
        h.query_by_label("Secondary Display").is_some(),
        "Secondary Display window missing"
    );

    // The dialog seeds the primary display and lists it.
    assert!(
        h.query_by_label_contains("1 display(s), 1 attached")
            .is_some(),
        "display summary row missing"
    );
    assert!(
        h.query_by_label_contains("0 Primary 1080x2400 attached")
            .is_some(),
        "primary display row missing"
    );

    // One attach-launch-detach cycle names its commands.
    h.state_mut().studio.secondary_activity = "com.example/.MainActivity".to_string();
    h.run();
    h.get_by_label("Attach, launch, detach").click();
    h.run();
    assert!(
        h.query_by_label_contains("am start --display 1 -n com.example/.MainActivity")
            .is_some(),
        "launch command row missing: {:?}",
        h.state().studio.secondary_message
    );
    assert!(
        h.query_by_label_contains("1 Secondary 1080x2400 detached")
            .is_some(),
        "detached display row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.secondary_open);
    assert!(h.query_by_label("Secondary Display").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn apkpaths_button_opens_the_installed_apk_paths_dialog() {
    let root = project_with("dialog-apkpaths", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.apkpaths_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("ApkPaths").click_accesskit();
    h.run();
    assert!(h.state().studio.apkpaths_open, "ApkPaths did not open");
    assert!(
        h.query_by_label("Installed APK Paths").is_some(),
        "Installed APK Paths window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.apkpaths_serial = "emulator-5554".to_string();
    h.state_mut().studio.apkpaths_package = "com.example.app".to_string();
    h.state_mut().studio.apkpaths_output =
        "package:/data/app/base.apk\npackage:/data/app/split_config.arm64_v8a.apk\n".to_string();
    h.run();
    h.get_by_label("Parse output").click();
    h.run();
    assert!(
        h.query_by_label_contains("1 base, 1 split(s)").is_some(),
        "APK path summary row missing: {:?}",
        h.state().studio.apkpaths_error
    );
    assert!(
        h.query_by_label_contains("2 pulls for com.example.app")
            .is_some(),
        "pull count row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.apkpaths_open);
    assert!(h.query_by_label("Installed APK Paths").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn appdata_button_opens_the_application_data_dialog() {
    let root = project_with("dialog-appdata", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.appdata_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("AppData").click_accesskit();
    h.run();
    assert!(h.state().studio.appdata_open, "AppData did not open");
    assert!(
        h.query_by_label("Application Data").is_some(),
        "Application Data window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.appdata_before = "sound=on\nvibrate=off\n".to_string();
    h.state_mut().studio.appdata_after = String::new();
    h.state_mut().studio.appdata_output = "Success\n".to_string();
    h.run();
    h.get_by_label("Check result").click();
    h.run();
    assert!(
        h.query_by_label_contains("2 preference(s) cleared")
            .is_some(),
        "clear-data summary row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.appdata_open);
    assert!(h.query_by_label("Application Data").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn toolchain_button_opens_the_java_toolchain_dialog() {
    let root = project_with("dialog-toolchain", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.toolchain_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Toolchain").click_accesskit();
    h.run();
    assert!(h.state().studio.toolchain_open, "Toolchain did not open");
    assert!(
        h.query_by_label("Java Toolchain").is_some(),
        "Java Toolchain window missing"
    );
    // The Build tab row also carries a "Preview" label.
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.toolchain_gradle_jvm = "21".to_string();
    h.state_mut().studio.toolchain_scripts_text = "kotlin { jvmToolchain(17) }".to_string();
    h.run();
    h.get_by_label("Preview").click();
    h.run();
    assert!(
        h.query_by_label_contains("Kotlin 17 (toolchain), Gradle runs on 21")
            .is_some(),
        "toolchain description row missing: {:?}",
        h.state().studio.toolchain_error
    );
    assert!(
        h.query_by_label_contains("1 toolchain(s), 1 differs from Gradle JVM 21")
            .is_some(),
        "toolchain summary row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.toolchain_open);
    assert!(h.query_by_label("Java Toolchain").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn gradle_home_button_opens_the_gradle_user_home_dialog() {
    let root = project_with("dialog-gradle-home", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.gradle_home_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Gradle Home").click_accesskit();
    h.run();
    assert!(
        h.state().studio.gradle_home_open,
        "Gradle Home did not open"
    );
    assert!(
        h.query_by_label("Gradle User Home").is_some(),
        "Gradle User Home window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.gradle_home_cli = "D:/gradle-home-test".to_string();
    h.run();
    h.get_by_label("Recompute").click();
    h.run();
    assert!(
        h.query_by_label_contains("Gradle home: D:/gradle-home-test")
            .is_some(),
        "gradle home summary row missing: {:?}",
        h.state().studio.gradle_home_error
    );

    h.state_mut().studio.gradle_home_output =
        "Gradle user home: D:\\gradle-home-test\n".to_string();
    h.run();
    h.get_by_label("Verify output").click();
    h.run();
    assert!(
        h.query_by_label_contains("Verified: Gradle used D:/gradle-home-test.")
            .is_some(),
        "gradle home verification row missing: {:?}",
        h.state().studio.gradle_home_error
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.gradle_home_open);
    assert!(h.query_by_label("Gradle User Home").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn backup_button_opens_the_backup_and_restore_dialog() {
    let root = project_with("dialog-backup", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.backup_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Backup").click_accesskit();
    h.run();
    assert!(h.state().studio.backup_open, "Backup did not open");
    assert!(
        h.query_by_label("Backup and Restore").is_some(),
        "Backup and Restore window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.backup_package = "com.example.app".to_string();
    h.state_mut().studio.backup_header_text = "ANDROID BACKUP".to_string();
    h.state_mut().studio.backup_sets = "7 : com.example.app (backup)\n".to_string();
    h.state_mut().studio.backup_prefs_before = "theme=dark\nlang=en\n".to_string();
    h.state_mut().studio.backup_prefs_after = "theme=dark\nlang=en\n".to_string();
    h.run();
    h.get_by_label("Check").click();
    h.run();
    assert!(
        h.query_by_label_contains("2 preference(s): 2 restored, 0 changed")
            .is_some(),
        "backup summary row missing: {:?}",
        h.state().studio.backup_error
    );
    assert!(
        h.query_by_label_contains("adb shell bmgr restore 7 com.example.app")
            .is_some(),
        "backup restore command row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.backup_open);
    assert!(h.query_by_label("Backup and Restore").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn shell_button_opens_the_device_shell_dialog() {
    let root = project_with("dialog-shell", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.devshell_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Shell").click_accesskit();
    h.run();
    assert!(h.state().studio.devshell_open, "Shell did not open");
    assert!(
        h.query_by_label("Device Shell").is_some(),
        "Device Shell window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    assert!(
        h.query_by_label_contains("cwd /").is_some(),
        "shell prompt row missing"
    );
    h.state_mut().studio.devshell_output = "total 0\n".to_string();
    h.run();
    assert!(
        h.query_by_label_contains("total 0").is_some(),
        "shell output row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.devshell_open);
    assert!(h.query_by_label("Device Shell").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn buildconfig_button_opens_the_build_config_field_dialog() {
    let root = project_with(
        "dialog-buildconfig",
        &[
            ("a.txt", "alpha"),
            (
                "app/build.gradle.kts",
                "android {\n    defaultConfig {\n    }\n}\n",
            ),
        ],
    );
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.build_field_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("BuildConfig").click_accesskit();
    h.run();
    assert!(
        h.state().studio.build_field_open,
        "BuildConfig did not open"
    );
    assert!(
        h.query_by_label("BuildConfig Field").is_some(),
        "BuildConfig Field window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.build_field_name = "API_URL".to_string();
    h.state_mut().studio.build_field_type = "String".to_string();
    h.state_mut().studio.build_field_value = "\"https://example.test\"".to_string();
    h.run();
    h.get_by_label("Preview").click();
    h.run();
    assert!(
        h.query_by_label_contains("1 field(s): API_URL String")
            .is_some(),
        "BuildConfig summary row missing: {:?}",
        h.state().studio.build_field_error
    );
    assert!(
        h.query_by_label_contains("Reference: BuildConfig.API_URL")
            .is_some(),
        "BuildConfig reference row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.build_field_open);
    assert!(h.query_by_label("BuildConfig Field").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn artifacts_button_opens_the_outgoing_artifacts_dialog() {
    let root = project_with("dialog-artifacts", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.artifacts_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Artifacts").click_accesskit();
    h.run();
    assert!(h.state().studio.artifacts_open, "Artifacts did not open");
    assert!(
        h.query_by_label("Outgoing Artifacts").is_some(),
        "Outgoing Artifacts window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.artifacts_listing =
        ":app debug app-debug.apk apk\n:lib release lib-release.aar aar\n".to_string();
    h.state_mut().studio.artifacts_module = ":app".to_string();
    h.state_mut().studio.artifacts_variant = "debug".to_string();
    h.state_mut().studio.artifacts_outputs_dir = "build/outputs".to_string();
    h.run();
    h.get_by_label("Locate").click();
    h.run();
    assert!(
        h.query_by_label_contains("build/outputs/debug/app-debug.apk")
            .is_some(),
        "artifact path row missing: {:?}",
        h.state().studio.artifacts_error
    );
    assert!(
        h.query_by_label_contains("2 artifact(s): 1 aar, 1 apk")
            .is_some(),
        "artifact summary row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.artifacts_open);
    assert!(h.query_by_label("Outgoing Artifacts").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn locks_button_opens_the_dependency_locks_dialog() {
    let root = project_with("dialog-locks", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.lockfile_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Locks").click_accesskit();
    h.run();
    assert!(h.state().studio.lockfile_open, "Locks did not open");
    assert!(
        h.query_by_label("Dependency Locks").is_some(),
        "Dependency Locks window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.lockfile_text = "\
# Gradle generated
androidx.core:core:1.12.0=compileClasspath,runtimeClasspath
com.example:alpha:1.0.0=compileClasspath

empty=annotationProcessor
"
    .to_string();
    h.state_mut().studio.lockfile_module = "com.example:alpha".to_string();
    h.state_mut().studio.lockfile_version = "2.0.0".to_string();
    h.run();
    h.get_by_label("Preview upgrade").click();
    h.run();
    assert!(
        h.query_by_label_contains("com.example:alpha: 1.0.0 -> 2.0.0 (+0 -0 ~1)")
            .is_some(),
        "lock upgrade row missing: {:?}",
        h.state().studio.lockfile_error
    );
    assert!(
        h.query_by_label_contains("./gradlew dependencies --update-locks com.example:alpha")
            .is_some(),
        "lock update command row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.lockfile_open);
    assert!(h.query_by_label("Dependency Locks").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn verify_button_opens_the_dependency_verification_dialog() {
    let root = project_with("dialog-verify", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.verify_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Verify").click_accesskit();
    h.run();
    assert!(h.state().studio.verify_open, "Verify did not open");
    assert!(
        h.query_by_label("Dependency Verification").is_some(),
        "Dependency Verification window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.verify_metadata_text = r#"<verification-metadata>
  <components>
    <component group="androidx.core" name="core" version="1.12.0">
      <artifact name="core-1.12.0.aar">
        <sha256 value="aaaa1111" origin="Generated by Gradle"/>
      </artifact>
    </component>
  </components>
</verification-metadata>
"#
    .to_string();
    h.state_mut().studio.verify_actual_text = "androidx.core:core:1.12.0 aaaa1111".to_string();
    h.run();
    // The window rect follows its content one frame behind: settle the layout
    // before pointer-clicking the button row at the bottom of the dialog.
    h.run();
    h.get_by_label("Check checksums").click();
    h.run();
    assert!(
        h.query_by_label_contains("1 verified artifact(s), 0 problem(s)")
            .is_some(),
        "verification summary row missing: error {:?}, message {:?}",
        h.state().studio.verify_error,
        h.state().studio.verify_message
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.verify_open);
    assert!(h.query_by_label("Dependency Verification").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn wrapper_button_opens_the_gradle_wrapper_dialog() {
    let root = project_with("dialog-wrapper", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.wrapper_upgrade_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Wrapper").click_accesskit();
    h.run();
    assert!(
        h.state().studio.wrapper_upgrade_open,
        "Wrapper did not open"
    );
    assert!(
        h.query_by_label("Gradle Wrapper").is_some(),
        "Gradle Wrapper window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.wrapper_properties_text =
        r"distributionUrl=https\://services.gradle.org/distributions/gradle-8.7-bin.zip
"
        .to_string();
    h.state_mut().studio.wrapper_new_version = "8.9".to_string();
    h.run();
    h.get_by_label("Preview").click();
    h.run();
    assert!(
        h.query_by_label_contains("8.7 -> 8.9").is_some(),
        "wrapper plan row missing: {:?}",
        h.state().studio.wrapper_error
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.wrapper_upgrade_open);
    assert!(h.query_by_label("Gradle Wrapper").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn dex_button_opens_the_method_count_dialog() {
    let root = project_with("dialog-dex-counts", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.dex_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("DEX").click_accesskit();
    h.run();
    assert!(h.state().studio.dex_open, "DEX did not open");
    assert!(
        h.query_by_label("DEX Method Counts").is_some(),
        "DEX Method Counts window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.dex_output_text =
        "classes.dex 1200 4500\nclasses2.dex 800 2300".to_string();
    h.state_mut().studio.dex_limit = "65536".to_string();
    h.run();
    h.get_by_label("Count").click();
    h.run();
    assert!(
        h.query_by_label_contains(
            "2 dex, 2000 defined, 6800 referenced (8800 / 65536 per dex limit)"
        )
        .is_some(),
        "dex summary row missing: {:?}",
        h.state().studio.dex_error
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.dex_open);
    assert!(h.query_by_label("DEX Method Counts").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn keystore_button_opens_the_create_keystore_dialog() {
    let root = project_with("dialog-keystore", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.keystore_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Keystore").click_accesskit();
    h.run();
    assert!(h.state().studio.keystore_open, "Keystore did not open");
    assert!(
        h.query_by_label("Create Keystore").is_some(),
        "Create Keystore window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    // The dialog starts from the documented defaults.
    let values: Vec<String> = h
        .get_all_by_role(egui::accesskit::Role::TextInput)
        .filter_map(|node| node.value())
        .collect();
    for expected in ["release.jks", "app", "CN=Rust Studio", "10000", "2048"] {
        assert!(
            values.iter().any(|value| value == expected),
            "default {expected:?} missing from the keystore fields: {values:?}"
        );
    }

    h.state_mut().studio.keystore_password = "store-secret".to_string();
    h.state_mut().studio.keystore_key_password = "key-secret".to_string();
    // The command rows grow the window: settle the layout before clicking.
    h.run();
    h.run();
    h.get_by_label("Prepare commands").click();
    h.run();
    assert!(
        h.query_by_label_contains("release.jks: alias app, RSA 2048, 10000 day(s)")
            .is_some(),
        "keystore summary row missing: {:?}",
        h.state().studio.keystore_error
    );
    assert!(
        h.query_by_label_contains("keytool -genkeypair").is_some(),
        "keytool create command row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.keystore_open);
    assert!(h.query_by_label("Create Keystore").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn plugins_button_opens_the_convention_plugins_dialog() {
    let root = project_with("dialog-plugins", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.convention_plugins_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Plugins").click_accesskit();
    h.run();
    assert!(
        h.state().studio.convention_plugins_open,
        "Plugins did not open"
    );
    assert!(
        h.query_by_label("Convention Plugins").is_some(),
        "Convention Plugins window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    assert!(
        h.query_by_label("No convention plugin applications found.")
            .is_some(),
        "empty-state row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.convention_plugins_open);
    assert!(h.query_by_label("Convention Plugins").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn plugin_registry_button_opens_the_plugins_dialog() {
    let root = project_with("dialog-plugin-registry", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.plugins_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Plugin Registry").click_accesskit();
    h.run();
    assert!(h.state().studio.plugins_open);
    assert!(
        h.query_by_label_contains("0 plugin(s), 0 server(s), 0 error(s)")
            .is_some(),
        "registry summary missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.plugins_open);
    assert!(h
        .query_by_label_contains("0 plugin(s), 0 server(s), 0 error(s)")
        .is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn cache_button_opens_the_configuration_cache_report() {
    let root = project_with("dialog-config-cache", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.config_cache_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Cache").click_accesskit();
    h.run();
    assert!(h.state().studio.config_cache_open, "Cache did not open");
    assert!(
        h.query_by_label("Configuration Cache Report").is_some(),
        "Configuration Cache Report window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    assert!(
        h.query_by_label("Build output with the configuration-cache report")
            .is_some(),
        "report input row missing"
    );

    h.state_mut().studio.config_cache_report = "\
problem: task :app:compileDebugKotlin
because Task ':app:compileDebugKotlin' uses this output of task ':app:mergeDebugResources' without declaring a dependency.
at com.app.Main.kt:12
problem: invoking 'Task.project' at execution time
because Cannot access project at execution time.
at com.app.Main.kt:31
"
    .to_string();
    // The parsed rows grow the window: settle the layout before clicking.
    h.run();
    h.run();
    h.get_by_label("Parse report").click();
    h.run();
    assert!(
        h.query_by_label_contains("2 problem(s): 1 task, 1 property")
            .is_some(),
        "configuration-cache summary row missing: {:?}",
        h.state().studio.config_cache_message
    );
    assert!(
        h.query_by_label_contains("[task] :app:compileDebugKotlin")
            .is_some(),
        "task problem row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.config_cache_open);
    assert!(h.query_by_label("Configuration Cache Report").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn bundle_deploy_button_opens_the_bundle_deployment_dialog() {
    let root = project_with("dialog-bundle-deploy", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.bundle_deploy_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("BundleDeploy").click_accesskit();
    h.run();
    assert!(
        h.state().studio.bundle_deploy_open,
        "BundleDeploy did not open"
    );
    assert!(
        h.query_by_label("Bundle Deployment").is_some(),
        "Bundle Deployment window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    // The device filters start from the documented defaults.
    let values: Vec<String> = h
        .get_all_by_role(egui::accesskit::Role::TextInput)
        .filter_map(|node| node.value())
        .collect();
    for expected in ["x86_64", "xxhdpi", "en", "34", "app.apks"] {
        assert!(
            values.iter().any(|value| value == expected),
            "default {expected:?} missing from the deployment fields: {values:?}"
        );
    }

    h.state_mut().studio.bundle_splits_text = "\
splits/base-master.apk
splits/base-arm64_v8a.apk
splits/base-xxhdpi.apk
splits/base-x86_64.apk
"
    .to_string();
    h.state_mut().studio.bundle_serial = "emulator-5554".to_string();
    // The plan rows grow the window: settle the layout before clicking.
    h.run();
    h.run();
    h.get_by_label("Preview").click();
    h.run();
    assert!(
        h.query_by_label_contains("3 split(s) for emulator-5554 (x86_64 ABI, xxhdpi, en)")
            .is_some(),
        "bundle summary row missing: {:?}",
        h.state().studio.bundle_error
    );
    assert!(
        h.query_by_label_contains(
            "adb -s emulator-5554 install-multiple -r splits/base-master.apk splits/base-x86_64.apk splits/base-xxhdpi.apk"
        )
        .is_some(),
        "install command row missing: {:?}",
        h.state().studio.bundle_plan.as_ref().map(|plan| plan.install.clone())
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.bundle_deploy_open);
    assert!(h.query_by_label("Bundle Deployment").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn variants_button_opens_the_variant_matching_dialog() {
    let root = project_with("dialog-variants", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.variantmatch_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Variants").click_accesskit();
    h.run();
    assert!(h.state().studio.variantmatch_open, "Variants did not open");
    assert!(
        h.query_by_label("Variant Matching").is_some(),
        "Variant Matching window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.variantmatch_consumer = "buildType=debug".to_string();
    h.state_mut().studio.variantmatch_producers =
        "demoDebug buildType=debug\nfullRelease buildType=release\n".to_string();
    // The report rows grow the window: settle the layout before clicking.
    h.run();
    h.run();
    h.get_by_label("Explain").click();
    h.run();
    assert!(
        h.query_by_label_contains("1 of 2 variant(s) match")
            .is_some(),
        "variant summary row missing: {:?}",
        h.state().studio.variantmatch_error
    );

    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.variantmatch_open);
    assert!(h.query_by_label("Variant Matching").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rerun_button_opens_the_forced_rerun_dialog() {
    let root = project_with("dialog-rerun", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.rerun_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Rerun").click_accesskit();
    h.run();
    assert!(h.state().studio.rerun_open, "Rerun did not open");
    assert!(
        h.query_by_label("Forced Rerun").is_some(),
        "Forced Rerun window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.rerun_tasks = "assembleDebug".to_string();
    h.state_mut().studio.rerun_before = "> Task :app:compileDebugKotlin UP-TO-DATE\n".to_string();
    h.state_mut().studio.rerun_after =
        "> Task :app:compileDebugKotlin\nOutput marker: run-42\n".to_string();
    // The proof rows grow the window: settle the layout before clicking.
    h.run();
    h.run();
    h.get_by_label("Check logs").click();
    h.run();
    assert!(
        h.query_by_label_contains("1 task(s) executed, 0 up-to-date")
            .is_some(),
        "rerun summary row missing: {:?}",
        h.state().studio.rerun_error
    );
    assert!(
        h.query_by_label_contains("Output marker: run-42").is_some(),
        "rerun marker row missing"
    );

    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.rerun_open);
    assert!(h.query_by_label("Forced Rerun").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn dexpkg_button_opens_the_dex_packages_dialog() {
    let root = project_with("dialog-dex-pkg", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.dex_filter_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("DexPkg").click_accesskit();
    h.run();
    assert!(h.state().studio.dex_filter_open, "DexPkg did not open");
    assert!(
        h.query_by_label("DEX Packages").is_some(),
        "DEX Packages window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.dex_filter_text = "\
com.example.app.Main 3
com.example.app.ui.Home 5
net.other.Thing 2
"
    .to_string();
    h.state_mut().studio.dex_filter_namespace = "com.example.app".to_string();
    // The filtered tree grows the window: settle the layout before clicking.
    h.run();
    h.run();
    h.get_by_label("Filter").click();
    h.run();
    assert!(
        h.query_by_label_contains("2 class(es), 8 method(s) in com.example.app")
            .is_some(),
        "dex filter summary row missing: {:?}",
        h.state().studio.dex_filter_error
    );

    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.dex_filter_open);
    assert!(h.query_by_label("DEX Packages").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn sdk_button_opens_the_final_sdk_declarations_dialog() {
    let root = project_with("dialog-sdk", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.sdkdecls_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("SDK").click_accesskit();
    h.run();
    assert!(h.state().studio.sdkdecls_open, "SDK did not open");
    assert!(
        h.query_by_label("Final SDK Declarations").is_some(),
        "Final SDK Declarations window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.sdkdecls_text = "\
<manifest>
  <uses-sdk android:minSdkVersion=\"24\" android:targetSdkVersion=\"34\" android:compileSdkVersion=\"35\" />
</manifest>
"
    .to_string();
    // The report rows grow the window: settle the layout before clicking.
    h.run();
    h.run();
    h.get_by_label("Read declarations").click();
    h.run();
    assert!(
        h.query_by_label_contains("min 24, target 34, compile 35 - effective target 34")
            .is_some(),
        "sdk declarations row missing: {:?}",
        h.state().studio.sdkdecls_error
    );

    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.sdkdecls_open);
    assert!(h.query_by_label("Final SDK Declarations").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn xml_button_opens_the_packaged_xml_dialog() {
    let root = project_with("dialog-xml-preview", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.xml_preview_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("XML").click_accesskit();
    h.run();
    assert!(h.state().studio.xml_preview_open, "XML did not open");
    assert!(
        h.query_by_label("Packaged XML").is_some(),
        "Packaged XML window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.xml_preview_text = "\
E: LinearLayout (line=1)
  A: android:layout_width(0x01010000)=match_parent
  A: android:orientation(0x010100c4)=(type 0x10)0x1
"
    .to_string();
    h.run();
    h.get_by_label("Preview").click();
    h.run();
    assert!(
        h.query_by_label_contains("1 element(s), 2 attribute(s): LinearLayout")
            .is_some(),
        "packaged XML summary row missing"
    );
    assert!(
        h.query_by_label_contains("android:layout_width=match_parent")
            .is_some(),
        "packaged XML tree row missing"
    );

    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.xml_preview_open);
    assert!(h.query_by_label("Packaged XML").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn size_button_opens_the_apk_size_dialog() {
    let root = project_with("dialog-size", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.size_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Size").click_accesskit();
    h.run();
    assert!(h.state().studio.size_open, "Size did not open");
    assert!(
        h.query_by_label("APK Size").is_some(),
        "APK Size window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.size_entries_text =
        "classes.dex 1000 compressed\nres/icon.png 1000\n".to_string();
    h.run();
    h.get_by_label("Estimate").click();
    h.run();
    assert!(
        h.query_by_label_contains("2.0 KB on disk, ~1.7 KB estimated download")
            .is_some(),
        "size label row missing: {:?}",
        h.state().studio.size_error
    );
    assert!(
        h.query_by_label_contains("estimated: 15% smaller than the APK")
            .is_some(),
        "size summary row missing"
    );

    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.size_open);
    assert!(h.query_by_label("APK Size").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn publish_button_opens_the_maven_publication_dialog() {
    let root = project_with("dialog-maven-publish", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.maven_publish_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Publish").click_accesskit();
    h.run();
    assert!(h.state().studio.maven_publish_open, "Publish did not open");
    assert!(
        h.query_by_label("Maven Publication").is_some(),
        "Maven Publication window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.maven_publish_script = "\
publishing {
    publications {
        release(MavenPublication) {
            groupId = \"com.example.app\"
            artifactId = \"lib\"
            version = \"1.0.0\"
        }
    }
}
"
    .to_string();
    h.state_mut().studio.maven_publish_module = "lib".to_string();
    h.run();
    h.run();
    h.get_by_label("Plan").click();
    h.run();
    assert!(
        h.query_by_label_contains("Coordinates: com.example.app:lib:1.0.0")
            .is_some(),
        "maven coordinates row missing: {:?}",
        h.state().studio.maven_publish_message
    );
    assert!(
        h.query_by_label_contains("Publish task: :lib:publishReleasePublicationToLocalRepository")
            .is_some(),
        "maven publish task row missing"
    );

    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.maven_publish_open);
    assert!(h.query_by_label("Maven Publication").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn placeholders_button_opens_the_manifest_placeholder_dialog() {
    let root = project_with("dialog-manifest-placeholders", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.manifestplace_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Placeholders").click_accesskit();
    h.run();
    assert!(
        h.state().studio.manifestplace_open,
        "Placeholders did not open"
    );
    assert!(
        h.query_by_label("Manifest Placeholders").is_some(),
        "Manifest Placeholders window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.manifestplace_gradle = "\
android {
    defaultConfig {
        manifestPlaceholders = [hostName: \"old.example\"]
    }
}
"
    .to_string();
    h.state_mut().studio.manifestplace_manifest =
        "<meta-data android:value=\"${hostName}\" />".to_string();
    h.state_mut().studio.manifestplace_key = "hostName".to_string();
    h.state_mut().studio.manifestplace_value = "new.example".to_string();
    h.run();
    h.get_by_label("Apply and expand").click();
    h.run();
    assert!(
        h.query_by_label_contains("1 placeholder(s), 0 flavor-specific")
            .is_some(),
        "placeholder summary row missing: {:?}",
        h.state().studio.manifestplace_message
    );
    assert!(
        h.query_by_label_contains("<meta-data android:value=\"new.example\" />")
            .is_some(),
        "expanded manifest row missing"
    );

    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.manifestplace_open);
    assert!(h.query_by_label("Manifest Placeholders").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn plugin_registry_dialog_lists_a_loaded_plugin_and_its_server() {
    let root = project_with("dialog-plugin-registry-loaded", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();

    // Stage the shipped Dart plugin as an installed folder, then load it the
    // same way the startup scan of the per-user plugin folder does.
    let plugins = scratch("plugin-registry-installed");
    let folder = plugins.join("dart-flutter");
    fs::create_dir_all(&folder).unwrap();
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/plugins/dart-flutter/plugin.toml"),
        folder.join("plugin.toml"),
    )
    .unwrap();
    h.state_mut().studio.load_plugins(&plugins);
    h.run();

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Plugin Registry").click_accesskit();
    h.run();
    assert!(
        h.state().studio.plugins_open,
        "Plugin registry did not open"
    );
    assert!(
        h.query_by_label("dart-flutter").is_some(),
        "loaded plugin id row missing"
    );
    assert!(
        h.query_by_label("dart -> dart language-server --protocol=lsp")
            .is_some(),
        "contributed language-server row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.plugins_open);
    assert!(h.query_by_label("dart-flutter").is_none());
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&plugins);
}

#[test]
fn plugin_registry_dialog_lists_a_broken_manifest_as_an_error() {
    let root = project_with("dialog-plugin-registry-broken", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();

    // A plugin folder whose manifest lacks the required id: the registry keeps
    // the parse error and loads no plugin.
    let plugins = scratch("plugin-registry-broken");
    let folder = plugins.join("broken");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("plugin.toml"), "api = 305\n").unwrap();
    h.state_mut().studio.load_plugins(&plugins);
    h.run();

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Plugin Registry").click_accesskit();
    h.run();
    assert!(
        h.state().studio.plugins_open,
        "Plugin registry did not open"
    );
    assert!(
        h.query_by_label_contains("0 plugin(s), 0 server(s), 1 error(s)")
            .is_some(),
        "broken manifest summary missing"
    );
    assert!(
        h.query_by_label_contains("missing the required `id` field")
            .is_some(),
        "manifest parse error row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.plugins_open);
    assert!(h
        .query_by_label_contains("missing the required `id` field")
        .is_none());
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&plugins);
}

#[test]
fn plugin_registry_dialog_shows_and_applies_plugin_settings() {
    let root = project_with("dialog-plugin-registry-settings", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();

    let plugins = scratch("plugin-registry-settings");
    let folder = plugins.join("settings-plugin");
    rstudio::studio::set_test_settings_path(Some(plugins.join("workspace.json")));
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("plugin.toml"),
        "id = \"settings-plugin\"\napi = 305\n\
         [contributes.settings.theme]\nlabel = \"Theme\"\n\
         type = \"choice\"\ndefault = \"dark\"\noptions = [\"light\", \"dark\"]\n\
         [contributes.settings.verbose]\ntype = \"bool\"\ndefault = \"false\"\n",
    )
    .unwrap();
    h.state_mut().studio.load_plugins(&plugins);
    h.run();

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Plugin Registry").click_accesskit();
    h.run();
    assert!(h.state().studio.plugins_open);

    h.get_by_label("Settings").click_accesskit();
    h.run();
    assert!(
        h.query_by_label("Theme").is_some(),
        "setting label row missing"
    );
    assert_eq!(
        h.state()
            .studio
            .plugin_setting_value("settings-plugin", "theme"),
        "dark",
        "manifest default should apply"
    );

    // A programmatic override shows up as the effective value in the dialog.
    h.state_mut()
        .studio
        .set_plugin_setting("settings-plugin", "theme", "light");
    h.run();
    assert_eq!(
        h.state()
            .studio
            .plugin_setting_value("settings-plugin", "theme"),
        "light"
    );

    h.get_by_label("Close").click();
    h.run();
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&plugins);
}

#[test]
fn marketplace_dialog_searches_and_installs_in_one_click() {
    let root = project_with("marketplace-dialog", &[("a.txt", "alpha")]);
    // Redirect the per-user plugin folder so the one-click install writes into
    // the scratch folder, not the real %APPDATA%.
    let plugin_dir = scratch("marketplace-dialog-plugins");
    let previous_appdata = std::env::var("APPDATA").ok();
    std::env::set_var("APPDATA", &plugin_dir);
    let mut h = wide_harness(&root);
    h.run();

    let marketplace = scratch("marketplace-dialog-listing");
    fs::write(
        marketplace.join("marketplace.json"),
        r#"{"plugins": [{
            "id": "community-tool",
            "name": "Community Tool",
            "publisher": "acme",
            "version": "1.0.0",
            "description": "Does things.",
            "tags": ["tool"],
            "manifest": "id = \"community-tool\"\napi = 305\ncapabilities = [\"spawn\"]\n[contributes.run.demo]\nlabel = \"Demo\"\ncommand = \"echo hi\"\n"
        }]}"#,
    )
    .unwrap();
    std::env::set_var("RUSTUDIO_MARKETPLACE", marketplace.join("marketplace.json"));

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Plugin Registry").click_accesskit();
    h.run();
    h.get_by_label("Marketplace").click_accesskit();
    h.run();
    assert!(h.state().studio.marketplace_open);

    assert!(h.query_by_label("Community Tool").is_some());
    // Filtering narrows the list.
    h.state_mut().studio.marketplace_query = "community".to_string();
    h.run();
    assert!(h.query_by_label("Community Tool").is_some());
    h.state_mut().studio.marketplace_query = "nonexistent".to_string();
    h.run();
    assert!(h.query_by_label("Community Tool").is_none());
    h.state_mut().studio.marketplace_query.clear();
    h.run();

    h.get_by_label("Install Community Tool").click_accesskit();
    h.run();
    assert_eq!(
        h.state().studio.plugin_registry.plugins(),
        &["community-tool".to_string()]
    );
    assert!(h.query_all_by_label("Installed").count() >= 1);
    assert!(plugin_dir
        .join("RustStudio/plugins/community-tool/plugin.toml")
        .is_file());

    std::env::remove_var("RUSTUDIO_MARKETPLACE");
    match previous_appdata {
        Some(path) => std::env::set_var("APPDATA", path),
        None => std::env::remove_var("APPDATA"),
    }
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&plugin_dir);
    let _ = fs::remove_dir_all(&marketplace);
}

#[test]
fn escape_dismisses_the_plugin_registry_dialog() {
    let root = project_with("dialog-plugin-registry-escape", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Plugin Registry").click_accesskit();
    h.run();
    assert!(
        h.state().studio.plugins_open,
        "Plugin registry did not open"
    );
    assert!(
        h.query_by_label_contains("0 plugin(s), 0 server(s), 0 error(s)")
            .is_some(),
        "registry summary missing"
    );

    h.key_press(egui::Key::Escape);
    h.run();
    assert!(
        !h.state().studio.plugins_open,
        "Escape did not dismiss the plugin registry"
    );
    assert!(
        h.query_by_label_contains("0 plugin(s), 0 server(s), 0 error(s)")
            .is_none(),
        "plugin registry window still visible"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn disabled_plugin_folder_is_skipped_by_the_registry_dialog() {
    let root = project_with("dialog-plugin-registry-disabled", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();

    // The dart-flutter fixture manifest plus a `disabled` marker: the registry
    // skips the folder instead of loading it or reporting an error.
    let plugins = scratch("plugin-registry-disabled");
    let folder = plugins.join("dart-flutter");
    fs::create_dir_all(&folder).unwrap();
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/plugins/dart-flutter/plugin.toml"),
        folder.join("plugin.toml"),
    )
    .unwrap();
    fs::write(folder.join("disabled"), "").unwrap();
    h.state_mut().studio.load_plugins(&plugins);
    h.run();

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Plugin Registry").click_accesskit();
    h.run();
    assert!(
        h.state().studio.plugins_open,
        "Plugin registry did not open"
    );
    assert!(
        h.query_by_label_contains("0 plugin(s), 0 server(s), 0 error(s)")
            .is_some(),
        "disabled plugin was not skipped"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.plugins_open);
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&plugins);
}

#[test]
fn sign_button_opens_the_signed_release_artifact_dialog() {
    let root = project_with("dialog-signing", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.signing_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sign").click_accesskit();
    h.run();
    assert!(h.state().studio.signing_open, "Sign did not open");
    assert!(
        h.query_by_label("Signed Release Artifact").is_some(),
        "Signed Release Artifact window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.signing_config_text = "\
storeFile=release.jks
storePassword=store-secret
keyAlias=upload
keyPassword=key-secret
"
    .to_string();
    h.state_mut().studio.signing_module = "app".to_string();
    h.run();
    h.run();
    h.get_by_label("Plan").click();
    h.run();
    assert!(
        h.query_by_label_contains("Ready: ./gradlew :app:assembleRelease")
            .is_some(),
        "signing build row missing: {:?}",
        h.state().studio.signing_message
    );

    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.signing_open);
    assert!(h.query_by_label("Signed Release Artifact").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn version_button_opens_the_installed_package_version_dialog() {
    let root = project_with("dialog-pkg-version", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.pkgversion_open);

    h.get_by_label("Build").click();
    h.run();
    h.state_mut().studio.build_tab = BuildTab::RunningDevices;
    h.run();
    h.get_by_label("Version").click();
    h.run();
    assert!(h.state().studio.pkgversion_open, "Version did not open");
    assert!(
        h.query_by_label("Installed Package Version").is_some(),
        "Installed Package Version window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.pkgversion_text = "versionCode=42 versionName=1.4.2 minSdk=24".to_string();
    h.state_mut().studio.pkgversion_expected = "versionCode=42 versionName=1.4.2".to_string();
    h.run();
    h.get_by_label("Compare").click();
    h.run();
    assert!(
        h.query_by_label_contains("1.4.2 (42): match - same")
            .is_some(),
        "package version row missing: {:?}",
        h.state().studio.pkgversion_message
    );

    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.pkgversion_open);
    assert!(h.query_by_label("Installed Package Version").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn density_button_opens_the_display_density_dialog() {
    let root = project_with("dialog-density", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.density_open);

    h.get_by_label("Build").click();
    h.run();
    h.state_mut().studio.build_tab = BuildTab::RunningDevices;
    h.state_mut().studio.selected_device = None;
    h.run();
    h.get_by_label("Density").click();
    h.run();
    assert!(h.state().studio.density_open, "Density did not open");
    assert!(
        h.query_by_label("Display Density").is_some(),
        "Display Density window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.get_by_label("Read and plan").click();
    h.run();
    assert!(
        h.query_by_label_contains("Select a device first.")
            .is_some(),
        "density refusal row missing: {:?}",
        h.state().studio.density_message
    );

    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.density_open);
    assert!(h.query_by_label("Display Density").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn catalog_button_opens_the_extract_to_version_catalog_dialog() {
    let root = project_with("dialog-catalog", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.extract_catalog_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Catalog").click_accesskit();
    h.run();
    assert!(
        h.state().studio.extract_catalog_open,
        "Catalog did not open"
    );
    assert!(
        h.query_by_label("Extract to Version Catalog").is_some(),
        "Extract to Version Catalog window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.extract_catalog_line =
        "implementation(\"androidx.core:core-ktx:1.12.0\")".to_string();
    h.state_mut().studio.extract_catalog_text = "[libraries]\n".to_string();
    h.run();
    h.run();
    h.get_by_label("Preview").click();
    h.run();
    assert!(
        h.query_by_label_contains("androidx.core:core-ktx -> libs.androidx.core.core.ktx")
            .is_some(),
        "catalog row missing: {:?}",
        h.state().studio.extract_catalog_error
    );

    h.run();
    h.get_by_label("Cancel").click();
    h.run();
    assert!(!h.state().studio.extract_catalog_open);
    assert!(h.query_by_label("Extract to Version Catalog").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn temperature_button_opens_the_ambient_temperature_dialog() {
    let root = project_with("dialog-temperature", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.temperature_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sensors v").click_accesskit();
    h.run();
    h.get_by_label("Temperature").click_accesskit();
    h.run();
    assert!(
        h.state().studio.temperature_open,
        "Temperature did not open"
    );
    assert!(
        h.query_by_label("Ambient Temperature").is_some(),
        "Ambient Temperature window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    // Compare a requested value with a pasted fixture reading.
    h.state_mut().studio.temperature_set = "36.5".to_string();
    h.state_mut().studio.temperature_log_text = "I/sensor: temperature=36.5 C".to_string();
    h.run();
    h.run();
    h.get_by_label("Compare reading").click();
    h.run();
    assert!(
        h.query_by_label_contains("set 36.5 C, delivered 36.5 C (match)")
            .is_some(),
        "temperature comparison row missing"
    );

    // The comparison row grows the window: settle before clicking.
    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.temperature_open);
    assert!(h.query_by_label("Ambient Temperature").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn call_button_opens_the_incoming_call_dialog() {
    let root = project_with("dialog-call", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.call_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sensors v").click_accesskit();
    h.run();
    h.get_by_label("Call").click_accesskit();
    h.run();
    assert!(h.state().studio.call_open, "Call did not open");
    assert!(
        h.query_by_label("Incoming Call").is_some(),
        "Incoming Call window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    // Read a telephony registry dump: the parsed state becomes a row.
    h.state_mut().studio.call_dump_text = "mCallState=1 mCallIncomingNumber=12345".to_string();
    h.run();
    h.run();
    h.get_by_label("Read state").click();
    h.run();
    assert!(
        h.query_all_by_label_contains("12345: ringing").count() >= 1,
        "call state row missing: {:?}",
        h.state().studio.call_message
    );

    // The state row grows the window: settle before clicking.
    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.call_open);
    assert!(h.query_by_label("Incoming Call").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn cellular_button_opens_the_cellular_radio_dialog() {
    let root = project_with("dialog-cellular", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.cellular_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Sensors v").click_accesskit();
    h.run();
    h.get_by_label("Cellular").click_accesskit();
    h.run();
    assert!(h.state().studio.cellular_open, "Cellular did not open");
    assert!(
        h.query_by_label("Cellular Radio").is_some(),
        "Cellular Radio window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    // Preview the voice-state change and the callback it fires.
    h.state_mut().studio.cellular_serial = "emulator-5554".to_string();
    h.run();
    h.run();
    h.get_by_label("Preview").click();
    h.run();
    assert!(
        h.query_by_label_contains("-> voice in-service, data out-of-service")
            .is_some(),
        "cellular state change row missing: {:?}",
        h.state().studio.cellular_error
    );
    assert!(
        h.query_by_label_contains("onServiceStateChanged(voice=in-service, data=out-of-service)")
            .is_some(),
        "cellular callback row missing"
    );

    // The change rows grow the window: settle before clicking.
    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.cellular_open);
    assert!(h.query_by_label("Cellular Radio").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn compare_apk_button_opens_the_apk_compare_dialog() {
    let root = project_with("dialog-apk-compare", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.apk_compare_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("CompareAPK").click_accesskit();
    h.run();
    assert!(h.state().studio.apk_compare_open, "CompareAPK did not open");
    assert!(
        h.query_by_label("Compare APKs").is_some(),
        "Compare APKs window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    // Compare two entry listings: one changed entry and its size row.
    h.state_mut().studio.apk_compare_old = "classes.dex 100 50\n".to_string();
    h.state_mut().studio.apk_compare_new = "classes.dex 120 60\n".to_string();
    h.run();
    h.run();
    h.get_by_label("Compare").click();
    h.run();
    assert!(
        h.query_by_label_contains("1 changed, 0 added, 0 removed")
            .is_some(),
        "apk compare counts row missing: {:?}",
        h.state().studio.apk_compare_error
    );
    assert!(
        h.query_by_label_contains("APK grew").is_some(),
        "apk compare summary row missing"
    );

    // The report rows grow the window: settle before clicking.
    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.apk_compare_open);
    assert!(h.query_by_label("Compare APKs").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn resources_button_opens_the_packaged_resources_dialog() {
    let root = project_with("dialog-restable", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.restable_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Resources").click_accesskit();
    h.run();
    assert!(h.state().studio.restable_open, "Resources did not open");
    assert!(
        h.query_by_label("Packaged Resources").is_some(),
        "Packaged Resources window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    // A minimal `aapt2 dump resources` text: one string with one config.
    h.state_mut().studio.restable_dump_text = "\
Package name=com.example.studio id=0x7f
  type string id=0x0b
    resource 0x7f0b0012 string/app_name
      config default
        (string8) \"Rust Studio\"
"
    .to_string();
    h.run();
    h.run();
    h.get_by_label("Show values").click();
    h.run();
    assert!(
        h.query_by_label_contains("0x7f0b0012 string/app_name")
            .is_some(),
        "resource set row missing: {:?}",
        h.state().studio.restable_error
    );
    assert!(
        h.query_by_label_contains("default: Rust Studio").is_some(),
        "resource value row missing"
    );

    // The variant rows grow the window: settle before clicking.
    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.restable_open);
    assert!(h.query_by_label("Packaged Resources").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn compare_dirs_button_opens_the_directory_compare_window() {
    let root = project_with("dialog-dircompare", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.dircompare_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Git").click();
    // The Git panel keeps animating its scrollbars for a few frames.
    h.run_steps(8);
    h.get_by_label("Compare Dirs").click_accesskit();
    h.run();
    assert!(
        h.state().studio.dircompare_open,
        "Compare Dirs did not open"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_by_label("Compare Directories").is_some(),
        "Compare Directories window missing"
    );

    // One identical file and one changed: both classified rows appear.
    h.state_mut().studio.dircompare_left = "a.txt 3 abc\nb.txt 4 def".to_string();
    h.state_mut().studio.dircompare_right = "a.txt 3 abc\nb.txt 5 xyz".to_string();
    h.run();
    assert!(
        h.query_by_label_contains("1 changed").is_some(),
        "changed count missing from the summary"
    );
    assert!(
        h.query_by_label_contains("1 identical").is_some(),
        "identical count missing from the summary"
    );
    assert!(
        h.query_all_by_label("a.txt").count() >= 1,
        "identical file row missing"
    );
    assert!(
        h.query_by_label("identical").is_some(),
        "identical kind row missing"
    );

    h.run();
    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.dircompare_open);
    assert!(h.query_by_label("Compare Directories").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn standby_bucket_button_opens_the_app_standby_dialog() {
    let root = project_with("dialog-standby", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.standby_open);

    h.get_by_label("Build").click();
    h.run();
    // The device menu refreshes devices on first open; mark them loaded so the
    // dialog test does not spawn adb.
    h.state_mut().studio.devices_loaded = true;
    h.get_by_label("No devices v").click();
    h.run();
    h.get_by_label("Standby bucket…").click_accesskit();
    h.run();
    assert!(h.state().studio.standby_open, "Standby bucket did not open");
    assert!(
        h.query_by_label("App Standby Bucket").is_some(),
        "App Standby Bucket window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    // The combo shows the current bucket; the package field carries its value.
    h.state_mut().studio.standby_package = "com.example.app".to_string();
    h.run();
    assert!(
        h.query_all_by_label("Bucket").count() >= 1,
        "bucket combo missing"
    );
    let values: Vec<String> = h
        .get_all_by_role(egui::accesskit::Role::TextInput)
        .filter_map(|node| node.value())
        .collect();
    assert!(
        values.iter().any(|value| value == "com.example.app"),
        "package value missing: {values:?}"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.standby_open);
    assert!(h.query_by_label("App Standby Bucket").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn unified_button_opens_the_unified_diff_toggle_window() {
    let root = project_with("dialog-unified", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.unified_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Git").click();
    // The Git panel keeps animating its scrollbars for a few frames.
    h.run_steps(8);
    h.get_by_label("Unified").click_accesskit();
    h.run();
    assert!(h.state().studio.unified_open, "Unified did not open");
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_by_label("Toggle Unified Diff").is_some(),
        "Toggle Unified Diff window missing"
    );

    // One changed row and one unchanged row: the summary counts both views.
    h.state_mut().studio.unified_text = "12 old | 12 new\n13 same | 13 same".to_string();
    h.state_mut().studio.unified_view = false;
    h.run();
    assert!(
        h.query_by_label_contains("3 row(s): 1 removed, 1 added, 1 context")
            .is_some(),
        "unified summary row missing"
    );
    assert!(
        h.query_by_label_contains("L12 old | R12 new").is_some(),
        "side-by-side row missing"
    );

    h.run();
    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.unified_open);
    assert!(h.query_by_label("Toggle Unified Diff").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn packages_button_opens_the_packages_dialog() {
    let root = project_with("dialog-packages", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.pkglist_open);

    h.get_by_label("Build").click();
    h.run();
    // The device menu refreshes devices on first open; mark them loaded so the
    // dialog test does not spawn adb.
    h.state_mut().studio.devices_loaded = true;
    h.get_by_label("No devices v").click();
    h.run();
    h.get_by_label("Packages…").click_accesskit();
    h.run();
    assert!(h.state().studio.pkglist_open, "Packages did not open");
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Packages").count() >= 1,
        "Packages window missing"
    );
    assert!(
        h.query_by_label_contains("adb shell pm list packages")
            .is_some(),
        "package listing command row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.pkglist_open);
    assert_eq!(h.query_all_by_label("Packages").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn json_path_shortcut_opens_the_json_path_dialog() {
    let root = project_with(
        "dialog-json-path",
        &[("data.json", "{\"dependencies\":[{\"name\":\"core\"}]}")],
    );
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.json_path_open);

    h.get_by_label("Build").click();
    h.run();
    h.state_mut()
        .studio
        .open_at_line(&root.join("data.json"), 1);
    h.run();
    h.key_press_modifiers(
        egui::Modifiers::COMMAND
            .plus(egui::Modifiers::ALT)
            .plus(egui::Modifiers::SHIFT),
        egui::Key::J,
    );
    h.run();
    assert!(h.state().studio.json_path_open, "JSON Path did not open");
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("JSON Path").count() >= 1,
        "JSON Path window missing"
    );

    h.state_mut().studio.json_path_query = "/dependencies/0/name".to_string();
    h.run();
    h.run();
    h.get_by_label("Resolve").click();
    h.run();
    assert!(
        h.query_by_label_contains("core").is_some(),
        "resolved value row missing: {:?}",
        h.state().studio.json_path_result
    );

    // The result row grows the window: settle before clicking.
    h.run();
    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.json_path_open);
    assert_eq!(h.query_all_by_label("JSON Path").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn convert_shortcut_opens_the_convert_dialog() {
    let root = project_with("dialog-convert", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.convert_open);

    h.get_by_label("Build").click();
    h.run();
    h.key_press_modifiers(
        egui::Modifiers::COMMAND
            .plus(egui::Modifiers::ALT)
            .plus(egui::Modifiers::SHIFT),
        egui::Key::C,
    );
    h.run();
    assert!(h.state().studio.convert_open, "Convert did not open");
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Convert").count() >= 1,
        "Convert window missing"
    );
    assert!(
        h.query_by_label("Base64 Encode").is_some(),
        "conversion row missing"
    );

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.convert_open);
    assert_eq!(h.query_all_by_label("Convert").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn string_array_shortcut_opens_the_array_reorder_dialog() {
    let root = project_with(
        "dialog-array",
        &[(
            "app/src/main/res/values/strings.xml",
            "<resources>\n<string-array name=\"planets\">\n<item>Mercury</item>\n<item>Venus</item>\n</string-array>\n</resources>\n",
        )],
    );
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.array_open);

    h.get_by_label("Build").click();
    h.run();
    h.state_mut()
        .studio
        .open_at_line(&root.join("app/src/main/res/values/strings.xml"), 1);
    h.run();
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::R);
    h.run();
    assert!(h.state().studio.array_open, "String array did not open");
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_by_label("String array").is_some(),
        "String array window missing"
    );
    assert!(
        h.query_by_label("0: Mercury").is_some(),
        "first item row missing"
    );
    assert!(
        h.query_by_label("1: Venus").is_some(),
        "second item row missing"
    );

    // Down on the first item swaps the two entries.
    h.get_by_label("Down").click();
    h.run();
    assert!(
        h.query_by_label("0: Venus").is_some(),
        "reordered first row missing"
    );
    assert!(
        h.query_by_label("1: Mercury").is_some(),
        "reordered second row missing"
    );

    h.run();
    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.array_open);
    assert!(h.query_by_label("String array").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn emoji_shortcut_opens_the_emoji_picker() {
    let root = project_with("dialog-emoji", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.emojis_open);

    h.get_by_label("Build").click();
    h.run();
    // The app draws tofu for emoji it has no font for (the epaint default);
    // kittest turns missing glyphs into panics, so restore the app policy.
    h.ctx
        .set_missing_glyph_policy(egui::MissingGlyphPolicy::Tofu);
    h.key_press_modifiers(
        egui::Modifiers::COMMAND
            .plus(egui::Modifiers::ALT)
            .plus(egui::Modifiers::SHIFT),
        egui::Key::E,
    );
    h.run();
    assert!(h.state().studio.emojis_open, "Emoji did not open");
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Emoji").count() >= 1,
        "Emoji window missing"
    );
    assert!(h.query_by_label("😀").is_some(), "emoji row missing");

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.emojis_open);
    assert_eq!(h.query_all_by_label("Emoji").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn filter_lines_shortcut_opens_the_line_filter_dialog() {
    let root = project_with(
        "dialog-line-filter",
        &[("notes.txt", "alpha\nbeta\ngamma\n")],
    );
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.line_filter_open);

    h.get_by_label("Build").click();
    h.run();
    h.state_mut()
        .studio
        .open_at_line(&root.join("notes.txt"), 1);
    h.run();
    h.key_press_modifiers(
        egui::Modifiers::COMMAND
            .plus(egui::Modifiers::ALT)
            .plus(egui::Modifiers::SHIFT),
        egui::Key::L,
    );
    h.run();
    assert!(
        h.state().studio.line_filter_open,
        "Filter Lines did not open"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Filter Lines").count() >= 1,
        "Filter Lines window missing"
    );
    assert!(
        h.query_by_label("Applies to the selection, or the whole file")
            .is_some(),
        "filter scope row missing"
    );

    // Keep only the matching line: the document shrinks to it.
    h.state_mut().studio.line_filter_query = "beta".to_string();
    h.run();
    h.run();
    h.get_by_label("Keep matching").click();
    h.run();
    let text = editor_text(&h);
    assert!(text.contains("beta"), "matching line was dropped: {text:?}");
    assert!(
        !text.contains("alpha") && !text.contains("gamma"),
        "non-matching lines survived: {text:?}"
    );

    // Applying the filter closes the dialog itself.
    h.run();
    assert!(!h.state().studio.line_filter_open);
    assert_eq!(h.query_all_by_label("Filter Lines").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn ninepatch_shortcut_opens_the_regions_dialog() {
    let root = project_with("dialog-ninepatch", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.ninepatch_open);

    h.get_by_label("Build").click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::N);
    h.run();
    assert!(h.state().studio.ninepatch_open, "Nine-patch did not open");
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Nine-patch regions").count() >= 1,
        "Nine-patch regions window missing"
    );

    // A 9x9 patch: top/left stretch markers, bottom/right content markers.
    h.state_mut().studio.ninepatch_border =
        "9x9 2,0 3,0 4,0 0,2 0,3 0,4 2,8 3,8 4,8 8,2 8,3 8,4".to_string();
    h.run();
    assert!(
        h.query_by_label_contains("9x9: regions valid").is_some(),
        "nine-patch report row missing: {:?}",
        h.state().studio.ninepatch_report()
    );

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.ninepatch_open);
    assert_eq!(h.query_all_by_label("Nine-patch regions").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn animated_vector_shortcut_opens_the_timeline() {
    let root = project_with("dialog-anim-vector", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.anim_open);

    h.get_by_label("Build").click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::A);
    h.run();
    assert!(h.state().studio.anim_open, "Animated vector did not open");
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Animated vector").count() >= 1,
        "Animated vector window missing"
    );
    assert!(
        h.query_by_label_contains("keyframe(s)").is_some(),
        "timeline label row missing"
    );

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.anim_open);
    assert_eq!(h.query_all_by_label("Animated vector").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn templates_shortcut_opens_the_live_template_dialog() {
    let root = project_with("dialog-templates", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.templates_open);

    h.get_by_label("Build").click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::J);
    h.run();
    assert!(
        h.state().studio.templates_open,
        "Insert Live Template did not open"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Insert Live Template").count() >= 1,
        "Insert Live Template window missing"
    );
    assert!(
        h.query_by_label_contains("Print a line to standard output")
            .is_some(),
        "template row missing"
    );

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.templates_open);
    assert_eq!(h.query_all_by_label("Insert Live Template").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn surround_shortcut_wraps_the_caret() {
    let root = project_with("dialog-surround", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.surround_open);

    h.get_by_label("Build").click();
    h.run();
    h.state_mut().studio.open_at_line(&root.join("a.txt"), 1);
    h.run();
    h.key_press_modifiers(
        egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
        egui::Key::T,
    );
    h.run();
    assert!(h.state().studio.surround_open, "Surround With did not open");
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Surround With").count() >= 1,
        "Surround With window missing"
    );
    assert!(
        h.query_by_label("if").is_some(),
        "surround template row missing"
    );

    // Choosing a template wraps the caret's word and closes the dialog.
    h.get_by_label("if").click();
    h.run();
    let text = editor_text(&h);
    assert!(
        text.contains("if () {"),
        "surround was not applied: {text:?}"
    );
    assert!(!h.state().studio.surround_open);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn clipboard_shortcut_opens_the_clipboard_history() {
    let root = project_with("dialog-clipboard", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.clipboard_open);

    h.get_by_label("Build").click();
    h.run();
    h.key_press_modifiers(
        egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
        egui::Key::V,
    );
    h.run();
    assert!(
        h.state().studio.clipboard_open,
        "Clipboard History did not open"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Clipboard History").count() >= 1,
        "Clipboard History window missing"
    );
    assert!(
        h.query_by_label("Nothing copied yet").is_some(),
        "empty-state row missing"
    );

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.clipboard_open);
    assert_eq!(h.query_all_by_label("Clipboard History").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn overlay_shortcut_opens_the_provenance_dialog() {
    let root = project_with("dialog-overlay", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.overlay_open);

    h.get_by_label("Build").click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::O);
    h.run();
    assert!(
        h.state().studio.overlay_open,
        "Overlay provenance did not open"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Overlay provenance").count() >= 1,
        "Overlay provenance window missing"
    );
    assert!(
        h.query_by_label("Resource type").is_some(),
        "overlay grid row missing"
    );

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.overlay_open);
    assert_eq!(h.query_all_by_label("Overlay provenance").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn go_to_line_shortcut_moves_the_caret() {
    let root = project_with("dialog-goto-line", &[("notes.txt", "one\ntwo\nthree\n")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.goto_line_open);

    h.get_by_label("Build").click();
    h.run();
    h.state_mut()
        .studio
        .open_at_line(&root.join("notes.txt"), 1);
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::G);
    h.run();
    assert!(h.state().studio.goto_line_open, "Go to Line did not open");
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Go to Line").count() >= 1,
        "Go to Line window missing"
    );

    h.state_mut().studio.goto_line_query = "3".to_string();
    h.run();
    h.run();
    h.get_by_label("Go").click();
    h.run();
    assert_eq!(h.state().studio.cursor.0, 3, "caret did not move to line 3");
    assert!(
        !h.state().studio.goto_line_open,
        "Go did not close the dialog"
    );
    assert_eq!(h.query_all_by_label("Go to Line").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn go_to_file_shortcut_lists_project_files() {
    let root = project_with("dialog-goto-file", &[("alpha.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.goto_file_open);

    h.get_by_label("Build").click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::O);
    h.run();
    assert!(h.state().studio.goto_file_open, "Go to File did not open");
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Go to File").count() >= 1,
        "Go to File window missing"
    );
    assert!(
        h.query_all_by_label("alpha.txt").count() >= 1,
        "file candidate row missing"
    );

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.goto_file_open);
    assert_eq!(h.query_all_by_label("Go to File").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn plural_shortcut_inserts_a_quantity() {
    let values = "app/src/main/res/values/strings.xml";
    let root = project_with(
        "dialog-plural",
        &[(
            values,
            "<resources>\n<plurals name=\"songs\">\n<item quantity=\"other\">%d songs</item>\n</plurals>\n</resources>\n",
        )],
    );
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.plural_open);

    h.get_by_label("Build").click();
    h.run();
    h.state_mut().studio.open_at_line(&root.join(values), 1);
    h.run();
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::Q);
    h.run();
    assert!(h.state().studio.plural_open, "Plural quantity did not open");
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Plural quantity").count() >= 1,
        "Plural quantity window missing"
    );
    // The combo is announced as "Quantity" beside the visible label.
    assert!(
        h.query_all_by_label("Quantity").count() >= 1,
        "quantity row missing"
    );

    h.state_mut().studio.plural_quantity = "one".to_string();
    h.state_mut().studio.plural_value = "%d song".to_string();
    h.run();
    h.run();
    h.get_by_label("Insert").click();
    h.run();
    let text = editor_text(&h);
    assert!(
        text.contains("quantity=\"one\""),
        "plural item was not inserted: {text:?}"
    );

    h.run();
    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.plural_open);
    assert_eq!(h.query_all_by_label("Plural quantity").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn recent_files_shortcut_opens_the_recent_list() {
    let root = project_with("dialog-recent-files", &[("alpha.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.recent_files_open);

    // The list is normally filled by opened files; seed it directly.
    h.state_mut().studio.recent_files = vec![root.join("alpha.txt")];
    h.get_by_label("Build").click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::E);
    h.run();
    assert!(
        h.state().studio.recent_files_open,
        "Recent Files did not open"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Recent Files").count() >= 1,
        "Recent Files window missing"
    );
    assert!(
        h.query_all_by_label_contains("alpha.txt").count() >= 1,
        "recent file row missing"
    );

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.recent_files_open);
    assert_eq!(h.query_all_by_label("Recent Files").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn new_file_shortcut_creates_the_typed_path() {
    let root = project_with("dialog-new-file", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.new_file_open);

    h.get_by_label("Build").click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::Insert);
    h.run();
    assert!(h.state().studio.new_file_open, "New File did not open");
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("New File").count() >= 1,
        "New File window missing"
    );
    assert!(
        h.query_by_label("Path relative to the project root")
            .is_some(),
        "path row missing"
    );

    h.state_mut().studio.new_file_query = "generated/Extra.kt".to_string();
    h.run();
    h.run();
    h.get_by_label("Create").click();
    h.run();
    assert!(
        root.join("generated/Extra.kt").is_file(),
        "typed path was not created"
    );
    assert!(!h.state().studio.new_file_open);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn go_to_class_shortcut_lists_project_symbols() {
    let root = project_with(
        "dialog-class-search",
        &[(
            "app/src/main/java/com/demo/Alpha.kt",
            "class Alpha {\n    fun beta() {}\n}\n",
        )],
    );
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.class_search_open);

    h.get_by_label("Build").click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::N);
    h.run();
    assert!(
        h.state().studio.class_search_open,
        "Go to Class did not open"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Go to Class").count() >= 1,
        "Go to Class window missing"
    );

    h.state_mut().studio.class_search_query = "Alpha".to_string();
    h.run();
    h.run();
    assert!(
        h.query_all_by_label_contains("C Alpha").count() >= 1,
        "class candidate row missing"
    );

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.class_search_open);
    assert_eq!(h.query_all_by_label("Go to Class").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn file_structure_shortcut_lists_members() {
    let root = project_with(
        "dialog-file-structure",
        &[("Alpha.kt", "class Alpha {\n    fun beta() {}\n}\n")],
    );
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.file_structure_open);

    h.get_by_label("Build").click();
    h.run();
    h.state_mut().studio.open_at_line(&root.join("Alpha.kt"), 1);
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F12);
    h.run();
    assert!(
        h.state().studio.file_structure_open,
        "File Structure did not open"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("File Structure").count() >= 1,
        "File Structure window missing"
    );
    assert!(
        h.query_by_label_contains("beta").is_some(),
        "member row missing"
    );

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.file_structure_open);
    assert_eq!(h.query_all_by_label("File Structure").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn bug_report_button_opens_the_device_bug_report_dialog() {
    let root = project_with("dialog-bug-report", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.bugreport_open);

    h.get_by_label("Build").click();
    h.run();
    // The device menu refreshes devices on first open; mark them loaded so the
    // dialog test does not spawn adb.
    h.state_mut().studio.devices_loaded = true;
    h.get_by_label("No devices v").click();
    h.run();
    h.get_by_label("Bug report…").click_accesskit();
    h.run();
    assert!(h.state().studio.bugreport_open, "Bug report did not open");
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Device Bug Report").count() >= 1,
        "Device Bug Report window missing"
    );
    assert!(
        h.query_by_label("Saved zip").is_some(),
        "saved zip row missing"
    );

    h.run();
    h.run();
    h.get_by_label("Close").click_accesskit();
    h.run();
    h.run();
    assert!(
        !h.state().studio.bugreport_open,
        "Close did not dismiss the bug report; {} Close node(s)",
        h.query_all_by_label("Close").count()
    );
    assert_eq!(h.query_all_by_label("Device Bug Report").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn gui_source_has_no_mojibake_labels() {
    // Mojibake baked into the source shows up verbatim in user-visible labels:
    // UTF-8 bytes decoded as CP437 ("Γ…") or Windows-1252 ("â€¦", "Â·"). The
    // source must stay clean so no label regresses to garbage.
    let source = include_str!("../src/gui.rs");
    for bad in ["\u{FFFD}", "Γ", "â€", "Ã©", "ðŸ", "Â·"] {
        assert!(
            !source.contains(bad),
            "src/gui.rs contains the mojibake sequence {bad:?}"
        );
    }
}

#[test]
fn recent_locations_shortcut_lists_the_last_jumps() {
    let root = project_with(
        "dialog-recent-locations",
        &[("a.txt", "alpha"), ("b.txt", "beta")],
    );
    let mut h = wide_harness(&root);
    h.run();
    // open_at_line is the jump that records a location; a plain tree click does not.
    h.state_mut().studio.open_at_line(&root.join("a.txt"), 1);
    h.run();
    h.state_mut().studio.open_at_line(&root.join("b.txt"), 1);
    h.run();
    assert!(!h.state().studio.recent_locations_open);

    h.get_by_label("Build").click();
    h.run();
    h.key_press_modifiers(
        egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
        egui::Key::E,
    );
    h.run();
    assert!(
        h.state().studio.recent_locations_open,
        "Ctrl+Shift+E did not open Recent Locations"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Recent Locations").count() >= 1,
        "Recent Locations window missing"
    );
    // Newest jump first: b.txt was opened after a.txt.
    assert!(
        h.query_by_label("b.txt:1").is_some(),
        "recent location row missing: {:?}",
        h.state().studio.recent_locations.entries()
    );

    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!h.state().studio.recent_locations_open);
    assert_eq!(h.query_all_by_label("Recent Locations").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn type_hierarchy_shortcut_lists_supertypes_and_subtypes() {
    let root = project_with(
        "dialog-type-hierarchy",
        &[(
            "Types.kt",
            "open class Root\nopen class Base : Root()\nclass Child : Base()\nclass GrandChild : Child()\n",
        )],
    );
    let path = root.join("Types.kt");
    let mut h = wide_harness(&root);
    h.run();
    h.state_mut().studio.open_at_line(&path, 2);
    h.run();
    // Put the caret inside the word Child, which names the hierarchy root.
    let text = h.state().studio.doc().unwrap().text.clone();
    let byte = text.find("Child").unwrap();
    let caret = text[..byte].chars().count();
    h.state_mut().studio.restore_editor = Some((path, caret, caret));
    h.run();
    h.run();
    assert!(!h.state().studio.type_hierarchy_open);

    h.get_by_label("Build").click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::H);
    h.run();
    assert!(
        h.state().studio.type_hierarchy_open,
        "Ctrl+H did not open Type Hierarchy: {:?}",
        h.state().studio.banner
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Type Hierarchy - Child").count() >= 1,
        "Type Hierarchy window missing"
    );
    assert!(
        h.query_by_label("» Base").is_some(),
        "supertype row missing: {:?}",
        h.state().studio.type_hierarchy_nodes
    );
    assert!(
        h.query_by_label("» Root").is_some(),
        "transitive supertype row missing"
    );
    assert!(
        h.query_by_label("» GrandChild").is_some(),
        "subtype row missing"
    );

    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!h.state().studio.type_hierarchy_open);
    assert_eq!(h.query_all_by_label("Type Hierarchy - Child").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn call_hierarchy_shortcut_lists_callers() {
    let root = project_with(
        "dialog-call-hierarchy",
        &[(
            "Calls.kt",
            "fun target() {}\nfun middle() { target() }\nfun outer() { middle() }\n",
        )],
    );
    let path = root.join("Calls.kt");
    let mut h = wide_harness(&root);
    h.run();
    h.state_mut().studio.open_at_line(&path, 1);
    h.run();
    // The word under the caret names the function whose callers are listed.
    let text = h.state().studio.doc().unwrap().text.clone();
    let byte = text.find("target").unwrap();
    let caret = text[..byte].chars().count();
    h.state_mut().studio.restore_editor = Some((path, caret, caret));
    h.run();
    h.run();
    assert!(!h.state().studio.call_hierarchy_open);

    h.get_by_label("Build").click();
    h.run();
    h.key_press_modifiers(
        egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
        egui::Key::C,
    );
    h.run();
    assert!(
        h.state().studio.call_hierarchy_open,
        "Ctrl+Alt+C did not open Call Hierarchy: {:?}",
        h.state().studio.banner
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Call Hierarchy - target").count() >= 1,
        "Call Hierarchy window missing"
    );
    assert!(
        h.query_by_label("• middle").is_some(),
        "caller row missing: {:?}",
        h.state().studio.call_hierarchy_nodes
    );
    assert!(
        h.query_by_label("» outer").is_some(),
        "transitive caller row missing"
    );

    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!h.state().studio.call_hierarchy_open);
    assert_eq!(h.query_all_by_label("Call Hierarchy - target").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn cpu_profile_palette_action_attributes_folded_stacks() {
    let root = project_with("dialog-cpu-profile", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.cpu_profile_open);

    h.get_by_label("Build").click();
    h.run();
    h.state_mut().studio.command_palette_open = true;
    h.state_mut().studio.command_palette_query = "CPU Profile".to_string();
    h.run();
    h.get_by_label("CPU Profile").click();
    h.run();
    assert!(
        h.state().studio.cpu_profile_open,
        "the CPU Profile action did not open the window"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("CPU Profile").count() >= 1,
        "CPU Profile window missing"
    );

    // Two folded stacks: the leaf Work owns 12 self samples, Main 4.
    h.state_mut().studio.cpu_sample_text =
        "com.app.Main;com.app.Work 12\ncom.app.Main 4\n".to_string();
    h.run();
    h.run();
    h.get_by_label("Attribute samples").click();
    h.run();
    assert!(
        h.query_by_label("Self time by method").is_some(),
        "self-time header missing"
    );
    assert!(
        h.query_by_label("    12  com.app.Work").is_some(),
        "leaf self-time row missing: {:?}",
        h.state().studio.cpu_sample_rows
    );
    assert!(
        h.query_by_label("Flame tree (inclusive)").is_some(),
        "flame tree missing"
    );

    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!h.state().studio.cpu_profile_open);
    assert_eq!(h.query_all_by_label("CPU Profile").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn task_output_palette_action_opens_the_build_output_window() {
    let root = project_with("dialog-task-output", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.task_output_open);

    h.get_by_label("Build").click();
    h.run();
    h.state_mut().studio.command_palette_open = true;
    h.state_mut().studio.command_palette_query = "Task Output".to_string();
    h.run();
    h.get_by_label("Task Output").click();
    h.run_steps(6);
    assert!(
        h.state().studio.task_output_open,
        "the Task Output action did not open the window"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Task Output").count() >= 1,
        "Task Output window missing"
    );
    assert!(
        h.query_by_label("No build output yet. Run a build first.")
            .is_some(),
        "empty-state row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.task_output_open);
    assert_eq!(h.query_all_by_label("Task Output").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn foreground_service_button_verifies_notification_and_service_dumps() {
    let root = project_with("dialog-fgservice", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.fgservice_open);

    h.get_by_label("Build").click();
    h.run();
    // A pre-set SDK error keeps Device Manager's refresh off the machine.
    h.state_mut().studio.sdk_error = Some("no sdk in test".to_string());
    h.state_mut().studio.device_manager_open = true;
    h.run();
    h.get_by_label("Foreground service…").click_accesskit();
    h.run();
    assert!(
        h.state().studio.fgservice_open,
        "Foreground service did not open"
    );
    assert!(
        h.query_all_by_label("Foreground Service Fixture").count() >= 1,
        "Foreground Service Fixture window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    // The dumps that a healthy fixture posts and the system reports.
    h.state_mut().studio.fgservice_notification_dump =
        "android.title=CharSequence (Fixture running)\n\
         android.text=CharSequence (Foreground service active)\n"
            .to_string();
    h.state_mut().studio.fgservice_service_dump =
        "ServiceRecord{1a2b u0 com.example.fixture/.FixtureService}\n\
         \x20 isForeground=true foregroundId=42\n"
            .to_string();
    h.run();
    h.run();
    h.get_by_label("Verify dumps").click();
    h.run();
    assert!(
        h.query_by_label_contains("Verified: notification and foreground state.")
            .is_some(),
        "verified row missing: {:?}",
        h.state().studio.fgservice_message
    );

    // The message grows the window: settle before clicking.
    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.fgservice_open);
    assert_eq!(
        h.query_all_by_label("Foreground Service Fixture").count(),
        0
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn bundle_targeting_button_explains_splits_for_two_devices() {
    let root = project_with("dialog-bundle-targeting", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.bundle_targeting_open);

    h.get_by_label("Build").click();
    h.run();
    // A pre-set SDK error keeps Device Manager's refresh off the machine.
    h.state_mut().studio.sdk_error = Some("no sdk in test".to_string());
    h.state_mut().studio.device_manager_open = true;
    h.run();
    h.get_by_label("Bundle targeting...").click_accesskit();
    h.run();
    assert!(
        h.state().studio.bundle_targeting_open,
        "Bundle targeting did not open"
    );
    assert!(
        h.query_all_by_label("Bundle Targeting").count() >= 1,
        "Bundle Targeting window missing"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();

    h.state_mut().studio.bundle_target_splits =
        "base:\narm64: abi=arm64-v8a\nx86: abi=x86\n".to_string();
    h.state_mut().studio.bundle_target_spec_a =
        "api=34 abi=arm64-v8a density=xxhdpi languages=en".to_string();
    h.state_mut().studio.bundle_target_spec_b =
        "api=30 abi=x86 density=hdpi languages=de".to_string();
    h.run();
    h.run();
    h.get_by_label("Explain").click();
    h.run();
    assert!(
        h.query_by_label("device 1: api 34 arm64-v8a xxhdpi en")
            .is_some(),
        "device header row missing: {:?}",
        h.state().studio.bundle_target_report
    );
    assert!(
        h.query_by_label("arm64: delivered (abi arm64-v8a)")
            .is_some(),
        "delivered split row missing"
    );

    // The report rows grow the window: settle before clicking.
    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.bundle_targeting_open);
    assert_eq!(h.query_all_by_label("Bundle Targeting").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn inspect_manifest_button_opens_the_binary_manifest_window() {
    let root = project_with("dialog-manifest-inspector", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.manifest_inspect_open);

    h.get_by_label("Build").click();
    h.run();
    h.state_mut().studio.apk_analyzer_open = true;
    h.run();
    h.get_by_label("Inspect manifest").click_accesskit();
    h.run();
    assert!(
        h.state().studio.manifest_inspect_open,
        "Inspect manifest did not open the window"
    );
    // Leave only the inspector, so its Close is unambiguous.
    h.state_mut().studio.apk_analyzer_open = false;
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Binary Manifest").count() >= 1,
        "Binary Manifest window missing"
    );
    assert!(
        h.query_by_label("Manifest path").is_some(),
        "manifest path row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.manifest_inspect_open);
    assert_eq!(h.query_all_by_label("Binary Manifest").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn settings_shortcut_opens_the_settings_window() {
    let root = project_with("dialog-settings", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.settings_open);

    h.get_by_label("Build").click();
    h.run();
    h.key_press_modifiers(
        egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
        egui::Key::S,
    );
    h.run();
    assert!(
        h.state().studio.settings_open,
        "Ctrl+Alt+S did not open Settings"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Settings").count() >= 1,
        "Settings window missing"
    );
    assert!(
        h.query_all_by_label("Font size").count() >= 1,
        "Font size row missing"
    );

    // Escape dismisses the window without applying settings, so the test
    // never writes the user's real workspace.json.
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!h.state().studio.settings_open);
    assert_eq!(h.query_all_by_label("Settings").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn local_history_shortcut_opens_the_history_window() {
    let root = project_with("dialog-local-history", &[("Main.kt", "fun main() {}\n")]);
    let mut h = wide_harness(&root);
    h.state_mut().studio.open_at_line(&root.join("Main.kt"), 1);
    h.run();
    assert!(!h.state().studio.local_history_open);

    h.get_by_label("Build").click();
    h.run();
    h.key_press_modifiers(
        egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
        egui::Key::H,
    );
    h.run();
    assert!(
        h.state().studio.local_history_open,
        "Ctrl+Alt+H did not open Local History"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Local History").count() >= 1,
        "Local History window missing"
    );
    assert!(
        h.query_by_label("No saved revisions for this file")
            .is_some(),
        "empty-history row missing"
    );

    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.local_history_open);
    assert_eq!(h.query_all_by_label("Local History").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn source_roots_palette_action_opens_the_source_roots_window() {
    let root = project_with(
        "dialog-source-roots",
        &[(
            "app/src/main/java/dev/rstudio/MainActivity.java",
            "class A {}\n",
        )],
    );
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.source_roots_open);

    h.get_by_label("Build").click();
    h.run();
    h.state_mut().studio.command_palette_open = true;
    h.state_mut().studio.command_palette_query = "Source Roots".to_string();
    h.run();
    h.get_by_label("Source Roots").click();
    h.run();
    assert!(
        h.state().studio.source_roots_open,
        "Source Roots palette action did not open the window"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Source Roots").count() >= 1,
        "Source Roots window missing"
    );
    assert!(
        h.query_by_label_contains("[handwritten] java").is_some(),
        "handwritten java root row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.source_roots_open);
    assert_eq!(h.query_all_by_label("Source Roots").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn build_analyzer_palette_action_opens_the_analyzer_window() {
    let root = project_with("dialog-build-analyzer", &[("a.txt", "alpha")]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.build_analyzer_open);

    h.get_by_label("Build").click();
    h.run();
    h.state_mut().studio.command_palette_open = true;
    h.state_mut().studio.command_palette_query = "Build Analyzer".to_string();
    h.run();
    h.get_by_label("Build Analyzer").click();
    h.run();
    assert!(
        h.state().studio.build_analyzer_open,
        "Build Analyzer palette action did not open the window"
    );
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    assert!(
        h.query_all_by_label("Build Analyzer").count() >= 1,
        "Build Analyzer window missing"
    );
    assert!(
        h.query_by_label("Load a Gradle profile or build log to see where time goes.")
            .is_some(),
        "empty-analyzer row missing"
    );

    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.build_analyzer_open);
    assert_eq!(h.query_all_by_label("Build Analyzer").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn portable_settings_import_names_only_the_transferred_keys() {
    let root = project_with("dialog-portable-import", &[("a.txt", "alpha")]);
    let settings_file = root.join("portable-settings.json");
    // Two keys whose values differ from the defaults, so an import that only
    // reports changed keys still reports both.
    fs::write(
        &settings_file,
        "{\n  \"editor.fontSize\": \"15\",\n  \"editor.softWrap\": \"true\"\n}\n",
    )
    .unwrap();
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.settings_open);

    h.get_by_label("Build").click();
    h.run();
    h.key_press_modifiers(
        egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT),
        egui::Key::S,
    );
    h.run();
    assert!(
        h.state().studio.settings_open,
        "Ctrl+Alt+S did not open Settings"
    );

    // Narrow the window to the portable section so the path field and Import
    // button are laid out together.
    let search = h.get_by(|node| {
        node.role() == egui::accesskit::Role::TextInput
            && node.placeholder() == Some("font size, zoom, wrap...")
    });
    search.set_text_value_accesskit("Portable settings");
    h.run();

    // The portable path is a plain text field (no native file dialog), so the
    // test injects the temp file path exactly like a user typing it.
    let path_field = h.get_by(|node| {
        node.role() == egui::accesskit::Role::TextInput
            && node.placeholder() == Some("settings.txt")
    });
    path_field.set_text_value_accesskit(&settings_file.display().to_string());
    h.run();
    h.get_by_label("Import").click_accesskit();
    h.run();
    h.run();

    assert_eq!(h.state().studio.editor_settings.font_size, 15.0);
    assert!(h.state().studio.editor_settings.soft_wrap);

    let report = h
        .query_by_label_contains("Imported 2 setting(s):")
        .expect("import report missing");
    let report_text = report.value().unwrap_or_default();
    let mut names: Vec<&str> = report_text
        .split_once(": ")
        .map(|(_, rest)| rest.split(", ").collect())
        .unwrap_or_default();
    names.sort_unstable();
    assert_eq!(
        names,
        vec!["editor.fontSize", "editor.softWrap"],
        "import report must name only the transferred settings, not the catalog: {report_text:?}"
    );

    // Escape dismisses the window without applying settings, so the test
    // never writes the user's real workspace.json.
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(
        !h.state().studio.settings_open,
        "Escape did not close Settings"
    );
    assert_eq!(
        h.query_all_by_label_contains("Imported 2 setting(s):")
            .count(),
        0,
        "import report survived closing Settings"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn commit_button_opens_the_commit_changes_window() {
    let root = project_with("dialog-commit", &[("a.txt", "alpha")]);
    git_in(&root, &["init", "-q"]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.commit_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Git").click();
    h.run_steps(8);
    // The Git panel lists changed files asynchronously after a refresh.
    h.get_by_label("Refresh").click_accesskit();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !h
        .state()
        .studio
        .git_files
        .iter()
        .any(|file| file.path == "a.txt")
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run();
    }
    assert!(
        h.state()
            .studio
            .git_files
            .iter()
            .any(|file| file.path == "a.txt"),
        "git status did not list the changed file"
    );
    h.get_by_label("Commit…").click_accesskit();
    h.run();
    assert!(
        h.state().studio.commit_open,
        "Commit… did not open: {:?}",
        h.state().studio.banner
    );
    // The Commit window is hosted by the Git view, so the panel stays open.
    assert!(
        h.query_by_label("Commit Changes").is_some(),
        "Commit Changes window missing"
    );
    // One row per changed file; nothing is selected yet, so the plan says why.
    let checkbox = h.get_by(|node| {
        node.role() == egui::accesskit::Role::CheckBox && node.label().as_deref() == Some("a.txt")
    });
    assert!(
        h.query_by_label("no files selected").is_some(),
        "empty-selection warning missing"
    );

    checkbox.click_accesskit();
    h.run();
    assert!(
        h.query_by_label("commit message is empty").is_some(),
        "empty-message warning missing"
    );

    let message = h.get_by(|node| {
        node.role() == egui::accesskit::Role::MultilineTextInput
            && node.placeholder() == Some("Commit message")
    });
    message.set_text_value_accesskit("Add a.txt");
    h.run();
    // The window grows with the plan line: settle before the next click.
    h.run();
    assert!(
        h.query_by_label_contains("git commit --only -m \"Add a.txt\" -- \"a.txt\"")
            .is_some(),
        "planned commit command missing"
    );

    h.get_by_label("Cancel").click();
    h.run();
    assert!(!h.state().studio.commit_open);
    assert!(h.query_by_label("Commit Changes").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn push_button_opens_the_push_preview_window() {
    let root = project_with("dialog-push", &[("a.txt", "alpha")]);
    git_in(&root, &["init", "-q"]);
    git_in(&root, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    git_in(
        &root,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--allow-empty",
            "-qm",
            "base commit",
        ],
    );
    // A remote-tracking ref without a real remote: the preview only reads refs.
    git_in(
        &root,
        &["remote", "add", "origin", "https://example.invalid/x.git"],
    );
    git_in(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git_in(&root, &["config", "branch.main.remote", "origin"]);
    git_in(&root, &["config", "branch.main.merge", "refs/heads/main"]);
    git_in(
        &root,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--allow-empty",
            "-qm",
            "outgoing commit",
        ],
    );
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.push_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Git").click();
    h.run_steps(8);
    h.get_by_label("Push…").click_accesskit();
    h.run();
    assert!(
        h.state().studio.push_open,
        "Push… did not open: {:?}",
        h.state().studio.banner
    );
    // The Push window is hosted by the Git view, so the panel stays open.
    assert!(
        h.query_by_label("Push Preview").is_some(),
        "Push Preview window missing"
    );
    // The branch header row: one outgoing commit, nothing behind.
    assert!(
        h.query_by_label_contains("main -> origin/main: 1 commit(s) to push, 0 behind")
            .is_some(),
        "push summary row missing"
    );
    assert!(
        h.query_by_label_contains("outgoing commit").is_some(),
        "outgoing commit row missing"
    );

    h.run();
    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.push_open);
    assert!(h.query_by_label("Push Preview").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rebase_button_opens_the_interactive_rebase_window() {
    let root = project_with("dialog-rebase", &[("a.txt", "alpha")]);
    git_in(&root, &["init", "-q"]);
    git_in(
        &root,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--allow-empty",
            "-qm",
            "base commit",
        ],
    );
    git_in(&root, &["branch", "base"]);
    git_in(
        &root,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--allow-empty",
            "-qm",
            "tip commit",
        ],
    );
    // One commit above the upstream: the plan has exactly one step.
    git_in(&root, &["branch", "--set-upstream-to=base"]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.rebase_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Git").click();
    h.run_steps(8);
    // The Move up/down buttons draw "▲"/"▼", which the bundled fonts lack: the
    // app draws tofu (the epaint default), while kittest turns that into a
    // panic, so restore the app policy for this dialog test.
    h.ctx
        .set_missing_glyph_policy(egui::MissingGlyphPolicy::Tofu);
    h.get_by_label("Rebase…").click_accesskit();
    h.run();
    assert!(
        h.state().studio.rebase_open,
        "Rebase… did not open: {:?}",
        h.state().studio.banner
    );
    // The Rebase window is hosted by the Git view, so the panel stays open.
    assert!(
        h.query_by_label("Interactive Rebase").is_some(),
        "Interactive Rebase window missing"
    );
    // One row: the tip commit, picked.
    assert!(
        h.query_by_label_contains("1 step(s): 1 pick").is_some(),
        "plan summary row missing"
    );
    assert!(
        h.query_by_label_contains("tip commit").is_some(),
        "tip commit row missing"
    );

    h.run();
    h.get_by_label("Close").click();
    h.run();
    assert!(!h.state().studio.rebase_open);
    assert!(h.state().studio.rebase_plan.is_none());
    assert!(h.query_by_label("Interactive Rebase").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn shelves_button_opens_the_shelves_window() {
    let root = project_with("dialog-shelves", &[("a.txt", "alpha")]);
    git_in(&root, &["init", "-q"]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.shelves_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Git").click();
    h.run_steps(8);
    h.get_by_label("Shelves…").click_accesskit();
    h.run();
    assert!(
        h.state().studio.shelves_open,
        "Shelves… did not open: {:?}",
        h.state().studio.banner
    );
    // The Shelves window is hosted by the Git view, so the panel stays open.
    // "Shelves" is the window title; the panel button keeps its ellipsis.
    assert!(
        h.query_all_by_label("Shelves").count() >= 1,
        "Shelves window missing"
    );
    // A fresh project has no saved shelves.
    assert!(
        h.query_by_label("No shelves yet.").is_some(),
        "empty-shelves row missing"
    );

    h.run();
    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.shelves_open);
    assert_eq!(h.query_all_by_label("Shelves").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn cherry_pick_button_opens_the_cherry_pick_window() {
    let root = project_with("dialog-cherry", &[("a.txt", "alpha")]);
    git_in(&root, &["init", "-q"]);
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.cherry_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Git").click();
    h.run_steps(8);
    h.get_by_label("Cherry-pick…").click_accesskit();
    h.run();
    assert!(
        h.state().studio.cherry_open,
        "Cherry-pick… did not open: {:?}",
        h.state().studio.banner
    );
    // The Cherry-pick window is hosted by the Git view, so the panel stays open.
    assert!(
        h.query_all_by_label("Cherry-pick").count() >= 1,
        "Cherry-pick window missing"
    );
    // Nothing is selected in history: the status row names no revision.
    assert!(
        h.query_by_label_contains("ready - cherry-pick (no commit): no conflicts")
            .is_some(),
        "ready status row missing"
    );

    // Typing a revision updates the row in place.
    h.get_by(|node| node.placeholder() == Some("abc1234 or HEAD~1"))
        .set_text_value_accesskit("HEAD~1");
    h.run();
    assert!(
        h.query_by_label_contains("ready - cherry-pick HEAD~1: no conflicts")
            .is_some(),
        "typed revision missing from the status row"
    );

    // The status text changed: settle before the pointer click.
    h.run();
    h.get_by_label("Close window").click();
    h.run();
    assert!(!h.state().studio.cherry_open);
    assert_eq!(h.query_all_by_label("Cherry-pick").count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn stage_button_opens_the_stage_lines_window() {
    let root = project_with(
        "dialog-stage",
        &[("a.txt", "alpha\n"), (".gitignore", ".idea/\n")],
    );
    git_in(&root, &["init", "-q"]);
    git_in(&root, &["add", "a.txt", ".gitignore"]);
    git_in(
        &root,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "base",
        ],
    );
    // An unstaged edit: one hunk with one added line.
    fs::write(root.join("a.txt"), "alpha\nbeta\n").unwrap();
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.stage_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Git").click();
    h.run_steps(8);
    h.get_by_label("Refresh").click_accesskit();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !h
        .state()
        .studio
        .git_files
        .iter()
        .any(|file| file.path == "a.txt")
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run();
    }
    assert!(
        h.state()
            .studio
            .git_files
            .iter()
            .any(|file| file.path == "a.txt"),
        "git status did not list the changed file"
    );
    h.get_by_label("Stage…").click_accesskit();
    h.run();
    assert!(
        h.state().studio.stage_open,
        "Stage… did not open: {:?}",
        h.state().studio.banner
    );
    // The Stage Lines window is hosted by the Git view, so the panel stays open.
    assert!(
        h.query_by_label_contains("Stage Lines - a.txt").is_some(),
        "Stage Lines window missing"
    );
    assert!(
        h.query_by_label_contains("0 line(s) in 0 of 1 hunk(s) selected")
            .is_some(),
        "empty-selection summary row missing"
    );

    // Selecting the added line stages exactly that line.
    h.get_by_label("Stage line: +beta").click_accesskit();
    h.run();
    assert!(
        h.query_by_label_contains("1 line(s) in 1 of 1 hunk(s) selected")
            .is_some(),
        "selected-line summary row missing"
    );

    // The summary changed: settle before the pointer click.
    h.run();
    h.get_by_label("Cancel").click();
    h.run();
    assert!(!h.state().studio.stage_open);
    assert!(h.state().studio.stage_session.is_none());
    assert!(h.state().studio.stage_path.is_none());
    assert_eq!(
        h.query_all_by_label_contains("Stage Lines - a.txt").count(),
        0
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn diff_revert_lines_button_opens_the_revert_window() {
    let root = project_with(
        "dialog-revert",
        &[("a.txt", "alpha\n"), (".gitignore", ".idea/\n")],
    );
    git_in(&root, &["init", "-q"]);
    git_in(&root, &["add", "a.txt", ".gitignore"]);
    git_in(
        &root,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "base",
        ],
    );
    fs::write(root.join("a.txt"), "alpha\nbeta\n").unwrap();
    let mut h = wide_harness(&root);
    h.run();
    assert!(h.state().studio.revert_session.is_none());

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Git").click();
    h.run_steps(8);
    h.get_by_label("Refresh").click_accesskit();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !h
        .state()
        .studio
        .git_files
        .iter()
        .any(|file| file.path == "a.txt")
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run();
    }
    assert!(
        h.state()
            .studio
            .git_files
            .iter()
            .any(|file| file.path == "a.txt"),
        "git status did not list the changed file"
    );

    h.get_by_label("Diff").click_accesskit();
    h.run();
    assert!(
        h.state().studio.diff_view.is_some(),
        "Diff did not open: {:?}",
        h.state().studio.banner
    );
    assert!(
        h.query_by_label_contains("git diff - a.txt").is_some(),
        "Diff window missing its title row"
    );

    h.get_by_label("Revert Lines…").click_accesskit();
    h.run();
    assert!(
        h.state().studio.revert_session.is_some(),
        "Revert Lines… did not open: {:?}",
        h.state().studio.banner
    );
    assert!(
        h.query_by_label_contains("Revert Lines - a.txt").is_some(),
        "Revert Lines window missing"
    );
    assert!(
        h.query_by_label_contains("1 hunk(s), 0 reverted - 0 selected")
            .is_some(),
        "revert summary row missing"
    );

    // Selecting the added line previews reverting just it. The Diff window
    // still shows the same line text, so close it first: the revert row must
    // be the only "+ beta" in the tree.
    h.state_mut().studio.diff_view = None;
    h.run();
    h.get_by_label("+ beta").click_accesskit();
    h.run();
    assert!(
        h.query_by_label_contains("1 hunk(s), 1 reverted - 1 selected")
            .is_some(),
        "revert selection row missing"
    );

    // The summary changed: settle before the pointer click.
    h.run();
    h.get_by_label("Cancel").click();
    h.run();
    assert!(h.state().studio.revert_session.is_none());
    assert_eq!(
        h.query_all_by_label_contains("Revert Lines - a.txt")
            .count(),
        0
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn saving_a_file_changed_on_disk_opens_the_conflict_window() {
    let root = project_with("dialog-save-conflict", &[("a.txt", "alpha")]);
    let mut h = harness(&root);
    h.run();
    assert!(h.state().studio.save_conflict.is_none());

    h.get_by_label("a.txt").click();
    h.run();
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .set_text_value_accesskit("edited in the editor");
    h.run();
    // Another process rewrites the file after the editor opened it.
    fs::write(root.join("a.txt"), "changed on disk").unwrap();

    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    h.run();
    assert!(
        h.state().studio.save_conflict.is_some(),
        "save did not raise the conflict: {:?}",
        h.state().studio.banner
    );
    assert!(
        h.query_all_by_label("File changed on disk").count() >= 1,
        "conflict window missing"
    );
    assert!(
        h.query_by_label_contains("a.txt changed on disk after it was opened here.")
            .is_some(),
        "conflict message row missing"
    );
    assert!(h.query_by_label("Overwrite disk").is_some());
    assert!(h.query_by_label("Reload from disk").is_some());

    h.get_by_label("Cancel").click();
    h.run();
    assert!(h.state().studio.save_conflict.is_none());
    assert_eq!(h.query_all_by_label("File changed on disk").count(), 0);
    // Cancel keeps both versions: the buffer and the disk file are untouched.
    assert_eq!(editor_text(&h), "edited in the editor");
    assert_eq!(
        fs::read_to_string(root.join("a.txt")).unwrap(),
        "changed on disk"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn delete_file_palette_action_opens_the_confirmation_window() {
    let root = project_with("dialog-delete-file", &[("Notes.kt", "fun main() {}\n")]);
    let path = root.join("Notes.kt");
    let mut h = harness(&root);
    h.run();
    h.state_mut().studio.request_file(&path);
    h.run();
    assert!(!h.state().studio.delete_file_open);

    // Alt+Delete is Safe Delete, so Delete File opens from its command
    // palette action, the documented trigger.
    h.state_mut().studio.command_palette_open = true;
    h.state_mut().studio.command_palette_query = "Delete File".to_string();
    h.run();
    // Settle the row layout before pointer-clicking it.
    h.run();
    h.get_by_label("Delete File").click();
    h.run();

    assert!(
        h.state().studio.delete_file_open,
        "Delete File did not open"
    );
    assert!(
        h.query_by_label("Delete File").is_some(),
        "Delete File window missing"
    );
    assert!(
        h.query_by_label_contains("Delete Notes.kt?").is_some(),
        "confirmation message row missing"
    );

    // The window rect follows its content one frame behind: settle it before
    // pointer-clicking the button row.
    h.run();
    h.get_by_label("Cancel").click();
    h.run();
    assert!(!h.state().studio.delete_file_open);
    assert!(h.query_by_label("Delete File").is_none());
    assert!(path.exists(), "Cancel must keep the file on disk");
    let _ = fs::remove_dir_all(&root);
}

/// Fake Gradle wrapper shared by the two Build-pane dialog tests.
///
/// `tasks --all` prints a task list; every other invocation prints a
/// dependency tree. Both dialogs shell out through `cmd.exe /C
/// <project>\gradlew.bat ...`, so a plain batch file is enough - no Gradle
/// install is involved (the same way other GUI tests fake adb/git).
const FAKE_GRADLEW_BAT: &str = concat!(
    "@echo off\r\n",
    "if \"%~1\"==\"tasks\" goto tasks\r\n",
    "echo debugCompileClasspath - Compile classpath for the debug variant.\r\n",
    "echo +--- androidx.core:core:1.12.0\r\n",
    "echo \\--- com.example:alpha:1.0.0\r\n",
    "exit /b 0\r\n",
    ":tasks\r\n",
    "echo Build tasks\r\n",
    "echo -----------\r\n",
    "echo assembleDebug - Assembles the debug APK.\r\n",
    "echo testDebugUnitTest - Runs the unit tests.\r\n",
    "exit /b 0\r\n",
);

#[test]
fn deps_button_opens_the_dependencies_window() {
    let root = project_with(
        "dialog-dependencies",
        &[("gradlew.bat", FAKE_GRADLEW_BAT), ("a.txt", "alpha")],
    );
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.dependencies_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Deps").click_accesskit();
    h.run();
    assert!(
        h.state().studio.dependencies_open,
        "Deps did not open: {:?}",
        h.state().studio.banner
    );
    // The list arrives from a worker thread that runs the wrapper.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h.state().studio.dependencies_loading() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run();
    }
    h.run();
    assert!(
        h.query_by_label_contains("androidx.core:core:1.12.0")
            .is_some(),
        "dependency row missing: banner {:?}, lines {:?}",
        h.state().studio.banner,
        h.state().studio.dependency_lines
    );

    // The window is drawn by the app shell at top level, not inside the Build
    // panel, so hiding the panel keeps it open; Escape is the registered
    // dismiss path for every dialog.
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!h.state().studio.dependencies_open);
    assert!(h.query_by_label("Dependencies").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn gradle_button_opens_the_gradle_tasks_window() {
    let root = project_with(
        "dialog-gradle-tasks",
        &[("gradlew.bat", FAKE_GRADLEW_BAT), ("a.txt", "alpha")],
    );
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.gradle_tasks_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Gradle").click_accesskit();
    h.run();
    assert!(
        h.state().studio.gradle_tasks_open,
        "Gradle did not open: {:?}",
        h.state().studio.banner
    );
    // The task list arrives from a worker thread that runs the wrapper.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h.state().studio.gradle_tasks_loading() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run();
    }
    h.run();
    assert!(
        h.query_by_label_contains("assembleDebug").is_some(),
        "task row missing: banner {:?}, tasks {:?}",
        h.state().studio.banner,
        h.state().studio.gradle_tasks
    );

    // Top-level window, not a child of the Build panel (see the deps test).
    h.get_by_label("Hide Build panel").click_accesskit();
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!h.state().studio.gradle_tasks_open);
    assert!(h.query_by_label("Gradle Tasks").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn carry_button_opens_the_carry_to_branch_form() {
    let root = project_with("dialog-carry", &[("a.txt", "alpha")]);
    git_in(&root, &["init", "-q"]);
    git_in(&root, &["add", "a.txt"]);
    git_in(
        &root,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "base commit",
        ],
    );
    let mut h = wide_harness(&root);
    h.run();
    assert!(!h.state().studio.carry_open);

    h.get_by_label("Build").click();
    h.run();
    h.get_by_label("Git").click();
    // The Git panel keeps animating its scrollbars for a few frames.
    h.run_steps(8);
    h.get_by_label("Branches").click_accesskit();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h.state().studio.git_branches.is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run();
    }
    assert!(
        !h.state().studio.git_branches.is_empty(),
        "branch list did not load: {:?}",
        h.state().studio.git_error
    );

    h.get_by_label("Carry").click_accesskit();
    h.run();
    assert!(h.state().studio.carry_open, "Carry did not open the form");
    assert!(
        h.query_by_label("Carry to").is_some(),
        "Carry to row missing"
    );
    // The target field is reachable by its placeholder and the form's Carry
    // button stays disabled until a branch is typed.
    h.get_by(|node| {
        node.role() == egui::accesskit::Role::TextInput && node.placeholder() == Some("branch")
    });

    h.get_by_label("Cancel").click_accesskit();
    h.run();
    assert!(!h.state().studio.carry_open);
    assert!(h.query_by_label("Carry to").is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rename_symbol_dialog_opens_accepts_a_name_and_cancels() {
    let root = project_with("dialog-rename", &[("src/Main.kt", "val alpha = 1\n")]);
    let mut h = harness(&root);
    h.run();
    assert!(!h.state().studio.rename_open);

    // Shift+F6 opens Rename Symbol for the symbol at the caret.
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::F6);
    h.run();
    assert!(
        h.state().studio.rename_open,
        "Shift+F6 did not open Rename Symbol"
    );
    assert!(
        h.query_by_label("New name").is_some(),
        "New name row missing"
    );

    // The text input carries the "New name" label as its accessible name.
    let input = h.get_by(|node| {
        node.role() == egui::accesskit::Role::TextInput
            && node.label().as_deref() == Some("New name")
    });
    input.click();
    input.type_text("beta");
    h.run();
    assert_eq!(h.state().studio.rename_query, "beta");

    h.get_by_label("Cancel").click();
    h.run();
    assert!(
        !h.state().studio.rename_open,
        "Cancel did not close Rename Symbol"
    );
    assert!(h.query_by_label("New name").is_none());
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// Hot Reload (r) / Hot Restart (R) buttons of a running plugin run.
//
// The Build panel shows the two buttons only while a plugin configuration's
// process is running; both call `Studio::send_run_input`, which appends one
// newline and writes the key to the child's stdin pipe. A batch reader echoes
// every stdin line back as `GOT:<line>`, so the run log proves the key reached
// the child's stdin with its case preserved (`GOT:r` vs `GOT:R`). The line
// terminator itself is not echoed: `set /p` consumes it, and `send_run_input`
// is the only writer, appending exactly one `\n`.

/// Batch reader for the hot-key test: echoes each stdin line and exits on `q`
/// (or when stdin closes).
const FAKE_HOTKEY_READER_BAT: &str = concat!(
    "@echo off\r\n",
    ":loop\r\n",
    "set \"line=\"\r\n",
    "set /p line=\r\n",
    "if not defined line exit /b 0\r\n",
    "if \"%line%\"==\"q\" exit /b 0\r\n",
    "echo GOT:%line%\r\n",
    "goto loop\r\n",
);

fn wide_harness_for(studio: Studio) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size(egui::Vec2::new(2600.0, 900.0))
        .build_eframe(move |cc| {
            apply_theme(&cc.egui_ctx);
            StudioApp::new(studio)
        })
}

/// One plugin run configuration whose command is `command`.
fn plugin_hotkey_config(command: &str) -> RunConfig {
    RunConfig::from_plugin(&rstudio::pluginrun::RunConfig {
        plugin: "dart-flutter".to_string(),
        key: "run".to_string(),
        label: "flutter · hot keys".to_string(),
        command: command.to_string(),
        requires: Vec::new(),
    })
}

/// Run frames until the run log contains `needle`.
fn wait_for_run_log(h: &mut Harness<'static, StudioApp>, needle: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let log = h
            .state()
            .studio
            .run
            .as_ref()
            .map(|run| run.log.text())
            .unwrap_or_default();
        if log.contains(needle) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {needle:?} in the run log: {log:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step();
    }
}

/// Run frames until the plugin process has exited.
fn wait_for_run_end(h: &mut Harness<'static, StudioApp>) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h.state().studio.is_running() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step();
    }
    assert!(
        !h.state().studio.is_running(),
        "the fake plugin run did not end after q"
    );
}

#[test]
fn hot_reload_and_hot_restart_buttons_write_to_a_running_plugin_run() {
    let root = project_with(
        "hot-keys",
        &[
            ("read-stdin.bat", FAKE_HOTKEY_READER_BAT),
            ("a.txt", "alpha"),
        ],
    );
    // Run the helper by its relative path: the command template splits on
    // whitespace, and the project path may contain spaces. The explicit `.\`
    // prefix still resolves the file when NoDefaultCurrentDirectoryInExePath
    // stops cmd.exe from searching the current directory.
    let reader = root.join("read-stdin.bat");
    assert!(reader.is_file());
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.save_actions.ensure_final_newline = false;
    studio.load_project(&root);
    let manifest = rstudio::pluginmanifest::parse(
        "id = \"dart-flutter\"\napi = 305\ncapabilities = [\"spawn\"]\n",
    )
    .unwrap();
    studio.plugin_registry.add_manifest(&manifest);
    studio.configs = vec![plugin_hotkey_config("cmd.exe /c .\\read-stdin.bat")];
    studio.selected_config = 0;
    let mut h = wide_harness_for(studio);
    h.run();

    // Open Build first: with no run the header renders but the plugin keys do not.
    h.get_by_label("Build").click();
    h.run();
    assert!(h.state().studio.show_build);
    assert!(
        h.query_by_label("Hot Reload").is_none() && h.query_by_label("Hot Restart").is_none(),
        "hot-key buttons must be absent when nothing runs"
    );

    h.state_mut()
        .studio
        .run_active()
        .expect("the fake plugin run starts");
    // A running build paints an animated spinner, so frames never settle:
    // step one frame at a time instead of Harness::run.
    h.step();
    assert!(
        h.state().studio.is_running(),
        "the fake plugin run exited early: {:?}",
        h.state().studio.run.as_ref().map(|run| run.log.text())
    );
    assert!(
        h.query_by_label("Hot Reload").is_some(),
        "Hot Reload missing for a running plugin run"
    );
    assert!(
        h.query_by_label("Hot Restart").is_some(),
        "Hot Restart missing for a running plugin run"
    );

    h.get_by_label("Hot Reload").click_accesskit();
    h.step();
    wait_for_run_log(&mut h, "GOT:r");

    h.get_by_label("Hot Restart").click_accesskit();
    h.step();
    wait_for_run_log(&mut h, "GOT:R");

    // Both keys reached the child's stdin in click order, case preserved.
    let log = h.state().studio.run.as_ref().unwrap().log.text();
    let reload = log.find("GOT:r").expect("hot reload key echoed");
    let restart = log.find("GOT:R").expect("hot restart key echoed");
    assert!(reload < restart, "keys arrived out of order: {log:?}");

    // Quit the helper so the test leaves no child process behind.
    h.state_mut().studio.send_run_input("q").unwrap();
    wait_for_run_end(&mut h);
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// M3 plugin tool windows: the Build panel's Plugin Tools button opens the
// dialog, a contributed tool window starts its command hidden and its output
// shows in the dialog, and Close stops the session.

#[test]
fn plugin_tools_dialog_starts_a_contributed_tool_window_and_shows_its_output() {
    if !cfg!(windows) {
        return;
    }
    let root = project_with("plugin-tools", &[("a.txt", "alpha")]);
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.save_actions.ensure_final_newline = false;
    studio.load_project(&root);
    let manifest = rstudio::pluginmanifest::parse(
        "id = \"tools\"\napi = 305\ncapabilities = [\"spawn\"]\n\
         [contributes.toolwindows.echo]\nlabel = \"Echo Tool\"\n\
         command = \"cmd.exe /c echo gui-tool-window-ok\"\n\
         [contributes.commands.build]\nlabel = \"Build all\"\n\
         command = \"cmd.exe /c echo gui-command-ok\"\n",
    )
    .expect("tool window manifest parses");
    studio.plugin_registry.add_manifest(&manifest);
    let mut h = wide_harness_for(studio);
    h.run();

    h.get_by_label("Build").click_accesskit();
    h.run();
    assert!(h.state().studio.show_build, "Build panel did not open");
    h.get_by_label("Plugin Tools").click_accesskit();
    h.run();
    assert!(
        h.state().studio.tool_window_open,
        "Plugin Tools did not open the tool window dialog"
    );
    assert!(
        h.query_by_label("Echo Tool").is_some(),
        "contributed tool window is not listed"
    );
    assert!(
        h.query_by_label("Build all").is_some(),
        "contributed command is not listed"
    );

    // A contributed command runs into the Build panel.
    h.get_by_label("Build all").click_accesskit();
    h.run();
    wait_for_run_log(&mut h, "gui-command-ok");
    let run = h.state().studio.run.as_ref().unwrap();
    assert!(
        run.log.text().contains("gui-command-ok"),
        "command output missing: {}",
        run.log.text()
    );

    h.get_by_label("Echo Tool").click_accesskit();
    h.step();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h
        .state()
        .studio
        .tool_window
        .as_ref()
        .is_some_and(|window| window.run.is_running())
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step();
    }
    let session = h
        .state()
        .studio
        .tool_window
        .as_ref()
        .expect("the tool window session was not stored");
    assert!(
        session.run.log.text().contains("gui-tool-window-ok"),
        "tool window output missing: {}",
        session.run.log.text()
    );
    h.step();

    h.get_by_label("Close").click_accesskit();
    h.run();
    assert!(
        h.state().studio.tool_window.is_none(),
        "Close did not drop the tool window session"
    );
    assert!(!h.state().studio.tool_window_open);
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// Built-in plugin catalog: the Plugins dialog lists ready-made manifests for
// major languages with an Install button and a server availability status.

#[test]
fn plugin_catalog_lists_entries_with_install_buttons_in_the_plugins_dialog() {
    let root = project_with("plugin-catalog-dialog", &[("a.txt", "alpha")]);
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.save_actions.ensure_final_newline = false;
    studio.load_project(&root);
    studio.plugins_open = true;
    let mut h = wide_harness_for(studio);
    h.run();

    assert!(
        h.query_by_label("Catalog").is_some(),
        "the Plugins dialog has no Catalog tab"
    );
    h.get_by_label("Catalog").click_accesskit();
    h.run();
    for name in [
        "Dart & Flutter",
        "Python",
        "TypeScript & JavaScript",
        "Go",
        "Rust",
    ] {
        let installed =
            h.state().studio.plugin_registry.plugins().iter().any(|id| {
                rstudio::plugincatalog::entry(id).is_some_and(|entry| entry.name == name)
            });
        if installed {
            continue;
        }
        assert!(
            h.query_by_label(&format!("Install {name}")).is_some(),
            "catalog entry {name:?} has no Install button"
        );
    }
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// Dart/Flutter DAP debugging from the GUI: gutter breakpoint -> Debug button
// -> adapter initialize/launch -> stopped event -> Debugger window with
// frames/variables -> step, continue and stop. A PowerShell fake adapter
// stands in for `flutter debug-adapter` so the test is deterministic.

const FAKE_GUI_DART_ADAPTER: &str = r#"
param([string]$Log, [string]$MainDart)
$stdin = [Console]::In
$stdout = [Console]::Out
$logStream = [System.IO.File]::Open($Log, [System.IO.FileMode]::Append, [System.IO.FileAccess]::Write, [System.IO.FileShare]::ReadWrite)
$utf8 = New-Object System.Text.UTF8Encoding($false)
function Write-Log([string]$text) {
    $bytes = $utf8.GetBytes($text + "`n")
    $logStream.Write($bytes, 0, $bytes.Length)
    $logStream.Flush()
}
function Send-Message([string]$text) {
    $bytes = [Text.Encoding]::UTF8.GetByteCount($text)
    $stdout.Write("Content-Length: $bytes`r`n`r`n$text")
    $stdout.Flush()
}
function Read-Message {
    $length = -1
    while (($line = $stdin.ReadLine()) -ne $null) {
        if ($line -eq '') { break }
        if ($line -match '^Content-Length:\s*(\d+)') { $length = [int]$Matches[1] }
    }
    if ($length -lt 0) { return $null }
    $buffer = New-Object char[] $length
    $read = 0
    while ($read -lt $length) {
        $count = $stdin.Read($buffer, $read, $length - $read)
        if ($count -le 0) { break }
        $read += $count
    }
    if ($read -gt 0) { return -join $buffer[0..($read - 1)] }
    return ''
}
$path = $MainDart.Replace('\', '/')
while ($true) {
    $body = Read-Message
    if ($null -eq $body) { break }
    if ($body -eq '') { break }
    Write-Log $body
    $seq = 0
    if ($body -match '"seq":\s*(\d+)') { $seq = [int]$Matches[1] }
    $command = ''
    if ($body -match '"command":\s*"([^"]+)"') { $command = $Matches[1] }
    if ($command -eq 'initialize') {
        Send-Message ('{"seq":1,"type":"response","request_seq":' + $seq + ',"success":true,"command":"initialize"}')
        Send-Message '{"seq":2,"type":"event","event":"initialized","body":{}}'
    } elseif ($command -eq 'launch') {
        Send-Message ('{"seq":3,"type":"response","request_seq":' + $seq + ',"success":true,"command":"launch"}')
    } elseif ($command -eq 'setBreakpoints') {
        $line = 12
        if ($body -match '"line":\s*(\d+)') { $line = [int]$Matches[1] }
        Send-Message ('{"seq":4,"type":"response","request_seq":' + $seq + ',"success":true,"command":"setBreakpoints","body":{"breakpoints":[{"verified":true,"line":' + $line + '}]}}')
    } elseif ($command -eq 'configurationDone') {
        Send-Message ('{"seq":5,"type":"response","request_seq":' + $seq + ',"success":true,"command":"configurationDone"}')
        Send-Message '{"seq":6,"type":"event","event":"stopped","body":{"reason":"breakpoint","threadId":1,"allThreadsStopped":true}}'
    } elseif ($command -eq 'threads') {
        Send-Message ('{"seq":7,"type":"response","request_seq":' + $seq + ',"success":true,"command":"threads","body":{"threads":[{"id":1,"name":"main"}]}}')
    } elseif ($command -eq 'stackTrace') {
        Send-Message ('{"seq":8,"type":"response","request_seq":' + $seq + ',"success":true,"command":"stackTrace","body":{"stackFrames":[{"id":100,"name":"main","source":{"name":"main.dart","path":"' + $path + '"},"line":12,"column":3},{"id":101,"name":"_runApp","source":{"name":"main.dart","path":"' + $path + '"},"line":3,"column":1}]}}')
    } elseif ($command -eq 'scopes') {
        Send-Message ('{"seq":9,"type":"response","request_seq":' + $seq + ',"success":true,"command":"scopes","body":{"scopes":[{"name":"Locals","variablesReference":1000,"expensive":false}]}}')
    } elseif ($command -eq 'variables') {
        Send-Message ('{"seq":10,"type":"response","request_seq":' + $seq + ',"success":true,"command":"variables","body":{"variables":[{"name":"count","value":"2","variablesReference":0}]}}')
    } elseif ($command -eq 'next' -or $command -eq 'stepIn' -or $command -eq 'stepOut') {
        Send-Message ('{"seq":12,"type":"response","request_seq":' + $seq + ',"success":true,"command":"' + $command + '"}')
        Send-Message '{"seq":13,"type":"event","event":"stopped","body":{"reason":"step","threadId":1,"allThreadsStopped":true}}'
    } elseif ($command -eq 'continue') {
        Send-Message ('{"seq":14,"type":"response","request_seq":' + $seq + ',"success":true,"command":"continue","body":{"allThreadsContinued":true}}')
        Send-Message '{"seq":15,"type":"event","event":"continued","body":{"allThreadsContinued":true}}'
    } elseif ($command -eq 'disconnect') {
        Send-Message ('{"seq":16,"type":"response","request_seq":' + $seq + ',"success":true,"command":"disconnect"}')
    } else {
        Send-Message ('{"seq":17,"type":"response","request_seq":' + $seq + ',"success":true,"command":"' + $command + '"}')
    }
}
"#;

fn wait_for_gui_adapter_log(h: &mut Harness<'static, StudioApp>, log: &Path, needle: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let text = fs::read_to_string(log).unwrap_or_default();
        if text.contains(needle) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {needle:?} in the adapter log: {text}"
        );
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.step();
    }
}

fn wait_for_gui_dart_pause(h: &mut Harness<'static, StudioApp>, label: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let ready = {
            let studio = &h.state().studio;
            studio.debug.is_paused() && !studio.debug.variables.is_empty()
        };
        if ready {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {label}: state={:?} banner={:?}",
            h.state().studio.debug.state,
            h.state().studio.banner
        );
        std::thread::sleep(std::time::Duration::from_millis(25));
        h.step();
    }
}

#[test]
fn debug_button_runs_a_dart_session_with_gutter_breakpoint_and_debugger_controls() {
    let root = project_with(
        "gui-dart-debug",
        &[(
            "lib/main.dart",
            "import 'package:flutter/material.dart';\n\nvoid main() {\n  runApp(const MyApp());\n}\n\nclass MyApp extends StatelessWidget {\n  const MyApp({super.key});\n\n  @override\n  Widget build(BuildContext context) {\n    return const MaterialApp(home: Text('hi'));\n  }\n\n  void helper() {\n    print('hi');\n  }\n}\n",
        )],
    );
    let main = root.join("lib/main.dart");
    let log = root.join("adapter.log");
    let script = root.join("fake_dart_adapter.ps1");
    fs::write(&script, FAKE_GUI_DART_ADAPTER).unwrap();

    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.save_actions.ensure_final_newline = false;
    studio.load_project(&root);
    let manifest = rstudio::pluginmanifest::parse(
        "id = \"dart-flutter\"\napi = 305\ncapabilities = [\"spawn\"]\n\
         [contributes.dap.dart]\ncommand = \"flutter\"\nargs = [\"debug-adapter\"]\n\
         [contributes.run.flutter]\nlabel = \"Flutter Run\"\n\
         command = \"flutter run -d {device}\"\nrequires = [\"device\"]\n",
    )
    .unwrap();
    studio.plugin_registry.add_manifest(&manifest);
    if let Some(adapter) = studio
        .plugin_registry
        .dap
        .iter_mut()
        .find(|adapter| adapter.language == "dart")
    {
        adapter.command = "powershell".to_string();
        adapter.args = vec![
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-ExecutionPolicy".to_string(),
            "Bypass".to_string(),
            "-File".to_string(),
            script.display().to_string(),
            "-Log".to_string(),
            log.display().to_string(),
            "-MainDart".to_string(),
            main.display().to_string(),
        ];
    }
    studio.refresh_plugin_configs();
    let index = studio
        .configs
        .iter()
        .position(|config| {
            config
                .plugin_run
                .as_ref()
                .is_some_and(|run| run.key == "flutter")
        })
        .expect("the Flutter Run configuration is registered");
    studio.select_config(index);
    studio.selected_device = Some("emulator-5554".to_string());
    studio.request_file(&main);
    let mut h = wide_harness_for(studio);
    h.run();

    // Set the breakpoint with the editor gutter.
    h.get_by_label("Breakpoint on line 12: not set").click();
    h.run();
    assert!(
        h.state().studio.breakpoints_for(&main).contains(&12),
        "gutter click did not set the breakpoint"
    );

    // Debug starts the Dart adapter for the Flutter configuration.
    h.get_by_label("Debug").click_accesskit();
    h.step();
    wait_for_gui_dart_pause(&mut h, "paused Dart session");
    h.step();

    assert!(h.state().studio.dap_debugging());
    assert!(
        h.query_by_label_contains("Paused at").is_some(),
        "Debugger window does not show the paused location"
    );
    assert!(
        h.query_all_by_label_contains("main.dart:12")
            .next()
            .is_some(),
        "Debugger window does not show the paused source line"
    );
    assert!(h.query_by_label("count = 2").is_some());
    for label in [
        "Continue",
        "Pause",
        "Stop",
        "Step Over",
        "Step Into",
        "Step Out",
    ] {
        assert!(
            h.query_by_label(label).is_some(),
            "Debugger control {label} missing"
        );
    }
    assert!(
        h.query_by_label("Resume").is_none() && h.query_by_label("Detach").is_none(),
        "DAP sessions must show Continue/Stop, not the JDWP labels"
    );
    wait_for_gui_adapter_log(&mut h, &log, "\"command\":\"configurationDone\"");

    // Step Over sends `next` and pauses again on the adapter's stopped event.
    h.get_by_label("Step Over").click_accesskit();
    h.step();
    wait_for_gui_adapter_log(&mut h, &log, "\"command\":\"next\"");
    wait_for_gui_dart_pause(&mut h, "paused after step");
    h.step();

    // Continue sends `continue` and returns to Running.
    h.get_by_label("Continue").click_accesskit();
    h.step();
    wait_for_gui_adapter_log(&mut h, &log, "\"command\":\"continue\"");
    assert_eq!(
        h.state().studio.debug.state,
        rstudio::debugger::SessionState::Running
    );

    // Stop ends the session and removes the Debugger window.
    h.get_by_label("Stop").click_accesskit();
    h.step();
    assert!(!h.state().studio.dap_debugging());
    assert_eq!(
        h.state().studio.debug.state,
        rstudio::debugger::SessionState::Stopped
    );
    h.step();
    assert!(
        h.query_by_label("Continue").is_none(),
        "Debugger window stayed open after Stop"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn debug_button_reports_a_plugin_configuration_without_a_debug_adapter() {
    let root = project_with(
        "gui-dart-no-adapter",
        &[("lib/main.dart", "void main() {\n  runApp();\n}\n")],
    );
    let main = root.join("lib/main.dart");
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.save_actions.ensure_final_newline = false;
    studio.load_project(&root);
    let manifest = rstudio::pluginmanifest::parse(
        "id = \"plain\"\napi = 305\ncapabilities = [\"spawn\"]\n\
         [contributes.run.tool]\nlabel = \"Plain Tool\"\ncommand = \"echo hi\"\n",
    )
    .unwrap();
    studio.plugin_registry.add_manifest(&manifest);
    studio.refresh_plugin_configs();
    let index = studio
        .configs
        .iter()
        .position(|config| config.label == "Plain Tool")
        .expect("the plain plugin configuration is registered");
    studio.select_config(index);
    studio.selected_device = Some("emulator-5554".to_string());
    studio.request_file(&main);
    let mut h = wide_harness_for(studio);
    h.run();

    h.get_by_label("Debug").click_accesskit();
    h.step();
    h.step();
    match &h.state().studio.banner {
        Some(rstudio::studio::Banner::Error(message)) => {
            assert!(message.contains("cannot be debugged"), "{message}");
        }
        other => panic!("expected an error banner, got {other:?}"),
    }
    assert!(
        h.query_by_label_contains("cannot be debugged").is_some(),
        "the toolbar banner does not show the debug refusal"
    );
    assert!(!h.state().studio.dap_debugging());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn vscode_import_wizard_previews_and_applies_selected_changes() {
    let root = project_with("vscode-import-wizard", &[("Main.kt", "fun main() {}\n")]);
    let user = root.join("Code").join("User");
    fs::create_dir_all(user.join("snippets")).unwrap();
    fs::write(
        user.join("settings.json"),
        "{\n  // comment\n  \"editor.fontSize\": 15,\n  \"editor.tabSize\": 3,\n  \"editor.wordWrap\": \"on\",\n}\n",
    )
    .unwrap();
    fs::write(
        user.join("keybindings.json"),
        "[\n  { \"key\": \"ctrl+alt+f\", \"command\": \"editor.action.formatDocument\" },\n  { \"key\": \"ctrl+k ctrl+s\", \"command\": \"workbench.action.files.save\" }\n]\n",
    )
    .unwrap();
    fs::write(
        user.join("snippets/kotlin.json"),
        "{\n  \"Log debug\": { \"prefix\": \"logd\", \"body\": [\"Log.d(\\\"$1\\\", \\\"$2\\\")\", \"$0\"], \"description\": \"Log debug\" }\n}\n",
    )
    .unwrap();
    let settings = root.join("workspace.json");
    rstudio::studio::set_test_settings_path(Some(settings));
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.save_actions.ensure_final_newline = false;
    studio.load_project(&root);
    studio.preview_vscode_import(&user);
    studio.vscode_import_open = true;
    studio.vscode_import_selection.extensions = false;
    let mut h = wide_harness_for(studio);
    h.run();

    assert!(
        h.query_all_by_label_contains("Import from VS Code").count() >= 1,
        "the wizard window is not visible"
    );
    assert!(
        h.query_by_label_contains("Settings: 2 mapped, 1 skipped")
            .is_some(),
        "settings preview counts missing"
    );
    assert!(
        h.query_by_label_contains("Keybindings: 1 mapped, 1 skipped")
            .is_some(),
        "keybinding preview counts missing"
    );
    assert!(
        h.query_by_label_contains("Snippets: 1 supported, 0 skipped")
            .is_some(),
        "snippet preview counts missing"
    );

    // The real dialog button runs the apply action and shows its report.
    h.get_by_label("Apply selected").click_accesskit();
    h.run();
    assert_eq!(h.state().studio.editor_settings.font_size, 15.0);
    assert_eq!(h.state().studio.editor_settings.tab_size, 3);
    assert_eq!(
        h.state()
            .studio
            .keymap
            .action_for(&rstudio::keymap::parse_chord("ctrl+alt+f").unwrap()),
        Some("format")
    );
    assert_eq!(h.state().studio.user_snippets.len(), 1);
    let report = h.state().studio.vscode_import_report.clone().unwrap();
    assert_eq!(report.settings_applied.len(), 2);
    assert_eq!(report.keybindings_applied, vec!["format"]);
    assert_eq!(report.snippets_imported, vec!["Log debug"]);
    assert_eq!(report.skipped_settings, 1);
    assert_eq!(report.skipped_keybindings, 1);
    // The summary appears in both the wizard and the banner, so count matches.
    assert!(
        h.query_all_by_label_contains("Imported 2 setting(s), 1 keybinding(s), 1 snippet(s)")
            .count()
            >= 1,
        "the applied report summary is not shown in the wizard"
    );

    h.key_press(egui::Key::Escape);
    h.run();
    assert!(
        !h.state().studio.vscode_import_open,
        "Escape did not close the VS Code import wizard"
    );
    rstudio::studio::set_test_settings_path(None);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn marketplace_dialog_filters_categories_and_shows_setup_and_verification() {
    let root = project_with("marketplace-metadata", &[("a.txt", "alpha")]);
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.save_actions.ensure_final_newline = false;
    studio.load_project(&root);
    studio.marketplace_open = true;
    studio.marketplace_category = "Web & Frontend".to_string();
    studio.marketplace_query = "vue".to_string();
    let mut h = wide_harness_for(studio);
    h.run();

    assert!(
        h.query_by_label("Vue").is_some(),
        "Web & Frontend category did not include Vue"
    );
    // Technical details are collapsed by default; the toggle reveals them.
    assert!(
        h.query_by_label_contains("Required tool: rstudio-lang-lsp")
            .is_none(),
        "technical details must stay collapsed by default"
    );
    h.get_by_label("Technical details").click();
    h.run();
    assert!(
        h.query_by_label_contains("Required tool: rstudio-lang-lsp")
            .is_some(),
        "required tool row missing"
    );
    assert!(
        h.query_by_label_contains("Setup: Install the catalog plugin; the verified rstudio-lang-lsp executable is copied into the Rust Studio tools folder.")
            .is_some(),
        "setup instructions missing"
    );
    assert!(
        h.query_all_by_label_contains("VS Code: Vue.volar").count() >= 1,
        "VS Code id missing"
    );
    assert!(
        h.query_all_by_label_contains("Verified: manifest validated only")
            .count()
            >= 1,
        "untested entry is not labelled manifest-only"
    );
    assert!(
        h.query_by_label("Dart & Flutter").is_none(),
        "category filter did not exclude Android & JVM entries"
    );

    // Switch to a category with a verified server entry.
    h.state_mut().studio.marketplace_category = "Backend & Languages".to_string();
    h.state_mut().studio.marketplace_query = "toml".to_string();
    h.run();
    assert!(
        h.query_all_by_label_contains(
            "Verified: real server run verified 2026-12-30: native shared server 0.1.0"
        )
        .count()
            >= 1,
        "verified server evidence missing"
    );
    assert!(
        h.query_all_by_label_contains(
            "Tested capabilities: native shared server 0.1.0 (lexical/structural): init, diagnostics, hover, completion, definition, references, symbols, formatting, incremental sync, shutdown"
        )
        .count()
            >= 1,
        "verified capabilities missing"
    );
    h.get_by_label("Close").click_accesskit();
    h.run();
    assert!(!h.state().studio.marketplace_open);
    let _ = fs::remove_dir_all(&root);
}
