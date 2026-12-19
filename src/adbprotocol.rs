//! ADB smart-socket wire protocol codec.
//!
//! The IDE never talks to a device directly: it connects to the local adb
//! server and exchanges length-prefixed messages over that socket, and the
//! server relays them to the device. This module encodes and decodes those
//! messages plus the binary `sync:` sub-protocol used for file transfer.
//!
//! # Smart socket
//!
//! A request is the service string prefixed with its length as four hex
//! digits (lowercase when adb writes it, any case when parsed):
//!
//! ```text
//! 000chost:version
//! 001chost:transport:emulator-5554
//! 0016shell:pm list packages
//! ```
//!
//! The server answers with `OKAY` or `FAIL`; a failure carries its own
//! length-prefixed message:
//!
//! ```text
//! OKAY
//! FAIL0020device 'emulator-5554' not found
//! ```
//!
//! Some host services follow `OKAY` with a length-prefixed payload
//! (`host:devices`, `host:features`) or with four hex digits of payload
//! (`host:version`, `0029` for server version 41). After
//! `host:transport:<serial>` succeeds the same socket speaks device services
//! (`shell:`, `exec:`, `sync:`).
//!
//! # Sync sub-protocol
//!
//! `sync:` switches the connection to binary messages: a four-byte ASCII id,
//! a `u32` payload length in little-endian order, then the payload.
//!
//! ```text
//! [ id: 4 ASCII ][ length: u32 LE ][ payload ... ]
//!
//! STAT <path>          -> STAT <mode,size,mtime: u32 LE each>
//! LIST <path>          -> DENT <mode,size,mtime,name-len,name> ... DONE
//! SEND <path,mode>     -> DATA <chunk> ... DONE -> OKAY | FAIL <message>
//! RECV <path>          -> DATA <chunk> ... DONE
//! QUIT
//! ```
//!
//! `DATA` chunks are capped at [`SYNC_DATA_MAX`]. Everything arrives from a
//! socket and is therefore untrusted: decoders report short input as
//! `Ok(None)` and malformed input as `Err`, but never panic.
//!
//! The module is std-only and has no crate-internal dependencies, so it can be
//! compiled and tested on its own:
//!
//! ```text
//! rustc --edition 2021 --test src\adbprotocol.rs -o %TEMP%\adbprotocol_tests.exe
//! ```

/// Largest payload the adb transport accepts in one message.
///
/// Requests are further limited by their four hex digit length prefix
/// (65535 bytes); sync messages carry a full `u32` length and are checked
/// against this bound so a hostile peer cannot declare a huge allocation.
pub const MAX_MESSAGE: usize = 1024 * 1024;

/// Largest `DATA` chunk in the sync sub-protocol (`SYNC_DATA_MAX` in adb).
pub const SYNC_DATA_MAX: usize = 64 * 1024;

// ---------------------------------------------------------------------------
// Smart socket
// ---------------------------------------------------------------------------

/// A server status reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// The service is available; payload may follow.
    Okay,
    /// The service was refused; the message is adb's explanation.
    Fail(String),
}

/// Encode a service request: four hex digits of length, then the service.
///
/// The service must be non-empty ASCII without a NUL byte, and at most
/// 65535 bytes long because the length prefix is exactly four hex digits.
pub fn encode_request(service: &str) -> Result<Vec<u8>, String> {
    if service.is_empty() {
        return Err("service is empty".to_string());
    }
    if !service.is_ascii() {
        return Err("service is not ASCII".to_string());
    }
    if service.contains('\0') {
        return Err("service contains NUL".to_string());
    }
    if service.len() > 0xFFFF {
        return Err(format!(
            "service is {} bytes, the length prefix holds at most 65535",
            service.len()
        ));
    }

    let mut out = Vec::with_capacity(4 + service.len());
    out.extend_from_slice(format!("{:04x}", service.len()).as_bytes());
    out.extend_from_slice(service.as_bytes());
    Ok(out)
}

