//! Does the import from VS Code actually work?
//!
//! Two real entry points are covered: the VS Code settings mapper
//! (`rstudio::vscodeimport::map_settings`, which understands VS Code's JSONC
//! dialect) and the "Portable settings" JSON import
//! (`Studio::import_portable_settings`), the only import that changes the IDE.
//! The tests drive the portable import with a realistic VS Code user directory
//! (`settings.json`, `keybindings.json`, `snippets/*.json`,
//! `extensions.json`) and record what is accepted, what maps and what is
//! skipped. They never assume a VS Code compatibility layer exists.
//!
//! Its own integration binary so redirecting `APPDATA` is isolated from every
//! other test process.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use rstudio::studio::Studio;
// `crate::vscodeimport` inside the library is `rstudio::vscodeimport` here:
// an integration test is its own crate, linked against the library.
use rstudio::vscodeimport::{
    convert_snippet_body, map_extensions, map_keybindings, map_settings, parse_snippets, Mapped,
    VscodeImportSelection,
};

/// `APPDATA` is process-wide, so tests in this binary run one at a time.
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("rust-studio-vscode-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Studio rooted at `root` with `APPDATA` redirected, so nothing touches the
/// real user profile. The guard serialises tests in this binary.
fn studio_for(root: &Path) -> (Studio, MutexGuard<'static, ()>) {
    let guard = ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
    let appdata = root.join("appdata");
    std::fs::create_dir_all(&appdata).unwrap();
    std::env::set_var("APPDATA", &appdata);
    let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
    studio.restore_session = false;
    studio.recovery_root = root.join("recovery-root");
    studio.load_project(root);
    (studio, guard)
}

/// A realistic VS Code user directory, as VS Code writes it.
fn vscode_user_dir(root: &Path) -> PathBuf {
    let user = root.join("Code").join("User");
    write(
        &user.join("settings.json"),
        r#"{
    "editor.fontSize": 16,
    "editor.tabSize": 2,
    "editor.wordWrap": "on",
    "editor.formatOnSave": true,
    "files.exclude": {
        "**/.git": true,
        "**/build": true
    },
    "workbench.colorTheme": "Default Dark Modern",
    "java.configuration.runtimes": [
        { "name": "JavaSE-17", "path": "C:\\Program Files\\Java\\jdk-17" }
    ]
}
"#,
    );
    write(
        &user.join("keybindings.json"),
        r#"[
    { "key": "ctrl+alt+f", "command": "editor.action.formatDocument" },
    { "key": "ctrl+k ctrl+s", "command": "-editor.action.insertSnippet" }
]
"#,
    );
    write(
        &user.join("snippets").join("kotlin.json"),
        r#"{
    "Log debug": {
        "prefix": "logd",
        "body": ["Log.d(\"$1\", \"$2\")"],
        "description": "Log debug"
    }
}
"#,
    );
    write(
        &user.join("extensions.json"),
        r#"[
    { "identifier": { "id": "redhat.java" }, "version": "1.30.0" },
    { "identifier": { "id": "vscjava.vscode-gradle" }, "version": "3.13.4" },
    { "identifier": { "id": "ms-python.python" }, "version": "2024.14.0" }
]
"#,
    );
    user
}

