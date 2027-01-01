//! JDWP debugger MCP tools built on the IDE's existing debugger model.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use super::state::*;
use super::tools_device::{adb_for, package_for_args, select_serial};

pub fn dispatch(
    state: &mut McpState,
    name: &str,
    args: &Value,
    _cancel: &AtomicBool,
) -> Option<ToolOut> {
    let result = match name {
        "debug_start" => debug_start(state, args),
        "debug_attach" => debug_attach(state, args),
        "debug_status" => debug_status(state, args),
        "debug_stop" => debug_stop(state, args),
        "debug_set_breakpoint" => debug_set_breakpoint(state, args),
        "debug_remove_breakpoint" => debug_remove_breakpoint(state, args),
        "debug_continue" => debug_continue(state, args),
        "debug_pause" => debug_pause(state, args),
        "debug_step_over" => debug_step(state, args, crate::debugger::StepKind::Over),
        "debug_step_into" => debug_step(state, args, crate::debugger::StepKind::Into),
        "debug_step_out" => debug_step(state, args, crate::debugger::StepKind::Out),
        "debug_get_stack" => debug_get_stack(state, args),
        "debug_get_variables" => debug_get_variables(state, args),
        _ => return None,
    };
    Some(result)
}

fn session_state_name(state: crate::debugger::SessionState) -> &'static str {
    use crate::debugger::SessionState;
    match state {
        SessionState::Disconnected => "disconnected",
        SessionState::Attaching => "attaching",
        SessionState::WaitingForVm => "waiting_for_vm",
        SessionState::Running => "running",
        SessionState::Paused => "paused",
        SessionState::Suspended => "suspended",
        SessionState::Stopping => "stopping",
        SessionState::Stopped => "stopped",
        SessionState::Failed => "failed",
    }
}

fn runtime_index(state: &McpState, args: &Value) -> Result<usize, ToolErr> {
    if let Some(id) = arg_str(args, "debug_id").or_else(|| arg_str(args, "session_id")) {
        return state
            .debug
            .sessions
            .iter()
            .position(|runtime| runtime.id == id)
            .ok_or((-32602, format!("unknown debug session: id {id}")));
    }
    if let Some(active) = &state.debug.active {
        if let Some(index) = state
            .debug
            .sessions
            .iter()
            .position(|runtime| &runtime.id == active)
        {
            return Ok(index);
        }
    }
    state
        .debug
        .sessions
        .len()
        .checked_sub(1)
        .ok_or((-32602, "no debug session; call debug_attach or debug_start first".to_string()))
}

fn breakpoint_state_json(breakpoint: &crate::debugger::Breakpoint) -> Value {
    use crate::debugger::BreakpointState;
    match &breakpoint.state {
        BreakpointState::Pending => json!("pending"),
        BreakpointState::Verified { .. } => json!("verified"),
        BreakpointState::Rejected => json!("rejected"),
    }
}

fn breakpoint_json(runtime: &DebugRuntime, breakpoint: &crate::debugger::Breakpoint) -> Value {
    let verified_line = match &breakpoint.state {
        crate::debugger::BreakpointState::Verified { line } => Some(*line),
        _ => None,
    };
    let shown = match &runtime.project {
        Some(root) => relative_display(root, &breakpoint.path),
        None => display_path(&breakpoint.path),
    };
    json!({
        "path": shown,
        "absolute_path": display_path(&breakpoint.path),
        "line": breakpoint.line,
        "request_id": breakpoint.request_id,
        "state": breakpoint_state_json(breakpoint),
        "verified_line": verified_line,
        "enabled": breakpoint.enabled,
        "condition": breakpoint.condition,
        "log_template": breakpoint.log_template,
    })
}

fn threads_json(runtime: &DebugRuntime) -> Vec<Value> {
    runtime
        .session
        .threads
        .iter()
        .enumerate()
        .map(|(index, thread)| {
            json!({
                "index": index,
                "id": thread.id,
                "name": thread.name,
                "suspended": thread.suspended,
                "selected": index == runtime.session.selected_thread,
            })
        })
        .collect()
}

fn frames_json(runtime: &DebugRuntime, max_frames: usize) -> Vec<Value> {
    runtime
        .session
        .frames
        .iter()
        .take(max_frames)
        .enumerate()
        .map(|(index, frame)| {
            json!({
                "index": index,
                "frame_id": frame.id,
                "class": frame.class,
                "method": frame.method,
                "file": frame.file,
                "line": frame.line,
                "selected": index == runtime.session.selected_frame,
            })
        })
        .collect()
}

fn variables_json(runtime: &DebugRuntime) -> Vec<Value> {
    runtime
        .session
        .variables
        .iter()
        .map(|variable| json!({"name": variable.name, "value": variable.value}))
        .collect()
}

fn runtime_detail_json(runtime: &DebugRuntime) -> Value {
    json!({
        "debug_id": runtime.id,
        "active": false,
        "state": session_state_name(runtime.session.state),
        "paused": runtime.session.is_paused() || runtime.session.paused_thread.is_some(),
        "stepping": runtime.session.is_stepping(),
        "paused_thread": runtime.session.paused_thread,
        "selected_thread": runtime.session.selected_thread,
        "selected_frame": runtime.session.selected_frame,
        "threads": threads_json(runtime),
        "frames": frames_json(runtime, 100),
        "variables": variables_json(runtime),
        "breakpoints": runtime.session.breakpoints.iter().map(|breakpoint| breakpoint_json(runtime, breakpoint)).collect::<Vec<_>>(),
        "vm_summary": runtime.vm_summary,
        "serial": runtime.serial,
        "package": runtime.package,
        "pid": runtime.pid,
        "port": runtime.port,
        "host_port": runtime.host_port,
        "id_size": runtime.id_size,
        "started_ms": runtime.started_ms,
        "project": runtime.project.as_ref().map(|p| display_path(p)),
    })
}

fn events_json(events: &[crate::debugger_client::DebugEvent]) -> Vec<Value> {
    use crate::debugger_client::DebugEvent;
    events
        .iter()
        .map(|event| match event {
            DebugEvent::BreakpointHit { thread, location } => json!({
                "type": "breakpoint",
                "thread_id": thread,
                "class_id": location.class_id,
                "method_id": location.method_id,
                "index": location.index,
            }),
            DebugEvent::StepCompleted { thread } => {
                json!({"type": "step", "thread_id": thread})
            }
            DebugEvent::VmDeath => json!({"type": "vm_death"}),
            DebugEvent::VmStarted => json!({"type": "vm_started"}),
            DebugEvent::ClassPrepare { thread, class } => {
                json!({"type": "class_prepare", "thread_id": thread, "class": class})
            }
            DebugEvent::Unknown => json!({"type": "unknown"}),
        })
        .collect()
}

