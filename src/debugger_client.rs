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

/// The fixed JDWP greeting exchanged right after the connection opens.
const HANDSHAKE: &[u8] = b"JDWP-Handshake";

/// Bit set in the flags byte of a packet that answers a command.
const REPLY_FLAG: u8 = 0x80;

/// Length of the JDWP header that precedes every packet payload.
const HEADER_LEN: usize = 11;

/// Hard ceiling on a packet. The length field is peer-controlled, so without
/// a cap a garbage header could ask for a multi-gigabyte allocation.
const MAX_PACKET_LEN: usize = 16 * 1024 * 1024;

/// Byte pipe carrying JDWP packets. A real implementation wraps a TCP
/// stream; tests use an in-memory queue.
pub trait Transport {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String>;
    fn recv(&mut self) -> Result<Vec<u8>, String>;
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
        let echo = self.take(HANDSHAKE.len())?;
        if echo != HANDSHAKE {
            return Err("JDWP handshake was not echoed".to_string());
        }
        Ok(())
    }

    /// Send one command and return the payload of its reply.
    ///
    /// Event packets that arrive before the reply are queued for
    /// `next_event` instead of being lost.
    pub fn execute(&mut self, command_set: u8, command: u8, data: &[u8]) -> Result<Vec<u8>, String> {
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
}
