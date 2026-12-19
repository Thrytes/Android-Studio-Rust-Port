//! JaCoCo binary execution data (`.exec`) import for coverage.
//!
//! A coverage-enabled test run writes `build/outputs/code_coverage/.../test.exec`
//! (or `*.ec` from the agent). That file is the *raw execution data*: which
//! probes of which class fired during the run. The JaCoCo XML report that the
//! rest of the coverage tooling consumes (`coverage.rs`, `coverageview.rs`,
//! `branchcoverage.rs`, `coveragemerge.rs`) is produced from it later by a
//! report task, and is often absent - a cancelled run, a cleaned build
//! directory or an imported artifact leaves only the exec file. This module
//! reads that stream so coverage can be loaded without Gradle.
//!
//! # Format
//!
//! An exec file is a flat sequence of blocks with no outer length field. Each
//! block starts with one type byte:
//!
//! | Block | Type | Payload |
//! |---|---|---|
//! | Header | `0x01` | magic `0xC0C0`, format version `0x1007` (two big-endian `u16`) |
//! | Session info | `0x10` | UTF session id, `i64` start time, `i64` dump time (milliseconds) |
//! | Execution data | `0x11` | `u64` class id, UTF class name, packed probe bits |
//!
//! Strings use Java's *modified UTF-8*: a big-endian `u16` byte length followed
//! by the bytes. NUL is encoded as `C0 80` and characters outside the BMP are
//! CESU-8 surrogate pairs (each surrogate a 3-byte sequence), not the 4-byte
//! form ordinary UTF-8 uses. The probe array is a LEB128 count followed by
//! `ceil(count / 8)` bytes, with probe `i` stored in bit `i % 8` of byte
//! `i / 8` (least significant bit first). Class names are JVM internal names
//! such as `com/example/notes/NoteValidator`, and the class id is JaCoCo's
//! CRC64 of the class bytes, so two files that cover the same class merge by
//! id.
//!
//! # Robustness
//!
//! The input is untrusted device/build output. Parsing never panics, never
//! allocates from a length field before checking it against the bytes that are
//! actually left, and a truncated file keeps every block that completed
//! ([`parse_lenient`]). [`parse`] is the strict variant used when a bad file
//! should be reported instead of salvaged.

use std::fmt;

/// Block type of the header written once at the start of a file.
pub const BLOCK_HEADER: u8 = 0x01;
/// Block type of a session info record.
pub const BLOCK_SESSION_INFO: u8 = 0x10;
/// Block type of one class's execution data.
pub const BLOCK_EXECUTION_DATA: u8 = 0x11;
/// Magic number in the header (`0xC0C0`).
pub const MAGIC_NUMBER: u16 = 0xC0C0;
/// Format version this parser was written against (`0x1007`).
pub const FORMAT_VERSION: u16 = 0x1007;

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

/// Metadata for one instrumentation session.
///
/// A session is written when the agent dumps its data: `start_time_ms` is
/// when the JVM started and `dump_time_ms` when the data was written. Times
/// are milliseconds since the Unix epoch and may be negative or zero in
/// hand-made files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionInfo {
    /// Session id chosen by the agent (often host and timestamp); may be empty.
    pub id: String,
    /// Milliseconds since the epoch when the session started.
    pub start_time_ms: i64,
    /// Milliseconds since the epoch when the data was dumped.
    pub dump_time_ms: i64,
}

impl SessionInfo {
    /// Wall-clock length of the session in milliseconds.
    ///
    /// Clamped at zero so an inverted pair of timestamps cannot underflow.
    pub fn duration_ms(&self) -> i64 {
        self.dump_time_ms
            .saturating_sub(self.start_time_ms)
            .max(0)
    }

    /// One-line description for a status bar or log line.
    pub fn summary(&self) -> String {
        let id = if self.id.is_empty() {
            "(unnamed)"
        } else {
            self.id.as_str()
        };
        format!(
            "session \"{}\": {} ms, started {}, dumped {}",
            id,
            self.duration_ms(),
            self.start_time_ms,
            self.dump_time_ms
        )
    }
}

/// Execution data for one class.
///
/// `probes` is in probe-index order: `probes[i]` is `true` when probe `i`
/// fired at least once. JaCoCo maps probes to instructions, so the covered and
/// missed counts here are probe counts, not line or instruction counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClassExecutionData {
    /// CRC64 of the class bytes; identifies the class across runs.
    pub id: u64,
    /// JVM internal name, e.g. `com/example/notes/NoteValidator`.
    pub name: String,
    /// One flag per probe, indexed by probe number.
    pub probes: Vec<bool>,
}

impl ClassExecutionData {
    /// Build one class record.
    pub fn new(id: u64, name: impl Into<String>, probes: Vec<bool>) -> Self {
        Self {
            id,
            name: name.into(),
            probes,
        }
    }

    /// Number of probes.
    pub fn total(&self) -> usize {
        self.probes.len()
    }