fn status_outcome(state: &McpState, index: usize, text_prefix: &str, events: Vec<Value>) -> Outcome {
    let runtime = &state.debug.sessions[index];
    let mut detail = runtime_detail_json(runtime);
    if let Some(object) = detail.as_object_mut() {
        object.insert(
            "active".to_string(),
            json!(state.debug.active.as_deref() == Some(runtime.id.as_str())),
        );
    }
    let mut text = format!(
        "{text_prefix}session {} ({}) vm: {}\nstate: {}\n",
        runtime.id,
        session_state_name(runtime.session.state),
        runtime.vm_summary,
        session_state_name(runtime.session.state)
    );
    text.push_str(&format!(
        "threads: {}, frames: {}, breakpoints: {}, variables: {}\n",
        runtime.session.threads.len(),
        runtime.session.frames.len(),
        runtime.session.breakpoints.len(),
        runtime.session.variables.len()
    ));
    for breakpoint in runtime.session.breakpoints.iter() {
        let state_text = match &breakpoint.state {
            crate::debugger::BreakpointState::Verified { line } => format!("verified line {line}"),
            crate::debugger::BreakpointState::Pending => "pending".to_string(),
            crate::debugger::BreakpointState::Rejected => "rejected".to_string(),
        };
        text.push_str(&format!(
            "breakpoint {}:{} [{}] request {:?}\n",
            match &runtime.project {
                Some(root) => relative_display(root, &breakpoint.path),
                None => display_path(&breakpoint.path),
            },
            breakpoint.line,
            state_text,
            breakpoint.request_id
        ));
    }
    let structured = json!({
        "available": true,
        "active_debug_id": state.debug.active,
        "session": detail,
        "events": events,
        "sessions": state.debug.sessions.iter().map(|runtime| json!({
            "debug_id": runtime.id,
            "state": session_state_name(runtime.session.state),
            "vm_summary": runtime.vm_summary,
            "serial": runtime.serial,
            "package": runtime.package,
            "pid": runtime.pid,
        })).collect::<Vec<_>>(),
    });
    Outcome::ok(text, structured)
}

// ------------------------------------------------------------- transport

fn configure_client(
    client: &mut crate::debugger_client::DebuggerClient<crate::jdwp_transport::TcpTransport>,
) -> Result<(String, usize), String> {
    client.handshake()?;
    let version = client.execute(1, 1, &[])?;
    let mut reader = crate::jdwp::Reader::new(&version);
    let description = reader.string()?;
    let _major = reader.u4()?;
    let _minor = reader.u4()?;
    let vm_version = reader.string()?;
    let vm_name = reader.string()?;
    let vm_summary = format!("{vm_name} {vm_version} ({description})");
    let sizes = client.execute(1, 7, &[])?;
    let mut sizes_reader = crate::jdwp::Reader::new(&sizes);
    let _field = sizes_reader.u4()?;
    let _method = sizes_reader.u4()?;
    let object_id = sizes_reader.u4()?;
    let _reference = sizes_reader.u4()?;
    let _frame = sizes_reader.u4()?;
    let id_size = if object_id == 4 { 4 } else { 8 };
    Ok((vm_summary, id_size))
}

fn free_local_port() -> Result<u16, ToolErr> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| (-32603, format!("could not reserve a local port: {error}")))?;
    let port = listener
        .local_addr()
        .map_err(|error| (-32603, format!("could not read the reserved port: {error}")))?
        .port();
    Ok(port)
}

#[allow(clippy::too_many_arguments)]
fn push_runtime(
    state: &mut McpState,
    mut client: crate::debugger_client::DebuggerClient<crate::jdwp_transport::TcpTransport>,
    vm_summary: String,
    id_size: usize,
    serial: String,
    package: String,
    pid: u32,
    adb: PathBuf,
    port: u16,
    host_port: bool,
    owns_forward: bool,
    project: Option<PathBuf>,
) -> (usize, usize, Option<u32>, String) {
    state.debug.next += 1;
    let id = format!("debug{}", state.debug.next);
    let mut session = crate::debugger::DebugSession::new();
    session.begin_session(crate::debugger::SessionState::Running);
    let class_prepare_request = client.set_class_prepare_request(None).ok();
    let runtime = DebugRuntime {
        id: id.clone(),
        project,
        serial,
        package,
        pid,
        adb,
        port,
        host_port,
        owns_forward,
        client: Some(client),
        session,
        id_size,
        vm_summary,
        started_ms: now_ms(),
        frame_details: Vec::new(),
        class_prepare_request,
    };
    state.debug.sessions.push(runtime);
    let index = state.debug.sessions.len() - 1;
    state.debug.active = Some(id.clone());
    let class_prepare = state.debug.sessions[index].class_prepare_request;
    (index, state.debug.next as usize, class_prepare, id)
}

fn attach_outcome(state: &McpState, index: usize, note: &str) -> Outcome {
    let runtime = &state.debug.sessions[index];
    let mut structured = runtime_detail_json(runtime);
    if let Some(object) = structured.as_object_mut() {
        object.insert("attached".to_string(), json!(true));
        object.insert(
            "active".to_string(),
            json!(state.debug.active.as_deref() == Some(runtime.id.as_str())),
        );
        if !note.is_empty() {
            object.insert("note".to_string(), json!(note));
        }
    }
    let text = format!(
        "attached: {} (session {}, pid {}, {})\n",
        runtime.vm_summary, runtime.id, runtime.pid, runtime.serial
    );
    Outcome::ok(text, structured)
}

