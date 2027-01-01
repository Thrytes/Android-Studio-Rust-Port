//! Transport-agnostic JDWP conversation for the Java debugger.
//!
//! JDWP rides on top of any byte stream (the app wires a TCP connection to
//! `adb forward`). This module owns the packet framing and the request/reply
//! bookkeeping: a caller sends one command and gets its reply back, while
//! event packets that arrive in between are parked for `next_event`.
//!
//! The transport is a trait so tests can drive the conversation with an
//! in-memory pipe instead of a socket.

use std::collections::VecDeque;

use crate::jdwp::{Reader, Writer};

/// The fixed JDWP greeting exchanged right after the connection opens.
const HANDSHAKE: &[u8] = b"JDWP-Handshake";

/// Bit set in the flags byte of a packet that answers a command.
const REPLY_FLAG: u8 = 0x80;

/// Length of the JDWP header that precedes every packet payload.
const HEADER_LEN: usize = 11;

/// Hard ceiling on a packet. The length field is peer-controlled, so without
/// a cap a garbage header could ask for a multi-gigabyte allocation.
const MAX_PACKET_LEN: usize = 16 * 1024 * 1024;

/// Event kinds from `JDWP.EventKind` the debugger subscribes to and decodes.
pub const EVENT_SINGLE_STEP: u8 = 1;
pub const EVENT_BREAKPOINT: u8 = 2;
pub const EVENT_CLASS_PREPARE: u8 = 8;
pub const EVENT_VM_START: u8 = 90;
pub const EVENT_VM_DEATH: u8 = 99;

/// `JDWP.SuspendPolicy`: suspend every thread in the VM.
pub const SUSPEND_ALL: u8 = 2;

/// `JDWP.TypeTag`: a location's class id names a class.
const TYPE_TAG_CLASS: u8 = 1;

/// Modifier kinds from the `EventRequest.Set` modifier list.
const MODIFIER_CLASS_MATCH: u8 = 5;
const MODIFIER_LOCATION_ONLY: u8 = 7;

/// `EventRequest.Set` (command set 15, command 1).
const EVENT_REQUEST_SET: (u8, u8) = (15, 1);
/// `EventRequest.Clear` (command set 15, command 2).
const EVENT_REQUEST_CLEAR: (u8, u8) = (15, 2);
/// `VirtualMachine.ClassesBySignature` (command set 1, command 2).
const VM_CLASSES_BY_SIGNATURE: (u8, u8) = (1, 2);
/// `ReferenceType.Methods` (command set 2, command 1).
const REFERENCE_TYPE_METHODS: (u8, u8) = (2, 1);
/// `ReferenceType.Fields` (command set 2, command 4).
const REFERENCE_TYPE_FIELDS: (u8, u8) = (2, 4);
/// `ReferenceType.SourceFile` (command set 2, command 7).
const REFERENCE_TYPE_SOURCE_FILE: (u8, u8) = (2, 7);
/// `Method.LineTable` (command set 6, command 2).
const METHOD_LINE_TABLE: (u8, u8) = (6, 2);
/// `StackFrame.Evaluate` (command set 16, command 1).
const STACK_FRAME_EVALUATE: (u8, u8) = (16, 1);

/// Byte pipe carrying JDWP packets. A real implementation wraps a TCP
/// stream; tests use an in-memory queue.
pub trait Transport {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String>;
    fn recv(&mut self) -> Result<Vec<u8>, String>;
    /// Raw bytes before the JDWP handshake. Framed transports override this
    /// so the 14-byte greeting is not parsed as a packet header.
    fn recv_raw(&mut self) -> Result<Vec<u8>, String> {
        self.recv()
    }
    /// Wait at most `timeout` for one complete packet. `Ok(None)` means the
    /// timeout expired; an event arriving later must not be lost. Transports
    /// without timed reads keep the default error.
    fn recv_timeout(&mut self, timeout: std::time::Duration) -> Result<Option<Vec<u8>>, String> {
        let _ = timeout;
        Err("timed reads are not supported by this transport".to_string())
    }
}

/// One decoded JDWP packet. Command set/command fields are not needed by the
/// conversation layer, so only the fields it acts on are kept.
struct Packet {
    id: u32,
    /// True when the flags byte marked this packet as a reply.
    reply: bool,
    /// VM error code for replies; 0 for events.
    error: u16,
    data: Vec<u8>,
}

/// A code location reported by a JDWP event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Location {
    /// `JDWP.TypeTag` of the declaring type.
    pub type_tag: u8,
    pub class_id: u64,
    pub method_id: u64,
    /// Bytecode index inside the method.
    pub index: u64,
}

/// One method declared by a runtime class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MethodInfo {
    pub id: u64,
    pub name: String,
    /// JNI signature, e.g. `(Landroid/os/Bundle;)V`.
    pub signature: String,
}

/// One field declared by a runtime class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldInfo {
    pub id: u64,
    pub name: String,
    /// JNI signature, e.g. `I` or `Lcom/example/Model;`.
    pub signature: String,
    /// `JDWP.Field.ModBits`: 1 is public, 8 is static, and so on.
    pub mod_bits: u32,
}

/// One decoded event from a composite event packet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DebugEvent {
    /// A breakpoint request matched.
    BreakpointHit { thread: u64, location: Location },
    /// A single-step request fired.
    StepCompleted { thread: u64 },
    /// The debuggee VM exited.
    VmDeath,
    /// The debuggee VM started.
    VmStarted,
    /// A class was prepared (loaded and initialized); `class` is its JNI
    /// signature, e.g. `Lcom/example/Main;`.
    ClassPrepare { thread: u64, class: String },
    /// An event kind this decoder does not model, or a truncated payload.
    Unknown,
}

