//! Rust Studio Model Context Protocol server.
//!
//! The server speaks JSON-RPC 2.0 over stdio (one JSON object per line, stdout
//! only) and reuses Rust Studio's library services directly. Every request is
//! handled in arrival order on a worker thread so responses keep their order,
//! while the reader thread stays free to accept `notifications/cancelled`.
//!
//! Supported protocol versions: `2025-06-18`, `2025-03-26` and `2024-11-05`.
//! Structured tool results (`structuredContent`) are emitted for `2025-06-18`.

pub mod jobs;
pub mod state;
pub mod tools_android;
pub mod tools_build;
pub mod tools_debug;
pub mod tools_device;
pub mod tools_language;
pub mod tools_plugin;
pub mod tools_workspace;

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

pub use state::{McpConfig, McpState};

pub const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
pub const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";
pub const SERVER_NAME: &str = "rstudio";
pub const SERVER_VERSION: &str = "0.2.0";
pub const CAPABILITIES_URI: &str = "rstudio://capabilities";
pub const TOOLS_URI: &str = "rstudio://tools";

fn negotiate_version(requested: Option<&str>) -> String {
    match requested {
        Some(version) if PROTOCOL_VERSIONS.contains(&version) => version.to_string(),
        _ => DEFAULT_PROTOCOL_VERSION.to_string(),
    }
}

fn id_key(id: &Value) -> String {
    serde_json::to_string(id).unwrap_or_else(|_| "null".to_string())
}

/// Run the MCP stdio server until stdin closes, then clean up every job,
/// logcat stream and debug session. Returns the process exit code.
pub fn run_stdio(config: McpConfig) -> i32 {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let active: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let (sender, receiver) = mpsc::channel::<QueuedRequest>();

    let worker_active = Arc::clone(&active);
    let worker = std::thread::Builder::new()
        .name("rstudio-mcp-worker".to_string())
        .spawn(move || {
            let mut state = McpState::new(config);
            let mut out = std::io::BufWriter::new(stdout.lock());
            let mut protocol_version = DEFAULT_PROTOCOL_VERSION.to_string();
            while let Ok(request) = receiver.recv() {
                if request.cancel.load(Ordering::SeqCst) {
                    if let Ok(mut guard) = worker_active.lock() {
                        guard.remove(&request.key);
                    }
                    write_response(
                        &mut out,
                        Err((-32800, "request cancelled".to_string())),
                        request.id,
                    );
                    continue;
                }
                let response = handle_request(
                    &mut state,
                    &mut protocol_version,
                    &request.id,
                    &request.method,
                    &request.params,
                    &request.cancel,
                    &mut out,
                );
                if let Ok(mut guard) = worker_active.lock() {
                    guard.remove(&request.key);
                }
                write_response(&mut out, response, request.id);
            }
            state.shutdown();
        })
        .expect("spawn MCP worker thread");

    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            break;
        };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(request) = serde_json::from_str::<Value>(&line) else {
            // Ignore malformed lines, as the previous server did, so one bad
            // line never breaks a pipelined session.
            continue;
        };
        let method = request
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let params = request.get("params").cloned().unwrap_or_default();
        if method == "notifications/cancelled" {
            let Some(request_id) = params.get("requestId") else {
                continue;
            };
            let key = id_key(request_id);
            if let Ok(guard) = active.lock() {
                if let Some(flag) = guard.get(&key) {
                    flag.store(true, Ordering::SeqCst);
                }
            }
            continue;
        }
        // Notifications (anything without an id) get no response.
        let Some(id) = request.get("id").cloned() else {
            continue;
        };
        let key = id_key(&id);
        let flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = active.lock() {
            guard.insert(key.clone(), Arc::clone(&flag));
        }
        if sender
            .send(QueuedRequest {
                key,
                id,
                method,
                params,
                cancel: flag,
            })
            .is_err()
        {
            break;
        }
    }
    drop(sender);
    let _ = worker.join();
    0
}

struct QueuedRequest {
    key: String,
    id: Value,
    method: String,
    params: Value,
    cancel: Arc<AtomicBool>,
}

fn write_response<W: Write>(out: &mut W, result: Result<Value, (i32, String)>, id: Value) {
    let response = match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": message }
        }),
    };
    let _ = writeln!(out, "{response}");
    let _ = out.flush();
}

fn write_notification<W: Write>(out: &mut W, method: &str, params: Value) {
    let notification = json!({ "jsonrpc": "2.0", "method": method, "params": params });
    let _ = writeln!(out, "{notification}");
    let _ = out.flush();
}

