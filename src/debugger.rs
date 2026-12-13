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

use crate::debugger_client::DebugEvent;
use crate::debug_values::{format_value, parse_variables};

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
                });
                true
            }
        }
    }

    pub fn set_state(&mut self, state: SessionState) {
        self.state = state;
    }

    /// True while a thread is suspended and its stack is on display.
    pub fn is_paused(&self) -> bool {
        matches!(self.state, SessionState::Paused | SessionState::Suspended)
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
            DebugEvent::BreakpointHit { thread, .. } | DebugEvent::StepCompleted { thread } => {
                if !self.on_paused(*thread) {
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
    pub fn record_breakpoint_request(
        &mut self,
        path: &Path,
        line: usize,
        request_id: u32,
    ) -> bool {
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
fn jni_signature(name: &str) -> String {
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
        let payload = frames_reply(&[(0x0102_0304_0506_0708, class_id, 0x2122_2324_2526_2728)], 8);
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
        session.load_frames(&frames_reply(&[(0x0102_0304, 1, 2), (0x0506_0708, 3, 4)], 4), 4);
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
        session.load_frames(&frames_reply(&[(0x0102_0304, 1, 2), (0x0506_0708, 3, 4)], 4), 4);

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
        assert_eq!(session.store_evaluation(&[b'V'], 4).unwrap(), "void");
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
}
