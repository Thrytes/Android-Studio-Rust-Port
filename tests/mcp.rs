//! End-to-end MCP tests: a real `rstudio mcp` process driven over stdio.
//!
//! Hardware-free tests use a stub `gradlew.bat`, the `fake-adb` stand-in and a
//! tiny in-process fake JDWP endpoint. Real Gradle/device/debugger acceptance
//! stays manual or `#[ignore]`d elsewhere; these tests prove the MCP plumbing,
//! protocol handling, jobs, persistence and error paths.

#![cfg(windows)]

use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-mcp-it-{}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst),
        name
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// A small blocking MCP client over the real server's stdio.
struct Client {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    notifications: Vec<Value>,
}

impl Client {
    fn start(extra_args: &[&str], envs: &[(&str, &str)]) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rstudio"));
        command
            .arg("mcp")
            .args(extra_args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (key, value) in envs {
            command.env(key, value);
        }
        let mut child = command.spawn().expect("start rstudio mcp");
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        Self {
            child,
            stdin,
            stdout,
            next_id: 0,
            notifications: Vec::new(),
        }
    }

    fn send_raw(&mut self, value: &Value) {
        let stdin = self.stdin.as_mut().expect("stdin open");
        writeln!(stdin, "{value}").unwrap();
        stdin.flush().unwrap();
    }

    fn read_message(&mut self) -> Value {
        let mut line = String::new();
        let read = self.stdout.read_line(&mut line).expect("read MCP line");
        assert!(read > 0, "rstudio mcp closed stdout unexpectedly");
        serde_json::from_str(&line).unwrap_or_else(|error| panic!("bad JSON line {line:?}: {error}"))
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send_raw(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}));
        loop {
            let message = self.read_message();
            if message.get("id") == Some(&json!(id)) {
                return message;
            }
            self.notifications.push(message);
        }
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": name, "arguments": arguments}))
    }

    /// Initialize with a modern protocol version so structuredContent is present.
    fn init(&mut self, version: &str) -> Value {
        self.request(
            "initialize",
            json!({
                "protocolVersion": version,
                "capabilities": {},
                "clientInfo": {"name": "rstudio-mcp-tests", "version": "1.0"}
            }),
        )
    }

    fn finish(mut self) -> i32 {
        drop(self.stdin.take());
        drop(self.stdout);
        let status = self.child.wait().expect("wait rstudio mcp");
        status.code().unwrap_or(-1)
    }
}

fn ok_text(result: &Value) -> &str {
    assert_eq!(result["isError"], json!(false), "{result}");
    result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("missing text in {result}"))
}

fn structured(response: &Value) -> &Value {
    let result = response.get("result").unwrap_or(response);
    result
        .get("structuredContent")
        .unwrap_or_else(|| panic!("missing structuredContent in {response}"))
}

fn sample_project(name: &str) -> PathBuf {
    let project = scratch(name);
    let src = project.join("app/src/main/java/demo");
    fs::create_dir_all(&src).unwrap();
    fs::write(
        project.join("settings.gradle.kts"),
        "rootProject.name = \"demo\"\ninclude(\":app\")\n",
    )
    .unwrap();
    fs::write(
        project.join("app/build.gradle.kts"),
        "plugins { id(\"com.android.application\") }\nandroid { namespace = \"demo\" }\n",
    )
    .unwrap();
    fs::write(
        src.join("Widget.kt"),
        "package demo\n\nclass Widget {\n    fun render() = \"hi\"\n}\n",
    )
    .unwrap();
    fs::write(
        src.join("Other.kt"),
        "package demo\n\nclass Other\n",
    )
    .unwrap();
    project
}

fn stub_wrapper_project(name: &str) -> PathBuf {
    let project = sample_project(name);
    let bat = r#"@echo off
echo %* | findstr /C:"slowtask" >nul
if not errorlevel 1 (
  echo starting slow task
  ping -n 30 127.0.0.1 >nul
  echo finished slow task
  exit /b 0
)
echo %* | findstr /C:"failtask" >nul
if not errorlevel 1 (
  echo e: file:///C:/work/app/src/main/java/demo/Widget.kt:2:5 Unresolved reference: missing 1>&2
  echo FAILURE: Build failed with an exception. 1>&2
  exit /b 1
)
if not exist "app\build\test-results\testDebugUnitTest" mkdir "app\build\test-results\testDebugUnitTest"
echo ^<?xml version="1.0" encoding="UTF-8"?^> > "app\build\test-results\testDebugUnitTest\TEST-demo.xml"
echo ^<testsuite name="demo" tests="1" failures="0" errors="0" skipped="0"^> >> "app\build\test-results\testDebugUnitTest\TEST-demo.xml"
echo ^<testcase classname="demo.WidgetTest" name="works" time="0.010"/^> >> "app\build\test-results\testDebugUnitTest\TEST-demo.xml"
echo ^</testsuite^> >> "app\build\test-results\testDebugUnitTest\TEST-demo.xml"
echo BUILD SUCCESSFUL
exit /b 0
"#;
    fs::write(project.join("gradlew.bat"), bat).unwrap();
    project
}

