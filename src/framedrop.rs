//! Drop stack frame (catalog RS-602).
//!
//! A debugger stops inside a call chain. "Drop frame" asks the JVM to unwind
//! back to a caller without letting the callee finish: execution re-enters the
//! caller as if the inner call had just returned, but the call's return value
//! is thrown away. It is the escape hatch after stepping too deep into a method
//! that is slow, loops forever, or is about to fail.
//!
//! On the wire this is JDWP `StackFrame.PopFrames` (command set 10, command 4):
//! the request carries `threadID` and `frameID`, the reply carries no data.
//! The JVM implements it with JVM TI `PopFrame`, whose documented effects are
//! modelled by [`plan_drop`]:
//!
//! - the VM must support it (`canPopFrames`, see [`Capabilities`]);
//! - the thread must be suspended;
//! - the target frame and every frame above it are discarded;
//! - `finally` blocks of the discarded frames do not run;
//! - monitors acquired by the discarded frames are released;
//! - the pending return value is discarded;
//! - native (opaque) frames cannot be popped;
//! - the bottom frame has no caller to resume in, so it cannot be dropped.
//!
//! # Stack snapshot format
//!
//! The debugger already holds the frame list; this module reads a compact text
//! snapshot of one thread so a plan can be produced and tested without a VM.
//! Lines are trimmed, blank lines and `#` comments are ignored.
//!
//! ```text
//! thread 42 suspended main
//! frame 900 com.example.MainActivity.onClick(MainActivity.kt:58)
//! frame 901 com.example.MainActivity.onCreate(MainActivity.kt:31) monitors=windowLock
//! frame 902 android.app.Activity.performCreate(Activity.java:8051)
//! frame 903 com.example.Entry.main(Entry.kt:9)
//! ```
//!
//! * `thread <id> <suspended|running> <name>` comes first and appears once.
//!   The name is the rest of the line and may be empty.
//! * Each `frame <id> <class>.<method>(<location>)` line is one frame, top
//!   frame first. `<location>` is `<file>:<line>`, a bare file, `Unknown
//!   Source` or `Native Method`.
//! * Optional attributes follow the `)`: `native` and
//!   `monitors=<a>,<b>` (monitor names contain no whitespace).
//!
//! Malformed input is reported with its 1-based line number; nothing in this
//! file panics on arbitrary text or bytes. Everything is `std` only and this
//! file compiles as its own crate root.

use std::collections::BTreeSet;
use std::fmt;

/// JDWP command set of `StackFrame` requests.
pub const STACK_FRAME_COMMAND_SET: u8 = 10;
/// JDWP command `StackFrame.PopFrames` inside [`STACK_FRAME_COMMAND_SET`].
pub const POP_FRAMES_COMMAND: u8 = 4;

/// The optional VM capabilities this module needs.
///
/// JDWP reports `canPopFrames` in the `VirtualMachine.Capabilities` reply.
/// Without it `StackFrame.PopFrames` fails, so a drop is never planned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// Whether the VM implements frame popping (`canPopFrames`).
    pub can_pop_frames: bool,
}

impl Capabilities {
    /// No optional capability: every drop is rejected.
    pub const NONE: Capabilities = Capabilities {
        can_pop_frames: false,
    };

    /// Every capability this module models.
    pub const FULL: Capabilities = Capabilities {
        can_pop_frames: true,
    };
}

/// One stack frame of a suspended thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// JDWP `frameID`, opaque to the IDE.
    pub id: u64,
    /// Fully qualified class name, e.g. `com.example.MainActivity`.
    pub class: String,
    /// Method name, e.g. `onClick` or `<init>`.
    pub method: String,
    /// Source file, when the VM reports one.
    pub file: Option<String>,
    /// 1-based source line, when the VM reports one.
    pub line: Option<u32>,
    /// True for a native frame; such a frame cannot be popped.
    pub native: bool,
    /// Monitors held through this frame, as the debugger names them.
    pub monitors: Vec<String>,
}

impl Frame {
    /// `class.method` without the location.
    pub fn qualified(&self) -> String {
        format!("{}.{}", self.class, self.method)
    }

    /// `class.method(file:line)`, as shown in the frames view.
    pub fn display(&self) -> String {
        let location = match (&self.file, self.line) {
            (Some(file), Some(line)) => format!("{file}:{line}"),
            (Some(file), None) => file.clone(),
            (None, _) if self.native => "Native Method".to_string(),
            (None, _) => "Unknown Source".to_string(),
        };
        format!("{}({location})", self.qualified())
    }