/// Decode one request frame, returning the service and the bytes consumed.
///
/// `Ok(None)` means the buffer does not hold a complete frame yet; a length
/// that is not hex, a non-ASCII service or a NUL byte is an error.
pub fn decode_request(bytes: &[u8]) -> Result<Option<(String, usize)>, String> {
    if bytes.len() < 4 {
        return Ok(None);
    }
    let len = parse_hex4(bytes).ok_or_else(|| "request length is not hex".to_string())?;
    let end = 4 + len;
    if bytes.len() < end {
        return Ok(None);
    }

    let service = &bytes[4..end];
    if !service.is_ascii() {
        return Err("request service is not ASCII".to_string());
    }
    if service.contains(&0) {
        return Err("request service contains NUL".to_string());
    }
    let service = std::str::from_utf8(service)
        .map_err(|err| format!("request service is not UTF-8: {err}"))?
        .to_string();
    Ok(Some((service, end)))
}

/// Decode one server reply.
///
/// `Ok(None)` means more bytes are needed. `OKAY` consumes four bytes;
/// `FAIL` consumes its own length-prefixed message too.
pub fn decode_reply(bytes: &[u8]) -> Result<Option<(Reply, usize)>, String> {
    if bytes.len() < 4 {
        return Ok(None);
    }
    if &bytes[..4] == b"OKAY" {
        return Ok(Some((Reply::Okay, 4)));
    }
    if &bytes[..4] != b"FAIL" {
        return Err(format!(
            "unexpected reply status: {:?}",
            String::from_utf8_lossy(&bytes[..4])
        ));
    }

    if bytes.len() < 8 {
        return Ok(None);
    }
    let len = parse_hex4(&bytes[4..]).ok_or_else(|| "failure length is not hex".to_string())?;
    let end = 8 + len;
    if bytes.len() < end {
        return Ok(None);
    }
    // The message is human text; a stray byte must not lose the whole reply.
    let message = String::from_utf8_lossy(&bytes[8..end]).into_owned();
    Ok(Some((Reply::Fail(message), end)))
}

/// Decode a length-prefixed payload that follows `OKAY`.
///
/// Used by `host:devices`, `host:devices-l`, `host:features` and the
/// `host:track-devices` stream. The payload is returned raw: the caller
/// decides whether it is UTF-8 text or binary. `Ok(None)` means more bytes
/// are needed.
pub fn decode_payload(bytes: &[u8]) -> Result<Option<(Vec<u8>, usize)>, String> {
    if bytes.len() < 4 {
        return Ok(None);
    }
    let len = parse_hex4(bytes).ok_or_else(|| "payload length is not hex".to_string())?;
    let end = 4 + len;
    if bytes.len() < end {
        return Ok(None);
    }
    Ok(Some((bytes[4..end].to_vec(), end)))
}

/// Decode the four hex digits that `host:version` returns.
///
/// The value is the adb server version, not a string length; `0029` is 41.
/// Returns `None` for short or non-hex input.
pub fn decode_hex_value(bytes: &[u8]) -> Option<(u32, usize)> {
    if bytes.len() < 4 {
        return None;
    }
    let mut value: u32 = 0;
    for &byte in &bytes[..4] {
        let digit = (byte as char).to_digit(16)?;
        value = value.checked_mul(16)?.checked_add(digit)?;
    }
    Some((value, 4))
}

/// `host:version`: ask the server for its protocol version.
pub fn version_service() -> &'static str {
    "host:version"
}

/// `host:devices` or `host:devices-l`: list attached transports.
pub fn devices_service(long: bool) -> &'static str {
    if long {
        "host:devices-l"
    } else {
        "host:devices"
    }
}

/// `host:features`: ask what the server supports.
pub fn features_service() -> &'static str {
    "host:features"
}

/// `host:transport-any`: pick the only attached device.
pub fn transport_any_service() -> &'static str {
    "host:transport-any"
}

/// `host:transport:<serial>`: select a device for the following services.
pub fn transport_service(serial: &str) -> String {
    format!("host:transport:{serial}")
}

/// `shell:<command>`: run a command through the device shell.
///
/// Output is text with `\n` line endings; use [`exec_service`] when the
/// output is binary.
pub fn shell_service(command: &str) -> String {
    format!("shell:{command}")
}

/// `exec:<command>`: run a command with raw (binary-safe) output.
pub fn exec_service(command: &str) -> String {
    format!("exec:{command}")
}

/// `sync:`: switch to the file-transfer sub-protocol.
pub fn sync_service() -> &'static str {
    "sync:"
}

/// `host:connect:<address>`: attach a wireless device at `host:port`.
pub fn connect_service(address: &str) -> String {
    format!("host:connect:{address}")
}

