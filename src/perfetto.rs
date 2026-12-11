//! Reader for app trace slices inside a Perfetto trace.
//!
//! A Perfetto trace is a stream of `TracePacket`s, normally wrapped in the
//! top-level `Trace` message. Packets that carry a `TrackEvent` describe
//! thread/UI activity; a slice is a `TYPE_SLICE_BEGIN` / `TYPE_SLICE_END` pair
//! sharing one `track_uuid`, or a legacy event with phase `B`/`E`/`X`.
//!
//! Field numbers verified against the Perfetto protos (`trace.proto`,
//! `trace_packet.proto`, `track_event.proto`, `debug_annotation.proto`):
//!
//! - `Trace.packet = 1`
//! - `TracePacket.timestamp = 8`, `TracePacket.track_event = 11`
//! - `TrackEvent.type = 9`, `track_uuid = 11`, `name = 23`,
//!   `debug_annotations = 4`, `timestamp_absolute_us = 16`,
//!   `legacy_event = 6`
//! - `TrackEvent.LegacyEvent.name_iid = 1`, `phase = 2`, `duration_us = 3`
//! - `DebugAnnotation.name = 10`
//!
//! `TrackEvent.Type` values: `TYPE_SLICE_BEGIN = 1`, `TYPE_SLICE_END = 2`.
//!
//! Only varint and length-delimited fields are decoded, which covers this
//! subset. Timestamps are treated as microseconds (the app trace format this
//! milestone consumes; the full proto defaults `TracePacket.timestamp` to
//! nanoseconds). Input is untrusted: malformed bytes stop that message's walk
//! and whatever was parsed so far is kept. No path panics.

use std::collections::BTreeMap;

/// One completed slice from a Perfetto trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slice {
    /// Slice name, from `TrackEvent.name` or a debug annotation name.
    pub name: String,
    /// Begin timestamp, in microseconds.
    pub ts: u64,
    /// Duration in microseconds (`end - begin`, saturated at zero).
    pub dur: u64,
    /// `track_uuid` shared by the begin and end events.
    pub track: u64,
}

/// `TrackEvent.Type` value starting a slice.
const TYPE_SLICE_BEGIN: u64 = 1;
/// `TrackEvent.Type` value ending a slice.
const TYPE_SLICE_END: u64 = 2;

/// Legacy `phase` for a begin event (ASCII `B`).
const LEGACY_PHASE_BEGIN: u64 = b'B' as u64;
/// Legacy `phase` for an end event (ASCII `E`).
const LEGACY_PHASE_END: u64 = b'E' as u64;
/// Legacy `phase` for a complete event carrying its own duration (ASCII `X`).
const LEGACY_PHASE_COMPLETE: u64 = b'X' as u64;

/// One decoded protobuf field of the subset this module understands.
enum FieldValue<'a> {
    /// Wire type 0.
    Varint(u64),
    /// Wire type 2.
    Bytes(&'a [u8]),
}

/// Walks the fields of one protobuf message.
struct Fields<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Fields<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Fields { buf, pos: 0 }
    }

    /// Next field, or `None` at the end or on malformed input.
    ///
    /// Fixed-width wire types are skipped; groups and unknown wire types end
    /// the walk because they are outside the subset.
    fn next(&mut self) -> Option<(u64, FieldValue<'a>)> {
        loop {
            let key = read_varint(self.buf, &mut self.pos)?;
            let number = key >> 3;
            if number == 0 {
                // Field 0 does not exist in protobuf.
                return None;
            }
            match key & 0x7 {
                0 => {
                    let value = read_varint(self.buf, &mut self.pos)?;
                    return Some((number, FieldValue::Varint(value)));
                }
                1 => {
                    self.pos = self.pos.checked_add(8)?;
                    if self.pos > self.buf.len() {
                        return None;
                    }
                }
                2 => {
                    let len = usize::try_from(read_varint(self.buf, &mut self.pos)?).ok()?;
                    let end = self.pos.checked_add(len)?;
                    let bytes = self.buf.get(self.pos..end)?;
                    self.pos = end;
                    return Some((number, FieldValue::Bytes(bytes)));
                }
                5 => {
                    self.pos = self.pos.checked_add(4)?;
                    if self.pos > self.buf.len() {
                        return None;
                    }
                }
                _ => return None,
            }
        }
    }
}