    /// Parse one `frame` line's payload: `<id> <class>.<method>(<location>)`
    /// followed by optional `native` and `monitors=<a>,<b>` attributes.
    ///
    /// The text after the closing `)` is whitespace separated; monitor names
    /// are comma separated and must not contain whitespace. A malformed line
    /// is an error message, never a panic.
    pub fn parse(text: &str) -> Result<Frame, String> {
        let text = text.trim();
        let (id_text, tail) = text.split_once(char::is_whitespace).ok_or_else(|| {
            "expected `frame <id> <class>.<method>(<location>)`".to_string()
        })?;
        let id: u64 = id_text
            .parse()
            .map_err(|_| format!("invalid frame id `{id_text}`"))?;
        if id == 0 {
            return Err("frame id must be greater than zero".to_string());
        }

        let open = tail
            .find('(')
            .ok_or_else(|| "frame is missing its `(<location>)` part".to_string())?;
        let close = tail
            .rfind(')')
            .ok_or_else(|| "frame location is missing its closing `)`".to_string())?;
        if close < open {
            return Err("frame location has `)` before `(`".to_string());
        }
        let qualified = tail[..open].trim();
        let location = &tail[open + 1..close];
        let suffix = tail[close + 1..].trim();

        let (class, method) = qualified
            .rsplit_once('.')
            .ok_or_else(|| format!("frame name `{qualified}` is not `class.method`"))?;
        if class.is_empty() || method.is_empty() {
            return Err(format!("frame name `{qualified}` is not `class.method`"));
        }

        let (file, line, mut native) = parse_location(location)?;
        let mut monitors = Vec::new();
        for token in suffix.split_whitespace() {
            if token == "native" {
                native = true;
            } else if let Some(list) = token.strip_prefix("monitors=") {
                monitors = list
                    .split(',')
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string)
                    .collect();
            } else {
                return Err(format!("unknown frame attribute `{token}`"));
            }
        }

        Ok(Frame {
            id,
            class: class.to_string(),
            method: method.to_string(),
            file,
            line,
            native,
            monitors,
        })
    }
}

impl fmt::Display for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display())
    }
}

/// Split a `(<location>)` body into file, line and the native flag.
///
/// `Native Method` is a native frame. `Unknown Source` and an empty body have
/// no file. Otherwise a trailing `:<digits>` becomes the line number, which
/// keeps Windows paths like `C:\proj\Main.kt:12` intact; a colon that is not
/// followed by digits stays part of the file name. A line number that does
/// not fit in `u32` is an error.
fn parse_location(text: &str) -> Result<(Option<String>, Option<u32>, bool), String> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("Native Method") {
        return Ok((None, None, true));
    }
    if text.is_empty() || text.eq_ignore_ascii_case("Unknown Source") {
        return Ok((None, None, false));
    }
    if let Some((file, line_text)) = text.rsplit_once(':') {
        let looks_numeric =
            !file.is_empty() && !line_text.is_empty() && line_text.bytes().all(|b| b.is_ascii_digit());
        if looks_numeric {
            let line = line_text
                .parse::<u32>()
                .map_err(|_| format!("line number `{line_text}` does not fit in u32"))?;
            return Ok((Some(file.to_string()), Some(line), false));
        }
    }
    Ok((Some(text.to_string()), None, false))
}

/// Parse the `thread` line's payload: `<id> <suspended|running> <name>`.
fn parse_thread(text: &str) -> Result<(u64, bool, String), String> {
    let (id_text, tail) = text.split_once(char::is_whitespace).ok_or_else(|| {
        "expected `thread <id> <suspended|running> <name>`".to_string()
    })?;
    let id: u64 = id_text
        .parse()
        .map_err(|_| format!("invalid thread id `{id_text}`"))?;
    if id == 0 {
        return Err("thread id must be greater than zero".to_string());
    }
    let tail = tail.trim_start();
    let (state_text, name) = tail.split_once(char::is_whitespace).unwrap_or((tail, ""));
    let suspended = match state_text {
        "suspended" => true,
        "running" => false,
        other => return Err(format!("expected `suspended` or `running`, got `{other}`")),
    };
    Ok((id, suspended, name.trim().to_string()))
}

/// The frame stack of one thread, top frame first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadStack {
    /// JDWP `threadID`.
    pub thread_id: u64,
    /// Thread name as the VM reports it, possibly empty.
    pub thread_name: String,
    /// Whether the thread is suspended (a prerequisite for popping).
    pub suspended: bool,
    /// Frames ordered from the current frame (index 0) to the entry frame.
    pub frames: Vec<Frame>,
}

impl ThreadStack {
    /// A suspended, empty stack for `thread_id`.
    pub fn new(thread_id: u64, thread_name: impl Into<String>) -> ThreadStack {
        ThreadStack {
            thread_id,
            thread_name: thread_name.into(),
            suspended: true,
            frames: Vec::new(),
        }
    }

    /// Override the suspension state (a running thread cannot be popped).
    pub fn with_suspended(mut self, suspended: bool) -> ThreadStack {
        self.suspended = suspended;
        self
    }

    /// Attach a frame list, top frame first.
    pub fn with_frames(mut self, frames: Vec<Frame>) -> ThreadStack {
        self.frames = frames;
        self
    }

