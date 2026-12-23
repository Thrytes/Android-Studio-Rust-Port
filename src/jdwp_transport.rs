//! TCP transport for JDWP, used through `adb forward tcp:<port> jdwp:<pid>`.
//!
//! `recv` returns exactly one JDWP packet: the client parses packets, so a
//! raw stream chunk would be wrong when the OS splits or merges them.

use std::io::{Read, Write};
use std::net::TcpStream;

use crate::debugger_client::Transport;

const HEADER_LEN: usize = 11;
const MAX_PACKET: usize = 16 * 1024 * 1024;

pub struct TcpTransport {
    stream: TcpStream,
}

impl TcpTransport {
    pub fn connect(address: &str) -> Result<Self, String> {
        let stream = TcpStream::connect(address)
            .map_err(|e| format!("could not connect to the debugger at {address}: {e}"))?;
        let _ = stream.set_nodelay(true);
        Ok(Self { stream })
    }
}

impl Transport for TcpTransport {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.stream
            .write_all(bytes)
            .map_err(|e| format!("could not write to the debugger: {e}"))
    }

    fn recv(&mut self) -> Result<Vec<u8>, String> {
        let mut header = [0u8; HEADER_LEN];
        self.stream
            .read_exact(&mut header)
            .map_err(|e| format!("could not read from the debugger: {e}"))?;
        let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        if !(HEADER_LEN..=MAX_PACKET).contains(&length) {
            return Err(format!("invalid JDWP packet length {length}"));
        }
        let mut body = vec![0u8; length - HEADER_LEN];
        self.stream
            .read_exact(&mut body)
            .map_err(|e| format!("could not read from the debugger: {e}"))?;
        let mut packet = header.to_vec();
        packet.extend_from_slice(&body);
        Ok(packet)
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
}
