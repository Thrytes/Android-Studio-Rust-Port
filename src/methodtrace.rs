//! Parser for ART method-trace files, the output of
//! `Debug.startMethodTracing()`, feeding the CPU profiler's capture details
//! and flame view. Std-only: no external crates.
//!
//! # Format
//!
//! A trace is a text header followed by a binary section. The layout follows
//! AOSP `art/runtime/trace.cc` (the non-streaming output that still uses the
//! `*version` text header):
//!
//! ```text
//! *version
//! 3
//! data-file-overflow=false
//! clock=wall
//! elapsed-time-usec=1234
//! *threads
//! 1    main
//! *methods
//! 0x4    com.example.Main    run    ()V    Main.java
//! *end
//! <32-byte binary header><records...>
//! ```
//!
//! Older writers used a `*clock` / `wall` section instead of `clock=wall`;
//! both are accepted.
//!
//! The 32-byte binary header is: the magic `SLOW` (`0x574f4c53`, little
//! endian), the trace version (`u16`), the header length (`u16`), the start
//! time (`u64`, microseconds) and, for version 3, the record size (`u16` at
//! offset 16). Each record is:
//!
//! - thread id: `u16` (`u8` in version 1)
//! - method/action: `u32`, action in the low two bits and method id in the
//!   rest, matched verbatim against the `*methods` ids
//! - thread-CPU clock: `u32` for `thread-cpu` and `dual` traces
//! - wall clock: `u32` for `wall` and `dual` traces
//!
//! Clocks are microseconds; the wall clock is an offset from the trace start.
//! Record sizes are 9 (version 1), 10 (version 2) and 14 or more (version 3,
//! dual clock). Actions are 0 = enter, 1 = exit, 2 = unwind; other values are
//! skipped.
//!
//! When the 32-byte header is absent (older or hand-assembled files) the
//! parser falls back to fixed records of `u16 thread, u32 method/action,
//! u32 clock` (10 bytes; 9 bytes with a `u8` thread for version 1), which is
//! the same record layout minus the header.
//!
//! [`TraceEvent::time_us`] is an addition to the minimal event shape: the
//! call tree's `self_us` and `total_us` cannot be computed without per-event
//! clocks.
//!
//! Parsing never panics: every read is bounds-checked, a truncated binary
//! section stops at the last complete record, and only a malformed text
//! header (or an unsupported streaming trace) returns `Err`.

/// One entry of the trace's `*methods` table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MethodInfo {
    /// Method id as written in the header and used by the binary records.
    pub id: u32,
    /// Declaring class, e.g. `com.example.Main`.
    pub class: String,
    /// Method name, e.g. `run`.
    pub method: String,
    /// DEX signature, e.g. `(Ljava/lang/String;)V`, when the trace has one.
    pub signature: String,
}

/// What a trace record did to a method on a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The method was entered.
    Enter,
    /// The method returned.
    Exit,
    /// The method was unwound by an exception.
    Unwind,
}

/// One decoded record from the binary section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraceEvent {
    /// Thread the record belongs to (ART's thread encoding).
    pub thread: u16,
    /// Method id from the `*methods` table.
    pub method: u32,
    /// Enter, exit or unwind.
    pub action: Action,
    /// Clock of the event in microseconds, relative to the trace start. Zero
    /// when the trace carries no clock.
    pub time_us: u64,
}

/// One frame of a reconstructed call tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallNode {
    /// Method id of the frame.
    pub method: u32,
    /// Nested calls, in the order they finished.
    pub children: Vec<CallNode>,
    /// Time spent in the method itself, excluding children.
    pub self_us: u64,
    /// Time spent in the method including children.
    pub total_us: u64,
}

/// A parsed method trace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MethodTrace {
    /// Trace version from the header (1, 2 or 3 for the text format).
    pub version: u32,
    /// Clock source: `wall`, `dual`, `thread-cpu`, or `none` when absent.
    pub clock: String,
    /// Method table from the header.
    pub methods: Vec<MethodInfo>,
    /// Decoded binary records, in file order.
    pub events: Vec<TraceEvent>,
    /// Total trace length in microseconds.
    pub duration_us: u64,
}

/// Magic at the start of the binary section (`0x574f4c53`, "SLOW").
const TRACE_MAGIC: &[u8; 4] = b"SLOW";
/// Length of the binary header that precedes the records.
const DATA_HEADER_LEN: usize = 32;
/// Bits of a method/action word that carry the action.
const ACTION_MASK: u32 = 0x3;

