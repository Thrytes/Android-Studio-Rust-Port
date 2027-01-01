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
    let first = run(rstudio(
        &project,
        ":app:assembleFreeDebug",
        Some(&first_log),
    ));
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

    assert_eq!(
        second.status.code(),
        Some(1),
        "expected a build failure exit"
    );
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
    assert!(!adb_log.exists(), "a failed build must not deploy");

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
    let out = run(rstudio(&absolute, ":app:assembleFreeDebug", Some(&abs_log)));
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
    fs::write(
        src.join("Main.kt"),
        "fun main() {   \n    // TODO: polish\n}\n",
    )
    .unwrap();

    let out = run({
        let mut cmd = rstudio_cmd();
        cmd.arg("inspect")
            .arg("--project")
            .arg(&project)
            .arg("--json");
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

/// Run `inspect --json` and return its exit code with the parsed payload.
fn inspect_json(project: &Path) -> (Option<i32>, serde_json::Value) {
    let out = run({
        let mut cmd = rstudio_cmd();
        cmd.arg("inspect")
            .arg("--project")
            .arg(project)
            .arg("--json");
        cmd
    });
    let text = String::from_utf8_lossy(&out.stdout);
    let value: serde_json::Value = serde_json::from_str(text.trim())
        .unwrap_or_else(|error| panic!("inspect --json printed invalid JSON ({error}): {text}"));
    (out.status.code(), value)
}

#[test]
fn inspect_json_reports_hints_with_exit_zero() {
    let project = scratch("inspect-hints-json");
    let src = project.join("app/src/main/java/dev/rstudio");
    fs::create_dir_all(&src).unwrap();
    fs::write(
        src.join("Main.kt"),
        "fun main() {   \n    // TODO: polish\n}\n",
    )
    .unwrap();

    let (code, value) = inspect_json(&project);
    assert_eq!(code, Some(0), "hints alone must exit 0: {value}");
    assert_eq!(value["errors"], 0, "{value}");
    let findings = value["findings"].as_array().expect("findings array");
    assert!(!findings.is_empty(), "{value}");
    assert!(
        findings
            .iter()
            .any(|f| f["file"].as_str().unwrap_or_default().ends_with("Main.kt")),
        "{value}"
    );
    assert!(
        findings
            .iter()
            .any(|f| f["rule"].as_str().is_some_and(|rule| !rule.is_empty())),
        "{value}"
    );

    let _ = fs::remove_dir_all(&project);
}

#[test]
fn inspect_json_exits_one_for_xml_errors() {
    let project = scratch("inspect-xml-json");
    let layout = project.join("app/src/main/res/layout");
    fs::create_dir_all(&layout).unwrap();
    fs::write(
        layout.join("broken.xml"),
        "<LinearLayout>\n    <TextView>\n</LinearLayout>\n",
    )
    .unwrap();

    let (code, value) = inspect_json(&project);
    assert_eq!(code, Some(1), "an XML error must exit 1: {value}");
    assert!(value["errors"].as_u64().unwrap_or(0) >= 1, "{value}");
    let findings = value["findings"].as_array().expect("findings array");
    assert!(
        findings.iter().any(|f| {
            f["file"]
                .as_str()
                .unwrap_or_default()
                .ends_with("broken.xml")
                && f["rule"].as_str().unwrap_or_default().starts_with("xml-")
        }),
        "{value}"
    );

    let _ = fs::remove_dir_all(&project);
}

#[test]
fn open_and_sync_without_a_wrapper_fail_readably() {
    let project = scratch("no-wrapper-sync");
    for command in ["open", "sync"] {
        let out = run({
            let mut cmd = rstudio_cmd();
            cmd.arg(command).arg("--project").arg(&project);
            cmd
        });
        assert_eq!(out.status.code(), Some(1), "{command} without a wrapper");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("Gradle wrapper"), "{command}: {stderr}");
        assert!(stderr.contains("gradlew"), "{command}: {stderr}");
        assert!(!stderr.contains("panicked"), "{command} panicked: {stderr}");
    }
    let _ = fs::remove_dir_all(&project);
}

#[test]
fn dependencies_without_a_wrapper_fails_readably() {
    let project = scratch("no-wrapper-deps");
    let out = run({
        let mut cmd = rstudio_cmd();
        cmd.arg("dependencies").arg("--project").arg(&project);
        cmd
    });
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("no Gradle wrapper found"), "{stderr}");
    assert!(stderr.contains("gradlew.bat"), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");

    let _ = fs::remove_dir_all(&project);
}

#[test]
fn build_and_test_need_a_variant_or_task() {
    let project = scratch("missing-variant");
    for command in ["build", "test"] {
        let out = run({
            let mut cmd = rstudio_cmd();
            cmd.arg(command).arg("--project").arg(&project);
            cmd
        });
        assert_eq!(
            out.status.code(),
            Some(2),
            "{command} without --variant/--task"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("pass --variant <NAME> or --task <TASK>"),
            "{command}: {stderr}"
        );
    }
    let _ = fs::remove_dir_all(&project);
}

#[test]
fn build_and_test_refuse_dangerous_tasks_before_gradle() {
    let project = stub_project();
    for (command, task) in [
        ("build", ":app:clean"),
        ("test", ":app:clean"),
        ("test", ":app:assembleDebug"),
    ] {
        let out = run({
            let mut cmd = rstudio_cmd();
            cmd.arg(command)
                .arg("--project")
                .arg(&project)
                .arg("--task")
                .arg(task);
            cmd
        });
        assert_eq!(
            out.status.code(),
            Some(2),
            "{command} {task} should be a usage error"
        );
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
        cmd.arg("profile")
            .arg("--project")
            .arg(&project)
            .arg("--memory");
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
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{}}}}"#
        )
        .unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
        )
        .unwrap();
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