    /// Number of probes that fired.
    pub fn covered(&self) -> usize {
        self.probes.iter().filter(|&&probe| probe).count()
    }

    /// Number of probes that never fired.
    pub fn missed(&self) -> usize {
        self.total() - self.covered()
    }

    /// Coverage percentage in `0.0..=100.0`, or `None` when there are no probes.
    pub fn percent_covered(&self) -> Option<f64> {
        percent(self.covered(), self.total())
    }

    /// Probe `index`, or `None` when out of range.
    pub fn probe(&self, index: usize) -> Option<bool> {
        self.probes.get(index).copied()
    }

    /// OR another probe array into this one, growing if it is longer.
    ///
    /// Mirrors the merge JaCoCo performs when the same class is instrumented
    /// in several runs: a probe that fired in either run stays covered.
    pub fn merge_probes(&mut self, other: &[bool]) {
        if self.probes.len() < other.len() {
            self.probes.resize(other.len(), false);
        }
        for (slot, &probe) in self.probes.iter_mut().zip(other) {
            *slot |= probe;
        }
    }
}

/// One parsed exec file: header version plus every session and class record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExecFile {
    /// Format version from the header, or `0` when the stream had no header
    /// (possible with [`parse_lenient`]).
    pub version: u16,
    /// Session records in file order.
    pub sessions: Vec<SessionInfo>,
    /// Class records in file order; a class may appear more than once.
    pub classes: Vec<ClassExecutionData>,
}

impl ExecFile {
    /// Empty file stamped with the current format version.
    pub fn new() -> Self {
        Self {
            version: FORMAT_VERSION,
            ..Self::default()
        }
    }

    /// Serialize back to the binary format.
    ///
    /// A `version` of `0` is written as [`FORMAT_VERSION`]. Strings longer
    /// than the format's `u16` byte limit are truncated before the limit
    /// (never in the middle of a UTF-16 code unit).
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.push(BLOCK_HEADER);
        write_u16(&mut out, MAGIC_NUMBER);
        write_u16(
            &mut out,
            if self.version == 0 {
                FORMAT_VERSION
            } else {
                self.version
            },
        );
        for session in &self.sessions {
            out.push(BLOCK_SESSION_INFO);
            write_utf(&mut out, &session.id);
            write_i64(&mut out, session.start_time_ms);
            write_i64(&mut out, session.dump_time_ms);
        }
        for class in &self.classes {
            out.push(BLOCK_EXECUTION_DATA);
            write_u64(&mut out, class.id);
            write_utf(&mut out, &class.name);
            write_boolean_array(&mut out, &class.probes);
        }
        out
    }

    /// OR another file into this one.
    ///
    /// Sessions are appended. Classes merge when both id and name match
    /// (probe arrays are OR-ed, see [`ClassExecutionData::merge_probes`]);
    /// a class whose id matches but whose name differs is kept as a separate
    /// record instead of silently overwriting one of them. A version of `0`
    /// is replaced by the other file's version.
    pub fn merge(&mut self, other: &ExecFile) {
        if self.version == 0 {
            self.version = other.version;
        }
        self.sessions.extend(other.sessions.iter().cloned());
        for incoming in &other.classes {
            match self
                .classes
                .iter_mut()
                .find(|existing| existing.id == incoming.id && existing.name == incoming.name)
            {
                Some(existing) => existing.merge_probes(&incoming.probes),
                None => self.classes.push(incoming.clone()),
            }
        }
    }

    /// Last record for `name`, or `None`.
    pub fn class(&self, name: &str) -> Option<&ClassExecutionData> {
        self.classes.iter().rev().find(|class| class.name == name)
    }

    /// Distinct class names, sorted.
    pub fn class_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.classes.iter().map(|class| class.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// Sum of all probe counts.
    pub fn total_probes(&self) -> usize {
        self.classes.iter().map(ClassExecutionData::total).sum()
    }

    /// Sum of all covered probes.
    pub fn covered_probes(&self) -> usize {
        self.classes.iter().map(ClassExecutionData::covered).sum()
    }

    /// Coverage percentage over every probe, or `None` when nothing ran.
    pub fn percent_covered(&self) -> Option<f64> {
        percent(self.covered_probes(), self.total_probes())
    }

    /// True when neither sessions nor classes were read.
    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty() && self.classes.is_empty()
    }

    /// One-line description for a status bar or log line.
    pub fn summary(&self) -> String {
        let mut text = format!(
            "{} classes, {}/{} probes covered",
            self.classes.len(),
            self.covered_probes(),
            self.total_probes()
        );
        if let Some(value) = self.percent_covered() {
            text.push_str(&format!(" ({value:.1}%)"));
        }
        if !self.sessions.is_empty() {
            text.push_str(&format!(", {} sessions", self.sessions.len()));
        }
        text
    }
}