/// Parse an ART method trace.
///
/// Returns `Err` for empty input, a header without `*end`, a truncated binary
/// header, or an unsupported binary-only (streaming) trace. A truncated record
/// at the end of the binary section is dropped instead of failing the parse.
pub fn parse(bytes: &[u8]) -> Result<MethodTrace, String> {
    if bytes.is_empty() {
        return Err("empty method trace".to_string());
    }
    if bytes.starts_with(TRACE_MAGIC) {
        return Err("binary-only ART trace is not supported; expected a text header".to_string());
    }

    let mut version = 0u32;
    let mut clock = String::from("none");
    let mut methods: Vec<MethodInfo> = Vec::new();
    let mut duration_us = 0u64;
    let mut section = Section::None;
    let mut cursor = 0usize;
    let mut binary_start = None;

    while cursor < bytes.len() {
        let line_start = cursor;
        let (line, next) = next_line(bytes, cursor);
        cursor = next;

        // `*end` normally ends the line. Consume at most one line
        // terminator so the binary section starts at its first data byte
        // even when there is no trailing newline - but never a binary byte:
        // a thread id of 10 starts with 0x0A, which is also '\n'.
        if line.starts_with(b"*end") {
            let mut pos = line_start + 4;
            if pos < bytes.len() && bytes[pos] == b'\r' {
                pos += 1;
            }
            if pos < bytes.len() && bytes[pos] == b'\n' {
                pos += 1;
            }
            binary_start = Some(pos);
            break;
        }

        let text = String::from_utf8_lossy(line);
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        if let Some(rest) = text.strip_prefix('*') {
            section = match rest.trim() {
                "version" => Section::Version,
                "clock" => Section::Clock,
                "threads" => Section::Threads,
                "methods" => Section::Methods,
                _ => Section::Other,
            };
            continue;
        }
        if section == Section::Methods {
            if let Some(info) = parse_method_line(text) {
                methods.push(info);
            }
            continue;
        }
        if let Some((key, value)) = text.split_once('=') {
            match key.trim() {
                "clock" => clock = value.trim().to_string(),
                "elapsed-time-usec" => {
                    if let Ok(us) = value.trim().parse::<u64>() {
                        duration_us = us;
                    }
                }
                _ => {}
            }
        } else if section == Section::Version {
            if let Some(value) = text.split_whitespace().next().and_then(parse_u32) {
                version = value;
            }
        } else if section == Section::Clock {
            clock = text.to_string();
        }
        // Thread rows (id plus optional name) carry nothing the API exposes.
    }

    let Some(mut pos) = binary_start else {
        return Err("method trace header is missing its *end marker".to_string());
    };

    let clock_kind = ClockKind::from_header(&clock);
    let mut events = Vec::new();
    let mut max_time = 0u64;

    if bytes[pos..].starts_with(TRACE_MAGIC) {
        if bytes.len() - pos < DATA_HEADER_LEN {
            return Err("truncated ART trace data header".to_string());
        }
        let data_version = u32::from(read_u16(bytes, pos + 4).unwrap_or(0));
        if version == 0 {
            version = data_version;
        }
        // The start time at offset 8 is the absolute clock base; records are
        // already relative to it, so it is not needed here.
        let record_size = match data_version {
            1 => 9,
            2 => 10,
            3 => {
                let size = usize::from(read_u16(bytes, pos + 16).unwrap_or(0));
                if size == 0 {
                    14
                } else if size < 14 {
                    return Err(format!("ART trace record size {size} is too small"));
                } else {
                    size
                }
            }
            other => return Err(format!("unsupported ART trace version {other}")),
        };
        pos += DATA_HEADER_LEN;
        while bytes.len() - pos >= record_size {
            let record = &bytes[pos..pos + record_size];
            if let Some(event) = decode_record(record, data_version, clock_kind) {
                max_time = max_time.max(event.time_us);
                events.push(event);
            }
            pos += record_size;
        }
    } else {
        let record_size = match (version, clock_kind) {
            (1, _) => 9,
            (_, ClockKind::Dual) => 14,
            _ => 10,
        };
        while bytes.len() - pos >= record_size {
            let record = &bytes[pos..pos + record_size];
            if let Some(event) = decode_record(record, version, clock_kind) {
                max_time = max_time.max(event.time_us);
                events.push(event);
            }
            pos += record_size;
        }
    }

    Ok(MethodTrace {
        version,
        clock,
        methods,
        events,
        duration_us: duration_us.max(max_time),
    })
}

/// Rebuild the per-thread call trees from enter/exit/unwind events.
///
/// A frame's `total_us` is the time between its enter and its matching exit
/// (or unwind, or the thread's last event when it never closes); `self_us` is
/// that total minus the time of its children. An exit for a method that is
/// not on top closes every frame above the match as well, and an exit with no
/// matching enter is ignored.
pub fn call_tree(trace: &MethodTrace) -> Vec<CallNode> {
    let mut roots = Vec::new();
    // Threads in order of first appearance: open frames plus the time of the
    // thread's last event, used to close frames still open at the end.
    let mut threads: Vec<(u16, Vec<Frame>, u64)> = Vec::new();

    for event in &trace.events {
        let index = match threads.iter().position(|(id, _, _)| *id == event.thread) {
            Some(index) => index,
            None => {
                threads.push((event.thread, Vec::new(), 0));
                threads.len() - 1
            }
        };
        let (_, stack, last_us) = &mut threads[index];
        *last_us = event.time_us;

        match event.action {
            Action::Enter => stack.push(Frame {
                method: event.method,
                start_us: event.time_us,
                children: Vec::new(),
                children_us: 0,
            }),
            Action::Exit | Action::Unwind => {
                let Some(depth) = stack.iter().rposition(|frame| frame.method == event.method)
                else {
                    continue;
                };
                while stack.len() > depth {
                    if let Some(frame) = stack.pop() {
                        attach(finish_frame(frame, event.time_us), stack, &mut roots);
                    }
                }
            }
        }
    }

    for (_, mut stack, last_us) in threads {
        while let Some(frame) = stack.pop() {
            attach(finish_frame(frame, last_us), &mut stack, &mut roots);
        }
    }

    roots
}