/// A JDWP conversation over an arbitrary transport.
pub struct DebuggerClient<T: Transport> {
    transport: T,
    /// Last command id handed out; ids start at 1 so 0 stays unused.
    next_id: u32,
    /// Event packets received while waiting for a reply, kept in order.
    events: VecDeque<Vec<u8>>,
    /// Bytes received from the transport but not yet consumed as a packet.
    incoming: Vec<u8>,
}

impl<T: Transport> DebuggerClient<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            next_id: 0,
            events: VecDeque::new(),
            incoming: Vec::new(),
        }
    }

    /// Exchange the JDWP greeting. Must run before any packet.
    pub fn handshake(&mut self) -> Result<(), String> {
        self.transport.send(HANDSHAKE)?;
        while self.incoming.len() < HANDSHAKE.len() {
            let chunk = self.transport.recv_raw()?;
            if chunk.is_empty() {
                return Err("debugger transport closed".to_string());
            }
            self.incoming.extend_from_slice(&chunk);
        }
        let echo: Vec<u8> = self.incoming.drain(..HANDSHAKE.len()).collect();
        if echo != HANDSHAKE {
            return Err("JDWP handshake was not echoed".to_string());
        }
        Ok(())
    }

    /// Send one command and return the payload of its reply.
    ///
    /// Event packets that arrive before the reply are queued for
    /// `next_event` instead of being lost.
    pub fn execute(
        &mut self,
        command_set: u8,
        command: u8,
        data: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.next_id = self.next_id.wrapping_add(1);
        let id = self.next_id;
        let outgoing = encode_command(id, command_set, command, data)?;
        self.transport.send(&outgoing)?;
        loop {
            let packet = self.read_packet()?;
            if !packet.reply {
                self.events.push_back(packet.data);
                continue;
            }
            if packet.id != id {
                // A reply to an older command: there is no waiter for it,
                // so dropping it is the only safe option.
                continue;
            }
            if packet.error != 0 {
                return Err(format!("JDWP error code {}", packet.error));
            }
            return Ok(packet.data);
        }
    }

    /// Return the next event payload, reading packets until one arrives.
    pub fn next_event(&mut self) -> Result<Vec<u8>, String> {
        if let Some(event) = self.events.pop_front() {
            return Ok(event);
        }
        loop {
            let packet = self.read_packet()?;
            if !packet.reply {
                return Ok(packet.data);
            }
            // A stray reply with no pending command cannot be an event.
        }
    }

    /// Read the next event packet and decode its first event.
    ///
    /// A malformed payload decodes to [`DebugEvent::Unknown`] instead of an
    /// error: the connection is still usable, only that event is unreadable.
    pub fn next_debug_event(&mut self, id_size: usize) -> Result<DebugEvent, String> {
        let payload = self.next_event()?;
        Ok(decode_event(&payload, id_size))
    }

    /// Wait at most `timeout` for the next event packet. `Ok(None)` means no
    /// event arrived in time, so the caller can keep serving other requests.
    pub fn try_next_event(
        &mut self,
        timeout: std::time::Duration,
    ) -> Result<Option<Vec<u8>>, String> {
        if let Some(event) = self.events.pop_front() {
            return Ok(Some(event));
        }
        loop {
            let Some(packet_bytes) = self.transport.recv_timeout(timeout)? else {
                return Ok(None);
            };
            let (packet, _) = crate::jdwp::decode(&packet_bytes)?;
            if packet.kind == crate::jdwp::PacketKind::Command {
                return Ok(Some(packet.data));
            }
            // A stray reply with no pending command cannot be an event.
        }
    }

    /// Like [`Self::next_debug_event`], bounded by `timeout`.
    pub fn try_next_debug_event(
        &mut self,
        id_size: usize,
        timeout: std::time::Duration,
    ) -> Result<Option<DebugEvent>, String> {
        Ok(self
            .try_next_event(timeout)?
            .map(|payload| decode_event(&payload, id_size)))
    }

    /// Send `EventRequest.Set` for a breakpoint and return the VM-assigned
    /// request id.
    ///
    /// `class_id`, `method_id` and `index` name the exact location; the VM
    /// resolves them against the loaded classes and rejects unknown ones with
    /// a JDWP error.
    pub fn set_breakpoint_request(
        &mut self,
        class_id: u64,
        method_id: u64,
        index: u64,
        id_size: usize,
    ) -> Result<u32, String> {
        let mut writer = Writer::new();
        writer
            .u1(EVENT_BREAKPOINT)
            .u1(SUSPEND_ALL)
            .u4(1) // one modifier
            .u1(MODIFIER_LOCATION_ONLY)
            .u1(TYPE_TAG_CLASS)
            .id(class_id, id_size)
            .id(method_id, id_size)
            .u8(index);
        self.set_request(&writer.into_bytes())
    }

    /// Send `EventRequest.Set` for a `ClassPrepare` event and return the
    /// VM-assigned request id.
    ///
    /// `class_pattern` optionally filters by class name; the pattern is a
    /// simple name or a fully qualified name, with `*` as a wildcard, exactly
    /// as the JDWP `ClassMatch` modifier defines it.
    pub fn set_class_prepare_request(
        &mut self,
        class_pattern: Option<&str>,
    ) -> Result<u32, String> {
        let mut writer = Writer::new();
        writer.u1(EVENT_CLASS_PREPARE).u1(SUSPEND_ALL);
        match class_pattern {
            Some(pattern) => {
                writer.u4(1).u1(MODIFIER_CLASS_MATCH).string(pattern);
            }
            None => {
                writer.u4(0);
            }
        }
        self.set_request(&writer.into_bytes())
    }

    /// Send `EventRequest.Set` and read the request id out of its reply.
    fn set_request(&mut self, data: &[u8]) -> Result<u32, String> {
        let reply = self.execute(EVENT_REQUEST_SET.0, EVENT_REQUEST_SET.1, data)?;
        let mut reader = Reader::new(&reply);
        reader
            .u4()
            .map_err(|_| "EventRequest.Set reply is missing its request id".to_string())
    }

    /// Send `EventRequest.Clear` for one request.
    ///
    /// The event kind must match the request being cleared; the VM answers
    /// with an error when the id is unknown or already cleared.
    pub fn clear_event_request(&mut self, event_kind: u8, request_id: u32) -> Result<(), String> {
        let mut data = Vec::with_capacity(5);
        data.push(event_kind);
        data.extend_from_slice(&request_id.to_be_bytes());
        self.execute(EVENT_REQUEST_CLEAR.0, EVENT_REQUEST_CLEAR.1, &data)?;
        Ok(())
    }

    /// Send `StackFrame.Evaluate` and return the tagged-value reply.
    ///
    /// The reply is one JDWP `Value` (`tag (1)` plus the tag's value bytes);
    /// decoding it into text is the session's job so a JDWP error code and a
    /// malformed value stay distinguishable.
    pub fn evaluate(
        &mut self,
        frame_id: u64,
        thread_id: u64,
        expression: &str,
        id_size: usize,
    ) -> Result<Vec<u8>, String> {
        let data = evaluate_payload(frame_id, thread_id, expression, id_size);
        self.execute(STACK_FRAME_EVALUATE.0, STACK_FRAME_EVALUATE.1, &data)
    }

    /// Runtime class ids whose JNI signature is `signature`.
    ///
    /// `signature` is the descriptor form, e.g. `Lcom/example/Main;`. Several
    /// ids can come back when the class was loaded by more than one loader.
    pub fn classes_by_signature(
        &mut self,
        signature: &str,
        id_size: usize,
    ) -> Result<Vec<u64>, String> {
        let mut writer = Writer::new();
        writer.string(signature);
        let reply = self.execute(
            VM_CLASSES_BY_SIGNATURE.0,
            VM_CLASSES_BY_SIGNATURE.1,
            &writer.into_bytes(),
        )?;
        let mut reader = Reader::new(&reply);
        let count = reader
            .u4()
            .map_err(|_| "ClassesBySignature reply is missing its count".to_string())?;
        let mut classes = Vec::new();
        for _ in 0..count {
            reader
                .u1()
                .map_err(|_| "ClassesBySignature reply is truncated".to_string())?;
            classes.push(
                reader
                    .id(id_size)
                    .map_err(|_| "ClassesBySignature reply is truncated".to_string())?,
            );
            reader
                .u4()
                .map_err(|_| "ClassesBySignature reply is truncated".to_string())?;
        }
        Ok(classes)
    }

    /// Methods declared by the runtime class `class_id`.
    pub fn methods(&mut self, class_id: u64, id_size: usize) -> Result<Vec<MethodInfo>, String> {
        let mut writer = Writer::new();
        writer.id(class_id, id_size);
        let reply = self.execute(
            REFERENCE_TYPE_METHODS.0,
            REFERENCE_TYPE_METHODS.1,
            &writer.into_bytes(),
        )?;
        let mut reader = Reader::new(&reply);
        let count = reader
            .u4()
            .map_err(|_| "Methods reply is missing its count".to_string())?;
        let mut methods = Vec::new();
        for _ in 0..count {
            let truncated = || "Methods reply is truncated".to_string();
            let id = reader.id(id_size).map_err(|_| truncated())?;
            let name = reader.string().map_err(|_| truncated())?;
            let signature = reader.string().map_err(|_| truncated())?;
            reader.u4().map_err(|_| truncated())?;
            methods.push(MethodInfo {
                id,
                name,
                signature,
            });
        }
        Ok(methods)
    }

    /// Fields declared by the runtime class `class_id`.
    pub fn fields(&mut self, class_id: u64, id_size: usize) -> Result<Vec<FieldInfo>, String> {
        let mut writer = Writer::new();
        writer.id(class_id, id_size);
        let reply = self.execute(
            REFERENCE_TYPE_FIELDS.0,
            REFERENCE_TYPE_FIELDS.1,
            &writer.into_bytes(),
        )?;
        let mut reader = Reader::new(&reply);
        let count = reader
            .u4()
            .map_err(|_| "Fields reply is missing its count".to_string())?;
        let mut fields = Vec::new();
        for _ in 0..count {
            let truncated = || "Fields reply is truncated".to_string();
            let id = reader.id(id_size).map_err(|_| truncated())?;
            let name = reader.string().map_err(|_| truncated())?;
            let signature = reader.string().map_err(|_| truncated())?;
            let mod_bits = reader.u4().map_err(|_| truncated())?;
            fields.push(FieldInfo {
                id,
                name,
                signature,
                mod_bits,
            });
        }
        Ok(fields)
    }

    /// `(code index, source line)` pairs of one method, in VM order.
    pub fn line_table(
        &mut self,
        class_id: u64,
        method_id: u64,
        id_size: usize,
    ) -> Result<Vec<(u64, u32)>, String> {
        let mut writer = Writer::new();
        writer.id(class_id, id_size).id(method_id, id_size);
        let reply = self.execute(
            METHOD_LINE_TABLE.0,
            METHOD_LINE_TABLE.1,
            &writer.into_bytes(),
        )?;
        let mut reader = Reader::new(&reply);
        let truncated = || "LineTable reply is truncated".to_string();
        reader.u8().map_err(|_| truncated())?;
        reader.u8().map_err(|_| truncated())?;
        let count = reader.u4().map_err(|_| truncated())?;
        let mut table = Vec::new();
        for _ in 0..count {
            let index = reader.u8().map_err(|_| truncated())?;
            let line = reader.u4().map_err(|_| truncated())?;
            table.push((index, line));
        }
        Ok(table)
    }

    /// Name of the source file that declared the runtime class `class_id`.
    pub fn source_file(&mut self, class_id: u64, id_size: usize) -> Result<String, String> {
        let mut writer = Writer::new();
        writer.id(class_id, id_size);
        let reply = self.execute(
            REFERENCE_TYPE_SOURCE_FILE.0,
            REFERENCE_TYPE_SOURCE_FILE.1,
            &writer.into_bytes(),
        )?;
        let mut reader = Reader::new(&reply);
        reader
            .string()
            .map_err(|_| "SourceFile reply is missing its name".to_string())
    }

    /// Source line of a runtime location, through the method's line table.
    pub fn source_line(
        &mut self,
        location: &Location,
        id_size: usize,
    ) -> Result<Option<u32>, String> {
        let table = self.line_table(location.class_id, location.method_id, id_size)?;
        Ok(line_for_index(&table, location.index))
    }

    /// Read exactly `count` bytes, pulling from the transport as needed.
    fn take(&mut self, count: usize) -> Result<Vec<u8>, String> {
        while self.incoming.len() < count {
            let chunk = self.transport.recv()?;
            if chunk.is_empty() {
                // An empty read means the peer closed; waiting again would spin.
                return Err("debugger transport closed".to_string());
            }
            self.incoming.extend_from_slice(&chunk);
        }
        Ok(self.incoming.drain(..count).collect())
    }

    /// Read one packet, validating its length before buffering its body.
    fn read_packet(&mut self) -> Result<Packet, String> {
        let header = self.take(HEADER_LEN)?;
        let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        if length < HEADER_LEN {
            return Err(format!("invalid JDWP packet length {length}"));
        }
        if length > MAX_PACKET_LEN {
            return Err(format!(
                "JDWP packet length {length} exceeds the 16 MiB cap"
            ));
        }
        let body = self.take(length - HEADER_LEN)?;
        let id = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
        let flags = header[8];
        let (reply, error) = if flags & REPLY_FLAG != 0 {
            (true, u16::from_be_bytes([header[9], header[10]]))
        } else {
            (false, 0)
        };
        Ok(Packet {
            id,
            reply,
            error,
            data: body,
        })
    }
}