#[test]
fn a_real_vscode_settings_json_is_rejected() {
    let root = scratch("raw-settings");
    let user = vscode_user_dir(&root);
    let (mut studio, _guard) = studio_for(&root);
    let before = (
        studio.editor_settings.font_size,
        studio.editor_settings.tab_size,
        studio.editor_settings.format_on_save,
    );

    let error = studio
        .import_portable_settings(&user.join("settings.json"))
        .unwrap_err();

    // VS Code values are numbers, booleans, objects and arrays; the portable
    // importer only accepts string values.
    assert!(error.contains("must be a string value"), "{error}");
    assert!(error.contains("editor.fontSize"), "{error}");
    assert_eq!(
        (
            studio.editor_settings.font_size,
            studio.editor_settings.tab_size,
            studio.editor_settings.format_on_save,
        ),
        before,
        "a refused import must not change editor settings"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn vscode_jsonc_comments_are_not_accepted() {
    let root = scratch("jsonc");
    let (mut studio, _guard) = studio_for(&root);
    let path = root.join("settings.json");
    // VS Code's settings.json is JSONC and commonly contains comments.
    write(
        &path,
        "{\n  // VS Code allows comments here\n  \"editor.fontSize\": \"16\"\n}\n",
    );

    assert!(studio.import_portable_settings(&path).is_err());
    assert_ne!(studio.editor_settings.font_size, 16.0);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn string_vscode_settings_map_only_the_keys_the_importer_knows() {
    let root = scratch("string-settings");
    let (mut studio, _guard) = studio_for(&root);
    let path = root.join("settings.json");
    // The same VS Code keys, but with string values so the JSON shape gets
    // past the importer's string-only check.
    write(
        &path,
        r#"{
    "editor.fontSize": "16",
    "editor.tabSize": "2",
    "editor.wordWrap": "on",
    "editor.formatOnSave": "true",
    "files.exclude": "**/.git, **/build",
    "workbench.colorTheme": "Default Dark Modern"
}
"#,
    );
    let before_soft_wrap = studio.editor_settings.soft_wrap;
    let before_excludes = studio.excluded_folders.clone();
    let before_theme = studio.preview_theme.clone();

    let applied = studio.import_portable_settings(&path).unwrap();

    // These three VS Code keys happen to share Rust Studio's portable names.
    assert_eq!(studio.editor_settings.font_size, 16.0);
    assert_eq!(studio.editor_settings.tab_size, 2);
    assert!(studio.editor_settings.format_on_save);
    assert!(applied.contains(&"editor.fontSize".to_string()));
    assert!(applied.contains(&"editor.tabSize".to_string()));
    assert!(applied.contains(&"editor.formatOnSave".to_string()));

    // VS Code's wordWrap is not this IDE's softWrap, and files.exclude /
    // workbench.colorTheme are not portable keys at all.
    assert_eq!(studio.editor_settings.soft_wrap, before_soft_wrap);
    assert_eq!(studio.excluded_folders, before_excludes);
    assert_eq!(studio.preview_theme, before_theme);
    assert!(!applied.contains(&"editor.wordWrap".to_string()));
    assert!(!applied.contains(&"files.exclude".to_string()));
    assert!(!applied.contains(&"workbench.colorTheme".to_string()));

    // The returned list is exactly the keys the file named and the importer
    // applied, in the order the API returns them - not the whole portable
    // catalog.
    assert_eq!(
        applied,
        vec![
            "editor.fontSize".to_string(),
            "editor.formatOnSave".to_string(),
            "editor.tabSize".to_string(),
        ]
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn vscode_keybindings_json_is_not_an_accepted_import() {
    let root = scratch("keybindings");
    let user = vscode_user_dir(&root);
    let (mut studio, _guard) = studio_for(&root);
    let before = studio.keymap.bindings.clone();

    let error = studio
        .import_portable_settings(&user.join("keybindings.json"))
        .unwrap_err();

    // VS Code's keybindings.json is a JSON array; the importer wants one
    // object of portable settings.
    assert_eq!(error, "Expected a JSON object of settings.");
    assert_eq!(studio.keymap.bindings, before);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn vscode_snippets_and_extensions_import_nothing() {
    let root = scratch("snippets-extensions");
    let user = vscode_user_dir(&root);
    let (mut studio, _guard) = studio_for(&root);
    let before_plugins = studio.extension_host.plugins.len();

    // A snippet file is nested objects (prefix/body/description).
    let error = studio
        .import_portable_settings(&user.join("snippets").join("kotlin.json"))
        .unwrap_err();
    assert!(error.contains("must be a string value"), "{error}");

    // extensions.json is an array of VS Code extension descriptors.
    let error = studio
        .import_portable_settings(&user.join("extensions.json"))
        .unwrap_err();
    assert_eq!(error, "Expected a JSON object of settings.");

    assert_eq!(studio.extension_host.plugins.len(), before_plugins);

    let _ = std::fs::remove_dir_all(&root);
}

/// Applied entries as `(key, value)` pairs, in the map's sorted order.
fn mapped_pairs(mapped: &Mapped) -> Vec<(&str, &str)> {
    mapped
        .applied
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect()
}

/// Quote `text` as a JSON string literal.
fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

#[test]
fn map_settings_splits_a_realistic_vscode_settings_file() {
    let json = r##"{
    "editor.fontSize": 15,
    "editor.tabSize": 2,
    "editor.formatOnSave": true,
    "editor.wordWrap": "on",
    "editor.lineNumbers": "relative",
    "editor.rulers": [80, 120],
    "editor.tokenColorCustomizations": {
        "comments": "#ff0000",
        "keywords": "#0000ff"
    },
    "files.exclude": {
        "**/.git": true,
        "**/build": true
    },
    "files.autoSave": "afterDelay",
    "workbench.colorTheme": "Default Dark Modern",
    "java.configuration.runtimes": [
        { "name": "JavaSE-17", "path": "C:\\Program Files\\Java\\jdk-17" }
    ],
    "search.exclude": {
        "**/node_modules": true
    }
}"##;

    let mapped = map_settings(json).unwrap();

    // Numbers and booleans are stringified; the three mapped keys are exactly
    // the split this mapper promises.
    assert_eq!(
        mapped_pairs(&mapped),
        vec![
            ("editor.fontSize", "15"),
            ("editor.formatOnSave", "true"),
            ("editor.tabSize", "2"),
        ]
    );
    // Everything else is reported, not silently dropped: unknown keys,
    // near-miss keys, arrays and nested objects.
    assert_eq!(
        mapped.skipped,
        vec![
            "editor.lineNumbers",
            "editor.rulers",
            "editor.tokenColorCustomizations",
            "editor.wordWrap",
            "files.autoSave",
            "files.exclude",
            "java.configuration.runtimes",
            "search.exclude",
            "workbench.colorTheme",
        ]
    );
}

#[test]
fn map_settings_accepts_jsonc_comments_and_trailing_commas() {
    let json = r#"{
    // Editor look and feel
    "editor.fontSize": 14, /* inline block comment */
    "editor.tabSize": 4,
    /* The URL below is a value, not a comment: */
    "editor.fontFamily": "http://example.com/font // not a comment",
    "editor.formatOnSave": false,
    "editor.rulers": [80, 120,],
    "files.exclude": {
        "**/.git": true, // comma before the closing brace
    },
}"#;

    let mapped = map_settings(json).unwrap();

    assert_eq!(
        mapped_pairs(&mapped),
        vec![
            ("editor.fontSize", "14"),
            ("editor.formatOnSave", "false"),
            ("editor.tabSize", "4"),
        ]
    );
    assert_eq!(
        mapped.skipped,
        vec!["editor.fontFamily", "editor.rulers", "files.exclude"]
    );
}

#[test]
fn map_settings_skips_a_mapped_key_with_an_object_value() {
    let mapped = map_settings(
        r#"{
            "editor.fontSize": { "value": 14 },
            "editor.tabSize": 4
        }"#,
    )
    .unwrap();

    assert_eq!(mapped_pairs(&mapped), vec![("editor.tabSize", "4")]);
    assert_eq!(mapped.skipped, vec!["editor.fontSize"]);
}

#[test]
fn map_settings_rejects_invalid_json() {
    for text in [
        "",
        "{",
        r#"{"editor.fontSize": }"#,
        r#"{"editor.fontSize": 14} trailing"#,
        "{'editor.fontSize': 14}",
    ] {
        let error = map_settings(text).unwrap_err();
        assert!(
            error.contains("invalid VS Code settings JSON"),
            "unexpected error for {text:?}: {error}"
        );
    }

    // Valid JSON that is not a settings object is refused with its own error.
    for text in ["[]", "null", "\"text\""] {
        let error = map_settings(text).unwrap_err();
        assert_eq!(
            error, "VS Code settings must be a JSON object.",
            "unexpected error for {text:?}"
        );
    }
}

#[test]
fn mapped_vscode_settings_chain_into_the_portable_import() {
    let root = scratch("chain");
    let (mut studio, _guard) = studio_for(&root);
    let vscode_path = root.join("settings.json");
    // JSONC with non-string values: the mapper accepts it even though the
    // portable importer alone would reject the file.
    write(
        &vscode_path,
        r#"{
    // Chained through map_settings below.
    "editor.fontSize": 18,
    "editor.tabSize": 3,
    "editor.formatOnSave": true,
    "editor.wordWrap": "on",
}"#,
    );

    let mapped = map_settings(&std::fs::read_to_string(&vscode_path).unwrap()).unwrap();
    assert_eq!(mapped.applied.len(), 3, "{mapped:?}");

    // The portable importer takes a JSON object of *string* values, so write
    // the mapped pairs back out in exactly that shape.
    let mut portable = String::from("{\n");
    for (index, (key, value)) in mapped.applied.iter().enumerate() {
        if index > 0 {
            portable.push_str(",\n");
        }
        portable.push_str(&format!("  {}: {}", json_string(key), json_string(value)));
    }
    portable.push_str("\n}\n");
    let portable_path = root.join("portable-settings.json");
    write(&portable_path, &portable);

    let applied = studio.import_portable_settings(&portable_path).unwrap();

    // Every mapped pair was accepted and changed the editor.
    let mut expected: Vec<String> = mapped.applied.keys().cloned().collect();
    expected.sort();
    let mut applied_sorted = applied.clone();
    applied_sorted.sort();
    assert_eq!(applied_sorted, expected);
    assert_eq!(studio.editor_settings.font_size, 18.0);
    assert_eq!(studio.editor_settings.tab_size, 3);
    assert!(studio.editor_settings.format_on_save);

    // Skips never reach the portable importer at all.
    assert!(!applied.iter().any(|key| key == "editor.wordWrap"));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn keybindings_map_supported_commands_and_skip_removals_and_chords() {
    let json = r#"[
        // formatting
        { "key": "ctrl+alt+l", "command": "editor.action.formatDocument" },
        { "key": "ctrl+s", "command": "workbench.action.files.save", "when": "editorFocus" },
        { "key": "ctrl+k ctrl+s", "command": "workbench.action.files.save" },
        { "key": "ctrl+alt+x", "command": "-editor.action.insertSnippet" },
        { "key": "ctrl+alt+y", "command": "extension.unknownCommand" },
        { "key": "ctrl+alt+", "command": "editor.action.formatDocument" }
    ]"#;
    let mapped = map_keybindings(json).unwrap();
    assert_eq!(mapped.mapped.len(), 2, "{mapped:?}");
    assert_eq!(mapped.mapped[0].action, "format");
    assert_eq!(mapped.mapped[0].chord, "Ctrl+Alt+L");
    assert_eq!(mapped.mapped[1].action, "save");
    assert_eq!(mapped.mapped[1].chord, "Ctrl+S");
    let reasons: Vec<&str> = mapped
        .skipped
        .iter()
        .map(|item| item.reason.as_str())
        .collect();
    assert!(
        reasons.contains(&"multi-chord keybindings are not supported"),
        "{mapped:?}"
    );
    assert!(
        reasons.contains(&"removal entries are not imported"),
        "{mapped:?}"
    );
    assert!(
        reasons.contains(&"no Rust Studio action for this VS Code command"),
        "{mapped:?}"
    );
    assert!(
        reasons
            .iter()
            .any(|reason| reason.contains("unsupported key chord")),
        "{mapped:?}"
    );
    assert!(map_keybindings("{\"a\": 1}")
        .unwrap_err()
        .contains("JSON array"));
}

#[test]
fn snippet_parser_handles_jsonc_prefixes_bodies_and_tabstops() {
    let json = r#"{
        // comment
        "Log debug": {
            "prefix": ["logd", "ld"],
            "body": ["Log.d(\"${1:TAG}\", \"$2\")", "$0"],
            "description": "Log debug",
        },
        "Broken": { "prefix": "br", "body": [], }
    }"#;
    let parsed = parse_snippets(json, "snippets/kotlin.json").unwrap();
    assert_eq!(parsed.snippets.len(), 1);
    let snippet = &parsed.snippets[0];
    assert_eq!(snippet.prefix, "logd");
    assert_eq!(snippet.description, "Log debug");
    assert_eq!(snippet.body, "Log.d(\"TAG\", \"$SLOT2$\")\n$END$");
    assert_eq!(parsed.skipped.len(), 1);
    assert!(parsed.skipped[0].contains("Broken"));
    assert_eq!(
        convert_snippet_body("cost is \\$5 ${1:name} $0"),
        "cost is $5 name $END$"
    );
}