/// Aggregate `total_us` per method over the call trees, highest first.
///
/// Names are `class.method` from the method table, `0x%08x` for ids the table
/// does not know. Ties are ordered by name so the output is deterministic.
pub fn hottest(trace: &MethodTrace, limit: usize) -> Vec<(String, u64)> {
    let mut totals: Vec<(u32, u64)> = Vec::new();
    for root in call_tree(trace) {
        accumulate(&root, &mut totals);
    }
    let mut rows: Vec<(String, u64)> = totals
        .into_iter()
        .map(|(id, us)| (method_name(trace, id), us))
        .collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    rows.truncate(limit);
    rows
}

/// An open frame while a thread's events are replayed.
struct Frame {
    method: u32,
    start_us: u64,
    children: Vec<CallNode>,
    children_us: u64,
}

/// Turn a closed frame into a node with its self and total time.
fn finish_frame(frame: Frame, end_us: u64) -> CallNode {
    let total_us = end_us.saturating_sub(frame.start_us);
    let self_us = total_us.saturating_sub(frame.children_us);
    CallNode {
        method: frame.method,
        children: frame.children,
        self_us,
        total_us,
    }
}

/// Attach a closed frame to its parent, or to the roots when there is none.
fn attach(node: CallNode, stack: &mut [Frame], roots: &mut Vec<CallNode>) {
    match stack.last_mut() {
        Some(parent) => {
            parent.children_us = parent.children_us.saturating_add(node.total_us);
            parent.children.push(node);
        }
        None => roots.push(node),
    }
}

/// Sum a tree's inclusive time into `totals`, keyed by method id.
fn accumulate(node: &CallNode, totals: &mut Vec<(u32, u64)>) {
    match totals.iter_mut().find(|(id, _)| *id == node.method) {
        Some((_, us)) => *us = us.saturating_add(node.total_us),
        None => totals.push((node.method, node.total_us)),
    }
    for child in &node.children {
        accumulate(child, totals);
    }
}

/// Display name for a method id, falling back to the raw id.
fn method_name(trace: &MethodTrace, id: u32) -> String {
    match trace.methods.iter().find(|info| info.id == id) {
        Some(info) if !info.class.is_empty() && !info.method.is_empty() => {
            format!("{}.{}", info.class, info.method)
        }
        Some(info) if !info.method.is_empty() => info.method.clone(),
        Some(info) if !info.class.is_empty() => info.class.clone(),
        _ => format!("0x{id:08x}"),
    }
}

/// Decode one fixed-size record, or return `None` for unknown actions.
fn decode_record(record: &[u8], version: u32, clock: ClockKind) -> Option<TraceEvent> {
    let tid_size = if version == 1 { 1 } else { 2 };
    if record.len() < tid_size + 4 {
        return None;
    }
    let thread = if tid_size == 1 {
        u16::from(record[0])
    } else {
        read_u16(record, 0)?
    };
    let word = read_u32(record, tid_size)?;
    let action = match word & ACTION_MASK {
        0 => Action::Enter,
        1 => Action::Exit,
        2 => Action::Unwind,
        _ => return None,
    };
    let method = word & !ACTION_MASK;

    let (has_thread_cpu, has_wall) = clock.fields();
    let mut offset = tid_size + 4;
    let mut thread_cpu = None;
    if has_thread_cpu {
        thread_cpu = read_u32(record, offset);
        offset += 4;
    }
    let mut wall = None;
    if has_wall {
        wall = read_u32(record, offset);
    }
    Some(TraceEvent {
        thread,
        method,
        action,
        time_us: u64::from(wall.or(thread_cpu).unwrap_or(0)),
    })
}

/// Which header section the text lines belong to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    Version,
    Clock,
    Threads,
    Methods,
    Other,
}

/// Clock source named by the header.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ClockKind {
    /// No clock line: records still carry ART's single time word.
    None,
    Wall,
    ThreadCpu,
    Dual,
}

impl ClockKind {
    fn from_header(clock: &str) -> Self {
        match clock.trim().to_ascii_lowercase().as_str() {
            "wall" => ClockKind::Wall,
            "thread-cpu" | "thread_cpu" | "cpu" => ClockKind::ThreadCpu,
            "dual" => ClockKind::Dual,
            _ => ClockKind::None,
        }
    }