/// Payload of a `StackFrame.Evaluate` command.
///
/// Layout: `frameID`, `threadID`, then the expression as a JDWP string
/// (`u4` byte length followed by UTF-8 bytes).
pub fn evaluate_payload(
    frame_id: u64,
    thread_id: u64,
    expression: &str,
    id_size: usize,
) -> Vec<u8> {
    let mut writer = Writer::new();
    writer
        .id(frame_id, id_size)
        .id(thread_id, id_size)
        .string(expression);
    writer.into_bytes()
}

/// Source line for a bytecode index: the closest line-table entry at or
/// before it.
///
/// The VM's line table maps a code index to the line that starts there, so an
/// index inside a statement belongs to the last entry not after it.
pub fn line_for_index(table: &[(u64, u32)], index: u64) -> Option<u32> {
    table
        .iter()
        .filter(|(code_index, _)| *code_index <= index)
        .max_by_key(|(code_index, _)| *code_index)
        .map(|(_, line)| *line)
}

/// Project-relative path of a runtime class's source file.
///
/// `signature` is the JNI descriptor (`Lcom/example/Main$Inner;`) and
/// `source_file` the name the class reports (`Main.kt`). The package comes
/// from the signature; nested classes share their outer file. `None` when the
/// signature is not a class descriptor or the file name is empty.
pub fn source_path(class_signature: &str, source_file: &str) -> Option<String> {
    let inner = class_signature.strip_prefix('L')?.strip_suffix(';')?;
    if source_file.is_empty() {
        return None;
    }
    match inner.rsplit_once('/') {
        Some((package, _)) => Some(format!("{package}/{source_file}")),
        None => Some(source_file.to_string()),
    }
}

