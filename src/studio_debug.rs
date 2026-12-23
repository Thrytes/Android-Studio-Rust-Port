//! Debugger session methods on [Studio].
//!
//! Split out of studio.rs to keep that file manageable; the methods are a
//! verbatim move and share Studio's fields through pub(crate) access.

use crate::studio::{Banner, SessionTransport, Studio};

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
    pub fn stop_dap_session(&mut self) {
        // Drop the receiver first: the reader thread has nobody left to
        // deliver to, and kill() joins it after terminating the child.
        self.dap_events = None;
        if let Some(mut client) = self.dap_client.take() {
            client.kill();
        }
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
}