    /// Which clock fields a record carries: `(thread-cpu, wall)`.
    fn fields(self) -> (bool, bool) {
        match self {
            // A missing clock line still leaves ART's single time word in the
            // record; read it as wall time rather than dropping it.
            ClockKind::None | ClockKind::Wall => (false, true),
            ClockKind::ThreadCpu => (true, false),
            ClockKind::Dual => (true, true),
        }
    }
}

/// Parse one `*methods` line: id, class, method and optional signature.
///
/// ART separates fields with tabs; a whitespace fallback keeps traces that
/// were rewritten by other tools readable. Trailing source-file and line
/// fields are ignored.
fn parse_method_line(line: &str) -> Option<MethodInfo> {
    let tokens: Vec<&str> = if line.contains('\t') {
        line.split('\t').collect()
    } else {
        line.split_whitespace().collect()
    };
    let tokens: Vec<&str> = tokens
        .into_iter()
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .collect();
    if tokens.len() < 2 {
        return None;
    }
    let id = parse_u32(tokens[0])?;
    let class = tokens[1].to_string();
    let (method, signature) = if tokens.len() >= 4 && tokens[3].starts_with('(') {
        (tokens[2].to_string(), tokens[3].to_string())
    } else if tokens.len() >= 3 {
        (tokens[2].to_string(), String::new())
    } else {
        (String::new(), String::new())
    };
    Some(MethodInfo {
        id,
        class,
        method,
        signature,
    })
}

/// Parse a decimal number, a `0x` hex id, or a bare hex token.
fn parse_u32(token: &str) -> Option<u32> {
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    if let Some(hex) = token
        .strip_prefix("0x")
        .or_else(|| token.strip_prefix("0X"))
    {
        return u32::from_str_radix(hex, 16).ok();
    }
    token
        .parse::<u32>()
        .ok()
        .or_else(|| u32::from_str_radix(token, 16).ok())
}