fn debug_attach(state: &mut McpState, args: &Value) -> ToolOut {
    if let Some(address) = arg_str(args, "address") {
        let mut client = crate::debugger_client::DebuggerClient::new(
            crate::jdwp_transport::TcpTransport::connect(&address)
                .map_err(|error| (-32603, error))?,
        );
        let (vm_summary, id_size) =
            configure_client(&mut client).map_err(|error| (-32603, error))?;
        let package = arg_str(args, "package").unwrap_or_else(|| "unknown".to_string());
        let pid = opt_u64(args, "pid", 0)? as u32;
        let port = address
            .rsplit_once(':')
            .and_then(|(_, port)| port.parse::<u16>().ok())
            .unwrap_or(0);
        let project = if args.get("project").is_some_and(|value| !value.is_null()) {
            Some(project_from_args(args)?)
        } else {
            None
        };
        let serial = arg_str(args, "serial").unwrap_or_else(|| "direct".to_string());
        let (index, _, _, _) = push_runtime(
            state,
            client,
            vm_summary,
            id_size,
            serial,
            package,
            pid,
            PathBuf::new(),
            port,
            true,
            false,
            project,
        );
        return Ok(attach_outcome(state, index, "direct JDWP TCP connection"));
    }
    let adb = adb_for(args)?;
    let serial = select_serial(&adb, args)?;
    let package = package_for_args(state, args)?;
    let pid = crate::adb::pid_of(&adb, &serial, &package)
        .map_err(|error| (-32603, error))?
        .ok_or((
            -32603,
            format!("{package} is not running on {serial}; launch it first with app_launch or debug_start"),
        ))?;
    let requested_port = opt_u64(args, "port", 0)?;
    if requested_port > u16::MAX as u64 {
        return Err((-32602, "port must be between 1 and 65535".to_string()));
    }
    let port = if requested_port == 0 {
        free_local_port()?
    } else {
        requested_port as u16
    };
    if let Err(error) = crate::adb::forward(&adb, &serial, port, &format!("jdwp:{pid}")) {
        return Err((-32603, error));
    }
    let mut client = match crate::jdwp_transport::TcpTransport::connect(&format!("127.0.0.1:{port}")) {
        Ok(transport) => crate::debugger_client::DebuggerClient::new(transport),
        Err(error) => {
            let _ = crate::adb::forward_remove(&adb, &serial, port);
            return Err((-32603, error));
        }
    };
    let (vm_summary, id_size) = match configure_client(&mut client) {
        Ok(configured) => configured,
        Err(error) => {
            let _ = crate::adb::forward_remove(&adb, &serial, port);
            return Err((
                -32603,
                format!("JDWP attach to {package} (pid {pid}) failed: {error}"),
            ));
        }
    };
    let project = if args.get("project").is_some_and(|value| !value.is_null()) {
        Some(project_from_args(args)?)
    } else if args.get("workspace").is_some_and(|value| !value.is_null()) {
        let workspace = state.ensure_workspace(args)?;
        Some(state.workspaces[workspace].root.clone())
    } else {
        None
    };
    let (index, _, _, _) = push_runtime(
        state,
        client,
        vm_summary,
        id_size,
        serial,
        package,
        pid,
        adb,
        port,
        false,
        true,
        project,
    );
    Ok(attach_outcome(state, index, ""))
}

fn debug_start(state: &mut McpState, args: &Value) -> ToolOut {
    let adb = adb_for(args)?;
    let serial = select_serial(&adb, args)?;
    let package = package_for_args(state, args)?;
    let component = crate::adb::resolve_launcher(&adb, &serial, &package)
        .map_err(|error| (-32603, error))?;
    let output = crate::adb::shell(&adb, &serial, &format!("am start -D -n {component}"))
        .map_err(|error| (-32603, error))?;
    let lower = output.to_ascii_lowercase();
    if lower.contains("error:") || lower.contains("exception") {
        return Err((
            -32603,
            format!("could not start {component} in debug mode: {}", output.trim()),
        ));
    }
    let timeout_ms = opt_u64(args, "timeout_ms", 5000)?.min(60_000);
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let pid = loop {
        if let Ok(Some(pid)) = crate::adb::pid_of(&adb, &serial, &package) {
            break pid;
        }
        if Instant::now() >= deadline {
            return Err((
                -32603,
                format!(
                    "{package} did not report a pid on {serial} within {timeout_ms} ms after starting in debug mode"
                ),
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let port = free_local_port()?;
    crate::adb::forward(&adb, &serial, port, &format!("jdwp:{pid}"))
        .map_err(|error| (-32603, error))?;
    let mut client =
        match crate::jdwp_transport::TcpTransport::connect(&format!("127.0.0.1:{port}")) {
            Ok(transport) => crate::debugger_client::DebuggerClient::new(transport),
            Err(error) => {
                let _ = crate::adb::forward_remove(&adb, &serial, port);
                return Err((-32603, error));
            }
        };
    let (vm_summary, id_size) = match configure_client(&mut client) {
        Ok(configured) => configured,
        Err(error) => {
            let _ = crate::adb::forward_remove(&adb, &serial, port);
            return Err((-32603, format!("JDWP attach failed: {error}")));
        }
    };
    let project = if args.get("project").is_some_and(|value| !value.is_null()) {
        Some(project_from_args(args)?)
    } else {
        None
    };
    let (index, _, _, _) = push_runtime(
        state,
        client,
        vm_summary,
        id_size,
        serial,
        package,
        pid,
        adb,
        port,
        false,
        true,
        project,
    );
    Ok(attach_outcome(
        state,
        index,
        &format!("started {component} with -D and attached"),
    ))
}

// --------------------------------------------------------------- events

fn apply_debug_event(runtime: &mut DebugRuntime, event: &crate::debugger_client::DebugEvent) -> Result<(), String> {
    use crate::debugger_client::DebugEvent;
    match event {
        DebugEvent::BreakpointHit { .. } | DebugEvent::StepCompleted { .. } => {
            let commands = runtime.session.on_event(event, runtime.id_size);
            let mut frames_payload: Option<Vec<u8>> = None;
            if let Some(client) = runtime.client.as_mut() {
                for command in commands {
                    let reply =
                        client.execute(command.command_set, command.command, &command.data)?;
                    if command.command_set == 11 && command.command == 6 {
                        frames_payload = Some(reply);
                    }
                }
                let threads_command = crate::debugger::all_threads();
                if let Ok(reply) = client.execute(
                    threads_command.command_set,
                    threads_command.command,
                    &threads_command.data,
                ) {
                    runtime.session.apply_threads(&reply, runtime.id_size);
                }
            }
            if let Some(paused) = runtime.session.paused_thread {
                if let Some(position) = runtime
                    .session
                    .threads
                    .iter()
                    .position(|thread| thread.id == paused)
                {
                    runtime.session.selected_thread = position;
                }
            }
            if let Some(payload) = frames_payload {
                load_frames_into_runtime(runtime, &payload)?;
            }
            if matches!(event, DebugEvent::StepCompleted { .. }) {
                if let Some(request_id) = runtime.session.step_request_id.take() {
                    if let Some(client) = runtime.client.as_mut() {
                        let _ = client.clear_event_request(
                            crate::debugger_client::EVENT_SINGLE_STEP,
                            request_id,
                        );
                    }
                }
            }
        }
        DebugEvent::ClassPrepare { class, .. } => {
            let _ = bind_pending_for_class(runtime, class);
        }
        DebugEvent::VmDeath => {
            let _ = runtime.session.on_event(event, runtime.id_size);
        }
        _ => {
            let _ = runtime.session.on_event(event, runtime.id_size);
        }
    }
    Ok(())
}

fn pump_events(
    runtime: &mut DebugRuntime,
    wait: Duration,
) -> Result<Vec<crate::debugger_client::DebugEvent>, String> {
    let mut events = Vec::new();
    let deadline = Instant::now() + wait;
    loop {
        let remaining = if wait.is_zero() {
            Duration::from_millis(1)
        } else {
            deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1))
        };
        let timeout = if events.is_empty() {
            remaining.min(Duration::from_millis(50))
        } else {
            Duration::from_millis(5).min(remaining)
        };
        let result = {
            let Some(client) = runtime.client.as_mut() else {
                break;
            };
            client.try_next_debug_event(runtime.id_size, timeout)
        };
        match result {
            Ok(Some(event)) => {
                apply_debug_event(runtime, &event)?;
                events.push(event);
                if events.len() >= 100 || Instant::now() >= deadline {
                    break;
                }
            }
            Ok(None) => break,
            Err(error) => {
                if error.contains("timed reads are not supported") {
                    break;
                }
                runtime
                    .session
                    .set_state(crate::debugger::SessionState::Failed);
                runtime.vm_summary = format!("{} (connection lost: {error})", runtime.vm_summary);
                return Err(error);
            }
        }
    }
    Ok(events)
}

// ---------------------------------------------------------------- frames

fn parse_frame_refs(payload: &[u8], id_size: usize) -> Vec<FrameRef> {
    let mut reader = crate::jdwp::Reader::new(payload);
    let Ok(count) = reader.u4() else {
        return Vec::new();
    };
    let mut frames = Vec::new();
    for _ in 0..count {
        let Ok(frame_id) = reader.id(id_size) else {
            break;
        };
        let Ok(_type_tag) = reader.u1() else {
            break;
        };
        let Ok(class_id) = reader.id(id_size) else {
            break;
        };
        let Ok(method_id) = reader.id(id_size) else {
            break;
        };
        let Ok(index) = reader.u8() else {
            break;
        };
        frames.push(FrameRef {
            frame_id,
            class_id,
            method_id,
            index,
        });
    }
    frames
}

fn load_frames_into_runtime(runtime: &mut DebugRuntime, payload: &[u8]) -> Result<(), String> {
    let references = parse_frame_refs(payload, runtime.id_size);
    let id_size = runtime.id_size;
    let mut frames = Vec::with_capacity(references.len());
    let mut method_cache: HashMap<u64, Vec<crate::debugger_client::MethodInfo>> = HashMap::new();
    if let Some(client) = runtime.client.as_mut() {
        for reference in &references {
            let methods = match method_cache.get(&reference.class_id) {
                Some(methods) => methods.clone(),
                None => {
                    let fetched = client
                        .methods(reference.class_id, id_size)
                        .unwrap_or_default();
                    method_cache.insert(reference.class_id, fetched.clone());
                    fetched
                }
            };
            let method_name = methods
                .iter()
                .find(|method| method.id == reference.method_id)
                .map(|method| method.name.clone())
                .unwrap_or_else(|| format!("method #{}", reference.method_id));
            let file = client
                .source_file(reference.class_id, id_size)
                .ok()
                .filter(|file| !file.is_empty());
            let line = client
                .line_table(reference.class_id, reference.method_id, id_size)
                .ok()
                .and_then(|table| {
                    crate::debugger_client::line_for_index(&table, reference.index)
                })
                .map(|line| line as usize);
            frames.push(crate::debugger::StackFrame {
                id: reference.frame_id,
                class: format!("class #{}", reference.class_id),
                method: method_name,
                file,
                line,
            });
        }
    }
    runtime.session.frames = frames;
    runtime.session.selected_frame = 0;
    runtime.session.variables.clear();
    runtime.frame_details = references;
    Ok(())
}

fn request_frames_for_thread(runtime: &mut DebugRuntime, thread_id: u64) -> Result<usize, String> {
    let id_size = runtime.id_size;
    let Some(client) = runtime.client.as_mut() else {
        return Err("debug session is not connected".to_string());
    };
    let command = crate::debugger::frames(thread_id, 0, u32::MAX, id_size);
    let reply = client.execute(command.command_set, command.command, &command.data)?;
    load_frames_into_runtime(runtime, &reply)?;
    Ok(runtime.session.frames.len())
}

// ----------------------------------------------------------- breakpoints

fn class_name_for_source(path: &Path) -> Result<String, String> {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| format!("invalid source file path: {}", path.display()))?;
    let text = read_text_file(path).unwrap_or_default();
    let package = text
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("package "))
        .map(|rest| rest.trim().trim_end_matches(';').trim().to_string())
        .filter(|package| {
            !package.is_empty()
                && package
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
        });
    Ok(match package {
        Some(package) => format!("{package}.{stem}"),
        None => stem.to_string(),
    })
}