/// Frame one command packet. The length field counts the whole packet.
fn encode_command(id: u32, command_set: u8, command: u8, data: &[u8]) -> Result<Vec<u8>, String> {
    let total = HEADER_LEN
        .checked_add(data.len())
        .ok_or_else(|| "JDWP command too large".to_string())?;
    // The wire length is 32-bit; refuse payloads that would not fit.
    if total > u32::MAX as usize {
        return Err("JDWP command too large".to_string());
    }
    let length = total as u32;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(&id.to_be_bytes());
    out.push(0); // command flag
    out.push(command_set);
    out.push(command);
    out.extend_from_slice(data);
    Ok(out)
}

/// Decode every event in a composite event packet.
///
/// Layout: `suspendPolicy (1)`, `events (4)`, then per event
/// `eventKind (1)`, `requestID (4)` and the kind-specific body. Unknown event
/// kinds end the list because their body length is unknown, so no later event
/// could be located reliably. Truncated payloads yield the events decoded so
/// far instead of panicking.
pub fn decode_events(payload: &[u8], id_size: usize) -> Vec<DebugEvent> {
    let mut reader = Reader::new(payload);
    let Ok(_suspend_policy) = reader.u1() else {
        return Vec::new();
    };
    let Ok(count) = reader.u4() else {
        return Vec::new();
    };
    let mut events = Vec::new();
    // The count is peer-controlled; each iteration is bounds-checked, so a
    // lying count simply stops at the end of the payload.
    for _ in 0..count {
        let Ok(kind) = reader.u1() else {
            break;
        };
        if reader.u4().is_err() {
            // The request id is never needed to decode the body.
            break;
        }
        match decode_event_body(kind, &mut reader, id_size) {
            Some(event) => events.push(event),
            None => {
                events.push(DebugEvent::Unknown);
                break;
            }
        }
    }
    events
}

