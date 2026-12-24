//! Java debugger session model and JDWP command payloads.
//!
//! The session is UI-agnostic: it owns the connection state, the breakpoints
//! the user asked for, and the stack/locals snapshot taken while a thread is
//! suspended. The command builders return only the payload of one JDWP
//! command; packet framing (length, id, flags) belongs to the transport, so
//! these functions stay small and can be checked byte-for-byte.
//!
//! JDWP data comes from the device, so the parser in this module treats its
//! input as untrusted: it is `std`-only and never panics on truncated bytes.

use std::path::{Path, PathBuf};

use crate::debug_values::{format_value, parse_variables};
use crate::debugger_client::DebugEvent;

/// Lifecycle of one breakpoint after it has been sent to the VM.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BreakpointState {
    /// Request sent, no reply yet.
    Pending,
    /// VM accepted the request and resolved it to this source line.
    Verified { line: usize },
    /// VM refused the request (bad location, unloaded class, ...).
    Rejected,
}

/// One user breakpoint, keyed by source location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Breakpoint {
    pub path: PathBuf,
    pub line: usize,
    /// JDWP request id from the `EventRequest.Set` reply, once it arrives.
    pub request_id: Option<u32>,
    pub state: BreakpointState,
    /// Optional condition; the VM suspends only when it evaluates true.
    pub condition: Option<String>,
    /// Object id of the condition string in the target VM, from
    /// `VirtualMachine.CreateString`.
    pub expression_id: Option<u64>,
    /// Logpoint template: print instead of suspending when set.
    pub log_template: Option<String>,
    /// User intent: a disabled breakpoint is kept but never binds.
    pub enabled: bool,
    /// Temporary global-mute flag; cleared requests rebind on unmute.
    pub muted: bool,
    /// Adapter explanation for an unresolved breakpoint (DAP sessions only).
    pub message: Option<String>,
}

/// Connection state of the debugger front end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionState {
    Disconnected,
    Attaching,
    WaitingForVm,
    Running,
    /// The VM suspended on a breakpoint or step and a thread is selected.
    Paused,
    /// The VM suspended without an event driving it (attach-time suspend).
    Suspended,
    Stopping,
    /// The debuggee VM exited, or the session was stopped on purpose.
    Stopped,
    Failed,
}

/// Which way a single step moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepKind {
    /// Into the next call.
    Into,
    /// Over the next call.
    Over,
    /// Out of the current method.
    Out,
}

impl StepKind {
    /// `JDWP.StepDepth` value for this kind.
    fn depth(self) -> u32 {
        match self {
            Self::Into => STEP_INTO,
            Self::Over => STEP_OVER,
            Self::Out => STEP_OUT,
        }
    }
}

/// One Java thread reported by the VM.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadInfo {
    pub id: u64,
    pub name: String,
    pub suspended: bool,
}

/// One entry in a suspended thread's call stack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackFrame {
    pub id: u64,
    pub class: String,
    pub method: String,
    pub file: Option<String>,
    pub line: Option<usize>,
}

/// One local variable shown in the variables view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalVariable {
    pub name: String,
    pub value: String,
}

/// Everything the debugger panel needs to render one session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DebugSession {
    pub state: SessionState,
    pub breakpoints: Vec<Breakpoint>,
    pub threads: Vec<ThreadInfo>,
    pub frames: Vec<StackFrame>,
    pub selected_thread: usize,
    pub selected_frame: usize,
    pub variables: Vec<LocalVariable>,
    /// Thread the VM suspended on, once an event has been applied.
    pub paused_thread: Option<u64>,
    /// Request id of the active single-step request, when one is known.
    pub step_request_id: Option<u32>,
    /// Text of the last successfully decoded expression evaluation.
    pub evaluation: Option<String>,
    /// Lines printed by logpoints; bounded and never a suspension.
    pub log: crate::logpoint::LogBuffer,
    /// Coroutine listing, filter and selection for the coroutine panel.
    pub coroutines: crate::coroutinedbg::CoroutineView,
    /// Open Smart Step Into popup, when the user is choosing a call.
    pub smart_step: Option<crate::smartstep::StepPopup>,
    /// Named watch expressions, re-evaluated on each pause.
    pub watches: Vec<crate::watches::Watch>,
    /// Last refresh result per watch name; `None` means it failed.
    pub watch_results: Vec<(String, Option<String>)>,
    /// Line a run-to-cursor temporary breakpoint is armed for, once.
    pub run_cursor: Option<usize>,
}

impl DebugSession {
    pub fn new() -> Self {
        Self {
            state: SessionState::Disconnected,
            breakpoints: Vec::new(),
            threads: Vec::new(),
            frames: Vec::new(),
            selected_thread: 0,
            selected_frame: 0,
            variables: Vec::new(),
            paused_thread: None,
            step_request_id: None,
            evaluation: None,
            log: crate::logpoint::LogBuffer::new(500),
            coroutines: crate::coroutinedbg::CoroutineView::new(),
            smart_step: None,
            watches: Vec::new(),
            watch_results: Vec::new(),
            run_cursor: None,
        }
    }

    /// Add the breakpoint if absent, remove it if present.
    ///
    /// Returns `true` when a breakpoint was added. Matching is on the exact
    /// path and line so toggling the same gutter line twice is a no-op pair.
    pub fn toggle_breakpoint(&mut self, path: &Path, line: usize) -> bool {
        let existing = self
            .breakpoints
            .iter()
            .position(|breakpoint| breakpoint.path.as_path() == path && breakpoint.line == line);
        match existing {
            Some(index) => {
                self.breakpoints.remove(index);
                false
            }
            None => {
                self.breakpoints.push(Breakpoint {
                    path: path.to_path_buf(),
                    line,
                    request_id: None,
                    state: BreakpointState::Pending,
                    condition: None,
                    expression_id: None,
                    log_template: None,
                    enabled: true,
                    muted: false,
                    message: None,
                });
                true
            }
        }
    }

    /// Set or clear the log template of the breakpoint at `path:line`.
    ///
    /// A logpoint prints its rendered template instead of pausing the app.
    /// The breakpoint is created when absent. Only a pending breakpoint can
    /// change, because a live request cannot be mutated. The template is
    /// validated before it is stored, so an unbalanced one changes nothing.
    pub fn set_breakpoint_log(
        &mut self,
        path: &Path,
        line: usize,
        template: Option<&str>,
    ) -> Result<(), String> {
        if let Some(text) = template {
            crate::logpoint::validate(&crate::logpoint::LogPoint {
                path: path.display().to_string(),
                line,
                template: text.to_string(),
            })?;
        }
        let index = match self
            .breakpoints
            .iter()
            .position(|breakpoint| breakpoint.path.as_path() == path && breakpoint.line == line)
        {
            Some(index) => index,
            None => {
                self.breakpoints.push(Breakpoint {
                    path: path.to_path_buf(),
                    line,
                    request_id: None,
                    condition: None,
                    expression_id: None,
                    log_template: None,
                    enabled: true,
                    muted: false,
                    state: BreakpointState::Pending,
                    message: None,
                });
                self.breakpoints.len() - 1
            }
        };
        let breakpoint = &mut self.breakpoints[index];
        if breakpoint.state != BreakpointState::Pending {
            return Err(
                "breakpoint is already bound; clear it before changing its log".to_string(),
            );
        }
        breakpoint.log_template = template.map(str::to_string);
        Ok(())
    }

    pub fn set_state(&mut self, state: SessionState) {
        self.state = state;
    }

    /// Start a fresh session view (threads, frames, variables, paused
    /// thread) in `state`. Breakpoints are kept: they belong to the user, not
    /// to one connection.
    pub fn begin_session(&mut self, state: SessionState) {
        self.state = state;
        self.threads.clear();
        self.frames.clear();
        self.variables.clear();
        self.selected_thread = 0;
        self.selected_frame = 0;
        self.paused_thread = None;
        self.step_request_id = None;
        self.evaluation = None;
    }

    /// True while a thread is suspended and its stack is on display.
    pub fn is_paused(&self) -> bool {
        matches!(self.state, SessionState::Paused | SessionState::Suspended)
    }

    /// True after a step was sent and before its completion event arrives.
    pub fn is_stepping(&self) -> bool {
        self.state == SessionState::Running && self.paused_thread.is_some()
    }

    /// Apply a VM suspension event.
    ///
    /// A suspend event only makes sense while the VM is live; in any other
    /// state it is stale traffic from a previous connection and is ignored.
    pub fn on_suspended(&mut self) {
        if matches!(
            self.state,
            SessionState::Attaching | SessionState::WaitingForVm | SessionState::Running
        ) {
            self.state = SessionState::Suspended;
        }
    }

    /// Apply a resume event: the VM is running again.
    pub fn on_resumed(&mut self) {
        if matches!(self.state, SessionState::Suspended | SessionState::Paused) {
            self.state = SessionState::Running;
            self.paused_thread = None;
            self.clear_thread_suspension();
        }
    }

    /// Clear the suspended flag on every known thread.
    fn clear_thread_suspension(&mut self) {
        for thread in &mut self.threads {
            thread.suspended = false;
        }
    }

    /// Enter the paused state on `thread_id` and reset the stack view.
    ///
    /// Returns `false` (and changes nothing) when the session is no longer
    /// live, so a stale event from an old connection cannot resurrect it.
    pub fn on_paused(&mut self, thread_id: u64) -> bool {
        if !matches!(
            self.state,
            SessionState::Attaching
                | SessionState::WaitingForVm
                | SessionState::Running
                | SessionState::Suspended
                | SessionState::Paused
        ) {
            return false;
        }
        self.state = SessionState::Paused;
        self.paused_thread = Some(thread_id);
        for thread in &mut self.threads {
            thread.suspended = thread.id == thread_id;
        }
        self.frames.clear();
        self.variables.clear();
        self.evaluation = None;
        self.selected_frame = 0;
        true
    }

    /// Apply one decoded JDWP event and return the commands to send next.
    ///
    /// A breakpoint or step event pauses on its thread and asks for that
    /// thread's frames; the reply is fed back through [`Self::load_frames`].
    /// VM death ends the session, VM start brings it back to running. Events
    /// the model does not act on produce no commands.
    pub fn on_event(&mut self, event: &DebugEvent, id_size: usize) -> Vec<JdwpCommand> {
        match event {
            DebugEvent::BreakpointHit { thread, .. } => {
                if !self.on_paused(*thread) {
                    return Vec::new();
                }
                vec![frames(*thread, 0, u32::MAX, id_size)]
            }
            DebugEvent::StepCompleted { thread } => {
                // Only the thread a step was sent for can finish it; a stale
                // event from an old connection must not move the session.
                if self.paused_thread != Some(*thread) || !self.on_paused(*thread) {
                    return Vec::new();
                }
                vec![frames(*thread, 0, u32::MAX, id_size)]
            }
            DebugEvent::VmDeath => {
                self.state = SessionState::Stopped;
                self.paused_thread = None;
                self.frames.clear();
                self.variables.clear();
                self.evaluation = None;
                self.selected_frame = 0;
                self.clear_thread_suspension();
                Vec::new()
            }
            DebugEvent::VmStarted => {
                if !matches!(self.state, SessionState::Stopped | SessionState::Failed) {
                    self.state = SessionState::Running;
                }
                Vec::new()
            }
            DebugEvent::ClassPrepare { .. } | DebugEvent::Unknown => Vec::new(),
        }
    }

