//! Debugger session methods on [Studio].
//!
//! Split out of studio.rs to keep that file manageable; the methods are a
//! verbatim move and share Studio's fields through pub(crate) access.

use crate::dapdebug::{Incoming, PendingDapRequest};
use crate::debugger::{
    BreakpointState, LocalVariable, SessionState, StackFrame, StepKind, ThreadInfo,
};
use crate::studio::{Banner, SessionTransport, Studio};
use std::path::{Path, PathBuf};

/// How long a DAP `terminate` request may take before the session asks the
/// adapter to disconnect anyway. The Flutter adapter answers `terminate` by
/// asking `flutter run` to stop the app on the device (`app.stop`), then
/// exits; a bare `disconnect` only kills the flutter process and leaves the
/// launched app alive, so the graceful request comes first.
const DAP_TERMINATE_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// How long a DAP `disconnect` request may take to end the adapter before its
/// process tree is killed.
const DAP_DISCONNECT_WAIT: std::time::Duration = std::time::Duration::from_millis(1000);

impl Studio {
    /// Attach to the running app's JVM over JDWP and report the VM identity.
    /// This is the working attach slice: the session stack (client, values,
    /// model) is in place; breakpoint delivery and stepping are the next
    /// increment.
    pub fn start_debug(&mut self) -> Result<String, String> {
        let serial = self
            .selected_device
            .clone()
            .ok_or_else(|| "Select a device first.".to_string())?;
        let config = self
            .configs
            .get(self.selected_config)
            .cloned()
            .ok_or_else(|| "Sync the project and pick a run configuration first.".to_string())?;
        let adb = crate::adb::locate(None)?;
        let pid = crate::adb::pid_of(&adb, &serial, &config.application_id)?.ok_or_else(|| {
            format!(
                "{} is not running on {serial}. Launch it first.",
                config.application_id
            )
        })?;
        let port = 27183u16;
        crate::adb::forward(&adb, &serial, port, &format!("jdwp:{pid}"))?;
        let result = (|| -> Result<String, String> {
            let transport =
                crate::jdwp_transport::TcpTransport::connect(&format!("127.0.0.1:{port}"))?;
            let mut client =
                crate::debugger_client::DebuggerClient::new(SessionTransport(Box::new(transport)));
            client.handshake()?;
            let version = client.execute(1, 1, &[])?;
            let mut reader = crate::jdwp::Reader::new(&version);
            let description = reader.string()?;
            let _major = reader.u4()?;
            let _minor = reader.u4()?;
            let vm_version = reader.string()?;
            let vm_name = reader.string()?;
            // Keep the live client: the session is useless after attach if the
            // connection is dropped here.
            self.debug_client = Some(client);
            self.debug_process = Some(pid);
            self.debug_forward = Some((adb.clone(), serial.clone(), port));
            // The version request above already consumed request id 1.
            self.debug_request_id = 2;
            self.debug.set_state(crate::debugger::SessionState::Running);
            Ok(format!(
                "{vm_name} {vm_version} ({description}) - attached to pid {pid}"
            ))
        })();
        if result.is_err() {
            let _ = crate::adb::forward_remove(&adb, &serial, port);
        }
        result
    }

    /// Launch a Dart/Flutter debug session through the plugin-declared DAP
    /// adapter.
    ///
    /// The adapter comes from `contributes.dap.dart` in the plugin registry.
    /// The DAP launch request is framed and written through the same debugger
    /// transport the other debug commands use ([`Self::start_debug`] keeps a
    /// [`crate::debugger_client::DebuggerClient`] over [`SessionTransport`]),
    /// so a session only needs an attached client. Returns a one-line summary
    /// carrying the adapter command and the launch request.
    pub fn start_dart_debug(
        &mut self,
        program: &std::path::Path,
        device: Option<&str>,
    ) -> Result<String, String> {
        // Without an attached JDWP client there is no byte transport, so the
        // adapter itself is started as a real DAP process instead.
        if self.debug_client.is_none() {
            return self.start_dart_debug_process(program, device);
        }
        let adapter =
            crate::dartdebug::adapter_for("dart", &self.plugin_registry).ok_or_else(|| {
                "No Dart debug adapter is registered (contributes.dap.dart).".to_string()
            })?;
        let cwd = self
            .project
            .clone()
            .or_else(|| program.parent().map(std::path::Path::to_path_buf))
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let request = crate::dartdebug::launch_request(program, device, &cwd);
        let frame = crate::dartdebug::launch_frame(1, &request);
        let client = self
            .debug_client
            .as_mut()
            .ok_or_else(|| "No debugger attached.".to_string())?;
        // The debugger transport is a plain byte pipe: hand it the DAP frame
        // through the existing command exchange instead of inventing a second
        // connection just for Dart.
        client.execute(0, 0, frame.as_bytes())?;
        Ok(format!(
            "Dart debug launch sent via {}: {request}",
            crate::dartdebug::dap_command(&adapter)
        ))
    }

    /// Start the Dart adapter as a real DAP child process and handshake.
    ///
    /// Shorthand for [`Self::start_plugin_debug`] with `"dart"`; see it for
    /// the adapter resolution and handshake details.
    pub fn start_dart_debug_process(
        &mut self,
        program: &std::path::Path,
        device: Option<&str>,
    ) -> Result<String, String> {
        self.start_plugin_debug("dart", program, device)
    }