    /// Number of frames on the stack.
    pub fn depth(&self) -> usize {
        self.frames.len()
    }

    /// The current (top) frame, when the stack is not empty.
    pub fn top(&self) -> Option<&Frame> {
        self.frames.first()
    }

    /// The frame at `index`, where 0 is the current frame.
    pub fn frame(&self, index: usize) -> Option<&Frame> {
        self.frames.get(index)
    }

    /// Parse the snapshot format described at the top of the file.
    ///
    /// The `thread` line is required and each frame id must be unique.
    /// Errors carry the 1-based line number.
    pub fn parse(text: &str) -> Result<ThreadStack, String> {
        let mut thread: Option<(u64, bool, String)> = None;
        let mut frames = Vec::new();
        let mut seen_ids = BTreeSet::new();

        for (index, raw) in text.lines().enumerate() {
            let line_no = index + 1;
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (keyword, rest) = match line.split_once(char::is_whitespace) {
                Some((keyword, rest)) => (keyword, rest.trim_start()),
                None => (line, ""),
            };
            match keyword {
                "thread" => {
                    if thread.is_some() {
                        return Err(format!("line {line_no}: duplicate `thread` line"));
                    }
                    if !frames.is_empty() {
                        return Err(format!("line {line_no}: `thread` line after frames"));
                    }
                    let parsed = parse_thread(rest).map_err(|error| format!("line {line_no}: {error}"))?;
                    thread = Some(parsed);
                }
                "frame" => {
                    if thread.is_none() {
                        return Err(format!("line {line_no}: frame before `thread` line"));
                    }
                    let frame =
                        Frame::parse(rest).map_err(|error| format!("line {line_no}: {error}"))?;
                    if !seen_ids.insert(frame.id) {
                        return Err(format!(
                            "line {line_no}: duplicate frame id {}",
                            frame.id
                        ));
                    }
                    frames.push(frame);
                }
                other => {
                    return Err(format!(
                        "line {line_no}: expected `thread` or `frame`, got `{other}`"
                    ))
                }
            }
        }

        let (thread_id, suspended, thread_name) =
            thread.ok_or_else(|| "missing `thread` line".to_string())?;
        Ok(ThreadStack {
            thread_id,
            thread_name,
            suspended,
            frames,
        })
    }
}

/// Why a frame drop cannot be planned or encoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropError {
    /// The VM does not report `canPopFrames`.
    Unsupported,
    /// The thread is not suspended.
    NotSuspended,
    /// There are no frames to drop.
    EmptyStack,
    /// The requested frame index is past the end of the stack.
    OutOfRange {
        /// Requested index.
        index: usize,
        /// Stack depth.
        frames: usize,
    },
    /// A frame that would be discarded is native (opaque).
    NativeFrame {
        /// Index of the first native frame in the discarded range.
        index: usize,
    },
    /// The bottom frame has no caller to resume in.
    NoCaller,
    /// JDWP only defines 4- and 8-byte object ids.
    InvalidIdSize(usize),
    /// The id does not fit in the negotiated 4-byte width.
    IdTooWide(u64),
    /// The session has no plan yet.
    NoPlan,
    /// The action is not valid in the current session state.
    WrongState {
        /// What was attempted.
        action: &'static str,
        /// State the session was in.
        state: DropState,
    },
}

impl fmt::Display for DropError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DropError::Unsupported => {
                write!(f, "the VM does not support frame popping (canPopFrames is false)")
            }
            DropError::NotSuspended => {
                write!(f, "the thread must be suspended before a frame can be dropped")
            }
            DropError::EmptyStack => write!(f, "the thread has no stack frames"),
            DropError::OutOfRange { index, frames } => write!(
                f,
                "frame #{index} is out of range for a stack of {frames} frame(s)"
            ),
            DropError::NativeFrame { index } => {
                write!(f, "frame #{index} is native and cannot be popped")
            }
            DropError::NoCaller => {
                write!(f, "the bottom frame has no caller to resume in")
            }
            DropError::InvalidIdSize(size) => {
                write!(f, "object id size must be 4 or 8 bytes, got {size}")
            }
            DropError::IdTooWide(id) => {
                write!(f, "id {id} does not fit in a 4-byte object id")
            }
            DropError::NoPlan => write!(f, "no frame drop has been planned"),
            DropError::WrongState { action, state } => {
                write!(f, "cannot {action} while the session is {}", state.name())
            }
        }
    }
}

/// What dropping the selected frame would do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropPlan {
    /// Index of the selected frame in the original stack.
    pub target_index: usize,
    /// The selected frame.
    pub target: Frame,
    /// Frames discarded by the operation, top frame first; ends with
    /// [`DropPlan::target`].
    pub dropped: Vec<Frame>,
    /// The frame execution re-enters, i.e. the caller of the target.
    pub resumes_in: Frame,
    /// Monitors released because their frames are discarded, in frame order,
    /// duplicates removed.
    pub released_monitors: Vec<String>,
    /// Documented side effects worth showing before the user confirms.
    pub warnings: Vec<String>,
}