/// Decode the first event of a composite packet.
///
/// Returns [`DebugEvent::Unknown`] for an empty or malformed payload, which is
/// what the session wants: a damaged event is ignored, not fatal.
pub fn decode_event(payload: &[u8], id_size: usize) -> DebugEvent {
    decode_events(payload, id_size)
        .into_iter()
        .next()
        .unwrap_or(DebugEvent::Unknown)
}

/// Decode one event body. `None` means unknown kind or truncation.
fn decode_event_body(kind: u8, reader: &mut Reader, id_size: usize) -> Option<DebugEvent> {
    match kind {
        EVENT_BREAKPOINT => {
            let thread = reader.id(id_size).ok()?;
            let location = read_location(reader, id_size)?;
            Some(DebugEvent::BreakpointHit { thread, location })
        }
        EVENT_SINGLE_STEP => {
            let thread = reader.id(id_size).ok()?;
            // The location is read to keep the stream aligned for later
            // events; the step itself is identified by its thread.
            let _location = read_location(reader, id_size)?;
            Some(DebugEvent::StepCompleted { thread })
        }
        EVENT_CLASS_PREPARE => {
            let thread = reader.id(id_size).ok()?;
            let _type_tag = reader.u1().ok()?;
            let _type_id = reader.id(id_size).ok()?;
            let class = reader.string().ok()?;
            let _status = reader.u4().ok()?;
            Some(DebugEvent::ClassPrepare { thread, class })
        }
        EVENT_VM_START => {
            let _thread = reader.id(id_size).ok()?;
            Some(DebugEvent::VmStarted)
        }
        EVENT_VM_DEATH => Some(DebugEvent::VmDeath),
        _ => None,
    }
}

