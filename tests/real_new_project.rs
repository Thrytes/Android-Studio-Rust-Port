//! End-to-end proof of the New Project path with a real Gradle build.
//!
//! Ignored by default: needs the Android SDK and a warm Gradle cache. It
//! generates a project through the wizard model, syncs it, edits the greeting
//! and runs the selected configuration. With no device attached, deployment is
//! expected to stop after a successful build; the APK and application ID are
//! then checked directly.

#![cfg(windows)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use rstudio::studio::{RunPhase, Studio, SyncState};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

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
fn attached_device(sdk: &std::path::Path) -> Option<String> {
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
/// The wizard generates the wrapper, so only the SDK and JDK are required. A
/// device is reported but not required: without one the run is expected to
/// stop after the build, which the test asserts.
fn require_real_environment() {
    let mut missing: Vec<String> = Vec::new();
    if sdk_root().is_none() {
        missing.push("Android SDK (ANDROID_HOME or %LOCALAPPDATA%\\Android\\Sdk)".to_string());
    }
    if !java_available() {
        missing.push("JDK (`java` on PATH)".to_string());
    }
    if !missing.is_empty() {
        panic!("real_new_project requires {}", missing.join("; "));
    }
    let sdk = sdk_root().expect("checked above");
    match attached_device(&sdk) {
        Some(serial) => println!(
            "real_new_project environment ready: sdk={} java=yes device={serial}",
            sdk.display()
        ),
        None => println!(
            "real_new_project environment ready: sdk={} java=yes device=none (deployment will stop after the build)",
            sdk.display()
        ),
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-e2e-{}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst),
        name
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn pump(studio: &mut Studio, timeout: Duration, mut done: impl FnMut(&Studio) -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        studio.poll();
        studio.poll_sync();
        if done(studio) {
            return true;
        }
        sleep(Duration::from_millis(100));
    }
    false
}

#[test]
#[ignore = "needs Android SDK + JDK + warm Gradle cache; an authorized device serial is needed for launch (run with --ignored)"]
fn create_sync_edit_and_build_a_fresh_app() {
    require_real_environment();
    let root = scratch("fresh");
    let mut studio = Studio::new(PathBuf::from(env!("CARGO_BIN_EXE_rstudio")));
    studio.restore_session = false;
    studio.start_new_project();
    {
        let wizard = studio.new_project.as_mut().unwrap();
        wizard.app_name = "Fresh & App".into();
        wizard.package = "com.example.fresh".into();
        wizard.location = root.display().to_string();
    }

    let project = studio
        .finish_new_project()
        .expect("generation should succeed");
    assert!(project.is_dir());
    assert!(
        matches!(studio.sync, SyncState::Never),
        "Finish must not block on sync"
    );

    // The IDE starts discovery on a worker thread and keeps polling.
    studio.start_sync();
    assert!(
        matches!(studio.sync, SyncState::Running { .. }),
        "sync should start immediately"
    );
    assert!(
        pump(&mut studio, Duration::from_secs(240), |s| {
            !matches!(s.sync, SyncState::Running { .. })
        }),
        "sync did not finish"
    );
    match &studio.sync {
        SyncState::Ready { model, .. } => {
            assert_eq!(model.variants.len(), 2, "debug + release");
            assert!(model.variants.iter().any(|v| v.name == "debug"));
        }
        other => panic!("sync failed: {other:?}"),
    }
    assert_eq!(
        studio.task_label(),
        "app · debug",
        "the fresh module should be the selected configuration"
    );
    assert_eq!(studio.task().unwrap(), ":app:assembleDebug");

    // Change the visible greeting in the generated strings.xml.
    let strings = project.join("app/src/main/res/values/strings.xml");
    studio.request_file(&strings);
    let original = studio.doc().unwrap().text.clone();
    let edited = original.replace(
        "Hello from Fresh &amp; App!",
        "Hello from the edited greeting!",
    );
    assert_ne!(original, edited, "the generated greeting was not found");
    studio.doc_mut().unwrap().text = edited.clone();
    studio
        .save_active()
        .expect("the edited greeting should save");
    assert_eq!(fs::read_to_string(&strings).unwrap(), edited);

    // Run the synced configuration. A real build must reach the APK.
    studio.run_active().expect("run should start");
    assert!(
        pump(&mut studio, Duration::from_secs(300), |s| !s.is_running()),
        "the build did not finish"
    );

    let run = studio.run.as_ref().expect("run state");
    let log: String = run.log.iter().cloned().collect::<Vec<_>>().join("\n");
    assert!(
        log.contains("BUILD SUCCESSFUL"),
        "expected a successful real build:\n{log}"
    );
    assert!(
        log.contains("com.example.fresh"),
        "the run should identify the generated application ID:\n{log}"
    );

    let apk = project.join("app/build/outputs/apk/debug/app-debug.apk");
    assert!(
        apk.is_file(),
        "the debug APK was not produced at {}",
        apk.display()
    );

    // The APK metadata is the authority on the artifact and application ID.
    let task_ref = rstudio::apk::validate_task(":app:assembleDebug").unwrap();
    let info = rstudio::apk::resolve_with(&project, &task_ref, Some(project.join("app").as_path()))
        .expect("APK metadata should resolve from the real module directory");
    assert_eq!(info.application_id, "com.example.fresh");

    match run.phase {
        RunPhase::Succeeded => {
            // Only if a device was attached; then the greeting on screen is
            // reported by the run log.
            assert!(log.contains("result: OK"), "{log}");
        }
        RunPhase::Failed => {
            assert!(
                log.contains("no authorized device")
                    || log.contains("no authorized devices")
                    || log.contains("adb install failed"),
                "expected only a deployment failure with no device:\n{log}"
            );
            assert!(!log.contains("result: OK"));
        }
        other => panic!("unexpected final phase {other:?}"),
    }

    let _ = fs::remove_dir_all(&root);
}