impl DropPlan {
    /// Number of frames that would be discarded.
    pub fn dropped_count(&self) -> usize {
        self.dropped.len()
    }

    /// Multi-line summary for a confirmation dialog.
    pub fn describe(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "drop {} frame(s) through #{} ({})\n",
            self.dropped.len(),
            self.target_index,
            self.target
        ));
        out.push_str(&format!("resumes in {}\n", self.resumes_in));
        if !self.released_monitors.is_empty() {
            out.push_str(&format!(
                "released monitors: {}\n",
                self.released_monitors.join(", ")
            ));
        }
        for warning in &self.warnings {
            out.push_str(&format!("note: {warning}\n"));
        }
        out
    }
}

/// Plan dropping `frame_index` and everything above it.
///
/// `frame_index` is 0-based from the current frame. The plan is read-only:
/// nothing is dropped until the returned command is sent. A native frame in
/// the discarded range, a missing capability, an unsuspended thread, an empty
/// stack, an out-of-range index and the bottom frame are all errors.
pub fn plan_drop(
    stack: &ThreadStack,
    frame_index: usize,
    capabilities: Capabilities,
) -> Result<DropPlan, DropError> {
    if !capabilities.can_pop_frames {
        return Err(DropError::Unsupported);
    }
    if !stack.suspended {
        return Err(DropError::NotSuspended);
    }
    if stack.frames.is_empty() {
        return Err(DropError::EmptyStack);
    }
    if frame_index >= stack.frames.len() {
        return Err(DropError::OutOfRange {
            index: frame_index,
            frames: stack.frames.len(),
        });
    }
    if let Some(index) = stack.frames[..=frame_index]
        .iter()
        .position(|frame| frame.native)
    {
        return Err(DropError::NativeFrame { index });
    }
    let caller = stack
        .frames
        .get(frame_index + 1)
        .ok_or(DropError::NoCaller)?
        .clone();

    let dropped: Vec<Frame> = stack.frames[..=frame_index].to_vec();
    let target = dropped.last().cloned().ok_or(DropError::NoPlan)?;

    let mut released_monitors: Vec<String> = Vec::new();
    for frame in &dropped {
        for monitor in &frame.monitors {
            if !released_monitors.contains(monitor) {
                released_monitors.push(monitor.clone());
            }
        }
    }

    let mut warnings = vec![
        "finally blocks in the discarded frames are not executed".to_string(),
        "the pending return value of the dropped call is discarded".to_string(),
    ];
    if !released_monitors.is_empty() {
        warnings.push(format!(
            "{} monitor(s) held by the discarded frames are released",
            released_monitors.len()
        ));
    }

    Ok(DropPlan {
        target_index: frame_index,
        target,
        dropped,
        resumes_in: caller,
        released_monitors,
        warnings,
    })
}

/// A JDWP command: command set, command and its data payload.
///
/// The packet header (length, id, flags) is added by the transport; this is
/// only the command-specific part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JdwpCommand {
    /// JDWP command set.
    pub command_set: u8,
    /// Command inside the set.
    pub command: u8,
    /// Command-specific payload, big-endian.
    pub data: Vec<u8>,
}

impl JdwpCommand {
    /// Command payload as lowercase hex, for logs.
    pub fn data_hex(&self) -> String {
        let mut out = String::with_capacity(self.data.len() * 2);
        for byte in &self.data {
            out.push_str(&format!("{byte:02x}"));
        }
        out
    }
}

/// Append an id in the width the VM negotiated through `VirtualMachine.IDSizes`.
fn push_id(out: &mut Vec<u8>, value: u64, id_size: usize) -> Result<(), DropError> {
    match id_size {
        4 => {
            let narrowed = u32::try_from(value).map_err(|_| DropError::IdTooWide(value))?;
            out.extend_from_slice(&narrowed.to_be_bytes());
            Ok(())
        }
        8 => {
            out.extend_from_slice(&value.to_be_bytes());
            Ok(())
        }
        other => Err(DropError::InvalidIdSize(other)),
    }
}

/// `StackFrame.PopFrames` (command set 10, command 4).
///
/// Payload: `threadID` then `frameID`, each `id_size` bytes big-endian.
/// `id_size` must be the 4 or 8 the VM reported, and a 4-byte id that does not
/// fit is rejected instead of silently truncated.
pub fn pop_frames_command(
    thread_id: u64,
    frame_id: u64,
    id_size: usize,
) -> Result<JdwpCommand, DropError> {
    let mut data = Vec::with_capacity(id_size.min(8) * 2);
    push_id(&mut data, thread_id, id_size)?;
    push_id(&mut data, frame_id, id_size)?;
    Ok(JdwpCommand {
        command_set: STACK_FRAME_COMMAND_SET,
        command: POP_FRAMES_COMMAND,
        data,
    })
}