    /// Record a logpoint hit without suspending the app.
    ///
    /// `path:line` selects the logpoint and `vars` are the hit frame's values.
    /// Returns the printed line, or `None` when no logpoint matches. Session
    /// state is untouched: a caller that suspended the event thread for the
    /// evaluation only has to resume it after this returns.
    pub fn log_hit(
        &mut self,
        path: &Path,
        line: usize,
        vars: &[(String, String)],
    ) -> Option<String> {
        let point = self.breakpoints.iter().find_map(|breakpoint| {
            let template = breakpoint.log_template.clone()?;
            let point = crate::logpoint::LogPoint {
                path: breakpoint.path.display().to_string(),
                line: breakpoint.line,
                template,
            };
            crate::logpoint::matches(&point, path, line).then_some(point)
        })?;
        let hit = crate::logpoint::hit(&point, vars);
        self.log.push(hit.message.clone());
        Some(hit.message)
    }

    /// Load a coroutine listing into the coroutine panel.
    ///
    /// `listing` is a debugger/agent dump (`STATE name at File.kt:line`).
    /// Returns the header line: state summary plus filter and truncation
    /// counts when they apply.
    pub fn load_coroutines(&mut self, listing: &str) -> String {
        self.coroutines.load(listing);
        self.coroutines.header()
    }

    /// Select one coroutine by its listing index.
    pub fn select_coroutine(&mut self, index: usize) -> bool {
        self.coroutines.select(index)
    }

    /// Console plan that selects the frames and resumes the selected coroutine.
    ///
    /// `None` when nothing is selected or it is not suspended, because a
    /// running coroutine cannot be resumed.
    pub fn coroutine_resume_plan(&self) -> Option<Vec<String>> {
        let plan = crate::coroutinedbg::resume_plan(self.coroutines.selected()?);
        if plan.is_empty() {
            None
        } else {
            Some(plan)
        }
    }

    /// Open the Smart Step Into popup for a line and caret position.
    ///
    /// Returns one row per call candidate, or `None` when the line has no
    /// call. A previous popup is replaced.
    pub fn begin_smart_step(&mut self, line: &str, caret: usize) -> Option<Vec<String>> {
        let popup = crate::smartstep::StepPopup::open(line, caret)?;
        let rows = popup.rows();
        self.smart_step = Some(popup);
        Some(rows)
    }

    /// Move the Smart Step Into highlight; false when nothing changed.
    pub fn move_smart_step(&mut self, delta: isize) -> bool {
        self.smart_step
            .as_mut()
            .is_some_and(|popup| popup.move_by(delta))
    }

    /// Close the popup and return the chosen call.
    pub fn confirm_smart_step(&mut self) -> Option<crate::smartstep::CallSite> {
        self.smart_step.take()?.confirm().cloned()
    }

    /// Close the popup without stepping; true when one was open.
    pub fn cancel_smart_step(&mut self) -> bool {
        self.smart_step.take().is_some()
    }

    /// Add a named watch expression.
    ///
    /// Returns false for a duplicate name (the existing watch wins) or when
    /// either part is empty.
    pub fn add_watch(&mut self, name: &str, expression: &str) -> bool {
        let name = name.trim();
        let expression = expression.trim();
        if name.is_empty() || expression.is_empty() {
            return false;
        }
        let before = self.watches.len();
        self.watches = crate::watches::add(
            &self.watches,
            crate::watches::Watch {
                name: name.to_string(),
                expression: expression.to_string(),
            },
        );
        self.watches.len() > before
    }

    /// Remove a watch and its last result; false when the name was not there.
    pub fn remove_watch(&mut self, name: &str) -> bool {
        let before = self.watches.len();
        self.watches = crate::watches::remove(&self.watches, name);
        self.watch_results.retain(|(known, _)| known != name);
        self.watches.len() < before
    }

    /// Re-evaluate every watch against the selected frame's locals.
    ///
    /// Returns the panel summary. A failed expression stays as a `None` row so
    /// the panel can show which watch is not evaluable right now.
    pub fn refresh_watches(&mut self) -> String {
        let variables: Vec<(String, String)> = self
            .variables
            .iter()
            .map(|variable| (variable.name.clone(), variable.value.clone()))
            .collect();
        self.watch_results = crate::watches::refresh(&self.watches, |expression| {
            crate::evaluateexpr::evaluate_in_frame(expression, &variables).ok()
        });
        crate::watches::summary(&self.watch_results)
    }

    /// Arm run-to-cursor for a source line.
    ///
    /// The line snaps to the nearest executable one. Returns the console
    /// commands (`tbreak`, `continue`) the caller must execute.
    pub fn begin_run_to_cursor(
        &mut self,
        path: &str,
        text: &str,
        line: usize,
    ) -> Result<Vec<String>, String> {
        let plan = crate::runcursor::plan_nearest(path, text, line)?;
        self.run_cursor = Some(plan.line);
        Ok(plan.commands)
    }

    /// Clean up after a stop: delete the temporary breakpoint when the stop is
    /// the armed line.
    ///
    /// Returns the restore command, or `None` for an unrelated stop, in which
    /// case the armed line is kept for the next event.
    pub fn finish_run_to_cursor(&mut self, hit_line: usize, temporary_id: &str) -> Option<String> {
        if self.run_cursor != Some(hit_line) {
            return None;
        }
        self.run_cursor = None;
        Some(crate::runcursor::restore_plan(temporary_id))
    }

    /// Parse and store a `ThreadReference.Frames` reply, then select frame 0.
    ///
    /// Returns the number of frames stored. A truncated reply keeps the
    /// frames that were complete instead of failing the whole load.
    pub fn load_frames(&mut self, payload: &[u8], id_size: usize) -> usize {
        self.frames = parse_frames(payload, id_size);
        self.selected_frame = 0;
        self.variables.clear();
        self.evaluation = None;
        self.frames.len()
    }

    /// Select a frame by index, clearing the variables of the old selection.
    ///
    /// Returns `false` (and changes nothing) when the index is out of range.
    pub fn select_frame(&mut self, index: usize) -> bool {
        if index >= self.frames.len() {
            return false;
        }
        self.selected_frame = index;
        self.variables.clear();
        self.evaluation = None;
        true
    }

    /// Store the thread list from an `AllThreads` reply.
    ///
    /// Keeps the selected thread by id when it still exists, otherwise clamps
    /// to the list. The suspended flag follows the paused thread, so the
    /// selector is backed by the live session. Returns the thread count.
    pub fn apply_threads(&mut self, payload: &[u8], id_size: usize) -> usize {
        let selected_id = self
            .threads
            .get(self.selected_thread)
            .map(|thread| thread.id);
        let mut threads = parse_threads(payload, id_size);
        for thread in &mut threads {
            thread.suspended = self.paused_thread == Some(thread.id);
        }
        self.selected_thread = selected_id
            .and_then(|id| threads.iter().position(|thread| thread.id == id))
            .unwrap_or(0);
        self.threads = threads;
        self.threads.len()
    }

    /// Select a thread by index, clearing the stack shown for the old one.
    ///
    /// Returns `false` (and changes nothing) when the index is out of range.
    pub fn select_thread(&mut self, index: usize) -> bool {
        if index >= self.threads.len() {
            return false;
        }
        self.selected_thread = index;
        self.frames.clear();
        self.variables.clear();
        self.evaluation = None;
        self.selected_frame = 0;
        true
    }

    /// `ThreadReference.Frames` for the selected thread.
    ///
    /// The stack of any listed thread can be shown, not only the paused one,
    /// which is what switching the suspended-thread selector needs. `None`
    /// when no thread is selected.
    pub fn request_selected_thread_frames(&self, id_size: usize) -> Option<JdwpCommand> {
        let thread = self.threads.get(self.selected_thread)?;
        Some(frames(thread.id, 0, u32::MAX, id_size))
    }

    /// `StackFrame.GetValues` for the selected frame and paused thread.
    ///
    /// `slots` are local-variable slot numbers, normally taken from
    /// `Method.VariableTable`. Returns `None` when no frame or thread is
    /// selected, because the command would be meaningless.
    pub fn request_locals(&self, slots: &[u32], id_size: usize) -> Option<JdwpCommand> {
        let frame = self.frames.get(self.selected_frame)?;
        let thread = self.paused_thread?;
        Some(get_values(frame.id, thread, slots, id_size))
    }

    /// Store the locals from a `StackFrame.GetValues` reply.
    ///
    /// A malformed reply returns an error and leaves the previous variables
    /// untouched, so a bad packet never blanks the view.
    pub fn store_locals(&mut self, payload: &[u8], id_size: usize) -> Result<(), String> {
        let values = parse_variables(payload, id_size)?;
        self.variables = values
            .into_iter()
            .map(|value| LocalVariable {
                name: value.name,
                value: value.value,
            })
            .collect();
        Ok(())
    }

    /// `StackFrame.Evaluate` for one frame index and thread id.
    ///
    /// Returns `None` when the frame index is out of range, because the
    /// command would name a frame that does not exist.
    pub fn evaluate(
        &self,
        frame: usize,
        thread: u64,
        expression: &str,
        id_size: usize,
    ) -> Option<JdwpCommand> {
        let frame_id = self.frames.get(frame)?.id;
        Some(evaluate_expression(frame_id, thread, expression, id_size))
    }

    /// Store the tagged value from a `StackFrame.Evaluate` reply.
    ///
    /// A malformed reply returns an error and leaves the previous result
    /// untouched, so a bad packet never blanks the evaluator.
    pub fn store_evaluation(&mut self, payload: &[u8], id_size: usize) -> Result<String, String> {
        let value = parse_evaluation(payload, id_size)?;
        self.evaluation = Some(value.clone());
        Ok(value)
    }

    /// `ThreadReference.Step` one line over the current call.
    pub fn step_over(&self, id_size: usize) -> Option<JdwpCommand> {
        self.step_command(STEP_OVER, id_size)
    }

    /// `ThreadReference.Step` one line into the next call.
    pub fn step_into(&self, id_size: usize) -> Option<JdwpCommand> {
        self.step_command(STEP_INTO, id_size)
    }

    /// `ThreadReference.Step` out of the current method.
    pub fn step_out(&self, id_size: usize) -> Option<JdwpCommand> {
        self.step_command(STEP_OUT, id_size)
    }