fn percent(covered: usize, total: usize) -> Option<f64> {
    if total == 0 {
        None
    } else {
        Some(covered as f64 * 100.0 / total as f64)
    }
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// What stopped a parse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecErrorKind {
    /// The stream did not start with the header block.
    MissingHeader,
    /// The header magic was not [`MAGIC_NUMBER`].
    BadMagic(u16),
    /// The header version is not [`FORMAT_VERSION`].
    UnsupportedVersion(u16),
    /// A block type byte this parser does not know. Because blocks carry no
    /// length, parsing cannot continue past it.
    UnknownBlock(u8),
    /// A block payload ended before all of its fields were read.
    Truncated,
    /// A LEB128 value was longer than five bytes or exceeded 32 bits.
    InvalidVarInt,
    /// A probe array declared more bits than the remaining bytes can hold.
    ProbeOverflow {
        /// Probe count read from the stream.
        declared: u32,
        /// Probe bits the remaining bytes could supply.
        available: usize,
    },
}

/// A parse problem with the byte offset of the block that caused it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExecError {
    /// Offset of the block's type byte from the start of the input.
    pub offset: usize,
    /// What went wrong.
    pub kind: ExecErrorKind,
}

impl ExecError {
    /// Build an error.
    pub fn at(offset: usize, kind: ExecErrorKind) -> Self {
        Self { offset, kind }
    }
}

impl fmt::Display for ExecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "exec data at byte {}: ", self.offset)?;
        match self.kind {
            ExecErrorKind::MissingHeader => write!(f, "missing header block"),
            ExecErrorKind::BadMagic(magic) => {
                write!(f, "bad magic number 0x{magic:04X}")
            }
            ExecErrorKind::UnsupportedVersion(version) => {
                write!(f, "unsupported format version 0x{version:04X}")
            }
            ExecErrorKind::UnknownBlock(block) => {
                write!(f, "unknown block type 0x{block:02X}")
            }
            ExecErrorKind::Truncated => write!(f, "block payload is truncated"),
            ExecErrorKind::InvalidVarInt => write!(f, "invalid LEB128 value"),
            ExecErrorKind::ProbeOverflow {
                declared,
                available,
            } => write!(
                f,
                "probe array declares {declared} bits but only {available} remain"
            ),
        }
    }
}

impl std::error::Error for ExecError {}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// Result of [`parse_lenient`]: everything salvaged plus every problem met.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedExec {
    /// Complete blocks read before the first unrecoverable problem.
    pub file: ExecFile,
    /// Problems in encounter order; empty for a clean stream.
    pub problems: Vec<ExecError>,
}

/// Strict parse of a JaCoCo `.exec` stream.
///
/// Requires the header block first, with the expected magic and format
/// version, and returns the first problem encountered after that. Use
/// [`parse_lenient`] when a truncated or foreign file should still yield its
/// complete records.
pub fn parse(bytes: &[u8]) -> Result<ExecFile, ExecError> {
    if bytes.first() != Some(&BLOCK_HEADER) {
        return Err(ExecError::at(0, ExecErrorKind::MissingHeader));
    }
    let magic = match (bytes.get(1), bytes.get(2)) {
        (Some(&high), Some(&low)) => u16::from_be_bytes([high, low]),
        _ => return Err(ExecError::at(0, ExecErrorKind::Truncated)),
    };
    if magic != MAGIC_NUMBER {
        return Err(ExecError::at(1, ExecErrorKind::BadMagic(magic)));
    }
    let version = match (bytes.get(3), bytes.get(4)) {
        (Some(&high), Some(&low)) => u16::from_be_bytes([high, low]),
        _ => return Err(ExecError::at(3, ExecErrorKind::Truncated)),
    };
    if version != FORMAT_VERSION {
        return Err(ExecError::at(3, ExecErrorKind::UnsupportedVersion(version)));
    }
    let parsed = scan(bytes);
    match parsed.problems.into_iter().next() {
        Some(problem) => Err(problem),
        None => Ok(parsed.file),
    }
}

/// Lenient parse: read blocks until one cannot be completed, keeping the rest.
///
/// Never fails and never panics. A stream with no header is accepted (its
/// `version` stays `0`), an unknown block type ends the scan because block
/// boundaries are not recoverable, and a truncated block is dropped while
/// earlier complete blocks survive.
pub fn parse_lenient(bytes: &[u8]) -> ParsedExec {
    scan(bytes)
}

