//! The full demo, through the real widget tree, with a real Gradle build.
//!
//! Ignored by default: it needs the Android SDK and a warm Gradle cache, and a
//! run takes as long as a Gradle build. Run it explicitly:
//!
//! ```text
//! cargo test --test gui_real_run -- --ignored --nocapture
//! ```
//!
//! It opens a disposable copy of the two-flavor fixture in the GUI, edits the
//! greeting string in the editor widget, presses Run, and waits for the build to
//! finish. Then it breaks the source in the copy and runs again, asserting the
//! window reports failure and never reaches deployment.

#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use rstudio::gui::{apply_theme, StudioApp};
use rstudio::studio::{find_cli, RunPhase, Studio, SyncState};

/// Android SDK root from the environment, if one exists.
fn sdk_root() -> Option<PathBuf> {
    for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Ok(value) = std::env::var(var) {
            let path = PathBuf::from(&value);
            if !value.trim().is_empty() && path.is_dir() {
                return Some(path);
            }
        }
    }
    let base = std::env::var("LOCALAPPDATA").ok()?;
    let path = PathBuf::from(base).join("Android").join("Sdk");
    path.is_dir().then_some(path)
}

/// Whether `java` can be started from PATH.
fn java_available() -> bool {
    Command::new("java")
        .arg("-version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

/// Serial of an authorized device from `adb devices`, when one is attached.
fn attached_device(sdk: &Path) -> Option<String> {
    let adb = sdk.join("platform-tools").join("adb.exe");
    if !adb.is_file() {
        return None;
    }
    let output = Command::new(adb).arg("devices").output().ok()?;
    let listing = String::from_utf8_lossy(&output.stdout);
    listing.lines().skip(1).find_map(|line| {
        let mut fields = line.split_whitespace();
        let serial = fields.next()?;
        (fields.next() == Some("device")).then(|| serial.to_string())
    })
}

/// Fail fast with one readable line when the real-Gradle environment is absent.
///
/// A device is reported but not required: with none attached the window is
/// expected to report a deployment failure after a successful build, which the
/// test asserts.
fn require_real_environment(fixture: &Path) {
    let mut missing: Vec<String> = Vec::new();
    if sdk_root().is_none() {
        missing.push("Android SDK (ANDROID_HOME or %LOCALAPPDATA%\\Android\\Sdk)".to_string());
    }
    if !java_available() {
        missing.push("JDK (`java` on PATH)".to_string());
    }
    if !fixture.join("gradlew.bat").is_file() {
        missing.push(format!(
            "Gradle wrapper ({})",
            fixture.join("gradlew.bat").display()
        ));
    }
    let cli = find_cli();
    if !cli.is_file() {
        missing.push(format!("rstudio CLI ({})", cli.display()));
    }
    if !missing.is_empty() {
        panic!("gui_real_run requires {}", missing.join("; "));
    }
    let sdk = sdk_root().expect("checked above");
    match attached_device(&sdk) {
        Some(serial) => println!(
            "gui_real_run environment ready: sdk={} java=yes cli=yes device={serial}",
            sdk.display()
        ),
        None => println!(
            "gui_real_run environment ready: sdk={} java=yes cli=yes device=none (deployment will stop after the build)",
            sdk.display()
        ),
    }
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if matches!(name.as_str(), "build" | ".gradle") {
            continue;
        }
        let src = entry.path();
        let dst = to.join(&name);
        if src.is_dir() {
            copy_tree(&src, &dst);
        } else {
            fs::copy(&src, &dst).unwrap();
        }
    }
}

fn harness(project: PathBuf) -> Harness<'static, StudioApp> {
    let mut studio = Studio::new(find_cli());
    studio.load_project(&project);
    Harness::builder()
        .with_size(egui::Vec2::new(1360.0, 860.0))
        .build_eframe(move |cc| {
            apply_theme(&cc.egui_ctx);
            StudioApp::new(studio)
        })
}

/// Step frames until the run finishes, tracking whether output arrived while it
/// was still running (that is what "streamed" means here).
fn pump_until_finished(h: &mut Harness<'static, StudioApp>, timeout: Duration) -> bool {
    let start = Instant::now();
    let mut saw_streaming = false;
    while start.elapsed() < timeout {
        h.step();
        if let Some(run) = h.state().studio.run.as_ref() {
            if run.is_running() && !run.log.is_empty() {
                saw_streaming = true;
            }
            if !run.is_running() {
                return saw_streaming;
            }
        }
        sleep(Duration::from_millis(40));
    }
    panic!("run did not finish within {timeout:?}");
}

fn pump_until_synced(h: &mut Harness<'static, StudioApp>, timeout: Duration) {
    let start = Instant::now();
    h.state_mut().studio.start_sync();
    while start.elapsed() < timeout {
        h.step();
        if matches!(h.state().studio.sync, SyncState::Ready { .. }) {
            return;
        }
        if let SyncState::Failed { message } = &h.state().studio.sync {
            panic!("sync failed: {message}");
        }
        sleep(Duration::from_millis(50));
    }
    panic!("sync did not finish within {timeout:?}");
}