    fn step_command(&self, depth: u32, id_size: usize) -> Option<JdwpCommand> {
        Some(step_thread(self.paused_thread?, depth, id_size))
    }

    /// Send a single step and start waiting for its completion event.
    ///
    /// The session must be paused on a thread. The returned command resumes
    /// the VM, so the state moves to `Running` while the thread id stays for
    /// the matching [`DebugEvent::StepCompleted`]. Returns `None` (and changes
    /// nothing) otherwise.
    pub fn begin_step(&mut self, kind: StepKind, id_size: usize) -> Option<JdwpCommand> {
        if !self.is_paused() {
            return None;
        }
        let thread = self.paused_thread?;
        self.state = SessionState::Running;
        Some(step_thread(thread, kind.depth(), id_size))
    }

    /// Resume the paused thread and return the session to `Running`.
    ///
    /// Returns `None` when no thread is paused.
    pub fn resume(&mut self, id_size: usize) -> Option<JdwpCommand> {
        let thread = self.paused_thread?;
        self.state = SessionState::Running;
        self.paused_thread = None;
        self.frames.clear();
        self.variables.clear();
        self.evaluation = None;
        self.selected_frame = 0;
        self.clear_thread_suspension();
        Some(resume_thread(thread, id_size))
    }

    /// Stop the debuggee: clear every event request this session knows about,
    /// then dispose the VM.
    ///
    /// The returned commands must be sent in order. The session moves to
    /// `Stopped` even if the transport later fails, because the user asked for
    /// the session to end.
    pub fn stop(&mut self) -> Vec<JdwpCommand> {
        let mut commands = self.clear_breakpoint_requests();
        if let Some(request_id) = self.step_request_id.take() {
            commands.push(clear_event_request(EVENT_SINGLE_STEP, request_id));
        }
        commands.push(dispose_vm());
        self.state = SessionState::Stopped;
        self.paused_thread = None;
        self.frames.clear();
        self.variables.clear();
        self.evaluation = None;
        self.selected_frame = 0;
        commands
    }

    /// Attach the VM-assigned request id to the breakpoint at `path:line`.
    ///
    /// Returns `false` when no breakpoint matches, e.g. because the user
    /// removed it while the request was in flight.
    pub fn record_breakpoint_request(&mut self, path: &Path, line: usize, request_id: u32) -> bool {
        match self
            .breakpoints
            .iter_mut()
            .find(|breakpoint| breakpoint.path.as_path() == path && breakpoint.line == line)
        {
            Some(breakpoint) => {
                breakpoint.request_id = Some(request_id);
                true
            }
            None => false,
        }
    }

    /// Store a condition on the pending breakpoint at `path:line`.
    ///
    /// Only pending breakpoints are accepted: a request already sent to the
    /// VM keeps its old modifier until it is cleared. Returns `false` when no
    /// pending breakpoint matches.
    pub fn set_breakpoint_condition(
        &mut self,
        path: &Path,
        line: usize,
        condition: Option<String>,
    ) -> bool {
        match self.breakpoints.iter_mut().find(|breakpoint| {
            breakpoint.path.as_path() == path
                && breakpoint.line == line
                && breakpoint.state == BreakpointState::Pending
        }) {
            Some(breakpoint) => {
                breakpoint.condition = condition;
                breakpoint.expression_id = None;
                true
            }
            None => false,
        }
    }

    /// Attach the target VM's condition-string id to the breakpoint at
    /// `path:line`, so the next bind uses a Conditional modifier.
    pub fn record_breakpoint_expression(
        &mut self,
        path: &Path,
        line: usize,
        expression_id: u64,
    ) -> bool {
        match self
            .breakpoints
            .iter_mut()
            .find(|breakpoint| breakpoint.path.as_path() == path && breakpoint.line == line)
        {
            Some(breakpoint) => {
                breakpoint.expression_id = Some(expression_id);
                true
            }
            None => false,
        }
    }

    /// Remember the request id of the active single-step request so
    /// [`Self::stop`] can clear it.
    pub fn record_step_request(&mut self, request_id: u32) {
        self.step_request_id = Some(request_id);
    }

    /// Clear every breakpoint whose request id is known.
    ///
    /// The ids are taken out of the breakpoints, so a second call produces no
    /// commands; the breakpoints themselves stay in the list.
    pub fn clear_breakpoint_requests(&mut self) -> Vec<JdwpCommand> {
        let mut commands = Vec::new();
        for breakpoint in &mut self.breakpoints {
            if let Some(request_id) = breakpoint.request_id.take() {
                commands.push(clear_event_request(EVENT_BREAKPOINT, request_id));
            }
        }
        commands
    }

    /// Mute every breakpoint and clear its VM request.
    ///
    /// Muting only the list would keep the VM delivering breakpoint events, so
    /// the request ids are cleared too. Returns the `EventRequest.Clear`
    /// commands to send. [`Self::unmute_all_breakpoints`] re-arms them.
    pub fn mute_all_breakpoints(&mut self) -> Vec<JdwpCommand> {
        for breakpoint in &mut self.breakpoints {
            breakpoint.muted = true;
        }
        self.clear_breakpoint_requests()
    }

    /// Unmute every breakpoint and mark cleared requests for rebinding.
    ///
    /// Returns how many breakpoints went back to `Pending`, so the caller can
    /// bind them again through [`Self::bind_classes`].
    pub fn unmute_all_breakpoints(&mut self) -> usize {
        let mut rebind = 0;
        for breakpoint in &mut self.breakpoints {
            breakpoint.muted = false;
            if breakpoint.enabled
                && breakpoint.request_id.is_none()
                && matches!(breakpoint.state, BreakpointState::Verified { .. })
            {
                breakpoint.state = BreakpointState::Pending;
                rebind += 1;
            }
        }
        rebind
    }

    /// True when a prepared class could satisfy a pending breakpoint.
    ///
    /// `signature` is the JNI name from a `ClassPrepare` event. Only the
    /// simple class name is compared, and `$` inner classes map to their
    /// outer source file (`Main.kt` holds `Main$Inner`), because the VM
    /// reports the real source file later with the line table. This is the
    /// cheap filter that decides whether a later-loaded class is worth
    /// resolving with [`Self::bind_class`].
    pub fn wants_class(&self, signature: &str) -> bool {
        let name = signature.trim_start_matches('L').trim_end_matches(';');
        let simple = name.rsplit('/').next().unwrap_or(name);
        let outer = simple.split('$').next().unwrap_or(simple);
        self.breakpoints.iter().any(|breakpoint| {
            breakpoint.state == BreakpointState::Pending
                && breakpoint.path.file_stem().and_then(|stem| stem.to_str()) == Some(outer)
        })
    }

    /// Bind pending breakpoints to a class the VM has prepared.
    ///
    /// The caller resolves `class` from the VM (source file, methods and line
    /// table) and may call this for classes loaded after the user set the
    /// breakpoint, or for classes already loaded when attaching. Every pending
    /// breakpoint whose file matches and whose line is executable yields one
    /// `EventRequest.Set`; it is then marked verified on that line, so a
    /// repeated call never duplicates a request. Lines the class does not
    /// report stay pending for another class with the same source file.
    pub fn bind_class(&mut self, class: &LoadedClass, id_size: usize) -> Vec<BoundBreakpoint> {
        let mut bound = Vec::new();
        for breakpoint in &mut self.breakpoints {
            if breakpoint.state != BreakpointState::Pending {
                continue;
            }
            if !breakpoint.enabled || breakpoint.muted {
                continue;
            }
            if !same_source(&breakpoint.path, &class.source) {
                continue;
            }
            let Some(executable) = class
                .lines
                .iter()
                .find(|executable| executable.line == breakpoint.line)
            else {
                continue;
            };
            // A logpoint prints instead of suspending, so it wins over a
            // condition; otherwise a conditional breakpoint needs the
            // condition string's object id in the target VM.
            let command = match &breakpoint.log_template {
                Some(template) => {
                    let point = crate::logpoint::LogPoint {
                        path: breakpoint.path.display().to_string(),
                        line: breakpoint.line,
                        template: template.clone(),
                    };
                    match crate::logpoint::event_request(
                        &point,
                        class.class_id,
                        executable.method_id,
                        executable.index,
                        id_size,
                    ) {
                        Ok(data) => JdwpCommand {
                            command_set: 15,
                            command: 1,
                            data,
                        },
                        Err(_) => {
                            // A template that cannot request anything must not
                            // silently become a plain (suspending) breakpoint.
                            breakpoint.state = BreakpointState::Rejected;
                            continue;
                        }
                    }
                }
                None => match &breakpoint.condition {
                    Some(condition) => {
                        let Some(expression_id) = breakpoint.expression_id else {
                            continue;
                        };
                        match crate::condbreak::event_request(
                            condition,
                            class.class_id,
                            executable.method_id,
                            executable.index,
                            expression_id,
                            id_size,
                        ) {
                            Ok(data) => command(15, 1, data),
                            Err(_) => {
                                breakpoint.state = BreakpointState::Rejected;
                                continue;
                            }
                        }
                    }
                    None => breakpoint_request(
                        0,
                        class.class_id,
                        executable.method_id,
                        executable.index,
                        id_size,
                    ),
                },
            };
            bound.push(BoundBreakpoint {
                path: breakpoint.path.clone(),
                line: breakpoint.line,
                command,
            });
            breakpoint.state = BreakpointState::Verified {
                line: executable.line,
            };
        }
        bound
    }

    /// Bind against every class resolved so far.
    ///
    /// Call it again after each later `ClassPrepare`: already-bound
    /// breakpoints are skipped, and a breakpoint set after its class loaded
    /// binds on the next call. This is what makes breakpoint binding survive
    /// classes that load after the breakpoint was set.
    pub fn bind_classes(
        &mut self,
        classes: &[LoadedClass],
        id_size: usize,
    ) -> Vec<BoundBreakpoint> {
        let mut bound = Vec::new();
        for class in classes {
            bound.extend(self.bind_class(class, id_size));
        }
        bound
    }
}

impl Default for DebugSession {
    fn default() -> Self {
        Self::new()
    }
}

/// One executable source line from a prepared class's method line table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutableLine {
    pub method_id: u64,
    /// Bytecode index of the line's first instruction.
    pub index: u64,
    pub line: usize,
}

/// A class the VM has prepared, with the source lines that are executable.
///
/// `source` is the path the project knows (`app/src/main/java/.../Main.kt`);
/// matching against a breakpoint tolerates a relative class path such as
/// `com/example/Main.kt` and Windows separators.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedClass {
    pub class_id: u64,
    /// JNI signature, e.g. `Lcom/example/Main;`.
    pub signature: String,
    pub source: PathBuf,
    pub lines: Vec<ExecutableLine>,
}

