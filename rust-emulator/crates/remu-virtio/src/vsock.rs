//! Restricted virtio-vsock stream transport. One local client, guest adbd only.
//! ADB framing, encryption and authorization belong to platform-tools and adbd.
use crate::{
    device::{features, VirtioDevice},
    queue::{DescriptorFlags, GuestMemory, VirtQueue},
};
use mio::{
    net::{TcpListener, TcpStream},
    Events, Interest, Poll, Token, Waker,
};
use remu_core::{AccessSize, Error, Result};
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
};

const WINDOW: usize = 128 * 1024;
const HEADER: usize = 44;
const MAX_DATA: usize = 65536;
const ADB: u32 = 5555;
const REQUEST: u16 = 1;
const RESPONSE: u16 = 2;
const RST: u16 = 3;
const SHUTDOWN: u16 = 4;
const RW: u16 = 5;
const UPDATE: u16 = 6;
const QUERY: u16 = 7;

#[derive(Default)]
struct Pipe {
    port: Option<u32>,
    incoming: VecDeque<u8>,
    outgoing: VecDeque<u8>,
    forwarded: u32,
    challenged: bool,
    waiting_for_write: bool,
    stop: bool,
}

impl Pipe {
    fn transfer(&mut self, socket: &mut (impl Read + Write)) -> io::Result<bool> {
        let mut changed = false;
        let mut buf = [0; 16384];
        while self.incoming.len() < WINDOW {
            let len = buf.len().min(WINDOW - self.incoming.len());
            match socket.read(&mut buf[..len]) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => {
                    self.incoming.extend(&buf[..n]);
                    changed = true;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        // A stock userdebug build may skip authentication and send CNXN.
        // Fail closed before exposing that session. Leave key verification to adbd.
        if !self.challenged && self.outgoing.len() >= 4 {
            if !self.outgoing.iter().take(4).copied().eq(*b"AUTH") {
                eprintln!(
                    "ADB refused: guest did not request authentication (check ro.adb.secure)"
                );
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            self.challenged = true;
        }
        while self.challenged && !self.outgoing.is_empty() {
            match socket.write(self.outgoing.as_slices().0) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => {
                    self.outgoing.drain(..n);
                    self.forwarded = self.forwarded.wrapping_add(n as u32);
                    changed = true;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        Ok(changed)
    }
}

struct Bridge {
    pipe: Arc<Mutex<Pipe>>,
    waker: Arc<Waker>,
    worker: Option<JoinHandle<()>>,
}

impl Bridge {
    fn listen(mut listener: TcpListener, pending: Arc<AtomicBool>) -> io::Result<Self> {
        let mut poll = Poll::new()?;
        poll.registry()
            .register(&mut listener, Token(1), Interest::READABLE)?;
        let waker = Arc::new(Waker::new(poll.registry(), Token(0))?);
        let pipe = Arc::new(Mutex::new(Pipe::default()));
        let state = pipe.clone();
        let vm = thread::current();
        let worker = thread::Builder::new()
            .name("remu-adb".into())
            .spawn(move || {
                let mut events = Events::with_capacity(8);
                let mut client: Option<TcpStream> = None;
                let mut next = 49152u32;
                let mut accept_more = false;
                loop {
                    if let Err(e) = poll.poll(
                        &mut events,
                        accept_more.then_some(std::time::Duration::ZERO),
                    ) {
                        if e.kind() == io::ErrorKind::Interrupted {
                            continue;
                        }
                        eprintln!("ADB listener: {e}");
                        break;
                    }
                    let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                    if s.stop {
                        break;
                    }
                    let mut changed = false;
                    if s.port.is_none() {
                        client = None;
                    }
                    if accept_more || events.iter().any(|e| e.token() == Token(1)) {
                        accept_more = true;
                        for _ in 0..16 {
                            let Ok((mut stream, _)) = listener.accept() else {
                                accept_more = false;
                                break;
                            };
                            if client.is_some() {
                                continue;
                            }
                            let _ = stream.set_nodelay(true);
                            if poll
                                .registry()
                                .register(&mut stream, Token(2), Interest::READABLE)
                                .is_err()
                            {
                                continue;
                            }
                            next = next.wrapping_add(1).max(49152);
                            *s = Pipe {
                                port: Some(next),
                                ..Pipe::default()
                            };
                            client = Some(stream);
                            changed = true;
                        }
                    }
                    if let Some(socket) = client.as_mut() {
                        match s.transfer(socket) {
                            Ok(progress) => {
                                changed |= progress;
                                // On Windows a WouldBlock read rearms *all* interests.
                                // Subscribe to writes only after genuine backpressure.
                                let blocked = s.challenged && !s.outgoing.is_empty();
                                if blocked != s.waiting_for_write {
                                    let interest = if blocked {
                                        Interest::READABLE | Interest::WRITABLE
                                    } else {
                                        Interest::READABLE
                                    };
                                    if poll
                                        .registry()
                                        .reregister(socket, Token(2), interest)
                                        .is_err()
                                    {
                                        client = None;
                                        s.port = None;
                                        changed = true;
                                    }
                                    s.waiting_for_write = blocked;
                                }
                            }
                            Err(_) => {
                                client = None;
                                s.port = None;
                                changed = true;
                            }
                        }
                    }
                    drop(s);
                    if changed {
                        pending.store(true, Ordering::Release);
                        vm.unpark();
                    }
                }
            })?;
        Ok(Self {
            pipe,
            waker,
            worker: Some(worker),
        })
    }
}
impl Drop for Bridge {
    fn drop(&mut self) {
        self.pipe.lock().unwrap_or_else(|e| e.into_inner()).stop = true;
        let _ = self.waker.wake();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Default)]
struct Session {
    port: Option<u32>,
    connected: bool,
    sent: u32,
    window: u32,
    ack: u32,
    advertised: u32,
    controls: VecDeque<(u32, u32, u16)>,
}
fn invalid() -> Error {
    Error::Device {
        device: "virtio-vsock",
        details: "invalid packet or descriptor".into(),
    }
}
fn word(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

impl Session {
    fn control(&mut self, port: u32, dst: u32, op: u16) {
        if self.controls.len() < 128 {
            self.controls.push_back((port, dst, op));
        }
    }
    fn sync(&mut self, p: &Pipe) {
        if self.port != p.port {
            if let Some(old) = self.port {
                self.control(old, ADB, RST);
            }
            let controls = std::mem::take(&mut self.controls);
            *self = Self {
                port: p.port,
                controls,
                ..Self::default()
            };
            if let Some(port) = p.port {
                self.control(port, ADB, REQUEST);
            }
        }
    }
    fn receive(&mut self, p: &mut Pipe, b: &[u8]) -> Result<()> {
        if b.len() < HEADER || word(b, 24) as usize != b.len() - HEADER {
            return Err(invalid());
        }
        let src = word(b, 16);
        let dst = word(b, 20);
        let op = u16::from_le_bytes([b[30], b[31]]);
        if b[..8] != 3u64.to_le_bytes() || b[8..16] != 2u64.to_le_bytes() {
            return Ok(());
        }
        if src != ADB || Some(dst) != self.port || b[28..30] != 1u16.to_le_bytes() || op == REQUEST
        {
            if op != RST {
                self.control(dst, src, RST);
            }
            return Ok(());
        }
        self.window = word(b, 36);
        self.ack = word(b, 40);
        match op {
            RESPONSE => self.connected = true,
            RW if self.connected && b.len() - HEADER <= WINDOW - p.outgoing.len() => {
                p.outgoing.extend(&b[HEADER..])
            }
            QUERY => self.control(dst, src, UPDATE),
            UPDATE => {}
            RST | SHUTDOWN => {
                if op == SHUTDOWN {
                    self.control(dst, src, RST);
                }
                p.port = None;
                self.port = None;
                self.connected = false;
            }
            _ => {
                p.port = None;
                self.sync(p);
            }
        }
        Ok(())
    }

    fn credit(&self) -> usize {
        self.window.saturating_sub(self.sent.wrapping_sub(self.ack)) as usize
    }

    fn packet(&mut self, p: &mut Pipe, limit: usize, out: &mut Vec<u8>) -> bool {
        let (src, dst, op) = if let Some(c) = self.controls.pop_front() {
            c
        } else if let Some(port) = self.port.filter(|_| self.connected) {
            if !p.incoming.is_empty() && self.credit() > 0 {
                (port, ADB, RW)
            } else if p.forwarded != self.advertised {
                (port, ADB, UPDATE)
            } else {
                return false;
            }
        } else {
            return false;
        };
        let n = if op == RW {
            self.credit().min(limit).min(p.incoming.len())
        } else {
            0
        };
        out.clear();
        out.extend(2u64.to_le_bytes());
        out.extend(3u64.to_le_bytes());
        for field in [src, dst, n as u32] {
            out.extend(field.to_le_bytes());
        }
        out.extend(1u16.to_le_bytes());
        out.extend(op.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend((WINDOW as u32).to_le_bytes());
        out.extend(p.forwarded.to_le_bytes());
        if op != RST {
            self.advertised = p.forwarded;
        }
        self.sent = self.sent.wrapping_add(n as u32);
        out.extend(p.incoming.drain(..n));
        true
    }
}

/// Three split queues and a single host-initiated stream to guest CID 3.
pub struct VirtioVsock {
    bridge: Bridge,
    queues: [VirtQueue; 3],
    session: Session,
    buf: Vec<u8>,
    broken: bool,
}

impl VirtioVsock {
    /// Bind an opt-in IPv4 loopback listener on the calling VM thread.
    pub fn bind(port: u16, pending: Arc<AtomicBool>) -> io::Result<Self> {
        let socket = std::net::TcpListener::bind(("127.0.0.1", port))?;
        let port = socket.local_addr()?.port();
        Self::from_listener(socket, port, pending)
    }

    /// Consume a previously reserved IPv4 loopback endpoint without rebinding.
    pub fn from_listener(
        socket: std::net::TcpListener,
        port: u16,
        pending: Arc<AtomicBool>,
    ) -> io::Result<Self> {
        if socket.local_addr()? != std::net::SocketAddr::from(([127, 0, 0, 1], port)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unexpected ADB endpoint",
            ));
        }
        socket.set_nonblocking(true)?;
        Ok(Self {
            bridge: Bridge::listen(TcpListener::from_std(socket), pending)?,
            queues: std::array::from_fn(|i| VirtQueue::new(i as u16, 128)),
            session: Session::default(),
            buf: Vec::new(),
            broken: false,
        })
    }

    fn service(&mut self, index: u16, m: &dyn GuestMemory) -> Result<bool> {
        let mut irq = false;
        let mut wake = false;
        let mut p = self.bridge.pipe.lock().unwrap_or_else(|e| e.into_inner());
        self.session.sync(&p);
        if index == 1 && self.queues[1].ready() {
            let q = &mut self.queues[1];
            for _ in 0..q.size() {
                let Some(mut chain) = q.pop(m)? else {
                    break;
                };
                self.buf.clear();
                while let Some(d) = chain.next(m)? {
                    let pos = self.buf.len();
                    if d.flags.contains(DescriptorFlags::WRITE)
                        || d.length as usize > HEADER + MAX_DATA - pos
                    {
                        return Err(invalid());
                    }
                    self.buf.resize(pos + d.length as usize, 0);
                    m.read_guest(d.address, &mut self.buf[pos..])?;
                }
                self.session.receive(&mut p, &self.buf)?;
                q.add_used(m, chain.head(), 0)?;
                wake = true;
            }
            irq = wake && q.should_notify(m)?;
        }
        let q = &mut self.queues[0];
        if q.ready() {
            let mut used = false;
            for _ in 0..q.size() {
                if self.session.controls.is_empty()
                    && (!self.session.connected
                        || ((p.incoming.is_empty() || self.session.credit() == 0)
                            && p.forwarded == self.session.advertised))
                {
                    break;
                }
                let Some(mut chain) = q.pop(m)? else {
                    break;
                };
                let mut spans = Vec::new();
                let mut size = 0;
                while let Some(d) = chain.next(m)? {
                    if !d.flags.contains(DescriptorFlags::WRITE) {
                        return Err(invalid());
                    }
                    let len = (d.length as usize).min(HEADER + MAX_DATA - size);
                    spans.push((d.address, len));
                    size += len;
                }
                if size <= HEADER || !self.session.packet(&mut p, size - HEADER, &mut self.buf) {
                    return Err(invalid());
                }
                let mut pos = 0;
                for (addr, len) in spans {
                    let end = (pos + len).min(self.buf.len());
                    if end > pos {
                        m.write_guest(addr, &self.buf[pos..end])?;
                    }
                    pos = end;
                }
                q.add_used(m, chain.head(), pos as u32)?;
                used = true;
                wake |= pos > HEADER;
            }
            irq |= used && q.should_notify(m)?;
        }
        drop(p);
        if wake {
            let _ = self.bridge.waker.wake();
        }
        Ok(irq)
    }
}

impl VirtioDevice for VirtioVsock {
    fn device_id(&self) -> u32 {
        19
    }
    fn device_features(&self) -> u64 {
        features::VIRTIO_F_VERSION_1
    }
    fn read_config(&self, offset: u32, _size: AccessSize) -> Result<u64> {
        Ok(if offset == 0 { 3 } else { 0 })
    }
    fn write_config(&mut self, _: u32, _: AccessSize, _: u64) -> Result<()> {
        Ok(())
    }
    fn queue_count(&self) -> u16 {
        3
    }
    fn queue(&mut self, index: u16) -> Option<&mut VirtQueue> {
        self.queues.get_mut(index as usize)
    }
    fn set_driver_features(&mut self, _: u64) -> Result<()> {
        Ok(())
    }
    fn set_status(&mut self, _: u8) -> Result<()> {
        Ok(())
    }
    fn handle_notify(&mut self, i: u16, m: &dyn GuestMemory) -> Result<bool> {
        if i > 1 || self.broken {
            return Ok(false);
        }
        match self.service(i, m) {
            Ok(irq) => Ok(irq),
            Err(_) => {
                self.broken = true;
                Ok(false)
            }
        }
    }
    fn take_needs_reset(&mut self) -> bool {
        self.broken
    }
    fn reset(&mut self) {
        self.session = Session::default();
        self.bridge
            .pipe
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .port = None;
        let _ = self.bridge.waker.wake();
        self.broken = false;
        for q in &mut self.queues {
            q.reset();
        }
    }
    fn diagnostics(&self) -> Option<String> {
        Some(format!(
            "vsock port={:?} connected={} sent={} ack={} forwarded={}",
            self.session.port,
            self.session.connected,
            self.session.sent,
            self.session.ack,
            self.session.advertised
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn data(port: u32, op: u16, payload: &[u8]) -> Vec<u8> {
        let mut b = vec![0; HEADER];
        b[..8].copy_from_slice(&3u64.to_le_bytes());
        b[8..16].copy_from_slice(&2u64.to_le_bytes());
        b[16..20].copy_from_slice(&ADB.to_le_bytes());
        b[20..24].copy_from_slice(&port.to_le_bytes());
        b[24..28].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        b[28] = 1;
        b[30] = op as u8;
        b[36] = 3;
        b.extend(payload);
        b
    }
    #[test]
    fn stream_handshake_credit_and_disconnect() {
        let mut s = Session::default();
        let mut p = Pipe {
            port: Some(50000),
            incoming: VecDeque::from(*b"hello"),
            ..Default::default()
        };
        s.sync(&p);
        let mut b = Vec::new();
        assert!(s.packet(&mut p, 4096, &mut b));
        assert_eq!(word(&b, 20), 5555);
        assert_eq!(b[30], REQUEST as u8);
        assert!(!s.packet(&mut p, 4096, &mut b));
        s.receive(&mut p, &data(50000, RESPONSE, &[])).unwrap();
        assert!(s.packet(&mut p, 4096, &mut b));
        assert_eq!(&b[HEADER..], b"hel");
        assert!(!s.packet(&mut p, 4096, &mut b));
        let mut update = data(50000, UPDATE, &[]);
        update[40] = 3;
        s.receive(&mut p, &update).unwrap();
        assert!(s.packet(&mut p, 4096, &mut b));
        assert_eq!(&b[HEADER..], b"lo");
        s.receive(&mut p, &data(50000, SHUTDOWN, &[])).unwrap();
        assert!(p.port.is_none());
        assert!(s.packet(&mut p, 4096, &mut b));
        assert_eq!(b[30], RST as u8);
    }
    #[test]
    fn invalid_and_unrelated_packets_are_isolated() {
        let mut s = Session::default();
        let mut p = Pipe::default();
        assert!(s.receive(&mut p, &[0; 43]).is_err());
        let mut bad = data(17, RW, b"a");
        bad[24] = 8;
        assert!(s.receive(&mut p, &bad).is_err());
        for _ in 0..1000 {
            s.receive(&mut p, &data(17, REQUEST, &[])).unwrap();
        }
        assert_eq!(s.controls.len(), 128);
        assert_eq!(s.controls.front(), Some(&(17, 5555, RST)));
        assert!(p.outgoing.is_empty());
    }
    #[test]
    fn refuses_an_unauthenticated_greeting() {
        struct Sink;
        impl Read for Sink {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::ErrorKind::WouldBlock.into())
            }
        }
        impl Write for Sink {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                panic!("leaked unchallenged session")
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut pipe = Pipe::default();
        pipe.outgoing.extend(b"CN");
        assert!(!pipe.transfer(&mut Sink).unwrap());
        pipe.outgoing.extend(b"XN");
        assert_eq!(
            pipe.transfer(&mut Sink).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
    #[test]
    fn wrapped_credit_counters() {
        let s = Session {
            window: 50,
            sent: 2,
            ack: u32::MAX - 1,
            ..Default::default()
        };
        assert_eq!(s.credit(), 46);
    }
}