/// Run the read-only `find_symbol` MCP tool and return its text answer.
fn find_symbol(project: &Path, query: &str) -> String {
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
        let call = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "find_symbol",
                "arguments": {
                    "project": project.display().to_string(),
                    "query": query
                }
            }
        });
        writeln!(stdin, "{call}").unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let response: serde_json::Value =
        serde_json::from_str(text.lines().next().expect("one MCP response"))
            .expect("the MCP response is JSON");
    response["result"]["content"][0]["text"]
        .as_str()
        .expect("text content")
        .to_string()
}

#[test]
fn find_symbol_agrees_between_the_cli_and_the_gui_index() {
    let project = scratch("symbol-query");
    let src = project.join("app/src/main/java/dev/rstudio");
    fs::create_dir_all(&src).unwrap();
    fs::write(
        src.join("Widget.kt"),
        "package dev.rstudio\n\nclass Widget {\n    fun render() {}\n}\n",
    )
    .unwrap();
    fs::write(
        src.join("WidgetFactory.kt"),
        "package dev.rstudio\n\nclass WidgetFactory\n",
    )
    .unwrap();
    fs::write(src.join("Other.kt"), "package dev.rstudio\n\nclass Other\n").unwrap();

    // GUI side: the project through the Studio symbol index.
    let mut studio = rstudio::studio::Studio::new(PathBuf::from("rstudio-not-used.exe"));
    studio.restore_session = false;
    studio.load_project(&project);
    studio.refresh_search_index();
    assert!(studio.wait_for_search_index(std::time::Duration::from_secs(10)));
    // Compare equivalent paths: the CLI prints `/` separators while the GUI
    // index keeps the platform separator, so normalize both to `/`.
    let normalize = |text: String| text.replace('\\', "/");
    let gui: Vec<String> = studio
        .search_symbols()
        .into_iter()
        .map(|(name, detail)| normalize(format!("{name} {detail}")))
        .collect();

    // CLI side: the MCP find_symbol tool. An empty query keeps the whole
    // index, so the two surfaces can be compared entry by entry. The CLI
    // prints `name [kind] path:line`; drop the kind.
    let cli: Vec<String> = find_symbol(&project, "")
        .lines()
        .filter(|line| !line.starts_with("..."))
        .map(|line| {
            let (name, rest) = line.split_once(" [").expect("name [kind]");
            let location = rest.split_once("] ").expect("kind] path:line").1;
            normalize(format!("{name} {location}"))
        })
        .collect();

    assert!(!gui.is_empty());
    assert_eq!(
        cli, gui,
        "CLI and GUI disagree on symbols, their order or their locations"
    );

    // Both surfaces agree on errors too: an unknown query names itself.
    assert_eq!(
        find_symbol(&project, "NoSuchSymbol").trim(),
        "no symbol matching NoSuchSymbol"
    );

    let _ = fs::remove_dir_all(&project);
}