    /// Start any plugin-declared DAP adapter as a child process and handshake.
    ///
    /// The adapter comes from `contributes.dap.<language>` in the plugin
    /// registry and is started through [`crate::pluginlsp::command_for`] with
    /// stdin/stdout/stderr piped. Adapter output is streamed by the background
    /// reader of [`crate::dapclient::DapClient::start_with_events`]; its
    /// receiver is kept in `dap_events`, so [`Self::dap_next_event`] never
    /// blocks on the pipe. The `initialize` request is answered (read from the
    /// event channel) before `launch` is sent, matching the DAP order adapters
    /// expect. The handshake requires a `response` for `initialize`: any
    /// non-response messages (for example an `output` event) that arrive
    /// before it are discarded, and the wait for the response shares one 60 s
    /// deadline. A response with `success != true` fails the start and no
    /// `launch` request is sent. The live client is kept in the `dap_client`
    /// field (an old adapter is killed first) so later requests
    /// ([`Self::dap_request`]) can use it.
    pub fn start_plugin_debug(
        &mut self,
        language: &str,
        program: &std::path::Path,
        device: Option<&str>,
    ) -> Result<String, String> {
        let adapter =
            crate::dartdebug::adapter_for(language, &self.plugin_registry).ok_or_else(|| {
                format!("No {language} debug adapter is registered (contributes.dap.{language}).")
            })?;
        if let Some(spec) = self.plugin_registry.dap_for(language) {
            self.require_plugin_capability(&spec.plugin, "spawn")?;
        }
        // Java (JDWP) and DAP sessions share the debugger model, so only one
        // backend may be live at a time.
        if self.debug_client.is_some()
            || self.debug_process.is_some()
            || self.debug_forward.is_some()
        {
            self.stop_debug_session();
        }
        let cwd = self
            .project
            .clone()
            .or_else(|| program.parent().map(std::path::Path::to_path_buf))
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let command = crate::pluginlsp::command_for(&adapter.command, &adapter.args);
        let (mut client, events) = crate::dapclient::DapClient::start_with_events(command)?;
        client.send(
            "initialize",
            &crate::dapclient::initialize_arguments(language),
        )?;
        // DAP permits events (output, telemetry, ...) before the initialize
        // response. Read past them, discarding pre-response messages, until
        // the initialize response arrives or the single 60 s handshake deadline
        // expires.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let response = loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Err("read DAP initialize response: timed out after 60s".to_string());
            }
            let body = events
                .recv_timeout(remaining)
                .map_err(|error| format!("read DAP initialize response: {error}"))?;
            let message: serde_json::Value = serde_json::from_str(&body)
                .map_err(|error| format!("read DAP initialize response: invalid JSON: {error}"))?;
            let is_response =
                message.get("type").and_then(serde_json::Value::as_str) == Some("response");
            let is_initialize =
                message.get("command").and_then(serde_json::Value::as_str) == Some("initialize");
            if !is_response || !is_initialize {
                // Pre-response event or unrelated message: discarded.
                continue;
            }
            if message.get("success").and_then(serde_json::Value::as_bool) == Some(true) {
                break body;
            }
            let detail = message
                .get("message")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .unwrap_or("adapter rejected initialize (no message)");
            return Err(format!("DAP initialize failed: {detail}"));
        };
        let request = crate::dartdebug::launch_request_for(language, program, device, &cwd);
        let launch = client.send("launch", &request)?;
        let summary = client.summary();
        if let Some(mut old) = self.dap_client.take() {
            // Drop the old receiver before kill joins the old reader.
            self.dap_events = None;
            old.kill();
        }
        self.dap_client = Some(client);
        self.dap_events = Some(events);
        // The launch response (and every later request) is matched back to
        // its command by sequence number.
        self.dap_pending.clear();
        self.dap_pending.push(PendingDapRequest {
            seq: launch,
            command: "launch".to_string(),
            path: None,
        });
        self.dap_language = Some(language.to_string());
        self.dap_output.clear();
        self.debug.begin_session(SessionState::Running);
        Ok(format!(
            "{language} debug adapter started via {}: {response} (launch seq {launch}, {summary})",
            crate::dartdebug::dap_command(&adapter)
        ))
    }

    /// Send one request to the live Dart adapter.
    pub fn dap_request(&mut self, command: &str, arguments_json: &str) -> Result<u32, String> {
        let client = self
            .dap_client
            .as_mut()
            .ok_or("No Dart debug adapter is running.")?;
        client.send(command, arguments_json)
    }

    /// Read one message from the live Dart adapter.
    pub fn dap_read_message(&mut self) -> Result<(String, String), String> {
        let client = self
            .dap_client
            .as_mut()
            .ok_or("No Dart debug adapter is running.")?;
        client.read_adapter_message()
    }

    /// Read the next message from the live Dart adapter without blocking.
    ///
    /// When the session was started through the event reader (`dap_events`),
    /// this waits at most 250 ms for the next adapter message and returns it
    /// as `(Content-Length, body)`; the length is recomputed from the body. An
    /// idle adapter reports a timeout error instead of parking the caller, so
    /// the debugger UI can poll it every frame. Sessions without an event
    /// reader (a client from [`crate::dapclient::DapClient::start`]) fall back
    /// to the blocking read-one on the adapter's stdout.
    pub fn dap_next_event(&mut self) -> Result<(String, String), String> {
        if self.dap_client.is_none() {
            return Err("No Dart debug adapter is running.".to_string());
        }
        if let Some(events) = self.dap_events.as_ref() {
            let body = events
                .recv_timeout(std::time::Duration::from_millis(250))
                .map_err(|error| format!("No DAP event within 250 ms: {error}"))?;
            return Ok((body.len().to_string(), body));
        }
        self.dap_read_message()
    }

    /// Stop the Dart adapter and drop the kept client and event channel.
    ///
    /// A user Stop asks the adapter to stop the debuggee first: DAP's
    /// `terminate` request lets the Flutter adapter send `app.stop` to
    /// `flutter run`, which stops the launched app on the device. After a
    /// bounded wait the session sends `disconnect` (`terminateDebuggee: true`)
    /// and then kills the adapter's process tree, so an adapter that ignores
    /// both can never hang the Stop action.
    pub fn stop_dap_session(&mut self) {
        self.close_dap_session(true);
    }

    /// End the DAP client. `graceful` asks the adapter to terminate the
    /// debuggee first; adapter-initiated endings (events or process exit)
    /// skip straight to `disconnect`.
    fn close_dap_session(&mut self, graceful: bool) {
        if self.dap_client.is_some() && graceful {
            let seq = self
                .dap_client
                .as_mut()
                .and_then(|client| client.send("terminate", "{}").ok());
            self.wait_for_dap_shutdown(seq, DAP_TERMINATE_WAIT);
        }
        if self.dap_client.is_some() {
            // Best effort: tell the adapter the session is over before its
            // process tree is terminated.
            if let Some(client) = self.dap_client.as_mut() {
                let _ = client.send("disconnect", &crate::dapdebug::disconnect_arguments(true));
            }
            self.wait_for_dap_shutdown(None, DAP_DISCONNECT_WAIT);
        }
        // Drop the receiver first: the reader thread has nobody left to
        // deliver to, and kill() joins it after terminating the child.
        self.dap_events = None;
        if let Some(mut client) = self.dap_client.take() {
            client.kill();
        }
        self.dap_pending.clear();
        self.dap_language = None;
    }

    /// Wait up to `wait` for the adapter to exit or answer a shutdown request.
    ///
    /// `request_seq` matches the response to the `terminate` request when one
    /// was sent; `None` matches a `disconnect` response. A `terminated` or
    /// `exited` event, a closed event channel or a dead adapter also ends the
    /// wait. Shutdown traffic is consumed here and discarded: the session is
    /// already ending, so these messages must not reach the state handlers.
    fn wait_for_dap_shutdown(
        &mut self,
        request_seq: Option<u32>,
        wait: std::time::Duration,
    ) -> bool {
        let deadline = std::time::Instant::now() + wait;
        loop {
            let Some(client) = self.dap_client.as_mut() else {
                return true;
            };
            if client.try_exit().is_some() {
                return true;
            }
            let Some(events) = self.dap_events.as_ref() else {
                return false;
            };
            loop {
                match events.try_recv() {
                    Ok(body) => {
                        if shutdown_message_done(&body, request_seq) {
                            return true;
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return true,
                }
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// Whether a DAP debug adapter session is live.
    pub fn dap_debugging(&self) -> bool {
        self.dap_client.is_some()
    }

    /// Debug the selected run configuration.
    ///
    /// A plugin run configuration whose plugin contributes a DAP adapter for
    /// its language starts that adapter ([`Self::start_plugin_debug`]); a
    /// synced Android variant keeps the JDWP attach path ([`Self::start_debug`]).
    pub fn debug_active(&mut self) -> Result<String, String> {
        if self.dap_client.is_some() {
            return Err("A debug session is already running.".to_string());
        }
        if let Some(config) = self.configs.get(self.selected_config).cloned() {
            if let Some(run) = config.plugin_run.clone() {
                let language =
                    crate::dapdebug::language_for_run(&run.plugin, &run.key, &self.plugin_registry)
                        .ok_or_else(|| {
                            format!(
                                "The {} configuration cannot be debugged: plugin {} contributes no debug adapter for it.",
                                config.label, run.plugin
                            )
                        })?;
                if crate::pluginrun::device_required(&run) && self.selected_device.is_none() {
                    return Err("Select a device first.".to_string());
                }
                let program = self.debug_program_for(&language)?;
                let device = self.selected_device.clone();
                return self.start_plugin_debug(&language, &program, device.as_deref());
            }
        }
        self.start_debug()
    }

    /// Source file the DAP launch request names for `language`.
    ///
    /// The active editor file when it is that language, otherwise the
    /// conventional `lib/main.dart` entry point of a Dart/Flutter project.
    fn debug_program_for(&self, language: &str) -> Result<PathBuf, String> {
        if let Some(doc) = self.doc() {
            if crate::dapdebug::is_language_source(&doc.path, language) {
                return Ok(doc.path.clone());
            }
        }
        let project = self
            .project
            .clone()
            .ok_or_else(|| "Open a project first.".to_string())?;
        if language.eq_ignore_ascii_case("dart") {
            let main = project.join("lib").join("main.dart");
            if main.is_file() {
                return Ok(main);
            }
        }
        Err(format!("Open a .{language} source file first."))
    }

    /// Jump the editor to a debugger source location.
    ///
    /// `file` may be an absolute path from the adapter or a base name from a
    /// JDWP frame; an absolute path that exists opens directly, otherwise the
    /// file is looked up in the project tree by name.
    pub fn open_debug_location(&mut self, file: &str, line: usize) {
        let path = Path::new(file);
        if path.is_absolute() && path.is_file() {
            self.open_at_line(path, line);
            return;
        }
        let _ = self.open_file_by_name(file, line);
    }

    /// Send one tracked DAP request (request id recorded until its response).
    fn dap_send_tracked(
        &mut self,
        command: &str,
        arguments_json: &str,
        path: Option<PathBuf>,
    ) -> Result<u32, String> {
        let seq = self.dap_request(command, arguments_json)?;
        self.dap_pending.push(PendingDapRequest {
            seq,
            command: command.to_string(),
            path,
        });
        Ok(seq)
    }

    /// Drain adapter messages without blocking the UI thread.
    ///
    /// At most [`crate::dapdebug::MAX_EVENTS_PER_POLL`] messages are handled per
    /// call; anything still queued waits for the next frame. Adapter output
    /// closing, or the child exiting on its own, ends the session as a failure
    /// instead of leaving a stale client behind.
    pub fn poll_dap_events(&mut self) -> usize {
        if self.dap_client.is_none() {
            return 0;
        }
        let mut messages = Vec::new();
        let mut disconnected = false;
        if let Some(events) = self.dap_events.as_ref() {
            for _ in 0..crate::dapdebug::MAX_EVENTS_PER_POLL {
                match events.try_recv() {
                    Ok(body) => messages.push(body),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        let handled = messages.len();
        for body in messages {
            self.handle_dap_message(&body);
            if self.dap_client.is_none() {
                return handled;
            }
        }
        if disconnected && self.dap_client.is_some() {
            self.finish_dap_session(
                SessionState::Failed,
                "Debug adapter exited unexpectedly.".to_string(),
                true,
            );
            return handled;
        }
        let exited = self
            .dap_client
            .as_mut()
            .and_then(|client| client.try_exit());
        if let Some(status) = exited {
            if self.dap_client.is_some() {
                self.finish_dap_session(
                    SessionState::Failed,
                    format!("Debug adapter exited unexpectedly{status}."),
                    true,
                );
            }
        }
        handled
    }

    /// Apply one framed adapter message body.
    fn handle_dap_message(&mut self, body: &str) {
        match crate::dapdebug::classify(body) {
            Ok(Incoming::Response {
                request_seq,
                command,
                success,
                message,
                body,
            }) => {
                self.handle_dap_response(request_seq, &command, success, message.as_deref(), &body)
            }
            Ok(Incoming::Event { event, body }) => self.handle_dap_event(&event, &body),
            Ok(Incoming::Other) => {}
            Err(error) => {
                self.banner = Some(Banner::Error(format!("DAP message error: {error}")));
            }
        }
    }

    /// Check a response for success and apply its body by command.
    fn handle_dap_response(
        &mut self,
        request_seq: u64,
        command: &str,
        success: bool,
        message: Option<&str>,
        body: &str,
    ) {
        let pending_index = self
            .dap_pending
            .iter()
            .position(|entry| entry.seq as u64 == request_seq && entry.command == command)
            .or_else(|| {
                self.dap_pending
                    .iter()
                    .position(|entry| entry.seq as u64 == request_seq)
            })
            .or_else(|| {
                self.dap_pending
                    .iter()
                    .position(|entry| entry.command == command)
            });
        let pending = pending_index.map(|index| self.dap_pending.remove(index));
        if !success {
            let detail = message
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .unwrap_or("adapter rejected the request (no message)");
            match command {
                "initialize" | "launch" => {
                    self.finish_dap_session(
                        SessionState::Failed,
                        format!("Debug launch failed: {detail}."),
                        true,
                    );
                }
                "setBreakpoints" => {
                    if let Some(path) = pending.and_then(|entry| entry.path) {
                        self.mark_dap_breakpoints_rejected(&path, detail);
                    }
                    self.banner = Some(Banner::Error(format!(
                        "DAP setBreakpoints failed: {detail}"
                    )));
                }
                _ => {
                    if matches!(command, "continue" | "next" | "stepIn" | "stepOut")
                        && self.debug.state == SessionState::Running
                    {
                        self.debug.set_state(SessionState::Paused);
                    }
                    self.banner = Some(Banner::Error(format!("DAP {command} failed: {detail}")));
                }
            }
            return;
        }
        match command {
            "setBreakpoints" => {
                if let Some(path) = pending.and_then(|entry| entry.path) {
                    self.apply_dap_breakpoint_results(&path, body);
                }
            }
            "threads" => self.apply_dap_threads(body),
            "stackTrace" => self.apply_dap_stack_frames(body),
            "scopes" => self.apply_dap_scopes(body),
            "variables" => self.apply_dap_variables(body),
            _ => {}
        }
    }

    /// Apply `setBreakpoints` results to the breakpoint model.
    fn apply_dap_breakpoint_results(&mut self, path: &Path, body: &str) {
        let results = crate::dapdebug::breakpoint_results(body);
        let mut requested: Vec<usize> = self
            .debug
            .breakpoints
            .iter()
            .filter(|breakpoint| breakpoint.path == path && breakpoint.enabled && !breakpoint.muted)
            .map(|breakpoint| breakpoint.line)
            .collect();
        requested.sort_unstable();
        requested.dedup();
        for (index, result) in results.iter().enumerate() {
            let line = result
                .line
                .filter(|line| requested.contains(line))
                .or_else(|| requested.get(index).copied());
            let Some(line) = line else { continue };
            if let Some(breakpoint) = self
                .debug
                .breakpoints
                .iter_mut()
                .find(|breakpoint| breakpoint.path == path && breakpoint.line == line)
            {
                if result.verified {
                    breakpoint.state = BreakpointState::Verified {
                        line: result.line.unwrap_or(breakpoint.line),
                    };
                    breakpoint.message = None;
                } else {
                    breakpoint.state = BreakpointState::Rejected;
                    breakpoint.message = result.message.clone();
                }
            }
        }
    }

    /// Mark every breakpoint of `path` as rejected with the adapter's reason.
    fn mark_dap_breakpoints_rejected(&mut self, path: &Path, message: &str) {
        for breakpoint in self
            .debug
            .breakpoints
            .iter_mut()
            .filter(|breakpoint| breakpoint.path == path)
        {
            breakpoint.state = BreakpointState::Rejected;
            breakpoint.message = Some(message.to_string());
        }
    }

    /// Store the adapter's thread list from a `threads` response.
    fn apply_dap_threads(&mut self, body: &str) {
        let threads = crate::dapdebug::threads(body);
        let selected_id = self
            .debug
            .threads
            .get(self.debug.selected_thread)
            .map(|thread| thread.id);
        let paused = self.debug.paused_thread;
        self.debug.threads = threads
            .into_iter()
            .map(|thread| ThreadInfo {
                id: thread.id,
                name: thread.name,
                suspended: paused == Some(thread.id),
            })
            .collect();
        self.debug.selected_thread = selected_id
            .and_then(|id| self.debug.threads.iter().position(|thread| thread.id == id))
            .unwrap_or(0);
        // A stopped event without a thread id is completed with the first
        // thread the adapter reports.
        if self.debug.paused_thread.is_none() && self.debug.is_paused() {
            if let Some(id) = self.debug.threads.first().map(|thread| thread.id) {
                if let Some(thread) = self.debug.threads.iter_mut().find(|t| t.id == id) {
                    thread.suspended = true;
                }
                self.debug.paused_thread = Some(id);
                let _ = self.dap_send_tracked(
                    "stackTrace",
                    &crate::dapdebug::stack_trace_arguments(id),
                    None,
                );
            }
        }
    }

    /// Store stack frames from a `stackTrace` response, open the paused source
    /// location and ask for the top frame's scopes.
    fn apply_dap_stack_frames(&mut self, body: &str) {
        let frames = crate::dapdebug::stack_frames(body);
        let first_location = frames.first().and_then(|frame| {
            frame
                .source_path
                .clone()
                .or_else(|| frame.source_name.clone())
                .map(|file| (file, frame.line))
        });
        self.debug.frames = frames
            .into_iter()
            .map(|frame| StackFrame {
                id: frame.id,
                class: String::new(),
                method: frame.name,
                file: frame.source_path.or(frame.source_name),
                line: (frame.line > 0).then_some(frame.line),
            })
            .collect();
        self.debug.selected_frame = 0;
        self.debug.variables.clear();
        self.debug.evaluation = None;
        if self.debug.is_paused() {
            if let Some((file, line)) = first_location {
                if line > 0 {
                    self.open_debug_location(&file, line);
                }
            }
            if let Some(frame) = self.debug.frames.first() {
                let frame_id = frame.id;
                let _ = self.dap_send_tracked(
                    "scopes",
                    &crate::dapdebug::scopes_arguments(frame_id),
                    None,
                );
            }
        }
    }

    /// Request variables for every non-expensive scope in a `scopes` response.
    fn apply_dap_scopes(&mut self, body: &str) {
        let scopes = crate::dapdebug::scopes(body);
        let mut requested = 0;
        for scope in scopes {
            if scope.variables_reference == 0 || scope.expensive {
                continue;
            }
            match self.dap_send_tracked(
                "variables",
                &crate::dapdebug::variables_arguments(scope.variables_reference),
                None,
            ) {
                Ok(_) => requested += 1,
                Err(error) => self.banner = Some(Banner::Error(error)),
            }
        }
        if requested == 0 && self.debug.is_paused() {
            self.debug.variables.clear();
        }
    }

    /// Append variables from a `variables` response to the model.
    fn apply_dap_variables(&mut self, body: &str) {
        let variables = crate::dapdebug::variables(body);
        for variable in variables {
            self.debug.variables.push(LocalVariable {
                name: variable.name,
                value: variable.value,
            });
        }
    }

    /// Apply one adapter event (`initialized`, `stopped`, `continued`, ...).
    fn handle_dap_event(&mut self, event: &str, body: &str) {
        match event {
            "initialized" => {
                if let Err(message) = self.sync_all_dap_breakpoints() {
                    self.banner = Some(Banner::Error(message));
                }
                let _ = self.dap_send_tracked("configurationDone", "{}", None);
            }
            "stopped" => {
                let stopped = crate::dapdebug::stopped_event(body);
                let paused = match stopped.thread_id {
                    Some(thread) => self.debug.on_paused(thread),
                    None => {
                        if matches!(
                            self.debug.state,
                            SessionState::Attaching
                                | SessionState::WaitingForVm
                                | SessionState::Running
                                | SessionState::Suspended
                                | SessionState::Paused
                        ) {
                            self.debug.set_state(SessionState::Paused);
                            true
                        } else {
                            false
                        }
                    }
                };
                if !paused {
                    return;
                }
                let _ = self.dap_send_tracked("threads", "{}", None);
                if let Some(thread) = stopped.thread_id {
                    let _ = self.dap_send_tracked(
                        "stackTrace",
                        &crate::dapdebug::stack_trace_arguments(thread),
                        None,
                    );
                }
            }
            "continued" => {
                self.debug.on_resumed();
                self.debug.frames.clear();
                self.debug.variables.clear();
                self.debug.evaluation = None;
                self.debug.selected_frame = 0;
            }
            "output" => {
                if let Some(text) = crate::dapdebug::output_text(body) {
                    for line in text.lines() {
                        if line.trim().is_empty() {
                            continue;
                        }
                        if self.dap_output.len() >= 200 {
                            self.dap_output.remove(0);
                        }
                        self.dap_output.push(line.to_string());
                    }
                }
            }
            "exited" => {
                let detail = crate::dapdebug::exit_code(body)
                    .map(|code| format!(" (exit code {code})"))
                    .unwrap_or_default();
                self.finish_dap_session(
                    SessionState::Stopped,
                    format!("Debuggee exited{detail}."),
                    false,
                );
            }
            "terminated" => {
                self.finish_dap_session(
                    SessionState::Stopped,
                    "Debug session ended.".to_string(),
                    false,
                );
            }
            _ => {}
        }
    }

    /// End the DAP session, drop the adapter and leave one banner message.
    fn finish_dap_session(&mut self, state: SessionState, message: String, error: bool) {
        // The adapter already ended the debuggee (event or process exit), so
        // there is no live debuggee to terminate gracefully.
        self.close_dap_session(false);
        self.debug.set_state(state);
        self.debug.paused_thread = None;
        self.debug.frames.clear();
        self.debug.variables.clear();
        self.debug.evaluation = None;
        self.debug.selected_frame = 0;
        self.banner = Some(if error {
            Banner::Error(message)
        } else {
            Banner::Info(message)
        });
    }

    /// Send `setBreakpoints` for every file the session has breakpoints in.
    fn sync_all_dap_breakpoints(&mut self) -> Result<(), String> {
        let Some(language) = self.dap_language.clone() else {
            return Ok(());
        };
        let mut paths: Vec<PathBuf> = Vec::new();
        for breakpoint in &self.debug.breakpoints {
            if breakpoint.enabled
                && !breakpoint.muted
                && crate::dapdebug::is_language_source(&breakpoint.path, &language)
                && !paths.contains(&breakpoint.path)
            {
                paths.push(breakpoint.path.clone());
            }
        }
        for path in paths {
            self.sync_dap_breakpoints_for(&path)?;
        }
        Ok(())
    }

    /// Send `setBreakpoints` for one file of the live DAP session.
    ///
    /// Non-source files of the session language are ignored, so a Java gutter
    /// click during a Dart session does not reach the Dart adapter.
    pub(crate) fn sync_dap_breakpoints_for(&mut self, path: &Path) -> Result<(), String> {
        if self.dap_client.is_none() {
            return Ok(());
        }
        let Some(language) = self.dap_language.clone() else {
            return Ok(());
        };
        if !crate::dapdebug::is_language_source(path, &language) {
            return Ok(());
        }
        let mut lines: Vec<usize> = self
            .debug
            .breakpoints
            .iter()
            .filter(|breakpoint| breakpoint.path == path && breakpoint.enabled && !breakpoint.muted)
            .map(|breakpoint| breakpoint.line)
            .collect();
        lines.sort_unstable();
        lines.dedup();
        for breakpoint in self
            .debug
            .breakpoints
            .iter_mut()
            .filter(|breakpoint| breakpoint.path == path)
        {
            breakpoint.state = BreakpointState::Pending;
            breakpoint.message = None;
        }
        self.dap_send_tracked(
            "setBreakpoints",
            &crate::dapdebug::set_breakpoints_arguments(path, &lines),
            Some(path.to_path_buf()),
        )?;
        Ok(())
    }

    /// Thread id the DAP session is paused on (paused, selected or first).
    fn dap_thread_id(&self) -> Option<u64> {
        self.debug
            .paused_thread
            .or_else(|| {
                self.debug
                    .threads
                    .get(self.debug.selected_thread)
                    .map(|thread| thread.id)
            })
            .or_else(|| self.debug.threads.first().map(|thread| thread.id))
    }

    /// DAP `continue` for the paused thread.
    pub fn debug_dap_continue(&mut self) -> Result<u32, String> {
        if self.dap_client.is_none() {
            return Err("No Dart debug adapter is running.".to_string());
        }
        let thread = self
            .dap_thread_id()
            .ok_or_else(|| "No paused thread to continue.".to_string())?;
        let seq = self.dap_send_tracked(
            "continue",
            &crate::dapdebug::continue_arguments(thread),
            None,
        )?;
        self.debug.on_resumed();
        self.debug.frames.clear();
        self.debug.variables.clear();
        self.debug.evaluation = None;
        self.debug.selected_frame = 0;
        Ok(seq)
    }

    /// DAP `next`, `stepIn` or `stepOut` for the paused thread.
    pub fn debug_dap_step(&mut self, kind: StepKind) -> Result<u32, String> {
        if self.dap_client.is_none() {
            return Err("No Dart debug adapter is running.".to_string());
        }
        let thread = self
            .debug
            .paused_thread
            .or_else(|| {
                self.debug
                    .threads
                    .get(self.debug.selected_thread)
                    .map(|thread| thread.id)
            })
            .ok_or_else(|| "No paused thread to step.".to_string())?;
        let command = match kind {
            StepKind::Over => "next",
            StepKind::Into => "stepIn",
            StepKind::Out => "stepOut",
        };
        let seq = self.dap_send_tracked(command, &crate::dapdebug::step_arguments(thread), None)?;
        self.debug.set_state(SessionState::Running);
        Ok(seq)
    }

    /// DAP `pause` on the selected running thread.
    pub fn debug_dap_pause(&mut self) -> Result<u32, String> {
        if self.dap_client.is_none() {
            return Err("No Dart debug adapter is running.".to_string());
        }
        let thread = self
            .dap_thread_id()
            .ok_or_else(|| "No thread to pause.".to_string())?;
        self.dap_send_tracked("pause", &crate::dapdebug::pause_arguments(thread), None)
    }

    /// Select a DAP stack frame: request its scopes and navigate to its
    /// source location when one is available.
    pub fn select_dap_frame(&mut self, index: usize) -> Result<(), String> {
        let frame = self
            .debug
            .frames
            .get(index)
            .cloned()
            .ok_or_else(|| "No such stack frame.".to_string())?;
        self.debug.selected_frame = index;
        self.debug.variables.clear();
        self.debug.evaluation = None;
        if let (Some(file), Some(line)) = (frame.file.clone(), frame.line) {
            self.open_debug_location(&file, line);
        }
        self.dap_send_tracked("scopes", &crate::dapdebug::scopes_arguments(frame.id), None)?;
        Ok(())
    }

    /// Select a DAP thread and request its stack trace.
    pub fn select_dap_thread(&mut self, index: usize) -> Result<(), String> {
        let thread = self
            .debug
            .threads
            .get(index)
            .cloned()
            .ok_or_else(|| "No such thread.".to_string())?;
        self.debug.selected_thread = index;
        self.debug.frames.clear();
        self.debug.variables.clear();
        self.debug.evaluation = None;
        self.debug.selected_frame = 0;
        self.dap_send_tracked(
            "stackTrace",
            &crate::dapdebug::stack_trace_arguments(thread.id),
            None,
        )?;
        Ok(())
    }

    /// Read one event from the attached VM and apply it to the session.
    ///
    /// Returns the decoded event and the commands the session wants sent in
    /// reply (for example the frames request after a breakpoint), or `None`
    /// when no debugger is attached. This is the loop the debugger UI polls:
    /// the client stays alive across events instead of being dropped at
    /// attach, so a breakpoint or step can actually reach the model.
    pub fn poll_debug_event(
        &mut self,
    ) -> Result<
        Option<(
            crate::debugger_client::DebugEvent,
            Vec<crate::debugger::JdwpCommand>,
        )>,
        String,
    > {
        let Some(client) = self.debug_client.as_mut() else {
            return Ok(None);
        };
        let event = client.next_debug_event(8)?;
        let commands = self.debug.on_event(&event, 8);
        Ok(Some((event, commands)))
    }

    /// Transmit one prepared JDWP command through the live client.
    ///
    /// Returns the request id the command was sent with, so the matching
    /// reply can be dispatched by [`Self::read_debug_reply`].
    pub fn send_debug_command(
        &mut self,
        command: &crate::debugger::JdwpCommand,
    ) -> Result<u32, String> {
        let Some(client) = self.debug_client.as_mut() else {
            return Err("No debugger attached.".to_string());
        };
        let request_id = self.debug_request_id;
        client.execute(command.command_set, command.command, &command.data)?;
        self.debug_request_id = self.debug_request_id.saturating_add(1);
        Ok(request_id)
    }

    /// Prepare an `EventRequest.Set` for one exception breakpoint.
    ///
    /// The class follows the debugger pattern shape (exact class, package
    /// prefix, simple name or `*`); the policy is caught, uncaught or both.
    pub fn debug_exception_command(
        &self,
        class: &str,
        policy: &str,
    ) -> Result<crate::debugger::JdwpCommand, String> {
        let rule = crate::exceptionbreak::ExceptionRule {
            class: class.to_string(),
            policy: policy.to_string(),
        };
        let data = crate::exceptionbreak::event_request(&rule)?;
        Ok(crate::debugger::JdwpCommand {
            command_set: 15,
            command: 1,
            data,
        })
    }

    /// Decode a JDWP reply payload into the existing session model.
    ///
    /// Pure with respect to the transport: tests can drive it with in-memory
    /// bytes. Unknown commands are reported instead of being dropped.
    pub fn read_debug_reply(
        &mut self,
        command: &crate::debugger::JdwpCommand,
        payload: &[u8],
    ) -> Result<(), String> {
        let same = |prepared: &crate::debugger::JdwpCommand| {
            prepared.command_set == command.command_set && prepared.command == command.command
        };
        if same(&crate::debugger::all_threads()) {
            self.load_debug_threads(payload);
            return Ok(());
        }
        if same(&crate::debugger::frames(0, 0, u32::MAX, 8)) {
            self.load_debug_frames(payload);
            return Ok(());
        }
        if same(&crate::debugger::get_values(0, 0, &[], 8)) {
            self.debug.store_locals(payload, 8)?;
            return Ok(());
        }
        if same(&crate::debugger::evaluate_expression(0, 0, "", 8)) {
            let text = self.debug.store_evaluation(payload, 8)?;
            self.banner = Some(Banner::Info(text));
            return Ok(());
        }
        Err(format!(
            "No reply handler for JDWP command {}:{}",
            command.command_set, command.command
        ))
    }

    /// Accept a suspension only for a thread the session knows.
    ///
    /// A stale suspension id from an old VM connection is rejected (and
    /// reported) instead of resurrecting the session on an unknown thread.
    pub fn accept_debug_suspension(&mut self, thread_id: u64) -> bool {
        if !self.debug.threads.is_empty()
            && !self
                .debug
                .threads
                .iter()
                .any(|thread| thread.id == thread_id)
        {
            self.banner = Some(Banner::Error(format!(
                "Ignored suspension for unknown thread {thread_id}."
            )));
            return false;
        }
        self.debug.on_paused(thread_id)
    }

    /// Detach: dispose the VM, drop the client and remove the adb forward.
    pub fn stop_debug_session(&mut self) {
        self.stop_dap_session();
        if let Some(mut client) = self.debug_client.take() {
            let dispose = crate::debugger::dispose_vm();
            // Best effort: the VM may already be gone.
            let _ = client.execute(dispose.command_set, dispose.command, &dispose.data);
        }
        if let Some((adb, serial, port)) = self.debug_forward.take() {
            let _ = crate::adb::forward_remove(&adb, &serial, port);
        }
        self.debug_process = None;
        self.debug_request_id = 1;
        self.debug.stop();
    }

    /// Source line of a JDWP location through the client's method line table.
    pub fn debug_source_line<T: crate::debugger_client::Transport>(
        &mut self,
        client: &mut crate::debugger_client::DebuggerClient<T>,
        location: &crate::debugger_client::Location,
    ) -> Result<Option<u32>, String> {
        client.source_line(location, 8)
    }

    /// Project source path for a runtime class and its reported source file.
    pub fn debug_source_path(&self, signature: &str, source_file: &str) -> Option<String> {
        crate::debugger_client::source_path(signature, source_file)
    }

    /// Bind pending breakpoints to a class the VM just prepared.
    ///
    /// Classes that no pending breakpoint asks for are ignored, so a
    /// ClassPrepare for an unrelated class costs nothing. Each produced
    /// request gets a request id recorded on its breakpoint.
    pub fn bind_debug_class(
        &mut self,
        class: &crate::debugger::LoadedClass,
    ) -> Vec<crate::debugger::BoundBreakpoint> {
        if !self.debug.wants_class(&class.signature) {
            return Vec::new();
        }
        let bound = self.debug.bind_class(class, 8);
        for (index, item) in bound.iter().enumerate() {
            self.debug
                .record_breakpoint_request(&item.path, item.line, index as u32 + 1);
        }
        bound
    }

    /// Step the paused thread; the thread stays owned by the session.
    pub fn debug_step(
        &mut self,
        kind: crate::debugger::StepKind,
    ) -> Option<crate::debugger::JdwpCommand> {
        self.debug.begin_step(kind, 8)
    }

    /// Resume the paused thread.
    pub fn debug_resume(&mut self) -> Option<crate::debugger::JdwpCommand> {
        self.debug.resume(8)
    }

    /// Suspend the selected thread so it can be resumed or stepped.
    pub fn debug_pause(&mut self) -> Option<crate::debugger::JdwpCommand> {
        let thread = self.debug.threads.get(self.debug.selected_thread)?.id;
        Some(crate::debugger::suspend_thread(thread, 8))
    }

    /// RS-344: route one stop across a JNI transition between the attached
    /// Java and native debuggers.
    ///
    /// `sessions` is the session listing (`java 5005 suspended` lines) and
    /// `frame_kind` the stopped frame (`java`, `native` or `jni`). Returns the
    /// owner, action and console commands, or `None` when no trustworthy
    /// owner exists.
    pub fn dual_debug_stop(&self, sessions: &str, frame_kind: &str) -> Option<String> {
        let sessions = crate::dualdebug::parse_ports(sessions);
        let plan = crate::dualdebug::plan_stop(&sessions, frame_kind)?;
        Some(format!(
            "owner {} ({}): {}",
            crate::dualdebug::kind_name(plan.owner),
            plan.action,
            plan.commands.join("; ")
        ))
    }

    /// Store the VM's thread list from an AllThreads reply.
    pub fn load_debug_threads(&mut self, payload: &[u8]) -> usize {
        self.debug.apply_threads(payload, 8)
    }

    /// Select a thread; the frames of the old one are cleared.
    pub fn select_debug_thread(&mut self, index: usize) -> bool {
        self.debug.select_thread(index)
    }

    /// Frames request for the selected thread.
    pub fn debug_thread_frames_request(&self) -> Option<crate::debugger::JdwpCommand> {
        self.debug.request_selected_thread_frames(8)
    }

    /// Store a ThreadReference.Frames reply.
    pub fn load_debug_frames(&mut self, payload: &[u8]) -> usize {
        self.debug.load_frames(payload, 8)
    }

    /// Select a stack frame; its variables are cleared.
    pub fn select_debug_frame(&mut self, index: usize) -> bool {
        self.debug.select_frame(index)
    }

    /// Set or clear the condition of the breakpoint at `path:line`.
    ///
    /// A non-empty condition is stored as a string object in the target VM
    /// (`VirtualMachine.CreateString`); its object id is kept on the
    /// breakpoint so the next bind sends a Conditional modifier. A breakpoint
    /// that does not exist yet is created first. Clearing the condition needs
    /// no VM round trip.
    pub fn debug_set_breakpoint_condition(
        &mut self,
        path: &std::path::Path,
        line: usize,
        condition: Option<&str>,
    ) -> Result<String, String> {
        let condition = condition.map(str::trim).filter(|text| !text.is_empty());
        if !self
            .debug
            .breakpoints
            .iter()
            .any(|breakpoint| breakpoint.path.as_path() == path && breakpoint.line == line)
        {
            self.debug.toggle_breakpoint(path, line);
        }
        if !self
            .debug
            .set_breakpoint_condition(path, line, condition.map(str::to_string))
        {
            return Err(
                "Breakpoint is not pending; clear it before changing its condition.".to_string(),
            );
        }
        let Some(condition) = condition else {
            return Ok("Condition cleared.".to_string());
        };
        crate::condbreak::validate_condition(condition)?;
        let reply = {
            let client = self
                .debug_client
                .as_mut()
                .ok_or_else(|| "No debugger attached.".to_string())?;
            client.execute(1, 11, &crate::condbreak::create_string_payload(condition))?
        };
        let expression_id = crate::jdwp::Reader::new(&reply).id(8)?;
        self.debug
            .record_breakpoint_expression(path, line, expression_id);
        Ok(format!(
            "Condition set on {}:{line}: {condition}",
            path.display()
        ))
    }

    /// Set or clear the log template of a breakpoint without suspending.
    ///
    /// A logpoint prints its rendered template on each hit and lets the app
    /// continue. Returns a one-line status for the debugger banner.
    pub fn debug_set_logpoint(
        &mut self,
        path: &std::path::Path,
        line: usize,
        template: Option<&str>,
    ) -> Result<String, String> {
        self.debug.set_breakpoint_log(path, line, template)?;
        Ok(match template {
            Some(text) => format!("Logpoint on {}:{}: {text}", path.display(), line),
            None => format!("Logpoint cleared on {}:{}", path.display(), line),
        })
    }

    /// Load a coroutine dump into the coroutine panel.
    ///
    /// The dump is the text of a `DebugProbes.dumpCoroutines()` listing or an
    /// equivalent debugger output. Returns the header line.
    pub fn debug_load_coroutines(&mut self, listing: &str) -> String {
        self.debug.load_coroutines(listing)
    }

    /// Console plan for resuming the selected suspended coroutine.
    pub fn debug_coroutine_resume_plan(&mut self) -> Result<Vec<String>, String> {
        self.debug
            .coroutine_resume_plan()
            .ok_or_else(|| "Select a suspended coroutine first.".to_string())
    }

    /// Open the Smart Step Into candidates for a source line.
    pub fn debug_smart_step_begin(&mut self, line: &str, caret: usize) -> Option<Vec<String>> {
        self.debug.begin_smart_step(line, caret)
    }

    /// Move the Smart Step Into highlight.
    pub fn debug_smart_step_move(&mut self, delta: isize) -> bool {
        self.debug.move_smart_step(delta)
    }

    /// Confirm the highlighted call, closing the popup.
    pub fn debug_smart_step_confirm(&mut self) -> Option<crate::smartstep::CallSite> {
        self.debug.confirm_smart_step()
    }

    /// Cancel the popup; true when one was open.
    pub fn debug_smart_step_cancel(&mut self) -> bool {
        self.debug.cancel_smart_step()
    }

    /// Add a named watch expression.
    pub fn debug_add_watch(&mut self, name: &str, expression: &str) -> bool {
        self.debug.add_watch(name, expression)
    }

    /// Remove a watch by name.
    pub fn debug_remove_watch(&mut self, name: &str) -> bool {
        self.debug.remove_watch(name)
    }

    /// Re-evaluate the watch list against the selected frame.
    pub fn debug_refresh_watches(&mut self) -> String {
        self.debug.refresh_watches()
    }

    /// Arm run-to-cursor for a source line; returns the console commands.
    pub fn debug_run_to_cursor(
        &mut self,
        path: &std::path::Path,
        text: &str,
        line: usize,
    ) -> Result<Vec<String>, String> {
        self.debug
            .begin_run_to_cursor(&path.display().to_string(), text, line)
    }

    /// Delete the temporary breakpoint after stopping on the armed line.
    pub fn debug_run_cursor_hit(&mut self, hit_line: usize, temporary_id: &str) -> Option<String> {
        self.debug.finish_run_to_cursor(hit_line, temporary_id)
    }

    /// Mute all breakpoints; returns the commands that clear VM requests.
    pub fn debug_mute_breakpoints(&mut self) -> Vec<crate::debugger::JdwpCommand> {
        self.debug.mute_all_breakpoints()
    }

    /// Unmute all breakpoints; returns how many need rebinding.
    pub fn debug_unmute_breakpoints(&mut self) -> usize {
        self.debug.unmute_all_breakpoints()
    }

    /// Prepare JDWP requests for a `watch` command against the attached VM.
    ///
    /// The class part of the dotted field name is resolved through the
    /// attached VM, then the field id through its field list. Returns one
    /// `EventRequest.Set` per enabled event (access before modification);
    /// nothing is sent, so the caller transmits each command and records the
    /// VM-assigned request id.
    pub fn debug_watchpoint_commands(
        &mut self,
        spec: &str,
    ) -> Result<Vec<crate::debugger::JdwpCommand>, String> {
        let watchpoint = crate::watchpoints::parse(spec)
            .ok_or_else(|| format!("Not a watch command: {spec}"))?;
        crate::watchpoints::validate(&watchpoint)?;
        let Some(client) = self.debug_client.as_mut() else {
            return Err("No debugger attached.".to_string());
        };
        let (class, field_name) = watchpoint
            .field
            .rsplit_once('.')
            .ok_or_else(|| format!("field `{}` is not a dotted name", watchpoint.field))?;
        let signature = crate::debugger::jni_signature(class);
        let classes = client.classes_by_signature(&signature, 8)?;
        let class_id = *classes
            .first()
            .ok_or_else(|| format!("Class {class} is not loaded."))?;
        let fields = client.fields(class_id, 8)?;
        let field = fields
            .iter()
            .find(|candidate| candidate.name == field_name)
            .ok_or_else(|| format!("Field {field_name} not found on {class}."))?;
        let target = crate::watchpoints::FieldTarget {
            class_id,
            field_id: field.id,
            instance_id: None,
        };
        Ok(crate::watchpoints::event_requests(&watchpoint, &target, 8)?
            .into_iter()
            .map(|data| crate::debugger::JdwpCommand {
                command_set: 15,
                command: 1,
                data,
            })
            .collect())
    }

    /// Start one test method under the debugger on the selected device.
    ///
    /// Arms a breakpoint on the first statement of the test body and runs
    /// `am instrument -e debug true` through adb. The test process waits for
    /// the debugger, so the adb output is returned while the attach happens in
    /// the Debugger window.
    pub fn debug_single_test(
        &mut self,
        target_text: &str,
        package: &str,
    ) -> Result<String, String> {
        let target = crate::debugtest::parse(target_text)
            .ok_or_else(|| "Enter a test as Class#method.".to_string())?;
        let serial = self
            .selected_device
            .clone()
            .ok_or_else(|| "Select a device first.".to_string())?;
        let (path, text) = self
            .doc()
            .map(|doc| (doc.path.clone(), doc.text.clone()))
            .ok_or_else(|| "Open the test source first.".to_string())?;
        let plan = crate::debugtest::plan(&serial, package, &target, &text)?;
        if !self
            .debug
            .breakpoints
            .iter()
            .any(|breakpoint| breakpoint.path == path && breakpoint.line == plan.breakpoint_line)
        {
            self.debug.toggle_breakpoint(&path, plan.breakpoint_line);
        }
        let adb = crate::adb::locate(None)?;
        let output = crate::adb::shell(
            &adb,
            &serial,
            &crate::debugtest::instrument_args(package, &plan.target),
        )?;
        Ok(format!(
            "{} - waiting for the debugger at {}:{}\n{}",
            crate::debugtest::summary(&plan.target),
            path.display(),
            plan.breakpoint_line,
            output
        ))
    }

    /// Apply the first matching network rule to an observed response.
    ///
    /// Returns the response the app should receive, or `None` when no rule
    /// matches. The caller still verifies it with `networkrules::verify`.
    pub fn debug_network_override(
        &self,
        rules_text: &str,
        method: &str,
        url: &str,
        original: crate::networkrules::Response,
    ) -> Option<crate::networkrules::Response> {
        let rules = crate::networkrules::parse(rules_text);
        let rule = crate::networkrules::apply(&rules, method, url)?;
        Some(crate::networkrules::apply_response(rule, &original))
    }
}

/// True when one framed adapter message completes a shutdown step: a response
/// to the tracked request (`terminate` by sequence number, or `disconnect`
/// when `request_seq` is `None`) or a `terminated`/`exited` event.
///
/// Ordinary events (`output`, `stopped`, ...) and unrelated responses must not
/// end the wait, so a chatty adapter still gets the full grace period.
fn shutdown_message_done(body: &str, request_seq: Option<u32>) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else {
        return false;
    };
    match value.get("type").and_then(serde_json::Value::as_str) {
        Some("event") => matches!(
            value.get("event").and_then(serde_json::Value::as_str),
            Some("terminated") | Some("exited")
        ),
        Some("response") => match request_seq {
            Some(seq) => {
                value.get("request_seq").and_then(serde_json::Value::as_u64) == Some(u64::from(seq))
            }
            None => value.get("command").and_then(serde_json::Value::as_str) == Some("disconnect"),
        },
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::path::{Path, PathBuf};

    use crate::debugger_client::{DebugEvent, DebuggerClient, Transport};

    fn studio_for(root: &Path) -> Studio {
        let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
        studio.restore_session = false;
        studio.load_project(root);
        studio
    }

    /// In-memory JDWP transport: queued incoming packets, sends discarded.
    struct FakeJdwp {
        incoming: VecDeque<Vec<u8>>,
    }

    impl Transport for FakeJdwp {
        fn send(&mut self, _bytes: &[u8]) -> Result<(), String> {
            Ok(())
        }

        fn recv(&mut self) -> Result<Vec<u8>, String> {
            self.incoming
                .pop_front()
                .ok_or_else(|| "no more data".to_string())
        }
    }

    /// Frame one event packet: 11-byte header plus a composite-event payload.
    fn event_packet(payload: &[u8]) -> Vec<u8> {
        let mut packet = Vec::new();
        packet.extend_from_slice(&((11 + payload.len()) as u32).to_be_bytes());
        packet.extend_from_slice(&0u32.to_be_bytes());
        packet.push(0);
        packet.extend_from_slice(&[0, 0]);
        packet.extend_from_slice(payload);
        packet
    }

    #[test]
    fn polling_an_event_feeds_the_session_and_returns_its_commands() {
        let root = std::env::temp_dir().join(format!(
            "rstudio-debug-poll-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut studio = studio_for(&root);

        // No attached client: nothing to poll.
        assert_eq!(studio.poll_debug_event().unwrap(), None);

        // One single-step event for thread 9: the session pauses on it and the
        // follow-up frames request is returned for the caller to send.
        let mut payload = crate::jdwp::Writer::new();
        payload.u1(2).u4(1).u1(1).u4(0).id(9, 8);
        payload.u1(1).id(7, 8).id(8, 8).u8(3);
        studio
            .debug
            .set_state(crate::debugger::SessionState::Running);
        assert!(studio.debug.on_paused(9));
        studio.debug_client = Some(DebuggerClient::new(SessionTransport(Box::new(FakeJdwp {
            incoming: VecDeque::from(vec![event_packet(&payload.into_bytes())]),
        }))));

        let (event, commands) = studio.poll_debug_event().unwrap().expect("one event");
        assert_eq!(event, DebugEvent::StepCompleted { thread: 9 });
        assert_eq!(commands, vec![crate::debugger::frames(9, 0, u32::MAX, 8)]);
        assert_eq!(studio.debug.state, crate::debugger::SessionState::Paused);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn dual_debug_stop_routes_a_jni_transition() {
        let root = std::env::temp_dir().join(format!("rstudio-dual-debug-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let studio = studio_for(&root);
        assert_eq!(
            studio.dual_debug_stop("java 5005 suspended\nnative 5039 running\n", "jni"),
            Some("owner java (switch): resume java; select native".to_string())
        );
        assert_eq!(
            studio.dual_debug_stop("java 5005 suspended\n", "java"),
            Some("owner java (resume): resume java; keep native detached".to_string())
        );
        // Duplicate port: no trustworthy owner.
        assert_eq!(
            studio.dual_debug_stop("java 5005 suspended\nnative 5005 running\n", "jni"),
            None
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Handle on everything a [`RecordingJdwp`] sent, readable after the
    /// transport moved into the debugger client.
    #[derive(Clone, Default)]
    struct SentBytes(std::rc::Rc<std::cell::RefCell<Vec<u8>>>);

    /// In-memory JDWP transport like [`FakeJdwp`], but sends are recorded.
    struct RecordingJdwp {
        incoming: VecDeque<Vec<u8>>,
        sent: SentBytes,
    }

    impl Transport for RecordingJdwp {
        fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.sent.0.borrow_mut().extend_from_slice(bytes);
            Ok(())
        }

        fn recv(&mut self) -> Result<Vec<u8>, String> {
            self.incoming
                .pop_front()
                .ok_or_else(|| "no more data".to_string())
        }
    }

    fn scratch(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("rstudio-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    /// Wait for the next DAP message on the bounded event pump.
    ///
    /// `dap_next_event` only waits 250 ms per call, so a slow PowerShell
    /// adapter is retried until `deadline` instead of turning a scheduling
    /// delay into a failure.
    #[cfg(windows)]
    fn next_dap_message(studio: &mut Studio, deadline: std::time::Duration) -> (String, String) {
        let started = std::time::Instant::now();
        loop {
            match studio.dap_next_event() {
                Ok(message) => return message,
                Err(error) => assert!(
                    started.elapsed() < deadline,
                    "no DAP message within {deadline:?}: {error}"
                ),
            }
        }
    }

    fn register_dart_adapter(studio: &mut Studio) {
        studio
            .plugin_registry
            .dap
            .push(crate::pluginregistry::ServerSpec {
                language: "dart".to_string(),
                command: "flutter".to_string(),
                args: vec!["debug-adapter".to_string()],
                plugin: "dart-flutter".to_string(),
            });
        studio
            .plugin_registry
            .add_capabilities("dart-flutter", &["spawn"]);
    }

    #[test]
    fn start_dart_debug_sends_the_launch_frame_through_the_transport() {
        let root = scratch("dart-debug-launch");
        let mut studio = studio_for(&root);
        register_dart_adapter(&mut studio);

        let sent = SentBytes::default();
        studio.debug_client = Some(DebuggerClient::new(SessionTransport(Box::new(
            RecordingJdwp {
                // Reply to the first command exchange on the transport.
                incoming: VecDeque::from(vec![crate::jdwp::encode_reply(1, 0, &[])]),
                sent: sent.clone(),
            },
        ))));

        let summary = studio
            .start_dart_debug(Path::new("lib/main.dart"), Some("emulator-5554"))
            .unwrap();

        let wire = String::from_utf8_lossy(&sent.0.borrow()).to_string();
        assert!(wire.contains("\"command\":\"launch\""), "{wire}");
        assert!(wire.contains("main.dart"), "{wire}");
        assert!(wire.contains("\"deviceId\":\"emulator-5554\""), "{wire}");
        assert!(summary.contains("Dart debug launch"), "{summary}");
        assert!(summary.contains("main.dart"), "{summary}");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn start_plugin_debug_launches_a_non_dart_adapter() {
        let root = scratch("plugin-debug-go");
        let mut studio = studio_for(&root);
        let script = root.join("fake_adapter.ps1");
        let log = root.join("adapter.log");
        std::fs::write(&script, FAKE_ADAPTER).unwrap();
        studio
            .plugin_registry
            .dap
            .push(crate::pluginregistry::ServerSpec {
                language: "go".to_string(),
                command: "powershell".to_string(),
                args: vec![
                    "-NoProfile".to_string(),
                    "-ExecutionPolicy".to_string(),
                    "Bypass".to_string(),
                    "-File".to_string(),
                    script.display().to_string(),
                    "-Log".to_string(),
                    log.display().to_string(),
                ],
                plugin: "go-debug".to_string(),
            });
        studio
            .plugin_registry
            .add_capabilities("go-debug", &["spawn"]);

        let summary = studio
            .start_plugin_debug("go", Path::new("cmd/server/main.go"), Some("device-1"))
            .unwrap();
        assert!(summary.contains("go debug adapter started"), "{summary}");
        assert!(summary.contains("launch seq"), "{summary}");
        assert!(studio.dap_client.is_some(), "the adapter client is kept");
        assert!(studio.dap_events.is_some(), "the event receiver is kept");

        // The kept client answers the queued launch reply, so the launch frame
        // really reached the adapter.
        let (_, response) = next_dap_message(&mut studio, std::time::Duration::from_secs(10));
        assert!(response.contains("\"command\":\"launch\""), "{response}");
        studio.stop_dap_session();
        assert!(studio.dap_client.is_none(), "stop drops the client");
        assert!(studio.dap_events.is_none(), "stop drops the receiver");

        let log_text = std::fs::read_to_string(&log).unwrap();
        assert!(log_text.contains("\"adapterID\":\"go\""), "{log_text}");
        assert!(log_text.contains("\"type\":\"go\""), "{log_text}");
        assert!(log_text.contains("main.go"), "{log_text}");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn start_dart_debug_without_an_adapter_names_dart() {
        let root = scratch("dart-debug-missing");
        let mut studio = studio_for(&root);

        let error = studio
            .start_dart_debug(Path::new("lib/main.dart"), None)
            .expect_err("a missing Dart adapter must not start a session");
        assert!(error.contains("dart"), "{error}");

        let _ = std::fs::remove_dir_all(&root);
    }

    /// Fake Dart debug adapter: logs every framed request it reads and answers
    /// `initialize` and `launch`. PowerShell because the adapter is a Windows
    /// child here, like the real `flutter debug-adapter`.
    #[cfg(windows)]
    const FAKE_ADAPTER: &str = r#"
param([string]$Log)
$stdin = [Console]::In
$stdout = [Console]::Out
while ($true) {
    $length = -1
    while (($line = $stdin.ReadLine()) -ne $null) {
        if ($line -eq '') { break }
        if ($line -match '^Content-Length:\s*(\d+)') { $length = [int]$Matches[1] }
    }
    if ($length -lt 0) { break }
    $buffer = New-Object char[] $length
    $read = 0
    while ($read -lt $length) {
        $count = $stdin.Read($buffer, $read, $length - $read)
        if ($count -le 0) { break }
        $read += $count
    }
    if ($read -gt 0) { $body = -join $buffer[0..($read - 1)] } else { $body = '' }
    Add-Content -Path $Log -Value $body
    if ($body -match '"command":"initialize"') {
        $reply = '{"seq":1,"type":"response","request_seq":1,"success":true,"command":"initialize"}'
    } elseif ($body -match '"command":"launch"') {
        $reply = '{"seq":2,"type":"response","request_seq":2,"success":true,"command":"launch"}'
    } else {
        continue
    }
    $bytes = [Text.Encoding]::UTF8.GetByteCount($reply)
    $stdout.Write("Content-Length: $bytes`r`n`r`n$reply")
    $stdout.Flush()
}
"#;

    #[cfg(windows)]
    #[test]
    fn start_dart_debug_runs_a_real_adapter_process() {
        let root = scratch("dart-debug-process");
        let mut studio = studio_for(&root);
        let script = root.join("fake_adapter.ps1");
        let log = root.join("adapter.log");
        std::fs::write(&script, FAKE_ADAPTER).unwrap();
        studio
            .plugin_registry
            .dap
            .push(crate::pluginregistry::ServerSpec {
                language: "dart".to_string(),
                command: "powershell".to_string(),
                args: vec![
                    "-NoProfile".to_string(),
                    "-ExecutionPolicy".to_string(),
                    "Bypass".to_string(),
                    "-File".to_string(),
                    script.display().to_string(),
                    "-Log".to_string(),
                    log.display().to_string(),
                ],
                plugin: "dart-flutter".to_string(),
            });
        studio
            .plugin_registry
            .add_capabilities("dart-flutter", &["spawn"]);

        // No attached JDWP client: start_dart_debug takes the real DAP path.
        let summary = studio
            .start_dart_debug(Path::new("lib/main.dart"), Some("emulator-5554"))
            .unwrap();
        assert!(summary.contains("\"command\":\"initialize\""), "{summary}");
        assert!(summary.contains("launch seq"), "{summary}");

        // The kept client answers later requests: the launch reply proves the
        // launch frame reached the adapter.
        let (_, response) = next_dap_message(&mut studio, std::time::Duration::from_secs(10));
        assert!(response.contains("\"command\":\"launch\""), "{response}");
        studio.stop_dap_session();

        let log_text = std::fs::read_to_string(&log).unwrap();
        assert!(
            log_text.contains("\"command\":\"initialize\""),
            "{log_text}"
        );
        assert!(log_text.contains("\"command\":\"launch\""), "{log_text}");
        assert!(log_text.contains("main.dart"), "{log_text}");

        let _ = std::fs::remove_dir_all(&root);
    }

    /// Fake Dart debug adapter that emits an `initialized` event right after
    /// answering `initialize`, like a real adapter announcing it is ready.
    /// PowerShell for the same reason as [`FAKE_ADAPTER`]: the adapter is a
    /// Windows child process here.
    #[cfg(windows)]
    const FAKE_EVENT_ADAPTER: &str = r#"
param([string]$Log)
$stdin = [Console]::In
$stdout = [Console]::Out
while ($true) {
    $length = -1
    while (($line = $stdin.ReadLine()) -ne $null) {
        if ($line -eq '') { break }
        if ($line -match '^Content-Length:\s*(\d+)') { $length = [int]$Matches[1] }
    }
    if ($length -lt 0) { break }
    $buffer = New-Object char[] $length
    $read = 0
    while ($read -lt $length) {
        $count = $stdin.Read($buffer, $read, $length - $read)
        if ($count -le 0) { break }
        $read += $count
    }
    if ($read -gt 0) { $body = -join $buffer[0..($read - 1)] } else { $body = '' }
    Add-Content -Path $Log -Value $body
    if ($body -match '"command":"initialize"') {
        $reply = '{"seq":1,"type":"response","request_seq":1,"success":true,"command":"initialize"}'
        $event = '{"seq":2,"type":"event","event":"initialized","body":{}}'
        $bytes = [Text.Encoding]::UTF8.GetByteCount($reply)
        $stdout.Write("Content-Length: $bytes`r`n`r`n$reply")
        $bytes = [Text.Encoding]::UTF8.GetByteCount($event)
        $stdout.Write("Content-Length: $bytes`r`n`r`n$event")
        $stdout.Flush()
    } elseif ($body -match '"command":"launch"') {
        $reply = '{"seq":3,"type":"response","request_seq":2,"success":true,"command":"launch"}'
        $bytes = [Text.Encoding]::UTF8.GetByteCount($reply)
        $stdout.Write("Content-Length: $bytes`r`n`r`n$reply")
        $stdout.Flush()
    }
}
"#;

    #[cfg(windows)]
    #[test]
    fn dap_next_event_pumps_the_initialized_event() {
        let root = scratch("dart-debug-events");
        let mut studio = studio_for(&root);
        let script = root.join("fake_event_adapter.ps1");
        let log = root.join("adapter.log");
        std::fs::write(&script, FAKE_EVENT_ADAPTER).unwrap();
        studio
            .plugin_registry
            .dap
            .push(crate::pluginregistry::ServerSpec {
                language: "dart".to_string(),
                command: "powershell".to_string(),
                args: vec![
                    "-NoProfile".to_string(),
                    "-ExecutionPolicy".to_string(),
                    "Bypass".to_string(),
                    "-File".to_string(),
                    script.display().to_string(),
                    "-Log".to_string(),
                    log.display().to_string(),
                ],
                plugin: "dart-flutter".to_string(),
            });
        studio
            .plugin_registry
            .add_capabilities("dart-flutter", &["spawn"]);

        // The session start consumes the initialize response; the adapter has
        // already queued the initialized event behind it on its stdout.
        studio
            .start_dart_debug(Path::new("lib/main.dart"), Some("emulator-5554"))
            .unwrap();
        assert!(studio.dap_events.is_some(), "the event receiver is kept");

        let (length, body) = next_dap_message(&mut studio, std::time::Duration::from_secs(10));
        assert_eq!(length, body.len().to_string(), "length is the body bytes");
        let event: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(event["type"], "event", "{body}");
        assert_eq!(event["event"], "initialized", "{body}");

        // The launch reply follows the initialized event.
        let (_, body) = next_dap_message(&mut studio, std::time::Duration::from_secs(10));
        assert!(body.contains("\"command\":\"launch\""), "{body}");

        // Idle adapter: the bounded call returns a timeout quickly instead of
        // parking on the pipe.
        let started = std::time::Instant::now();
        let error = studio.dap_next_event().unwrap_err();
        assert!(error.contains("No DAP event"), "{error}");
        assert!(error.contains("timed out"), "{error}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "idle dap_next_event took {:?}",
            started.elapsed()
        );

        // Stop clears the client and the event channel.
        studio.stop_dap_session();
        assert!(studio.dap_client.is_none(), "stop drops the client");
        assert!(studio.dap_events.is_none(), "stop drops the receiver");
        assert_eq!(
            studio.dap_next_event().unwrap_err(),
            "No Dart debug adapter is running."
        );

        let log_text = std::fs::read_to_string(&log).unwrap();
        assert!(
            log_text.contains("\"command\":\"initialize\""),
            "{log_text}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    /// Fake debug adapter exercising the initialize handshake: `-Mode pre-event`
    /// emits an `output` event before the initialize response, `-Mode reject`
    /// answers initialize with `success:false`, anything else answers success.
    /// PowerShell for the same reason as [`FAKE_ADAPTER`].
    #[cfg(windows)]
    const FAKE_HANDSHAKE_ADAPTER: &str = r#"
param([string]$Log, [string]$Mode)
$stdin = [Console]::In
$stdout = [Console]::Out
while ($true) {
    $length = -1
    while (($line = $stdin.ReadLine()) -ne $null) {
        if ($line -eq '') { break }
        if ($line -match '^Content-Length:\s*(\d+)') { $length = [int]$Matches[1] }
    }
    if ($length -lt 0) { break }
    $buffer = New-Object char[] $length
    $read = 0
    while ($read -lt $length) {
        $count = $stdin.Read($buffer, $read, $length - $read)
        if ($count -le 0) { break }
        $read += $count
    }
    if ($read -gt 0) { $body = -join $buffer[0..($read - 1)] } else { $body = '' }
    Add-Content -Path $Log -Value $body
    if ($body -match '"command":"initialize"') {
        if ($Mode -eq 'pre-event') {
            $event = '{"seq":1,"type":"event","event":"output","body":{"category":"console","output":"booting"}}'
            $bytes = [Text.Encoding]::UTF8.GetByteCount($event)
            $stdout.Write("Content-Length: $bytes`r`n`r`n$event")
            $stdout.Flush()
            $reply = '{"seq":2,"type":"response","request_seq":1,"success":true,"command":"initialize"}'
        } elseif ($Mode -eq 'reject') {
            $reply = '{"seq":1,"type":"response","request_seq":1,"success":false,"command":"initialize","message":"unsupported clientID"}'
        } else {
            $reply = '{"seq":1,"type":"response","request_seq":1,"success":true,"command":"initialize"}'
        }
    } elseif ($body -match '"command":"launch"') {
        $reply = '{"seq":3,"type":"response","request_seq":2,"success":true,"command":"launch"}'
    } else {
        continue
    }
    $bytes = [Text.Encoding]::UTF8.GetByteCount($reply)
    $stdout.Write("Content-Length: $bytes`r`n`r`n$reply")
    $stdout.Flush()
}
"#;

    #[cfg(windows)]
    fn register_handshake_adapter(studio: &mut Studio, script: &Path, log: &Path, mode: &str) {
        studio
            .plugin_registry
            .dap
            .push(crate::pluginregistry::ServerSpec {
                language: "go".to_string(),
                command: "powershell".to_string(),
                args: vec![
                    "-NoProfile".to_string(),
                    "-ExecutionPolicy".to_string(),
                    "Bypass".to_string(),
                    "-File".to_string(),
                    script.display().to_string(),
                    "-Log".to_string(),
                    log.display().to_string(),
                    "-Mode".to_string(),
                    mode.to_string(),
                ],
                plugin: "go-debug".to_string(),
            });
        studio
            .plugin_registry
            .add_capabilities("go-debug", &["spawn"]);
    }

    #[cfg(windows)]
    #[test]
    fn start_plugin_debug_skips_an_output_event_before_the_initialize_response() {
        let root = scratch("plugin-debug-pre-event");
        let mut studio = studio_for(&root);
        let script = root.join("fake_handshake_adapter.ps1");
        let log = root.join("adapter.log");
        std::fs::write(&script, FAKE_HANDSHAKE_ADAPTER).unwrap();
        register_handshake_adapter(&mut studio, &script, &log, "pre-event");

        let summary = studio
            .start_plugin_debug("go", Path::new("cmd/server/main.go"), Some("device-1"))
            .unwrap();
        assert!(summary.contains("go debug adapter started"), "{summary}");
        assert!(summary.contains("\"command\":\"initialize\""), "{summary}");
        assert!(summary.contains("launch seq"), "{summary}");
        assert!(studio.dap_client.is_some(), "the adapter client is kept");
        assert!(studio.dap_events.is_some(), "the event receiver is kept");
        studio.stop_dap_session();

        let log_text = std::fs::read_to_string(&log).unwrap();
        assert!(
            log_text.contains("\"command\":\"initialize\""),
            "{log_text}"
        );
        assert!(log_text.contains("\"command\":\"launch\""), "{log_text}");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn start_plugin_debug_fails_without_launch_when_initialize_is_rejected() {
        let root = scratch("plugin-debug-reject");
        let mut studio = studio_for(&root);
        let script = root.join("fake_handshake_adapter.ps1");
        let log = root.join("adapter.log");
        std::fs::write(&script, FAKE_HANDSHAKE_ADAPTER).unwrap();
        register_handshake_adapter(&mut studio, &script, &log, "reject");

        let error = studio
            .start_plugin_debug("go", Path::new("cmd/server/main.go"), Some("device-1"))
            .expect_err("a rejected initialize must not start a session");
        assert!(error.contains("initialize"), "{error}");
        assert!(error.contains("unsupported clientID"), "{error}");
        assert!(studio.dap_client.is_none(), "failed start keeps no client");
        assert!(
            studio.dap_events.is_none(),
            "failed start keeps no receiver"
        );

        let log_text = std::fs::read_to_string(&log).unwrap();
        assert!(
            log_text.contains("\"command\":\"initialize\""),
            "{log_text}"
        );
        assert!(
            !log_text.contains("\"command\":\"launch\""),
            "launch frame must not be sent after a failed initialize: {log_text}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    /// Windows liveness probe for a child pid, same pattern as the studio.rs
    /// tests: `tasklist` filtered to the pid, window hidden.
    #[cfg(windows)]
    fn process_alive(pid: u32) -> bool {
        let mut command = std::process::Command::new("tasklist");
        command.args(["/FI", &format!("PID eq {pid}"), "/NH"]);
        crate::processext::hide_window(&mut command);
        let output = command.output().expect("tasklist");
        String::from_utf8_lossy(&output.stdout).contains(&pid.to_string())
    }

    #[cfg(windows)]
    #[test]
    fn stop_debug_session_kills_the_dart_adapter_process() {
        let root = scratch("dart-debug-stop");
        let mut studio = studio_for(&root);
        let script = root.join("fake_adapter.ps1");
        let log = root.join("adapter.log");
        std::fs::write(&script, FAKE_ADAPTER).unwrap();
        studio
            .plugin_registry
            .dap
            .push(crate::pluginregistry::ServerSpec {
                language: "dart".to_string(),
                command: "powershell".to_string(),
                args: vec![
                    "-NoProfile".to_string(),
                    "-ExecutionPolicy".to_string(),
                    "Bypass".to_string(),
                    "-File".to_string(),
                    script.display().to_string(),
                    "-Log".to_string(),
                    log.display().to_string(),
                ],
                plugin: "dart-flutter".to_string(),
            });
        studio
            .plugin_registry
            .add_capabilities("dart-flutter", &["spawn"]);

        // No attached JDWP client: start_dart_debug takes the real DAP path and
        // keeps the adapter in `dap_client`.
        studio
            .start_dart_debug(Path::new("lib/main.dart"), Some("emulator-5554"))
            .unwrap();
        assert!(studio.dap_client.is_some(), "the adapter client is kept");
        assert!(studio.dap_events.is_some(), "the event receiver is kept");

        // The summary carries the child pid; the adapter is alive before the
        // teardown so the liveness check below is meaningful.
        let summary = studio.dap_client.as_ref().unwrap().summary();
        let pid: u32 = summary
            .split("pid ")
            .nth(1)
            .and_then(|rest| rest.split(',').next())
            .and_then(|pid| pid.trim().parse().ok())
            .unwrap_or_else(|| panic!("no pid in adapter summary: {summary}"));
        assert!(process_alive(pid), "adapter process {pid} is running");

        studio.stop_debug_session();

        assert!(
            studio.dap_client.is_none(),
            "stop_debug_session drops the adapter client"
        );
        assert!(
            studio.dap_events.is_none(),
            "stop_debug_session drops the event receiver"
        );
        assert!(
            !process_alive(pid),
            "adapter process {pid} survived stop_debug_session"
        );
        assert_eq!(
            studio.dap_request("threads", "{}").unwrap_err(),
            "No Dart debug adapter is running."
        );
        assert_eq!(
            studio.dap_read_message().unwrap_err(),
            "No Dart debug adapter is running."
        );
        assert_eq!(
            studio.dap_next_event().unwrap_err(),
            "No Dart debug adapter is running."
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    /// Fake Dart debug adapter covering the whole interactive session:
    /// initialize + initialized event, launch, setBreakpoints, configuration
    /// done -> stopped, threads, stackTrace, scopes, variables, stepping and
    /// disconnect. `-Mode` selects a failure path (`launch-fail`,
    /// `unverified`, `scopes-fail`, `exit-on-launch`).
    #[cfg(windows)]
    const FULL_ADAPTER: &str = r#"
param([string]$Log, [string]$MainDart, [string]$Mode)
$stdin = [Console]::In
$stdout = [Console]::Out
$logStream = [System.IO.File]::Open($Log, [System.IO.FileMode]::Append, [System.IO.FileAccess]::Write, [System.IO.FileShare]::ReadWrite)
$utf8 = New-Object System.Text.UTF8Encoding($false)
function Write-Log([string]$text) {
    $bytes = $utf8.GetBytes($text + "`n")
    $logStream.Write($bytes, 0, $bytes.Length)
    $logStream.Flush()
}
function Send-Message([string]$text) {
    $bytes = [Text.Encoding]::UTF8.GetByteCount($text)
    $stdout.Write("Content-Length: $bytes`r`n`r`n$text")
    $stdout.Flush()
}
function Read-Message {
    $length = -1
    while (($line = $stdin.ReadLine()) -ne $null) {
        if ($line -eq '') { break }
        if ($line -match '^Content-Length:\s*(\d+)') { $length = [int]$Matches[1] }
    }
    if ($length -lt 0) { return $null }
    $buffer = New-Object char[] $length
    $read = 0
    while ($read -lt $length) {
        $count = $stdin.Read($buffer, $read, $length - $read)
        if ($count -le 0) { break }
        $read += $count
    }
    if ($read -gt 0) { return -join $buffer[0..($read - 1)] }
    return ''
}
$path = $MainDart.Replace('\', '/')
while ($true) {
    $body = Read-Message
    if ($null -eq $body) { break }
    if ($body -eq '') { break }
    Write-Log $body
    $seq = 0
    if ($body -match '"seq":\s*(\d+)') { $seq = [int]$Matches[1] }
    $command = ''
    if ($body -match '"command":\s*"([^"]+)"') { $command = $Matches[1] }
    if ($command -eq 'initialize') {
        Send-Message ('{"seq":1,"type":"response","request_seq":' + $seq + ',"success":true,"command":"initialize"}')
        Send-Message '{"seq":2,"type":"event","event":"initialized","body":{}}'
    } elseif ($command -eq 'launch') {
        if ($Mode -eq 'launch-fail') {
            Send-Message ('{"seq":3,"type":"response","request_seq":' + $seq + ',"success":false,"command":"launch","message":"device not found"}')
        } else {
            Send-Message ('{"seq":3,"type":"response","request_seq":' + $seq + ',"success":true,"command":"launch"}')
            if ($Mode -eq 'exit-on-launch') { exit 0 }
        }
    } elseif ($command -eq 'setBreakpoints') {
        $line = 12
        if ($body -match '"line":\s*(\d+)') { $line = [int]$Matches[1] }
        if ($Mode -eq 'unverified') {
            $points = '{"verified":false,"line":' + $line + ',"message":"no executable code at line ' + $line + '"}'
        } else {
            $points = '{"verified":true,"line":' + $line + '}'
        }
        Send-Message ('{"seq":4,"type":"response","request_seq":' + $seq + ',"success":true,"command":"setBreakpoints","body":{"breakpoints":[' + $points + ']}}')
    } elseif ($command -eq 'configurationDone') {
        Send-Message ('{"seq":5,"type":"response","request_seq":' + $seq + ',"success":true,"command":"configurationDone"}')
        Send-Message '{"seq":6,"type":"event","event":"stopped","body":{"reason":"breakpoint","threadId":1,"allThreadsStopped":true}}'
    } elseif ($command -eq 'threads') {
        Send-Message ('{"seq":7,"type":"response","request_seq":' + $seq + ',"success":true,"command":"threads","body":{"threads":[{"id":1,"name":"main"},{"id":2,"name":"worker"}]}}')
    } elseif ($command -eq 'stackTrace') {
        Send-Message ('{"seq":8,"type":"response","request_seq":' + $seq + ',"success":true,"command":"stackTrace","body":{"stackFrames":[{"id":100,"name":"main","source":{"name":"main.dart","path":"' + $path + '"},"line":12,"column":3},{"id":101,"name":"_runApp","source":{"name":"main.dart","path":"' + $path + '"},"line":3,"column":1}],"totalFrames":2}}')
    } elseif ($command -eq 'scopes') {
        if ($Mode -eq 'scopes-fail') {
            Send-Message ('{"seq":9,"type":"response","request_seq":' + $seq + ',"success":false,"command":"scopes","message":"frame expired"}')
        } else {
            Send-Message ('{"seq":9,"type":"response","request_seq":' + $seq + ',"success":true,"command":"scopes","body":{"scopes":[{"name":"Locals","variablesReference":1000,"expensive":false}]}}')
        }
    } elseif ($command -eq 'variables') {
        Send-Message ('{"seq":10,"type":"response","request_seq":' + $seq + ',"success":true,"command":"variables","body":{"variables":[{"name":"count","value":"2","variablesReference":0},{"name":"label","value":"hi","variablesReference":0}]}}')
    } elseif ($command -eq 'disconnect') {
        Send-Message ('{"seq":11,"type":"response","request_seq":' + $seq + ',"success":true,"command":"disconnect"}')
    } else {
        Send-Message ('{"seq":12,"type":"response","request_seq":' + $seq + ',"success":true,"command":"' + $command + '"}')
    }
}
"#;

    #[cfg(windows)]
    fn flutter_project(root: &Path) -> PathBuf {
        let main = root.join("lib").join("main.dart");
        std::fs::create_dir_all(main.parent().unwrap()).unwrap();
        std::fs::write(&main, "void main() {\n  runApp();\n}\n").unwrap();
        main
    }

    /// Register the Dart & Flutter fixture as a real plugin manifest, then
    /// point its Dart adapter at the in-test fake adapter process. The Flutter
    /// run configuration comes from the same manifest.
    #[cfg(windows)]
    fn register_flutter_debug_adapter(
        studio: &mut Studio,
        script: &Path,
        log: &Path,
        mode: &str,
        main_dart: &Path,
    ) {
        let manifest = crate::pluginmanifest::parse(
            "id = \"dart-flutter\"\napi = 305\ncapabilities = [\"spawn\"]\n\
             [contributes.dap.dart]\ncommand = \"flutter\"\nargs = [\"debug-adapter\"]\n\
             [contributes.run.flutter]\nlabel = \"Flutter Run\"\n\
             command = \"flutter run -d {device}\"\nrequires = [\"device\"]\n",
        )
        .unwrap();
        studio.plugin_registry.add_manifest(&manifest);
        if let Some(adapter) = studio
            .plugin_registry
            .dap
            .iter_mut()
            .find(|adapter| adapter.language == "dart")
        {
            adapter.command = "powershell".to_string();
            adapter.args = vec![
                "-NoProfile".to_string(),
                "-NonInteractive".to_string(),
                "-ExecutionPolicy".to_string(),
                "Bypass".to_string(),
                "-File".to_string(),
                script.display().to_string(),
                "-Log".to_string(),
                log.display().to_string(),
                "-MainDart".to_string(),
                main_dart.display().to_string(),
                "-Mode".to_string(),
                mode.to_string(),
            ];
        }
        studio.refresh_plugin_configs();
        let index = studio
            .configs
            .iter()
            .position(|config| {
                config
                    .plugin_run
                    .as_ref()
                    .is_some_and(|run| run.key == "flutter")
            })
            .expect("the Flutter Run configuration is registered");
        studio.select_config(index);
    }

    /// Poll the Studio (bounded adapter messages) until `done` is true.
    #[cfg(windows)]
    fn poll_until(studio: &mut Studio, label: &str, mut done: impl FnMut(&Studio) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            studio.poll();
            if done(studio) {
                return;
            }
            if std::time::Instant::now() >= deadline {
                panic!(
                    "timed out waiting for {label}: state={:?} banner={:?} pending={:?} output={:?}",
                    studio.debug.state,
                    studio.banner,
                    studio.dap_pending,
                    studio.dap_output
                );
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }

    /// Poll until the adapter log contains `needle`.
    #[cfg(windows)]
    fn wait_for_adapter_log(studio: &mut Studio, log: &Path, needle: &str) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            studio.poll();
            let text = std::fs::read_to_string(log).unwrap_or_default();
            if text.contains(needle) {
                return;
            }
            if std::time::Instant::now() >= deadline {
                panic!("timed out waiting for {needle:?} in the adapter log: {text}");
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }

    #[cfg(windows)]
    fn start_full_flutter_session(label: &str, mode: &str) -> (Studio, PathBuf, PathBuf, PathBuf) {
        let root = scratch(label);
        let main = flutter_project(&root);
        let mut studio = studio_for(&root);
        let script = root.join("fake_full_adapter.ps1");
        let log = root.join("adapter.log");
        std::fs::write(&script, FULL_ADAPTER).unwrap();
        register_flutter_debug_adapter(&mut studio, &script, &log, mode, &main);
        studio.request_file(&main);
        studio.selected_device = Some("emulator-5554".to_string());
        (studio, root, main, log)
    }

    #[cfg(windows)]
    #[test]
    fn debug_active_selects_the_dart_adapter_for_a_flutter_configuration() {
        let (mut studio, root, main, log) = start_full_flutter_session("dart-debug-select", "full");
        let summary = studio
            .debug_active()
            .expect("a Flutter configuration starts the Dart adapter");
        assert!(summary.contains("dart debug adapter started"), "{summary}");
        assert!(studio.dap_debugging());
        assert_eq!(studio.dap_language.as_deref(), Some("dart"));
        assert!(
            studio.debug_client.is_none(),
            "a Dart session must not attach JDWP"
        );

        wait_for_adapter_log(&mut studio, &log, "\"command\":\"launch\"");
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains("\"command\":\"initialize\""), "{text}");
        assert!(text.contains("\"deviceId\":\"emulator-5554\""), "{text}");
        assert!(text.contains("main.dart"), "{text}");

        studio.stop_debug_session();
        assert!(!studio.dap_debugging());
        assert_eq!(studio.debug.state, SessionState::Stopped);
        let _ = std::fs::remove_dir_all(&root);
        let _ = main;
    }

    #[cfg(windows)]
    #[test]
    fn dart_debug_session_pauses_loads_stack_variables_and_continues() {
        let (mut studio, root, main, log) = start_full_flutter_session("dart-debug-full", "full");
        let main_fwd = main.to_string_lossy().replace('\\', "/");
        // Breakpoint set before the session starts (gutter path).
        studio.toggle_breakpoint_at_line(12);
        let summary = studio.debug_active().expect("the Dart session starts");
        assert!(summary.contains("dart debug adapter started"), "{summary}");

        poll_until(&mut studio, "paused with variables", |studio| {
            studio.debug.is_paused() && !studio.debug.variables.is_empty()
        });

        let text = std::fs::read_to_string(&log).unwrap();
        for needle in [
            "\"command\":\"initialize\"",
            "\"command\":\"launch\"",
            "\"command\":\"setBreakpoints\"",
            "\"line\":12",
            "\"command\":\"configurationDone\"",
            "\"command\":\"threads\"",
            "\"command\":\"stackTrace\"",
            "\"command\":\"scopes\"",
            "\"command\":\"variables\"",
        ] {
            assert!(text.contains(needle), "adapter log lacks {needle}: {text}");
        }

        // The paused breakpoint is verified on the adapter's line.
        let breakpoint = studio
            .debug
            .breakpoints
            .iter()
            .find(|breakpoint| breakpoint.line == 12)
            .expect("the breakpoint is kept");
        assert_eq!(breakpoint.state, BreakpointState::Verified { line: 12 });

        // The paused Dart source opened at line 12.
        assert_eq!(
            studio.doc().map(|doc| doc.file_name()),
            Some("main.dart".to_string())
        );
        assert_eq!(studio.cursor.0, 12);

        // State, threads, frames and variables came from the adapter.
        assert_eq!(studio.debug.state, SessionState::Paused);
        assert_eq!(studio.debug.paused_thread, Some(1));
        assert_eq!(studio.debug.threads.len(), 2);
        assert_eq!(studio.debug.threads[0].name, "main");
        assert!(studio.debug.threads[0].suspended);
        assert_eq!(studio.debug.frames.len(), 2);
        assert_eq!(studio.debug.frames[0].method, "main");
        assert_eq!(studio.debug.frames[0].line, Some(12));
        assert_eq!(
            studio.debug.frames[0].file.as_deref(),
            Some(main_fwd.as_str())
        );
        assert_eq!(studio.debug.selected_frame, 0);
        assert!(studio
            .debug
            .variables
            .iter()
            .any(|variable| variable.name == "count" && variable.value == "2"));

        // Selecting another frame requests its scopes and opens its source.
        studio.select_dap_frame(1).unwrap();
        poll_until(&mut studio, "frame variables reloaded", |studio| {
            studio.debug.selected_frame == 1 && !studio.debug.variables.is_empty()
        });
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains("\"frameId\":101"), "{text}");
        assert_eq!(studio.cursor.0, 3);

        // Continue resumes the session.
        let seq = studio.debug_dap_continue().unwrap();
        assert!(seq > 0);
        assert_eq!(studio.debug.state, SessionState::Running);
        wait_for_adapter_log(&mut studio, &log, "\"command\":\"continue\"");

        studio.stop_debug_session();
        assert!(!studio.dap_debugging());
        assert_eq!(studio.debug.state, SessionState::Stopped);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn dart_breakpoint_changes_are_sent_during_a_session() {
        let (mut studio, root, _main, log) = start_full_flutter_session("dart-debug-bp", "full");
        studio.debug_active().unwrap();
        poll_until(&mut studio, "paused", |studio| {
            studio.debug.is_paused() && !studio.debug.variables.is_empty()
        });

        // Add a breakpoint while the session is paused: one setBreakpoints.
        studio.toggle_breakpoint_at_line(5);
        wait_for_adapter_log(&mut studio, &log, "\"breakpoints\":[{\"line\":5}]");
        // Remove it again: an empty list clears it on the adapter.
        studio.toggle_breakpoint_at_line(5);
        wait_for_adapter_log(&mut studio, &log, "\"breakpoints\":[]");

        studio.stop_debug_session();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn unverified_dart_breakpoint_is_marked_rejected_with_the_adapter_message() {
        let (mut studio, root, _main, _log) =
            start_full_flutter_session("dart-debug-unverified", "unverified");
        studio.toggle_breakpoint_at_line(12);
        studio.debug_active().unwrap();
        poll_until(&mut studio, "breakpoint verdict", |studio| {
            studio
                .debug
                .breakpoints
                .first()
                .is_some_and(|breakpoint| breakpoint.state == BreakpointState::Rejected)
        });
        let breakpoint = &studio.debug.breakpoints[0];
        assert_eq!(breakpoint.state, BreakpointState::Rejected);
        assert_eq!(
            breakpoint.message.as_deref(),
            Some("no executable code at line 12")
        );
        studio.stop_debug_session();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn launch_failure_ends_the_dart_session_with_an_error() {
        let (mut studio, root, _main, _log) =
            start_full_flutter_session("dart-debug-launch-fail", "launch-fail");
        studio.debug_active().unwrap();
        poll_until(&mut studio, "session ended", |studio| {
            !studio.dap_debugging()
        });
        assert_eq!(studio.debug.state, SessionState::Failed);
        match &studio.banner {
            Some(Banner::Error(message)) => {
                assert!(message.contains("Debug launch failed"), "{message}");
                assert!(message.contains("device not found"), "{message}");
            }
            other => panic!("expected an error banner, got {other:?}"),
        }
        assert!(studio.debug.frames.is_empty());
        assert!(studio.dap_pending.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn unexpected_adapter_exit_marks_the_dart_session_failed() {
        let (mut studio, root, _main, _log) =
            start_full_flutter_session("dart-debug-exit", "exit-on-launch");
        studio.debug_active().unwrap();
        poll_until(&mut studio, "adapter exit noticed", |studio| {
            !studio.dap_debugging()
        });
        assert_eq!(studio.debug.state, SessionState::Failed);
        match &studio.banner {
            Some(Banner::Error(message)) => {
                assert!(message.contains("exited unexpectedly"), "{message}");
            }
            other => panic!("expected an error banner, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn failed_scopes_request_is_reported_and_keeps_the_pause() {
        let (mut studio, root, _main, _log) =
            start_full_flutter_session("dart-debug-scopes-fail", "scopes-fail");
        studio.debug_active().unwrap();
        poll_until(
            &mut studio,
            "scopes failure",
            |studio| matches!(&studio.banner, Some(Banner::Error(message)) if message.contains("DAP scopes failed")),
        );
        match &studio.banner {
            Some(Banner::Error(message)) => {
                assert!(message.contains("frame expired"), "{message}");
            }
            other => panic!("expected an error banner, got {other:?}"),
        }
        assert_eq!(studio.debug.state, SessionState::Paused);
        assert_eq!(studio.debug.frames.len(), 2);
        studio.stop_debug_session();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn dart_step_and_pause_commands_reach_the_adapter() {
        let (mut studio, root, _main, log) = start_full_flutter_session("dart-debug-steps", "full");
        studio.debug_active().unwrap();
        poll_until(&mut studio, "paused", |studio| studio.debug.is_paused());

        for (kind, command) in [
            (StepKind::Over, "next"),
            (StepKind::Into, "stepIn"),
            (StepKind::Out, "stepOut"),
        ] {
            assert!(studio.debug.on_paused(1), "paused again for {command}");
            let seq = studio
                .debug_dap_step(kind)
                .unwrap_or_else(|error| panic!("{command} failed: {error}"));
            assert!(seq > 0, "{command} got a sequence number");
            assert_eq!(studio.debug.state, SessionState::Running);
            wait_for_adapter_log(&mut studio, &log, &format!("\"command\":\"{command}\""));
        }
        // Pause is sent for the selected thread while running.
        assert!(studio.debug.on_paused(1));
        studio.debug.set_state(SessionState::Running);
        studio.debug_dap_pause().unwrap();
        wait_for_adapter_log(&mut studio, &log, "\"command\":\"pause\"");

        studio.stop_debug_session();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn debug_active_refuses_flutter_without_a_device_and_a_config_without_adapter() {
        let (mut studio, root, _main, _log) =
            start_full_flutter_session("dart-debug-refuse", "full");
        studio.selected_device = None;
        let error = studio
            .debug_active()
            .expect_err("a Flutter configuration needs a device");
        assert!(error.contains("Select a device first"), "{error}");
        assert!(!studio.dap_debugging());

        // A plugin configuration whose plugin contributes no DAP adapter.
        let plain = crate::pluginmanifest::parse(
            "id = \"plain\"\napi = 305\n\
             [contributes.run.tool]\nlabel = \"Plain Tool\"\ncommand = \"echo hi\"\n",
        )
        .unwrap();
        studio.plugin_registry.add_manifest(&plain);
        studio.refresh_plugin_configs();
        let index = studio
            .configs
            .iter()
            .position(|config| config.label == "Plain Tool")
            .expect("the plain plugin configuration is registered");
        studio.select_config(index);
        let error = studio
            .debug_active()
            .expect_err("a configuration without an adapter must not start");
        assert!(error.contains("cannot be debugged"), "{error}");
        assert!(!studio.dap_debugging());

        // A Gradle configuration keeps the JDWP path (here: no device).
        studio.configs = vec![crate::studio::RunConfig {
            label: "app · debug".to_string(),
            task: ":app:assembleDebug".to_string(),
            module: ":app".to_string(),
            variant: "debug".to_string(),
            module_dir: root.join("app"),
            application_id: "com.example.app".to_string(),
            plugin_run: None,
        }];
        studio.select_config(0);
        let error = studio.debug_active().expect_err("JDWP needs a device too");
        assert_eq!(error, "Select a device first.");
        assert!(!studio.dap_debugging());

        let _ = std::fs::remove_dir_all(&root);
    }

    /// Fake adapter whose `terminate` handler takes 300 ms (like the Flutter
    /// adapter waiting for `flutter run` to stop the app) and writes a marker
    /// file before answering. `disconnect` is answered and exits.
    #[cfg(windows)]
    const STOP_MARKER_ADAPTER: &str = r#"
param([string]$Log, [string]$Marker)
$stdin = [Console]::In
$stdout = [Console]::Out
function Send-Message([string]$text) {
    $bytes = [Text.Encoding]::UTF8.GetByteCount($text)
    $stdout.Write("Content-Length: $bytes`r`n`r`n$text")
    $stdout.Flush()
}
while ($true) {
    $length = -1
    while (($line = $stdin.ReadLine()) -ne $null) {
        if ($line -eq '') { break }
        if ($line -match '^Content-Length:\s*(\d+)') { $length = [int]$Matches[1] }
    }
    if ($length -lt 0) { break }
    $buffer = New-Object char[] $length
    $read = 0
    while ($read -lt $length) {
        $count = $stdin.Read($buffer, $read, $length - $read)
        if ($count -le 0) { break }
        $read += $count
    }
    if ($read -gt 0) { $body = -join $buffer[0..($read - 1)] } else { $body = '' }
    Add-Content -Path $Log -Value $body
    $seq = 0
    if ($body -match '"seq":\s*(\d+)') { $seq = [int]$Matches[1] }
    $command = ''
    if ($body -match '"command":\s*"([^"]+)"') { $command = $Matches[1] }
    if ($command -eq 'initialize') {
        Send-Message ('{"seq":1,"type":"response","request_seq":' + $seq + ',"success":true,"command":"initialize"}')
        Send-Message '{"seq":2,"type":"event","event":"initialized","body":{}}'
    } elseif ($command -eq 'launch') {
        Send-Message ('{"seq":3,"type":"response","request_seq":' + $seq + ',"success":true,"command":"launch"}')
    } elseif ($command -eq 'terminate') {
        Start-Sleep -Milliseconds 300
        Set-Content -Path $Marker -Value 'app-stopped'
        Send-Message ('{"seq":4,"type":"response","request_seq":' + $seq + ',"success":true,"command":"terminate"}')
    } elseif ($command -eq 'disconnect') {
        Send-Message ('{"seq":5,"type":"response","request_seq":' + $seq + ',"success":true,"command":"disconnect"}')
        exit 0
    } else {
        Send-Message ('{"seq":6,"type":"response","request_seq":' + $seq + ',"success":true,"command":"' + $command + '"}')
    }
}
"#;

    #[cfg(windows)]
    #[test]
    fn stop_sends_terminate_and_waits_for_the_adapter_to_stop_the_app() {
        let root = scratch("dart-debug-stop-terminate");
        let main = flutter_project(&root);
        let mut studio = studio_for(&root);
        let script = root.join("stop_marker_adapter.ps1");
        let log = root.join("adapter.log");
        let marker = root.join("app-stopped.txt");
        std::fs::write(&script, STOP_MARKER_ADAPTER).unwrap();
        let manifest = crate::pluginmanifest::parse(
            "id = \"dart-flutter\"\napi = 305\ncapabilities = [\"spawn\"]\n\
             [contributes.dap.dart]\ncommand = \"flutter\"\nargs = [\"debug-adapter\"]\n\
             [contributes.run.flutter]\nlabel = \"Flutter Run\"\n\
             command = \"flutter run -d {device}\"\nrequires = [\"device\"]\n",
        )
        .unwrap();
        studio.plugin_registry.add_manifest(&manifest);
        if let Some(adapter) = studio
            .plugin_registry
            .dap
            .iter_mut()
            .find(|adapter| adapter.language == "dart")
        {
            adapter.command = "powershell".to_string();
            adapter.args = vec![
                "-NoProfile".to_string(),
                "-NonInteractive".to_string(),
                "-ExecutionPolicy".to_string(),
                "Bypass".to_string(),
                "-File".to_string(),
                script.display().to_string(),
                "-Log".to_string(),
                log.display().to_string(),
                "-Marker".to_string(),
                marker.display().to_string(),
            ];
        }
        studio.refresh_plugin_configs();
        let index = studio
            .configs
            .iter()
            .position(|config| {
                config
                    .plugin_run
                    .as_ref()
                    .is_some_and(|run| run.key == "flutter")
            })
            .expect("the Flutter Run configuration is registered");
        studio.select_config(index);
        studio.request_file(&main);
        studio.selected_device = Some("emulator-5554".to_string());
        studio.debug_active().expect("the Dart session starts");

        studio.stop_debug_session();
        assert!(!studio.dap_debugging(), "the Dart adapter was not stopped");
        // The adapter answered terminate only after its 300 ms stop work:
        // the marker proves the session waited instead of killing it at once.
        assert!(
            marker.is_file(),
            "the adapter was killed before it stopped the app; log: {}",
            std::fs::read_to_string(&log).unwrap_or_default()
        );
        let text = std::fs::read_to_string(&log).unwrap();
        let terminate_at = text
            .find("\"command\":\"terminate\"")
            .unwrap_or_else(|| panic!("no terminate request in the adapter log: {text}"));
        let disconnect_at = text
            .find("\"command\":\"disconnect\"")
            .unwrap_or_else(|| panic!("no disconnect request in the adapter log: {text}"));
        assert!(
            terminate_at < disconnect_at,
            "terminate must precede disconnect: {text}"
        );
        assert!(
            text.contains("\"terminateDebuggee\":true"),
            "disconnect must ask to terminate the debuggee: {text}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn shutdown_message_matching_only_accepts_shutdown_messages() {
        assert!(shutdown_message_done(
            r#"{"type":"response","request_seq":7,"command":"terminate"}"#,
            Some(7)
        ));
        assert!(!shutdown_message_done(
            r#"{"type":"response","request_seq":6,"command":"threads"}"#,
            Some(7)
        ));
        assert!(shutdown_message_done(
            r#"{"type":"response","command":"disconnect"}"#,
            None
        ));
        assert!(!shutdown_message_done(
            r#"{"type":"response","command":"terminate"}"#,
            None
        ));
        assert!(shutdown_message_done(
            r#"{"type":"event","event":"terminated"}"#,
            Some(3)
        ));
        assert!(shutdown_message_done(
            r#"{"type":"event","event":"exited"}"#,
            None
        ));
        assert!(!shutdown_message_done(
            r#"{"type":"event","event":"output"}"#,
            Some(3)
        ));
        assert!(!shutdown_message_done("not json", None));
    }

    #[cfg(windows)]
    #[test]
    fn switching_projects_stops_the_running_dart_adapter() {
        let (mut studio, root, _main, _log) =
            start_full_flutter_session("dart-debug-switch", "full");
        studio.debug_active().unwrap();
        poll_until(&mut studio, "paused", |studio| studio.debug.is_paused());
        let summary = studio.dap_client.as_ref().unwrap().summary();
        let pid: u32 = summary
            .split("pid ")
            .nth(1)
            .and_then(|rest| rest.split(',').next())
            .and_then(|pid| pid.trim().parse().ok())
            .unwrap_or_else(|| panic!("no pid in adapter summary: {summary}"));
        assert!(process_alive(pid), "adapter process {pid} is running");

        let other = root.join("other-project");
        std::fs::create_dir_all(&other).unwrap();
        studio.load_project(&other);

        assert!(!studio.dap_debugging(), "the adapter client is dropped");
        assert!(
            !process_alive(pid),
            "adapter process {pid} survived the project switch"
        );
        assert_eq!(
            studio.dap_request("threads", "{}").unwrap_err(),
            "No Dart debug adapter is running."
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