fn handle_request<W: Write>(
    state: &mut McpState,
    protocol_version: &mut String,
    id: &Value,
    method: &str,
    params: &Value,
    cancel: &AtomicBool,
    out: &mut W,
) -> Result<Value, (i32, String)> {
    let _ = id;
    match method {
        "initialize" => {
            let requested = params.get("protocolVersion").and_then(Value::as_str);
            let version = negotiate_version(requested);
            *protocol_version = version.clone();
            Ok(json!({
                "protocolVersion": version,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false },
                },
                "serverInfo": { "name": SERVER_NAME, "version": SERVER_VERSION },
                "instructions": "Rust Studio MCP server. Use workspace_open/workspace_status to inspect a project, read_source/write_source/apply_text_edits and the editor_* tools to edit, the language tools for symbols/diagnostics/navigation, the gradle_*/build_project/run_tests/job_* tools for background builds and tests, device_*/emulator_*/app_*/logcat_* for Android devices, debug_* for JDWP sessions, and list_plugins/plugin_* for plugins. Call get_capabilities to see what is available in the current mode. No GUI, mouse or keyboard input is needed."
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_catalog() })),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .ok_or((-32602, "missing tool name".to_string()))?;
            let arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let progress_token = params
                .get("_meta")
                .and_then(|meta| meta.get("progressToken"))
                .cloned();
            if let Some(token) = &progress_token {
                write_notification(
                    out,
                    "notifications/progress",
                    json!({ "progressToken": token, "progress": 0, "total": 1 }),
                );
            }
            let outcome = dispatch_tool(state, name, &arguments, cancel)
                .map_err(|(code, message)| (code, message))?;
            if let Some(token) = &progress_token {
                write_notification(
                    out,
                    "notifications/progress",
                    json!({
                        "progressToken": token,
                        "progress": 1,
                        "total": 1,
                        "message": if outcome.is_error { "failed" } else { "completed" },
                    }),
                );
            }
            let mut result = json!({
                "content": [ { "type": "text", "text": outcome.text } ],
                "isError": outcome.is_error,
            });
            if protocol_version.as_str() == "2025-06-18" {
                let structured = if outcome.structured.is_object() {
                    outcome.structured
                } else {
                    json!({ "value": outcome.structured })
                };
                result["structuredContent"] = structured;
            }
            Ok(result)
        }
        "resources/list" => Ok(json!({
            "resources": [
                {
                    "uri": CAPABILITIES_URI,
                    "name": "Rust Studio MCP capabilities",
                    "description": "Operating mode, supported protocol versions and tool availability for this server.",
                    "mimeType": "application/json"
                },
                {
                    "uri": TOOLS_URI,
                    "name": "Rust Studio MCP tool catalogue",
                    "description": "The same tool list returned by tools/list.",
                    "mimeType": "application/json"
                }
            ]
        })),
        "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
        "resources/read" => {
            let uri = params
                .get("uri")
                .and_then(Value::as_str)
                .ok_or((-32602, "missing uri argument".to_string()))?;
            let body = match uri {
                CAPABILITIES_URI => {
                    let capabilities = capabilities_outcome(state);
                    capabilities.structured
                }
                TOOLS_URI => json!({ "tools": tool_catalog() }),
                other => return Err((-32602, format!("unknown resource: {other}"))),
            };
            let text = serde_json::to_string_pretty(&body).unwrap_or_else(|_| body.to_string());
            Ok(json!({
                "contents": [
                    { "uri": uri, "mimeType": "application/json", "text": text }
                ]
            }))
        }
        "prompts/list" => Ok(json!({ "prompts": [] })),
        "logging/setLevel" => Ok(json!({})),
        other => Err((-32601, format!("method not found: {other}"))),
    }
}

fn dispatch_tool(
    state: &mut McpState,
    name: &str,
    args: &Value,
    cancel: &AtomicBool,
) -> state::ToolOut {
    if name == "get_capabilities" {
        return Ok(capabilities_outcome(state));
    }
    for module in [
        tools_workspace::dispatch,
        tools_language::dispatch,
        tools_build::dispatch,
        tools_device::dispatch,
        tools_debug::dispatch,
        tools_plugin::dispatch,
        tools_android::dispatch,
    ] {
        if let Some(result) = module(state, name, args, cancel) {
            return result;
        }
    }
    Err((-32602, format!("unknown tool: {name}")))
}

/// Direct tool call used by unit tests; returns the MCP `tools/call` result.
pub fn call_for_tests(params: &Value) -> Result<Value, (i32, String)> {
    let mut state = McpState::new(McpConfig::default());
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or((-32602, "missing tool name".to_string()))?;
    let arguments = params.get("arguments").cloned().unwrap_or_default();
    let cancel = AtomicBool::new(false);
    let outcome = dispatch_tool(&mut state, name, &arguments, &cancel)?;
    state.shutdown();
    Ok(json!({
        "content": [ { "type": "text", "text": outcome.text } ],
        "isError": outcome.is_error,
        "structuredContent": outcome.structured,
    }))
}

/// One tool result for an already-created state, for integration tests.
pub fn call_tool(
    state: &mut McpState,
    name: &str,
    arguments: &Value,
) -> state::ToolOut {
    let cancel = AtomicBool::new(false);
    dispatch_tool(state, name, arguments, &cancel)
}

// ------------------------------------------------------------ capabilities