/// Read a base-128 varint, advancing `pos`. `None` on truncation or overflow.
fn read_varint(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    let mut shift = 0u32;
    loop {
        let byte = *buf.get(*pos)?;
        *pos += 1;
        // At shift 63 only the lowest bit fits into a u64.
        if shift == 63 && byte > 1 {
            return None;
        }
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
}

/// Parse a Perfetto trace and return its slices.
///
/// The top-level message is expected to be `Trace` (packets in field 1).
/// Packets without a track event are ignored. A begin without a matching end
/// (trace cut short) is still returned, with duration 0.
pub fn parse_trace(bytes: &[u8]) -> Vec<Slice> {
    let mut slices = Vec::new();
    // Open begins per track. A stack because slices nest on one track.
    let mut open: BTreeMap<u64, Vec<(String, u64)>> = BTreeMap::new();

    let mut fields = Fields::new(bytes);
    while let Some((number, value)) = fields.next() {
        if number == 1 {
            if let FieldValue::Bytes(packet) = value {
                parse_packet(packet, &mut slices, &mut open);
            }
        }
    }

    // Unclosed begins are real slices the trace simply ends inside.
    for (track, stack) in open {
        for (name, ts) in stack {
            slices.push(Slice {
                name,
                ts,
                dur: 0,
                track,
            });
        }
    }
    slices
}

/// Count slices whose name matches exactly.
pub fn has_marker(slices: &[Slice], name: &str) -> usize {
    slices.iter().filter(|slice| slice.name == name).count()
}

/// Sum of all slice durations, saturated instead of wrapping.
pub fn total_duration(slices: &[Slice]) -> u64 {
    slices
        .iter()
        .fold(0u64, |total, slice| total.saturating_add(slice.dur))
}

/// Extract the timestamp and track events from one `TracePacket`.
fn parse_packet(
    packet: &[u8],
    slices: &mut Vec<Slice>,
    open: &mut BTreeMap<u64, Vec<(String, u64)>>,
) {
    let mut ts = 0u64;
    let mut events: Vec<&[u8]> = Vec::new();

    let mut fields = Fields::new(packet);
    while let Some((number, value)) = fields.next() {
        match (number, value) {
            (8, FieldValue::Varint(value)) => ts = value,
            (11, FieldValue::Bytes(event)) => events.push(event),
            _ => {}
        }
    }

    // Apply events after the walk so the timestamp is known even when it is
    // encoded after the track event.
    for event in events {
        parse_track_event(event, ts, slices, open);
    }
}

/// Apply one `TrackEvent`: open, close or record a slice.
fn parse_track_event(
    event: &[u8],
    packet_ts: u64,
    slices: &mut Vec<Slice>,
    open: &mut BTreeMap<u64, Vec<(String, u64)>>,
) {
    let mut name = String::new();
    let mut annotation_names: Vec<String> = Vec::new();
    let mut track = 0u64;
    let mut kind = 0u64;
    let mut legacy_phase = 0u64;
    let mut legacy_duration = 0u64;
    let mut legacy_ts: Option<u64> = None;

    let mut fields = Fields::new(event);
    while let Some((number, value)) = fields.next() {
        match (number, value) {
            (9, FieldValue::Varint(value)) => kind = value,
            (11, FieldValue::Varint(value)) => track = value,
            (23, FieldValue::Bytes(bytes)) => name = String::from_utf8_lossy(bytes).into_owned(),
            (4, FieldValue::Bytes(annotation)) => {
                if let Some(annotation_name) = debug_annotation_name(annotation) {
                    annotation_names.push(annotation_name);
                }
            }
            (16, FieldValue::Varint(value)) => {
                // int64: a negative legacy timestamp is unusable, clamp it.
                legacy_ts = Some((value as i64).max(0) as u64);
            }
            (6, FieldValue::Bytes(legacy)) => {
                let (phase, duration) = parse_legacy_event(legacy);
                legacy_phase = phase;
                legacy_duration = duration;
            }
            _ => {}
        }
    }

    let ts = legacy_ts.unwrap_or(packet_ts);
    if name.is_empty() {
        // The slice name is missing: debug annotations still identify it.
        name = annotation_names.join(", ");
    }

    match kind {
        TYPE_SLICE_BEGIN => begin(open, track, name, ts),
        TYPE_SLICE_END => end(open, track, ts, slices),
        // Legacy traces leave `type` unset and describe the slice in
        // `legacy_event` instead.
        _ => match legacy_phase {
            LEGACY_PHASE_BEGIN => begin(open, track, name, ts),
            LEGACY_PHASE_END => end(open, track, ts, slices),
            LEGACY_PHASE_COMPLETE => slices.push(Slice {
                name,
                ts,
                dur: legacy_duration,
                track,
            }),
            _ => {}
        },
    }
}

/// Literal name of a `DebugAnnotation`, if it has one.
fn debug_annotation_name(annotation: &[u8]) -> Option<String> {
    let mut fields = Fields::new(annotation);
    while let Some((number, value)) = fields.next() {
        if number == 10 {
            if let FieldValue::Bytes(bytes) = value {
                let name = String::from_utf8_lossy(bytes).into_owned();
                if !name.is_empty() {
                    return Some(name);
                }
            }
        }
    }
    None
}

/// Phase and duration of a `TrackEvent.LegacyEvent`.
fn parse_legacy_event(legacy: &[u8]) -> (u64, u64) {
    let mut phase = 0u64;
    let mut duration = 0u64;
    let mut fields = Fields::new(legacy);
    while let Some((number, value)) = fields.next() {
        match (number, value) {
            (2, FieldValue::Varint(value)) => phase = value,
            // int64: durations cannot be negative.
            (3, FieldValue::Varint(value)) => duration = (value as i64).max(0) as u64,
            _ => {}
        }
    }
    (phase, duration)
}

/// Push the begin of a slice on its track's stack.
fn begin(open: &mut BTreeMap<u64, Vec<(String, u64)>>, track: u64, name: String, ts: u64) {
    open.entry(track).or_default().push((name, ts));
}

/// Close the innermost begin on `track`, if any, and record the slice.
fn end(
    open: &mut BTreeMap<u64, Vec<(String, u64)>>,
    track: u64,
    ts: u64,
    slices: &mut Vec<Slice>,
) {
    let popped = open.get_mut(&track).and_then(|stack| stack.pop());
    if let Some((name, begin_ts)) = popped {
        slices.push(Slice {
            name,
            ts: begin_ts,
            dur: ts.saturating_sub(begin_ts),
            track,
        });
    }
    // An end without a begin means the begin packet was lost: ignore it.
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Append a base-128 varint.
    fn put_varint(mut value: u64, out: &mut Vec<u8>) {
        loop {
            let byte = (value & 0x7f) as u8;
            value >>= 7;
            if value == 0 {
                out.push(byte);
                return;
            }
            out.push(byte | 0x80);
        }
    }

    /// Append a varint field (wire type 0).
    fn put_varint_field(number: u64, value: u64, out: &mut Vec<u8>) {
        put_varint(number << 3, out);
        put_varint(value, out);
    }

    /// Append a length-delimited field (wire type 2).
    fn put_bytes_field(number: u64, payload: &[u8], out: &mut Vec<u8>) {
        put_varint((number << 3) | 2, out);
        put_varint(payload.len() as u64, out);
        out.extend_from_slice(payload);
    }

    /// One `TracePacket` with a timestamp and one track event.
    fn packet(ts: u64, event: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        put_varint_field(8, ts, &mut out);
        put_bytes_field(11, event, &mut out);
        out
    }

    /// Wrap packets in the top-level `Trace` message.
    fn trace(packets: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        for packet in packets {
            put_bytes_field(1, packet, &mut out);
        }
        out
    }

    /// `TYPE_SLICE_BEGIN` track event.
    fn begin_event(track: u64, name: &str) -> Vec<u8> {
        let mut out = Vec::new();
        put_varint_field(9, TYPE_SLICE_BEGIN, &mut out);
        put_varint_field(11, track, &mut out);
        put_bytes_field(23, name.as_bytes(), &mut out);
        out
    }

    /// `TYPE_SLICE_END` track event.
    fn end_event(track: u64) -> Vec<u8> {
        let mut out = Vec::new();
        put_varint_field(9, TYPE_SLICE_END, &mut out);
        put_varint_field(11, track, &mut out);
        out
    }

    #[test]
    fn parses_one_begin_end_pair() {
        let bytes = trace(&[
            packet(1_000, &begin_event(7, "Inflate")),
            packet(2_500, &end_event(7)),
        ]);
        let slices = parse_trace(&bytes);
        assert_eq!(slices.len(), 1);
        assert_eq!(slices[0].name, "Inflate");
        assert_eq!(slices[0].ts, 1_000);
        assert_eq!(slices[0].dur, 1_500);
        assert_eq!(slices[0].track, 7);
    }

    #[test]
    fn parses_nested_slices_on_the_same_track() {
        let bytes = trace(&[
            packet(100, &begin_event(3, "outer")),
            packet(150, &begin_event(3, "inner")),
            packet(200, &end_event(3)),
            packet(400, &end_event(3)),
        ]);
        let slices = parse_trace(&bytes);
        assert_eq!(slices.len(), 2);
        assert_eq!(slices[0].name, "inner");
        assert_eq!(slices[0].ts, 150);
        assert_eq!(slices[0].dur, 50);
        assert_eq!(slices[1].name, "outer");
        assert_eq!(slices[1].ts, 100);
        assert_eq!(slices[1].dur, 300);
    }

    #[test]
    fn tracks_are_matched_separately() {
        let bytes = trace(&[
            packet(10, &begin_event(1, "a")),
            packet(20, &begin_event(2, "b")),
            packet(30, &end_event(2)),
            packet(50, &end_event(1)),
        ]);
        let slices = parse_trace(&bytes);
        assert_eq!(slices.len(), 2);
        assert_eq!((slices[0].name.as_str(), slices[0].dur), ("b", 10));
        assert_eq!((slices[1].name.as_str(), slices[1].dur), ("a", 40));
    }

    #[test]
    fn malformed_packet_is_ignored_and_keeps_earlier_slices() {
        let mut bytes = trace(&[
            packet(100, &begin_event(5, "ok")),
            packet(200, &end_event(5)),
        ]);
        // A packet whose declared length runs past the end of the buffer.
        put_varint((1 << 3) | 2, &mut bytes);
        put_varint(64, &mut bytes);
        bytes.extend_from_slice(&[0x08, 0x01]);
        // Trailing garbage that cannot start a field either.
        bytes.extend_from_slice(&[0xff]);

        let slices = parse_trace(&bytes);
        assert_eq!(slices.len(), 1);
        assert_eq!(slices[0].name, "ok");
        assert_eq!(slices[0].dur, 100);
    }

    #[test]
    fn truncated_event_keeps_what_was_parsed() {
        // The name field declares 10 bytes but only 2 are present.
        let mut event = Vec::new();
        put_varint_field(9, TYPE_SLICE_BEGIN, &mut event);
        put_varint_field(11, 9, &mut event);
        put_varint((23 << 3) | 2, &mut event);
        put_varint(10, &mut event);
        event.extend_from_slice(b"hi");

        let slices = parse_trace(&trace(&[packet(5, &event)]));
        // No end follows, so the unfinished begin is returned with dur 0.
        assert_eq!(slices.len(), 1);
        assert_eq!(slices[0].name, "");
        assert_eq!(slices[0].ts, 5);
        assert_eq!(slices[0].dur, 0);
    }

    #[test]
    fn debug_annotation_name_fills_missing_slice_name() {
        let mut begin = Vec::new();
        put_varint_field(9, TYPE_SLICE_BEGIN, &mut begin);
        put_varint_field(11, 4, &mut begin);
        let mut annotation = Vec::new();
        put_bytes_field(10, b"frame", &mut annotation);
        put_bytes_field(4, &annotation, &mut begin);

        let slices = parse_trace(&trace(&[packet(10, &begin), packet(30, &end_event(4))]));
        assert_eq!(slices.len(), 1);
        assert_eq!(slices[0].name, "frame");
        assert_eq!(slices[0].dur, 20);
    }

    #[test]
    fn legacy_complete_slice_uses_its_duration() {
        let mut legacy = Vec::new();
        put_varint_field(2, LEGACY_PHASE_COMPLETE, &mut legacy);
        put_varint_field(3, 750, &mut legacy);
        let mut event = Vec::new();
        put_varint_field(11, 8, &mut event);
        put_bytes_field(23, b"legacy", &mut event);
        put_bytes_field(6, &legacy, &mut event);

        let slices = parse_trace(&trace(&[packet(9_000, &event)]));
        assert_eq!(slices.len(), 1);
        assert_eq!(slices[0].name, "legacy");
        assert_eq!(slices[0].ts, 9_000);
        assert_eq!(slices[0].dur, 750);
        assert_eq!(slices[0].track, 8);
    }

    #[test]
    fn marker_counting_is_exact() {
        let bytes = trace(&[
            packet(0, &begin_event(1, "frame")),
            packet(1, &end_event(1)),
            packet(2, &begin_event(1, "frame")),
            packet(3, &end_event(1)),
            packet(4, &begin_event(1, "frame!")),
            packet(5, &end_event(1)),
        ]);
        let slices = parse_trace(&bytes);
        assert_eq!(has_marker(&slices, "frame"), 2);
        assert_eq!(has_marker(&slices, "frame!"), 1);
        assert_eq!(has_marker(&slices, "missing"), 0);
    }

    #[test]
    fn durations_sum() {
        let bytes = trace(&[
            packet(0, &begin_event(1, "a")),
            packet(40, &end_event(1)),
            packet(100, &begin_event(2, "b")),
            packet(160, &end_event(2)),
        ]);
        assert_eq!(total_duration(&parse_trace(&bytes)), 100);
    }

    #[test]
    fn empty_and_garbage_inputs_never_panic() {
        assert!(parse_trace(&[]).is_empty());
        assert!(parse_trace(&[0x0a]).is_empty()); // truncated length
        assert!(parse_trace(&[0x00]).is_empty()); // field number 0
        assert!(parse_trace(&[0x0b]).is_empty()); // unsupported wire type
        assert_eq!(has_marker(&[], "x"), 0);
        assert_eq!(total_duration(&[]), 0);
    }
}