#[test]
fn extension_mapping_matches_catalog_and_explains_unsupported_ones() {
    let json = r#"[
        { "identifier": { "id": "redhat.java" }, "version": "1.30.0" },
        { "identifier": { "id": "vscjava.vscode-gradle" }, "version": "3.13.4" },
        "ms-python.python"
    ]"#;
    let mapped = map_extensions(json).unwrap();
    assert_eq!(mapped.mapped.len(), 2);
    assert_eq!(mapped.mapped[0].plugin_id, "java-lsp");
    assert_eq!(mapped.mapped[1].plugin_id, "python-lsp");
    assert_eq!(mapped.unsupported.len(), 1);
    assert_eq!(mapped.unsupported[0].vscode_id, "vscjava.vscode-gradle");
    assert!(mapped.unsupported[0]
        .reason
        .contains("does not run VS Code extension packages"));
}

#[test]
fn vscode_wizard_previews_and_applies_real_changes_with_accurate_counts() {
    let root = scratch("wizard-apply");
    let user = vscode_user_dir(&root);
    let (mut studio, _guard) = studio_for(&root);

    // Detection uses APPDATA; point it at the scratch root that holds Code/User.
    std::env::set_var("APPDATA", &root);
    assert!(studio.detect_vscode_user_dir());
    assert_eq!(studio.vscode_import_path, user.display().to_string());
    // Return APPDATA to the scratch appdata so plugin folders stay isolated.
    std::env::set_var("APPDATA", root.join("appdata"));

    let plan = studio.vscode_import_plan.clone().expect("preview plan");
    assert_eq!(plan.settings.applied.len(), 3);
    assert_eq!(plan.settings.skipped.len(), 4);
    assert_eq!(plan.keybindings.mapped.len(), 1);
    assert_eq!(plan.keybindings.mapped[0].action, "format");
    assert_eq!(plan.keybindings.skipped.len(), 1);
    assert_eq!(plan.snippets.len(), 1);
    assert_eq!(plan.extensions.mapped.len(), 2);
    assert_eq!(plan.extensions.unsupported.len(), 1);
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);

    let report = studio.apply_selected_vscode_import().expect("apply");
    assert_eq!(
        report.settings_applied,
        vec!["editor.fontSize", "editor.formatOnSave", "editor.tabSize"]
    );
    assert_eq!(report.keybindings_applied, vec!["format"]);
    assert_eq!(report.snippets_imported, vec!["Log debug"]);
    assert_eq!(report.plugins_installed, vec!["java-lsp", "python-lsp"]);
    assert_eq!(report.skipped_settings, 4);
    assert_eq!(report.skipped_keybindings, 1);
    assert_eq!(report.skipped_snippets, 0);
    assert_eq!(report.unsupported_extensions, 1);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let summary = report.summary();
    assert!(
        summary.contains(
            "Imported 3 setting(s), 1 keybinding(s), 1 snippet(s), 2 new plugin manifest(s)"
        ),
        "{summary}"
    );
    assert!(
        summary.contains("Skipped 4 setting(s), 1 keybinding(s)"),
        "{summary}"
    );

    // Real editor state changed.
    assert_eq!(studio.editor_settings.font_size, 16.0);
    assert_eq!(studio.editor_settings.tab_size, 2);
    assert!(studio.editor_settings.format_on_save);
    // Real keymap action bound (Ctrl+Alt+F is not the built-in format chord).
    let chord = rstudio::keymap::parse_chord("ctrl+alt+f").unwrap();
    assert_eq!(studio.keymap.action_for(&chord), Some("format"));
    assert_eq!(
        studio
            .keymap
            .action_for(&rstudio::keymap::parse_chord("ctrl+alt+l").unwrap()),
        None,
        "rebinding format replaces its old chord"
    );
    // Snippet stored with converted tabstops.
    assert_eq!(studio.user_snippets.len(), 1);
    assert!(studio.user_snippets[0].body.contains("$SLOT1$"));
    // Catalog manifests were written, but the server is not claimed installed.
    assert!(studio.plugin_installed_on_disk("java-lsp"));
    assert!(studio.plugin_installed_on_disk("python-lsp"));
    let rows = studio.catalog_plugin_rows();
    let java = rows.iter().find(|row| row.id == "java-lsp").unwrap();
    assert!(java.installed);
    assert_eq!(
        java.server_available,
        rstudio::plugincatalog::server_available(
            rstudio::plugincatalog::entry("java-lsp").unwrap()
        )
    );
    assert!(!java.setup.is_ready() || java.server_available);
    // Unsupported extension package was not installed or executed.
    assert!(!studio.plugin_installed_on_disk("vscjava.vscode-gradle"));

    // Persistence: a fresh Studio sees the imported editor settings, keymap,
    // snippets and plugin manifests.
    drop(studio);
    let mut reopened = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
    reopened.restore_session = false;
    assert_eq!(reopened.editor_settings.font_size, 16.0);
    assert_eq!(reopened.editor_settings.tab_size, 2);
    assert_eq!(reopened.keymap.action_for(&chord), Some("format"));
    assert_eq!(reopened.user_snippets.len(), 1);
    reopened.load_default_plugins();
    assert!(reopened
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "java-lsp"));
    assert!(reopened
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "python-lsp"));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn vscode_wizard_applies_only_selected_categories_and_handles_missing_folder() {
    let root = scratch("wizard-selection");
    let user = vscode_user_dir(&root);
    let (mut studio, _guard) = studio_for(&root);
    studio.open_vscode_import();
    // APPDATA is the scratch appdata, so automatic detection finds nothing;
    // selecting the fixture folder manually is the fallback path.
    assert!(studio.vscode_import_plan.is_none());
    assert!(studio
        .vscode_import_error
        .clone()
        .unwrap()
        .contains("not found"));
    studio.vscode_import_path = user.display().to_string();
    studio.preview_vscode_import(&user);
    let report = studio
        .apply_vscode_import(VscodeImportSelection {
            settings: true,
            keybindings: false,
            snippets: false,
            extensions: false,
        })
        .unwrap();
    assert_eq!(report.settings_applied.len(), 3);
    assert_eq!(report.skipped_settings, 4);
    assert!(report.keybindings_applied.is_empty());
    assert!(report.snippets_imported.is_empty());
    assert!(report.plugins_installed.is_empty());
    assert_eq!(report.skipped_keybindings, 0);
    assert_eq!(report.skipped_snippets, 0);
    assert_eq!(report.unsupported_extensions, 0);
    assert_eq!(studio.editor_settings.font_size, 16.0);
    assert!(studio
        .keymap
        .action_for(&rstudio::keymap::parse_chord("ctrl+alt+f").unwrap())
        .is_none());
    assert!(studio.user_snippets.is_empty());
    assert!(!studio.plugin_installed_on_disk("java-lsp"));

    studio.preview_vscode_import(&root.join("missing-vscode-folder"));
    assert!(studio.vscode_import_plan.is_none());
    let error = studio.vscode_import_error.clone().unwrap();
    assert!(error.contains("not found"), "{error}");
    assert!(studio
        .apply_selected_vscode_import()
        .unwrap_err()
        .contains("No VS Code import preview"));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn vscode_wizard_reports_parse_warnings_and_keeps_other_categories() {
    let root = scratch("wizard-warnings");
    let user = root.join("Code").join("User");
    write(&user.join("settings.json"), r#"{ "editor.fontSize": 0 }"#);
    write(&user.join("keybindings.json"), "{ not json");
    write(&user.join("snippets").join("bad.json"), "[]");
    write(
        &user.join("extensions.json"),
        r#"[{ "identifier": { "id": "redhat.java" } }]"#,
    );
    let (mut studio, _guard) = studio_for(&root);
    studio.preview_vscode_import(&user);
    let plan = studio
        .vscode_import_plan
        .clone()
        .expect("plan despite warnings");
    assert_eq!(plan.warnings.len(), 2, "{:?}", plan.warnings);
    assert!(plan
        .warnings
        .iter()
        .any(|warning| warning.contains("keybindings.json")));
    assert!(plan
        .warnings
        .iter()
        .any(|warning| warning.contains("snippets/bad.json")));
    assert_eq!(
        plan.settings
            .applied
            .get("editor.fontSize")
            .map(String::as_str),
        Some("0")
    );
    assert_eq!(plan.extensions.mapped.len(), 1);
    let report = studio
        .apply_vscode_import(VscodeImportSelection {
            settings: false,
            keybindings: false,
            snippets: false,
            extensions: true,
        })
        .unwrap();
    assert_eq!(report.plugins_installed, vec!["java-lsp"]);
    let _ = std::fs::remove_dir_all(&root);
}
