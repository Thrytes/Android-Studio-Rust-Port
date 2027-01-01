//! TCP transport for JDWP, used through `adb forward tcp:<port> jdwp:<pid>`.
//!
//! `recv` returns exactly one JDWP packet: the client parses packets, so a
//! raw stream chunk would be wrong when the OS splits or merges them.
//! `recv_timeout` polls for one complete packet without losing a partial read:
//! bytes that arrive before the deadline stay buffered for the next call.

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use crate::debugger_client::Transport;

const HEADER_LEN: usize = 11;
const MAX_PACKET: usize = 16 * 1024 * 1024;

pub struct TcpTransport {
    stream: TcpStream,
    pending: Vec<u8>,
}

impl TcpTransport {
    pub fn connect(address: &str) -> Result<Self, String> {
        let stream = TcpStream::connect(address)
            .map_err(|e| format!("could not connect to the debugger at {address}: {e}"))?;
        let _ = stream.set_nodelay(true);
        Ok(Self {
            stream,
            pending: Vec::new(),
        })
    }

    /// Remove one complete packet from `pending`, if it holds a whole one.
    fn take_packet(&mut self) -> Result<Option<Vec<u8>>, String> {
        if self.pending.len() < 4 {
            return Ok(None);
        }
        let length = u32::from_be_bytes([
            self.pending[0],
            self.pending[1],
            self.pending[2],
            self.pending[3],
        ]) as usize;
        if !(HEADER_LEN..=MAX_PACKET).contains(&length) {
            return Err(format!("invalid JDWP packet length {length}"));
        }
        if self.pending.len() < length {
            return Ok(None);
        }
        Ok(Some(self.pending.drain(..length).collect()))
    }

    fn read_chunk(&mut self) -> Result<usize, String> {
        let mut buffer = [0u8; 8192];
        match self.stream.read(&mut buffer) {
            Ok(0) => Err("could not read from the debugger: connection closed".to_string()),
            Ok(read) => {
                self.pending.extend_from_slice(&buffer[..read]);
                Ok(read)
            }
            Err(error) => Err(format!("could not read from the debugger: {error}")),
        }
    }

    /// Wait at most `timeout` for one complete packet. Bytes that arrive
    /// without completing a packet stay in `pending` for the next call.
    pub fn recv_with_timeout(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, String> {
        if let Some(packet) = self.take_packet()? {
            return Ok(Some(packet));
        }
        let timeout = if timeout.is_zero() {
            Duration::from_millis(1)
        } else {
            timeout
        };
        self.stream
            .set_read_timeout(Some(timeout))
            .map_err(|e| format!("could not set debugger read timeout: {e}"))?;
        let result = loop {
            match self.take_packet() {
                Err(error) => break Err(error),
                Ok(Some(packet)) => break Ok(Some(packet)),
                Ok(None) => {}
            }
            let mut buffer = [0u8; 8192];
            match self.stream.read(&mut buffer) {
                Ok(0) => {
                    break Err("could not read from the debugger: connection closed".to_string())
                }
                Ok(read) => {
                    self.pending.extend_from_slice(&buffer[..read]);
                }
                Err(error)
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    break Ok(None);
                }
                Err(error) => break Err(format!("could not read from the debugger: {error}")),
            }
        };
        let _ = self.stream.set_read_timeout(None);
        result
    }
}

impl Transport for TcpTransport {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.stream
            .write_all(bytes)
            .map_err(|e| format!("could not write to the debugger: {e}"))
    }

    fn recv(&mut self) -> Result<Vec<u8>, String> {
        loop {
            if let Some(packet) = self.take_packet()? {
                return Ok(packet);
            }
            self.read_chunk()?;
        }
    }

    fn recv_raw(&mut self) -> Result<Vec<u8>, String> {
        if !self.pending.is_empty() {
            return Ok(std::mem::take(&mut self.pending));
        }
        // The greeting echo must not block forever on an unresponsive peer.
        let _ = self
            .stream
            .set_read_timeout(Some(Duration::from_millis(3000)));
        let result = self.read_chunk();
        let _ = self.stream.set_read_timeout(None);
        result?;
        Ok(std::mem::take(&mut self.pending))
    }

    fn recv_timeout(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, String> {
        self.recv_with_timeout(timeout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    /// One packet split across two writes must still arrive whole.
    #[test]
    fn recv_reassembles_one_packet() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            // A JDWP reply packet with a 2-byte payload.
            let packet = [0u8, 0, 0, 13, 0, 0, 0, 1, 0x80, 0, 0, 0xAA, 0xBB];
            socket.write_all(&packet[..5]).unwrap();
            socket.write_all(&packet[5..]).unwrap();
        });

        let mut transport = TcpTransport::connect(&address).unwrap();
        let packet = transport.recv().unwrap();
        assert_eq!(
            packet,
            vec![0, 0, 0, 13, 0, 0, 0, 1, 0x80, 0, 0, 0xAA, 0xBB]
        );
        server.join().unwrap();
    }

    #[test]
    fn send_reaches_the_peer() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 4];
            socket.read_exact(&mut buffer).unwrap();
            buffer
        });

        let mut transport = TcpTransport::connect(&address).unwrap();
        transport.send(b"ping").unwrap();
        assert_eq!(&server.join().unwrap(), b"ping");
    }

    /// A timed read keeps a partial packet and returns it once it completes.
    #[test]
    fn recv_timeout_keeps_a_partial_packet() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let packet = [0u8, 0, 0, 13, 0, 0, 0, 1, 0x80, 0, 0, 0xAA, 0xBB];
            socket.write_all(&packet[..5]).unwrap();
            thread::sleep(Duration::from_millis(80));
            socket.write_all(&packet[5..]).unwrap();
        });

        let mut transport = TcpTransport::connect(&address).unwrap();
        let first = transport.recv_with_timeout(Duration::from_millis(20)).unwrap();
        assert_eq!(first, None);
        let mut packet = None;
        for _ in 0..20 {
            if let Some(found) = transport.recv_with_timeout(Duration::from_millis(50)).unwrap() {
                packet = Some(found);
                break;
            }
        }
        assert_eq!(
            packet,
            Some(vec![0, 0, 0, 13, 0, 0, 0, 1, 0x80, 0, 0, 0xAA, 0xBB])
        );
        server.join().unwrap();
    }
}