#[test]
fn mcp_direct_tools_write_run_and_manage_plugins_without_the_gui() {
    use std::io::Write;
    use std::process::Stdio;

    let project = scratch("mcp-direct-project");
    let plugins = scratch("mcp-direct-plugins");
    let echo = plugins.join("echo-plugin");
    fs::create_dir_all(&echo).unwrap();
    fs::write(
        echo.join("plugin.toml"),
        "id = \"echo-plugin\"\nname = \"Echo\"\nversion = \"0.1.0\"\napi = 305\n\
         [contributes.run.echo]\nlabel = \"Echo\"\ncommand = \"cmd /C echo plugin-run-ok\"\n\
         [contributes.filetypes]\nfoo = \"foo\"\n",
    )
    .unwrap();

    let mut child = rstudio_cmd()
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("start rstudio mcp");
    let project_text = project.display().to_string();
    let plugins_text = plugins.display().to_string();
    {
        let stdin = child.stdin.as_mut().unwrap();
        let requests = [
            serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
            serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"write_source","arguments":{"project":project_text,"path":"pkg/hello.txt","content":"hello mcp\n"}}}),
            serde_json::json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"write_source","arguments":{"project":project_text,"path":"../escape.txt","content":"no"}}}),
            serde_json::json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"run_command","arguments":{"project":project_text,"argv":["cmd","/C","echo direct-ok"]}}}),
            serde_json::json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"run_command","arguments":{"project":project_text,"argv":["cmd","/C","exit 5"]}}}),
            serde_json::json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"list_plugins","arguments":{"plugins_dir":plugins_text}}}),
            serde_json::json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"run_plugin","arguments":{"project":project_text,"key":"echo","plugins_dir":plugins_text}}}),
            serde_json::json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"install_plugin","arguments":{"id":"python-lsp","plugins_dir":plugins_text}}}),
            serde_json::json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"set_plugin_enabled","arguments":{"id":"echo-plugin","enabled":false,"plugins_dir":plugins_text}}}),
            serde_json::json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"list_plugins","arguments":{"plugins_dir":plugins_text}}}),
            serde_json::json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"plugin_catalog","arguments":{"plugins_dir":plugins_text}}}),
            serde_json::json!({"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"search_plugins","arguments":{"query":"python","plugins_dir":plugins_text}}}),
        ];
        for request in requests {
            writeln!(stdin, "{request}").unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "rstudio mcp exits 0");
    let text = String::from_utf8_lossy(&out.stdout);
    let responses: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("each MCP line is JSON"))
        .collect();
    assert_eq!(responses.len(), 12, "{text}");

    let tools = responses[0]["result"]["tools"].to_string();
    for name in [
        "write_source",
        "run_command",
        "list_plugins",
        "plugin_catalog",
        "search_plugins",
        "install_plugin",
        "set_plugin_enabled",
        "run_plugin",
    ] {
        assert!(tools.contains(name), "missing tool {name}: {tools}");
    }

    let wrote = &responses[1]["result"];
    assert_eq!(wrote["isError"], false, "{wrote}");
    assert!(wrote["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("pkg/hello.txt"));
    assert_eq!(
        fs::read_to_string(project.join("pkg").join("hello.txt")).unwrap(),
        "hello mcp\n"
    );
    assert_eq!(responses[2]["error"]["code"], -32602, "{}", responses[2]);
    assert!(!project.parent().unwrap().join("escape.txt").exists());

    let ran = &responses[3]["result"];
    assert_eq!(ran["isError"], false, "{ran}");
    assert!(ran["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("direct-ok"));
    let failed = &responses[4]["result"];
    assert_eq!(failed["isError"], true, "{failed}");
    assert!(failed["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("exit code: 5"));

    let listed = responses[5]["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(listed.contains("echo-plugin"), "{listed}");
    assert!(listed.contains("run echo"), "{listed}");
    let plugin_run = &responses[6]["result"];
    assert_eq!(plugin_run["isError"], false, "{plugin_run}");
    let plugin_text = plugin_run["content"][0]["text"].as_str().unwrap();
    assert!(plugin_text.contains("plugin-run-ok"), "{plugin_text}");
    assert!(plugin_text.contains("exit code: 0"), "{plugin_text}");

    assert_eq!(responses[7]["result"]["isError"], false, "{}", responses[7]);
    assert!(plugins.join("python-lsp").join("plugin.toml").is_file());
    assert_eq!(responses[8]["result"]["isError"], false, "{}", responses[8]);
    assert!(echo.join("disabled").is_file());
    let disabled = responses[9]["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(
        disabled.contains("echo-plugin 0.1.0 disabled"),
        "{disabled}"
    );
    let catalog = responses[10]["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    let search = responses[11]["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(search.contains("python-lsp"), "{search}");
    assert!(catalog.contains("python-lsp"), "{catalog}");
    assert!(catalog.contains("[installed]"), "{catalog}");

    let _ = fs::remove_dir_all(&project);
    let _ = fs::remove_dir_all(&plugins);
}