/// Parse the `StackFrame.PopFrames` reply data.
///
/// The reply has no data section, so anything but an empty payload means the
/// stream is out of sync and is reported as an error. (The JDWP error code is
/// part of the reply header and is handled by the transport; see
/// [`jdwp_error_name`].)
pub fn parse_pop_frames_reply(payload: &[u8]) -> Result<(), String> {
    if payload.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "PopFrames reply has no data section, got {} byte(s)",
            payload.len()
        ))
    }
}

/// Human-readable name of a JDWP error code, for the failure status.
pub fn jdwp_error_name(code: u16) -> &'static str {
    match code {
        0 => "NONE",
        10 => "INVALID_THREAD",
        11 => "INVALID_THREAD_GROUP",
        12 => "INVALID_PRIORITY",
        13 => "THREAD_NOT_SUSPENDED",
        14 => "THREAD_NOT_ALIVE",
        20 => "INVALID_OBJECT",
        21 => "INVALID_CLASS",
        22 => "CLASS_NOT_PREPARED",
        23 => "INVALID_METHODID",
        24 => "INVALID_LOCATION",
        25 => "INVALID_FIELDID",
        30 => "INVALID_FRAMEID",
        31 => "NO_MORE_FRAMES",
        32 => "OPAQUE_FRAME",
        33 => "NOT_CURRENT_FRAME",
        40 => "VM_DEAD",
        99 => "NOT_IMPLEMENTED",
        _ => "UNKNOWN",
    }
}

/// Lifecycle of one frame drop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropState {
    /// Nothing planned.
    Idle,
    /// A plan exists and can be requested.
    Planned,
    /// The PopFrames command was sent and a reply is outstanding.
    Requested,
    /// The reply arrived and the stack was updated.
    Dropped,
    /// The VM answered with an error; the string names it.
    Failed(String),
}

impl DropState {
    /// Short lower-case name for status lines and errors.
    pub fn name(&self) -> &'static str {
        match self {
            DropState::Idle => "idle",
            DropState::Planned => "planned",
            DropState::Requested => "requested",
            DropState::Dropped => "dropped",
            DropState::Failed(_) => "failed",
        }
    }
}

/// Plan, request and confirm one frame drop against a stack snapshot.
///
/// The stack is only changed by [`DropSession::on_reply`], after the VM
/// confirmed the pop, so a failed request leaves it untouched. A new plan can
/// be made after a drop (the remaining stack is the caller chain).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropSession {
    stack: ThreadStack,
    capabilities: Capabilities,
    id_size: usize,
    state: DropState,
    plan: Option<DropPlan>,
}

impl DropSession {
    /// A session over `stack`, with the VM capabilities and negotiated id size.
    pub fn new(stack: ThreadStack, capabilities: Capabilities, id_size: usize) -> DropSession {
        DropSession {
            stack,
            capabilities,
            id_size,
            state: DropState::Idle,
            plan: None,
        }
    }

    /// The thread stack, updated after a confirmed drop.
    pub fn stack(&self) -> &ThreadStack {
        &self.stack
    }

    /// The current state.
    pub fn state(&self) -> &DropState {
        &self.state
    }

    /// The last plan, kept for display after the drop.
    pub fn current_plan(&self) -> Option<&DropPlan> {
        self.plan.as_ref()
    }

    /// Plan a drop of `frame_index`; replaces any previous plan.
    pub fn plan_frame(&mut self, frame_index: usize) -> Result<DropPlan, DropError> {
        if self.state == DropState::Requested {
            return Err(DropError::WrongState {
                action: "plan a frame drop",
                state: self.state.clone(),
            });
        }
        let plan = plan_drop(&self.stack, frame_index, self.capabilities)?;
        self.plan = Some(plan.clone());
        self.state = DropState::Planned;
        Ok(plan)
    }

    /// Encode the planned drop and move to `Requested`.
    pub fn request(&mut self) -> Result<JdwpCommand, DropError> {
        if self.state != DropState::Planned {
            return Err(DropError::WrongState {
                action: "request a frame drop",
                state: self.state.clone(),
            });
        }
        let target = self
            .plan
            .as_ref()
            .map(|plan| plan.target.id)
            .ok_or(DropError::NoPlan)?;
        let command = pop_frames_command(self.stack.thread_id, target, self.id_size)?;
        self.state = DropState::Requested;
        Ok(command)
    }

    /// Record the VM's reply and discard the planned frames.
    pub fn on_reply(&mut self, payload: &[u8]) -> Result<(), String> {
        if self.state != DropState::Requested {
            return Err(format!(
                "no frame drop is in flight (session is {})",
                self.state.name()
            ));
        }
        parse_pop_frames_reply(payload)?;
        let index = self
            .plan
            .as_ref()
            .map(|plan| plan.target_index)
            .ok_or_else(|| "no frame drop has been planned".to_string())?;
        let keep_from = index + 1;
        if keep_from > self.stack.frames.len() {
            return Err(format!(
                "planned frame #{index} is no longer on the stack of {} frame(s)",
                self.stack.frames.len()
            ));
        }
        self.stack.frames.drain(..keep_from);
        self.state = DropState::Dropped;
        Ok(())
    }

