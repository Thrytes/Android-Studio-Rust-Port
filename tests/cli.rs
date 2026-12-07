//! Integration tests for the build-and-run chain.
//!
//! These use a stub `gradlew.bat` that records whether it was invoked and writes
//! AGP-shaped build metadata, plus the `fake-adb` stand-in. They verify ordering
//! and refusal behaviour without needing Gradle, an SDK or a device.
//!
//! `tests/real_build.rs` covers the same failed-rebuild property with a real
//! Gradle build; it is `#[ignore]` because it needs the SDK and Gradle cache.

#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-it-{}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst),
        name
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A project whose wrapper records its invocation, then writes metadata for a
/// single `freeDebug` single-APK variant. `RSTUDIO_STUB_FAIL` makes it fail.
fn stub_project() -> PathBuf {
    let dir = scratch("project");
    let bat = r#"@echo off
if defined RSTUDIO_STUB_MARKER echo called>>"%RSTUDIO_STUB_MARKER%"
if defined RSTUDIO_STUB_FAIL (
  echo FAILURE: Build failed with an exception. 1>&2
  exit /b 1
)
set "OUT=%RSTUDIO_STUB_ROOT%\app\build\outputs\apk\free\debug"
mkdir "%OUT%" 2>nul
(
echo {
echo   "version": 3,
echo   "artifactType": {
echo     "type": "APK",
echo     "kind": "Directory"
echo   },
echo   "applicationId": "dev.rstudio.fixture.free",
echo   "variantName": "freeDebug",
echo   "elements": [
echo     {
echo       "type": "SINGLE",
echo       "filters": [],
echo       "outputFile": "app-free-debug.apk"
echo     }
echo   ]
echo }
) > "%OUT%\output-metadata.json"
echo fake-apk> "%OUT%\app-free-debug.apk"
exit /b 0
"#;
    fs::write(dir.join("gradlew.bat"), bat).unwrap();
    dir
}

fn rstudio(project: &Path, task: &str, log: Option<&Path>) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rstudio"));
    cmd.arg("run")
        .arg("--project")
        .arg(project)
        .arg("--task")
        .arg(task)
        .arg("--adb")
        .arg(env!("CARGO_BIN_EXE_fake-adb"))
        .env("RSTUDIO_STUB_ROOT", project)
        .env("RSTUDIO_STUB_MARKER", project.join("wrapper-called.txt"));
    if let Some(log) = log {
        cmd.env("FAKE_ADB_LOG", log);
    }
    cmd
}

fn run(mut cmd: Command) -> Output {
    cmd.output().expect("failed to run rstudio")
}

fn lines(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn invalid_task_never_invokes_the_wrapper() {
    let project = stub_project();
    let adb_log = project.join("adb.log");

    // `clean` is the dangerous example: it deletes build outputs if it runs.
    let out = run(rstudio(&project, "clean", Some(&adb_log)));

    assert_eq!(out.status.code(), Some(2), "expected usage error");
    assert!(
        !project.join("wrapper-called.txt").exists(),
        "the Gradle wrapper was invoked for an invalid task"
    );
    assert!(!adb_log.exists(), "adb was invoked for an invalid task");
}

#[test]
fn non_assemble_task_is_rejected_before_gradle() {
    let project = stub_project();
    let out = run(rstudio(&project, ":app:test", None));

    assert_eq!(out.status.code(), Some(2));
    assert!(!project.join("wrapper-called.txt").exists());
}

#[test]
fn failed_rebuild_with_old_apks_on_disk_never_reaches_adb() {
    let project = stub_project();

    // First run succeeds, leaving a valid APK + metadata behind.
    let first_log = project.join("adb-first.log");
    let first = run(rstudio(&project, ":app:assembleFreeDebug", Some(&first_log)));
    assert!(
        first.status.success(),
        "stub build should succeed: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(project
        .join("app/build/outputs/apk/free/debug/app-free-debug.apk")
        .is_file());

    // Second run fails at build time; the previous APK is still on disk.
    let second_log = project.join("adb-second.log");
    let mut cmd = rstudio(&project, ":app:assembleFreeDebug", Some(&second_log));
    cmd.env("RSTUDIO_STUB_FAIL", "1");
    let second = run(cmd);

    assert_eq!(second.status.code(), Some(1), "expected a build failure exit");
    assert!(
        !second_log.exists(),
        "adb was invoked after a failed build: {:?}",
        lines(&second_log)
    );
}

#[test]
fn activity_from_another_package_is_not_launched() {
    let project = stub_project();
    let adb_log = project.join("adb-wrong.log");
    let mut cmd = rstudio(&project, ":app:assembleFreeDebug", Some(&adb_log));
    cmd.env("FAKE_ADB_WRONG_PACKAGE", "1");
    let out = run(cmd);

    assert_eq!(out.status.code(), Some(1));
    let calls = lines(&adb_log);
    assert!(
        calls.iter().any(|l| l.contains("install")),
        "install should have happened: {calls:?}"
    );
    assert!(
        !calls.iter().any(|l| l.contains("am start")),
        "am start must not run for a foreign component: {calls:?}"
    );
}

#[test]
fn failed_activity_lookup_is_not_launched() {
    let project = stub_project();
    let adb_log = project.join("adb-resolve-fail.log");
    let mut cmd = rstudio(&project, ":app:assembleFreeDebug", Some(&adb_log));
    cmd.env("FAKE_ADB_RESOLVE_FAIL", "1");
    let out = run(cmd);

    assert_eq!(out.status.code(), Some(1));
    let calls = lines(&adb_log);
    assert!(
        !calls.iter().any(|l| l.contains("am start")),
        "am start must not run after a failed resolve: {calls:?}"
    );
}

#[test]
fn happy_path_runs_the_full_sequence() {
    let project = stub_project();
    let adb_log = project.join("adb-ok.log");
    let out = run(rstudio(&project, ":app:assembleFreeDebug", Some(&adb_log)));

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let calls = lines(&adb_log);
    assert_eq!(calls.len(), 4, "unexpected adb sequence: {calls:?}");
    assert!(calls[0].starts_with("devices"));
    assert!(calls[1].contains("install"));
    assert!(calls[2].contains("resolve-activity"));
    assert!(calls[3].contains("am start"));
}