/// One breakpoint request produced by [`DebugSession::bind_class`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundBreakpoint {
    pub path: PathBuf,
    pub line: usize,
    /// `EventRequest.Set` to send; the reply id goes to
    /// [`DebugSession::record_breakpoint_request`].
    pub command: JdwpCommand,
}

/// Compare a breakpoint path with the source path a class reports.
///
/// Both sides are normalised to forward slashes, and a relative class path is
/// accepted as a suffix of an absolute project path. Windows paths are
/// compared case-insensitively, matching the file system.
fn same_source(breakpoint: &Path, class_source: &Path) -> bool {
    fn normalize(path: &Path) -> String {
        path.to_string_lossy()
            .replace('\\', "/")
            .trim_start_matches("./")
            .trim_end_matches('/')
            .to_ascii_lowercase()
    }
    let breakpoint = normalize(breakpoint);
    let class_source = normalize(class_source);
    !class_source.is_empty()
        && (breakpoint == class_source || breakpoint.ends_with(&format!("/{class_source}")))
}

/// One JDWP command ready for the transport to frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JdwpCommand {
    pub command_set: u8,
    pub command: u8,
    pub data: Vec<u8>,
}

/// Event kinds from `JDWP.EventKind`.
const EVENT_SINGLE_STEP: u8 = 1;
const EVENT_BREAKPOINT: u8 = 2;

/// `JDWP.SuspendPolicy`: suspend every thread in the VM.
const SUSPEND_ALL: u8 = 2;

/// Modifier kinds from the `EventRequest.Set` modifier list.
const MODIFIER_THREAD_ONLY: u8 = 3;
const MODIFIER_LOCATION_ONLY: u8 = 7;

/// `JDWP.TypeTag`: the location's class id names a class.
const TYPE_TAG_CLASS: u8 = 1;

/// `JDWP.StepDepth`: where a single step lands relative to the current frame.
const STEP_INTO: u32 = 0;
const STEP_OVER: u32 = 1;
const STEP_OUT: u32 = 2;

fn command(command_set: u8, command: u8, data: Vec<u8>) -> JdwpCommand {
    JdwpCommand {
        command_set,
        command,
        data,
    }
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn push_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_be_bytes());
}

/// Write an ID in the width the VM negotiated through `VirtualMachine.IDSizes`.
///
/// The protocol only defines 4- and 8-byte IDs. Anything else is a caller bug;
/// writing the full 8 bytes keeps the payload well formed instead of silently
/// dropping the high half of an id.
fn push_id(out: &mut Vec<u8>, value: u64, id_size: usize) {
    match id_size {
        4 => push_u32(out, value as u32),
        _ => push_u64(out, value),
    }
}

/// `VirtualMachine.Version` (command set 1, command 1).
pub fn virtual_machine_version() -> JdwpCommand {
    command(1, 1, Vec::new())
}

/// `VirtualMachine.IDSizes` (command set 1, command 7).
pub fn id_sizes() -> JdwpCommand {
    command(1, 7, Vec::new())
}

/// Classes-by-name lookup (command set 1, command 9).
///
/// `VirtualMachine.ClassesBySignature` (command set 1, command 2).
pub fn classes_by_name(name: &str) -> JdwpCommand {
    let signature = jni_signature(name);
    let mut data = Vec::with_capacity(4 + signature.len());
    push_u32(&mut data, signature.len() as u32);
    data.extend_from_slice(signature.as_bytes());
    command(1, 2, data)
}

/// `VirtualMachine.Resume` (command set 1, command 9).
pub fn resume_all() -> JdwpCommand {
    command(1, 9, Vec::new())
}

/// `ThreadReference.Frames` (command set 11, command 6).
pub fn frames(thread_id: u64, start: u32, length: u32, id_size: usize) -> JdwpCommand {
    // push_id writes at most 8 bytes, so cap the reserve at the real maximum
    // instead of trusting an arbitrary id_size with an allocation.
    let mut data = Vec::with_capacity(id_size.min(8) + 8);
    push_id(&mut data, thread_id, id_size);
    push_u32(&mut data, start);
    push_u32(&mut data, length);
    command(11, 6, data)
}

/// `VirtualMachine.AllThreads` (command set 1, command 4).
pub fn all_threads() -> JdwpCommand {
    command(1, 4, Vec::new())
}

/// `ThreadReference.Resume` (command set 11, command 3).
pub fn resume_thread(thread_id: u64, id_size: usize) -> JdwpCommand {
    let mut data = Vec::with_capacity(id_size.min(8));
    push_id(&mut data, thread_id, id_size);
    command(11, 3, data)
}

/// `ThreadReference.Suspend` (command set 11, command 2).
pub fn suspend_thread(thread_id: u64, id_size: usize) -> JdwpCommand {
    let mut data = Vec::with_capacity(id_size.min(8));
    push_id(&mut data, thread_id, id_size);
    command(11, 2, data)
}

/// `EventRequest.Set` (command set 15, command 1) for a breakpoint.
///
/// Layout, per the JDWP protocol spec:
/// `eventKind (1)`, `suspendPolicy (1)`, `modifiers (4)`, then one
/// LocationOnly modifier: `modKind (1)` and a location
/// (`type tag (1)`, `classID`, `methodID`, `index (8)`).
///
/// The request id is assigned by the VM in the reply, so the caller's
/// provisional id is only used to correlate that reply and is not encoded here.
pub fn breakpoint_request(
    request_id: u32,
    class_id: u64,
    method_id: u64,
    index: u64,
    id_size: usize,
) -> JdwpCommand {
    let _ = request_id;

    let mut data = Vec::with_capacity(8 + id_size.min(8) * 2 + 8);
    data.push(EVENT_BREAKPOINT);
    data.push(SUSPEND_ALL);
    push_u32(&mut data, 1); // one modifier
    data.push(MODIFIER_LOCATION_ONLY);
    data.push(TYPE_TAG_CLASS);
    push_id(&mut data, class_id, id_size);
    push_id(&mut data, method_id, id_size);
    push_u64(&mut data, index);
    command(15, 1, data)
}

/// `EventRequest.Set` (command set 15, command 1) for a single step.
///
/// The milestone models the ThreadOnly modifier (`modKind 3` + `threadID`),
/// which keeps the event tied to the thread the user is stepping. The request
/// id is assigned by the VM in the reply, exactly as for breakpoints.
pub fn step_over_request(request_id: u32, thread_id: u64, id_size: usize) -> JdwpCommand {
    let _ = request_id;

    let mut data = Vec::with_capacity(7 + id_size.min(8));
    data.push(EVENT_SINGLE_STEP);
    data.push(SUSPEND_ALL);
    push_u32(&mut data, 1); // one modifier
    data.push(MODIFIER_THREAD_ONLY);
    push_id(&mut data, thread_id, id_size);
    command(15, 1, data)
}

/// `ThreadReference.Step` (command set 11, command 5).
///
/// `depth` is a `JDWP.StepDepth`: `INTO`, `OVER` or `OUT`. The step size is
/// always one line here; a caller that wants to step a whole statement can
/// pass a larger size through the same layout.
pub fn step_thread(thread_id: u64, depth: u32, id_size: usize) -> JdwpCommand {
    let mut data = Vec::with_capacity(id_size.min(8) + 8);
    push_id(&mut data, thread_id, id_size);
    push_u32(&mut data, 1); // step size: one line
    push_u32(&mut data, depth);
    command(11, 5, data)
}

/// `StackFrame.GetValues` (command set 16, command 2) for a list of slots.
///
/// The slots come from `Method.VariableTable`; the reply carries one tagged
/// value per slot and is parsed by [`crate::debug_values::parse_variables`].
pub fn get_values(frame_id: u64, thread_id: u64, slots: &[u32], id_size: usize) -> JdwpCommand {
    let mut data = Vec::with_capacity(id_size.min(8) * 2 + 4 + slots.len() * 4);
    push_id(&mut data, frame_id, id_size);
    push_id(&mut data, thread_id, id_size);
    push_u32(&mut data, slots.len() as u32);
    for &slot in slots {
        push_u32(&mut data, slot);
    }
    command(16, 2, data)
}

/// `StackFrame.Evaluate` (command set 16, command 1).
///
/// The payload is built by [`crate::debugger_client::evaluate_payload`]:
/// `frameID`, `threadID`, then the expression as a JDWP string. The reply is
/// one tagged value, decoded by [`parse_evaluation`].
pub fn evaluate_expression(
    frame_id: u64,
    thread_id: u64,
    expression: &str,
    id_size: usize,
) -> JdwpCommand {
    let data = crate::debugger_client::evaluate_payload(frame_id, thread_id, expression, id_size);
    command(16, 1, data)
}

/// `EventRequest.Clear` (command set 15, command 2).
pub fn clear_event_request(event_kind: u8, request_id: u32) -> JdwpCommand {
    let mut data = Vec::with_capacity(5);
    data.push(event_kind);
    push_u32(&mut data, request_id);
    command(15, 2, data)
}

/// `VirtualMachine.Dispose` (command set 1, command 6).
pub fn dispose_vm() -> JdwpCommand {
    command(1, 6, Vec::new())
}

/// Parse a `ThreadReference.Frames` reply into stack frames.
///
/// Layout: `frames (4)`, then per frame `frameID`, and a location
/// (`typeTag (1)`, `classID`, `methodID`, `index (8)`). The reply carries ids
/// only; class and method names need separate lookups, so the ids are kept in
/// the name fields as readable placeholders and `line` stays `None` because
/// `index` is a bytecode offset, not a source line. Truncation keeps the
/// frames that were complete.
pub fn parse_frames(payload: &[u8], id_size: usize) -> Vec<StackFrame> {
    let mut reader = Reader::new(payload);
    let Some(count) = reader.u4() else {
        return Vec::new();
    };
    let mut frames = Vec::new();
    for _ in 0..count {
        let Some(id) = reader.id(id_size) else {
            break;
        };
        let Some(_type_tag) = reader.u1() else {
            break;
        };
        let Some(class_id) = reader.id(id_size) else {
            break;
        };
        let Some(method_id) = reader.id(id_size) else {
            break;
        };
        let Some(_index) = reader.u8() else {
            break;
        };
        frames.push(StackFrame {
            id,
            class: format!("class #{class_id}"),
            method: format!("method #{method_id}"),
            file: None,
            line: None,
        });
    }
    frames
}

/// Parse a `VirtualMachine.AllThreads` reply into thread infos.
///
/// Layout: `threads (4)`, then per thread the `threadID` and its name as a
/// JDWP string. The suspended flag starts false; the session fills it from the
/// paused thread. Truncation keeps the threads that were read completely.
pub fn parse_threads(payload: &[u8], id_size: usize) -> Vec<ThreadInfo> {
    let mut reader = Reader::new(payload);
    let Some(count) = reader.u4() else {
        return Vec::new();
    };
    let mut threads = Vec::new();
    for _ in 0..count {
        let Some(id) = reader.id(id_size) else {
            break;
        };
        let Some(name) = reader.string() else {
            break;
        };
        threads.push(ThreadInfo {
            id,
            name,
            suspended: false,
        });
    }
    threads
}

