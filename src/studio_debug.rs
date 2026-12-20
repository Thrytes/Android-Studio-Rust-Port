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
            let mut client = crate::debugger_client::DebuggerClient::new(SessionTransport(
                Box::new(transport),
            ));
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
            self.debug
                .set_state(crate::debugger::SessionState::Running);
            Ok(format!(
                "{vm_name} {vm_version} ({description}) - attached to pid {pid}"
            ))
        })();
        if result.is_err() {
            let _ = crate::adb::forward_remove(&adb, &serial, port);
        }
        result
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
            prepared.command_set == command.command_set
                && prepared.command == command.command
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
            && !self.debug.threads.iter().any(|thread| thread.id == thread_id)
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
}