/// Split off the next line, returning it without the newline and the offset
/// of the following line.
fn next_line(bytes: &[u8], start: usize) -> (&[u8], usize) {
    let rest = &bytes[start.min(bytes.len())..];
    match rest.iter().position(|&byte| byte == b'\n') {
        Some(index) => (&rest[..index], start + index + 1),
        None => (rest, bytes.len()),
    }
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let end = offset.checked_add(2)?;
    let slice = bytes.get(offset..end)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let slice = bytes.get(offset..end)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN_RUN: u32 = 0x10;
    const HELPER_WORK: u32 = 0x14;
    const OTHER_TASK: u32 = 0x18;

    fn method_table() -> String {
        let mut table = String::new();
        table.push_str("0x00000010\tcom.example.Main\trun\t()V\n");
        table.push_str("0x00000014\tcom.example.Helper\twork\t(I)I\n");
        table.push_str("0x00000018\tcom.example.Other\ttask\t()V\tOther.java\n");
        table
    }

    fn header(version: u32, clock: &str, methods: &str) -> Vec<u8> {
        format!(
            "*version\n{version}\nclock={clock}\nelapsed-time-usec=5000\n\
             *threads\n1\tmain\n2\tworker\n*methods\n{methods}*end\n"
        )
        .into_bytes()
    }

    fn data_header(version: u16, record_size: u16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"SLOW");
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&1_000u64.to_le_bytes());
        out.extend_from_slice(&record_size.to_le_bytes());
        out.resize(DATA_HEADER_LEN, 0);
        out
    }

    fn raw_record(thread: u16, word: u32, time_us: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&thread.to_le_bytes());
        out.extend_from_slice(&word.to_le_bytes());
        out.extend_from_slice(&time_us.to_le_bytes());
        out
    }

    fn event_record(thread: u16, method: u32, action: u8, time_us: u32) -> Vec<u8> {
        raw_record(thread, (method & !3) | u32::from(action), time_us)
    }

    fn dual_record(thread: u16, method: u32, action: u8, thread_cpu: u32, wall: u32) -> Vec<u8> {
        let mut out = raw_record(thread, (method & !3) | u32::from(action), thread_cpu);
        out.extend_from_slice(&wall.to_le_bytes());
        out
    }

    fn v1_record(thread: u8, method: u32, action: u8, time_us: u32) -> Vec<u8> {
        let mut out = vec![thread];
        out.extend_from_slice(&((method & !3) | u32::from(action)).to_le_bytes());
        out.extend_from_slice(&time_us.to_le_bytes());
        out
    }

    /// Text header, binary header and records, as ART writes them.
    fn trace(version: u16, clock: &str, records: &[Vec<u8>]) -> Vec<u8> {
        let mut out = header(u32::from(version), clock, &method_table());
        let record_size = match version {
            1 => 9,
            2 => 10,
            _ => 14,
        };
        out.extend_from_slice(&data_header(version, record_size));
        for record in records {
            out.extend_from_slice(record);
        }
        out
    }

    /// A balanced `run` -> `work` call.
    fn nested_records() -> Vec<Vec<u8>> {
        vec![
            event_record(1, MAIN_RUN, 0, 100),
            event_record(1, HELPER_WORK, 0, 110),
            event_record(1, HELPER_WORK, 1, 160),
            event_record(1, MAIN_RUN, 1, 200),
        ]
    }

    #[test]
    fn parses_header_and_events() {
        let parsed = parse(&trace(2, "wall", &nested_records())).expect("trace should parse");
        assert_eq!(parsed.version, 2);
        assert_eq!(parsed.clock, "wall");
        assert_eq!(parsed.methods.len(), 3);
        assert_eq!(parsed.methods[0].id, MAIN_RUN);
        assert_eq!(parsed.methods[1].class, "com.example.Helper");
        assert_eq!(parsed.methods[1].method, "work");
        assert_eq!(parsed.methods[1].signature, "(I)I");
        assert_eq!(parsed.methods[2].signature, "()V");
        assert_eq!(parsed.events.len(), 4);
        assert_eq!(
            parsed.events[0],
            TraceEvent {
                thread: 1,
                method: MAIN_RUN,
                action: Action::Enter,
                time_us: 100,
            }
        );
        assert_eq!(parsed.events[2].action, Action::Exit);
        assert_eq!(parsed.events[3].time_us, 200);
        assert_eq!(parsed.duration_us, 5000);
    }

    #[test]
    fn duration_falls_back_to_last_event() {
        let text = "*version\n2\nclock=wall\n*methods\n0x10\tA\tm\t()V\n*end\n";
        let mut bytes = text.as_bytes().to_vec();
        bytes.extend_from_slice(&data_header(2, 10));
        bytes.extend_from_slice(&event_record(1, MAIN_RUN, 0, 250));
        let parsed = parse(&bytes).expect("trace should parse");
        assert_eq!(parsed.duration_us, 250);
    }

    #[test]
    fn parses_old_style_clock_section() {
        let text = "*version\n2\n*clock\nwall\n*threads\n1\n*methods\n0x10\tA\tm\t()V\n*end\n";
        let mut bytes = text.as_bytes().to_vec();
        bytes.extend_from_slice(&data_header(2, 10));
        bytes.extend_from_slice(&event_record(1, MAIN_RUN, 0, 10));
        let parsed = parse(&bytes).expect("trace should parse");
        assert_eq!(parsed.clock, "wall");
        assert_eq!(parsed.events.len(), 1);
    }

    #[test]
    fn parses_without_data_header() {
        let mut bytes = header(2, "wall", &method_table());
        bytes.extend_from_slice(&event_record(1, MAIN_RUN, 0, 100));
        bytes.extend_from_slice(&event_record(1, MAIN_RUN, 1, 150));
        let parsed = parse(&bytes).expect("trace should parse");
        assert_eq!(parsed.events.len(), 2);
        assert_eq!(parsed.events[1].time_us, 150);
    }

    #[test]
    fn parses_version_one_records() {
        let mut bytes = header(1, "wall", &method_table());
        bytes.extend_from_slice(&data_header(1, 9));
        bytes.extend_from_slice(&v1_record(1, MAIN_RUN, 0, 100));
        bytes.extend_from_slice(&v1_record(1, MAIN_RUN, 1, 180));
        let parsed = parse(&bytes).expect("trace should parse");
        assert_eq!(parsed.version, 1);
        assert_eq!(parsed.events.len(), 2);
        assert_eq!(parsed.events[0].thread, 1);
        assert_eq!(parsed.events[0].time_us, 100);
    }

    #[test]
    fn parses_dual_clock_wall_time() {
        let records = [
            dual_record(1, MAIN_RUN, 0, 111, 222),
            dual_record(1, MAIN_RUN, 1, 333, 444),
        ];
        let parsed = parse(&trace(3, "dual", &records)).expect("trace should parse");
        assert_eq!(parsed.clock, "dual");
        assert_eq!(parsed.events[0].time_us, 222);
        assert_eq!(parsed.events[1].time_us, 444);
    }

    #[test]
    fn masks_action_bits_from_method_id() {
        let mut bytes = header(2, "wall", &method_table());
        bytes.extend_from_slice(&data_header(2, 10));
        bytes.extend_from_slice(&raw_record(1, 0x11, 50));
        let parsed = parse(&bytes).expect("trace should parse");
        assert_eq!(parsed.events[0].method, MAIN_RUN);
        assert_eq!(parsed.events[0].action, Action::Exit);
    }

    #[test]
    fn ignores_unknown_action() {
        let mut bytes = header(2, "wall", &method_table());
        bytes.extend_from_slice(&data_header(2, 10));
        bytes.extend_from_slice(&raw_record(1, MAIN_RUN | 3, 50));
        let parsed = parse(&bytes).expect("trace should parse");
        assert!(parsed.events.is_empty());
    }

    #[test]
    fn method_lines_without_tabs_and_signature() {
        let text = "*version\n2\nclock=wall\n*methods\n\
                    0x20 com.example.Legacy old\n\
                    0x24\tWith.Sig\tm\t()V\tSource.java\t12\n*end\n";
        let parsed = parse(text.as_bytes()).expect("header-only trace should parse");
        assert_eq!(parsed.methods.len(), 2);
        assert_eq!(parsed.methods[0].class, "com.example.Legacy");
        assert_eq!(parsed.methods[0].method, "old");
        assert_eq!(parsed.methods[0].signature, "");
        assert_eq!(parsed.methods[1].signature, "()V");
        assert!(parsed.events.is_empty());
    }

    #[test]
    fn crlf_header_is_accepted() {
        let text = "*version\r\n2\r\nclock=wall\r\n*methods\r\n0x10\tA\tm\t()V\r\n*end\r\n";
        let mut bytes = text.as_bytes().to_vec();
        bytes.extend_from_slice(&data_header(2, 10));
        bytes.extend_from_slice(&event_record(1, MAIN_RUN, 0, 10));
        let parsed = parse(&bytes).expect("trace should parse");
        assert_eq!(parsed.clock, "wall");
        assert_eq!(parsed.events.len(), 1);
    }

    #[test]
    fn call_tree_builds_nested_frames() {
        let parsed = parse(&trace(2, "wall", &nested_records())).expect("trace should parse");
        let roots = call_tree(&parsed);
        assert_eq!(roots.len(), 1);
        let root = &roots[0];
        assert_eq!(root.method, MAIN_RUN);
        assert_eq!(root.total_us, 100);
        assert_eq!(root.self_us, 50);
        assert_eq!(root.children.len(), 1);
        assert_eq!(root.children[0].method, HELPER_WORK);
        assert_eq!(root.children[0].total_us, 50);
        assert_eq!(root.children[0].self_us, 50);
    }

    #[test]
    fn call_tree_handles_unwind() {
        let records = [
            event_record(1, MAIN_RUN, 0, 0),
            event_record(1, HELPER_WORK, 0, 10),
            event_record(1, HELPER_WORK, 2, 30),
            event_record(1, MAIN_RUN, 1, 50),
        ];
        let parsed = parse(&trace(2, "wall", &records)).expect("trace should parse");
        let roots = call_tree(&parsed);
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].total_us, 50);
        assert_eq!(roots[0].self_us, 30);
        assert_eq!(roots[0].children[0].total_us, 20);
        assert_eq!(roots[0].children[0].self_us, 20);
    }

    #[test]
    fn call_tree_closes_mismatched_exit() {
        let records = [
            event_record(1, MAIN_RUN, 0, 0),
            event_record(1, HELPER_WORK, 0, 10),
            // `work` never exits; the exit of `run` closes both.
            event_record(1, MAIN_RUN, 1, 40),
        ];
        let parsed = parse(&trace(2, "wall", &records)).expect("trace should parse");
        let roots = call_tree(&parsed);
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].method, MAIN_RUN);
        assert_eq!(roots[0].total_us, 40);
        assert_eq!(roots[0].children.len(), 1);
        assert_eq!(roots[0].children[0].method, HELPER_WORK);
        assert_eq!(roots[0].children[0].total_us, 30);
    }

    #[test]
    fn call_tree_keeps_threads_separate() {
        let records = [
            event_record(1, MAIN_RUN, 0, 0),
            event_record(2, OTHER_TASK, 0, 5),
            event_record(1, MAIN_RUN, 1, 20),
            event_record(2, OTHER_TASK, 1, 35),
        ];
        let parsed = parse(&trace(2, "wall", &records)).expect("trace should parse");
        let roots = call_tree(&parsed);
        assert_eq!(roots.len(), 2);
        assert_eq!(roots[0].method, MAIN_RUN);
        assert_eq!(roots[0].total_us, 20);
        assert_eq!(roots[1].method, OTHER_TASK);
        assert_eq!(roots[1].total_us, 30);
    }

    #[test]
    fn call_tree_closes_frames_left_open() {
        let records = [
            event_record(1, MAIN_RUN, 0, 10),
            event_record(1, HELPER_WORK, 0, 25),
        ];
        let parsed = parse(&trace(2, "wall", &records)).expect("trace should parse");
        let roots = call_tree(&parsed);
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].method, MAIN_RUN);
        assert_eq!(roots[0].total_us, 15);
        assert_eq!(roots[0].children[0].method, HELPER_WORK);
        assert_eq!(roots[0].children[0].total_us, 0);
    }

    #[test]
    fn call_tree_ignores_exit_without_enter() {
        let records = [
            event_record(1, HELPER_WORK, 1, 10),
            event_record(1, MAIN_RUN, 0, 20),
            event_record(1, MAIN_RUN, 1, 40),
        ];
        let parsed = parse(&trace(2, "wall", &records)).expect("trace should parse");
        let roots = call_tree(&parsed);
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].method, MAIN_RUN);
        assert_eq!(roots[0].total_us, 20);
    }

    #[test]
    fn hottest_aggregates_and_sorts() {
        let mut records = nested_records();
        records.push(event_record(1, HELPER_WORK, 0, 300));
        records.push(event_record(1, HELPER_WORK, 1, 350));
        let parsed = parse(&trace(2, "wall", &records)).expect("trace should parse");
        let rows = hottest(&parsed, 10);
        // Equal totals are ordered by name, so the output is deterministic.
        assert_eq!(
            rows,
            vec![
                ("com.example.Helper.work".to_string(), 100),
                ("com.example.Main.run".to_string(), 100),
            ]
        );
    }

    #[test]
    fn hottest_respects_limit() {
        let parsed = parse(&trace(2, "wall", &nested_records())).expect("trace should parse");
        assert_eq!(hottest(&parsed, 1).len(), 1);
        assert_eq!(hottest(&parsed, 1)[0].0, "com.example.Main.run");
        assert!(hottest(&parsed, 0).is_empty());
    }

    #[test]
    fn hottest_names_unknown_method_by_id() {
        let records = [event_record(1, 0x2c, 0, 0), event_record(1, 0x2c, 1, 10)];
        let parsed = parse(&trace(2, "wall", &records)).expect("trace should parse");
        assert_eq!(hottest(&parsed, 10), vec![("0x0000002c".to_string(), 10)]);
    }

    #[test]
    fn malformed_header_is_error() {
        let bytes = b"*version\n3\n*methods\n0x1\tFoo\tbar\t()V\n";
        assert!(parse(bytes).is_err());
    }

    #[test]
    fn empty_input_is_error() {
        assert!(parse(&[]).is_err());
    }

    #[test]
    fn garbage_input_is_error() {
        assert!(parse(b"not a trace\n").is_err());
        assert!(parse(b"SLOW\x02\x00").is_err());
    }

    #[test]
    fn truncated_binary_section_stops_cleanly() {
        let mut bytes = header(2, "wall", &method_table());
        bytes.extend_from_slice(&data_header(2, 10));
        bytes.extend_from_slice(&event_record(1, MAIN_RUN, 0, 100));
        bytes.extend_from_slice(&event_record(1, MAIN_RUN, 1, 200)[..5]);
        let parsed = parse(&bytes).expect("truncated tail should be tolerated");
        assert_eq!(parsed.events.len(), 1);
        assert_eq!(parsed.events[0].time_us, 100);
    }

    #[test]
    fn truncated_data_header_is_error() {
        let mut bytes = header(2, "wall", &method_table());
        bytes.extend_from_slice(b"SLOW");
        assert!(parse(&bytes).is_err());
    }

    #[test]
    fn end_marker_without_newline_starts_records_immediately() {
        let mut bytes = b"*version\n2\nclock=wall\n*methods\n0x10\tA\tm\t()V\n*end".to_vec();
        bytes.extend_from_slice(&event_record(1, MAIN_RUN, 0, 7));
        let parsed = parse(&bytes).expect("trace should parse");
        assert_eq!(parsed.events.len(), 1);
        assert_eq!(parsed.events[0].time_us, 7);
    }

    #[test]
    fn newline_like_thread_ids_are_not_eaten_after_end_marker() {
        // In the headerless-record fallback the first record byte after
        // "*end\n" is the low byte of the thread id. A thread id of 10 is
        // 0x000A little-endian, so that byte is 0x0A: only the line
        // terminator may be skipped, never the record's own bytes.
        for thread in [10u16, 13, 266, 269] {
            let mut bytes = header(2, "wall", &method_table());
            bytes.extend_from_slice(&event_record(thread, MAIN_RUN, 0, 100));
            let parsed = parse(&bytes).expect("trace should parse");
            assert_eq!(parsed.events.len(), 1, "thread {thread}");
            assert_eq!(parsed.events[0].thread, thread);
            assert_eq!(parsed.events[0].time_us, 100);
        }
    }

    #[test]
    fn zero_record_size_falls_back_to_fourteen() {
        let mut bytes = header(3, "dual", &method_table());
        bytes.extend_from_slice(&data_header(3, 0));
        bytes.extend_from_slice(&dual_record(1, MAIN_RUN, 0, 111, 222));
        let parsed = parse(&bytes).expect("trace should parse");
        assert_eq!(parsed.events.len(), 1);
        assert_eq!(parsed.events[0].time_us, 222);
    }

    #[test]
    fn too_small_record_size_is_an_error() {
        let mut bytes = header(3, "dual", &method_table());
        bytes.extend_from_slice(&data_header(3, 13));
        assert!(parse(&bytes).is_err());
    }

    #[test]
    fn unsupported_data_version_is_an_error() {
        let mut bytes = header(2, "wall", &method_table());
        bytes.extend_from_slice(&data_header(4, 10));
        assert!(parse(&bytes).is_err());
    }

    #[test]
    fn thread_cpu_clock_reads_the_cpu_word() {
        let mut bytes = header(2, "thread-cpu", &method_table());
        bytes.extend_from_slice(&data_header(2, 10));
        bytes.extend_from_slice(&event_record(1, MAIN_RUN, 0, 123));
        let parsed = parse(&bytes).expect("trace should parse");
        assert_eq!(parsed.events[0].time_us, 123);
    }

    #[test]
    fn huge_record_size_and_absurd_version_do_not_panic() {
        let mut bytes = b"*version\n999999999999999999999\nclock=wall\n*methods\n*end\n".to_vec();
        bytes.extend_from_slice(&data_header(3, u16::MAX));
        let parsed = parse(&bytes).expect("header should parse");
        assert!(parsed.events.is_empty());
        // The unparsable text version is filled in from the binary header.
        assert_eq!(parsed.version, 3);
    }

    #[test]
    fn call_tree_survives_events_out_of_order() {
        let records = [
            event_record(1, MAIN_RUN, 1, 5),  // exit with no enter
            event_record(1, MAIN_RUN, 0, 10), // enter
            event_record(1, HELPER_WORK, 0, 20),
            event_record(1, HELPER_WORK, 1, 15), // exit before enter time
            event_record(1, MAIN_RUN, 1, 30),
        ];
        let parsed = parse(&trace(2, "wall", &records)).expect("trace should parse");
        let roots = call_tree(&parsed);
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].method, MAIN_RUN);
        assert_eq!(roots[0].total_us, 20);
        let _ = hottest(&parsed, 10);
    }

    /// Deterministic linear congruential generator, so the fuzz test replays
    /// the exact same mutations on every run.
    struct Lcg(u64);

    impl Lcg {
        fn new(seed: u64) -> Self {
            Self(seed)
        }

        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0
        }

        fn below(&mut self, bound: usize) -> usize {
            (self.next() >> 33) as usize % bound.max(1)
        }
    }

    /// Apply pseudo-random byte mutations: bit flips, splices, truncation,
    /// insertion, deletion and repeated-byte runs.
    fn mutate(sample: &[u8], rng: &mut Lcg, rounds: usize) -> Vec<u8> {
        let mut bytes = sample.to_vec();
        for _ in 0..rounds {
            match rng.below(6) {
                0 if !bytes.is_empty() => {
                    let index = rng.below(bytes.len());
                    bytes[index] ^= 1 << rng.below(8);
                }
                1 if !bytes.is_empty() => {
                    let index = rng.below(bytes.len());
                    bytes[index] = rng.next() as u8;
                }
                2 => {
                    let keep = rng.below(bytes.len() + 1);
                    bytes.truncate(keep);
                }
                3 => {
                    let index = rng.below(bytes.len() + 1);
                    for _ in 0..=rng.below(8) {
                        bytes.insert(index, rng.next() as u8);
                    }
                }
                4 if !bytes.is_empty() => {
                    let index = rng.below(bytes.len());
                    let len = rng.below(8).min(bytes.len() - index);
                    bytes.drain(index..index + len);
                }
                _ if !bytes.is_empty() => {
                    let index = rng.below(bytes.len());
                    let len = rng.below(16).min(bytes.len() - index);
                    let value = rng.next() as u8;
                    for byte in &mut bytes[index..index + len] {
                        *byte = value;
                    }
                }
                _ => {}
            }
        }
        bytes
    }

    #[test]
    fn fuzz_mutated_traces_never_panic() {
        let dual_records = [
            dual_record(1, MAIN_RUN, 0, 111, 222),
            dual_record(1, HELPER_WORK, 0, 130, 250),
            dual_record(1, HELPER_WORK, 2, 140, 260),
            dual_record(2, OTHER_TASK, 0, 150, 270),
            dual_record(1, MAIN_RUN, 1, 160, 300),
        ];
        let samples = [
            trace(
                1,
                "wall",
                &[
                    v1_record(1, MAIN_RUN, 0, 100),
                    v1_record(1, MAIN_RUN, 1, 180),
                ],
            ),
            trace(2, "wall", &nested_records()),
            trace(3, "dual", &dual_records),
        ];
        let mut rng = Lcg::new(0xDEAD_BEEF);
        for sample in samples {
            for _ in 0..2000 {
                let rounds = 1 + rng.below(8);
                let mutated = mutate(&sample, &mut rng, rounds);
                if let Ok(parsed) = parse(&mutated) {
                    let _ = call_tree(&parsed);
                    let _ = hottest(&parsed, 8);
                }
            }
        }
    }

    #[test]
    fn fuzz_mutated_text_headers_never_panic() {
        let sample = header(2, "wall", &method_table());
        let mut rng = Lcg::new(0x5EED);
        for _ in 0..3000 {
            let rounds = 1 + rng.below(8);
            let mutated = mutate(&sample, &mut rng, rounds);
            let _ = parse(&mutated);
        }
    }
}