/// Parse a `StackFrame.Evaluate` reply into display text.
///
/// Layout: one JDWP `Value`, i.e. `tag (1)` followed by the tag's fixed-width
/// value bytes. Formatting is shared with the variables view through
/// [`format_value`]. An empty or truncated payload is an error instead of a
/// half-decoded value.
pub fn parse_evaluation(payload: &[u8], id_size: usize) -> Result<String, String> {
    let (&tag, rest) = payload
        .split_first()
        .ok_or_else(|| "JDWP Evaluate reply is empty".to_string())?;
    let width =
        value_width(tag, id_size).ok_or_else(|| format!("unknown JDWP value tag 0x{tag:02X}"))?;
    let bytes = rest.get(..width).ok_or_else(|| {
        format!(
            "JDWP Evaluate reply truncated: need {width} value bytes, have {}",
            rest.len()
        )
    })?;
    Ok(format_value(tag, bytes, id_size))
}

/// Width of a JDWP value payload, or `None` for a tag with no known encoding.
fn value_width(tag: u8, id_size: usize) -> Option<usize> {
    match tag {
        b'Z' | b'B' => Some(1),
        b'C' | b'S' => Some(2),
        b'I' | b'F' => Some(4),
        b'J' | b'D' => Some(8),
        b'L' | b's' | b'[' => Some(id_size),
        b'V' => Some(0),
        _ => None,
    }
}

/// Parse a classes-by-name reply into `(reference type id, signature)` pairs.
///
/// Layout: `count (4)`, then for every entry the reference type id followed by
/// a JDWP string. A truncated or unsupported payload yields the entries that
/// could be read completely instead of panicking; the session can then show a
/// partial list and report the failed lookup.
pub fn parse_class_ids(payload: &[u8], id_size: usize) -> Vec<(u64, String)> {
    let mut reader = Reader::new(payload);
    let Some(count) = reader.u4() else {
        return Vec::new();
    };
    let mut classes = Vec::new();
    for _ in 0..count {
        let Some(id) = reader.id(id_size) else {
            break;
        };
        let Some(signature) = reader.string() else {
            break;
        };
        classes.push((id, signature));
    }
    classes
}

/// Turn a source-level class name into the JNI signature JDWP expects.
pub(crate) fn jni_signature(name: &str) -> String {
    if name.starts_with('[') || (name.starts_with('L') && name.ends_with(';')) {
        return name.to_string();
    }
    let mut signature = String::with_capacity(name.len() + 2);
    signature.push('L');
    for character in name.chars() {
        signature.push(if character == '.' { '/' } else { character });
    }
    signature.push(';');
    signature
}