fn capabilities_outcome(state: &mut McpState) -> state::Outcome {
    let live_mode = state.config.session.is_some();
    let mode = if live_mode { "live_session" } else { "headless" };
    let live_snapshot = if live_mode {
        match state.live_snapshot(std::path::Path::new("")) {
            Ok(Some(snapshot)) => json!({
                "configured": true,
                "available": true,
                "pid": snapshot.info.pid,
                "open_documents": snapshot.documents.len(),
            }),
            Ok(None) => json!({
                "configured": true,
                "available": false,
                "note": "no live session is publishing for the requested project; read-only tools fall back to disk",
            }),
            Err((_, message)) => json!({
                "configured": true,
                "available": false,
                "error": message,
            }),
        }
    } else {
        json!({
            "configured": false,
            "available": false,
            "note": "start with `rstudio mcp --session <dir> --token <token>` to read a live IDE session snapshot",
        })
    };

    let adb = tools_device::adb_for(&json!({})).ok();
    let adb_available = adb.is_some();
    let sdk = crate::sdk::discover(None).ok();
    let emulator_available = sdk
        .as_ref()
        .map(|location| location.emulator.as_ref().is_some_and(|path| path.is_file()))
        .unwrap_or(false);
    let adb_reason = if adb_available {
        Value::Null
    } else {
        json!("adb was not found; pass `adb` per call or set RSTUDIO_MCP_ADB, ANDROID_SDK_ROOT or ANDROID_HOME")
    };
    let device_available = adb_available;
    let emulator_reason = if emulator_available {
        Value::Null
    } else {
        json!("Android SDK emulator was not found; pass `emulator`/`sdk` per call or set RSTUDIO_MCP_EMULATOR / ANDROID_SDK_ROOT")
    };

    let categories = json!({
        "workspace": {
            "tools": ["workspace_open","workspace_close","workspace_status","workspace_sync","workspace_list_modules","workspace_list_files","workspace_refresh","workspace_get_configuration"],
            "available": true,
            "mode": "headless and live-session aware"
        },
        "files_editor": {
            "tools": ["read_source","write_source","create_file","apply_text_edits","rename_file","delete_file","search_files","find_in_files","inspect_problems","editor_list_documents","editor_open_document","editor_get_document","editor_save_document","editor_close_document","editor_get_selection","editor_apply_edit","run_command"],
            "available": true,
            "mode": "headless and live-session aware (live buffers are read-only unless force is used for matching disk edits)"
        },
        "language": {
            "tools": ["find_symbol","document_symbols","workspace_symbols","get_diagnostics","get_hover","go_to_definition","find_references","get_completions","get_code_actions","apply_code_action","rename_symbol","format_document","type_hierarchy","change_impact"],
            "available": true,
            "native_analysis": "project index, structure parser, inspections and type hierarchy are always available (marked approximate where applicable)",
            "lsp_backed": "get_hover, go_to_definition, find_references, get_completions, get_code_actions, apply_code_action, rename_symbol, format_document start a language server lazily; if unavailable they return available:false or an explicit approximate fallback",
        },
        "build_jobs": {
            "tools": ["gradle_list_tasks","gradle_get_model","gradle_sync","gradle_run_task","build_project","clean_project","run_tests","get_test_results","get_build_diagnostics","job_get_status","job_get_output","job_cancel","job_list"],
            "available": true,
            "requires": "a project with gradlew.bat / gradlew and a working JDK for real builds",
            "background_jobs": true,
        },
        "devices_emulator": {
            "tools": ["device_list","device_get_info","emulator_list","emulator_start","emulator_stop","app_install","app_launch","app_stop","logcat_start","logcat_read","logcat_stop"],
            "available": device_available,
            "adb_found": adb.map(|path| state::display_path(&path)),
            "emulator_available": emulator_available,
            "adb_unavailable_reason": adb_reason,
            "emulator_unavailable_reason": emulator_reason,
        },
        "debugger": {
            "tools": ["debug_start","debug_attach","debug_status","debug_stop","debug_set_breakpoint","debug_remove_breakpoint","debug_continue","debug_pause","debug_step_over","debug_step_into","debug_step_out","debug_get_stack","debug_get_variables"],
            "available": device_available,
            "requires": "adb, a debuggable app on a device/emulator, or an explicit JDWP TCP address",
            "unavailable_reason": if device_available { Value::Null } else { json!("adb was not found") },
        },
        "plugins": {
            "tools": ["list_plugins","plugin_catalog","search_plugins","install_plugin","set_plugin_enabled","plugin_get_status","plugin_verify","plugin_reload","plugin_list_commands","run_plugin","uninstall_plugin","install_plugin_package","install_plugin_dir","plugin_validate","plugin_repos_list","plugin_install_from_repo"],
            "available": true,
        },
    });

    let all_tools: Vec<Value> = tool_catalog()
        .as_array()
        .cloned()
        .unwrap_or_default();
    let tool_names: Vec<String> = all_tools
        .iter()
        .filter_map(|tool| tool.get("name").and_then(Value::as_str).map(str::to_string))
        .collect();
    let structured = json!({
        "mode": mode,
        "live_editing": false,
        "live_session": {
            "configured": live_mode,
            "snapshot": live_snapshot,
            "editing": "live IDE buffers are loaded read-only for reading, navigation and inspection; write_source/apply_text_edits refuse to overwrite disk while an unsaved live buffer differs unless force:true",
        },
        "protocol": {
            "supported_versions": PROTOCOL_VERSIONS,
            "default_version": DEFAULT_PROTOCOL_VERSION,
            "structured_content": "available for protocol 2025-06-18",
            "stdio_only": true,
            "stdout": "JSON-RPC only",
            "stderr": "logs",
        },
        "server": { "name": SERVER_NAME, "version": SERVER_VERSION },
        "tool_count": all_tools.len(),
        "tool_names": tool_names,
        "categories": categories,
        "environment": {
            "adb": adb_available,
            "android_sdk": sdk.as_ref().map(|location| state::display_path(&location.root)),
            "emulator": emulator_available,
            "default_plugins_dir": state::plugins_dir(&json!({})).ok().map(|dir| state::display_path(&dir)),
        },
        "limitations": [
            "live IDE editing is not implemented: the server reads the live session snapshot (open buffers and workspace) and writes only to disk",
            "gradle_sync cancellation is cooperative; the underlying Gradle sync process keeps its own timeout",
            "conditional breakpoints are rejected; MCP breakpoints support file/line only",
            "plugin_verify performs a real LSP initialize or --version probe and can take a few seconds"
        ],
    });
    let text = format!(
        "mode: {mode}\nlive IDE editing: unavailable (read-only snapshot support)\ntools: {} ({} categories)\nprotocol versions: {}\nadb: {}\nemulator: {}\n",
        all_tools.len(),
        categories.as_object().map(|map| map.len()).unwrap_or(0),
        PROTOCOL_VERSIONS.join(", "),
        if adb_available { "available" } else { "unavailable" },
        if emulator_available { "available" } else { "unavailable" },
    );
    state::Outcome::ok(text, structured)
}

// ------------------------------------------------------------- tool schemas

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": true
        }
    })
}