/// `host:disconnect:<address>`: detach a wireless device.
pub fn disconnect_service(address: &str) -> String {
    format!("host:disconnect:{address}")
}

/// `host:list-forward`: list active forward rules.
pub fn forward_list_service() -> &'static str {
    "host:list-forward"
}

/// The two requests that run a shell command on a device: transport first,
/// then the shell service on the same socket.
pub fn shell_sequence(serial: &str, command: &str) -> Vec<String> {
    vec![transport_service(serial), shell_service(command)]
}

// ---------------------------------------------------------------------------
// Sync sub-protocol
// ---------------------------------------------------------------------------

/// A sync message id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncId {
    /// Request a file's metadata; the reply is [`SyncId::Stat`].
    Stat,
    /// Request a directory listing; replies are [`SyncId::Dent`] then [`SyncId::Done`].
    List,
    /// Push a file; followed by [`SyncId::Data`] chunks, [`SyncId::Done`],
    /// then [`SyncId::Okay`] or [`SyncId::Fail`].
    Send,
    /// Pull a file; the reply is [`SyncId::Data`] chunks then [`SyncId::Done`].
    Recv,
    /// End of a stream.
    Done,
    /// Success reply.
    Okay,
    /// Failure reply; the payload is the error message.
    Fail,
    /// A chunk of file content.
    Data,
    /// Close the sync session.
    Quit,
    /// One directory entry, reply-only (name length plus name).
    Dent,
}

impl SyncId {
    /// The four ASCII bytes of the id.
    pub fn as_str(self) -> &'static str {
        match self {
            SyncId::Stat => "STAT",
            SyncId::List => "LIST",
            SyncId::Send => "SEND",
            SyncId::Recv => "RECV",
            SyncId::Done => "DONE",
            SyncId::Okay => "OKAY",
            SyncId::Fail => "FAIL",
            SyncId::Data => "DATA",
            SyncId::Quit => "QUIT",
            SyncId::Dent => "DENT",
        }
    }

    /// Parse the four ASCII bytes of an id; `None` when unknown.
    pub fn from_bytes(bytes: &[u8]) -> Option<SyncId> {
        if bytes == b"STAT" {
            Some(SyncId::Stat)
        } else if bytes == b"LIST" {
            Some(SyncId::List)
        } else if bytes == b"SEND" {
            Some(SyncId::Send)
        } else if bytes == b"RECV" {
            Some(SyncId::Recv)
        } else if bytes == b"DONE" {
            Some(SyncId::Done)
        } else if bytes == b"OKAY" {
            Some(SyncId::Okay)
        } else if bytes == b"FAIL" {
            Some(SyncId::Fail)
        } else if bytes == b"DATA" {
            Some(SyncId::Data)
        } else if bytes == b"QUIT" {
            Some(SyncId::Quit)
        } else if bytes == b"DENT" {
            Some(SyncId::Dent)
        } else {
            None
        }
    }
}

/// One decoded sync message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncMessage {
    pub id: SyncId,
    pub payload: Vec<u8>,
}

/// Encode a sync message: id, little-endian length, payload.
///
/// [`SyncId::Data`] payloads are capped at [`SYNC_DATA_MAX`]; every message is
/// capped at [`MAX_MESSAGE`].
pub fn encode_sync(id: SyncId, payload: &[u8]) -> Result<Vec<u8>, String> {
    let limit = if id == SyncId::Data {
        SYNC_DATA_MAX
    } else {
        MAX_MESSAGE
    };
    if payload.len() > limit {
        return Err(format!(
            "{} payload is {} bytes, the limit is {}",
            id.as_str(),
            payload.len(),
            limit
        ));
    }
    Ok(sync_frame(id, payload))
}

/// Decode one sync message.
///
/// `Ok(None)` means more bytes are needed. An unknown id or a declared length
/// beyond [`MAX_MESSAGE`] is an error.
pub fn decode_sync(bytes: &[u8]) -> Result<Option<(SyncMessage, usize)>, String> {
    if bytes.len() < 8 {
        return Ok(None);
    }
    let id = SyncId::from_bytes(&bytes[..4]).ok_or_else(|| {
        format!(
            "unknown sync id: {:?}",
            String::from_utf8_lossy(&bytes[..4])
        )
    })?;
    let len = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    if len > MAX_MESSAGE {
        return Err(format!("sync payload is {len} bytes, over the limit"));
    }
    let end = 8 + len;
    if bytes.len() < end {
        return Ok(None);
    }
    Ok(Some((
        SyncMessage {
            id,
            payload: bytes[8..end].to_vec(),
        },
        end,
    )))
}