/// Bounds-checked reader for a JDWP reply payload.
struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.position.checked_add(count)?;
        let slice = self.bytes.get(self.position..end)?;
        self.position = end;
        Some(slice)
    }

    fn u4(&mut self) -> Option<u32> {
        let slice = self.take(4)?;
        Some(u32::from_be_bytes(slice.try_into().ok()?))
    }

    fn u1(&mut self) -> Option<u8> {
        let slice = self.take(1)?;
        Some(slice[0])
    }

    fn u8(&mut self) -> Option<u64> {
        let slice = self.take(8)?;
        Some(u64::from_be_bytes(slice.try_into().ok()?))
    }

    fn id(&mut self, id_size: usize) -> Option<u64> {
        match id_size {
            4 => self.u4().map(u64::from),
            8 => self.u8(),
            _ => None,
        }
    }

    fn string(&mut self) -> Option<String> {
        let length = self.u4()? as usize;
        let slice = self.take(length)?;
        Some(String::from_utf8_lossy(slice).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_string(out: &mut Vec<u8>, value: &str) {
        push_u32(out, value.len() as u32);
        out.extend_from_slice(value.as_bytes());
    }

    fn push_test_id(out: &mut Vec<u8>, value: u64, id_size: usize) {
        push_id(out, value, id_size);
    }

    #[test]
    fn new_session_starts_disconnected_and_empty() {
        let session = DebugSession::new();
        assert_eq!(session.state, SessionState::Disconnected);
        assert!(session.breakpoints.is_empty());
        assert!(session.threads.is_empty());
        assert!(session.frames.is_empty());
        assert!(session.variables.is_empty());
        assert_eq!(session.selected_thread, 0);
        assert_eq!(session.selected_frame, 0);
    }

    #[test]
    fn breakpoint_toggle_adds_then_removes() {
        let mut session = DebugSession::new();
        let path = Path::new("app/src/main/java/Main.java");

        assert!(session.toggle_breakpoint(path, 12));
        assert_eq!(session.breakpoints.len(), 1);
        let breakpoint = &session.breakpoints[0];
        assert_eq!(breakpoint.path, PathBuf::from(path));
        assert_eq!(breakpoint.line, 12);
        assert_eq!(breakpoint.request_id, None);
        assert_eq!(breakpoint.state, BreakpointState::Pending);

        assert!(!session.toggle_breakpoint(path, 12));
        assert!(session.breakpoints.is_empty());
    }

    #[test]
    fn breakpoint_toggle_keeps_other_lines() {
        let mut session = DebugSession::new();
        let path = Path::new("Main.kt");

        assert!(session.toggle_breakpoint(path, 1));
        assert!(session.toggle_breakpoint(path, 2));
        assert!(!session.toggle_breakpoint(path, 1));

        assert_eq!(session.breakpoints.len(), 1);
        assert_eq!(session.breakpoints[0].line, 2);
    }

    #[test]
    fn conditional_breakpoint_binds_with_a_conditional_modifier() {
        let mut session = DebugSession::new();
        let path = Path::new("Main.kt");
        session.toggle_breakpoint(path, 2);
        assert!(session.set_breakpoint_condition(path, 2, Some("count > 3".to_string())));
        assert!(session.record_breakpoint_expression(path, 2, 0x0102_0304));

        let bound = session.bind_class(&loaded("Main.kt", &[(2, 0xBB, 5)]), 4);
        assert_eq!(bound.len(), 1);
        assert_eq!(
            bound[0].command.data,
            crate::condbreak::event_request("count > 3", 0xAA, 0xBB, 5, 0x0102_0304, 4).unwrap()
        );
    }

    #[test]
    fn conditional_breakpoint_without_a_string_id_stays_pending() {
        let mut session = DebugSession::new();
        let path = Path::new("Main.kt");
        session.toggle_breakpoint(path, 2);
        assert!(session.set_breakpoint_condition(path, 2, Some("count > 3".to_string())));

        assert!(session
            .bind_class(&loaded("Main.kt", &[(2, 0xBB, 5)]), 4)
            .is_empty());
        assert_eq!(session.breakpoints[0].state, BreakpointState::Pending);
    }

    #[test]
    fn suspension_only_moves_from_live_states() {
        let mut session = DebugSession::new();

        session.on_suspended();
        assert_eq!(session.state, SessionState::Disconnected);

        for state in [
            SessionState::Attaching,
            SessionState::WaitingForVm,
            SessionState::Running,
        ] {
            session.set_state(state);
            session.on_suspended();
            assert_eq!(session.state, SessionState::Suspended);
        }

        session.set_state(SessionState::Failed);
        session.on_suspended();
        assert_eq!(session.state, SessionState::Failed);
    }

    #[test]
    fn resume_returns_suspended_session_to_running() {
        let mut session = DebugSession::new();
        session.set_state(SessionState::Suspended);
        session.on_resumed();
        assert_eq!(session.state, SessionState::Running);

        // A second resume event is stale and must not disturb a failed session.
        session.set_state(SessionState::Failed);
        session.on_resumed();
        assert_eq!(session.state, SessionState::Failed);
    }

    #[test]
    fn vm_commands_use_the_milestone_opcodes() {
        let version = virtual_machine_version();
        assert_eq!((version.command_set, version.command), (1, 1));
        assert!(version.data.is_empty());

        let sizes = id_sizes();
        assert_eq!((sizes.command_set, sizes.command), (1, 7));
        assert!(sizes.data.is_empty());

        let classes = classes_by_name("Main");
        assert_eq!((classes.command_set, classes.command), (1, 2));

        let resume = resume_all();
        assert_eq!((resume.command_set, resume.command), (1, 9));
        assert!(resume.data.is_empty());
    }

    #[test]
    fn thread_commands_use_the_milestone_opcodes() {
        let frames = frames(1, 0, 1, 4);
        assert_eq!((frames.command_set, frames.command), (11, 6));

        let resume = resume_thread(1, 4);
        assert_eq!((resume.command_set, resume.command), (11, 3));

        let suspend = suspend_thread(1, 4);
        assert_eq!((suspend.command_set, suspend.command), (11, 2));
    }

    #[test]
    fn classes_by_name_sends_a_jni_signature() {
        let command = classes_by_name("java.lang.String");
        let mut expected = Vec::new();
        push_u32(&mut expected, 18);
        expected.extend_from_slice(b"Ljava/lang/String;");
        assert_eq!(command.data, expected);
    }

    #[test]
    fn classes_by_name_passes_signatures_through() {
        let command = classes_by_name("Lcom/example/Main;");
        let mut expected = Vec::new();
        push_u32(&mut expected, 18);
        expected.extend_from_slice(b"Lcom/example/Main;");
        assert_eq!(command.data, expected);
    }

    #[test]
    fn frames_payload_is_exact_for_id_size_four() {
        let command = frames(0x0102_0304, 2, 5, 4);
        assert_eq!(command.data, vec![1, 2, 3, 4, 0, 0, 0, 2, 0, 0, 0, 5]);
    }

    #[test]
    fn frames_payload_is_exact_for_id_size_eight() {
        let command = frames(0x0102_0304_0506_0708, 0, 1, 8);
        assert_eq!(
            command.data,
            vec![1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 0, 0, 0, 0, 1]
        );
    }

    #[test]
    fn thread_id_width_follows_id_size() {
        assert_eq!(
            resume_thread(0x1122_3344, 4).data,
            vec![0x11, 0x22, 0x33, 0x44]
        );
        assert_eq!(
            suspend_thread(0x1122_3344_5566_7788, 8).data,
            vec![0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]
        );
    }

    #[test]
    fn breakpoint_request_encodes_event_policy_and_location() {
        let command = breakpoint_request(7, 0x1122_3344, 0x5566_7788, 0x0102_0304_0506_0708, 4);
        assert_eq!((command.command_set, command.command), (15, 1));
        assert_eq!(
            command.data,
            vec![
                2, // BREAKPOINT
                2, // SUSPEND_ALL
                0, 0, 0, 1, // one modifier
                7, // LocationOnly
                1, // class type tag
                0x11, 0x22, 0x33, 0x44, // class id
                0x55, 0x66, 0x77, 0x88, // method id
                1, 2, 3, 4, 5, 6, 7, 8, // index
            ]
        );
    }

    #[test]
    fn breakpoint_request_honours_id_size_eight() {
        let command = breakpoint_request(1, 0x0102_0304_0506_0708, 0x1112_1314_1516_1718, 0, 8);
        // 7 fixed bytes + type tag + two 8-byte ids + 8-byte index.
        assert_eq!(command.data.len(), 8 + 8 * 2 + 8);
        assert_eq!(&command.data[..7], &[2, 2, 0, 0, 0, 1, 7]);
        assert_eq!(command.data[7], 1); // class type tag
        assert_eq!(&command.data[8..16], 0x0102_0304_0506_0708u64.to_be_bytes());
    }

    #[test]
    fn step_over_request_uses_step_event_and_thread_filter() {
        let command = step_over_request(3, 42, 4);
        assert_eq!((command.command_set, command.command), (15, 1));
        assert_eq!(command.data, vec![1, 2, 0, 0, 0, 1, 3, 0, 0, 0, 42]);
    }

    #[test]
    fn parse_class_ids_reads_a_hand_built_reply() {
        let mut payload = Vec::new();
        push_u32(&mut payload, 2);
        push_test_id(&mut payload, 0x0102_0304, 4);
        push_string(&mut payload, "Lcom/example/A;");
        push_test_id(&mut payload, 0x0506_0708, 4);
        push_string(&mut payload, "Ljava/lang/String;");

        assert_eq!(
            parse_class_ids(&payload, 4),
            vec![
                (0x0102_0304, "Lcom/example/A;".to_string()),
                (0x0506_0708, "Ljava/lang/String;".to_string()),
            ]
        );
    }

    #[test]
    fn parse_class_ids_honours_id_size_eight() {
        let mut payload = Vec::new();
        push_u32(&mut payload, 1);
        push_test_id(&mut payload, 0x0102_0304_0506_0708, 8);
        push_string(&mut payload, "Lcom/example/B;");

        assert_eq!(
            parse_class_ids(&payload, 8),
            vec![(0x0102_0304_0506_0708, "Lcom/example/B;".to_string())]
        );
    }

    #[test]
    fn parse_class_ids_stops_at_truncation() {
        let mut payload = Vec::new();
        push_u32(&mut payload, 2);
        push_test_id(&mut payload, 1, 4);
        push_string(&mut payload, "Lcom/example/A;");
        // Second entry is missing its signature.
        push_test_id(&mut payload, 2, 4);

        assert_eq!(
            parse_class_ids(&payload, 4),
            vec![(1, "Lcom/example/A;".to_string())]
        );
        assert!(parse_class_ids(&[], 4).is_empty());
        assert!(parse_class_ids(&[0, 0, 0, 1], 4).is_empty());
        assert!(parse_class_ids(&[0, 0, 0, 1, 0, 0, 0, 1], 2).is_empty());
    }

    // ---------------------------------------------------------- event flow

    fn breakpoint_hit(thread: u64) -> DebugEvent {
        DebugEvent::BreakpointHit {
            thread,
            location: crate::debugger_client::Location {
                type_tag: 1,
                class_id: 10,
                method_id: 20,
                index: 30,
            },
        }
    }

    fn push_location(out: &mut Vec<u8>, class_id: u64, method_id: u64, id_size: usize) {
        out.push(1); // class type tag
        push_test_id(out, class_id, id_size);
        push_test_id(out, method_id, id_size);
        out.extend_from_slice(&0u64.to_be_bytes()); // bytecode index
    }

    /// A ThreadReference.Frames reply for `(frame id, class id, method id)`.
    fn frames_reply(frames: &[(u64, u64, u64)], id_size: usize) -> Vec<u8> {
        let mut payload = Vec::new();
        push_u32(&mut payload, frames.len() as u32);
        for &(frame_id, class_id, method_id) in frames {
            push_test_id(&mut payload, frame_id, id_size);
            push_location(&mut payload, class_id, method_id, id_size);
        }
        payload
    }

    #[test]
    fn breakpoint_event_pauses_and_requests_frames() {
        let mut session = DebugSession::new();
        session.set_state(SessionState::Running);

        let commands = session.on_event(&breakpoint_hit(0x1122_3344), 4);

        assert_eq!(session.state, SessionState::Paused);
        assert_eq!(session.paused_thread, Some(0x1122_3344));
        assert_eq!(session.selected_frame, 0);
        assert_eq!(commands, vec![frames(0x1122_3344, 0, u32::MAX, 4)]);
    }

    #[test]
    fn step_event_pauses_on_its_thread() {
        let mut session = DebugSession::new();
        session.set_state(SessionState::Running);
        session.on_event(&breakpoint_hit(9), 4);
        assert!(session.begin_step(StepKind::Into, 4).is_some());

        let commands = session.on_event(&DebugEvent::StepCompleted { thread: 9 }, 4);

        assert_eq!(session.state, SessionState::Paused);
        assert_eq!(session.paused_thread, Some(9));
        assert_eq!(commands, vec![frames(9, 0, u32::MAX, 4)]);
    }

    #[test]
    fn breakpoint_event_outside_a_live_session_is_ignored() {
        let mut session = DebugSession::new();

        let commands = session.on_event(&breakpoint_hit(1), 4);

        assert!(commands.is_empty());
        assert_eq!(session.state, SessionState::Disconnected);
        assert_eq!(session.paused_thread, None);
    }

    #[test]
    fn vm_death_stops_the_session_and_drops_the_stack() {
        let mut session = DebugSession::new();
        session.set_state(SessionState::Running);
        session.on_event(&breakpoint_hit(1), 4);
        session.load_frames(&frames_reply(&[(7, 8, 9)], 4), 4);
        session.variables.push(LocalVariable {
            name: "x".to_string(),
            value: "1".to_string(),
        });

        assert!(session.on_event(&DebugEvent::VmDeath, 4).is_empty());

        assert_eq!(session.state, SessionState::Stopped);
        assert_eq!(session.paused_thread, None);
        assert!(session.frames.is_empty());
        assert!(session.variables.is_empty());
        assert_eq!(session.selected_frame, 0);
    }

    #[test]
    fn vm_start_moves_a_waiting_session_to_running() {
        let mut session = DebugSession::new();
        session.set_state(SessionState::WaitingForVm);

        assert!(session.on_event(&DebugEvent::VmStarted, 4).is_empty());
        assert_eq!(session.state, SessionState::Running);
    }

    #[test]
    fn informational_events_do_not_change_a_running_session() {
        let mut session = DebugSession::new();
        session.set_state(SessionState::Running);

        assert!(session.on_event(&DebugEvent::Unknown, 4).is_empty());
        assert!(session
            .on_event(
                &DebugEvent::ClassPrepare {
                    thread: 1,
                    class: "LMain;".to_string(),
                },
                4
            )
            .is_empty());
        assert_eq!(session.state, SessionState::Running);
    }

    #[test]
    fn load_frames_parses_reply_and_selects_frame_zero() {
        let mut session = DebugSession::new();
        session.selected_frame = 1;
        session.variables.push(LocalVariable {
            name: "old".to_string(),
            value: "1".to_string(),
        });

        let count = session.load_frames(&frames_reply(&[(7, 10, 20), (8, 11, 21)], 4), 4);

        assert_eq!(count, 2);
        assert_eq!(session.selected_frame, 0);
        assert!(session.variables.is_empty());
        assert_eq!(session.frames[0].id, 7);
        assert_eq!(session.frames[0].class, "class #10");
        assert_eq!(session.frames[0].method, "method #20");
        assert_eq!(session.frames[0].line, None);
        assert_eq!(session.frames[1].id, 8);
    }

    #[test]
    fn load_frames_keeps_complete_frames_at_truncation() {
        let mut payload = Vec::new();
        push_u32(&mut payload, 2);
        push_test_id(&mut payload, 1, 4);
        push_location(&mut payload, 2, 3, 4);
        // The second frame is cut after its id.
        push_test_id(&mut payload, 4, 4);

        let mut session = DebugSession::new();
        assert_eq!(session.load_frames(&payload, 4), 1);
        assert_eq!(session.frames[0].id, 1);
        assert_eq!(session.load_frames(&[], 4), 0);
        assert!(session.frames.is_empty());
    }

    #[test]
    fn parse_frames_honours_id_size_eight() {
        let class_id = 0x1112_1314_1516_1718u64;
        let payload = frames_reply(
            &[(0x0102_0304_0506_0708, class_id, 0x2122_2324_2526_2728)],
            8,
        );
        let frames = parse_frames(&payload, 8);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].id, 0x0102_0304_0506_0708);
        assert_eq!(frames[0].class, format!("class #{class_id}"));
    }

    #[test]
    fn request_locals_targets_the_selected_frame_and_paused_thread() {
        let mut session = DebugSession::new();
        assert_eq!(session.request_locals(&[1], 4), None);

        session.set_state(SessionState::Running);
        session.on_event(&breakpoint_hit(0x1122_3344), 4);
        session.load_frames(
            &frames_reply(&[(0x0102_0304, 1, 2), (0x0506_0708, 3, 4)], 4),
            4,
        );
        assert!(session.select_frame(1));

        let command = session.request_locals(&[3, 7], 4).expect("get values");
        assert_eq!((command.command_set, command.command), (16, 2));
        assert_eq!(
            command.data,
            vec![
                0x05, 0x06, 0x07, 0x08, // selected frame id
                0x11, 0x22, 0x33, 0x44, // paused thread id
                0, 0, 0, 2, // slot count
                0, 0, 0, 3, // slots
                0, 0, 0, 7,
            ]
        );
    }

    #[test]
    fn store_locals_parses_get_values_and_keeps_old_values_on_error() {
        let mut payload = Vec::new();
        push_u32(&mut payload, 2);
        push_u32(&mut payload, 0);
        push_string(&mut payload, "count");
        payload.push(b'I');
        payload.extend_from_slice(&(-2i32).to_be_bytes());
        push_u32(&mut payload, 1);
        push_string(&mut payload, "text");
        payload.push(b's');
        push_u32(&mut payload, 0x1234_5678);

        let mut session = DebugSession::new();
        session.store_locals(&payload, 4).expect("locals");
        assert_eq!(
            session.variables,
            vec![
                LocalVariable {
                    name: "count".to_string(),
                    value: "-2".to_string(),
                },
                LocalVariable {
                    name: "text".to_string(),
                    value: "string #305419896".to_string(),
                },
            ]
        );

        let before = session.variables.clone();
        assert!(session.store_locals(&[0, 0, 0, 1], 4).is_err());
        assert_eq!(session.variables, before);
    }

    #[test]
    fn evaluate_targets_a_frame_and_thread() {
        let mut session = DebugSession::new();
        assert_eq!(session.evaluate(0, 1, "x", 4), None);

        session.set_state(SessionState::Running);
        session.on_event(&breakpoint_hit(0x1122_3344), 4);
        session.load_frames(
            &frames_reply(&[(0x0102_0304, 1, 2), (0x0506_0708, 3, 4)], 4),
            4,
        );

        let command = session
            .evaluate(1, 0x1122_3344, "count + 1", 4)
            .expect("evaluate");
        assert_eq!((command.command_set, command.command), (16, 1));

        let mut expected = Vec::new();
        push_test_id(&mut expected, 0x0506_0708, 4);
        push_test_id(&mut expected, 0x1122_3344, 4);
        push_string(&mut expected, "count + 1");
        assert_eq!(command.data, expected);

        // A frame index past the stack builds no command.
        assert_eq!(session.evaluate(2, 1, "x", 4), None);
    }

    #[test]
    fn store_evaluation_formats_values_and_keeps_the_old_one_on_error() {
        let mut session = DebugSession::new();
        assert_eq!(
            session.store_evaluation(&[b'I', 0, 0, 0, 42], 4).unwrap(),
            "42"
        );
        assert_eq!(session.evaluation.as_deref(), Some("42"));

        // Truncated and unknown values are errors, and the last good result
        // stays on display.
        assert!(session.store_evaluation(&[b'I', 0], 4).is_err());
        assert!(session.store_evaluation(&[], 4).is_err());
        assert!(session.store_evaluation(&[0xEE], 4).is_err());
        assert_eq!(session.evaluation.as_deref(), Some("42"));

        // A zero-width void value is valid.
        assert_eq!(session.store_evaluation(b"V", 4).unwrap(), "void");
    }

    #[test]
    fn parse_evaluation_honours_id_size_for_object_values() {
        let mut payload = vec![b'L'];
        payload.extend_from_slice(&0x0102_0304_0506_0708u64.to_be_bytes());
        assert_eq!(
            parse_evaluation(&payload, 8).unwrap(),
            "object #72623859790382856"
        );
        // The same bytes read as a 4-byte id are truncated by the caller's
        // contract only when the payload is too short for that width.
        let short = [b'L', 1, 2];
        assert!(parse_evaluation(&short, 4).is_err());
    }

    #[test]
    fn step_commands_use_thread_step_with_requested_depth() {
        let mut session = DebugSession::new();
        assert_eq!(session.step_over(4), None);

        session.set_state(SessionState::Running);
        session.on_event(&breakpoint_hit(42), 4);

        let over = session.step_over(4).expect("step over");
        assert_eq!((over.command_set, over.command), (11, 5));
        assert_eq!(over.data, vec![0, 0, 0, 42, 0, 0, 0, 1, 0, 0, 0, 1]);

        let into = session.step_into(4).expect("step into");
        assert_eq!(into.data, vec![0, 0, 0, 42, 0, 0, 0, 1, 0, 0, 0, 0]);

        let out = session.step_out(4).expect("step out");
        assert_eq!(out.data, vec![0, 0, 0, 42, 0, 0, 0, 1, 0, 0, 0, 2]);
    }

    #[test]
    fn begin_step_requires_pause_and_keeps_the_thread() {
        let mut session = DebugSession::new();
        assert_eq!(session.begin_step(StepKind::Over, 4), None);

        session.set_state(SessionState::Running);
        session.on_event(&breakpoint_hit(42), 4);
        let command = session.begin_step(StepKind::Over, 4).expect("step");

        assert_eq!(command, step_thread(42, STEP_OVER, 4));
        assert_eq!(session.state, SessionState::Running);
        assert_eq!(session.paused_thread, Some(42));
        assert!(session.is_stepping());
        // The next step waits for the completion event.
        assert_eq!(session.begin_step(StepKind::Into, 4), None);
    }

    #[test]
    fn begin_step_selects_the_depth_for_each_kind() {
        for (kind, depth) in [
            (StepKind::Into, STEP_INTO),
            (StepKind::Over, STEP_OVER),
            (StepKind::Out, STEP_OUT),
        ] {
            let mut session = DebugSession::new();
            session.set_state(SessionState::Running);
            session.on_event(&breakpoint_hit(7), 4);
            let command = session.begin_step(kind, 4).unwrap();
            assert_eq!(command, step_thread(7, depth, 4));
        }
    }

    #[test]
    fn step_completion_for_another_thread_is_ignored() {
        let mut session = DebugSession::new();
        session.set_state(SessionState::Running);
        session.on_event(&breakpoint_hit(42), 4);
        session.begin_step(StepKind::Over, 4).unwrap();

        let commands = session.on_event(&DebugEvent::StepCompleted { thread: 7 }, 4);

        assert!(commands.is_empty());
        assert_eq!(session.state, SessionState::Running);
        assert_eq!(session.paused_thread, Some(42));
    }

    #[test]
    fn step_completion_advances_to_the_new_top_frame() {
        let mut session = DebugSession::new();
        session.set_state(SessionState::Running);
        session.on_event(&breakpoint_hit(42), 4);
        session.load_frames(&frames_reply(&[(1, 2, 3)], 4), 4);
        session.begin_step(StepKind::Into, 4).unwrap();

        let commands = session.on_event(&DebugEvent::StepCompleted { thread: 42 }, 4);
        assert_eq!(commands, vec![frames(42, 0, u32::MAX, 4)]);

        session.load_frames(&frames_reply(&[(9, 2, 3)], 4), 4);
        assert_eq!(session.selected_frame, 0);
        assert_eq!(session.frames[0].id, 9);
    }

    #[test]
    fn resume_during_a_step_drops_the_late_completion() {
        let mut session = DebugSession::new();
        session.set_state(SessionState::Running);
        session.on_event(&breakpoint_hit(42), 4);
        session.begin_step(StepKind::Over, 4).unwrap();

        assert!(session.resume(4).is_some());
        assert_eq!(session.paused_thread, None);
        assert!(session
            .on_event(&DebugEvent::StepCompleted { thread: 42 }, 4)
            .is_empty());
    }

    #[test]
    fn resume_targets_the_paused_thread_and_returns_to_running() {
        let mut session = DebugSession::new();
        assert_eq!(session.resume(4), None);

        session.set_state(SessionState::Running);
        session.on_event(&breakpoint_hit(0x0102_0304), 4);
        session.load_frames(&frames_reply(&[(1, 2, 3)], 4), 4);

        let command = session.resume(4).expect("resume");
        assert_eq!((command.command_set, command.command), (11, 3));
        assert_eq!(command.data, vec![1, 2, 3, 4]);
        assert_eq!(session.state, SessionState::Running);
        assert_eq!(session.paused_thread, None);
        assert!(session.frames.is_empty());
    }

    #[test]
    fn resume_event_returns_a_paused_session_to_running() {
        let mut session = DebugSession::new();
        session.set_state(SessionState::Running);
        session.on_event(&breakpoint_hit(1), 4);

        session.on_resumed();

        assert_eq!(session.state, SessionState::Running);
        assert_eq!(session.paused_thread, None);
    }

    #[test]
    fn stop_clears_known_requests_then_disposes_the_vm() {
        let mut session = DebugSession::new();
        let path = Path::new("Main.java");
        session.toggle_breakpoint(path, 3);
        assert!(session.record_breakpoint_request(path, 3, 11));
        session.record_step_request(12);

        let commands = session.stop();

        assert_eq!(
            commands,
            vec![
                clear_event_request(EVENT_BREAKPOINT, 11),
                clear_event_request(EVENT_SINGLE_STEP, 12),
                dispose_vm(),
            ]
        );
        assert_eq!(session.state, SessionState::Stopped);
        assert_eq!(session.breakpoints[0].request_id, None);
        assert_eq!(session.step_request_id, None);
        // Nothing left to clear on a second stop.
        assert_eq!(session.stop(), vec![dispose_vm()]);
    }

    #[test]
    fn record_breakpoint_request_matches_path_and_line() {
        let mut session = DebugSession::new();
        let path = Path::new("Main.java");
        assert!(!session.record_breakpoint_request(path, 1, 5));

        session.toggle_breakpoint(path, 1);
        assert!(session.record_breakpoint_request(path, 1, 5));
        assert_eq!(session.breakpoints[0].request_id, Some(5));
        assert!(!session.record_breakpoint_request(Path::new("Other.java"), 1, 6));
    }

    #[test]
    fn select_frame_rejects_out_of_range_indexes() {
        let mut session = DebugSession::new();
        assert!(!session.select_frame(0));

        session.load_frames(&frames_reply(&[(1, 2, 3)], 4), 4);
        assert!(session.select_frame(0));
        assert!(!session.select_frame(1));
    }

    // ---------------------------------------------------- breakpoint binding

    fn loaded(source: &str, lines: &[(usize, u64, u64)]) -> LoadedClass {
        LoadedClass {
            class_id: 0xAA,
            signature: "Lcom/example/Main;".to_string(),
            source: PathBuf::from(source),
            lines: lines
                .iter()
                .map(|&(line, method_id, index)| ExecutableLine {
                    method_id,
                    index,
                    line,
                })
                .collect(),
        }
    }

    #[test]
    fn bind_class_resolves_a_pending_breakpoint_to_an_executable_line() {
        let mut session = DebugSession::new();
        let path = Path::new("app/src/main/java/com/example/Main.kt");
        session.toggle_breakpoint(path, 12);

        let class = loaded("com/example/Main.kt", &[(12, 0xBB, 5)]);
        let bound = session.bind_class(&class, 4);

        assert_eq!(bound.len(), 1);
        assert_eq!(bound[0].path, PathBuf::from(path));
        assert_eq!(bound[0].line, 12);
        assert_eq!(bound[0].command, breakpoint_request(0, 0xAA, 0xBB, 5, 4));
        assert_eq!(
            session.breakpoints[0].state,
            BreakpointState::Verified { line: 12 }
        );

        // A repeated preparation of the same class must not duplicate it.
        assert!(session.bind_class(&class, 4).is_empty());
    }

    #[test]
    fn logpoint_binds_a_non_suspending_request() {
        let mut session = DebugSession::new();
        let path = Path::new("app/src/main/java/com/example/Main.kt");
        session
            .set_breakpoint_log(path, 12, Some("count={count}"))
            .unwrap();

        let class = loaded("com/example/Main.kt", &[(12, 0xBB, 5)]);
        let bound = session.bind_class(&class, 4);

        assert_eq!(bound.len(), 1);
        let point = crate::logpoint::LogPoint {
            path: path.display().to_string(),
            line: 12,
            template: "count={count}".to_string(),
        };
        assert_eq!(
            bound[0].command.data,
            crate::logpoint::event_request(&point, 0xAA, 0xBB, 5, 4).unwrap()
        );
        // A template needs the hit frame, so only that thread is suspended.
        assert_eq!(bound[0].command.data[1], 1);
    }

    #[test]
    fn log_hit_prints_without_pausing() {
        let mut session = DebugSession::new();
        let path = Path::new("app/src/main/java/com/example/Main.kt");
        session
            .set_breakpoint_log(path, 12, Some("count={count}"))
            .unwrap();
        let before = session.state;

        let vars = [("count".to_string(), "5".to_string())];
        assert_eq!(
            session.log_hit(path, 12, &vars).as_deref(),
            Some("app/src/main/java/com/example/Main.kt:12 count=5")
        );
        assert_eq!(session.log.lines().count(), 1);
        assert_eq!(session.state, before);
        assert_eq!(session.paused_thread, None);

        // A different line is not this logpoint.
        assert_eq!(session.log_hit(path, 13, &vars), None);
    }

    #[test]
    fn invalid_logpoint_template_changes_nothing() {
        let mut session = DebugSession::new();
        assert!(session
            .set_breakpoint_log(Path::new("Main.kt"), 1, Some("{open"))
            .is_err());
        assert!(session.breakpoints.is_empty());
    }

    #[test]
    fn coroutine_listing_selects_and_resumes() {
        let mut session = DebugSession::new();
        let header = session.load_coroutines(
            "SUSPENDED com.app.load at Main.kt:12\nRUNNING com.app.tick at Timer.kt:5",
        );
        assert_eq!(header, "2 coroutine(s): 1 suspended, 1 running, 0 other");

        assert!(session.select_coroutine(0));
        assert_eq!(
            session.coroutine_resume_plan().unwrap(),
            vec![
                "select com.app.load".to_string(),
                "frame 0 Main.kt:12".to_string(),
                "resume com.app.load".to_string(),
            ]
        );

        // A running coroutine has no resume plan, and an unknown index keeps
        // the previous selection.
        assert!(session.select_coroutine(1));
        assert_eq!(session.coroutine_resume_plan(), None);
        assert!(!session.select_coroutine(9));
        assert_eq!(session.coroutines.selected, 1);
    }

    #[test]
    fn smart_step_popup_moves_and_confirms() {
        let mut session = DebugSession::new();
        let rows = session
            .begin_smart_step("outer(inner(x)); other()", 8)
            .unwrap();
        assert!(rows[1].starts_with("> inner"));

        assert!(session.move_smart_step(1));
        assert_eq!(session.confirm_smart_step().unwrap().callee, "other");
        // Confirming closes the popup.
        assert!(session.smart_step.is_none());
        assert!(!session.move_smart_step(1));

        // A line with no call opens nothing, and cancel reports the popup.
        assert_eq!(session.begin_smart_step("plain text", 0), None);
        assert!(session.begin_smart_step("a()", 0).is_some());
        assert!(session.cancel_smart_step());
        assert!(!session.cancel_smart_step());
    }

    #[test]
    fn watches_refresh_against_the_selected_frame() {
        let mut session = DebugSession::new();
        assert!(session.add_watch("count", "count + 1"));
        assert!(!session.add_watch("count", "other"));
        assert!(!session.add_watch("", "x"));

        session.variables = vec![LocalVariable {
            name: "count".to_string(),
            value: "41".to_string(),
        }];
        assert_eq!(
            session.refresh_watches(),
            "1 watch(es): 1 evaluated, 0 failed"
        );
        assert_eq!(
            session.watch_results,
            vec![("count".to_string(), Some("int 42".to_string()))]
        );

        // Without a frame the same watch is reported as failed, not dropped.
        session.variables.clear();
        assert_eq!(
            session.refresh_watches(),
            "1 watch(es): 0 evaluated, 1 failed"
        );

        assert!(session.remove_watch("count"));
        assert!(session.watches.is_empty());
        assert!(session.watch_results.is_empty());
        assert!(!session.remove_watch("count"));
    }

    #[test]
    fn run_to_cursor_cleans_up_only_its_own_stop() {
        let mut session = DebugSession::new();
        let text = "fn main() {\n\n    let x = 1;\n}\n";
        assert_eq!(
            session.begin_run_to_cursor("Main.kt", text, 2).unwrap(),
            vec!["tbreak Main.kt:3".to_string(), "continue".to_string()]
        );
        assert_eq!(session.run_cursor, Some(3));

        // Another breakpoint stops first: nothing is deleted and the target
        // stays armed.
        assert_eq!(session.finish_run_to_cursor(4, "t1"), None);
        assert_eq!(session.run_cursor, Some(3));

        assert_eq!(
            session.finish_run_to_cursor(3, "t1"),
            Some("delete t1".to_string())
        );
        assert_eq!(session.run_cursor, None);
        assert_eq!(session.finish_run_to_cursor(3, "t1"), None);
    }

    #[test]
    fn mute_all_clears_requests_and_unmute_rebinds() {
        let mut session = DebugSession::new();
        let path = Path::new("app/src/main/java/com/example/Main.kt");
        session.toggle_breakpoint(path, 12);
        let class = loaded("com/example/Main.kt", &[(12, 0xBB, 5)]);
        assert_eq!(session.bind_class(&class, 4).len(), 1);
        session.record_breakpoint_request(path, 12, 7);

        let cleared = session.mute_all_breakpoints();
        assert_eq!(cleared.len(), 1);
        assert_eq!(cleared[0], clear_event_request(2, 7));
        assert!(session.breakpoints[0].muted);
        assert_eq!(session.bind_class(&class, 4).len(), 0);

        assert_eq!(session.unmute_all_breakpoints(), 1);
        assert_eq!(session.breakpoints[0].state, BreakpointState::Pending);
        assert_eq!(session.bind_class(&class, 4).len(), 1);
    }

    #[test]
    fn bind_class_skips_other_files_and_non_executable_lines() {
        let mut session = DebugSession::new();
        session.toggle_breakpoint(Path::new("app/src/main/java/com/example/Main.kt"), 99);
        session.toggle_breakpoint(Path::new("app/src/main/java/com/example/Other.kt"), 12);

        let class = loaded("com/example/Main.kt", &[(12, 1, 0)]);

        assert!(session.bind_class(&class, 4).is_empty());
        assert!(session
            .breakpoints
            .iter()
            .all(|breakpoint| breakpoint.state == BreakpointState::Pending));
    }

    #[test]
    fn bind_class_matches_windows_paths_and_relative_class_sources() {
        let mut session = DebugSession::new();
        session.toggle_breakpoint(
            Path::new("D:\\work\\app\\src\\main\\java\\com\\example\\Main.kt"),
            3,
        );

        let class = loaded("com/example/Main.kt", &[(3, 7, 0)]);

        assert_eq!(session.bind_class(&class, 8).len(), 1);
    }

    #[test]
    fn wants_class_matches_pending_breakpoints_by_outer_name() {
        let mut session = DebugSession::new();
        session.toggle_breakpoint(Path::new("Main.kt"), 1);

        assert!(session.wants_class("Lcom/example/Main;"));
        assert!(session.wants_class("Lcom/example/Main$Inner;"));
        assert!(!session.wants_class("Lcom/example/Other;"));

        session.bind_class(&loaded("Main.kt", &[(1, 1, 0)]), 4);
        assert!(!session.wants_class("Lcom/example/Main;"));
    }

    #[test]
    fn bind_classes_binds_a_breakpoint_set_after_its_class_loaded() {
        let class = loaded("com/example/Main.kt", &[(4, 9, 2)]);
        let mut session = DebugSession::new();

        // The class is already loaded before the user clicks the gutter.
        assert!(session
            .bind_classes(std::slice::from_ref(&class), 4)
            .is_empty());
        session.toggle_breakpoint(Path::new("app/src/main/java/com/example/Main.kt"), 4);

        // The next pass over the known classes binds it.
        let bound = session.bind_classes(std::slice::from_ref(&class), 4);
        assert_eq!(bound.len(), 1);
        assert_eq!(bound[0].command, breakpoint_request(0, 0xAA, 9, 2, 4));
    }

    // ------------------------------------------------- thread selection

    /// `VirtualMachine.AllThreads` reply for `(id, name)` pairs.
    fn threads_reply(threads: &[(u64, &str)], id_size: usize) -> Vec<u8> {
        let mut payload = Vec::new();
        push_u32(&mut payload, threads.len() as u32);
        for &(id, name) in threads {
            push_test_id(&mut payload, id, id_size);
            push_string(&mut payload, name);
        }
        payload
    }

    #[test]
    fn all_threads_command_uses_the_vm_opcode() {
        let command = all_threads();
        assert_eq!((command.command_set, command.command), (1, 4));
        assert!(command.data.is_empty());
    }

    #[test]
    fn parse_threads_reads_ids_names_and_truncation() {
        assert_eq!(
            parse_threads(&threads_reply(&[(0x11, "main"), (0x22, "worker")], 4), 4),
            vec![
                ThreadInfo {
                    id: 0x11,
                    name: "main".to_string(),
                    suspended: false,
                },
                ThreadInfo {
                    id: 0x22,
                    name: "worker".to_string(),
                    suspended: false,
                },
            ]
        );

        // The second entry is missing its name.
        let mut truncated = Vec::new();
        push_u32(&mut truncated, 2);
        push_test_id(&mut truncated, 1, 4);
        push_string(&mut truncated, "main");
        push_test_id(&mut truncated, 2, 4);
        assert_eq!(parse_threads(&truncated, 4).len(), 1);
        assert!(parse_threads(&[], 4).is_empty());
    }

    #[test]
    fn thread_selection_drives_the_stack_request() {
        let mut session = DebugSession::new();
        assert_eq!(session.request_selected_thread_frames(4), None);

        let payload = threads_reply(&[(0x11, "main"), (0x22, "worker")], 4);
        assert_eq!(session.apply_threads(&payload, 4), 2);

        session.load_frames(&frames_reply(&[(1, 2, 3)], 4), 4);
        assert!(session.select_thread(1));
        assert_eq!(session.selected_thread, 1);
        // The old stack must not be shown for the newly selected thread.
        assert!(session.frames.is_empty());
        assert_eq!(
            session.request_selected_thread_frames(4),
            Some(frames(0x22, 0, u32::MAX, 4))
        );
        assert!(!session.select_thread(2));
        assert_eq!(session.selected_thread, 1);
    }

    #[test]
    fn thread_selection_survives_a_refresh_and_marks_the_paused_thread() {
        let mut session = DebugSession::new();
        let payload = threads_reply(&[(0x11, "main"), (0x22, "worker")], 4);
        session.apply_threads(&payload, 4);
        assert!(session.select_thread(1));

        // The same thread stays selected when the list is reloaded.
        session.apply_threads(&payload, 4);
        assert_eq!(session.selected_thread, 1);

        // A pause marks exactly the thread the VM suspended.
        session.set_state(SessionState::Running);
        assert!(session.on_paused(0x11));
        assert!(session.threads[0].suspended);
        assert!(!session.threads[1].suspended);
        session.on_resumed();
        assert!(session.threads.iter().all(|thread| !thread.suspended));
    }
}