fn s(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn i(description: &str) -> Value {
    json!({ "type": "integer", "description": description })
}

fn b(description: &str) -> Value {
    json!({ "type": "boolean", "description": description })
}

fn arr(description: &str, items_type: &str) -> Value {
    json!({ "type": "array", "description": description, "items": { "type": items_type } })
}

fn common_project() -> Value {
    json!({
        "project": s("Path to the project root."),
        "workspace": s("Workspace id returned by workspace_open.")
    })
}

fn merge(base: Value, extra: Value) -> Value {
    let mut map = base.as_object().cloned().unwrap_or_default();
    if let Some(extra) = extra.as_object() {
        for (key, value) in extra {
            map.insert(key.clone(), value.clone());
        }
    }
    Value::Object(map)
}

/// Complete tool catalogue returned by `tools/list` and `rstudio://tools`.
pub fn tool_catalog() -> Value {
    let workspace = common_project();
    let doc = json!({
        "project": s("Project root."),
        "workspace": s("Workspace id."),
        "document_id": s("Document id from editor_open_document or editor_list_documents."),
        "path": s("File path relative to the project root (or absolute inside it)."),
    });
    let editor = json!({
        "document_id": s("Open document id."),
        "project": s("Project root."),
        "workspace": s("Workspace id."),
        "path": s("File path; used when document_id is omitted."),
        "expected_version": i("Optional document version for optimistic concurrency checks."),
    });
    let lsp = json!({
        "project": s("Project root."),
        "workspace": s("Workspace id."),
        "path": s("Source file path."),
        "document_id": s("Open document id (overrides path when given)."),
        "line": i("1-based line number."),
        "column": i("1-based UTF-16 column (alias: character)."),
        "character": i("Alias for column."),
    });
    let device = json!({
        "adb": s("Path to adb (overrides SDK discovery and RSTUDIO_MCP_ADB)."),
        "serial": s("Device serial from device_list."),
        "sdk": s("Android SDK root."),
        "emulator": s("Path to the emulator executable."),
    });
    let app = merge(
        device.clone(),
        json!({
            "package": s("Android application id (package name)."),
            "application_id": s("Alias for package."),
            "variant": s("Build variant such as debug or freeDebug."),
            "module": s("Module path such as :app."),
            "project": s("Project root."),
            "workspace": s("Workspace id."),
            "apk": s("Explicit APK path."),
        }),
    );
    let plugin = json!({
        "plugins_dir": s("Plugin directory (defaults to the per-user Rust Studio plugins folder)."),
        "project": s("Project root (run_plugin)."),
    });
    let debug = merge(
        device.clone(),
        json!({
            "debug_id": s("Debug session id from debug_attach/debug_start."),
            "session_id": s("Alias for debug_id."),
            "project": s("Project used to resolve breakpoint paths."),
            "workspace": s("Workspace id."),
            "package": s("Application package id."),
            "address": s("Direct JDWP TCP address host:port (debug_attach)."),
            "port": i("Local JDWP port for debug_attach."),
            "pid": i("Target pid when attaching directly."),
        }),
    );

    let tools = vec![
        // ---- capabilities
        tool(
            "get_capabilities",
            "Report the operating mode (headless or live_session), supported protocol versions, tool inventory and which capabilities are available in this environment.",
            json!({}),
            &[],
        ),
        // ---- workspace
        tool(
            "workspace_open",
            "Open a project directory as an MCP workspace. Returns a workspace id and project summary. In live-session mode, open IDE buffers are loaded read-only.",
            merge(workspace.clone(), json!({ "session": s("Live session directory override."), "token": s("Live session token override.") })),
            &["project"],
        ),
        tool(
            "workspace_close",
            "Close a workspace, flush/stop its background work and release cached state. Refuses to close with unsaved dirty documents unless force is true.",
            merge(workspace.clone(), json!({ "force": b("Close even with unsaved documents.") })),
            &["workspace"],
        ),
        tool(
            "workspace_status",
            "Return workspace state: root, kind, open documents, modules, sync state, active jobs, logcat and debug sessions.",
            workspace.clone(),
            &[],
        ),
        tool(
            "workspace_sync",
            "Sync an Android/Gradle project and return its modules and variants (headless Gradle sync, synchronous).",
            merge(workspace.clone(), json!({ "refresh": b("Force a fresh sync."), "offline": b("Pass --offline to Gradle.") })),
            &["project"],
        ),
        tool(
            "workspace_list_modules",
            "List modules discovered in the workspace, with kind, directory, manifest and source roots.",
            workspace.clone(),
            &[],
        ),
        tool(
            "workspace_list_files",
            "List files under the workspace root, optionally filtered by glob mask and capped by max.",
            merge(workspace.clone(), json!({ "mask": s("Glob mask such as *.kt or **/*.java."), "max": i("Maximum entries to return.") })),
            &[],
        ),
        tool(
            "workspace_refresh",
            "Drop caches and re-read the workspace from disk and, when configured, the live session snapshot.",
            merge(workspace.clone(), json!({ "reload_live": b("Reload open documents from the live session.") })),
            &[],
        ),
        tool(
            "workspace_get_configuration",
            "Return workspace/project configuration (detected kind, Gradle settings, SDK/JDK facts, source roots, module settings).",
            workspace.clone(),
            &[],
        ),
        // ---- files/editor/inspect
        tool(
            "inspect_problems",
            "Run Rust Studio source inspections over a project and return findings with severity, rule and location.",
            merge(workspace.clone(), json!({ "path": s("Restrict to a file or directory.") })),
            &["project"],
        ),
        tool(
            "read_source",
            "Read numbered source lines around a 1-based line, inside the project root. Live/open buffer text wins over disk.",
            merge(workspace.clone(), json!({ "path": s("File path inside the project root."), "line": i("1-based line number."), "context": i("Lines before and after (default 3)."), "start_line": i("Optional range start line."), "end_line": i("Optional range end line.") })),
            &["project", "path", "line"],
        ),
        tool(
            "write_source",
            "Create or overwrite a file inside the project root (creates parent folders). Refuses to overwrite disk while an unsaved live IDE buffer differs unless force is true.",
            merge(workspace.clone(), json!({ "path": s("File path inside the project root."), "content": s("Full file content."), "force": b("Overwrite even when a newer unsaved buffer exists.") })),
            &["project", "path", "content"],
        ),
        tool(
            "create_file",
            "Create a new file inside the project root. Fails if the file already exists. Fails for paths that escape the project.",
            merge(workspace.clone(), json!({ "path": s("New file path inside the project root."), "content": s("Initial content (default empty)."), "overwrite": b("Overwrite an existing file (default false).") })),
            &["project", "path"],
        ),
        tool(
            "apply_text_edits",
            "Apply precise range edits to a file without replacing the whole file. Each edit uses 0-based start_line/start_col/end_line/end_col (columns are UTF-16 code units) and new_text. Applies all edits to the original text. Supports expected_version for open-document conflict checks.",
            merge(workspace.clone(), json!({
                "path": s("File path inside the project root."),
                "edits": { "type": "array", "description": "Edit objects: {start_line, start_col, end_line, end_col, new_text} with 0-based lines and UTF-16 columns.", "items": { "type": "object", "properties": { "start_line": { "type": "integer" }, "start_col": { "type": "integer" }, "end_line": { "type": "integer" }, "end_col": { "type": "integer" }, "new_text": { "type": "string" } }, "required": ["start_line", "start_col", "end_line", "end_col", "new_text"] } },
                "expected_version": i("Open document version the caller expects; mismatch is a conflict error."),
                "force": b("Apply even if an unsaved live IDE buffer differs.")
            })),
            &["project", "path", "edits"],
        ),
        tool(
            "rename_file",
            "Rename or move a file inside the project root. Refuses to overwrite an existing target.",
            merge(workspace.clone(), json!({ "from": s("Existing path."), "to": s("New path."), "from_path": s("Alias for from."), "to_path": s("Alias for to.") })),
            &["project", "from", "to"],
        ),
        tool(
            "delete_file",
            "Delete one file inside the project root (destructive; reported explicitly in the result).",
            merge(workspace.clone(), json!({ "path": s("File path inside the project root.") })),
            &["project", "path"],
        ),
        tool(
            "search_files",
            "Find files by name/content query or mask under the workspace, capped by max_results.",
            merge(workspace.clone(), json!({ "query": s("Name or text query."), "mask": s("Glob mask."), "max_results": i("Maximum results."), "max": i("Alias for max_results.") })),
            &[],
        ),
        tool(
            "find_in_files",
            "Search file contents in the workspace with optional mask, case sensitivity and context lines.",
            merge(workspace.clone(), json!({ "query": s("Text or regex to find."), "mask": s("Glob mask."), "case_sensitive": b("Case-sensitive search."), "max_results": i("Maximum matches."), "max": i("Alias for max_results.") })),
            &["query"],
        ),
        tool(
            "editor_list_documents",
            "List documents currently open in the MCP editor model (with versions, dirty state and live flags).",
            common_project(),
            &[],
        ),
        tool(
            "editor_open_document",
            "Open a document in the MCP editor model using the IDE's Document type. Loads live IDE buffer text when available (read-only).",
            merge(workspace.clone(), json!({ "path": s("File path to open."), "language": s("Optional language override.") })),
            &["project", "path"],
        ),
        tool(
            "editor_get_document",
            "Return an open document's full text or a line range, plus version, dirty state, encoding and selection.",
            merge(doc.clone(), json!({ "start_line": i("Optional 1-based first line."), "end_line": i("Optional 1-based last line.") })),
            &[],
        ),
        tool(
            "editor_save_document",
            "Save an open document to disk if modified (atomic write, preserving the document's encoding). Refuses to overwrite a differing live IDE buffer unless force is true.",
            merge(editor.clone(), json!({ "force": b("Save despite a differing live IDE buffer.") })),
            &[],
        ),
        tool(
            "editor_close_document",
            "Close an open document. Refuses to discard unsaved changes unless force is true.",
            merge(editor.clone(), json!({ "force": b("Discard unsaved changes.") })),
            &[],
        ),
        tool(
            "editor_get_selection",
            "Return the active selection (0-based line/character positions and selected text) of an open document.",
            editor.clone(),
            &[],
        ),
        tool(
            "editor_apply_edit",
            "Apply precise range edits to an open document with an expected_version conflict check; marks the document dirty without saving. Uses the same edit objects as apply_text_edits.",
            merge(editor.clone(), json!({
                "edits": { "type": "array", "description": "Edit objects: {start_line, start_col, end_line, end_col, new_text} with 0-based lines and UTF-16 columns.", "items": { "type": "object" } },
                "selection": { "type": "object", "description": "Selection to set after the edit: {start:{line,character}, end:{line,character}}." }
            })),
            &["project"],
        ),
        tool(
            "run_command",
            "Run a command hidden in the project root and return exit code, stdout and stderr. Pass argv (preferred, no shell) or a shell command. Killed after timeout_secs or cancellation.",
            merge(workspace.clone(), json!({ "argv": arr("Program and arguments (preferred, no shell).", "string"), "command": s("Shell command line (mutually exclusive with argv)."), "timeout_secs": i("Timeout 1..600 seconds (default 60).") })),
            &["project"],
        ),
        // ---- language
        tool(
            "find_symbol",
            "Find declarations by name using Rust Studio's project symbol index. Output: `name [kind] path:line`, at most 50 entries.",
            merge(workspace.clone(), json!({ "query": s("Symbol name or partial name; empty lists the index.") })),
            &["project", "query"],
        ),
        tool(
            "document_symbols",
            "List symbols declared in one document/source file using Rust Studio's native structure parser (approximate where noted).",
            merge(lsp.clone(), json!({ "path": s("Source file path.") })),
            &["project"],
        ),
        tool(
            "workspace_symbols",
            "Search symbols across the workspace (native index over open, live and disk buffers).",
            merge(workspace.clone(), json!({ "query": s("Symbol query; empty lists all."), "max": i("Maximum symbols.") })),
            &[],
        ),
        tool(
            "get_diagnostics",
            "Return diagnostics for one file or the workspace: native inspections always, plus language-server diagnostics when a server is available. Says when LSP is unavailable.",
            merge(lsp.clone(), json!({ "path": s("Restrict diagnostics to this file."), "timeout_ms": i("Time to wait for LSP diagnostics.") })),
            &["project"],
        ),
        tool(
            "get_hover",
            "Return hover/type information at a 1-based line/column using the language server. Returns available:false when no server supports it; never fabricates semantic results.",
            merge(lsp.clone(), json!({ "line": i("1-based line.") })),
            &["project", "path", "line"],
        ),
        tool(
            "go_to_definition",
            "Find the definition(s) of the symbol at a 1-based line/column. Uses the language server when available; may return an explicit approximate text-scanner result when allow_approximate is true.",
            merge(lsp.clone(), json!({ "line": i("1-based line."), "allow_approximate": b("Allow the clearly marked text-scanner fallback.") })),
            &["project", "path", "line"],
        ),
        tool(
            "find_references",
            "Find references to the symbol at a 1-based line/column, optionally including its declaration. Uses LSP; falls back only when allow_approximate is true and reports approximate:true.",
            merge(lsp.clone(), json!({ "line": i("1-based line."), "include_declaration": b("Include the declaration."), "allow_approximate": b("Allow a clearly marked approximate fallback.") })),
            &["project", "path", "line"],
        ),
        tool(
            "get_completions",
            "Request completion candidates at a 1-based line/column from the language server. Returns available:false when no server is available.",
            merge(lsp.clone(), json!({ "line": i("1-based line.") })),
            &["project", "path", "line"],
        ),
        tool(
            "get_code_actions",
            "List code actions (quick fixes/refactors) offered by the language server at a 1-based line/column or selection.",
            merge(lsp.clone(), json!({ "line": i("1-based line.") })),
            &["project", "path", "line"],
        ),
        tool(
            "apply_code_action",
            "Apply a code action returned by get_code_actions (by title or index); writes workspace edits atomically and updates open documents.",
            merge(lsp.clone(), json!({ "line": i("1-based line."), "title": s("Title of the action from get_code_actions."), "index": i("Index of the action from get_code_actions.") })),
            &["project", "path"],
        ),
        tool(
            "rename_symbol",
            "Rename a symbol via the language server's workspace edit. Refuses when no server is available or when a live unsaved buffer conflicts.",
            merge(lsp.clone(), json!({ "line": i("1-based line."), "new_name": s("New symbol name.") })),
            &["project", "path", "new_name"],
        ),
        tool(
            "format_document",
            "Format a file or open document with the formatter Rust Studio uses (language server for Kotlin when available, native formatters otherwise).",
            merge(workspace.clone(), json!({ "path": s("File to format."), "document_id": s("Open document id.") })),
            &["project"],
        ),
        tool(
            "type_hierarchy",
            "Summarise the supertype/subtype tree of a declared type (native Rust analysis).",
            merge(workspace.clone(), json!({ "type": s("Declared type name.") })),
            &["project", "type"],
        ),
        tool(
            "change_impact",
            "List files and lines a symbol change can reach (native Rust impact analysis).",
            merge(workspace.clone(), json!({ "symbol": s("Symbol name."), "builtin_only": b("Restrict to built-in analysis.") })),
            &["project", "symbol"],
        ),
        // ---- build / jobs
        tool(
            "gradle_list_tasks",
            "Run `gradle tasks --all` through the project wrapper (hidden) and return parsed Gradle tasks matching a query.",
            merge(workspace.clone(), json!({ "query": s("Optional task name filter."), "info": b("Also include descriptions/groups."), "timeout_secs": i("Timeout in seconds.") })),
            &["project"],
        ),
        tool(
            "gradle_get_model",
            "Return the synced Gradle project model (modules, variants, application ids). Run gradle_sync/workspace_sync first or pass refresh:true.",
            merge(workspace.clone(), json!({ "refresh": b("Run a sync first if no model is cached.") })),
            &["project"],
        ),
        tool(
            "gradle_sync",
            "Start a background Gradle sync job and return its job id immediately. Poll with job_get_status/job_get_output.",
            merge(workspace.clone(), json!({ "offline": b("Pass --offline."), "timeout_secs": i("Gradle sync timeout.") })),
            &["project"],
        ),
        tool(
            "gradle_run_task",
            "Start a Gradle task as a background job (hidden child process) and return job id, command and workspace info.",
            merge(workspace.clone(), json!({ "task": s("Gradle task such as :app:assembleDebug."), "args": arr("Extra Gradle arguments.", "string"), "extra_args": arr("Alias for args.", "string"), "offline": b("Pass --offline."), "rerun": b("Pass --rerun-tasks."), "timeout_secs": i("Job timeout in seconds."), "wait_ms": i("Optional initial wait in milliseconds for quick tasks.") })),
            &["project", "task"],
        ),
        tool(
            "build_project",
            "Build a project module/variant (assemble task) as a background Gradle job. Pass variant or module; returns a job id immediately.",
            merge(workspace.clone(), json!({ "variant": s("Variant name such as debug or freeDebug."), "module": s("Module path such as :app."), "task": s("Explicit assemble task; otherwise resolved from variant."), "offline": b("Pass --offline."), "rerun": b("Pass --rerun-tasks."), "timeout_secs": i("Job timeout.") })),
            &["project"],
        ),
        tool(
            "clean_project",
            "Run the Gradle clean task for the project/module as a background job.",
            merge(workspace.clone(), json!({ "module": s("Optional module path."), "timeout_secs": i("Job timeout.") })),
            &["project"],
        ),
        tool(
            "run_tests",
            "Start unit tests for a module/variant as a background job. Supports a test filter and returns a job id; test results are attached when the job finishes.",
            merge(workspace.clone(), json!({ "module": s("Module path."), "variant": s("Variant name."), "filter": s("Test class/method filter."), "task": s("Explicit test task."), "offline": b("Pass --offline."), "rerun": b("Pass --rerun-tasks."), "timeout_secs": i("Job timeout.") })),
            &["project"],
        ),
        tool(
            "get_test_results",
            "Read and parse JUnit XML test reports for a module/variant (or the whole workspace): totals, failures and test cases.",
            merge(workspace.clone(), json!({ "module": s("Module path."), "variant": s("Variant name."), "job_id": s("Optionally use the variant/test dirs of a test job."), "max": i("Maximum cases returned.") })),
            &["project"],
        ),
        tool(
            "get_build_diagnostics",
            "Parse build output (from a job or explicit text/lines) into structured compiler/Kotlin/Gradle diagnostics with file, line, column, severity and message.",
            merge(workspace.clone(), json!({ "job_id": s("Build job whose output to parse."), "text": s("Explicit build output text."), "max": i("Maximum diagnostics.") })),
            &[],
        ),
        tool(
            "job_get_status",
            "Get a background job's status (queued/running/succeeded/failed/cancelled/timed_out), exit code, timings and result summary.",
            json!({ "job_id": s("Job id returned by a build/test/sync/plugin job.") }),
            &["job_id"],
        ),
        tool(
            "job_get_output",
            "Read a background job's output incrementally. Pass the previous cursor to get only new lines; output is bounded by max_lines/max_bytes.",
            json!({ "job_id": s("Job id."), "cursor": i("Cursor from the previous read (omit for the start)."), "max_lines": i("Maximum lines to return."), "max_bytes": i("Maximum UTF-8 bytes to return.") }),
            &["job_id"],
        ),
        tool(
            "job_cancel",
            "Cancel a running background job and kill its process tree. Returns final status and any cleanup notes.",
            json!({ "job_id": s("Job id.") }),
            &["job_id"],
        ),
        tool(
            "job_list",
            "List background jobs, optionally filtered by project or workspace, with status and output summary.",
            merge(workspace.clone(), json!({})),
            &[],
        ),
        // ---- devices / emulator / apps / logcat
        tool(
            "device_list",
            "List Android devices and emulators via adb, with serial, state, model, Android version, API level and AVD name. Returns available:false with a clear reason if adb is missing.",
            merge(device.clone(), json!({ "details": b("Also run adb devices -l for extra details.") })),
            &[],
        ),
        tool(
            "device_get_info",
            "Return detailed information for one device (getprop properties, boot state, AVD name, approval hints).",
            merge(device.clone(), json!({ "serial": s("Device serial; selected automatically when only one device is attached.") })),
            &[],
        ),
        tool(
            "emulator_list",
            "List Android Virtual Devices found in ANDROID_AVD_HOME / ~/.android/avd, with target, device and paths.",
            device.clone(),
            &[],
        ),
        tool(
            "emulator_start",
            "Start an Android emulator headlessly (hidden window, no-window when supported) as a background job and wait for boot. Returns job and emulator ids.",
            merge(device.clone(), json!({ "avd": s("AVD name from emulator_list."), "name": s("Alias for avd."), "cold_boot": b("Cold boot instead of snapshot."), "window": b("Show the emulator window (default false = headless)."), "wait_ms": i("Time to wait for boot.") })),
            &["avd"],
        ),
        tool(
            "emulator_stop",
            "Stop a running emulator by serial or AVD name (adb emu kill).",
            merge(device.clone(), json!({ "avd": s("AVD name."), "serial": s("Emulator serial."), "emulator": s("Emulator executable.") })),
            &[],
        ),
        tool(
            "app_install",
            "Install an APK to a device via adb. Pass apk or a project/module/variant so Rust Studio resolves the built APK, or build first if missing.",
            merge(app.clone(), json!({ "apk": s("APK path."), "wait_ms": i("Install wait in milliseconds.") })),
            &[],
        ),
        tool(
            "app_launch",
            "Launch an application on a device: resolves the launcher activity and starts it with adb am start. Returns serial, package and component.",
            merge(app.clone(), json!({ "activity": s("Explicit activity component."), "wait_ms": i("Wait after launch.") })),
            &[],
        ),
        tool(
            "app_stop",
            "Force-stop an application on a device via adb am force-stop.",
            app.clone(),
            &[],
        ),
        tool(
            "logcat_start",
            "Start a background logcat stream for a device (parsed with Rust Studio's logcat filter) and return a logcat_id.",
            merge(app.clone(), json!({ "query": s("Logcat filter query."), "level": s("Minimum level: verbose/debug/info/warn/error/fatal."), "job_id": s("Associate the stream with a job.") })),
            &[],
        ),
        tool(
            "logcat_read",
            "Read incremental entries from a logcat stream using the cursor from the previous read, with filtering.",
            json!({ "logcat_id": s("Logcat stream id."), "cursor": i("Cursor from the previous read."), "max_lines": i("Maximum lines.") }),
            &[],
        ),
        tool(
            "logcat_stop",
            "Stop a logcat stream and release its process.",
            json!({ "logcat_id": s("Logcat stream id.") }),
            &["logcat_id"],
        ),
        // ---- debugger
        tool(
            "debug_start",
            "Start an app in debug mode on a device (am start -D), wait for its pid, forward JDWP and attach. Returns debug_id and VM summary.",
            merge(debug.clone(), json!({ "timeout_ms": i("Time to wait for the app pid.") })),
            &["package"],
        ),
        tool(
            "debug_attach",
            "Attach to a running app's JDWP endpoint via adb (pidof + adb forward) or a direct JDWP address host:port. Returns debug_id and VM summary.",
            debug.clone(),
            &[],
        ),
        tool(
            "debug_status",
            "Return debug session state: threads, stack frames, breakpoints, variables, VM summary and events. Includes all sessions.",
            json!({ "debug_id": s("Debug session id.") }),
            &[],
        ),
        tool(
            "debug_stop",
            "Dispose an MCP debug session, clear its requests, remove any adb forward it created, and stop streaming.",
            json!({ "debug_id": s("Debug session id.") }),
            &[],
        ),
        tool(
            "debug_set_breakpoint",
            "Set a file/line breakpoint. Verifies against loaded classes and line tables; if the class is not loaded yet it becomes pending and binds on ClassPrepare. Conditional breakpoints are rejected with a clear error.",
            merge(debug.clone(), json!({ "path": s("Source file path."), "line": i("1-based source line."), "condition": s("Not supported yet; non-empty values return an error.") })),
            &["path", "line"],
        ),
        tool(
            "debug_remove_breakpoint",
            "Remove a breakpoint by file/line or by event request_id and clear it on the VM.",
            merge(debug.clone(), json!({ "path": s("Source file path."), "line": i("1-based source line."), "request_id": i("Breakpoint request id.") })),
            &[],
        ),
        tool(
            "debug_continue",
            "Resume the paused thread or suspended VM and pump events for up to wait_ms (default 0).",
            merge(debug.clone(), json!({ "wait_ms": i("Time to wait for breakpoint/step events.") })),
            &[],
        ),
        tool(
            "debug_pause",
            "Suspend all threads of the target VM, refresh the thread list and load the top stack frame.",
            debug.clone(),
            &[],
        ),
        tool(
            "debug_step_over",
            "Step over one source line from the paused location, pump events and refresh the stack. wait_ms defaults to 500.",
            merge(debug.clone(), json!({ "wait_ms": i("Time to wait for the step event.") })),
            &[],
        ),
        tool(
            "debug_step_into",
            "Step into the call at the paused location, pump events and refresh the stack.",
            merge(debug.clone(), json!({ "wait_ms": i("Time to wait for the step event.") })),
            &[],
        ),
        tool(
            "debug_step_out",
            "Step out of the current method, pump events and refresh the stack.",
            merge(debug.clone(), json!({ "wait_ms": i("Time to wait for the step event.") })),
            &[],
        ),
        tool(
            "debug_get_stack",
            "Return the call stack of the paused thread (or a selected thread_id/thread name), with class, method, file and line.",
            merge(debug.clone(), json!({ "thread_id": i("Thread id."), "thread": s("Thread name or numeric id."), "max_frames": i("Maximum frames."), "wait_ms": i("Time to pump events before reading.") })),
            &[],
        ),
        tool(
            "debug_get_variables",
            "Return local variables for a stack frame (default selected frame) using the JDWP variable table and value reads.",
            merge(debug.clone(), json!({ "frame": i("0-based stack frame index."), "refresh": b("Read values again instead of using the cache.") })),
            &[],
        ),
        // ---- plugins
        tool(
            "list_plugins",
            "List installed plugins, their enabled state, contributions and registry errors. Defaults to the per-user plugin folder; pass plugins_dir to inspect another folder.",
            plugin.clone(),
            &[],
        ),
        tool(
            "plugin_catalog",
            "List the built-in plugin catalog with installed state and whether each language server is on PATH.",
            json!({ "plugins_dir": s("Plugin directory."), "refresh": b("Force re-probing executables on PATH and in the managed tools folder.") }),
            &[],
        ),
        tool(
            "search_plugins",
            "Search the marketplace (built-in catalog plus the external RUSTUDIO_MARKETPLACE listing) by name, id, publisher or tag, with installed state.",
            merge(plugin.clone(), json!({ "query": s("Search text; empty lists everything.") })),
            &[],
        ),
        tool(
            "install_plugin",
            "Install one built-in catalog plugin manifest into the plugin folder.",
            merge(plugin.clone(), json!({ "id": s("Catalog plugin id.") })),
            &["id"],
        ),
        tool(
            "set_plugin_enabled",
            "Enable or disable an installed plugin by creating or removing its disabled marker.",
            merge(plugin.clone(), json!({ "id": s("Installed plugin id."), "enabled": b("True to enable, false to disable.") })),
            &["id", "enabled"],
        ),
        tool(
            "plugin_get_status",
            "Report real installation state for installed plugins: enabled, valid manifest, loaded in registry, catalog server present on PATH and verification fingerprint. Ready requires the server to be present and the plugin loaded.",
            merge(plugin.clone(), json!({ "id": s("Optional plugin id.") })),
            &[],
        ),
        tool(
            "plugin_verify",
            "Run a real verification for an installed catalog plugin (LSP initialize handshake in a temporary workspace or `--version` for CLI tools) and report evidence and fingerprint. Fails clearly if the plugin is missing, disabled or the server is unavailable.",
            merge(plugin.clone(), json!({ "id": s("Catalog plugin id.") })),
            &["id"],
        ),
        tool(
            "plugin_reload",
            "Reload the plugin registry from the plugin directory and return the refreshed plugins, servers, run configurations and errors.",
            plugin.clone(),
            &[],
        ),
        tool(
            "plugin_list_commands",
            "List contributed plugin commands and run configurations (key, label, command, requirements).",
            merge(plugin.clone(), json!({ "plugin": s("Optional plugin id filter.") })),
            &[],
        ),
        tool(
            "run_plugin",
            "Run a plugin-contributed run configuration (for example flutter, python, typescript, go, cargo, cmake) headlessly in the project root. Pass placeholder values such as device or vm_service in values.",
            merge(plugin.clone(), json!({ "key": s("Run configuration key from list_plugins."), "plugin": s("Optional plugin id when two plugins use the same key."), "values": { "type": "object", "additionalProperties": { "type": "string" } }, "timeout_secs": i("Timeout 1..600 seconds.") })),
            &["project", "key"],
        ),
        tool(
            "uninstall_plugin",
            "Uninstall an installed plugin (restoring plugin.external.toml when removing a native override).",
            merge(plugin.clone(), json!({ "id": s("Installed plugin id.") })),
            &["id"],
        ),
        tool(
            "install_plugin_package",
            "Verify checksums, check API compatibility, and install or update a plugin from a local .rstudio-plugin package file.",
            merge(plugin.clone(), json!({ "path": s("Path to a .rstudio-plugin file.") })),
            &["path"],
        ),
        tool(
            "install_plugin_dir",
            "Install or update a plugin from a local plugin directory containing plugin.toml.",
            merge(plugin.clone(), json!({ "path": s("Local plugin directory.") })),
            &["path"],
        ),
        tool(
            "plugin_validate",
            "Validate a local plugin directory or .rstudio-plugin package without installing it.",
            json!({ "path": s("Plugin directory or .rstudio-plugin package path.") }),
            &["path"],
        ),
        tool(
            "plugin_repos_list",
            "List configured custom plugin repositories and browse their compatible entries and available updates.",
            merge(plugin.clone(), json!({ "config_path": s("Optional path to plugin-repos.json.") })),
            &[],
        ),
        tool(
            "plugin_install_from_repo",
            "Install or update a plugin by id from a local custom plugin repository directory or catalog.json.",
            merge(plugin.clone(), json!({ "repo": s("Repository directory, catalog.json path, or file:// URL."), "id": s("Plugin id inside the repository.") })),
            &["repo", "id"],
        ),
        tool(
            "android_resource_lookup",
            "Look up Android resource declarations across modules and qualifiers (values, values-night, values-fr, etc.) for string/drawable/layout/id/color/style/dimen/bool/integer.",
            json!({ "project": s("Project root path."), "kind": s("Resource kind (default: string)."), "name": s("Resource identifier name.") }),
            &["project", "name"],
        ),
        tool(
            "android_resource_usages",
            "Find all R.<kind>.<name> and @<kind>/<name> usages across .kt, .java, and .xml files.",
            json!({ "project": s("Project root path."), "kind": s("Resource kind (default: string)."), "name": s("Resource identifier name.") }),
            &["project", "name"],
        ),
        tool(
            "android_resource_missing",
            "Detect dangling R.<kind>.<name> and @<kind>/<name> resource references with no declaration in the project.",
            json!({ "project": s("Project root path.") }),
            &["project"],
        ),
        tool(
            "android_compose_previews",
            "Discover @Composable and @Preview targets with annotation parameters, device size, and UI mode via source analysis (never fabricates compiled Compose renders).",
            json!({ "project": s("Project root path.") }),
            &["project"],
        ),
        tool(
            "android_project_modules",
            "Inspect Gradle multi-module layout, build types, product flavors, variants, assemble tasks, wrapper, and version catalog.",
            json!({ "project": s("Project root path.") }),
            &["project"],
        ),
    ];
    Value::Array(tools)
}