enum BreakpointAttempt {
    Set {
        request_id: u32,
        class_name: String,
    },
    ClassNotLoaded {
        class_name: String,
    },
    LineNotFound {
        class_name: String,
    },
}

fn try_set_breakpoint(
    client: &mut crate::debugger_client::DebuggerClient<crate::jdwp_transport::TcpTransport>,
    id_size: usize,
    path: &Path,
    line: usize,
) -> Result<BreakpointAttempt, String> {
    let class_name = class_name_for_source(path)?;
    let signature = crate::debugger::jni_signature(&class_name);
    let classes = client.classes_by_signature(&signature, id_size)?;
    let Some(&class_id) = classes.first() else {
        return Ok(BreakpointAttempt::ClassNotLoaded { class_name });
    };
    let methods = client.methods(class_id, id_size)?;
    for method in methods {
        let Ok(table) = client.line_table(class_id, method.id, id_size) else {
            continue;
        };
        if let Some((index, _source_line)) = table
            .iter()
            .find(|(_, source_line)| *source_line as usize == line)
        {
            let index = *index;
            let request_id = client.set_breakpoint_request(class_id, method.id, index, id_size)?;
            return Ok(BreakpointAttempt::Set {
                request_id,
                class_name,
            });
        }
    }
    Ok(BreakpointAttempt::LineNotFound { class_name })
}

fn bind_pending_for_class(runtime: &mut DebugRuntime, signature: &str) -> Result<Vec<String>, String> {
    let pending: Vec<(usize, PathBuf, usize)> = runtime
        .session
        .breakpoints
        .iter()
        .enumerate()
        .filter(|(_, breakpoint)| {
            breakpoint.state == crate::debugger::BreakpointState::Pending
                && breakpoint.enabled
                && !breakpoint.muted
        })
        .map(|(index, breakpoint)| (index, breakpoint.path.clone(), breakpoint.line))
        .collect();
    if pending.is_empty() {
        return Ok(Vec::new());
    }
    let id_size = runtime.id_size;
    let signature_body = signature.trim_start_matches('L').trim_end_matches(';');
    let mut bound = Vec::new();
    for (index, path, line) in pending {
        let Ok(class_name) = class_name_for_source(&path) else {
            continue;
        };
        let expected = crate::debugger::jni_signature(&class_name);
        let expected_body = expected.trim_start_matches('L').trim_end_matches(';');
        if !(signature_body == expected_body
            || signature_body.starts_with(&format!("{expected_body}$")))
        {
            continue;
        }
        let Some(client) = runtime.client.as_mut() else {
            break;
        };
        let classes = client.classes_by_signature(signature, id_size)?;
        let Some(&class_id) = classes.first() else {
            continue;
        };
        let Ok(methods) = client.methods(class_id, id_size) else {
            continue;
        };
        let mut found = None;
        for method in methods {
            if let Ok(table) = client.line_table(class_id, method.id, id_size) {
                if let Some((code_index, _)) = table
                    .iter()
                    .find(|(_, source_line)| *source_line as usize == line)
                {
                    found = Some((method.id, *code_index));
                    break;
                }
            }
        }
        if let Some((method_id, code_index)) = found {
            let request_id = client.set_breakpoint_request(class_id, method_id, code_index, id_size)?;
            let breakpoint = &mut runtime.session.breakpoints[index];
            breakpoint.request_id = Some(request_id);
            breakpoint.state = crate::debugger::BreakpointState::Verified { line };
            bound.push(format!("{}:{line}", display_path(&path)));
        }
    }
    Ok(bound)
}

