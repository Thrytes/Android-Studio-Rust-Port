//! Output readers must survive bytes that are not valid UTF-8.
//!
//! Windows build tools and logcat print localized text in the console code
//! page. One undecodable byte used to end the reader, hiding the real compiler
//! error. These tests use local stand-in processes only: no Gradle, no device.
//!
//! `fake-gradle` writes a valid line, an invalid byte, then a final error on
//! both streams and exits 3. `fake-adb` does the same for `logcat`.

#![cfg(windows)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rstudio::adb::LogcatStream;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-output-{}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst),
        name
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_bad_byte_does_not_hide_the_final_build_error_or_allow_deployment() {
    let project = scratch("build");
    // The wrapper is the stand-in build tool; it never builds anything.
    let wrapper = format!(
        "@echo off\r\n\"{}\"\r\nexit /b 3\r\n",
        env!("CARGO_BIN_EXE_fake-gradle")
    );
    fs::write(project.join("gradlew.bat"), wrapper).unwrap();
    let adb_log = project.join("adb.log");

    let out = Command::new(env!("CARGO_BIN_EXE_rstudio"))
        .arg("run")
        .arg("--project")
        .arg(&project)
        .arg("--task")
        .arg(":app:assembleDebug")
        .arg("--adb")
        .arg(env!("CARGO_BIN_EXE_fake-adb"))
        .env("FAKE_ADB_LOG", &adb_log)
        .output()
        .expect("rstudio should run");

    assert_eq!(out.status.code(), Some(1), "a failed build must exit 1");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let all = format!("{stdout}\n{stderr}");

    assert!(
        all.contains("FINAL: stdout compiler error"),
        "the final stdout error was lost:\n{all}"
    );
    assert!(
        all.contains("FINAL: stderr compiler error"),
        "the final stderr error was lost:\n{all}"
    );
    assert!(
        all.contains('\u{FFFD}'),
        "the invalid line should be decoded with a replacement character:\n{all}"
    );
    assert!(
        all.contains("Gradle build failed"),
        "the failure reason should still be reported:\n{all}"
    );
    assert!(
        !adb_log.exists(),
        "a failed build must not reach adb: {:?}",
        fs::read_to_string(&adb_log)
    );

    let _ = fs::remove_dir_all(&project);
}

#[test]
fn logcat_keeps_reading_after_an_invalid_utf8_line() {
    let adb = PathBuf::from(env!("CARGO_BIN_EXE_fake-adb"));
    let mut stream = LogcatStream::start(&adb, "FAKE0001").expect("logcat should start");

    let start = Instant::now();
    let mut lines: Vec<String> = Vec::new();
    while start.elapsed() < Duration::from_secs(10) {
        lines.extend(stream.poll(64));
        if lines.iter().any(|l| l.contains("FINAL: logcat error")) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    stream.stop();

    assert!(
        lines.iter().any(|l| l.contains("valid log line")),
        "the valid line before the bad byte was lost: {lines:?}"
    );
    assert!(
        lines.iter().any(|l| l.contains('\u{FFFD}')),
        "the invalid line should be shown with a replacement character: {lines:?}"
    );
    assert!(
        lines.iter().any(|l| l.contains("FINAL: logcat error")),
        "reading stopped at the invalid byte, losing the final error: {lines:?}"
    );
}