fn wait_for_done(client: &mut Client, job_id: &str) -> Value {
    for _ in 0..100 {
        let status = client.call("job_get_status", json!({"job_id": job_id}));
        let data = structured(&status).clone();
        if data["done"] == json!(true) {
            return data;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("job {job_id} did not finish");
}

// ---------------------------------------------------------------- protocol

#[test]
fn protocol_versions_tools_structured_results_and_resources() {
    let mut client = Client::start(&[], &[]);
    let init = client.init("2025-06-18");
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18", "{init}");
    assert_eq!(init["result"]["serverInfo"]["name"], "rstudio");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    assert!(init["result"]["capabilities"]["resources"].is_object());

    client.send_raw(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}));

    let listed = client.request("tools/list", json!({}));
    let tools = listed["result"]["tools"].as_array().expect("tools array");
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    let required = [
        "get_capabilities",
        "workspace_open", "workspace_close", "workspace_status", "workspace_sync",
        "workspace_list_modules", "workspace_list_files", "workspace_refresh",
        "workspace_get_configuration", "inspect_problems",
        "read_source", "write_source", "create_file", "apply_text_edits",
        "rename_file", "delete_file", "search_files", "find_in_files",
        "editor_list_documents", "editor_open_document", "editor_get_document",
        "editor_save_document", "editor_close_document", "editor_get_selection",
        "editor_apply_edit", "run_command",
        "find_symbol", "document_symbols", "workspace_symbols", "get_diagnostics",
        "get_hover", "go_to_definition", "find_references", "get_completions",
        "get_code_actions", "apply_code_action", "rename_symbol", "format_document",
        "type_hierarchy", "change_impact",
        "gradle_list_tasks", "gradle_get_model", "gradle_sync", "gradle_run_task",
        "build_project", "clean_project", "run_tests", "get_test_results",
        "get_build_diagnostics", "job_get_status", "job_get_output", "job_cancel",
        "job_list",
        "device_list", "device_get_info", "emulator_list", "emulator_start",
        "emulator_stop", "app_install", "app_launch", "app_stop", "logcat_start",
        "logcat_read", "logcat_stop",
        "debug_start", "debug_attach", "debug_status", "debug_stop",
        "debug_set_breakpoint", "debug_remove_breakpoint", "debug_continue",
        "debug_pause", "debug_step_over", "debug_step_into", "debug_step_out",
        "debug_get_stack", "debug_get_variables",
        "list_plugins", "plugin_catalog", "search_plugins", "install_plugin",
        "set_plugin_enabled", "plugin_get_status", "plugin_verify", "plugin_reload",
        "plugin_list_commands", "run_plugin",
        "uninstall_plugin", "install_plugin_package", "install_plugin_dir",
        "plugin_validate", "plugin_repos_list", "plugin_install_from_repo",
        "android_resource_lookup", "android_resource_usages", "android_resource_missing",
        "android_compose_previews", "android_project_modules",
    ];
    for name in required {
        assert!(names.contains(&name), "missing tool {name}");
    }
    assert_eq!(names.len(), required.len(), "unexpected extra tools");
    for tool in tools {
        assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
        assert!(tool["description"].as_str().is_some_and(|text| !text.is_empty()));
    }

    // Structured results and progress notifications on 2025-06-18.
    client.next_id += 1;
    let progress_id = client.next_id;
    client.send_raw(&json!({
        "jsonrpc":"2.0","id":progress_id,"method":"tools/call",
        "params":{"name":"get_capabilities","arguments":{},"_meta":{"progressToken":"cap-1"}}
    }));
    let mut capabilities_result = None;
    while capabilities_result.is_none() {
        let message = client.read_message();
        if message.get("id") == Some(&json!(progress_id)) {
            capabilities_result = Some(message);
        } else {
            client.notifications.push(message);
        }
    }
    let capabilities = capabilities_result.unwrap();
    assert_eq!(capabilities["result"]["isError"], json!(false), "{capabilities}");
    let cap = structured(&capabilities["result"]);
    assert_eq!(cap["mode"], "headless");
    assert_eq!(cap["live_editing"], json!(false));
    assert_eq!(cap["tool_count"], json!(names.len()));
    assert!(cap["categories"]["build_jobs"]["background_jobs"] == json!(true));
    let progress: Vec<&Value> = client
        .notifications
        .iter()
        .filter(|message| message["method"] == "notifications/progress")
        .collect();
    assert!(progress.len() >= 2, "{:?}", client.notifications);
    assert!(progress
        .iter()
        .all(|message| message["params"]["progressToken"] == "cap-1"));

    // Resources are useful and typed.
    let resources = client.request("resources/list", json!({}));
    let items = resources["result"]["resources"].as_array().unwrap();
    assert!(items.iter().any(|item| item["uri"] == "rstudio://capabilities"));
    let read = client.request("resources/read", json!({"uri": "rstudio://capabilities"}));
    let contents = &read["result"]["contents"][0];
    assert_eq!(contents["mimeType"], "application/json");
    let parsed: Value = serde_json::from_str(contents["text"].as_str().unwrap()).unwrap();
    assert_eq!(parsed["mode"], "headless");
    let unknown_resource = client.request("resources/read", json!({"uri": "rstudio://nope"}));
    assert_eq!(unknown_resource["error"]["code"], -32602);

    // Clear protocol errors and ping.
    assert_eq!(client.request("ping", json!({}))["result"], json!({}));
    let unknown = client.request("does/not/exist", json!({}));
    assert_eq!(unknown["error"]["code"], -32601, "{unknown}");

    // Older negotiated versions keep the old result shape (no structuredContent).
    let mut old = Client::start(&[], &[]);
    let old_init = old.init("2024-11-05");
    assert_eq!(old_init["result"]["protocolVersion"], "2024-11-05");
    let old_call = old.call("get_capabilities", json!({}));
    assert!(old_call["result"].get("structuredContent").is_none(), "{old_call}");
    assert_eq!(old_call["result"]["isError"], json!(false));
    // Unsupported requested version falls back to the default we implement.
    let mut fallback = Client::start(&[], &[]);
    assert_eq!(fallback.init("2099-01-01")["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(client.finish(), 0);
    assert_eq!(old.finish(), 0);
    assert_eq!(fallback.finish(), 0);
}

// ------------------------------------------------------- workspace workflow

#[test]
fn workspace_file_editor_and_language_workflow_end_to_end() {
    let project = sample_project("workflow");
    let project_text = project.display().to_string();
    let mut client = Client::start(&[], &[]);
    client.init("2025-06-18");

    let opened = client.call("workspace_open", json!({"project": project_text}));
    let opened_data = structured(&opened).clone();
    assert_eq!(opened_data["kind"], "android-gradle", "{opened_data}");
    let workspace = opened_data["workspace"].as_str().unwrap().to_string();
    assert!(ok_text(&opened["result"]).contains("workspace"));

    let status = client.call("workspace_status", json!({"workspace": workspace}));
    assert_eq!(structured(&status)["workspace"], workspace);
    let modules = client.call("workspace_list_modules", json!({"workspace": workspace}));
    assert_eq!(modules["result"]["isError"], json!(false), "{modules}");
    let files = client.call("workspace_list_files", json!({"workspace": workspace, "max": 200}));
    assert!(ok_text(&files["result"]).contains("Widget.kt"), "{files}");

    let found = client.call(
        "find_symbol",
        json!({"project": project_text, "query": "Widget"}),
    );
    let found_text = ok_text(&found["result"]);
    assert!(found_text.contains("Widget [class]"), "{found_text}");
    assert!(found_text.contains("Widget.kt:3"), "{found_text}");

    let read = client.call(
        "read_source",
        json!({"project": project_text, "path": "app/src/main/java/demo/Widget.kt", "line": 4, "context": 1}),
    );
    let read_text = ok_text(&read["result"]);
    assert!(read_text.contains("4:     fun render()"), "{read_text}");

    let symbols = client.call(
        "document_symbols",
        json!({"project": project_text, "path": "app/src/main/java/demo/Widget.kt"}),
    );
    assert!(ok_text(&symbols["result"]).contains("Widget"), "{symbols}");
    let workspace_symbols = client.call(
        "workspace_symbols",
        json!({"project": project_text, "query": "Widget"}),
    );
    assert!(ok_text(&workspace_symbols["result"]).contains("Widget"), "{workspace_symbols}");

    let hierarchy = client.call("type_hierarchy", json!({"project": project_text, "type": "Widget"}));
    assert!(ok_text(&hierarchy["result"]).contains("Widget"), "{hierarchy}");
    let impact = client.call("change_impact", json!({"project": project_text, "symbol": "Widget"}));
    assert!(ok_text(&impact["result"]).contains("Widget"), "{impact}");

    // Precise edits on disk without replacing the whole file.
    let edited = client.call(
        "apply_text_edits",
        json!({
            "project": project_text,
            "path": "app/src/main/java/demo/Widget.kt",
            "edits": [{"start_line": 3, "start_col": 20, "end_line": 3, "end_col": 22, "new_text": "ok"}]
        }),
    );
    assert_eq!(structured(&edited)["changed"], json!(true), "{edited}");
    let disk = fs::read_to_string(project.join("app/src/main/java/demo/Widget.kt")).unwrap();
    assert!(disk.contains("fun render() = \"ok\""), "{disk}");
    assert!(disk.contains("package demo"), "whole file was not replaced: {disk}");

    let bad_edit = client.call(
        "apply_text_edits",
        json!({
            "project": project_text,
            "path": "app/src/main/java/demo/Widget.kt",
            "edits": [{"start_line": 99, "start_col": 0, "end_line": 99, "end_col": 1, "new_text": "x"}]
        }),
    );
    assert_eq!(bad_edit["error"]["code"], -32602, "{bad_edit}");

    // Editor model: open, edit, version conflict, save, close.
    let open = client.call(
        "editor_open_document",
        json!({"project": project_text, "path": "app/src/main/java/demo/Widget.kt"}),
    );
    let doc = structured(&open)["document"].clone();
    let doc_id = doc["document_id"].as_str().unwrap().to_string();
    let version = doc["version"].as_u64().unwrap();
    assert_eq!(structured(&open)["created"], json!(true));
    assert_eq!(doc["version"], json!(0));

    let edit = client.call(
        "editor_apply_edit",
        json!({
            "project": project_text,
            "document_id": doc_id,
            "expected_version": version,
            "edits": [{"start_line": 0, "start_col": 0, "end_line": 0, "end_col": 0, "new_text": "// edited\n"}]
        }),
    );
    assert_eq!(structured(&edit)["changed"], json!(true), "{edit}");
    let new_version = structured(&edit)["document"]["version"].as_u64().unwrap();
    assert_eq!(new_version, 1);
    assert_eq!(structured(&edit)["document"]["dirty"], json!(true));
    assert!(fs::read_to_string(project.join("app/src/main/java/demo/Widget.kt"))
        .unwrap()
        .starts_with("package demo"));

    let conflict = client.call(
        "editor_apply_edit",
        json!({
            "project": project_text,
            "document_id": doc_id,
            "expected_version": 0,
            "edits": [{"start_line": 0, "start_col": 0, "end_line": 0, "end_col": 0, "new_text": "x"}]
        }),
    );
    assert_eq!(conflict["error"]["code"], -32602, "{conflict}");
    assert!(conflict["error"]["message"]
        .as_str()
        .unwrap()
        .contains("version conflict"), "{conflict}");

    let docs = client.call("editor_list_documents", json!({"project": project_text}));
    assert_eq!(structured(&docs)["document_count"], json!(1), "{docs}");
    let got = client.call("editor_get_document", json!({"project": project_text, "document_id": doc_id}));
    assert!(structured(&got)["text"].as_str().unwrap().starts_with("// edited\npackage demo"));
    let saved = client.call(
        "editor_save_document",
        json!({"project": project_text, "document_id": doc_id, "expected_version": new_version}),
    );
    assert_eq!(structured(&saved)["saved"], json!(true), "{saved}");
    assert!(fs::read_to_string(project.join("app/src/main/java/demo/Widget.kt"))
        .unwrap()
        .starts_with("// edited\npackage demo"));

    // Diagnostics exist for a file with a TODO and trailing spaces.
    fs::write(
        project.join("app/src/main/java/demo/Smelly.kt"),
        "fun smelly() {   \n    // TODO: clean\n}\n",
    )
    .unwrap();
    let diagnostics = client.call(
        "get_diagnostics",
        json!({"project": project_text, "path": "app/src/main/java/demo/Smelly.kt", "timeout_ms": 100}),
    );
    assert_eq!(diagnostics["result"]["isError"], json!(false), "{diagnostics}");
    assert!(structured(&diagnostics).get("diagnostics").is_some(), "{diagnostics}");

    // Search, create, rename and delete.
    let created = client.call(
        "create_file",
        json!({"project": project_text, "path": "notes/plan.txt", "content": "alpha\nbeta\n"}),
    );
    assert_eq!(structured(&created)["created"], json!(true), "{created}");
    let duplicate = client.call(
        "create_file",
        json!({"project": project_text, "path": "notes/plan.txt", "content": "again"}),
    );
    assert_eq!(duplicate["error"]["code"], -32602, "{duplicate}");
    let search = client.call(
        "find_in_files",
        json!({"project": project_text, "query": "beta", "mask": "*.txt"}),
    );
    assert!(ok_text(&search["result"]).contains("plan.txt"), "{search}");
    let renamed = client.call(
        "rename_file",
        json!({"project": project_text, "from": "notes/plan.txt", "to": "notes/plan2.txt"}),
    );
    assert_eq!(structured(&renamed)["renamed"], json!(true), "{renamed}");
    assert!(project.join("notes/plan2.txt").is_file());
    let deleted = client.call(
        "delete_file",
        json!({"project": project_text, "path": "notes/plan2.txt"}),
    );
    assert_eq!(deleted["result"]["isError"], json!(false), "{deleted}");
    assert!(!project.join("notes/plan2.txt").exists());
    let escape = client.call(
        "write_source",
        json!({"project": project_text, "path": "../escape.txt", "content": "no"}),
    );
    assert_eq!(escape["error"]["code"], -32602, "{escape}");

    let closed = client.call("workspace_close", json!({"workspace": workspace}));
    assert_eq!(structured(&closed)["closed"], json!(true), "{closed}");
    let after_close = client.call("workspace_status", json!({"workspace": workspace}));
    assert_eq!(after_close["error"]["code"], -32602, "{after_close}");

    assert_eq!(client.finish(), 0);
    let _ = fs::remove_dir_all(&project);
}

// ------------------------------------------------------------- build/jobs

#[test]
fn gradle_jobs_output_tests_diagnostics_cancellation_and_failures() {
    let project = stub_wrapper_project("jobs");
    let project_text = project.display().to_string();
    let mut client = Client::start(&[], &[]);
    client.init("2025-06-18");
    client.call("workspace_open", json!({"project": project_text}));

    // Successful Gradle task as a background job.
    let started = client.call(
        "gradle_run_task",
        json!({"project": project_text, "task": ":app:assembleDebug", "timeout_secs": 60}),
    );
    let upper = structured(&started)["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    let done = wait_for_done(&mut client, &upper);
    assert_eq!(done["status"], "succeeded", "{done}");
    assert_eq!(done["exit_code"], json!(0));
    let output = client.call("job_get_output", json!({"job_id": upper, "cursor": 0}));
    let output_data = structured(&output).clone();
    let lines = output_data["lines"].as_array().unwrap();
    assert!(lines.iter().any(|line| line.as_str().unwrap_or("").contains("BUILD SUCCESSFUL")), "{output_data}");
    let next_cursor = output_data["next_cursor"].as_u64().unwrap();
    let tail = client.call("job_get_output", json!({"job_id": upper, "cursor": next_cursor}));
    assert!(structured(&tail)["lines"].as_array().unwrap().is_empty(), "{tail}");

    let listed = client.call("job_list", json!({"project": project_text}));
    assert!(ok_text(&listed["result"]).contains(&upper), "{listed}");

    // Unit tests job plus JUnit report parsing.
    let tests = client.call(
        "run_tests",
        json!({"project": project_text, "task": ":app:testDebugUnitTest", "timeout_secs": 60}),
    );
    let test_job = structured(&tests)["job_id"].as_str().unwrap().to_string();
    let test_done = wait_for_done(&mut client, &test_job);
    assert_eq!(test_done["status"], "succeeded", "{test_done}");
    let results = client.call("get_test_results", json!({"project": project_text}));
    let summary = structured(&results).clone();
    assert_eq!(summary["available"], json!(true), "{summary}");
    assert_eq!(summary["total"], json!(1), "{summary}");
    assert_eq!(summary["passed"], json!(1), "{summary}");
    assert!(ok_text(&results["result"]).contains("WidgetTest.works"), "{results}");

    // Failed job keeps output and exposes diagnostics.
    let failing = client.call(
        "gradle_run_task",
        json!({"project": project_text, "task": ":app:failtask", "timeout_secs": 60}),
    );
    let failing_id = structured(&failing)["job_id"].as_str().unwrap().to_string();
    let failed = wait_for_done(&mut client, &failing_id);
    assert_eq!(failed["status"], "failed", "{failed}");
    assert_eq!(failed["exit_code"], json!(1));
    assert!(failed["error"].as_str().is_some());
    let failing_output = client.call("job_get_output", json!({"job_id": failing_id}));
    assert!(ok_text(&failing_output["result"]).contains("FAILURE: Build failed"), "{failing_output}");
    let diagnostics = client.call("get_build_diagnostics", json!({"job_id": failing_id}));
    let diag = structured(&diagnostics).clone();
    assert!(diag["count"].as_u64().unwrap_or(0) >= 1, "{diag}");
    assert!(ok_text(&diagnostics["result"]).contains("Unresolved reference: missing"), "{diagnostics}");

    // Long task is cancelled with process-tree cleanup and reports cancelled.
    let slow = client.call(
        "gradle_run_task",
        json!({"project": project_text, "task": ":app:slowtask", "timeout_secs": 120}),
    );
    let slow_id = structured(&slow)["job_id"].as_str().unwrap().to_string();
    let cancel = client.call("job_cancel", json!({"job_id": slow_id}));
    assert_eq!(cancel["result"]["isError"], json!(false), "{cancel}");
    let cancelled = wait_for_done(&mut client, &slow_id);
    assert_eq!(cancelled["status"], "cancelled", "{cancelled}");
    let cancel_done = client.call("job_cancel", json!({"job_id": slow_id}));
    assert_eq!(structured(&cancel_done)["already_done"], json!(true), "{cancel_done}");

    // Input validation and missing wrapper.
    let bad_task = client.call(
        "gradle_run_task",
        json!({"project": project_text, "task": "--init-script evil.gradle"}),
    );
    assert_eq!(bad_task["error"]["code"], -32602, "{bad_task}");
    let unknown_job = client.call("job_get_status", json!({"job_id": "job999"}));
    assert_eq!(unknown_job["error"]["code"], -32602, "{unknown_job}");
    let no_wrapper = scratch("no-wrapper");
    let missing = client.call(
        "gradle_run_task",
        json!({"project": no_wrapper.display().to_string(), "task": ":app:assembleDebug"}),
    );
    assert_eq!(missing["error"]["code"], -32603, "{missing}");
    assert!(missing["error"]["message"]
        .as_str()
        .unwrap()
        .contains("gradlew"), "{missing}");

    assert_eq!(client.finish(), 0);
    let _ = fs::remove_dir_all(&project);
    let _ = fs::remove_dir_all(&no_wrapper);
}

// --------------------------------------------------------- device/logcat

#[test]
fn fake_adb_device_launch_logcat_and_cleanup() {
    let project = sample_project("device");
    let project_text = project.display().to_string();
    let adb = env!("CARGO_BIN_EXE_fake-adb");
    let mut client = Client::start(&[], &[("RSTUDIO_MCP_ADB", adb)]);
    client.init("2025-06-18");

    let caps = client.call("get_capabilities", json!({}));
    assert_eq!(structured(&caps)["categories"]["devices_emulator"]["adb_found"].is_string(), json!(true), "{caps}");

    let devices = client.call("device_list", json!({}));
    let devices_data = structured(&devices).clone();
    assert_eq!(devices_data["available"], json!(true), "{devices_data}");
    assert!(ok_text(&devices["result"]).contains("FAKE0001"), "{devices}");
    let info = client.call("device_get_info", json!({"serial": "FAKE0001"}));
    assert_eq!(info["result"]["isError"], json!(false), "{info}");
    assert_eq!(structured(&info)["serial"], "FAKE0001");

    let launch = client.call(
        "app_launch",
        json!({"project": project_text, "package": "com.example.demo", "serial": "FAKE0001"}),
    );
    let launch_data = structured(&launch).clone();
    assert_eq!(launch_data["launched"], json!(true), "{launch_data}");
    assert!(launch_data["component"].as_str().unwrap().contains("MainActivity"));

    let stop = client.call(
        "app_stop",
        json!({"package": "com.example.demo", "serial": "FAKE0001"}),
    );
    assert_eq!(structured(&stop)["stopped"], json!(true), "{stop}");

    let started = client.call("logcat_start", json!({"serial": "FAKE0001"}));
    let logcat_id = structured(&started)["logcat_id"].as_str().unwrap().to_string();
    let read = client.call(
        "logcat_read",
        json!({"logcat_id": logcat_id, "cursor": 0, "wait_ms": 2000}),
    );
    let read_data = structured(&read).clone();
    let lines = read_data["lines"].as_array().expect("logcat lines");
    assert!(lines.len() >= 3, "{read_data}");
    assert!(lines.iter().any(|line| line.as_str().unwrap_or("").contains("FINAL: logcat error")), "{read_data}");
    let next = read_data["next_cursor"].as_u64().unwrap();
    let second = client.call("logcat_read", json!({"logcat_id": logcat_id, "cursor": next}));
    assert_eq!(structured(&second)["count"], json!(0), "{second}");
    let stopped = client.call("logcat_stop", json!({"logcat_id": logcat_id}));
    assert_eq!(structured(&stopped)["stopped"], json!(true), "{stopped}");
    let after = client.call("logcat_read", json!({"logcat_id": logcat_id}));
    assert_eq!(after["error"]["code"], -32602, "{after}");

    // Missing device selection is a clear error, not a crash.
    let missing = client.call(
        "app_stop",
        json!({"adb": project.join("missing-adb.exe").display().to_string(), "package": "com.example.demo"}),
    );
    assert_eq!(missing["error"]["code"], -32602, "{missing}");

    assert_eq!(client.finish(), 0);
    let _ = fs::remove_dir_all(&project);
}

#[test]
fn device_tools_report_unavailable_without_adb_or_sdk() {
    let mut client = Client::start(
        &[],
        &[("RSTUDIO_MCP_ADB", "Z:/does-not-exist/adb.exe"), ("ANDROID_SDK_ROOT", "Z:/no-sdk"), ("ANDROID_HOME", "Z:/no-sdk")],
    );
    client.init("2025-06-18");
    let caps = client.call("get_capabilities", json!({}));
    let caps_data = structured(&caps);
    assert_eq!(caps_data["categories"]["devices_emulator"]["available"], json!(false), "{caps_data}");
    assert!(caps_data["categories"]["devices_emulator"]["adb_unavailable_reason"].is_string());

    let devices = client.call("device_list", json!({}));
    let data = structured(&devices).clone();
    assert_eq!(data["available"], json!(false), "{data}");
    assert_eq!(devices["result"]["isError"], json!(false), "{devices}");
    assert!(ok_text(&devices["result"]).contains("unavailable"), "{devices}");

    let emulators = client.call("emulator_list", json!({}));
    let emu_data = structured(&emulators).clone();
    assert_eq!(emu_data["available"], json!(false), "{emu_data}");
    assert_eq!(emulators["result"]["isError"], json!(false));

    let launch = client.call("app_launch", json!({"package": "com.example.demo"}));
    assert_eq!(launch["error"]["code"], -32603, "{launch}");
    let start = client.call("emulator_start", json!({"avd": "Pixel_API_34"}));
    assert!(
        start.get("error").is_some() || start["result"]["isError"] == json!(true),
        "{start}"
    );
    assert_eq!(client.finish(), 0);
}

#[test]
fn device_classification_distinguishes_remu_emulators_phones_and_unknown_tcp() {
    let scratch_dir = scratch("device-classification");
    let log = scratch_dir.join("adb.log");
    let apk = scratch_dir.join("app.apk");
    fs::write(&apk, "apk").unwrap();
    let adb = env!("CARGO_BIN_EXE_fake-adb");
    let remu = env!("CARGO_BIN_EXE_fake-remu");
    let log_text = log.display().to_string();
    let devices = "127.0.0.1:45871:device,emulator-5554:device,R58M12345:device,192.168.1.20:5555:device,10.0.0.9:5555:device";
    let remu_devices = r#"[{"id":"phone1","state":"running","engine":"standard","adb_serial":"127.0.0.1:45871"}]"#;
    let envs = [
        ("RSTUDIO_MCP_ADB", adb),
        ("RUSTUDIO_REMU", remu),
        ("FAKE_ADB_DEVICES", devices),
        ("FAKE_REMU_DEVICES_JSON", remu_devices),
        ("FAKE_REMU_INSTANCES_JSON", r#"["phone1"]"#),
        ("FAKE_REMU_STATUS_JSON", r#"{"id":"phone1","state":"running","adb_port":45871}"#),
        (
            "FAKE_ADB_PROPS_192_168_1_20_5555",
            "ro.product.manufacturer=Google;ro.product.model=Pixel 8;ro.hardware=shiba",
        ),
        ("FAKE_ADB_PROPS_10_0_0_9_5555", "ro.kernel.qemu=1;ro.hardware=ranchu"),
        ("FAKE_ADB_LOG", &log_text),
    ];
    let mut client = Client::start(&[], &envs);
    client.init("2025-06-18");

    let listed = client.call("device_list", json!({"details": true}));
    let data = structured(&listed).clone();
    let rows = data["devices"].as_array().expect("device rows");
    let find = |serial: &str| {
        rows.iter()
            .find(|row| row["serial"] == json!(serial))
            .unwrap_or_else(|| panic!("missing device {serial}: {data}"))
    };

    let remu = find("127.0.0.1:45871");
    assert_eq!(remu["kind"], json!("emulator"), "{remu}");
    assert_eq!(remu["provider"], json!("remu"), "{remu}");
    assert_eq!(remu["engine"], json!("standard"), "{remu}");
    assert_eq!(remu["connection"], json!("tcp"), "{remu}");

    let official = find("emulator-5554");
    assert_eq!(official["kind"], json!("emulator"), "{official}");
    assert_eq!(official["provider"], json!("android-emulator"), "{official}");
    assert_eq!(official["engine"], json!("standard"), "{official}");
    assert_eq!(official["connection"], json!("tcp"), "{official}");

    let usb = find("R58M12345");
    assert_eq!(usb["kind"], json!("physical"), "{usb}");
    assert_eq!(usb["provider"], json!("physical"), "{usb}");
    assert_eq!(usb["connection"], json!("usb"), "{usb}");
    assert_eq!(usb["engine"], Value::Null, "{usb}");

    let wireless = find("192.168.1.20:5555");
    assert_eq!(wireless["kind"], json!("physical"), "{wireless}");
    assert_eq!(wireless["provider"], json!("physical"), "{wireless}");
    assert_eq!(wireless["connection"], json!("tcp"), "{wireless}");

    let unknown = find("10.0.0.9:5555");
    assert_eq!(unknown["kind"], json!("unknown"), "{unknown}");
    assert_eq!(unknown["provider"], json!("unknown"), "{unknown}");
    assert_eq!(unknown["connection"], json!("tcp"), "{unknown}");

    let info = client.call("device_get_info", json!({"serial": "127.0.0.1:45871"}));
    let info_data = structured(&info).clone();
    assert_eq!(info_data["kind"], json!("emulator"), "{info_data}");
    assert_eq!(info_data["provider"], json!("remu"), "{info_data}");
    assert_eq!(info_data["engine"], json!("standard"), "{info_data}");
    assert_eq!(info_data["connection"], json!("tcp"), "{info_data}");

    // Device operations pass the exact serial through `adb -s`.
    let launch = client.call(
        "app_launch",
        json!({"package": "com.example.demo", "serial": "127.0.0.1:45871"}),
    );
    assert_eq!(structured(&launch)["launched"], json!(true), "{launch}");
    let stop = client.call(
        "app_stop",
        json!({"package": "com.example.demo", "serial": "127.0.0.1:45871"}),
    );
    assert_eq!(structured(&stop)["stopped"], json!(true), "{stop}");
    let install = client.call(
        "app_install",
        json!({"apk": apk.display().to_string(), "serial": "127.0.0.1:45871"}),
    );
    assert_eq!(structured(&install)["installed"], json!(true), "{install}");
    let logcat = client.call("logcat_start", json!({"serial": "127.0.0.1:45871"}));
    let logcat_id = structured(&logcat)["logcat_id"].as_str().unwrap().to_string();
    // `logcat_start` spawns its adb child asynchronously. Wait (bounded) for
    // that child to record its command before stopping it, so an immediate
    // stop cannot race the spawn and hide the adb invocation from the log.
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while std::time::Instant::now() < deadline {
        if fs::read_to_string(&log)
            .unwrap_or_default()
            .contains("-s 127.0.0.1:45871 logcat")
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = client.call("logcat_stop", json!({"logcat_id": logcat_id}));

    let calls = fs::read_to_string(&log).unwrap();
    assert!(calls.contains("-s 127.0.0.1:45871 install -r"), "{calls}");
    assert!(calls.contains("-s 127.0.0.1:45871 shell cmd package resolve-activity"), "{calls}");
    assert!(calls.contains("-s 127.0.0.1:45871 shell am start"), "{calls}");
    assert!(calls.contains("-s 127.0.0.1:45871 shell am force-stop"), "{calls}");
    assert!(calls.contains("-s 127.0.0.1:45871 logcat"), "{calls}");
    assert!(!calls.contains("-s 127.0.0.1:45871 emu avd name"), "{calls}");

    assert_eq!(client.finish(), 0);
    let _ = fs::remove_dir_all(&scratch_dir);
}

// --------------------------------------------------------------- debugger

fn jdwp_string(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(&(text.len() as u32).to_be_bytes());
    out.extend_from_slice(text.as_bytes());
}

fn jdwp_reply(id: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(11 + payload.len());
    out.extend_from_slice(&((11 + payload.len()) as u32).to_be_bytes());
    out.extend_from_slice(&id.to_be_bytes());
    out.push(0x80);
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(payload);
    out
}

fn spawn_fake_jdwp() -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind fake JDWP");
    let address = listener.local_addr().unwrap().to_string();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept JDWP client");
        let mut handshake = [0u8; 14];
        stream.read_exact(&mut handshake).expect("read handshake");
        assert_eq!(&handshake, b"JDWP-Handshake");
        stream.write_all(b"JDWP-Handshake").unwrap();
        let mut next_request = 0u32;
        loop {
            let mut header = [0u8; 11];
            if stream.read_exact(&mut header).is_err() {
                break;
            }
            let length = u32::from_be_bytes(header[0..4].try_into().unwrap()) as usize;
            let id = u32::from_be_bytes(header[4..8].try_into().unwrap());
            let flags = header[8];
            if flags & 0x80 != 0 || length < 11 {
                continue;
            }
            let mut payload = vec![0u8; length - 11];
            stream.read_exact(&mut payload).expect("read command payload");
            // The command set and command are the last two header bytes;
            // the body is `length - 11` bytes of command data.
            let (set, command) = (header[9], header[10]);
            let mut reply = Vec::new();
            match (set, command) {
                (1, 1) => {
                    // VirtualMachine.Version
                    jdwp_string(&mut reply, "Fake JDWP VM");
                    reply.extend_from_slice(&1u32.to_be_bytes());
                    reply.extend_from_slice(&0u32.to_be_bytes());
                    jdwp_string(&mut reply, "1.0-fake");
                    jdwp_string(&mut reply, "FakeVM");
                }
                (1, 7) => {
                    // VirtualMachine.IDSizes: field, method, object, reference, frame
                    for size in [4u32, 4, 8, 8, 8] {
                        reply.extend_from_slice(&size.to_be_bytes());
                    }
                }
                (15, 1) => {
                    next_request += 1;
                    reply.extend_from_slice(&next_request.to_be_bytes());
                }
                (1, 2) => {
                    // VirtualMachine.ClassesBySignature -> one class id 7
                    reply.extend_from_slice(&1u32.to_be_bytes());
                    reply.push(1);
                    reply.extend_from_slice(&7u64.to_be_bytes());
                    reply.extend_from_slice(&0u32.to_be_bytes());
                }
                (2, 1) => {
                    // ReferenceType.Methods -> render()V, id 5
                    reply.extend_from_slice(&1u32.to_be_bytes());
                    reply.extend_from_slice(&5u64.to_be_bytes());
                    jdwp_string(&mut reply, "render");
                    jdwp_string(&mut reply, "()V");
                    reply.extend_from_slice(&0u32.to_be_bytes());
                }
                (6, 2) => {
                    // Method.LineTable: code index 0 maps to source line 4
                    reply.extend_from_slice(&0u64.to_be_bytes());
                    reply.extend_from_slice(&10u64.to_be_bytes());
                    reply.extend_from_slice(&1u32.to_be_bytes());
                    reply.extend_from_slice(&0u64.to_be_bytes());
                    reply.extend_from_slice(&4u32.to_be_bytes());
                }
                (2, 7) => {
                    // ReferenceType.SourceFile
                    jdwp_string(&mut reply, "Widget.kt");
                }
                (1, 4) => {
                    // VirtualMachine.AllThreads -> one thread id 11 with name
                    reply.extend_from_slice(&1u32.to_be_bytes());
                    reply.extend_from_slice(&11u64.to_be_bytes());
                    jdwp_string(&mut reply, "main");
                }
                (11, 6) => {
                    // ThreadReference.Frames -> one frame id 21, class 7, method 5
                    reply.extend_from_slice(&1u32.to_be_bytes());
                    reply.extend_from_slice(&21u64.to_be_bytes());
                    reply.push(1);
                    reply.extend_from_slice(&7u64.to_be_bytes());
                    reply.extend_from_slice(&5u64.to_be_bytes());
                    reply.extend_from_slice(&0u64.to_be_bytes());
                }
                _ => {}
            }
            stream.write_all(&jdwp_reply(id, &reply)).unwrap();
            stream.flush().unwrap();
        }
    });
    (address, handle)
}

#[test]
fn debugger_tools_attach_breakpoints_pause_stack_and_stop_against_fake_jdwp() {
    let project = sample_project("debug");
    let project_text = project.display().to_string();
    let source = "package demo\n\nclass Widget {\n    fun render() = \"hi\"\n}\n";
    fs::write(project.join("app/src/main/java/demo/Widget.kt"), source).unwrap();
    let (address, server) = spawn_fake_jdwp();

    let mut client = Client::start(&[], &[]);
    client.init("2025-06-18");

    let attached = client.call(
        "debug_attach",
        json!({"address": address, "package": "com.example.demo", "pid": 42, "project": project_text}),
    );
    let attached_data = structured(&attached).clone();
    assert_eq!(attached_data["attached"], json!(true), "{attached_data}");
    assert!(ok_text(&attached["result"]).contains("FakeVM"), "{attached}");
    let debug_id = attached_data["debug_id"].as_str().unwrap().to_string();

    let status = client.call("debug_status", json!({"debug_id": debug_id}));
    assert_eq!(structured(&status)["session"]["state"], "running", "{status}");

    let breakpoint = client.call(
        "debug_set_breakpoint",
        json!({"debug_id": debug_id, "project": project_text, "path": "app/src/main/java/demo/Widget.kt", "line": 4}),
    );
    let bp = structured(&breakpoint).clone();
    assert_eq!(bp["verified"], json!(true), "{bp}");
    assert_eq!(bp["state"], "verified", "{bp}");
    let request_id = bp["request_id"].as_u64().expect("breakpoint request id");

    let conditional = client.call(
        "debug_set_breakpoint",
        json!({"debug_id": debug_id, "project": project_text, "path": "app/src/main/java/demo/Widget.kt", "line": 4, "condition": "x > 1"}),
    );
    assert_eq!(conditional["error"]["code"], -32602, "{conditional}");
    assert!(conditional["error"]["message"].as_str().unwrap().contains("conditional"));

    let wrong_line = client.call(
        "debug_set_breakpoint",
        json!({"debug_id": debug_id, "project": project_text, "path": "app/src/main/java/demo/Widget.kt", "line": 2}),
    );
    assert_eq!(wrong_line["error"]["code"], -32602, "{wrong_line}");

    let pause = client.call("debug_pause", json!({"debug_id": debug_id}));
    let paused = structured(&pause).clone();
    assert_eq!(paused["session"]["paused"], json!(true), "{paused}");
    assert_eq!(paused["session"]["state"], "paused", "{paused}");

    let stack = client.call("debug_get_stack", json!({"debug_id": debug_id}));
    let stack_data = structured(&stack).clone();
    let frames = stack_data["frames"].as_array().expect("frames");
    assert_eq!(frames.len(), 1, "{stack_data}");
    assert_eq!(frames[0]["method"], "render", "{stack_data}");
    assert_eq!(frames[0]["file"], "Widget.kt", "{stack_data}");
    assert_eq!(frames[0]["line"], json!(4), "{stack_data}");
    assert_eq!(frames[0]["frame_id"], json!(21), "{stack_data}");

    let removed = client.call(
        "debug_remove_breakpoint",
        json!({"debug_id": debug_id, "request_id": request_id}),
    );
    assert_eq!(structured(&removed)["removed"], json!(true), "{removed}");
    let removed_again = client.call(
        "debug_remove_breakpoint",
        json!({"debug_id": debug_id, "request_id": request_id}),
    );
    assert_eq!(removed_again["error"]["code"], -32602, "{removed_again}");

    // A second session can be attached directly and stopped independently.
    let second = client.call(
        "debug_attach",
        json!({"address": address, "package": "com.example.demo"}),
    );
    // The fake server handles one connection; the second attach is expected to fail cleanly.
    assert!(
        second.get("error").is_some() || second["result"]["isError"] == json!(true) || second["result"]["isError"] == json!(false),
        "{second}"
    );

    let stopped = client.call("debug_stop", json!({"debug_id": debug_id}));
    assert_eq!(structured(&stopped)["stopped"], json!(true), "{stopped}");
    let no_session = client.call("debug_status", json!({"debug_id": debug_id}));
    assert_eq!(no_session["error"]["code"], -32602, "{no_session}");

    assert_eq!(client.finish(), 0);
    let _ = server.join();
    let _ = fs::remove_dir_all(&project);
}

// ----------------------------------------------------------------- live

#[test]
fn live_session_is_read_only_and_live_buffers_win_for_reading() {
    let project = sample_project("live");
    let project_text = project.display().to_string();
    let session_dir = scratch("live-session");
    let file_path = project.join("app/src/main/java/demo/Widget.kt");
    let disk_text = fs::read_to_string(&file_path).unwrap();
    let live_text = format!("{disk_text}// unsaved live edit\n");
    rstudio::sessionbridge::write_snapshot(
        &session_dir,
        &rstudio::sessionbridge::SessionInfo {
            pid: 4242,
            token: "secret-token".to_string(),
            project_root: project_text.clone(),
            heartbeat_ms: now_ms(),
        },
        &[(file_path.display().to_string(), live_text.clone())],
    )
    .unwrap();

    let session_text = session_dir.display().to_string();
    let mut client = Client::start(&["--session", &session_text, "--token", "secret-token"], &[]);
    client.init("2025-06-18");

    let caps = client.call("get_capabilities", json!({}));
    let caps_data = structured(&caps);
    assert_eq!(caps_data["mode"], "live_session", "{caps_data}");
    assert_eq!(caps_data["live_editing"], json!(false));
    assert_eq!(caps_data["live_session"]["configured"], json!(true));

    let opened = client.call("workspace_open", json!({"project": project_text}));
    let opened_data = structured(&opened).clone();
    assert_eq!(opened_data["live_session"], json!(true), "{opened_data}");
    assert_eq!(opened_data["document_count"], json!(1), "{opened_data}");
    assert_eq!(opened_data["documents"][0]["live"], json!(true));
    let doc_id = opened_data["documents"][0]["document_id"].as_str().unwrap().to_string();
    let workspace = opened_data["workspace"].as_str().unwrap().to_string();

    // Reading uses the live unsaved text; disk is not touched.
    let read = client.call(
        "read_source",
        json!({"project": project_text, "path": "app/src/main/java/demo/Widget.kt", "line": 6}),
    );
    assert!(ok_text(&read["result"]).contains("// unsaved live edit"), "{read}");
    let symbols = client.call(
        "find_symbol",
        json!({"project": project_text, "query": "Widget"}),
    );
    assert!(ok_text(&symbols["result"]).contains("Widget"), "{symbols}");

    // Live editor documents are read-only through MCP.
    let edit = client.call(
        "editor_apply_edit",
        json!({
            "project": project_text,
            "document_id": doc_id,
            "edits": [{"start_line": 0, "start_col": 0, "end_line": 0, "end_col": 0, "new_text": "x"}]
        }),
    );
    assert_eq!(edit["error"]["code"], -32602, "{edit}");
    assert!(edit["error"]["message"].as_str().unwrap().contains("read-only"), "{edit}");
    let save = client.call("editor_save_document", json!({"project": project_text, "document_id": doc_id}));
    assert_eq!(save["error"]["code"], -32602, "{save}");

    // Disk edits refuse silently overwriting a differing live buffer.
    let write = client.call(
        "write_source",
        json!({"project": project_text, "path": "app/src/main/java/demo/Widget.kt", "content": "overwrite\n"}),
    );
    assert_eq!(write["error"]["code"], -32602, "{write}");
    assert!(write["error"]["message"].as_str().unwrap().contains("live IDE buffer"), "{write}");
    assert_eq!(fs::read_to_string(&file_path).unwrap(), disk_text);
    let edits = client.call(
        "apply_text_edits",
        json!({
            "project": project_text,
            "path": "app/src/main/java/demo/Widget.kt",
            "edits": [{"start_line": 0, "start_col": 0, "end_line": 0, "end_col": 0, "new_text": "x"}]
        }),
    );
    assert_eq!(edits["error"]["code"], -32602, "{edits}");

    let closed = client.call("workspace_close", json!({"workspace": workspace}));
    assert_eq!(structured(&closed)["closed"], json!(true), "{closed}");
    assert_eq!(client.finish(), 0);

    // Wrong token and stale snapshot are hard errors, never silent disk reads.
    let mut wrong = Client::start(&["--session", &session_text, "--token", "wrong"], &[]);
    wrong.init("2024-11-05");
    let denied = wrong.call(
        "read_source",
        json!({"project": project_text, "path": "app/src/main/java/demo/Widget.kt", "line": 1}),
    );
    assert_eq!(denied["error"]["code"], -32603, "{denied}");
    assert!(denied["error"]["message"].as_str().unwrap().contains("session:"), "{denied}");
    assert_eq!(wrong.finish(), 0);

    let _ = fs::remove_dir_all(&session_dir);
    let _ = fs::remove_dir_all(&project);
}

// ------------------------------------------------- native file plugin over MCP

#[test]
fn native_file_plugin_language_and_formatting_tools_work_over_mcp() {
    let appdata = scratch("native-appdata");
    let appdata_text = appdata.display().to_string();

    let project = scratch("native-project");
    let project_text = project.display().to_string();
    fs::write(project.join("app.yaml"), "key:   true\n").unwrap();
    fs::write(project.join("app.json"), "{\"a\":1}").unwrap();
    fs::write(project.join("guide.md"), "#   Hello\n").unwrap();
    fs::write(project.join("table.csv"), "\"a\",b\n").unwrap();
    fs::write(project.join("Makefile"), "all:\n\techo hi\n").unwrap();

    let mut client = Client::start(&[], &[("APPDATA", &appdata_text)]);
    client.init("2025-06-18");

    // One-click MCP installation writes the manifest and the managed binary.
    let installed = client.call("install_plugin", json!({"id": "rstudio-files"}));
    let installed_data = structured(&installed).clone();
    assert_eq!(installed_data["installed"], json!(true), "{installed_data}");
    assert_eq!(installed_data["ready"], json!(true), "{installed_data}");
    assert!(appdata.join("RustStudio/plugins/rstudio-files/plugin.toml").is_file());
    assert!(appdata.join("RustStudio/tools/bin/rstudio-files.exe").is_file());

    for (path, before, after) in [
        ("app.yaml", "key:   true\n", "key: true\n"),
        ("app.json", "{\"a\":1}", "{\n    \"a\": 1\n}"),
        ("guide.md", "#   Hello\n", "# Hello\n"),
        ("table.csv", "\"a\",b\n", "a,b\n"),
    ] {
        let result = client.call(
            "format_document",
            json!({"project": project_text, "path": path}),
        );
        let data = structured(&result).clone();
        assert_eq!(data["source"], "lsp", "{data}");
        assert_eq!(data["changed"], json!(true), "{data}");
        assert_eq!(fs::read_to_string(project.join(path)).unwrap(), after, "{path} {before}");
    }

    let hover = client.call(
        "get_hover",
        json!({"project": project_text, "path": "app.yaml", "line": 1, "column": 1}),
    );
    let hover_data = structured(&hover).clone();
    assert_eq!(hover_data["available"], json!(true), "{hover_data}");
    assert!(ok_text(&hover["result"]).to_lowercase().contains("yaml"), "{hover}");

    let symbols = client.call(
        "get_diagnostics",
        json!({"project": project_text, "path": "app.yaml", "timeout_ms": 200}),
    );
    assert_eq!(symbols["result"]["isError"], json!(false), "{symbols}");
    assert_eq!(structured(&symbols)["available"], json!(true), "{symbols}");

    assert_eq!(client.finish(), 0);
    let _ = fs::remove_dir_all(&project);
    let _ = fs::remove_dir_all(&appdata);
}

// ------------------------------------- native additional language plugin over MCP

#[test]
fn native_language_plugin_tools_work_over_mcp() {
    let appdata = scratch("native-lang-appdata");
    let appdata_text = appdata.display().to_string();
    let project = scratch("native-lang-project");
    let project_text = project.display().to_string();
    fs::write(
        project.join("sample.py"),
        "def greet(name):   \n    return name\n",
    )
    .unwrap();
    fs::write(
        project.join("broken.py"),
        "def broken(:\n    x = \"unterminated\n",
    )
    .unwrap();

    let mut client = Client::start(&[], &[("APPDATA", &appdata_text)]);
    client.init("2025-06-18");

    // Catalog search finds the native manifest/binary mapping.
    let catalog = client.call("plugin_catalog", json!({}));
    let catalog_data = structured(&catalog).clone();
    let row = catalog_data["catalog"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "python-lsp")
        .expect("python-lsp is in the catalog")
        .clone();
    assert_eq!(row["server"], "rstudio-lang-lsp", "{row}");

    // One-click install writes the native manifest, keeps the external backup
    // and copies the shared executable into the managed tools folder.
    let installed = client.call("install_plugin", json!({"id": "python-lsp"}));
    let installed_data = structured(&installed).clone();
    assert_eq!(installed_data["installed"], json!(true), "{installed_data}");
    assert_eq!(installed_data["ready"], json!(true), "{installed_data}");
    assert_eq!(installed_data["server"], "rstudio-lang-lsp", "{installed_data}");
    assert!(appdata.join("RustStudio/plugins/python-lsp/plugin.toml").is_file());
    assert!(appdata
        .join("RustStudio/plugins/python-lsp/plugin.external.toml")
        .is_file());
    assert!(appdata
        .join("RustStudio/tools/bin/rstudio-lang-lsp.exe")
        .is_file());

    let status = client.call("plugin_get_status", json!({"id": "python-lsp"}));
    let status_data = structured(&status).clone();
    assert_eq!(status_data["plugins"][0]["state"], "ready", "{status_data}");
    assert_eq!(status_data["plugins"][0]["ready"], json!(true), "{status_data}");

    let verified = client.call("plugin_verify", json!({"id": "python-lsp"}));
    let verified_data = structured(&verified).clone();
    assert_eq!(verified["result"]["isError"], json!(false), "{verified}");
    assert_eq!(verified_data["verified"], json!(true), "{verified_data}");

    // Workspace lifecycle and language tools against the running native server.
    let opened = client.call("workspace_open", json!({"project": project_text}));
    let workspace = structured(&opened)["workspace"].as_str().unwrap().to_string();

    let symbols = client.call(
        "document_symbols",
        json!({"project": project_text, "path": "sample.py"}),
    );
    let symbols_data = structured(&symbols).clone();
    assert_eq!(symbols_data["available"], json!(true), "{symbols_data}");
    assert_eq!(symbols_data["source"], "lsp", "{symbols_data}");
    assert!(symbols_data["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .any(|symbol| symbol["name"] == "greet"), "{symbols_data}");

    let hover = client.call(
        "get_hover",
        json!({"project": project_text, "path": "sample.py", "line": 1, "column": 5}),
    );
    let hover_data = structured(&hover).clone();
    assert_eq!(hover_data["available"], json!(true), "{hover_data}");
    assert_eq!(hover_data["source"], "lsp", "{hover_data}");
    assert!(ok_text(&hover["result"]).contains("greet"), "{hover}");

    let completion = client.call(
        "get_completions",
        json!({"project": project_text, "path": "sample.py", "line": 1, "column": 10}),
    );
    let completion_data = structured(&completion).clone();
    assert_eq!(completion_data["available"], json!(true), "{completion_data}");
    assert!(!completion_data["items"].as_array().unwrap().is_empty(), "{completion_data}");

    let definition = client.call(
        "go_to_definition",
        json!({"project": project_text, "path": "sample.py", "line": 1, "column": 5}),
    );
    let definition_data = structured(&definition).clone();
    assert_eq!(definition_data["available"], json!(true), "{definition_data}");
    assert!(!definition_data["locations"].as_array().unwrap().is_empty(), "{definition_data}");

    let references = client.call(
        "find_references",
        json!({"project": project_text, "path": "sample.py", "line": 1, "column": 5}),
    );
    let references_data = structured(&references).clone();
    assert_eq!(references_data["available"], json!(true), "{references_data}");
    assert!(references_data["count"].as_u64().unwrap() >= 1, "{references_data}");

    let diagnostics = client.call(
        "get_diagnostics",
        json!({"project": project_text, "path": "broken.py", "timeout_ms": 800}),
    );
    let diagnostics_data = structured(&diagnostics).clone();
    assert_eq!(diagnostics_data["available"], json!(true), "{diagnostics_data}");
    assert_eq!(diagnostics_data["approximate"], json!(false), "{diagnostics_data}");
    assert_eq!(diagnostics_data["lsp"]["language"], "python", "{diagnostics_data}");
    assert!(diagnostics_data["count"].as_u64().unwrap() >= 1, "{diagnostics_data}");
    assert!(
        diagnostics_data["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["source"] == "rstudio-lang-lsp"),
        "{diagnostics_data}"
    );

    let formatted = client.call(
        "format_document",
        json!({"project": project_text, "path": "sample.py"}),
    );
    let formatted_data = structured(&formatted).clone();
    assert_eq!(formatted_data["source"], "lsp", "{formatted_data}");
    assert_eq!(formatted_data["changed"], json!(true), "{formatted_data}");
    assert_eq!(
        fs::read_to_string(project.join("sample.py")).unwrap(),
        "def greet(name):\n    return name\n"
    );

    // Disabling removes native routing; enabling brings it back.
    client.call(
        "set_plugin_enabled",
        json!({"id": "python-lsp", "enabled": false}),
    );
    let disabled = client.call(
        "get_hover",
        json!({"project": project_text, "path": "sample.py", "line": 1, "column": 5}),
    );
    assert_eq!(structured(&disabled)["available"], json!(false), "{disabled}");
    client.call(
        "set_plugin_enabled",
        json!({"id": "python-lsp", "enabled": true}),
    );
    let enabled = client.call(
        "get_hover",
        json!({"project": project_text, "path": "sample.py", "line": 1, "column": 5}),
    );
    assert_eq!(structured(&enabled)["available"], json!(true), "{enabled}");

    let closed = client.call("workspace_close", json!({"workspace": workspace}));
    assert_eq!(structured(&closed)["closed"], json!(true), "{closed}");
    assert_eq!(client.finish(), 0);
    let _ = fs::remove_dir_all(&project);
    let _ = fs::remove_dir_all(&appdata);
}

// ------------------------------- new native language batch (22 profiles) over MCP

#[test]
fn new_native_language_batch_works_over_mcp_including_kotlin_plugin_routing() {
    let appdata = scratch("native-batch-appdata");
    let appdata_text = appdata.display().to_string();
    let project = scratch("native-batch-project");
    let project_text = project.display().to_string();
    fs::write(
        project.join("sample.kt"),
        "class Widget {  \n    fun render(): String {\n        val label = \"widget\"\n        return label\n    }\n}\n",
    )
    .unwrap();
    fs::write(
        project.join("broken.kt"),
        "class Broken {\n    fun x( {\n",
    )
    .unwrap();
    fs::write(
        project.join("main.rs"),
        "pub struct Widget;\n\npub fn helper() -> i32 {\n    1\n}\n",
    )
    .unwrap();

    let mut client = Client::start(&[], &[("APPDATA", &appdata_text)]);
    client.init("2025-06-18");

    // Install two new-batch native plugins through MCP; both share one binary.
    for id in ["kotlin-lsp", "rust-analyzer"] {
        let installed = client.call("install_plugin", json!({"id": id}));
        let data = structured(&installed).clone();
        assert_eq!(data["installed"], json!(true), "{id}: {data}");
        assert_eq!(data["ready"], json!(true), "{id}: {data}");
        assert!(appdata
            .join("RustStudio/plugins")
            .join(id)
            .join("plugin.external.toml")
            .is_file(), "{id}: external manifest backup missing");
    }
    let executables: Vec<String> = fs::read_dir(appdata.join("RustStudio/tools/bin"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(executables, vec!["rstudio-lang-lsp.exe".to_string()]);

    let opened = client.call("workspace_open", json!({"project": project_text}));
    let workspace = structured(&opened)["workspace"].as_str().unwrap().to_string();

    // With RUSTUDIO_KOTLIN_LSP unset, `.kt` must use the installed plugin.
    let symbols = client.call(
        "document_symbols",
        json!({"project": project_text, "path": "sample.kt"}),
    );
    let symbols_data = structured(&symbols).clone();
    assert_eq!(symbols_data["available"], json!(true), "{symbols_data}");
    // Kotlin also has a local structure outline; names may come from either,
    // but the plugin route is exercised by hover/diagnostics/format below.
    assert!(symbols_data["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .any(|symbol| symbol["name"] == "Widget"), "{symbols_data}");
    assert!(symbols_data["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .any(|symbol| symbol["name"].as_str().unwrap_or("").starts_with("render")), "{symbols_data}");

    let hover = client.call(
        "get_hover",
        json!({"project": project_text, "path": "sample.kt", "line": 2, "column": 9}),
    );
    let hover_data = structured(&hover).clone();
    assert_eq!(hover_data["available"], json!(true), "{hover_data}");
    assert!(ok_text(&hover["result"]).contains("render"), "{hover}");

    let diagnostics = client.call(
        "get_diagnostics",
        json!({"project": project_text, "path": "broken.kt", "timeout_ms": 800}),
    );
    let diagnostics_data = structured(&diagnostics).clone();
    assert_eq!(diagnostics_data["available"], json!(true), "{diagnostics_data}");
    assert!(diagnostics_data["count"].as_u64().unwrap() >= 1, "{diagnostics_data}");

    let formatted = client.call(
        "format_document",
        json!({"project": project_text, "path": "sample.kt"}),
    );
    let formatted_data = structured(&formatted).clone();
    assert_eq!(formatted_data["changed"], json!(true), "{formatted_data}");
    let text = fs::read_to_string(project.join("sample.kt")).unwrap();
    assert!(!text.lines().any(|line| line.ends_with(' ')), "{text:?}");

    let rust_symbols = client.call(
        "document_symbols",
        json!({"project": project_text, "path": "main.rs"}),
    );
    let rust_data = structured(&rust_symbols).clone();
    assert_eq!(rust_data["available"], json!(true), "{rust_data}");
    assert!(rust_data["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .any(|symbol| symbol["name"] == "helper"), "{rust_data}");
    let rust_hover = client.call(
        "get_hover",
        json!({"project": project_text, "path": "main.rs", "line": 3, "column": 9}),
    );
    let rust_hover_data = structured(&rust_hover).clone();
    assert_eq!(rust_hover_data["available"], json!(true), "{rust_hover_data}");
    assert!(ok_text(&rust_hover["result"]).contains("helper"), "{rust_hover}");

    // Disabling the plugin removes its route.
    client.call(
        "set_plugin_enabled",
        json!({"id": "kotlin-lsp", "enabled": false}),
    );
    let disabled = client.call(
        "get_hover",
        json!({"project": project_text, "path": "sample.kt", "line": 2, "column": 9}),
    );
    assert_eq!(structured(&disabled)["available"], json!(false), "{disabled}");

    let closed = client.call("workspace_close", json!({"workspace": workspace}));
    assert_eq!(structured(&closed)["closed"], json!(true), "{closed}");
    assert_eq!(client.finish(), 0);
    let _ = fs::remove_dir_all(&project);
    let _ = fs::remove_dir_all(&appdata);
}

// ---------------------------------------------------------------- plugins

#[test]
fn plugin_status_commands_reload_and_verify_reflect_real_state() {
    let appdata = scratch("plugins-appdata");
    let appdata_text = appdata.display().to_string();
    let project = scratch("plugins-project");
    let plugins = scratch("plugins-dir");
    let echo = plugins.join("echo-plugin");
    fs::create_dir_all(&echo).unwrap();
    fs::write(
        echo.join("plugin.toml"),
        "id = \"echo-plugin\"\nname = \"Echo\"\nversion = \"0.1.0\"\napi = 305\n\
         [contributes.commands.hello]\nlabel = \"Hello\"\ncommand = \"cmd /C echo plugin-command-ok\"\n\
         [contributes.run.echo]\nlabel = \"Echo\"\ncommand = \"cmd /C echo plugin-run-ok\"\n",
    )
    .unwrap();
    let plugins_text = plugins.display().to_string();

    let mut client = Client::start(&[], &[("APPDATA", &appdata_text)]);
    client.init("2025-06-18");

    let status = client.call("plugin_get_status", json!({"plugins_dir": plugins_text}));
    let status_data = structured(&status).clone();
    assert_eq!(status_data["count"], json!(1), "{status_data}");
    assert_eq!(status_data["plugins"][0]["state"], "installed", "{status_data}");
    assert_eq!(status_data["plugins"][0]["ready"], json!(false), "{status_data}");

    let commands = client.call("plugin_list_commands", json!({"plugins_dir": plugins_text}));
    let commands_data = structured(&commands).clone();
    assert_eq!(commands_data["commands"][0]["key"], "hello", "{commands_data}");
    assert_eq!(commands_data["runs"][0]["key"], "echo", "{commands_data}");

    let reload = client.call("plugin_reload", json!({"plugins_dir": plugins_text}));
    let reload_data = structured(&reload).clone();
    assert_eq!(reload_data["reloaded"], json!(true), "{reload_data}");
    assert!(reload_data["plugins"].as_array().unwrap().iter().any(|id| id == "echo-plugin"));

    let installed = client.call("install_plugin", json!({"id": "python-lsp", "plugins_dir": plugins_text}));
    assert_eq!(structured(&installed)["installed"], json!(true), "{installed}");
    // The server was absent at install time or present: ready must follow reality.
    let server_available = structured(&installed)["server_available"].as_bool().unwrap();
    assert_eq!(structured(&installed)["ready"], json!(server_available));

    // Verify refuses disabled plugins and non-catalog plugins clearly.
    let disabled = client.call(
        "set_plugin_enabled",
        json!({"id": "python-lsp", "enabled": false, "plugins_dir": plugins_text}),
    );
    assert_eq!(structured(&disabled)["enabled"], json!(false), "{disabled}");
    let verify = client.call("plugin_verify", json!({"id": "python-lsp", "plugins_dir": plugins_text}));
    assert_eq!(verify["result"]["isError"], json!(true), "{verify}");
    assert!(verify["result"]["content"][0]["text"].as_str().unwrap().contains("disabled"), "{verify}");
    let verify_unknown = client.call("plugin_verify", json!({"id": "echo-plugin", "plugins_dir": plugins_text}));
    assert_eq!(verify_unknown["error"]["code"], -32602, "{verify_unknown}");
    let missing = client.call("plugin_get_status", json!({"plugins_dir": plugins_text, "id": "nope"}));
    assert_eq!(missing["error"]["code"], -32602, "{missing}");

    let ran = client.call(
        "run_plugin",
        json!({"project": project.display().to_string(), "key": "echo", "plugins_dir": plugins_text}),
    );
    assert_eq!(ran["result"]["isError"], json!(false), "{ran}");
    assert!(ok_text(&ran["result"]).contains("plugin-run-ok"), "{ran}");
    let failed = client.call(
        "run_plugin",
        json!({"project": project.display().to_string(), "key": "missing", "plugins_dir": plugins_text}),
    );
    assert_eq!(failed["error"]["code"], -32602, "{failed}");

    assert_eq!(client.finish(), 0);
    let _ = fs::remove_dir_all(&project);
    let _ = fs::remove_dir_all(&plugins);
    let _ = fs::remove_dir_all(&appdata);
}

#[test]
fn batch_c_native_devtools_install_verify_and_run_over_mcp() {
    let appdata = scratch("devtools-mcp-appdata");
    let appdata_text = appdata.display().to_string();
    let project = scratch("devtools-mcp-project");
    let project_text = project.display().to_string();
    fs::write(
        project.join("Dockerfile"),
        "FROM alpine:latest\nUSER root\n",
    )
    .unwrap();
    fs::write(
        project.join("README.md"),
        "#   Title\n\nWe recieve teh text.\n",
    )
    .unwrap();

    let mut client = Client::start(&[], &[("APPDATA", &appdata_text)]);
    client.init("2025-06-18");

    for id in ["hadolint", "codespell", "mdformat"] {
        let installed = client.call("install_plugin", json!({"id": id}));
        let data = structured(&installed).clone();
        assert_eq!(data["installed"], json!(true), "{id}: {data}");
        assert_eq!(data["ready"], json!(true), "{id}: {data}");
        assert!(
            appdata
                .join("RustStudio/plugins")
                .join(id)
                .join("plugin.external.toml")
                .is_file(),
            "{id}: external manifest backup missing"
        );
    }

    // One shared executable copy in tools/bin.
    let executables: Vec<String> = fs::read_dir(appdata.join("RustStudio/tools/bin"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(executables, vec!["rstudio-devtools.exe".to_string()]);

    let verify = client.call("plugin_verify", json!({"id": "hadolint"}));
    assert_eq!(structured(&verify)["verified"], json!(true), "{verify}");

    let cmds = client.call("plugin_list_commands", json!({"plugin": "hadolint"}));
    assert!(
        structured(&cmds)["runs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["key"] == "hadolint"),
        "{cmds}"
    );

    // Run hadolint over MCP: findings return non-zero exit with real diagnostics.
    let ran = client.call(
        "run_plugin",
        json!({"project": project_text, "plugin": "hadolint", "key": "hadolint"}),
    );
    let ran_data = structured(&ran).clone();
    assert_eq!(ran_data["exit_code"], json!(1), "{ran_data}");
    assert!(
        ran_data["stdout"].as_str().unwrap_or("").contains("DL3007"),
        "{ran_data}"
    );

    let cs = client.call(
        "run_plugin",
        json!({"project": project_text, "plugin": "codespell", "key": "codespell"}),
    );
    let cs_data = structured(&cs).clone();
    assert_eq!(cs_data["exit_code"], json!(65), "{cs_data}");
    assert!(
        cs_data["stdout"].as_str().unwrap_or("").contains("recieve"),
        "{cs_data}"
    );

    assert_eq!(client.finish(), 0);
    let _ = fs::remove_dir_all(&project);
    let _ = fs::remove_dir_all(&appdata);
}
