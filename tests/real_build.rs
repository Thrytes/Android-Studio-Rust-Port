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
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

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
#[ignore = "needs Android SDK + Gradle cache; run with --ignored"]
fn failed_real_rebuild_never_reaches_adb() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/demo-app");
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