/// Read a JDWP `location`: `typeTag (1)`, `classID`, `methodID`, `index (8)`.
fn read_location(reader: &mut Reader, id_size: usize) -> Option<Location> {
    Some(Location {
        type_tag: reader.u1().ok()?,
        class_id: reader.id(id_size).ok()?,
        method_id: reader.id(id_size).ok()?,
        index: reader.u8().ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In-memory transport: queued incoming chunks plus everything sent.
    #[derive(Default)]
    struct FakeTransport {
        incoming: VecDeque<Vec<u8>>,
        sent: Vec<u8>,
    }

    impl FakeTransport {
        fn new(chunks: &[Vec<u8>]) -> Self {
            Self {
                incoming: chunks.iter().cloned().collect(),
                sent: Vec::new(),
            }
        }
    }

    impl Transport for FakeTransport {
        fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.sent.extend_from_slice(bytes);
            Ok(())
        }

        fn recv(&mut self) -> Result<Vec<u8>, String> {
            self.incoming
                .pop_front()
                .ok_or_else(|| "no more data".to_string())
        }
    }

    /// Build one packet. `tail` is command set + command, or the error code.
    fn packet(id: u32, flags: u8, tail: &[u8], data: &[u8]) -> Vec<u8> {
        let length = HEADER_LEN + data.len();
        let mut out = Vec::new();
        out.extend_from_slice(&(length as u32).to_be_bytes());
        out.extend_from_slice(&id.to_be_bytes());
        out.push(flags);
        out.extend_from_slice(tail);
        out.extend_from_slice(data);
        out
    }

    fn reply(id: u32, error: u16, data: &[u8]) -> Vec<u8> {
        packet(id, REPLY_FLAG, &error.to_be_bytes(), data)
    }

    fn event(id: u32, command_set: u8, command: u8, data: &[u8]) -> Vec<u8> {
        packet(id, 0, &[command_set, command], data)
    }

    #[test]
    fn handshake_echoes_the_greeting() {
        let mut client = DebuggerClient::new(FakeTransport::new(&[b"JDWP-Handshake".to_vec()]));
        assert!(client.handshake().is_ok());
        assert_eq!(client.transport.sent.as_slice(), HANDSHAKE);
    }

    #[test]
    fn handshake_rejects_a_bad_echo() {
        let mut client = DebuggerClient::new(FakeTransport::new(&[b"JDWP-HandshakX".to_vec()]));
        assert!(client.handshake().is_err());
    }

    #[test]
    fn execute_returns_the_reply_payload() {
        let mut client = DebuggerClient::new(FakeTransport::new(&[reply(1, 0, &[0xAB, 0xCD])]));
        let data = client.execute(1, 1, &[]).expect("reply");
        assert_eq!(data, vec![0xAB, 0xCD]);
        // The command on the wire carries id 1, command set 1, command 1.
        assert_eq!(
            client.transport.sent.as_slice(),
            &[0, 0, 0, 11, 0, 0, 0, 1, 0, 1, 1]
        );
    }

    #[test]
    fn execute_reports_vm_error_codes() {
        let mut client = DebuggerClient::new(FakeTransport::new(&[reply(1, 17, &[])]));
        let err = client.execute(1, 1, &[]).expect_err("error reply");
        assert!(err.contains("17"), "unexpected error: {err}");
    }

    #[test]
    fn event_received_while_waiting_is_returned_by_next_event() {
        let mut client = DebuggerClient::new(FakeTransport::new(&[
            event(0, 64, 100, &[1, 2, 3]),
            reply(1, 0, &[9]),
        ]));
        assert_eq!(client.execute(1, 1, &[]).expect("reply"), vec![9]);
        assert_eq!(client.next_event().expect("event"), vec![1, 2, 3]);
    }

    #[test]
    fn next_event_reads_from_the_transport_when_the_queue_is_empty() {
        let mut client = DebuggerClient::new(FakeTransport::new(&[event(0, 64, 100, &[7])]));
        assert_eq!(client.next_event().expect("event"), vec![7]);
    }

    #[test]
    fn packet_split_across_reads_is_reassembled() {
        let full = reply(1, 0, &[42]);
        let mut client = DebuggerClient::new(FakeTransport::new(&[
            full[..5].to_vec(),
            full[5..].to_vec(),
        ]));
        assert_eq!(client.execute(1, 1, &[]).expect("reply"), vec![42]);
    }

    #[test]
    fn truncated_packet_is_an_error() {
        // The header promises a longer packet, then the transport ends.
        let mut short = reply(1, 0, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        short.truncate(13);
        let mut client = DebuggerClient::new(FakeTransport::new(&[short]));
        assert!(client.execute(1, 1, &[]).is_err());
    }

    #[test]
    fn oversized_packet_is_rejected_before_reading_its_body() {
        let mut header = Vec::new();
        header.extend_from_slice(&((MAX_PACKET_LEN as u32) + 1).to_be_bytes());
        header.extend_from_slice(&0u32.to_be_bytes());
        header.push(REPLY_FLAG);
        header.extend_from_slice(&0u16.to_be_bytes());
        let mut client = DebuggerClient::new(FakeTransport::new(&[header]));
        assert!(client.execute(1, 1, &[]).is_err());
    }

    /// A composite event packet: suspend policy, count, then the events.
    fn composite(events: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![SUSPEND_ALL];
        out.extend_from_slice(&(events.len() as u32).to_be_bytes());
        for event in events {
            out.extend_from_slice(event);
        }
        out
    }

    /// One event entry: kind, request id, then the kind-specific body.
    fn event_entry(kind: u8, request_id: u32, body: &[u8]) -> Vec<u8> {
        let mut out = vec![kind];
        out.extend_from_slice(&request_id.to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    fn location_body(type_tag: u8, class_id: u32, method_id: u32, index: u64) -> Vec<u8> {
        let mut out = vec![type_tag];
        out.extend_from_slice(&class_id.to_be_bytes());
        out.extend_from_slice(&method_id.to_be_bytes());
        out.extend_from_slice(&index.to_be_bytes());
        out
    }

    #[test]
    fn breakpoint_request_is_encoded_and_returns_the_vm_request_id() {
        let mut client = DebuggerClient::new(FakeTransport::new(&[reply(1, 0, &[0, 0, 0, 7])]));
        let id = client
            .set_breakpoint_request(0x1122_3344, 0x5566_7788, 0x0102_0304_0506_0708, 4)
            .expect("request id");
        assert_eq!(id, 7);

        let sent = &client.transport.sent;
        assert_eq!(sent[9], 15); // EventRequest command set
        assert_eq!(sent[10], 1); // Set
        assert_eq!(
            &sent[11..],
            &[
                2, 2, // BREAKPOINT, SUSPEND_ALL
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
    fn class_prepare_request_encodes_the_class_filter() {
        let mut client = DebuggerClient::new(FakeTransport::new(&[reply(1, 0, &[0, 0, 0, 9])]));
        assert_eq!(
            client
                .set_class_prepare_request(Some("com.example.*"))
                .expect("request id"),
            9
        );

        let pattern = "com.example.*";
        let mut expected = vec![
            EVENT_CLASS_PREPARE,
            SUSPEND_ALL,
            0,
            0,
            0,
            1,
            MODIFIER_CLASS_MATCH,
        ];
        expected.extend_from_slice(&(pattern.len() as u32).to_be_bytes());
        expected.extend_from_slice(pattern.as_bytes());
        assert_eq!(&client.transport.sent[11..], expected.as_slice());
    }

    #[test]
    fn class_prepare_request_without_filter_has_no_modifiers() {
        let mut client = DebuggerClient::new(FakeTransport::new(&[reply(1, 0, &[0, 0, 0, 1])]));
        client.set_class_prepare_request(None).expect("request id");
        assert_eq!(
            &client.transport.sent[11..],
            &[EVENT_CLASS_PREPARE, SUSPEND_ALL, 0, 0, 0, 0]
        );
    }

    #[test]
    fn set_request_rejects_a_reply_without_a_request_id() {
        let mut client = DebuggerClient::new(FakeTransport::new(&[reply(1, 0, &[0, 0])]));
        assert!(client.set_breakpoint_request(1, 2, 3, 4).is_err());
    }

    #[test]
    fn clear_request_sends_kind_and_id() {
        let mut client = DebuggerClient::new(FakeTransport::new(&[reply(1, 0, &[])]));
        client
            .clear_event_request(EVENT_BREAKPOINT, 0x0102_0304)
            .expect("cleared");

        let sent = &client.transport.sent;
        assert_eq!(sent[9], 15);
        assert_eq!(sent[10], 2);
        assert_eq!(&sent[11..], &[EVENT_BREAKPOINT, 1, 2, 3, 4]);
    }

    #[test]
    fn evaluate_sends_the_expression_to_the_selected_frame() {
        let mut client =
            DebuggerClient::new(FakeTransport::new(&[reply(1, 0, &[b'I', 0, 0, 0, 42])]));
        let reply = client
            .evaluate(0x0102_0304, 0x1122_3344, "count + 1", 4)
            .expect("reply");
        assert_eq!(reply, vec![b'I', 0, 0, 0, 42]);

        let sent = &client.transport.sent;
        assert_eq!(sent[9], 16); // StackFrame command set
        assert_eq!(sent[10], 1); // Evaluate

        let expression = b"count + 1";
        let mut expected = Vec::new();
        expected.extend_from_slice(&0x0102_0304u32.to_be_bytes());
        expected.extend_from_slice(&0x1122_3344u32.to_be_bytes());
        expected.extend_from_slice(&(expression.len() as u32).to_be_bytes());
        expected.extend_from_slice(expression);
        assert_eq!(&sent[11..], expected.as_slice());
    }

    #[test]
    fn evaluate_payload_writes_ids_in_the_vm_width() {
        let payload = evaluate_payload(1, 2, "x", 8);
        assert_eq!(
            payload,
            vec![
                0, 0, 0, 0, 0, 0, 0, 1, // frame id
                0, 0, 0, 0, 0, 0, 0, 2, // thread id
                0, 0, 0, 1, b'x', // expression
            ]
        );
    }

    #[test]
    fn decodes_a_breakpoint_event() {
        let mut body = 0x1122_3344u32.to_be_bytes().to_vec();
        body.extend_from_slice(&location_body(1, 0x0102_0304, 0x0506_0708, 42));
        let payload = composite(&[event_entry(EVENT_BREAKPOINT, 1, &body)]);

        assert_eq!(
            decode_event(&payload, 4),
            DebugEvent::BreakpointHit {
                thread: 0x1122_3344,
                location: Location {
                    type_tag: 1,
                    class_id: 0x0102_0304,
                    method_id: 0x0506_0708,
                    index: 42,
                },
            }
        );
    }

    #[test]
    fn decodes_a_breakpoint_event_with_eight_byte_ids() {
        let mut body = 0x0102_0304_0506_0708u64.to_be_bytes().to_vec();
        body.push(1);
        body.extend_from_slice(&0x1112_1314_1516_1718u64.to_be_bytes());
        body.extend_from_slice(&0x2122_2324_2526_2728u64.to_be_bytes());
        body.extend_from_slice(&9u64.to_be_bytes());
        let payload = composite(&[event_entry(EVENT_BREAKPOINT, 1, &body)]);

        let DebugEvent::BreakpointHit { thread, location } = decode_event(&payload, 8) else {
            panic!("expected a breakpoint hit");
        };
        assert_eq!(thread, 0x0102_0304_0506_0708);
        assert_eq!(location.class_id, 0x1112_1314_1516_1718);
        assert_eq!(location.method_id, 0x2122_2324_2526_2728);
        assert_eq!(location.index, 9);
    }

    #[test]
    fn decodes_a_step_event() {
        let mut body = 5u32.to_be_bytes().to_vec();
        body.extend_from_slice(&location_body(1, 1, 2, 3));
        let payload = composite(&[event_entry(EVENT_SINGLE_STEP, 1, &body)]);
        assert_eq!(
            decode_event(&payload, 4),
            DebugEvent::StepCompleted { thread: 5 }
        );
    }

    #[test]
    fn decodes_vm_start_and_death() {
        let start = composite(&[event_entry(
            EVENT_VM_START,
            0,
            &0x0102_0304u32.to_be_bytes(),
        )]);
        assert_eq!(decode_event(&start, 4), DebugEvent::VmStarted);

        let death = composite(&[event_entry(EVENT_VM_DEATH, 0, &[])]);
        assert_eq!(decode_event(&death, 4), DebugEvent::VmDeath);
    }

    #[test]
    fn decodes_class_prepare_with_signature() {
        let signature = "Lcom/example/Main;";
        let mut body = 0x1122_3344u32.to_be_bytes().to_vec();
        body.push(1); // reference type tag
        body.extend_from_slice(&0x0102_0304u32.to_be_bytes());
        body.extend_from_slice(&(signature.len() as u32).to_be_bytes());
        body.extend_from_slice(signature.as_bytes());
        body.extend_from_slice(&7u32.to_be_bytes()); // status
        let payload = composite(&[event_entry(EVENT_CLASS_PREPARE, 0, &body)]);

        assert_eq!(
            decode_event(&payload, 4),
            DebugEvent::ClassPrepare {
                thread: 0x1122_3344,
                class: signature.to_string(),
            }
        );
    }

    #[test]
    fn decodes_multiple_events_in_one_packet() {
        let mut step_body = 5u32.to_be_bytes().to_vec();
        step_body.extend_from_slice(&location_body(1, 1, 2, 3));
        let payload = composite(&[
            event_entry(EVENT_SINGLE_STEP, 1, &step_body),
            event_entry(EVENT_VM_DEATH, 0, &[]),
        ]);
        assert_eq!(
            decode_events(&payload, 4),
            vec![DebugEvent::StepCompleted { thread: 5 }, DebugEvent::VmDeath]
        );
    }

    #[test]
    fn unknown_event_kind_stops_the_list() {
        let payload = composite(&[
            event_entry(EVENT_VM_DEATH, 0, &[]),
            event_entry(77, 0, &[1, 2, 3]),
            event_entry(EVENT_VM_DEATH, 0, &[]),
        ]);
        assert_eq!(
            decode_events(&payload, 4),
            vec![DebugEvent::VmDeath, DebugEvent::Unknown]
        );
    }

    #[test]
    fn truncated_events_decode_to_unknown_without_panicking() {
        assert_eq!(decode_event(&[], 4), DebugEvent::Unknown);
        assert_eq!(decode_event(&[2], 4), DebugEvent::Unknown);
        // Suspend policy and count, but no event kind.
        assert_eq!(decode_event(&[2, 0, 0, 0, 1], 4), DebugEvent::Unknown);
        // A breakpoint body cut after its thread id.
        let payload = composite(&[event_entry(EVENT_BREAKPOINT, 1, &[0, 0, 0, 1])]);
        assert_eq!(decode_event(&payload, 4), DebugEvent::Unknown);
        // An unsupported id size is a parse failure, not a panic.
        let payload = composite(&[event_entry(EVENT_VM_START, 0, &[0, 0, 0, 1])]);
        assert_eq!(decode_event(&payload, 2), DebugEvent::Unknown);
    }

    #[test]
    fn next_debug_event_reads_through_the_client() {
        let payload = composite(&[event_entry(EVENT_VM_DEATH, 0, &[])]);
        let mut client = DebuggerClient::new(FakeTransport::new(&[event(0, 64, 100, &payload)]));
        assert_eq!(
            client.next_debug_event(4).expect("event"),
            DebugEvent::VmDeath
        );
    }

    #[test]
    fn classes_by_signature_reads_runtime_ids() {
        let mut data = Writer::new();
        data.u4(2).u1(1).id(0x11, 4).u4(7).u1(1).id(0x22, 4).u4(7);
        let mut client =
            DebuggerClient::new(FakeTransport::new(&[reply(1, 0, &data.into_bytes())]));
        assert_eq!(
            client
                .classes_by_signature("Lcom/example/Main;", 4)
                .unwrap(),
            vec![0x11, 0x22]
        );
        let sent = &client.transport.sent;
        assert_eq!((sent[9], sent[10]), (1, 2));
    }

    #[test]
    fn methods_parse_id_name_and_signature() {
        let mut data = Writer::new();
        data.u4(1)
            .id(0x0102_0304, 4)
            .string("onCreate")
            .string("(Landroid/os/Bundle;)V")
            .u4(0x1);
        let mut client =
            DebuggerClient::new(FakeTransport::new(&[reply(1, 0, &data.into_bytes())]));
        assert_eq!(
            client.methods(0xAA, 4).unwrap(),
            vec![MethodInfo {
                id: 0x0102_0304,
                name: "onCreate".to_string(),
                signature: "(Landroid/os/Bundle;)V".to_string(),
            }]
        );
    }

    #[test]
    fn line_table_maps_runtime_locations_to_source_lines() {
        let mut data = Writer::new();
        data.u8(0)
            .u8(40)
            .u4(3)
            .u8(0)
            .u4(10)
            .u8(12)
            .u4(11)
            .u8(30)
            .u4(12);
        let mut client =
            DebuggerClient::new(FakeTransport::new(&[reply(1, 0, &data.into_bytes())]));
        let table = client.line_table(0xAA, 0xBB, 4).unwrap();
        assert_eq!(table, vec![(0, 10), (12, 11), (30, 12)]);
        assert_eq!(line_for_index(&table, 0), Some(10));
        assert_eq!(line_for_index(&table, 20), Some(11));
        assert_eq!(line_for_index(&table, 99), Some(12));
        assert_eq!(line_for_index(&[], 0), None);
    }

    #[test]
    fn source_file_is_a_jdwp_string() {
        let mut data = Writer::new();
        data.string("Main.kt");
        let mut client =
            DebuggerClient::new(FakeTransport::new(&[reply(1, 0, &data.into_bytes())]));
        assert_eq!(client.source_file(0xAA, 4).unwrap(), "Main.kt");
    }

    #[test]
    fn source_path_joins_the_package_and_file() {
        assert_eq!(
            source_path("Lcom/example/Main;", "Main.kt"),
            Some("com/example/Main.kt".to_string())
        );
        assert_eq!(
            source_path("Lcom/example/Main$Inner;", "Main.kt"),
            Some("com/example/Main.kt".to_string())
        );
        assert_eq!(source_path("LTop;", "Top.kt"), Some("Top.kt".to_string()));
        assert_eq!(source_path("not-a-signature", "X.kt"), None);
        assert_eq!(source_path("Lcom/example/Main;", ""), None);
    }

    #[test]
    fn truncated_reference_replies_are_errors() {
        let mut client = DebuggerClient::new(FakeTransport::new(&[reply(1, 0, &[0, 0])]));
        assert!(client.methods(0xAA, 4).is_err());
    }
}