fn breakpoint_path(args: &Value, runtime: &DebugRuntime) -> Result<PathBuf, ToolErr> {
    let requested = req_str(args, "path")?;
    if args.get("project").is_some_and(|value| !value.is_null()) {
        let root = project_from_args(args)?;
        return resolve_in_project(&root, &requested);
    }
    let raw = PathBuf::from(&requested);
    if raw.is_absolute() {
        if !raw.is_file() {
            return Err((-32603, format!("source file not found: {requested}")));
        }
        return Ok(raw);
    }
    if let Some(root) = &runtime.project {
        return resolve_in_project(root, &requested);
    }
    let cwd = std::env::current_dir()
        .map_err(|error| (-32603, format!("could not resolve current directory: {error}")))?;
    resolve_in_project(&cwd, &requested)
}

fn debug_set_breakpoint(state: &mut McpState, args: &Value) -> ToolOut {
    let index = runtime_index(state, args)?;
    let _ = pump_events(&mut state.debug.sessions[index], Duration::from_millis(5));
    let path = {
        let runtime = &state.debug.sessions[index];
        breakpoint_path(args, runtime)?
    };
    let line = req_u64(args, "line")?;
    if line == 0 {
        return Err((-32602, "line must be 1 or greater".to_string()));
    }
    let line = line as usize;
    if let Some(condition) = arg_str(args, "condition").filter(|condition| !condition.trim().is_empty()) {
        return Err((
            -32602,
            format!(
                "conditional breakpoints are not supported through MCP yet (condition `{condition}` was not set)"
            ),
        ));
    }
    let key = normalize_key(&path);
    let existing = state.debug.sessions[index]
        .session
        .breakpoints
        .iter()
        .position(|breakpoint| normalize_key(&breakpoint.path) == key && breakpoint.line == line);
    if let Some(position) = existing {
        let breakpoint = &state.debug.sessions[index].session.breakpoints[position];
        if let Some(request_id) = breakpoint.request_id {
            let runtime = &state.debug.sessions[index];
            return Ok(Outcome::ok(
                format!(
                    "breakpoint already set at {}:{line} (request {request_id})\n",
                    relative_display(
                        runtime.project.as_deref().unwrap_or_else(|| Path::new("")),
                        &path
                    )
                ),
                json!({
                    "verified": true,
                    "state": "verified",
                    "request_id": request_id,
                    "path": display_path(&path),
                    "line": line,
                    "already_set": true,
                }),
            ));
        }
    }
    let id_size = state.debug.sessions[index].id_size;
    let attempt = {
        let Some(client) = state.debug.sessions[index].client.as_mut() else {
            return Err((-32603, "debug session is not connected".to_string()));
        };
        try_set_breakpoint(client, id_size, &path, line).map_err(|error| {
            (
                -32603,
                format!("could not set breakpoint: {error}"),
            )
        })?
    };
    match attempt {
        BreakpointAttempt::Set {
            request_id,
            class_name,
        } => {
            let runtime = &mut state.debug.sessions[index];
            let breakpoint = crate::debugger::Breakpoint {
                path: path.clone(),
                line,
                request_id: Some(request_id),
                state: crate::debugger::BreakpointState::Verified { line },
                condition: None,
                expression_id: None,
                log_template: None,
                enabled: true,
                muted: false,
                message: None,
            };
            if let Some(position) = existing {
                runtime.session.breakpoints[position] = breakpoint;
            } else {
                runtime.session.breakpoints.push(breakpoint);
            }
            Ok(Outcome::ok(
                format!(
                    "breakpoint set at {}:{line} in {class_name} (request {request_id})\n",
                    display_path(&path)
                ),
                json!({
                    "verified": true,
                    "state": "verified",
                    "request_id": request_id,
                    "path": display_path(&path),
                    "line": line,
                    "class": class_name,
                }),
            ))
        }
        BreakpointAttempt::ClassNotLoaded { class_name } => {
            let runtime = &mut state.debug.sessions[index];
            let breakpoint = crate::debugger::Breakpoint {
                path: path.clone(),
                line,
                request_id: None,
                state: crate::debugger::BreakpointState::Pending,
                condition: None,
                expression_id: None,
                log_template: None,
                enabled: true,
                muted: false,
                message: Some(format!("class {class_name} is not loaded yet")),
            };
            if let Some(position) = existing {
                runtime.session.breakpoints[position] = breakpoint;
            } else {
                runtime.session.breakpoints.push(breakpoint);
            }
            if runtime.class_prepare_request.is_none() {
                if let Some(client) = runtime.client.as_mut() {
                    runtime.class_prepare_request = client.set_class_prepare_request(None).ok();
                }
            }
            Ok(Outcome::ok(
                format!(
                    "breakpoint pending at {}:{line}: class {class_name} is not loaded yet\n",
                    display_path(&path)
                ),
                json!({
                    "verified": false,
                    "state": "pending",
                    "request_id": null,
                    "path": display_path(&path),
                    "line": line,
                    "class": class_name,
                    "reason": "class is not loaded in the target VM; it will bind when the class loads",
                    "class_prepare_request": runtime.class_prepare_request,
                }),
            ))
        }
        BreakpointAttempt::LineNotFound { class_name } => Err((
            -32602,
            format!("no executable code at line {line} in class {class_name}"),
        )),
    }
}

