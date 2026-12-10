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
    Suspended,
    Stopping,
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
        if self.state == SessionState::Suspended {
            self.state = SessionState::Running;
        }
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
}