/// Build a `STAT <path>` request.
pub fn stat_request(path: &str) -> Result<Vec<u8>, String> {
    validate_path(path)?;
    encode_sync(SyncId::Stat, path.as_bytes())
}

/// Build a `LIST <path>` request.
pub fn list_request(path: &str) -> Result<Vec<u8>, String> {
    validate_path(path)?;
    encode_sync(SyncId::List, path.as_bytes())
}

/// Build a `SEND <path,mode>` request.
///
/// `mode` is the Unix file mode as adb expects it: a decimal number in the
/// payload, for example `420` for `0644`.
pub fn send_request(path: &str, mode: u32) -> Result<Vec<u8>, String> {
    validate_path(path)?;
    let payload = format!("{path},{mode}");
    encode_sync(SyncId::Send, payload.as_bytes())
}

/// Build a `RECV <path>` request.
pub fn recv_request(path: &str) -> Result<Vec<u8>, String> {
    validate_path(path)?;
    encode_sync(SyncId::Recv, path.as_bytes())
}

/// Build a `DATA <chunk>` message, capped at [`SYNC_DATA_MAX`].
pub fn data_message(chunk: &[u8]) -> Result<Vec<u8>, String> {
    encode_sync(SyncId::Data, chunk)
}

/// Build an empty `DONE` message.
pub fn done_message() -> Vec<u8> {
    sync_frame(SyncId::Done, &[])
}

/// Build an empty `QUIT` message.
pub fn quit_message() -> Vec<u8> {
    sync_frame(SyncId::Quit, &[])
}

/// File metadata from a `STAT` reply or a `DENT` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStat {
    /// Unix mode including the file type bits.
    pub mode: u32,
    /// Size in bytes.
    pub size: u32,
    /// Modification time, seconds since the Unix epoch.
    pub mtime: u32,
}

/// One directory entry from a `DENT` reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub stat: FileStat,
    pub name: String,
}

/// Decode the 12-byte `STAT` payload; `None` when it is short.
pub fn decode_stat(payload: &[u8]) -> Option<FileStat> {
    Some(FileStat {
        mode: read_u32_le(payload, 0)?,
        size: read_u32_le(payload, 4)?,
        mtime: read_u32_le(payload, 8)?,
    })
}

/// Read a little-endian `u32` at `offset`; `None` when it is out of bounds.
fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let slice = bytes.get(offset..end)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Decode a `DENT` payload: 12 stat bytes, a `u32` name length, then the name.
///
/// The name is raw device bytes; invalid UTF-8 is replaced rather than
/// dropping the entry. `None` when the fixed part or the declared name is
/// missing.
pub fn decode_dent(payload: &[u8]) -> Option<DirEntry> {
    if payload.len() < 16 {
        return None;
    }
    let stat = decode_stat(payload)?;
    let name_len = read_u32_le(payload, 12)? as usize;
    let end = 16usize.checked_add(name_len)?;
    let name = payload.get(16..end)?;
    Some(DirEntry {
        stat,
        name: String::from_utf8_lossy(name).into_owned(),
    })
}

/// Validate a device path before it is embedded in a sync request.
fn validate_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("path is empty".to_string());
    }
    if path.contains('\0') {
        return Err("path contains NUL".to_string());
    }
    Ok(())
}

