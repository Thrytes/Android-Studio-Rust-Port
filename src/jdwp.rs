//! JDWP (Java Debug Wire Protocol) packet codec.
//!
//! The debugger reaches the app's JVM through `adb forward tcp:<port>
//! jdwp:<pid>`. This module only encodes and decodes packets and their
//! primitive values; the session logic lives in the debugger module.

pub const HANDSHAKE: &[u8] = b"JDWP-Handshake";

const REPLY_FLAG: u8 = 0x80;
const HEADER_LEN: usize = 11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PacketKind {
    Command,
    Reply,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packet {
    pub id: u32,
    pub kind: PacketKind,
    /// Command set for commands; 0 for replies.
    pub command_set: u8,
    /// Command for commands; 0 for replies.
    pub command: u8,
    /// Error code for replies; 0 for commands.
    pub error: u16,
    pub data: Vec<u8>,
}

pub fn encode_command(id: u32, command_set: u8, command: u8, data: &[u8]) -> Vec<u8> {
    encode(id, 0, command_set, command, 0, data)
}

pub fn encode_reply(id: u32, error: u16, data: &[u8]) -> Vec<u8> {
    encode(id, REPLY_FLAG, 0, 0, error, data)
}

fn encode(id: u32, flags: u8, command_set: u8, command: u8, error: u16, data: &[u8]) -> Vec<u8> {
    let length = (HEADER_LEN + data.len()) as u32;
    let mut out = Vec::with_capacity(length as usize);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(&id.to_be_bytes());
    out.push(flags);
    if flags & REPLY_FLAG != 0 {
        out.extend_from_slice(&error.to_be_bytes());
    } else {
        out.push(command_set);
        out.push(command);
    }
    out.extend_from_slice(data);
    out
}

/// Decode one packet, returning it with the number of bytes consumed.
pub fn decode(bytes: &[u8]) -> Result<(Packet, usize), String> {
    if bytes.len() < HEADER_LEN {
        return Err("JDWP packet shorter than its header".to_string());
    }
    let length = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    if length < HEADER_LEN {
        return Err(format!("invalid JDWP packet length {length}"));
    }
    if bytes.len() < length {
        return Err(format!(
            "truncated JDWP packet: need {length}, have {}",
            bytes.len()
        ));
    }
    let id = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let flags = bytes[8];
    let (kind, command_set, command, error) = if flags & REPLY_FLAG != 0 {
        (
            PacketKind::Reply,
            0,
            0,
            u16::from_be_bytes([bytes[9], bytes[10]]),
        )
    } else {
        (PacketKind::Command, bytes[9], bytes[10], 0)
    };
    Ok((
        Packet {
            id,
            kind,
            command_set,
            command,
            error,
            data: bytes[HEADER_LEN..length].to_vec(),
        },
        length,
    ))
}

/// Bounds-checked reader for a packet payload. `id` takes the ID size the
/// VM reported through `VirtualMachine.IDSizes`.
#[derive(Debug)]
pub struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.bytes.len() - self.position
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        if self.remaining() < count {
            return Err(format!(
                "JDWP payload truncated: need {count}, have {}",
                self.remaining()
            ));
        }
        let slice = &self.bytes[self.position..self.position + count];
        self.position += count;
        Ok(slice)
    }

    pub fn u1(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    pub fn u2(&mut self) -> Result<u16, String> {
        let slice = self.take(2)?;
        Ok(u16::from_be_bytes([slice[0], slice[1]]))
    }

    pub fn u4(&mut self) -> Result<u32, String> {
        let slice = self.take(4)?;
        Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    pub fn u8(&mut self) -> Result<u64, String> {
        let slice = self.take(8)?;
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(slice);
        Ok(u64::from_be_bytes(bytes))
    }

    pub fn id(&mut self, size: usize) -> Result<u64, String> {
        match size {
            4 => Ok(self.u4()? as u64),
            8 => self.u8(),
            other => Err(format!("unsupported JDWP ID size {other}")),
        }
    }

    pub fn string(&mut self) -> Result<String, String> {
        let length = self.u4()? as usize;
        let slice = self.take(length)?;
        Ok(String::from_utf8_lossy(slice).into_owned())
    }
}

/// Builder for a packet payload.
#[derive(Debug, Default)]
pub struct Writer {
    bytes: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self { bytes: Vec::new() }
    }

    pub fn u1(&mut self, value: u8) -> &mut Self {
        self.bytes.push(value);
        self
    }

    pub fn u2(&mut self, value: u16) -> &mut Self {
        self.bytes.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn u4(&mut self, value: u32) -> &mut Self {
        self.bytes.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn u8(&mut self, value: u64) -> &mut Self {
        self.bytes.extend_from_slice(&value.to_be_bytes());
        self
    }

    /// Write an ID in the VM's ID size (4 or 8 bytes).
    pub fn id(&mut self, value: u64, size: usize) -> &mut Self {
        if size == 4 {
            self.u4(value as u32)
        } else {
            self.u8(value)
        }
    }

    pub fn string(&mut self, value: &str) -> &mut Self {
        self.u4(value.len() as u32);
        self.bytes.extend_from_slice(value.as_bytes());
        self
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_roundtrip() {
        let encoded = encode_command(7, 1, 9, &[0xAA, 0xBB]);
        assert_eq!(encoded.len(), HEADER_LEN + 2);
        let (packet, consumed) = decode(&encoded).unwrap();
        assert_eq!(consumed, encoded.len());
        assert_eq!(packet.id, 7);
        assert_eq!(packet.kind, PacketKind::Command);
        assert_eq!(packet.command_set, 1);
        assert_eq!(packet.command, 9);
        assert_eq!(packet.error, 0);
        assert_eq!(packet.data, vec![0xAA, 0xBB]);
    }

    #[test]
    fn reply_roundtrip() {
        let encoded = encode_reply(3, 21, &[1]);
        let (packet, _) = decode(&encoded).unwrap();
        assert_eq!(packet.kind, PacketKind::Reply);
        assert_eq!(packet.id, 3);
        assert_eq!(packet.error, 21);
        assert_eq!(packet.data, vec![1]);
    }

    #[test]
    fn short_and_truncated_packets_are_errors() {
        assert!(decode(&[0, 0]).is_err());
        let encoded = encode_command(1, 1, 1, &[1, 2, 3]);
        assert!(decode(&encoded[..6]).is_err());
        assert!(decode(&encoded[..encoded.len() - 1]).is_err());
    }

    #[test]
    fn invalid_length_is_an_error() {
        let mut bytes = encode_command(1, 1, 1, &[]);
        bytes[0..4].copy_from_slice(&5u32.to_be_bytes());
        assert!(decode(&bytes).is_err());
    }

    #[test]
    fn reader_reads_values_and_reports_truncation() {
        let mut writer = Writer::new();
        writer
            .u1(1)
            .u2(2)
            .u4(3)
            .u8(4)
            .id(0x1234_5678, 4)
            .string("héllo");
        let bytes = writer.into_bytes();
        let mut reader = Reader::new(&bytes);
        assert_eq!(reader.u1().unwrap(), 1);
        assert_eq!(reader.u2().unwrap(), 2);
        assert_eq!(reader.u4().unwrap(), 3);
        assert_eq!(reader.u8().unwrap(), 4);
        assert_eq!(reader.id(4).unwrap(), 0x1234_5678);
        assert_eq!(reader.string().unwrap(), "héllo");
        assert_eq!(reader.remaining(), 0);
        assert!(reader.u1().is_err());
    }

    #[test]
    fn reader_rejects_unsupported_id_size() {
        let bytes = [0u8; 8];
        let mut reader = Reader::new(&bytes);
        assert!(reader.id(2).is_err());
    }

    #[test]
    fn id_writer_honours_size() {
        let mut writer = Writer::new();
        writer.id(0x0102_0304, 4);
        assert_eq!(writer.into_bytes(), vec![1, 2, 3, 4]);

        let mut writer = Writer::new();
        writer.id(1, 8);
        assert_eq!(writer.into_bytes(), vec![0, 0, 0, 0, 0, 0, 0, 1]);
    }
}