fn scan(bytes: &[u8]) -> ParsedExec {
    let mut file = ExecFile::default();
    let mut problems = Vec::new();
    let mut cursor = Cursor::new(bytes);

    loop {
        let offset = cursor.pos;
        let Some(block) = cursor.u8() else { break };
        match block {
            BLOCK_HEADER => {
                let Some(magic) = cursor.u16() else {
                    problems.push(ExecError::at(offset, ExecErrorKind::Truncated));
                    break;
                };
                if magic != MAGIC_NUMBER {
                    problems.push(ExecError::at(offset, ExecErrorKind::BadMagic(magic)));
                    break;
                }
                let Some(version) = cursor.u16() else {
                    problems.push(ExecError::at(offset, ExecErrorKind::Truncated));
                    break;
                };
                file.version = version;
                if version != FORMAT_VERSION {
                    // The block layout has been stable across versions, so a
                    // lenient reader keeps going; a strict reader rejects this
                    // before scanning.
                    problems.push(ExecError::at(
                        offset,
                        ExecErrorKind::UnsupportedVersion(version),
                    ));
                }
            }
            BLOCK_SESSION_INFO => {
                let Some(id) = cursor.utf() else {
                    problems.push(ExecError::at(offset, ExecErrorKind::Truncated));
                    break;
                };
                let Some(start_time_ms) = cursor.i64() else {
                    problems.push(ExecError::at(offset, ExecErrorKind::Truncated));
                    break;
                };
                let Some(dump_time_ms) = cursor.i64() else {
                    problems.push(ExecError::at(offset, ExecErrorKind::Truncated));
                    break;
                };
                file.sessions.push(SessionInfo {
                    id,
                    start_time_ms,
                    dump_time_ms,
                });
            }
            BLOCK_EXECUTION_DATA => {
                let Some(id) = cursor.u64() else {
                    problems.push(ExecError::at(offset, ExecErrorKind::Truncated));
                    break;
                };
                let Some(name) = cursor.utf() else {
                    problems.push(ExecError::at(offset, ExecErrorKind::Truncated));
                    break;
                };
                let probes = match cursor.boolean_array() {
                    Ok(probes) => probes,
                    Err(kind) => {
                        problems.push(ExecError::at(offset, kind));
                        break;
                    }
                };
                file.classes.push(ClassExecutionData { id, name, probes });
            }
            other => {
                problems.push(ExecError::at(offset, ExecErrorKind::UnknownBlock(other)));
                break;
            }
        }
    }

    ParsedExec { file, problems }
}