/// A sync frame; lengths of the fixed header are always small enough here.
fn sync_frame(id: SyncId, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(id.as_str().as_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

// ---------------------------------------------------------------------------
// Incremental reader
// ---------------------------------------------------------------------------

/// Buffers socket bytes until whole frames are available.
///
/// A socket delivers arbitrary chunks, so a frame can arrive split or
/// several frames at once. Feeding every chunk into the reader and pulling
/// complete frames out keeps that state in one place.
#[derive(Debug, Default)]
pub struct FrameReader {
    buffer: Vec<u8>,
}

impl FrameReader {
    /// An empty reader.
    pub fn new() -> Self {
        Self::default()
    }

    /// Append bytes received from the socket.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    /// Bytes held for the next frame.
    pub fn buffered(&self) -> usize {
        self.buffer.len()
    }

    /// Drop every buffered byte.
    pub fn clear(&mut self) {
        self.buffer.clear();
    }

    /// Take the next complete request, if one is buffered.
    pub fn next_request(&mut self) -> Result<Option<String>, String> {
        match decode_request(&self.buffer)? {
            Some((service, used)) => {
                self.buffer.drain(..used);
                Ok(Some(service))
            }
            None => Ok(None),
        }
    }

    /// Take the next complete reply, if one is buffered.
    pub fn next_reply(&mut self) -> Result<Option<Reply>, String> {
        match decode_reply(&self.buffer)? {
            Some((reply, used)) => {
                self.buffer.drain(..used);
                Ok(Some(reply))
            }
            None => Ok(None),
        }
    }

    /// Take the next complete length-prefixed payload, if one is buffered.
    pub fn next_payload(&mut self) -> Result<Option<Vec<u8>>, String> {
        match decode_payload(&self.buffer)? {
            Some((payload, used)) => {
                self.buffer.drain(..used);
                Ok(Some(payload))
            }
            None => Ok(None),
        }
    }

    /// Take the next complete sync message, if one is buffered.
    pub fn next_sync(&mut self) -> Result<Option<SyncMessage>, String> {
        match decode_sync(&self.buffer)? {
            Some((message, used)) => {
                self.buffer.drain(..used);
                Ok(Some(message))
            }
            None => Ok(None),
        }
    }
}

/// Parse exactly four ASCII hex digits at the start of `bytes`.
fn parse_hex4(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 4 {
        return None;
    }
    let mut value = 0usize;
    for &byte in &bytes[..4] {
        let digit = (byte as char).to_digit(16)?;
        value = value * 16 + digit as usize;
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(service: &str) -> Vec<u8> {
        encode_request(service).unwrap()
    }

    #[test]
    fn encodes_a_host_service() {
        assert_eq!(request("host:version"), b"000chost:version".to_vec());
        assert_eq!(request("host:devices"), b"000chost:devices".to_vec());
    }

    #[test]
    fn encodes_a_shell_service() {
        assert_eq!(
            request("shell:pm list packages"),
            b"0016shell:pm list packages".to_vec()
        );
    }

    #[test]
    fn rejects_empty_service() {
        assert!(encode_request("").is_err());
    }

    #[test]
    fn rejects_non_ascii_service() {
        assert!(encode_request("shell:echo olá").is_err());
    }

    #[test]
    fn rejects_nul_in_service() {
        assert!(encode_request("shell:a\0b").is_err());
    }

    #[test]
    fn rejects_service_longer_than_hex_length() {
        let service = "a".repeat(0xFFFF + 1);
        assert!(encode_request(&service).is_err());
        // The exact limit is still accepted.
        let service = "a".repeat(0xFFFF);
        assert_eq!(encode_request(&service).unwrap().len(), 4 + 0xFFFF);
    }

    #[test]
    fn decodes_a_request_roundtrip() {
        let frame = request("host:transport:emulator-5554");
        let (service, used) = decode_request(&frame).unwrap().unwrap();
        assert_eq!(service, "host:transport:emulator-5554");
        assert_eq!(used, frame.len());
    }

    #[test]
    fn decode_request_needs_more_bytes() {
        assert_eq!(decode_request(b"").unwrap(), None);
        assert_eq!(decode_request(b"000").unwrap(), None);
        assert_eq!(decode_request(b"000c").unwrap(), None);
        assert_eq!(decode_request(b"000chost:vers").unwrap(), None);
    }

    #[test]
    fn decode_request_rejects_bad_hex() {
        assert!(decode_request(b"zzzzhost:version").is_err());
        assert!(decode_request(b"00 0host:version").is_err());
    }

    #[test]
    fn decode_request_rejects_non_ascii_payload() {
        assert!(decode_request(b"0004sh\xc3\xa9").is_err());
        // Raw high bytes, not valid UTF-8 text.
        assert!(decode_request(&[b'0', b'0', b'0', b'2', 0xff, 0xfe]).is_err());
    }

    #[test]
    fn decode_request_rejects_nul_payload() {
        assert!(decode_request(b"0005a\0bcd").is_err());
    }

    #[test]
    fn decode_request_reports_consumed() {
        let mut bytes = request("sync:");
        bytes.extend_from_slice(b"trailing");
        let (service, used) = decode_request(&bytes).unwrap().unwrap();
        assert_eq!(service, "sync:");
        assert_eq!(used, 9);
    }

    #[test]
    fn decodes_okay() {
        assert_eq!(
            decode_reply(b"OKAY").unwrap(),
            Some((Reply::Okay, 4))
        );
    }

    #[test]
    fn decodes_fail_with_message() {
        let bytes = b"FAIL0020device 'emulator-5554' not found";
        let (reply, used) = decode_reply(bytes).unwrap().unwrap();
        assert_eq!(
            reply,
            Reply::Fail("device 'emulator-5554' not found".to_string())
        );
        assert_eq!(used, bytes.len());
    }

    #[test]
    fn decode_reply_is_incremental() {
        assert_eq!(decode_reply(b"").unwrap(), None);
        assert_eq!(decode_reply(b"OKA").unwrap(), None);
        assert_eq!(decode_reply(b"FAIL").unwrap(), None);
        assert_eq!(decode_reply(b"FAIL0005").unwrap(), None);
        assert_eq!(decode_reply(b"FAIL0005err").unwrap(), None);
    }

    #[test]
    fn decode_reply_rejects_unknown_status() {
        assert!(decode_reply(b"NOPE").is_err());
        assert!(decode_reply(b"okay").is_err());
    }

    #[test]
    fn decode_reply_rejects_bad_fail_length() {
        assert!(decode_reply(b"FAILzzzz").is_err());
    }

    #[test]
    fn decode_reply_keeps_lossy_text() {
        let (reply, _) = decode_reply(b"FAIL0004a\xffbc").unwrap().unwrap();
        // The invalid byte is replaced, the rest of the message survives.
        assert_eq!(reply, Reply::Fail("a\u{fffd}bc".to_string()));
    }

    #[test]
    fn decodes_length_prefixed_payload() {
        let devices = b"emulator-5554\tdevice\nR58M12345\tdevice\n";
        let mut bytes = format!("{:04x}", devices.len()).into_bytes();
        bytes.extend_from_slice(devices);
        let (payload, used) = decode_payload(&bytes).unwrap().unwrap();
        assert_eq!(payload, devices.to_vec());
        assert_eq!(used, bytes.len());
    }

    #[test]
    fn decode_payload_is_incremental() {
        assert_eq!(decode_payload(b"").unwrap(), None);
        assert_eq!(decode_payload(b"0004ab").unwrap(), None);
    }

    #[test]
    fn decode_payload_rejects_bad_hex() {
        assert!(decode_payload(b"00g0").is_err());
    }

    #[test]
    fn decodes_hex_version() {
        assert_eq!(decode_hex_value(b"0029"), Some((41, 4)));
        assert_eq!(decode_hex_value(b"FFFFtrailing"), Some((0xFFFF, 4)));
        assert_eq!(decode_hex_value(b"0001"), Some((1, 4)));
    }

    #[test]
    fn decode_hex_value_rejects_short_or_invalid() {
        assert_eq!(decode_hex_value(b""), None);
        assert_eq!(decode_hex_value(b"00"), None);
        assert_eq!(decode_hex_value(b"00zz"), None);
        assert_eq!(decode_hex_value(b"00 1"), None);
    }

    #[test]
    fn service_builders() {
        assert_eq!(version_service(), "host:version");
        assert_eq!(devices_service(false), "host:devices");
        assert_eq!(devices_service(true), "host:devices-l");
        assert_eq!(features_service(), "host:features");
        assert_eq!(transport_any_service(), "host:transport-any");
        assert_eq!(
            transport_service("emulator-5554"),
            "host:transport:emulator-5554"
        );
        assert_eq!(shell_service("input keyevent 3"), "shell:input keyevent 3");
        assert_eq!(
            exec_service("cmd package list packages"),
            "exec:cmd package list packages"
        );
        assert_eq!(sync_service(), "sync:");
        assert_eq!(connect_service("192.168.1.5:5555"), "host:connect:192.168.1.5:5555");
        assert_eq!(
            disconnect_service("192.168.1.5:5555"),
            "host:disconnect:192.168.1.5:5555"
        );
        assert_eq!(forward_list_service(), "host:list-forward");
    }

    #[test]
    fn shell_sequence_transports_first() {
        assert_eq!(
            shell_sequence("emulator-5554", "getprop"),
            vec![
                "host:transport:emulator-5554".to_string(),
                "shell:getprop".to_string()
            ]
        );
        for service in shell_sequence("emulator-5554", "getprop") {
            assert!(encode_request(&service).is_ok());
        }
    }

    #[test]
    fn encodes_sync_id_and_length() {
        let frame = done_message();
        assert_eq!(&frame[..4], &b"DONE"[..]);
        assert_eq!(&frame[4..8], &0u32.to_le_bytes());
        assert_eq!(frame.len(), 8);

        let frame = quit_message();
        assert_eq!(&frame[..4], &b"QUIT"[..]);
        assert_eq!(frame.len(), 8);
    }

    #[test]
    fn send_request_carries_path_and_decimal_mode() {
        let frame = send_request("/sdcard/Download/a b.txt", 0o644).unwrap();
        let payload = b"/sdcard/Download/a b.txt,420";
        assert_eq!(&frame[..4], &b"SEND"[..]);
        let len = u32::from_le_bytes(frame[4..8].try_into().unwrap());
        assert_eq!(len as usize, payload.len());
        assert_eq!(&frame[8..], payload);
    }

    #[test]
    fn data_message_enforces_the_chunk_cap() {
        assert!(data_message(&vec![0u8; SYNC_DATA_MAX]).is_ok());
        assert!(data_message(&vec![0u8; SYNC_DATA_MAX + 1]).is_err());
    }

    #[test]
    fn decode_sync_roundtrip() {
        let frame = stat_request("/data/local/tmp/a.txt").unwrap();
        let (message, used) = decode_sync(&frame).unwrap().unwrap();
        assert_eq!(message.id, SyncId::Stat);
        assert_eq!(message.payload, b"/data/local/tmp/a.txt".to_vec());
        assert_eq!(used, frame.len());

        let frame = data_message(&[1, 2, 3, 4]).unwrap();
        let (message, _) = decode_sync(&frame).unwrap().unwrap();
        assert_eq!(message.id, SyncId::Data);
        assert_eq!(message.payload, vec![1, 2, 3, 4]);
    }

    #[test]
    fn decode_sync_is_incremental() {
        let frame = list_request("/sdcard").unwrap();
        for len in 0..frame.len() {
            assert_eq!(decode_sync(&frame[..len]).unwrap(), None);
        }
        assert!(decode_sync(&frame).unwrap().is_some());
    }

    #[test]
    fn decode_sync_rejects_unknown_id() {
        assert!(decode_sync(b"BOGU\0\0\0\0").is_err());
    }

    #[test]
    fn decode_sync_rejects_oversized_length() {
        let mut frame = b"DATA".to_vec();
        frame.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_sync(&frame).is_err());
    }

    #[test]
    fn decodes_stat_payload() {
        let mut payload = Vec::new();
        payload.extend_from_slice(&0o100644u32.to_le_bytes());
        payload.extend_from_slice(&1234u32.to_le_bytes());
        payload.extend_from_slice(&1_700_000_000u32.to_le_bytes());
        let stat = decode_stat(&payload).unwrap();
        assert_eq!(stat.mode, 0o100644);
        assert_eq!(stat.size, 1234);
        assert_eq!(stat.mtime, 1_700_000_000);
        // Extra bytes belong to the next field or message and are ignored.
        payload.push(0xaa);
        assert_eq!(decode_stat(&payload).unwrap(), stat);
    }

    #[test]
    fn decodes_dent_payload() {
        let name = b"Download";
        let mut payload = Vec::new();
        payload.extend_from_slice(&0o040755u32.to_le_bytes());
        payload.extend_from_slice(&4096u32.to_le_bytes());
        payload.extend_from_slice(&1_600_000_000u32.to_le_bytes());
        payload.extend_from_slice(&(name.len() as u32).to_le_bytes());
        payload.extend_from_slice(name);
        let entry = decode_dent(&payload).unwrap();
        assert_eq!(entry.name, "Download");
        assert_eq!(entry.stat.size, 4096);
        assert_eq!(entry.stat.mode, 0o040755);
    }

    #[test]
    fn decode_dent_rejects_truncated_name() {
        let mut payload = vec![0u8; 16];
        // Declares 32 name bytes but carries none.
        payload[12..16].copy_from_slice(&32u32.to_le_bytes());
        assert_eq!(decode_dent(&payload), None);
        // A name length that would overflow is rejected too.
        payload[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(decode_dent(&payload), None);
        // The fixed part alone is not enough.
        assert_eq!(decode_dent(&[0u8; 12]), None);
    }

    #[test]
    fn rejects_requests_with_empty_path() {
        assert!(stat_request("").is_err());
        assert!(list_request("").is_err());
        assert!(send_request("", 0o644).is_err());
        assert!(recv_request("").is_err());
        assert!(send_request("a\0b", 0o644).is_err());
        assert!(stat_request("/sdcard").is_ok());
    }

    #[test]
    fn frame_reader_reassembles_split_replies() {
        let mut reader = FrameReader::new();
        reader.feed(b"OKAYFAIL0005");
        assert_eq!(reader.next_reply().unwrap(), Some(Reply::Okay));
        assert_eq!(reader.next_reply().unwrap(), None);
        reader.feed(b"error");
        assert_eq!(
            reader.next_reply().unwrap(),
            Some(Reply::Fail("error".to_string()))
        );
        assert_eq!(reader.next_reply().unwrap(), None);
        assert_eq!(reader.buffered(), 0);
    }

    #[test]
    fn frame_reader_reassembles_split_payloads() {
        let devices = b"emulator-5554\tdevice\n";
        let mut frame = format!("{:04x}", devices.len()).into_bytes();
        frame.extend_from_slice(devices);
        let mut reader = FrameReader::new();
        for byte in &frame {
            reader.feed(&[*byte]);
            let _ = reader.next_payload().unwrap();
        }
        // The byte-at-a-time loop consumed the payload on the last byte.
        assert_eq!(reader.buffered(), 0);
        reader.clear();
        reader.feed(&frame);
        assert_eq!(reader.next_payload().unwrap(), Some(devices.to_vec()));
    }

    #[test]
    fn frame_reader_reassembles_split_sync() {
        let frame = data_message(&[9, 8, 7]).unwrap();
        let mut reader = FrameReader::new();
        reader.feed(&frame[..5]);
        assert_eq!(reader.next_sync().unwrap(), None);
        reader.feed(&frame[5..]);
        let message = reader.next_sync().unwrap().unwrap();
        assert_eq!(message.id, SyncId::Data);
        assert_eq!(message.payload, vec![9, 8, 7]);
    }

    #[test]
    fn frame_reader_handles_requests() {
        let mut reader = FrameReader::new();
        reader.feed(b"000chost:ver");
        assert_eq!(reader.next_request().unwrap(), None);
        reader.feed(b"sion");
        assert_eq!(
            reader.next_request().unwrap(),
            Some("host:version".to_string())
        );
        assert_eq!(reader.buffered(), 0);
    }

    #[test]
    fn malformed_input_never_panics() {
        let mut samples: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"0000".to_vec(),
            b"ffff".to_vec(),
            b"zzzz".to_vec(),
            b"OKAY".to_vec(),
            b"FAIL".to_vec(),
            b"FAILffff".to_vec(),
            b"SEND".to_vec(),
            b"DATAffffffff".to_vec(),
            b"DENT\0\0\0\0".to_vec(),
            vec![0x00, 0xff, 0x80, 0x7f],
        ];
        // Deterministic pseudo-random byte soup, lengths 0..40.
        let mut state: u32 = 0x1234_5678;
        for _ in 0..64 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let len = (state % 40) as usize;
            let mut sample = Vec::with_capacity(len);
            for _ in 0..len {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                sample.push((state >> 24) as u8);
            }
            samples.push(sample);
        }

        for sample in &samples {
            let _ = decode_request(sample);
            let _ = decode_reply(sample);
            let _ = decode_payload(sample);
            let _ = decode_hex_value(sample);
            let _ = decode_sync(sample);
            let _ = decode_stat(sample);
            let _ = decode_dent(sample);

            let mut reader = FrameReader::new();
            reader.feed(sample);
            let _ = reader.next_request();
            let _ = reader.next_reply();
            let _ = reader.next_payload();
            let _ = reader.next_sync();
        }

        // Every prefix of a valid frame must also be handled without panicking.
        let frame = send_request("/sdcard/x", 0o755).unwrap();
        for len in 0..=frame.len() {
            let _ = decode_sync(&frame[..len]);
            let _ = decode_request(&frame[..len]);
            let _ = decode_reply(&frame[..len]);
            let _ = decode_payload(&frame[..len]);
        }
    }
}
