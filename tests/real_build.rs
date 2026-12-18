//! Regression test using a *real* Gradle build of the two-flavor fixture.
//!
//! Ignored by default because it needs the Android SDK and a warm Gradle cache
//! (about a minute for two builds). Run it explicitly:
//!
//! ```text
//! cargo test --test real_build -- --ignored --nocapture
//! ```
//!
//! It encodes the property the manual Day 2 check demonstrated: after a failed
//! rebuild, with the previously built APKs still on disk, adb is never called.

#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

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

/// Fail fast with one readable line when the real-Gradle environment is absent.
///
/// `--ignored` runs the test for real, so every requirement is named up front
/// instead of surfacing later as a cryptic panic from Gradle or a missing file.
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
    if !missing.is_empty() {
        panic!("real_build requires {}", missing.join("; "));
    }
    let sdk = sdk_root().expect("checked above");
    println!("real_build environment ready: sdk={}", sdk.display());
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

#[test]
#[ignore = "needs Android SDK + JDK + warm Gradle cache; run with --ignored"]
fn failed_real_rebuild_never_reaches_adb() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/demo-app");
    require_real_environment(&fixture);
    assert!(fixture.is_dir(), "fixture missing at {}", fixture.display());

    let work = std::env::temp_dir().join(format!(
        "rstudio-real-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&work);
    copy_tree(&fixture, &work);

    let adb_log = work.join("adb-real.log");
    let bin = env!("CARGO_BIN_EXE_rstudio");
    let fake = env!("CARGO_BIN_EXE_fake-adb");

    let run_once = |log: &Path| {
        Command::new(bin)
            .arg("run")
            .arg("--project")
            .arg(&work)
            .arg("--task")
            .arg(":app:assembleFreeDebug")
            .arg("--adb")
            .arg(fake)
            .env("FAKE_ADB_LOG", log)
            .output()
            .expect("failed to run rstudio")
    };

    // 1. A real, successful Gradle build.
    let first = run_once(&adb_log);
    assert!(
        first.status.success(),
        "expected a successful build; stderr tail:\n{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let apk = work.join("app/build/outputs/apk/free/debug/app-free-debug.apk");
    assert!(apk.is_file(), "expected APK at {}", apk.display());

    // 2. Break the source, leaving the old APK in place.
    let source = work.join("app/src/main/java/dev/rstudio/fixture/MainActivity.java");
    let mut text = fs::read_to_string(&source).unwrap();
    text = text.replace("setContentView(view);", "setContentView(view)");
    fs::write(&source, text).unwrap();

    let second_log = work.join("adb-real-second.log");
    let second = run_once(&second_log);
    assert_eq!(
        second.status.code(),
        Some(1),
        "expected build failure exit; stderr tail:\n{}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert!(
        apk.is_file(),
        "the old APK should still be on disk after the failed build"
    );
    assert!(
        !second_log.exists(),
        "adb ran after a failed build: {:?}",
        fs::read_to_string(&second_log).unwrap_or_default()
    );
}
