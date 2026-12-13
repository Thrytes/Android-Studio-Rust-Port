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
fn relative_project_path_with_spaces_runs_the_wrapper_from_the_project_root() {
    let parent = scratch("relative-parent");
    let project = parent.join("project with spaces");
    fs::create_dir_all(&project).unwrap();
    let record = parent.join("wrapper.log");
    let bat = format!(
        "@echo off\r\necho cwd=%CD%>>\"{}\"\r\necho args=%*>>\"{}\"\r\nexit /b 1\r\n",
        record.display(),
        record.display()
    );
    fs::write(project.join("gradlew.bat"), bat).unwrap();
    let adb_log = parent.join("adb.log");

    // Run from the parent with a relative path that contains spaces.
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rstudio"));
    cmd.current_dir(&parent)
        .arg("run")
        .arg("--project")
        .arg("project with spaces")
        .arg("--task")
        .arg(":app:assembleDebug")
        .arg("--adb")
        .arg(env!("CARGO_BIN_EXE_fake-adb"))
        .env("FAKE_ADB_LOG", &adb_log);
    let out = run(cmd);

    assert_eq!(out.status.code(), Some(1), "the stub build fails");
    let log = fs::read_to_string(&record).expect("the wrapper should have run");
    let entries: Vec<&str> = log.lines().collect();
    assert_eq!(entries.len(), 2, "wrapper must run exactly once: {log}");
    let cwd = entries[0].trim().trim_start_matches("cwd=");
    assert_eq!(
        cwd.to_ascii_lowercase(),
        project.display().to_string().to_ascii_lowercase(),
        "the wrapper ran in the wrong directory"
    );
    assert!(
        entries[1].contains(":app:assembleDebug"),
        "the wrapper did not receive the task: {}",
        entries[1]
    );
    assert!(
        !adb_log.exists(),
        "a failed build must not deploy"
    );

    let _ = fs::remove_dir_all(&parent);
}

#[test]
fn dot_project_and_absolute_paths_still_build() {
    // `.` from inside the project.
    let project = stub_project();
    let dot_log = project.join("adb-dot.log");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rstudio"));
    cmd.current_dir(&project)
        .arg("run")
        .arg("--project")
        .arg(".")
        .arg("--task")
        .arg(":app:assembleFreeDebug")
        .arg("--adb")
        .arg(env!("CARGO_BIN_EXE_fake-adb"))
        .env("FAKE_ADB_LOG", &dot_log)
        .env("RSTUDIO_STUB_ROOT", &project)
        .env("RSTUDIO_STUB_MARKER", project.join("wrapper-called.txt"));
    let out = run(cmd);
    assert!(
        out.status.success(),
        "`--project .` failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(dot_log.exists(), "the deployment steps should have run");

    // An absolute path keeps working (the other tests rely on this, but state
    // it here explicitly next to the relative case).
    let absolute = stub_project();
    let abs_log = absolute.join("adb-absolute.log");
    let out = run(rstudio(
        &absolute,
        ":app:assembleFreeDebug",
        Some(&abs_log),
    ));
    assert!(
        out.status.success(),
        "absolute --project failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(abs_log.exists());

    let _ = fs::remove_dir_all(&project);
    let _ = fs::remove_dir_all(&absolute);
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

// ------------------------------------------------------------ headless CLI

fn rstudio_cmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_rstudio"))
}

#[test]
fn inspect_finds_source_problems_without_gradle() {
    let project = scratch("inspect");
    let src = project.join("app/src/main/java/dev/rstudio");
    fs::create_dir_all(&src).unwrap();
    // Trailing whitespace and a TODO marker both produce findings.
    fs::write(src.join("Main.kt"), "fun main() {   \n    // TODO: polish\n}\n").unwrap();

    let out = run({
        let mut cmd = rstudio_cmd();
        cmd.arg("inspect").arg("--project").arg(&project).arg("--json");
        cmd
    });
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("\"findings\""), "{text}");
    assert!(text.contains("Main.kt"), "{text}");
    assert!(text.contains("trailing") || text.contains("todo"), "{text}");

    let _ = fs::remove_dir_all(&project);
}

#[test]
fn build_and_test_refuse_dangerous_tasks_before_gradle() {
    let project = stub_project();
    for (command, task) in [("build", ":app:clean"), ("test", ":app:clean"), ("test", ":app:assembleDebug")] {
        let out = run({
            let mut cmd = rstudio_cmd();
            cmd.arg(command)
                .arg("--project")
                .arg(&project)
                .arg("--task")
                .arg(task);
            cmd
        });
        assert_eq!(out.status.code(), Some(2), "{command} {task} should be a usage error");
    }
    assert!(
        !project.join("wrapper-called.txt").exists(),
        "Gradle ran for a refused task"
    );
}

#[test]
fn profile_without_dump_reports_the_missing_environment() {
    let project = stub_project();
    let out = run({
        let mut cmd = rstudio_cmd();
        cmd.arg("profile").arg("--project").arg(&project).arg("--memory");
        cmd
    });
    assert_eq!(out.status.code(), Some(3));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--file"), "{stderr}");
}

#[test]
fn mcp_lists_tools_and_reports_unknown_methods() {
    use std::io::Write;
    use std::process::Stdio;

    let mut child = rstudio_cmd()
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("start rstudio mcp");
    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{}}}}"#).unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#).unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list"}}"#).unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":3,"method":"nope"}}"#).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "one response per request: {text}");
    assert!(lines[0].contains("\"serverInfo\""), "{}", lines[0]);
    assert!(lines[1].contains("workspace_sync"), "{}", lines[1]);
    assert!(lines[1].contains("inspect_problems"), "{}", lines[1]);
    assert!(lines[2].contains("-32601"), "{}", lines[2]);
}
