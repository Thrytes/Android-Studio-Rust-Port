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
}