fn debug_remove_breakpoint(state: &mut McpState, args: &Value) -> ToolOut {
    let index = runtime_index(state, args)?;
    let position = if let Some(request_id) = args.get("request_id").and_then(Value::as_u64) {
        state.debug.sessions[index]
            .session
            .breakpoints
            .iter()
            .position(|breakpoint| breakpoint.request_id == Some(request_id as u32))
            .ok_or((
                -32602,
                format!("unknown breakpoint request id: {request_id}"),
            ))?
    } else {
        let path = {
            let runtime = &state.debug.sessions[index];
            breakpoint_path(args, runtime)?
        };
        let line = req_u64(args, "line")?;
        if line == 0 {
            return Err((-32602, "line must be 1 or greater".to_string()));
        }
        let line = line as usize;
        let key = normalize_key(&path);
        state.debug.sessions[index]
            .session
            .breakpoints
            .iter()
            .position(|breakpoint| normalize_key(&breakpoint.path) == key && breakpoint.line == line)
            .ok_or((
                -32602,
                format!("no breakpoint at {}:{line}", display_path(&path)),
            ))?
    };
    let (request_id, path_display, line) = {
        let breakpoint = &state.debug.sessions[index].session.breakpoints[position];
        (
            breakpoint.request_id,
            display_path(&breakpoint.path),
            breakpoint.line,
        )
    };
    if let Some(request_id) = request_id {
        let Some(client) = state.debug.sessions[index].client.as_mut() else {
            return Err((-32603, "debug session is not connected".to_string()));
        };
        client
            .clear_event_request(crate::debugger_client::EVENT_BREAKPOINT, request_id)
            .map_err(|error| {
                (
                    -32603,
                    format!("could not clear breakpoint request {request_id}: {error}"),
                )
            })?;
    }
    state.debug.sessions[index]
        .session
        .breakpoints
        .remove(position);
    Ok(Outcome::ok(
        format!("removed breakpoint {path_display}:{line}\n"),
        json!({
            "removed": true,
            "request_id": request_id,
            "path": path_display,
            "line": line,
        }),
    ))
}

// ------------------------------------------------------ stepping/control

fn debug_status(state: &mut McpState, args: &Value) -> ToolOut {
    let named = arg_str(args, "debug_id")
        .or_else(|| arg_str(args, "session_id"))
        .is_some();
    if state.debug.sessions.is_empty() && !named {
        return Ok(Outcome::ok(
            "no debug sessions\n",
            json!({"available": false, "sessions": [], "active_debug_id": null}),
        ));
    }
    let index = match runtime_index(state, args) {
        Ok(index) => index,
        Err(error) => return Err(error),
    };
    let events = match pump_events(&mut state.debug.sessions[index], Duration::from_millis(10)) {
        Ok(events) => events,
        Err(error) => Vec::new(),
    };
    Ok(status_outcome(
        state,
        index,
        "",
        events_json(&events),
    ))
}

fn debug_stop(state: &mut McpState, args: &Value) -> ToolOut {
    let index = runtime_index(state, args)?;
    let mut runtime = state.debug.sessions.remove(index);
    let mut notes: Vec<String> = Vec::new();
    if let Some(mut client) = runtime.client.take() {
        if let Some(request_id) = runtime.class_prepare_request.take() {
            let _ = client.clear_event_request(
                crate::debugger_client::EVENT_CLASS_PREPARE,
                request_id,
            );
        }
        for command in runtime.session.stop() {
            let _ = client.execute(command.command_set, command.command, &command.data);
        }
    }
    if runtime.owns_forward && !runtime.host_port && !runtime.adb.as_os_str().is_empty() {
        if let Err(error) = crate::adb::forward_remove(&runtime.adb, &runtime.serial, runtime.port) {
            notes.push(format!("could not remove adb forward: {error}"));
        }
    }
    if state.debug.active.as_deref() == Some(runtime.id.as_str()) {
        state.debug.active = state.debug.sessions.last().map(|runtime| runtime.id.clone());
    }
    let mut text = format!("stopped debug session {}\n", runtime.id);
    for note in &notes {
        text.push_str(&format!("note: {note}\n"));
    }
    Ok(Outcome::ok(
        text,
        json!({
            "debug_id": runtime.id,
            "stopped": true,
            "active_debug_id": state.debug.active,
            "notes": notes,
        }),
    ))
}

fn debug_continue(state: &mut McpState, args: &Value) -> ToolOut {
    let index = runtime_index(state, args)?;
    let _ = pump_events(&mut state.debug.sessions[index], Duration::from_millis(5));
    let wait_ms = opt_u64(args, "wait_ms", 0)?.min(5000);
    let runtime = &mut state.debug.sessions[index];
    let mut note = String::new();
    if runtime.session.is_paused() && runtime.session.paused_thread.is_some() {
        let Some(command) = runtime.session.resume(runtime.id_size) else {
            return Err((-32603, "debug session is not paused".to_string()));
        };
        let Some(client) = runtime.client.as_mut() else {
            return Err((-32603, "debug session is not connected".to_string()));
        };
        client
            .execute(command.command_set, command.command, &command.data)
            .map_err(|error| (-32603, format!("continue failed: {error}")))?;
        note = "resumed paused thread".to_string();
    } else if runtime.session.state == crate::debugger::SessionState::Suspended {
        let Some(client) = runtime.client.as_mut() else {
            return Err((-32603, "debug session is not connected".to_string()));
        };
        client
            .execute(1, 9, &[])
            .map_err(|error| (-32603, format!("continue failed: {error}")))?;
        runtime
            .session
            .set_state(crate::debugger::SessionState::Running);
        runtime.session.paused_thread = None;
        runtime.session.frames.clear();
        runtime.frame_details.clear();
        note = "resumed the VM".to_string();
    } else if runtime.session.state == crate::debugger::SessionState::Running {
        note = "debug session is already running".to_string();
    } else {
        return Err((
            -32603,
            format!(
                "cannot continue while the debug session is {}",
                session_state_name(runtime.session.state)
            ),
        ));
    }
    let events = pump_events(runtime, Duration::from_millis(wait_ms))
        .map_err(|error| (-32603, error))?;
    let events = events_json(&events);
    let mut outcome = status_outcome(
        state,
        index,
        &format!("{note}\n"),
        events.clone(),
    );
    if let Some(object) = outcome.structured.as_object_mut() {
        object.insert("resumed".to_string(), json!(note != "debug session is already running"));
        object.insert("note".to_string(), json!(note));
        object.insert("events".to_string(), json!(events));
    }
    Ok(outcome)
}

