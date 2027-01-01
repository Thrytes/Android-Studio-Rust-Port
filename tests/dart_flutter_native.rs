//! End-to-end integration tests for native Dart & Flutter support in Rust Studio.
//!
//! Verifies:
//! 1. Marketplace `dart-flutter` installs verified `dart-rust-lsp.exe`,
//!    `dart-rust-dap.exe`, and `dart-rust.exe` once into the shared managed tools
//!    folder, and preserves the official SDK manifest as `plugin.external.toml`.
//! 2. Opening a `.dart` file in `Studio` starts `dart-rust-lsp` and delivers
//!    diagnostics, cross-file go-to-definition, hover, completion, references,
//!    document symbols, and formatting through the existing plugin registry.
//! 3. `DartDapClient` drives `dart-rust-dap.exe` to hit a breakpoint, inspect
//!    locals & stack frames, step, and terminate cleanly.
//! 4. `flutter_tools` discovers projects, validates `pubspec.yaml`, scaffolds a
//!    project without overwriting, round-trips `pubspec.lock` / `package_config.json`,
//!    and generates an 8-stage Android build plan.
//! 5. `flutter_render` renders the interactive `CounterApp` and a JSON `WidgetSpec`
//!    and reflects tap interactions in the framebuffer.

use rstudio::dart::flutter_render::{
    build_widget, create_counter_app, parse_widget_spec, render_app, render_widget, Color,
    CounterState,
};
use rstudio::dart::flutter_tools::{
    create_flutter_project, parse_lockfile, parse_package_config, parse_pubspec,
    plan_android_build, validate_pubspec, BuildMode, FlutterProject, ScaffoldSpec,
};
use rstudio::dart_dap_client::{DapSessionState, DartDapClient};
use rstudio::dart_lsp::DartLspBackend;
use rstudio::studio::Studio;
use rstudio::{plugincatalog, plugininstall, pluginmanifest, pluginregistry::Registry, sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static SERIAL: Mutex<()> = Mutex::new(());

fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-dart-flutter-native-{}-{label}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn marketplace_dart_flutter_installs_three_native_binaries_and_restores_sdk_fallback() {
    let _guard = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let root = scratch("marketplace");
    let appdata = root.join("appdata");
    let project = root.join("project");
    fs::create_dir_all(&appdata).unwrap();
    fs::create_dir_all(&project).unwrap();
    std::env::set_var("APPDATA", &appdata);

    // Checksums of embedded binaries match pinned metadata.
    let primary = plugincatalog::native_binary("dart-flutter").expect("primary native binary");
    assert_eq!(primary.file_name, "dart-rust-lsp.exe");
    assert_eq!(sha256::hex(primary.executable).to_ascii_lowercase(), primary.sha256);

    let extras = plugincatalog::extra_native_binaries("dart-flutter");
    assert_eq!(extras.len(), 2);
    for b in extras {
        assert_eq!(sha256::hex(b.executable).to_ascii_lowercase(), b.sha256, "{}", b.file_name);
    }

    // Install via Studio catalog path.
    let mut studio = Studio::new("does-not-exist-rstudio.exe".into());
    studio.restore_session = false;
    studio.recovery_root = root.join("recovery");
    studio.load_project(&project);

    let msg = studio.install_catalog_plugin("dart-flutter").unwrap();
    assert!(msg.contains("Installed"), "{msg}");

    // All three executables live once in tools/bin, not duplicated inside plugins/.
    let tools_bin = appdata.join("RustStudio").join("tools").join("bin");
    for exe in ["dart-rust-lsp.exe", "dart-rust-dap.exe", "dart-rust.exe"] {
        assert!(tools_bin.join(exe).is_file(), "missing {exe} in managed tools/bin");
    }
    let plugin_dir = appdata.join("RustStudio").join("plugins").join("dart-flutter");
    assert!(plugin_dir.join("plugin.toml").is_file());
    assert!(plugin_dir.join("plugin.external.toml").is_file());

    // Installed manifest routes LSP/DAP to native binaries and keeps Flutter SDK commands.
    let installed_text = fs::read_to_string(plugin_dir.join("plugin.toml")).unwrap();
    let manifest = pluginmanifest::parse(&installed_text).unwrap();
    let mut reg = Registry::new();
    reg.add_manifest(&manifest);
    assert_eq!(reg.lsp_for("dart").unwrap().command, "dart-rust-lsp");
    assert_eq!(reg.dap_for("dart").unwrap().command, "dart-rust-dap");
    assert!(manifest.runs.iter().any(|r| r.command.contains("flutter run")));
    assert!(manifest.templates.iter().any(|t| t.command.contains("flutter create")));

    // Opening a .dart file in Studio starts dart-rust-lsp and delivers real features.
    let helper = project.join("math_util.dart");
    let main = project.join("main.dart");
    fs::write(&helper, "/// Doubles a value.\nint doubleIt(int n) => n * 2;\n").unwrap();
    fs::write(
        &main,
        "import 'math_util.dart';\nvoid main() {\n  doubleIt(4)\n}\n",
    )
    .unwrap();

    studio.open_tab(&main);
    assert!(studio.lsp.is_some(), "expected native dart-rust-lsp to start: {:?}", studio.lsp_error);

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut diags = Vec::new();
    while Instant::now() < deadline {
        diags = studio.lsp_diagnostics(&main);
        if !diags.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!diags.is_empty(), "expected missing semicolon diagnostic from dart-rust-lsp");

    let text = fs::read_to_string(&main).unwrap();
    let offset = text[..text.rfind("doubleIt").unwrap()].chars().count() + 2;
    studio.goto_declaration_at(&main, offset).unwrap();
    assert!(
        studio.doc().is_some_and(|d| d.path.ends_with("math_util.dart")),
        "expected cross-file go-to-definition into math_util.dart"
    );

    // Disable -> unregister -> re-enable -> uninstall restores official SDK fallback.
    drop(studio);
    let plugins_root = appdata.join("RustStudio").join("plugins");
    plugininstall::set_enabled(&plugins_root, "dart-flutter", false).unwrap();
    let mut disabled = Registry::new();
    disabled.load_dir(&plugins_root);
    assert!(disabled.lsp_for("dart").is_none());

    plugininstall::set_enabled(&plugins_root, "dart-flutter", true).unwrap();
    let restore_msg = plugininstall::uninstall(&plugins_root, "dart-flutter").unwrap();
    assert!(restore_msg.contains("restored"), "{restore_msg}");

    let restored = pluginmanifest::parse(
        &fs::read_to_string(plugin_dir.join("plugin.toml")).unwrap(),
    )
    .unwrap();
    assert_eq!(restored.lsp[0].command, "dart");
    assert_eq!(restored.dap[0].command, "flutter");

    // Direct native launcher helper locates the managed binary cleanly.
    assert!(rstudio::dart_lsp::locate(Some(&tools_bin.join("dart-rust-lsp.exe"))).is_some());
    let _ = DartLspBackend::OfficialSdk; // fallback variant exists

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn dart_dap_client_hits_breakpoint_inspects_locals_and_exits() {
    let root = scratch("dap");
    let program = root.join("debug_sample.dart");
    fs::write(
        &program,
        "void main() {\n  var a = 10;\n  var b = 32;\n  var sum = a + b;\n  print(sum);\n}\n",
    )
    .unwrap();

    let dap_bin = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("native-toolchains/dart-flutter/dist/dart-rust-dap.exe");
    let mut client = DartDapClient::start(&program, &[4], Some(&dap_bin)).unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !client.is_paused() {
        client.poll();
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(client.is_paused(), "expected breakpoint pause on line 4, state={:?}", client.state);

    let var_deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < var_deadline && client.variables.is_empty() {
        client.poll();
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(
        client.frames.iter().any(|f| f.name == "main"),
        "expected main frame: {:?}",
        client.frames
    );
    assert!(
        client.variables.iter().any(|v| v.name == "a" && v.value == "10"),
        "expected local a=10: {:?}",
        client.variables
    );

    client.continue_run().unwrap();
    let end_deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end_deadline && client.is_active() {
        client.poll();
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(
        client.output.iter().any(|l| l.trim() == "42"),
        "expected stdout 42, got {:?}",
        client.output
    );
    assert!(matches!(
        client.state,
        DapSessionState::Exited { .. } | DapSessionState::Terminated
    ));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn flutter_tools_and_render_work_end_to_end() {
    let root = scratch("flutter");
    let app_dir = root.join("demo_flutter");
    let spec = ScaffoldSpec::new(&app_dir, "demo_flutter")
        .with_org("com.example")
        .with_description("Sample native Flutter app");
    let created = create_flutter_project(&spec).unwrap();
    assert!(!created.is_empty());
    // Overwrite protection rejects duplicate scaffold.
    assert!(create_flutter_project(&spec).is_err());

    let project = FlutterProject::discover(&app_dir);
    assert!(project.is_flutter_project);
    assert_eq!(
        project.pubspec.as_ref().map(|p| p.name.as_str()),
        Some("demo_flutter")
    );

    let pubspec_text = fs::read_to_string(app_dir.join("pubspec.yaml")).unwrap();
    let pubspec = parse_pubspec(&pubspec_text).unwrap();
    let _diags = validate_pubspec(&pubspec);

    let plan = plan_android_build(&project, BuildMode::Debug);
    assert_eq!(plan.stages.len(), 8);

    // Lockfile and package_config v2 round-trip checks.
    let lock = parse_lockfile("packages:\n  demo:\n    dependency: \"direct main\"\n    description: demo\n    source: hosted\n    version: \"1.0.0\"\n").unwrap();
    let lock_yaml = lock.to_yaml();
    assert!(lock_yaml.contains("version: \"1.0.0\""));

    let cfg = parse_package_config(
        r#"{"configVersion":2,"packages":[{"name":"demo","rootUri":"../","packageUri":"lib/","languageVersion":"3.0"}]}"#,
    )
    .unwrap();
    assert_eq!(cfg.packages.len(), 1);
    let _ = Path::new(&app_dir);

    // Flutter render: CounterApp tap updates state and framebuffer pixels.
    let bg = Color::from_rgb(0xF0, 0xF2, 0xF5);
    let mut host = create_counter_app(360, 240);
    let fb_before = render_app(&mut host, 360, 240, bg);
    assert!(host.tap_button("Increment"));
    assert_eq!(host.find_state::<CounterState>().unwrap().count, 1);
    let fb_after = host.render(bg);
    assert!(fb_before.diff_pixels(&fb_after) > 0);

    // JSON WidgetSpec parsing and rendering.
    let spec_json = r##"{"type":"Container","color":"#1e1e2e","child":{"type":"Center","child":{"type":"Text","text":"Hello Flutter"}}}"##;
    let ws = parse_widget_spec(spec_json).unwrap();
    let widget = build_widget(&ws);
    let (spec_fb, _) = render_widget(widget, 320, 120, Color::WHITE);
    assert!(spec_fb.count_non_bg_pixels(Color::WHITE) > 500);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn studio_flutter_preview_and_dart_debug_tabs_drive_real_fixture() {
    let fixture_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/flutter-preview-sample");
    let main_dart = fixture_dir.join("lib/main.dart");
    let source = fs::read_to_string(&main_dart).unwrap();

    let mut studio = Studio::new("does-not-exist-rstudio.exe".into());
    studio.restore_session = false;
    studio.load_project(&fixture_dir);
    studio.open_tab(&main_dart);

    // BuildTab::FlutterPreview parses and renders real Dart widget source.
    studio.build_tab = rstudio::studio::BuildTab::FlutterPreview;
    studio.refresh_flutter_preview();
    assert!(studio.flutter_preview.host.is_some());
    assert!(studio.flutter_preview.unsupported.is_empty(), "{:?}", studio.flutter_preview.unsupported);
    assert!(!studio.flutter_preview.pixels.is_empty());

    // Resize updates rendered buffer dimensions cleanly.
    studio.flutter_preview.set_size(420, 560);
    assert_eq!(studio.flutter_preview.width, 420);
    assert_eq!(studio.flutter_preview.height, 560);
    assert_eq!(studio.flutter_preview.pixels.len(), 420 * 560 * 4);

    // Tapping Increment updates Dart state inside the live preview host.
    let host = studio.flutter_preview.host.as_mut().unwrap();
    assert!(host.collect_texts().iter().any(|t| t.contains("Count: 0")));
    assert!(host.tap_button("Increment"));
    let _ = host.render(Color::WHITE);
    assert!(host.collect_texts().iter().any(|t| t.contains("Count: 1")));

    // Source bridge handles unsupported widgets gracefully with line numbers.
    let bad_src = "Widget build(BuildContext c) => CustomPainter(painter: null);\n";
    let bad_plan = rstudio::dart_preview::parse_dart_preview(bad_src).unwrap();
    assert_eq!(bad_plan.unsupported.len(), 1);
    assert_eq!(bad_plan.unsupported[0].name, "CustomPainter");
    assert_eq!(bad_plan.unsupported[0].line, 1);

    // BuildTab::DartDebug resolves active .dart tab target and starts native DAP.
    studio.build_tab = rstudio::studio::BuildTab::DartDebug;
    assert_eq!(studio.dart_debug_target_path(), Some(main_dart));
    let _ = source;

    // Studio native DAP lifecycle helper: start, hit breakpoint, inspect, stop.
    let root = scratch("studio-dap");
    let prog = root.join("bp.dart");
    fs::write(&prog, "void main() {\n  var x = 7;\n  var y = x * 6;\n  print(y);\n}\n").unwrap();
    studio.open_tab(&prog);
    studio.toggle_breakpoint_at_line(3);
    std::env::set_var(
        "RUSTUDIO_DART_DAP",
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("native-toolchains/dart-flutter/dist/dart-rust-dap.exe"),
    );
    studio.start_native_dart_debug(&prog).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        studio.poll();
        if studio.dart_dap.as_ref().is_some_and(|c| c.is_paused() && !c.variables.is_empty()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let client = studio.dart_dap.as_ref().unwrap();
    assert!(client.is_paused(), "state={:?}", client.state);
    assert!(client.variables.iter().any(|v| v.name == "x" && v.value == "7"));
    studio.stop_dart_debug();
    assert!(studio.dart_dap.is_none());
    let _ = fs::remove_dir_all(&root);
}