    /// Record a JDWP error reply; returns whether it was applied.
    pub fn on_error(&mut self, error_code: u16) -> bool {
        if self.state != DropState::Requested {
            return false;
        }
        self.state = DropState::Failed(format!("{} ({error_code})", jdwp_error_name(error_code)));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SNAPSHOT: &str = "\
# A UI thread stopped in a click handler.
thread 42 suspended main
frame 900 com.example.MainActivity.onClick(MainActivity.kt:58)
frame 901 com.example.MainActivity.onCreate(MainActivity.kt:31) monitors=windowLock
frame 902 android.app.Activity.performCreate(Activity.java:8051)
frame 903 com.example.Entry.main(Entry.kt:9)
";

    fn stack() -> ThreadStack {
        ThreadStack::parse(SNAPSHOT).expect("sample snapshot parses")
    }

    #[test]
    fn parses_a_realistic_snapshot() {
        let stack = stack();
        assert_eq!(stack.thread_id, 42);
        assert_eq!(stack.thread_name, "main");
        assert!(stack.suspended);
        assert_eq!(stack.depth(), 4);
        let top = stack.top().expect("a top frame");
        assert_eq!(top.id, 900);
        assert_eq!(top.class, "com.example.MainActivity");
        assert_eq!(top.method, "onClick");
        assert_eq!(top.file.as_deref(), Some("MainActivity.kt"));
        assert_eq!(top.line, Some(58));
        assert!(!top.native);
        assert!(top.monitors.is_empty());
    }

    #[test]
    fn parses_crlf_and_comments() {
        let text = SNAPSHOT.replace('\n', "\r\n");
        let stack = ThreadStack::parse(&text).expect("CRLF snapshot parses");
        assert_eq!(stack.depth(), 4);
        assert_eq!(stack.frame(1).map(|frame| frame.line), Some(Some(31)));
    }

    #[test]
    fn parses_an_empty_stack() {
        let stack = ThreadStack::parse("thread 7 suspended worker-1").expect("thread only");
        assert_eq!(stack.depth(), 0);
        assert_eq!(stack.thread_name, "worker-1");
        assert!(stack.top().is_none());
    }

    #[test]
    fn native_method_location_marks_the_frame_native() {
        let stack = stack();
        // Frame 902 has a real Java location; a synthetic one has none.
        let frame = Frame::parse("77 android.os.MessageQueue.nativePollOnce(Native Method)")
            .expect("native frame parses");
        assert!(frame.native);
        assert!(frame.file.is_none());
        assert!(frame.line.is_none());
        assert_eq!(frame.display(), "android.os.MessageQueue.nativePollOnce(Native Method)");
        assert_eq!(stack.frame(2).map(|f| f.native), Some(false));
    }

    #[test]
    fn unknown_source_and_file_only_locations_parse() {
        let unknown = Frame::parse("1 a.B.run(Unknown Source)").expect("unknown source");
        assert_eq!(unknown.file, None);
        assert_eq!(unknown.line, None);
        let file_only = Frame::parse("2 a.B.run(Main.kt)").expect("file only");
        assert_eq!(file_only.file.as_deref(), Some("Main.kt"));
        assert_eq!(file_only.line, None);
        let windows = Frame::parse(r"3 a.B.run(C:\proj\Main.kt:12)").expect("windows path");
        assert_eq!(windows.file.as_deref(), Some(r"C:\proj\Main.kt"));
        assert_eq!(windows.line, Some(12));
    }

    #[test]
    fn frame_attributes_are_order_independent() {
        let a = Frame::parse("5 a.B.run(Main.kt:1) native monitors=one,two").expect("attrs");
        let b = Frame::parse("5 a.B.run(Main.kt:1) monitors=one,two native").expect("attrs");
        assert_eq!(a, b);
        assert!(a.native);
        assert_eq!(a.monitors, vec!["one".to_string(), "two".to_string()]);
        assert_eq!(a.qualified(), "a.B.run");
    }

    #[test]
    fn malformed_snapshots_are_errors_not_panics() {
        let cases = [
            "",
            "   \r\n\t",
            "frame 1 a.B(c.kt:1)",
            "thread 0 suspended main",
            "thread x suspended main",
            "thread 1 paused main",
            "thread 1 suspended main\nthread 2 suspended other",
            "thread 1 suspended main\nframe 0 a.B(c.kt:1)",
            "thread 1 suspended main\nframe 1 aB(c.kt:1)",
            "thread 1 suspended main\nframe 1 a.B(c.kt:1) weird",
            "thread 1 suspended main\nframe 1 a.B(c.kt:99999999999)",
            "thread 1 suspended main\nframe 1 a.B",
            "thread 1 suspended main\nframe 1 a.B(c.kt:1",
            "thread 1 suspended main\nframe 1 a.B)c.kt:1(",
            "thread 1 suspended main\nbogus line",
            "\u{0}\u{fffd}",
        ];
        for text in cases {
            assert!(
                ThreadStack::parse(text).is_err(),
                "{text:?} should not parse"
            );
        }
    }

    #[test]
    fn duplicate_frame_ids_are_rejected() {
        let text = "thread 1 suspended main\nframe 5 a.B(c.kt:1)\nframe 5 a.C(d.kt:2)";
        let error = ThreadStack::parse(text).expect_err("duplicate id");
        assert!(error.contains("duplicate frame id 5"), "{error}");
        assert!(error.contains("line 3"), "{error}");
    }

    #[test]
    fn plan_drops_the_target_and_everything_above_it() {
        let stack = stack();
        let plan = plan_drop(&stack, 1, Capabilities::FULL).expect("a plan");
        assert_eq!(plan.target_index, 1);
        assert_eq!(plan.dropped_count(), 2);
        assert_eq!(plan.dropped[0].id, 900);
        assert_eq!(plan.target.id, 901);
        assert_eq!(plan.resumes_in.id, 902);
        assert_eq!(plan.released_monitors, vec!["windowLock".to_string()]);
    }

    #[test]
    fn plan_of_the_top_frame_drops_only_it() {
        let plan = plan_drop(&stack(), 0, Capabilities::FULL).expect("a plan");
        assert_eq!(plan.dropped_count(), 1);
        assert_eq!(plan.target.id, 900);
        assert_eq!(plan.resumes_in.id, 901);
        assert!(plan.released_monitors.is_empty());
    }

    #[test]
    fn plan_rejects_the_bottom_frame() {
        let stack = stack();
        let error = plan_drop(&stack, stack.depth() - 1, Capabilities::FULL)
            .expect_err("no caller");
        assert_eq!(error, DropError::NoCaller);
    }

    #[test]
    fn plan_rejects_native_frames_in_the_discarded_range() {
        let text = "thread 1 suspended main\nframe 10 a.B(c.kt:1)\nframe 11 a.C.nativeRun(Native Method)\nframe 12 a.D.run(d.kt:3)";
        let stack = ThreadStack::parse(text).expect("snapshot");
        assert_eq!(
            plan_drop(&stack, 2, Capabilities::FULL).expect_err("native above"),
            DropError::NativeFrame { index: 1 }
        );
        assert_eq!(
            plan_drop(&stack, 1, Capabilities::FULL).expect_err("native target"),
            DropError::NativeFrame { index: 1 }
        );
        // Dropping above the native frame is fine.
        assert!(plan_drop(&stack, 0, Capabilities::FULL).is_ok());
    }

    #[test]
    fn plan_rejects_out_of_range() {
        let stack = stack();
        assert_eq!(
            plan_drop(&stack, 4, Capabilities::FULL).expect_err("out of range"),
            DropError::OutOfRange {
                index: 4,
                frames: 4
            }
        );
    }

    #[test]
    fn plan_requires_the_capability() {
        assert_eq!(
            plan_drop(&stack(), 0, Capabilities::NONE).expect_err("unsupported"),
            DropError::Unsupported
        );
    }

    #[test]
    fn plan_requires_a_suspended_thread() {
        let stack = stack().with_suspended(false);
        assert_eq!(
            plan_drop(&stack, 0, Capabilities::FULL).expect_err("running"),
            DropError::NotSuspended
        );
    }

    #[test]
    fn plan_rejects_an_empty_stack() {
        let stack = ThreadStack::new(9, "main");
        assert_eq!(
            plan_drop(&stack, 0, Capabilities::FULL).expect_err("empty"),
            DropError::EmptyStack
        );
    }

    #[test]
    fn plan_releases_each_monitor_once() {
        let text = "thread 1 suspended main\nframe 10 a.B(c.kt:1) monitors=lockA,lockB\nframe 11 a.C.run(d.kt:2) monitors=lockB\nframe 12 a.D.run(e.kt:3)";
        let stack = ThreadStack::parse(text).expect("snapshot");
        let plan = plan_drop(&stack, 1, Capabilities::FULL).expect("a plan");
        assert_eq!(
            plan.released_monitors,
            vec!["lockA".to_string(), "lockB".to_string()]
        );
    }

    #[test]
    fn plan_describe_shows_frames_monitors_and_notes() {
        let plan = plan_drop(&stack(), 1, Capabilities::FULL).expect("a plan");
        let text = plan.describe();
        assert!(text.contains("drop 2 frame(s) through #1"));
        assert!(text.contains("com.example.MainActivity.onCreate(MainActivity.kt:31)"));
        assert!(text.contains("resumes in android.app.Activity.performCreate(Activity.java:8051)"));
        assert!(text.contains("released monitors: windowLock"));
        assert!(text.contains("finally"));
        assert!(text.contains("return value"));
        assert!(text.ends_with('\n'));
    }

    #[test]
    fn pop_frames_command_encodes_eight_byte_ids() {
        let command = pop_frames_command(0x1122334455667788, 0x99AABBCCDDEEFF00, 8)
            .expect("an 8-byte command");
        assert_eq!(command.command_set, STACK_FRAME_COMMAND_SET);
        assert_eq!(command.command, POP_FRAMES_COMMAND);
        assert_eq!(
            command.data,
            vec![
                0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE,
                0xFF, 0x00
            ]
        );
        assert_eq!(command.data_hex().len(), 32);
    }

    #[test]
    fn pop_frames_command_encodes_four_byte_ids() {
        let command =
            pop_frames_command(0x11223344, 0x55667788, 4).expect("a 4-byte command");
        assert_eq!(
            command.data,
            vec![0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]
        );
    }

    #[test]
    fn pop_frames_command_rejects_bad_id_sizes() {
        for size in [0usize, 1, 2, 3, 5, 6, 7, 16] {
            assert_eq!(
                pop_frames_command(1, 2, size).expect_err("bad id size"),
                DropError::InvalidIdSize(size)
            );
        }
    }

    #[test]
    fn pop_frames_command_rejects_ids_that_do_not_fit() {
        assert_eq!(
            pop_frames_command(u64::MAX, 1, 4).expect_err("thread id too wide"),
            DropError::IdTooWide(u64::MAX)
        );
        assert_eq!(
            pop_frames_command(1, 0x1_0000_0000, 4).expect_err("frame id too wide"),
            DropError::IdTooWide(0x1_0000_0000)
        );
    }

    #[test]
    fn pop_frames_reply_must_be_empty() {
        assert!(parse_pop_frames_reply(&[]).is_ok());
        for len in 1..=8 {
            assert!(
                parse_pop_frames_reply(&vec![0u8; len]).is_err(),
                "{len} stray byte(s) must be rejected"
            );
        }
    }

    #[test]
    fn session_plans_requests_and_applies_the_reply() {
        let mut session = DropSession::new(stack(), Capabilities::FULL, 8);
        assert_eq!(session.state(), &DropState::Idle);

        let plan = session.plan_frame(1).expect("a plan");
        assert_eq!(plan.target.id, 901);
        assert_eq!(session.state(), &DropState::Planned);

        let command = session.request().expect("a command");
        assert_eq!(command.command_set, STACK_FRAME_COMMAND_SET);
        assert_eq!(command.command, POP_FRAMES_COMMAND);
        assert_eq!(session.state(), &DropState::Requested);

        session.on_reply(&[]).expect("the reply");
        assert_eq!(session.state(), &DropState::Dropped);
        assert_eq!(session.stack().depth(), 2);
        assert_eq!(session.stack().top().map(|frame| frame.id), Some(902));

        // A second drop works on the updated stack.
        session.plan_frame(0).expect("a second plan");
        assert_eq!(session.request().expect("a second command").data.len(), 16);
    }

    #[test]
    fn session_rejects_out_of_order_steps() {
        let mut session = DropSession::new(stack(), Capabilities::FULL, 8);
        assert!(session.request().is_err(), "request before plan");
        assert!(session.on_reply(&[]).is_err(), "reply before request");
        assert!(!session.on_error(32), "error before request");

        session.plan_frame(0).expect("a plan");
        assert!(session.on_reply(&[]).is_err(), "reply before request");
        session.request().expect("a command");
        assert!(
            session.plan_frame(0).is_err(),
            "cannot re-plan while a request is in flight"
        );
        session.on_reply(&[]).expect("the reply");
        assert!(session.on_reply(&[]).is_err(), "only one reply");
    }

    #[test]
    fn session_records_a_vm_error_without_touching_the_stack() {
        let mut session = DropSession::new(stack(), Capabilities::FULL, 8);
        session.plan_frame(0).expect("a plan");
        session.request().expect("a command");
        assert!(session.on_error(32));
        assert_eq!(
            session.state(),
            &DropState::Failed("OPAQUE_FRAME (32)".to_string())
        );
        assert_eq!(session.stack().depth(), 4);
        assert!(!session.on_error(32), "the error is recorded once");
    }

    #[test]
    fn jdwp_error_names_cover_the_pop_frames_failures() {
        assert_eq!(jdwp_error_name(0), "NONE");
        assert_eq!(jdwp_error_name(13), "THREAD_NOT_SUSPENDED");
        assert_eq!(jdwp_error_name(30), "INVALID_FRAMEID");
        assert_eq!(jdwp_error_name(31), "NO_MORE_FRAMES");
        assert_eq!(jdwp_error_name(32), "OPAQUE_FRAME");
        assert_eq!(jdwp_error_name(40), "VM_DEAD");
        assert_eq!(jdwp_error_name(12345), "UNKNOWN");
    }
}