fn debug_pause(state: &mut McpState, args: &Value) -> ToolOut {
    let index = runtime_index(state, args)?;
    let _ = pump_events(&mut state.debug.sessions[index], Duration::from_millis(5));
    {
        let runtime = &state.debug.sessions[index];
        if runtime.session.is_paused() {
            return Ok(status_outcome(
                state,
                index,
                "session is already paused\n",
                Vec::new(),
            ));
        }
        if runtime.client.is_none() {
            return Err((-32603, "debug session is not connected".to_string()));
        }
    }
    let thread_id = {
        let runtime = &mut state.debug.sessions[index];
        let id_size = runtime.id_size;
        let Some(client) = runtime.client.as_mut() else {
            return Err((-32603, "debug session is not connected".to_string()));
        };
        client
            .execute(1, 8, &[])
            .map_err(|error| (-32603, format!("pause failed: {error}")))?;
        if let Ok(reply) = client.execute(1, 4, &[]) {
            runtime.session.apply_threads(&reply, id_size);
        }
        runtime
            .session
            .set_state(crate::debugger::SessionState::Suspended);
        let thread_id = runtime
            .session
            .threads
            .get(runtime.session.selected_thread)
            .map(|thread| thread.id);
        if let Some(thread_id) = thread_id {
            runtime.session.on_paused(thread_id);
        }
        thread_id
    };
    if let Some(thread_id) = thread_id {
        let _ = request_frames_for_thread(&mut state.debug.sessions[index], thread_id);
    }
    Ok(status_outcome(
        state,
        index,
        "paused the VM\n",
        Vec::new(),
    ))
}

fn debug_step(
    state: &mut McpState,
    args: &Value,
    kind: crate::debugger::StepKind,
) -> ToolOut {
    let index = runtime_index(state, args)?;
    let _ = pump_events(&mut state.debug.sessions[index], Duration::from_millis(5));
    let wait_ms = opt_u64(args, "wait_ms", 500)?.min(5000);
    let runtime = &mut state.debug.sessions[index];
    if !runtime.session.is_paused() || runtime.session.paused_thread.is_none() {
        return Err((
            -32602,
            format!(
                "debug session is not paused (state: {}); pause or hit a breakpoint before stepping",
                session_state_name(runtime.session.state)
            ),
        ));
    }
    let thread_id = runtime.session.paused_thread.expect("checked above");
    let id_size = runtime.id_size;
    if let Some(previous) = runtime.session.step_request_id.take() {
        if let Some(client) = runtime.client.as_mut() {
            let _ = client.clear_event_request(
                crate::debugger_client::EVENT_SINGLE_STEP,
                previous,
            );
        }
    }
    let request_data = crate::debugger::step_over_request(0, thread_id, id_size).data;
    let request_id = {
        let Some(client) = runtime.client.as_mut() else {
            return Err((-32603, "debug session is not connected".to_string()));
        };
        let reply = client
            .execute(15, 1, &request_data)
            .map_err(|error| (-32603, format!("could not create step event request: {error}")))?;
        let mut reader = crate::jdwp::Reader::new(&reply);
        reader
            .u4()
            .map_err(|_| (-32603, "EventRequest.Set reply is missing its request id".to_string()))?
    };
    runtime.session.record_step_request(request_id);
    let Some(command) = runtime.session.begin_step(kind, id_size) else {
        return Err((-32603, "debug session is not paused".to_string()));
    };
    {
        let Some(client) = runtime.client.as_mut() else {
            return Err((-32603, "debug session is not connected".to_string()));
        };
        client
            .execute(command.command_set, command.command, &command.data)
            .map_err(|error| (-32603, format!("step failed: {error}")))?;
    }
    let events = pump_events(runtime, Duration::from_millis(wait_ms))
        .map_err(|error| (-32603, error))?;
    let events = events_json(&events);
    let label = match kind {
        crate::debugger::StepKind::Over => "step over",
        crate::debugger::StepKind::Into => "step into",
        crate::debugger::StepKind::Out => "step out",
    };
    let mut outcome = status_outcome(
        state,
        index,
        &format!("{label} requested\n"),
        events.clone(),
    );
    if let Some(object) = outcome.structured.as_object_mut() {
        object.insert("step".to_string(), json!(label));
        object.insert("events".to_string(), json!(events));
        object.insert("completed".to_string(), json!(!state.debug.sessions[index].session.is_stepping() && state.debug.sessions[index].session.is_paused()));
    }
    Ok(outcome)
}

fn debug_get_stack(state: &mut McpState, args: &Value) -> ToolOut {
    let index = runtime_index(state, args)?;
    let wait_ms = opt_u64(args, "wait_ms", 20)?.min(2000);
    let _ = pump_events(
        &mut state.debug.sessions[index],
        Duration::from_millis(wait_ms),
    );
    let max_frames = opt_u64(args, "max_frames", 100)?.clamp(1, 1000) as usize;
    let thread_id_arg = args
        .get("thread_id")
        .and_then(Value::as_u64)
        .or_else(|| args.get("thread").and_then(Value::as_u64));
    let thread_name_arg = arg_str(args, "thread").filter(|name| name.parse::<u64>().is_err());
    let requested_thread = {
        let runtime = &mut state.debug.sessions[index];
        if let Some(thread_id) = thread_id_arg {
            runtime
                .session
                .threads
                .iter()
                .position(|thread| thread.id == thread_id)
                .map(|position| {
                    runtime.session.select_thread(position);
                    thread_id
                })
                .or(Some(thread_id))
        } else if let Some(name) = &thread_name_arg {
            runtime
                .session
                .threads
                .iter()
                .position(|thread| thread.name == *name || thread.name.contains(name.as_str()))
                .map(|position| {
                    runtime.session.select_thread(position);
                    runtime.session.threads[position].id
                })
        } else {
            None
        }
    };
    let runtime = &mut state.debug.sessions[index];
    let paused = runtime.session.is_paused() || runtime.session.paused_thread.is_some();
    let target_thread = requested_thread
        .or(runtime.session.paused_thread)
        .or_else(|| {
            runtime
                .session
                .threads
                .get(runtime.session.selected_thread)
                .map(|thread| thread.id)
        });
    if let Some(thread_id) = target_thread {
        if requested_thread.is_some() || (paused && runtime.session.frames.is_empty()) {
            if let Err(error) = request_frames_for_thread(runtime, thread_id) {
                if !paused && requested_thread.is_none() {
                    // Not paused: show an empty stack instead of failing.
                } else {
                    return Err((-32603, format!("could not read stack frames: {error}")));
                }
            }
        }
    }
    let runtime = &state.debug.sessions[index];
    if !paused && requested_thread.is_none() {
        return Ok(Outcome::ok(
            format!(
                "debug session {} is not paused (state: {}); no stack frames\n",
                runtime.id,
                session_state_name(runtime.session.state)
            ),
            json!({
                "available": true,
                "debug_id": runtime.id,
                "state": session_state_name(runtime.session.state),
                "paused": false,
                "frames": [],
                "threads": threads_json(runtime),
            }),
        ));
    }
    if runtime.session.frames.is_empty() && paused {
        return Ok(Outcome::ok(
            format!(
                "debug session {} is paused but no stack frames are available yet\n",
                runtime.id
            ),
            json!({
                "available": true,
                "debug_id": runtime.id,
                "state": session_state_name(runtime.session.state),
                "paused": true,
                "frames": [],
                "threads": threads_json(runtime),
            }),
        ));
    }
    let frames = frames_json(runtime, max_frames);
    let mut text = format!(
        "debug session {} stack ({} frame(s), state {})\n",
        runtime.id,
        runtime.session.frames.len(),
        session_state_name(runtime.session.state)
    );
    for frame in &frames {
        text.push_str(&format!(
            "{}#{index} {method} ({file}:{line}) [{class}]",
            if frame["selected"].as_bool() == Some(true) { "* " } else { "  " },
            index = frame["index"].as_u64().unwrap_or(0),
            method = frame["method"].as_str().unwrap_or_default(),
            file = frame["file"].as_str().unwrap_or("unknown"),
            line = frame["line"]
                .as_u64()
                .map(|line| line.to_string())
                .unwrap_or_else(|| "?".to_string()),
            class = frame["class"].as_str().unwrap_or_default(),
        ));
        text.push('\n');
    }
    Ok(Outcome::ok(
        text,
        json!({
            "available": true,
            "debug_id": runtime.id,
            "state": session_state_name(runtime.session.state),
            "paused": paused,
            "paused_thread": runtime.session.paused_thread,
            "selected_thread": runtime.session.selected_thread,
            "selected_frame": runtime.session.selected_frame,
            "threads": threads_json(runtime),
            "frames": frames,
            "total_frames": runtime.session.frames.len(),
            "truncated": runtime.session.frames.len() > frames.len(),
        }),
    ))
}