/// Bounds-checked reader over the raw bytes.
struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(count)?;
        if end > self.bytes.len() {
            return None;
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Some(slice)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn u16(&mut self) -> Option<u16> {
        let bytes = self.take(2)?;
        Some(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn u64(&mut self) -> Option<u64> {
        let bytes = self.take(8)?;
        let array: [u8; 8] = bytes.try_into().ok()?;
        Some(u64::from_be_bytes(array))
    }

    fn i64(&mut self) -> Option<i64> {
        let bytes = self.take(8)?;
        let array: [u8; 8] = bytes.try_into().ok()?;
        Some(i64::from_be_bytes(array))
    }

    /// Java `writeUTF` string: `u16` length then modified UTF-8 bytes.
    fn utf(&mut self) -> Option<String> {
        let length = self.u16()? as usize;
        let bytes = self.take(length)?;
        Some(decode_modified_utf8(bytes))
    }

    /// JaCoCo `CompactDataOutput.writeVarInt`: unsigned LEB128, max 32 bits.
    fn varint(&mut self) -> Result<u32, ExecErrorKind> {
        let mut value = 0u32;
        let mut shift = 0u32;
        for index in 0..5 {
            let byte = self.u8().ok_or(ExecErrorKind::Truncated)?;
            // The fifth byte may only carry the four bits that still fit.
            if index == 4 && byte > 0x0F {
                return Err(ExecErrorKind::InvalidVarInt);
            }
            value |= ((byte & 0x7F) as u32) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
            shift += 7;
        }
        Err(ExecErrorKind::InvalidVarInt)
    }

    /// JaCoCo `CompactDataOutput.writeBooleanArray`: LEB128 count then packed
    /// bits, least significant bit first.
    fn boolean_array(&mut self) -> Result<Vec<bool>, ExecErrorKind> {
        let count = self.varint()? as usize;
        let needed = count / 8 + (count % 8 != 0) as usize;
        let available = self.remaining().saturating_mul(8);
        if needed > self.remaining() {
            return Err(ExecErrorKind::ProbeOverflow {
                declared: count as u32,
                available,
            });
        }
        let bytes = self.take(needed).ok_or(ExecErrorKind::Truncated)?;
        let mut probes = Vec::with_capacity(count);
        for index in 0..count {
            probes.push(bytes[index / 8] & (1u8 << (index % 8)) != 0);
        }
        Ok(probes)
    }
}

// ---------------------------------------------------------------------------
// Modified UTF-8
// ---------------------------------------------------------------------------

/// Decode Java's modified UTF-8.
///
/// Exact for everything `DataOutputStream.writeUTF` produces: 1-byte ASCII,
/// `C0 80` for NUL, and 3-byte UTF-16 code units (surrogate pairs become one
/// character). Malformed sequences become U+FFFD one byte at a time and never
/// panic.
fn decode_modified_utf8(bytes: &[u8]) -> String {
    let mut units: Vec<u16> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let first = bytes[index];
        if first < 0x80 {
            units.push(first as u16);
            index += 1;
        } else if first & 0xE0 == 0xC0 {
            match bytes.get(index + 1) {
                Some(&second) if second & 0xC0 == 0x80 => {
                    units.push((((first & 0x1F) as u16) << 6) | (second & 0x3F) as u16);
                    index += 2;
                }
                _ => {
                    units.push(0xFFFD);
                    index += 1;
                }
            }
        } else if first & 0xF0 == 0xE0 {
            match (bytes.get(index + 1), bytes.get(index + 2)) {
                (Some(&second), Some(&third))
                    if second & 0xC0 == 0x80 && third & 0xC0 == 0x80 =>
                {
                    units.push(
                        (((first & 0x0F) as u16) << 12)
                            | (((second & 0x3F) as u16) << 6)
                            | (third & 0x3F) as u16,
                    );
                    index += 3;
                }
                _ => {
                    units.push(0xFFFD);
                    index += 1;
                }
            }
        } else {
            units.push(0xFFFD);
            index += 1;
        }
    }
    String::from_utf16_lossy(&units)
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

fn write_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn write_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn write_i64(out: &mut Vec<u8>, value: i64) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn write_varint(out: &mut Vec<u8>, mut value: u32) {
    while value & !0x7F != 0 {
        out.push((value & 0x7F) as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Java `writeUTF` with the format's `u16` byte limit.
fn write_utf(out: &mut Vec<u8>, text: &str) {
    let mut encoded = Vec::with_capacity(text.len());
    for unit in text.encode_utf16() {
        let mut buffer = [0u8; 3];
        let length = match unit {
            0x0000 => {
                buffer[0] = 0xC0;
                buffer[1] = 0x80;
                2
            }
            0x0001..=0x007F => {
                buffer[0] = unit as u8;
                1
            }
            0x0080..=0x07FF => {
                buffer[0] = 0xC0 | (unit >> 6) as u8;
                buffer[1] = 0x80 | (unit & 0x3F) as u8;
                2
            }
            _ => {
                buffer[0] = 0xE0 | (unit >> 12) as u8;
                buffer[1] = 0x80 | ((unit >> 6) & 0x3F) as u8;
                buffer[2] = 0x80 | (unit & 0x3F) as u8;
                3
            }
        };
        if encoded.len() + length > u16::MAX as usize {
            break;
        }
        encoded.extend_from_slice(&buffer[..length]);
    }
    write_u16(out, encoded.len() as u16);
    out.extend_from_slice(&encoded);
}

fn write_boolean_array(out: &mut Vec<u8>, probes: &[bool]) {
    write_varint(out, probes.len() as u32);
    let mut byte = 0u8;
    for (index, &probe) in probes.iter().enumerate() {
        if probe {
            byte |= 1u8 << (index % 8);
        }
        if index % 8 == 7 {
            out.push(byte);
            byte = 0;
        }
    }
    if probes.len() % 8 != 0 {
        out.push(byte);
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> Vec<u8> {
        vec![BLOCK_HEADER, 0xC0, 0xC0, 0x10, 0x07]
    }

    fn push_u16(out: &mut Vec<u8>, value: u16) {
        out.extend_from_slice(&value.to_be_bytes());
    }

    fn push_u64(out: &mut Vec<u8>, value: u64) {
        out.extend_from_slice(&value.to_be_bytes());
    }

    fn push_i64(out: &mut Vec<u8>, value: i64) {
        out.extend_from_slice(&value.to_be_bytes());
    }

    fn push_utf(out: &mut Vec<u8>, text: &str) {
        let encoded = {
            let mut buffer = Vec::new();
            write_utf(&mut buffer, text);
            buffer
        };
        out.extend_from_slice(&encoded);
    }

    fn push_class(out: &mut Vec<u8>, id: u64, name: &str, probes: &[bool]) {
        out.push(BLOCK_EXECUTION_DATA);
        push_u64(out, id);
        push_utf(out, name);
        write_boolean_array(out, probes);
    }

    fn sample_file() -> ExecFile {
        ExecFile {
            version: FORMAT_VERSION,
            sessions: vec![SessionInfo {
                id: "session-1".to_string(),
                start_time_ms: 1_700_000_000_000,
                dump_time_ms: 1_700_000_005_000,
            }],
            classes: vec![
                ClassExecutionData::new(
                    0x1122_3344_5566_7788,
                    "com/example/notes/NoteValidator",
                    vec![true, false, true, true, false, false, false, false, true, true],
                ),
                ClassExecutionData::new(
                    0x00FF_00FF_00FF_00FF,
                    "com/example/notes/NoteStore",
                    vec![false, false],
                ),
            ],
        }
    }

    #[test]
    fn header_only_file_has_no_entries() {
        let file = parse(&header()).expect("header is valid");
        assert_eq!(file.version, FORMAT_VERSION);
        assert!(file.sessions.is_empty());
        assert!(file.classes.is_empty());
        let parsed = parse_lenient(&header());
        assert!(parsed.problems.is_empty());
        assert!(parsed.file.is_empty());
    }

    #[test]
    fn parses_hand_written_exec_data() {
        let mut bytes = header();
        bytes.push(BLOCK_SESSION_INFO);
        push_utf(&mut bytes, "session-1");
        push_i64(&mut bytes, 1_700_000_000_000);
        push_i64(&mut bytes, 1_700_000_005_000);
        push_class(
            &mut bytes,
            0x1122_3344_5566_7788,
            "com/example/notes/NoteValidator",
            &[true, false, true],
        );

        let file = parse(&bytes).expect("valid sample");
        assert_eq!(file.version, FORMAT_VERSION);
        assert_eq!(
            file.sessions,
            vec![SessionInfo {
                id: "session-1".to_string(),
                start_time_ms: 1_700_000_000_000,
                dump_time_ms: 1_700_000_005_000,
            }]
        );
        assert_eq!(file.classes.len(), 1);
        let class = &file.classes[0];
        assert_eq!(class.id, 0x1122_3344_5566_7788);
        assert_eq!(class.name, "com/example/notes/NoteValidator");
        assert_eq!(class.probes, vec![true, false, true]);
        assert_eq!(class.covered(), 2);
        assert_eq!(class.missed(), 1);
        assert_eq!(class.probe(1), Some(false));
        assert_eq!(class.probe(3), None);
    }

    #[test]
    fn keeps_sessions_and_classes_in_document_order() {
        let mut bytes = header();
        for (id, start) in [("first", 10i64), ("second", 20)] {
            bytes.push(BLOCK_SESSION_INFO);
            push_utf(&mut bytes, id);
            push_i64(&mut bytes, start);
            push_i64(&mut bytes, start + 5);
        }
        push_class(&mut bytes, 1, "B", &[true]);
        push_class(&mut bytes, 2, "A", &[false]);

        let file = parse(&bytes).unwrap();
        let ids: Vec<&str> = file.sessions.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["first", "second"]);
        let names: Vec<&str> = file.classes.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["B", "A"]);
    }

    #[test]
    fn probe_bits_are_packed_lsb_first() {
        // Ten probes: 1 0 1 1 0 0 0 0 | 1 1 -> 0x0D, 0x03.
        let mut bytes = header();
        bytes.push(BLOCK_EXECUTION_DATA);
        push_u64(&mut bytes, 7);
        push_utf(&mut bytes, "A");
        bytes.push(0x0A);
        bytes.extend_from_slice(&[0x0D, 0x03]);

        let probes = parse(&bytes).unwrap().classes[0].probes.clone();
        assert_eq!(
            probes,
            vec![true, false, true, true, false, false, false, false, true, true]
        );
    }

    #[test]
    fn round_trips_through_encode_and_parse() {
        let file = ExecFile {
            version: FORMAT_VERSION,
            sessions: vec![SessionInfo {
                id: "s".to_string(),
                start_time_ms: -5,
                dump_time_ms: 10,
            }],
            classes: vec![
                ClassExecutionData::new(
                    1,
                    "com/example/Ünïcode😀",
                    vec![true; 10],
                ),
                ClassExecutionData::new(2, "com/example/Second", Vec::new()),
            ],
        };
        let encoded = file.encode();
        let parsed = parse(&encoded).expect("round trip");
        assert_eq!(parsed, file);
    }

    #[test]
    fn modified_utf8_decodes_nul_and_surrogate_pairs() {
        let mut bytes = header();
        bytes.push(BLOCK_EXECUTION_DATA);
        push_u64(&mut bytes, 1);
        push_u16(&mut bytes, 4);
        bytes.extend_from_slice(&[b'a', 0xC0, 0x80, b'b']);
        bytes.push(0x00); // empty probe array
        bytes.push(BLOCK_EXECUTION_DATA);
        push_u64(&mut bytes, 2);
        push_u16(&mut bytes, 6);
        bytes.extend_from_slice(&[0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80]);
        bytes.push(0x00); // empty probe array

        let file = parse(&bytes).unwrap();
        assert_eq!(file.classes[0].name, "a\0b");
        assert_eq!(file.classes[1].name, "😀");
    }

    #[test]
    fn invalid_modified_utf8_becomes_replacement_characters() {
        let mut bytes = header();
        bytes.push(BLOCK_EXECUTION_DATA);
        push_u64(&mut bytes, 1);
        push_u16(&mut bytes, 4);
        bytes.extend_from_slice(&[0xFF, 0xC3, 0xE0, 0x80]);
        bytes.push(0x00); // empty probe array

        let file = parse(&bytes).expect("invalid text is not a block error");
        assert_eq!(file.classes[0].name, "\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}");
    }

    #[test]
    fn empty_input_is_lenient_but_strict_needs_a_header() {
        assert_eq!(
            parse(&[]).unwrap_err().kind,
            ExecErrorKind::MissingHeader
        );
        let parsed = parse_lenient(&[]);
        assert!(parsed.problems.is_empty());
        assert!(parsed.file.is_empty());
        assert_eq!(parsed.file.version, 0);
    }

    #[test]
    fn wrong_magic_is_rejected() {
        let bytes = [BLOCK_HEADER, 0x12, 0x34, 0x10, 0x07];
        assert_eq!(
            parse(&bytes).unwrap_err().kind,
            ExecErrorKind::BadMagic(0x1234)
        );
        let parsed = parse_lenient(&bytes);
        assert_eq!(
            parsed.problems[0].kind,
            ExecErrorKind::BadMagic(0x1234)
        );
        assert!(parsed.file.is_empty());
    }

    #[test]
    fn unsupported_version_strict_rejects_lenient_keeps_data() {
        let mut bytes = vec![BLOCK_HEADER, 0xC0, 0xC0, 0x99, 0x99];
        push_class(&mut bytes, 5, "A", &[true]);

        assert_eq!(
            parse(&bytes).unwrap_err().kind,
            ExecErrorKind::UnsupportedVersion(0x9999)
        );
        let parsed = parse_lenient(&bytes);
        assert_eq!(parsed.file.version, 0x9999);
        assert_eq!(parsed.file.classes.len(), 1);
        assert_eq!(
            parsed.problems[0].kind,
            ExecErrorKind::UnsupportedVersion(0x9999)
        );
    }

    #[test]
    fn unknown_block_stops_with_a_problem() {
        let mut bytes = header();
        push_class(&mut bytes, 1, "A", &[true]);
        let offset = bytes.len();
        bytes.push(0x42);

        let parsed = parse_lenient(&bytes);
        assert_eq!(parsed.file.classes.len(), 1);
        assert_eq!(
            parsed.problems,
            vec![ExecError::at(offset, ExecErrorKind::UnknownBlock(0x42))]
        );
        assert!(parse(&bytes).is_err());
    }

    #[test]
    fn truncated_class_keeps_previous_blocks() {
        let mut bytes = header();
        push_class(&mut bytes, 1, "A", &[true, false]);
        // Second class: id and name arrive, the probe array does not.
        bytes.push(BLOCK_EXECUTION_DATA);
        push_u64(&mut bytes, 2);
        push_utf(&mut bytes, "B");

        let parsed = parse_lenient(&bytes);
        assert_eq!(parsed.file.classes.len(), 1);
        assert_eq!(parsed.file.classes[0].name, "A");
        assert_eq!(parsed.problems.len(), 1);
        assert_eq!(parsed.problems[0].kind, ExecErrorKind::Truncated);
        assert!(parse(&bytes).is_err());
    }

    #[test]
    fn every_prefix_keeps_only_complete_blocks() {
        let original = sample_file();
        let full = original.encode();
        for length in 0..=full.len() {
            let prefix = &full[..length];
            let _ = parse(prefix);
            let parsed = parse_lenient(prefix);
            for class in &parsed.file.classes {
                assert!(
                    original.classes.contains(class),
                    "prefix {length} produced a partial class"
                );
            }
            for session in &parsed.file.sessions {
                assert!(original.sessions.contains(session));
            }
        }
        assert!(parse(&full).is_ok());
    }

    #[test]
    fn absurd_probe_count_is_rejected_without_allocating() {
        let mut bytes = header();
        bytes.push(BLOCK_EXECUTION_DATA);
        push_u64(&mut bytes, 1);
        push_utf(&mut bytes, "A");
        bytes.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0x7F]); // 0x0FFF_FFFF probes

        let parsed = parse_lenient(&bytes);
        assert!(parsed.file.classes.is_empty());
        assert_eq!(parsed.problems.len(), 1);
        assert!(matches!(
            parsed.problems[0].kind,
            ExecErrorKind::ProbeOverflow { .. }
        ));
        assert!(parse(&bytes).is_err());
    }

    #[test]
    fn overlong_varint_is_invalid() {
        let mut bytes = header();
        bytes.push(BLOCK_EXECUTION_DATA);
        push_u64(&mut bytes, 1);
        push_utf(&mut bytes, "A");
        bytes.extend_from_slice(&[0x80, 0x80, 0x80, 0x80, 0x80]);

        let parsed = parse_lenient(&bytes);
        assert_eq!(parsed.problems[0].kind, ExecErrorKind::InvalidVarInt);
    }

    #[test]
    fn utf_length_beyond_input_is_truncated() {
        let mut bytes = header();
        bytes.push(BLOCK_SESSION_INFO);
        push_u16(&mut bytes, 100);
        bytes.extend_from_slice(b"abc");

        let parsed = parse_lenient(&bytes);
        assert!(parsed.file.sessions.is_empty());
        assert_eq!(parsed.problems[0].kind, ExecErrorKind::Truncated);
    }

    #[test]
    fn merging_ors_probes_and_extends_shorter_arrays() {
        let mut first = ExecFile::new();
        first
            .classes
            .push(ClassExecutionData::new(9, "A", vec![true, false, true]));
        let mut second = ExecFile::new();
        second.sessions.push(SessionInfo {
            id: "s2".to_string(),
            start_time_ms: 0,
            dump_time_ms: 1,
        });
        second
            .classes
            .push(ClassExecutionData::new(9, "A", vec![false, true, false, true]));

        first.merge(&second);
        assert_eq!(first.classes.len(), 1);
        assert_eq!(first.classes[0].probes, vec![true, true, true, true]);
        assert_eq!(first.sessions.len(), 1);
    }

    #[test]
    fn merging_same_id_different_names_keeps_entries() {
        let mut first = ExecFile::new();
        first.classes.push(ClassExecutionData::new(9, "A", vec![true]));
        let mut second = ExecFile::new();
        second.classes.push(ClassExecutionData::new(9, "B", vec![true]));

        first.merge(&second);
        assert_eq!(first.classes.len(), 2);
        assert_eq!(first.classes[0].name, "A");
        assert_eq!(first.classes[1].name, "B");
    }

    #[test]
    fn class_lookup_uses_last_entry_and_names_are_sorted() {
        let mut file = ExecFile::new();
        file.classes.push(ClassExecutionData::new(1, "b", vec![]));
        file.classes.push(ClassExecutionData::new(2, "a", vec![]));
        file.classes.push(ClassExecutionData::new(3, "b", vec![]));

        assert_eq!(file.class("b").unwrap().id, 3);
        assert_eq!(file.class_names(), vec!["a", "b"]);
        assert!(file.class("missing").is_none());
    }

    #[test]
    fn session_summary_and_duration() {
        let session = SessionInfo {
            id: "abc".to_string(),
            start_time_ms: 1_000,
            dump_time_ms: 2_500,
        };
        assert_eq!(session.duration_ms(), 1_500);
        assert!(session.summary().contains("abc"));
        assert!(session.summary().contains("1500 ms"));

        let inverted = SessionInfo {
            id: String::new(),
            start_time_ms: 50,
            dump_time_ms: 10,
        };
        assert_eq!(inverted.duration_ms(), 0);
        assert!(inverted.summary().contains("(unnamed)"));
    }

    #[test]
    fn totals_and_percentages() {
        let empty = ExecFile::new();
        assert_eq!(empty.percent_covered(), None);
        assert_eq!(empty.total_probes(), 0);
        assert_eq!(empty.covered_probes(), 0);

        let mut file = ExecFile::new();
        file.classes
            .push(ClassExecutionData::new(1, "A", vec![true, false]));
        file.classes.push(ClassExecutionData::new(2, "B", vec![true]));
        assert_eq!(file.total_probes(), 3);
        assert_eq!(file.covered_probes(), 2);
        let percent = file.percent_covered().expect("probes");
        assert!((percent - 66.666).abs() < 1.0);
        assert!(file.summary().contains("2 classes"));
        assert!(file.summary().contains("2/3 probes covered"));

        assert_eq!(
            ClassExecutionData::new(1, "A", Vec::new()).percent_covered(),
            None
        );
        assert_eq!(
            ClassExecutionData::new(1, "A", vec![true, true]).percent_covered(),
            Some(100.0)
        );
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        for byte in 0..=255u8 {
            let _ = parse(&[byte]);
            let _ = parse_lenient(&[byte]);
        }
        let mut state = 0x1234_5678_9ABC_DEF0u64;
        for _ in 0..256 {
            let mut buffer = Vec::with_capacity(64);
            for _ in 0..64 {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                buffer.push((state >> 33) as u8);
            }
            let _ = parse(&buffer);
            let _ = parse_lenient(&buffer);
        }
    }

    #[test]
    fn byte_mutations_never_panic() {
        let full = sample_file().encode();
        for index in 0..full.len() {
            for value in [0x00u8, 0x7F, 0x80, 0xFF] {
                let mut mutated = full.clone();
                mutated[index] = value;
                let _ = parse(&mutated);
                let _ = parse_lenient(&mutated);
            }
        }
    }

    #[test]
    fn encode_truncates_names_past_the_u16_limit() {
        let name = "x".repeat(70_000);
        let file = ExecFile {
            classes: vec![ClassExecutionData::new(1, name, Vec::new())],
            ..ExecFile::default()
        };
        let encoded = file.encode();
        let parsed = parse(&encoded).expect("truncated name is still valid");
        assert_eq!(parsed.classes[0].name.len(), u16::MAX as usize);
    }

    #[test]
    fn version_zero_encodes_as_current_format() {
        let file = ExecFile::default();
        let encoded = file.encode();
        assert_eq!(&encoded[..5], &[BLOCK_HEADER, 0xC0, 0xC0, 0x10, 0x07]);
        assert_eq!(parse(&encoded).unwrap().version, FORMAT_VERSION);
    }
}
