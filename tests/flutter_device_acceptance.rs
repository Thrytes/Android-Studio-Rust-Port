//! Real-device Flutter acceptance through the plugin run path.
//!
//! Drives the shipped `fixtures/plugins/dart-flutter/plugin.toml` through
//! `Studio`: `Flutter Run` (`flutter run -d {device}`) starts on the selected
//! device, its output yields the Dart VM service URI, Hot Reload (`r`) makes
//! Flutter reload, the DevTools tool window starts from `{vm_service}`, and
//! `q` quits cleanly.
//!
//! Ignored by default: it needs `flutter`/`adb` on PATH, a connected Android
//! device with "Install via USB" allowed, and a Flutter project. Opt in:
//!
//! ```powershell
//! $env:RUSTUDIO_FLUTTER_DEVICE = 'dea7de7b7d29'
//! $env:RUSTUDIO_FLUTTER_PROJECT = 'C:\path\to\flutter_app'
//! cargo test --locked --test flutter_device_acceptance -- --ignored --nocapture
//! ```

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rstudio::studio::Studio;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-flutter-device-{}-{}-{name}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_log(studio: &Studio) -> String {
    studio
        .run
        .as_ref()
        .map(|run| run.log.text())
        .unwrap_or_default()
}

/// Wait until `needle` appears in the run log or the deadline passes.
fn wait_for_log(studio: &mut Studio, needle: &str, timeout: Duration) -> String {
    let deadline = Instant::now() + timeout;
    loop {
        studio.poll();
        let log = run_log(studio);
        if log.contains(needle) || Instant::now() >= deadline {
            return log;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Whether the probe app process is running on the device.
fn app_pid(device: &str, package: &str) -> String {
    let output = Command::new("adb")
        .args(["-s", device, "shell", "pidof", package])
        .output()
        .expect("adb pidof runs");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[ignore = "needs a connected Android device and a Flutter project; set RUSTUDIO_FLUTTER_DEVICE and RUSTUDIO_FLUTTER_PROJECT"]
#[test]
fn flutter_run_hot_reload_and_devtools_on_a_real_device() {
    let device = match std::env::var("RUSTUDIO_FLUTTER_DEVICE") {
        Ok(value) if !value.trim().is_empty() => value.trim().to_string(),
        _ => {
            eprintln!("RUSTUDIO_FLUTTER_DEVICE is not set; skipping the device acceptance");
            return;
        }
    };
    let project = match std::env::var("RUSTUDIO_FLUTTER_PROJECT") {
        Ok(value) if Path::new(value.trim()).join("pubspec.yaml").is_file() => {
            PathBuf::from(value.trim())
        }
        _ => {
            eprintln!(
                "RUSTUDIO_FLUTTER_PROJECT is not set or has no pubspec.yaml; skipping the device acceptance"
            );
            return;
        }
    };
    let package = std::env::var("RUSTUDIO_FLUTTER_PACKAGE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "com.example.probe_app".to_string());

    // Scratch plugin folder holding only the shipped Dart & Flutter fixture.
    let root = scratch("device");
    let appdata = root.join("appdata");
    let plugin = appdata
        .join("RustStudio")
        .join("plugins")
        .join("dart-flutter");
    std::fs::create_dir_all(&plugin).unwrap();
    let manifest = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join("plugins")
            .join("dart-flutter")
            .join("plugin.toml"),
    )
    .unwrap();
    std::fs::write(plugin.join("plugin.toml"), manifest).unwrap();
    let previous_appdata = std::env::var_os("APPDATA");
    std::env::set_var("APPDATA", &appdata);

    let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
    studio.restore_session = false;
    studio.recovery_root = root.join("recovery");
    studio.load_project(&project);
    studio.load_default_plugins();
    studio.selected_device = Some(device.clone());
    let index = studio
        .configs
        .iter()
        .position(|config| config.label == "Flutter Run")
        .unwrap_or_else(|| {
            panic!(
                "Flutter Run config missing: {:?}",
                studio.configs.iter().map(|c| &c.label).collect::<Vec<_>>()
            )
        });
    studio.select_config(index);
    assert_eq!(studio.task().unwrap(), format!("flutter run -d {device}"));

    studio.run_active().expect("flutter run starts");
    println!("started Flutter Run on {device}");

    // 1. The app builds, installs and launches; its output names the Dart VM service.
    let log = wait_for_log(&mut studio, "VM Service", Duration::from_secs(600));
    let uri = rstudio::pluginrun::vm_service_from_log(&log)
        .unwrap_or_else(|| panic!("no VM service URI in the run log:\n{log}"));
    println!("vm service: {uri}");
    assert!(
        log.contains("Installing build") || log.contains("Flutter run key commands"),
        "flutter run did not reach the running state:\n{log}"
    );
    assert!(
        !app_pid(&device, &package).is_empty(),
        "the app process is not running on {device}"
    );
    // Let flutter run finish printing its key-command help before typing keys.
    let log = wait_for_log(&mut studio, "Hot reload", Duration::from_secs(60));
    assert!(log.contains("Hot reload"), "no key command help:\n{log}");

    // 2. Hot reload: `r` goes to the child's stdin and Flutter reports the reload.
    studio
        .send_run_input("r")
        .expect("hot reload key is written");
    let log = wait_for_log(&mut studio, "Reloaded", Duration::from_secs(120));
    assert!(
        log.contains("Reloaded"),
        "hot reload was not confirmed in the run log:\n{log}"
    );
    println!("hot reload confirmed");

    // 3. DevTools tool window: starts from {vm_service} and serves its URL.
    studio
        .open_tool_window("devtools")
        .expect("devtools starts");
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        studio.poll();
        let output = studio
            .tool_window
            .as_ref()
            .map(|window| window.run.log.text())
            .unwrap_or_default();
        if output.contains("9100")
            || output.contains("server.started")
            || Instant::now() >= deadline
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let window = studio.tool_window.as_ref().expect("devtools session");
    println!("devtools command: {}", window.command);
    println!("devtools output: {}", window.run.log.text());
    assert!(
        window.command.contains(&uri),
        "devtools command did not expand the VM service URI: {}",
        window.command
    );
    assert!(
        !window.run.log.text().trim().is_empty(),
        "devtools produced no output"
    );
    studio.close_tool_window();

    // 4. Quit: `q` ends flutter run and the app process disappears.
    studio.send_run_input("q").expect("quit key is written");
    let deadline = Instant::now() + Duration::from_secs(60);
    while studio.is_running() && Instant::now() < deadline {
        studio.poll();
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(
        !studio.is_running(),
        "flutter run did not exit after q:\n{}",
        run_log(&studio)
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    while !app_pid(&device, &package).is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(300));
    }
    assert!(
        app_pid(&device, &package).is_empty(),
        "the app process is still running on {device} after quitting"
    );

    drop(studio);
    match previous_appdata {
        Some(value) => std::env::set_var("APPDATA", value),
        None => std::env::remove_var("APPDATA"),
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// Pick a breakpoint line inside `main` for the debug acceptance.
///
/// `RUSTUDIO_FLUTTER_BREAK_LINE` wins when set; otherwise the first line that
/// calls `runApp` (or the first statement-looking line inside `main`) is used.
fn debug_break_line(source: &str) -> usize {
    if let Ok(value) = std::env::var("RUSTUDIO_FLUTTER_BREAK_LINE") {
        if let Ok(line) = value.trim().parse::<usize>() {
            return line;
        }
    }
    for (index, line) in source.lines().enumerate() {
        if line.contains("runApp(") || line.contains("runApp<") {
            return index + 1;
        }
    }
    for (index, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        if index > 0 && trimmed.ends_with(';') && !trimmed.starts_with("//") {
            return index + 1;
        }
    }
    1
}

/// Real-device Dart/Flutter debug acceptance: Debug button path -> DAP adapter
/// -> breakpoint hit -> paused source and locals -> one step -> continue ->
/// stop. Ignored by default for the same reason as the run acceptance: it
/// needs a connected Android device with a Flutter project. Opt in with
/// `RUSTUDIO_FLUTTER_DEVICE` and `RUSTUDIO_FLUTTER_PROJECT` (and optionally
/// `RUSTUDIO_FLUTTER_BREAK_LINE`).
#[ignore = "needs a connected Android device, Flutter and a Flutter project; set RUSTUDIO_FLUTTER_DEVICE and RUSTUDIO_FLUTTER_PROJECT"]
#[test]
fn flutter_debug_breakpoint_step_continue_stop_on_a_real_device() {
    let device = match std::env::var("RUSTUDIO_FLUTTER_DEVICE") {
        Ok(value) if !value.trim().is_empty() => value.trim().to_string(),
        _ => {
            eprintln!("RUSTUDIO_FLUTTER_DEVICE is not set; skipping the debug acceptance");
            return;
        }
    };
    let project = match std::env::var("RUSTUDIO_FLUTTER_PROJECT") {
        Ok(value) if Path::new(value.trim()).join("pubspec.yaml").is_file() => {
            PathBuf::from(value.trim())
        }
        _ => {
            eprintln!(
                "RUSTUDIO_FLUTTER_PROJECT is not set or has no pubspec.yaml; skipping the debug acceptance"
            );
            return;
        }
    };
    let main = project.join("lib").join("main.dart");
    let source = std::fs::read_to_string(&main)
        .unwrap_or_else(|error| panic!("read {}: {error}", main.display()));
    let break_line = debug_break_line(&source);

    let root = scratch("debug");
    let appdata = root.join("appdata");
    let plugin = appdata
        .join("RustStudio")
        .join("plugins")
        .join("dart-flutter");
    std::fs::create_dir_all(&plugin).unwrap();
    let manifest = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join("plugins")
            .join("dart-flutter")
            .join("plugin.toml"),
    )
    .unwrap();
    std::fs::write(plugin.join("plugin.toml"), manifest).unwrap();
    let previous_appdata = std::env::var_os("APPDATA");
    std::env::set_var("APPDATA", &appdata);

    let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
    studio.restore_session = false;
    studio.recovery_root = root.join("recovery");
    studio.load_project(&project);
    studio.load_default_plugins();
    studio.selected_device = Some(device.clone());
    let index = studio
        .configs
        .iter()
        .position(|config| config.label == "Flutter Run")
        .unwrap_or_else(|| {
            panic!(
                "Flutter Run config missing: {:?}",
                studio.configs.iter().map(|c| &c.label).collect::<Vec<_>>()
            )
        });
    studio.select_config(index);
    studio.request_file(&main);
    studio.toggle_breakpoint_at_line(break_line);

    let summary = studio
        .debug_active()
        .expect("the Flutter debug session starts");
    println!("debug adapter: {summary}");

    // 1. Breakpoint hit: the session pauses with frames and locals.
    let deadline = Instant::now() + Duration::from_secs(600);
    loop {
        studio.poll();
        if studio.debug.is_paused() && !studio.debug.frames.is_empty() {
            break;
        }
        if studio.banner.is_some() && !studio.dap_debugging() {
            panic!(
                "debug session ended before the breakpoint: {:?}",
                studio.banner
            );
        }
        if Instant::now() >= deadline {
            panic!(
                "no breakpoint hit within 600s: state={:?} banner={:?} output={:?}",
                studio.debug.state, studio.banner, studio.dap_output
            );
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let frame = studio.debug.frames[0].clone();
    let location = studio.debug.frames[0].file.clone().unwrap_or_default();
    println!(
        "paused at {location}:{:?} ({}.{})",
        frame.line, frame.class, frame.method
    );
    assert!(
        location.to_ascii_lowercase().ends_with("main.dart"),
        "paused source is not main.dart: {location}"
    );
    assert!(
        studio
            .doc()
            .is_some_and(|doc| doc.file_name() == "main.dart"),
        "the paused Dart source did not open"
    );
    // Wait for the scope variables to arrive.
    let deadline = Instant::now() + Duration::from_secs(20);
    while studio.debug.variables.is_empty() && Instant::now() < deadline {
        studio.poll();
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("locals: {:?}", studio.debug.variables);
    assert!(
        !studio.debug.variables.is_empty(),
        "no local variables were loaded for the paused frame"
    );

    // 2. One step operation, then pause again.
    studio
        .debug_dap_step(rstudio::debugger::StepKind::Over)
        .expect("step over is sent");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        studio.poll();
        if studio.debug.is_paused() && !studio.debug.frames.is_empty() {
            break;
        }
        if Instant::now() >= deadline {
            panic!(
                "step did not pause again: state={:?} banner={:?}",
                studio.debug.state, studio.banner
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    println!(
        "stepped to {:?}:{:?}",
        studio.debug.frames[0].file, studio.debug.frames[0].line
    );

    // 3. Continue returns to running.
    studio.debug_dap_continue().expect("continue is sent");
    let deadline = Instant::now() + Duration::from_secs(10);
    while studio.debug.state != rstudio::debugger::SessionState::Running
        && Instant::now() < deadline
    {
        studio.poll();
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(
        studio.debug.state,
        rstudio::debugger::SessionState::Running,
        "continue did not resume the app"
    );

    // 4. Stop ends the adapter and then the launched app.
    studio.stop_debug_session();
    assert!(!studio.dap_debugging(), "the Dart adapter was not stopped");
    let package = std::env::var("RUSTUDIO_FLUTTER_PACKAGE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "com.example.probe_app".to_string());
    let deadline = Instant::now() + Duration::from_secs(30);
    while !app_pid(&device, &package).is_empty() && Instant::now() < deadline {
        studio.poll();
        std::thread::sleep(Duration::from_millis(300));
    }
    let pid = app_pid(&device, &package);
    println!("app pid after stop: {pid:?}");
    assert!(
        pid.is_empty(),
        "the app process is still running on {device} after Stop: {pid}"
    );

    drop(studio);
    match previous_appdata {
        Some(value) => std::env::set_var("APPDATA", value),
        None => std::env::remove_var("APPDATA"),
    }
    let _ = std::fs::remove_dir_all(&root);
}