fn variable_slots(
    client: &mut crate::debugger_client::DebuggerClient<crate::jdwp_transport::TcpTransport>,
    id_size: usize,
    class_id: u64,
    method_id: u64,
) -> Result<Vec<u32>, String> {
    let mut writer = crate::jdwp::Writer::new();
    writer.id(class_id, id_size).id(method_id, id_size);
    let data = writer.into_bytes();
    // Method.VariableTable (command set 6, command 5).
    let reply = client.execute(6, 5, &data)?;
    let mut reader = crate::jdwp::Reader::new(&reply);
    let _argument_count = reader.u4()?;
    let slot_count = reader.u4()?;
    let mut slots = Vec::new();
    for _ in 0..slot_count {
        let _code_index = reader.u8()?;
        let _name = reader.string()?;
        let _signature = reader.string()?;
        let _length = reader.u4()?;
        let slot = reader.u4()?;
        if !slots.contains(&slot) {
            slots.push(slot);
        }
    }
    Ok(slots)
}

fn debug_get_variables(state: &mut McpState, args: &Value) -> ToolOut {
    let index = runtime_index(state, args)?;
    let _ = pump_events(&mut state.debug.sessions[index], Duration::from_millis(10));
    let frame_index = opt_u64(args, "frame", state.debug.sessions[index].session.selected_frame as u64)? as usize;
    let refresh = opt_bool(args, "refresh", false)?;
    {
        let runtime = &state.debug.sessions[index];
        if !runtime.session.is_paused() || runtime.session.paused_thread.is_none() {
            return Ok(Outcome::ok(
                format!(
                    "debug session {} is not paused (state: {}); variables are available only while suspended\n",
                    runtime.id,
                    session_state_name(runtime.session.state)
                ),
                json!({
                    "available": true,
                    "debug_id": runtime.id,
                    "paused": false,
                    "state": session_state_name(runtime.session.state),
                    "variables": [],
                }),
            ));
        }
    }
    {
        let runtime = &mut state.debug.sessions[index];
        if runtime.session.frames.is_empty() {
            let Some(thread_id) = runtime.session.paused_thread else {
                return Err((-32603, "paused thread is unknown".to_string()));
            };
            request_frames_for_thread(runtime, thread_id)
                .map_err(|error| (-32603, format!("could not read stack frames: {error}")))?;
        }
    }
    let cached = {
        let runtime = &state.debug.sessions[index];
        !refresh
            && runtime.session.selected_frame == frame_index
            && !runtime.session.variables.is_empty()
    };
    if !cached {
        let (class_id, method_id, frame_id, thread_id, id_size) = {
            let runtime = &mut state.debug.sessions[index];
            if frame_index >= runtime.session.frames.len() {
                return Err((
                    -32602,
                    format!(
                        "frame {frame_index} is out of range ({} frame(s) available)",
                        runtime.session.frames.len()
                    ),
                ));
            }
            let Some(reference) = runtime.frame_details.get(frame_index).cloned() else {
                return Err((
                    -32603,
                    "stack frame metadata is unavailable; call debug_get_stack first".to_string(),
                ));
            };
            runtime.session.selected_frame = frame_index;
            runtime.session.variables.clear();
            let frame_id = runtime.session.frames[frame_index].id;
            let thread_id = runtime.session.paused_thread.unwrap_or(0);
            (
                reference.class_id,
                reference.method_id,
                frame_id,
                thread_id,
                runtime.id_size,
            )
        };
        let result = {
            let Some(client) = state.debug.sessions[index].client.as_mut() else {
                return Err((-32603, "debug session is not connected".to_string()));
            };
            let slots = variable_slots(client, id_size, class_id, method_id)
                .map_err(|error| (-32603, error))?;
            if slots.is_empty() {
                Ok(Vec::new())
            } else {
                let command = crate::debugger::get_values(frame_id, thread_id, &slots, id_size);
                let reply = client
                    .execute(command.command_set, command.command, &command.data)
                    .map_err(|error| (-32603, format!("could not read local variables: {error}")))?;
                crate::debug_values::parse_variables(&reply, id_size)
                    .map(|values| {
                        values
                            .into_iter()
                            .map(|value| crate::debugger::LocalVariable {
                                name: value.name,
                                value: value.value,
                            })
                            .collect()
                    })
                    .map_err(|error| (-32603, format!("could not parse local variables: {error}")))
            }
        };
        let variables = result?;
        state.debug.sessions[index].session.variables = variables;
    }
    let runtime = &state.debug.sessions[index];
    let variables = variables_json(runtime);
    let mut text = format!(
        "debug session {} frame {} variables ({}):\n",
        runtime.id,
        frame_index,
        variables.len()
    );
    for variable in &variables {
        text.push_str(&format!(
            "{} = {}\n",
            variable["name"].as_str().unwrap_or_default(),
            variable["value"].as_str().unwrap_or_default()
        ));
    }
    if variables.is_empty() {
        text.push_str("(no local variables available for this frame)\n");
    }
    let frame = runtime.session.frames.get(frame_index).map(|frame| {
        json!({
            "index": frame_index,
            "frame_id": frame.id,
            "class": frame.class,
            "method": frame.method,
            "file": frame.file,
            "line": frame.line,
        })
    });
    Ok(Outcome::ok(
        text,
        json!({
            "available": true,
            "debug_id": runtime.id,
            "paused": true,
            "frame_index": frame_index,
            "frame": frame,
            "thread_id": runtime.session.paused_thread,
            "variables": variables,
            "count": variables.len(),
        }),
    ))
}