#[test]
#[ignore = "needs Android SDK + JDK + warm Gradle cache; an authorized device serial is needed for launch (run with --ignored)"]
fn edit_save_and_run_through_the_window() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/demo-app");
    require_real_environment(&fixture);
    let work = std::env::temp_dir().join(format!("rstudio-gui-run-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    copy_tree(&fixture, &work);

    let cli = find_cli();
    assert!(cli.is_file(), "CLI not found at {}", cli.display());

    let mut h = harness(work.clone());
    h.run();
    // Discovery drives the toolbar: only synced variants are runnable.
    pump_until_synced(&mut h, Duration::from_secs(180));

    // 1. Open the string resource from the Project tool window.
    h.get_by_label("strings.xml").click();
    h.run();
    assert_eq!(
        h.state().studio.doc().map(|d| d.file_name()),
        Some("strings.xml".to_string())
    );

    // 2. Edit it in the editor widget.
    let edited = "<resources>\n    <string name=\"app_name\">Fixture</string>\n    \
                  <string name=\"greeting\">Hello from the Rust Studio window</string>\n</resources>\n";
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .set_text_value_accesskit(edited);
    h.run();
    assert!(h.state().studio.doc().unwrap().dirty());

    // 3. Choose Free Debug from the toolbar dropdown, then Run. Run must save
    //    first.
    h.get_by_label("app · freeDebug").click();
    h.run();
    h.get_by_label("app · freeDebug  (:app:assembleFreeDebug)")
        .click();
    h.run();
    h.get_by_label("Run").click();
    // The window shows a spinner and keeps repainting while the build runs, so
    // the UI never "settles": step once to start it, then pump.
    h.step();

    let streamed = pump_until_finished(&mut h, Duration::from_secs(240));
    assert!(
        streamed,
        "no build output arrived while the run was in progress"
    );

    let run = h.state().studio.run.as_ref().expect("run state");
    let log: String = run.log.iter().cloned().collect::<Vec<_>>().join("\n");
    assert!(
        log.contains("BUILD SUCCESSFUL"),
        "expected a real Gradle build in the log:\n{log}"
    );
    assert!(
        fs::read_to_string(work.join("app/src/main/res/values/strings.xml")).unwrap() == edited,
        "Run did not save the edit before building"
    );

    // Either a device was available (launched) or the window reported the
    // no-device result. Both must have passed the build.
    match run.phase {
        RunPhase::Succeeded => {
            assert!(log.contains("result: OK"), "log:\n{log}");
        }
        RunPhase::Failed => {
            assert!(
                log.contains("no authorized device")
                    || log.contains("adb install failed")
                    || log.contains("no authorized devices"),
                "failure was not the expected deployment failure:\n{log}"
            );
            assert!(!log.contains("result: OK"));
        }
        other => panic!("unexpected final phase {other:?}"),
    }
    println!("--- first run finished with {:?} ---", run.phase);

    // 4. Switch variant through the toolbar dropdown and build the Pro flavor.
    h.get_by_label("app · freeDebug").click();
    h.run();
    h.get_by_label("app · proDebug  (:app:assembleProDebug)")
        .click();
    h.run();
    assert_eq!(h.state().studio.task_label(), "app · proDebug");
    h.get_by_label("Run").click();
    h.step();
    pump_until_finished(&mut h, Duration::from_secs(240));

    let run = h.state().studio.run.as_ref().expect("run state");
    let log: String = run.log.iter().cloned().collect::<Vec<_>>().join("\n");
    assert!(
        log.contains("assembleProDebug"),
        "the selected Pro configuration was not the task that ran:\n{log}"
    );
    assert!(
        log.contains("BUILD SUCCESSFUL"),
        "expected the Pro build to succeed:\n{log}"
    );
    assert!(
        work.join("app/build/outputs/apk/pro/debug/app-pro-debug.apk")
            .is_file(),
        "the Pro APK was not produced"
    );
    println!("--- Pro Debug build finished with {:?} ---", run.phase);

    // 5. Break the copy and run again: the window must report failure and stop
    //    before any deployment, with the previous APK still on disk.
    let source = work.join("app/src/main/java/dev/rstudio/fixture/MainActivity.java");
    let text = fs::read_to_string(&source).unwrap();
    fs::write(
        &source,
        text.replace("setContentView(view);", "setContentView(view)"),
    )
    .unwrap();

    h.get_by_label("Run").click();
    h.step();
    pump_until_finished(&mut h, Duration::from_secs(240));

    let run = h.state().studio.run.as_ref().expect("run state");
    let log: String = run.log.iter().cloned().collect::<Vec<_>>().join("\n");
    assert_eq!(run.phase, RunPhase::Failed, "log:\n{log}");
    assert!(
        log.contains("BUILD FAILED") || log.contains("Compilation failed"),
        "expected a compile failure in the log:\n{log}"
    );
    assert!(
        !log.contains("install:"),
        "the failed rebuild must not deploy:\n{log}"
    );
    assert!(!log.contains("result: OK"));

    let apk = work.join("app/build/outputs/apk/free/debug/app-free-debug.apk");
    assert!(apk.is_file(), "the previous APK should still exist");

    println!("--- second run failed as expected, old APK preserved ---");
    let _ = fs::remove_dir_all(&work);
}
