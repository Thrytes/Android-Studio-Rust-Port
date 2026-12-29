//! Virtio-console device (Virtio 1.2 §5.3) with multiport support.
//!
//! When configured with `max_nr_ports = N` (`N >= 1`), the device advertises
//! `VIRTIO_F_VERSION_1 | VIRTIO_CONSOLE_F_MULTIPORT` and exposes the standard
//! Linux `virtio_console` queue layout:
//!
//! - queue `0`: port 0 receiveq (host -> guest)
//! - queue `1`: port 0 transmitq (guest -> host)
//! - queue `2`: control receiveq (host -> guest)
//! - queue `3`: control transmitq (guest -> host)
//! - queue `2 * p + 2`: port `p` receiveq (`p >= 1`)
//! - queue `2 * p + 3`: port `p` transmitq (`p >= 1`)
//!
//! Linux assigns `/dev/hvc0`, `/dev/hvc1`, ... sequentially as ports are added
//! via `VIRTIO_CONSOLE_PORT_ADD`. Ports added here are numbered `0..max_nr_ports`
//! so `/dev/hvcN` always matches port id `N`.
//!
//! A [`ConsoleBackend`] handles port writes and can queue host-to-guest replies
//! back onto the same port (or another port). Pending host-to-guest buffers are
//! bounded per port so an unread guest port cannot grow host memory without limit.

use std::collections::VecDeque;

use remu_core::error::{Error, Result};
use remu_core::exit::AccessSize;

use crate::device::{features, VirtioDevice};
use crate::queue::{DescriptorFlags, GuestMemory, VirtQueue};

/// Virtio device id for a console device (spec 5.3.1).
pub const DEVICE_ID: u32 = 3;

/// Feature bit: device supports multiple ports (`VIRTIO_CONSOLE_F_MULTIPORT`).
pub const VIRTIO_CONSOLE_F_MULTIPORT: u64 = 1 << 1;

/// Maximum size of each virtqueue.
const QUEUE_MAX_SIZE: u16 = 32;

/// Maximum bytes accepted from one guest transmit descriptor chain.
const MAX_TX_BYTES: usize = 64 * 1024;

/// Maximum buffered host-to-guest bytes per port.
const MAX_RX_BUFFER_BYTES: usize = 64 * 1024;

/// Maximum number of control messages buffered for the guest.
const MAX_CTRL_QUEUE: usize = 64;

/// Size of `struct virtio_console_config` (cols u16, rows u16, max_nr_ports u32, emerg_wr u32).
const CONFIG_SIZE: usize = 12;

/// `virtio_console_control` event numbers (spec 5.3.6.2).
pub mod event {
    /// Guest driver is ready to receive port events.
    pub const DEVICE_READY: u16 = 0;
    /// Host announces a new port.
    pub const PORT_ADD: u16 = 1;
    /// Host removes a port.
    pub const PORT_REMOVE: u16 = 2;
    /// Guest finished initializing a port.
    pub const PORT_READY: u16 = 3;
    /// Host marks a port as a console port.
    pub const CONSOLE_PORT: u16 = 4;
    /// Host announces a port resize.
    pub const RESIZE: u16 = 5;
    /// Peer opened (`value = 1`) or closed (`value = 0`) a port.
    pub const PORT_OPEN: u16 = 6;
    /// Host sends a UTF-8 port name after this header.
    pub const PORT_NAME: u16 = 7;
}

/// Host-side backend attached to a [`VirtioConsole`] device.
pub trait ConsoleBackend: Send {
    /// Returns `true` if the host considers `port` connected on startup.
    ///
    /// Connected ports receive `VIRTIO_CONSOLE_PORT_OPEN(1)` right after the
    /// guest sends `VIRTIO_CONSOLE_PORT_READY(1)`.
    fn port_connected(&self, _port: u32) -> bool {
        false
    }

    /// Called when the guest opens (`open = true`) or closes (`open = false`) a port.
    fn on_port_open(&mut self, _port: u32, _open: bool) {}

    /// Handles bytes written by the guest on `port`.
    ///
    /// Any bytes pushed into `out` are queued back to the guest on `port`.
    fn on_tx(&mut self, _port: u32, _data: &[u8], _out: &mut Vec<u8>) {}

    /// Optionally produces a host-initiated message for a specific port when
    /// the host notifies the console device (e.g. periodic sensor events).
    fn poll_rx(&mut self) -> Option<(u32, Vec<u8>)> {
        None
    }

    /// Optional backend diagnostic string.
    fn diagnostics(&self) -> Option<String> {
        None
    }
}

/// Backend that logs nothing and keeps all ports disconnected (safe default).
#[derive(Debug, Default)]
pub struct NullConsoleBackend;

impl ConsoleBackend for NullConsoleBackend {}

/// A single control message (`struct virtio_console_control`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ControlMessage {
    id: u32,
    event: u16,
    value: u16,
}

impl ControlMessage {
    fn to_bytes(self) -> [u8; 8] {
        let mut out = [0u8; 8];
        out[0..4].copy_from_slice(&self.id.to_le_bytes());
        out[4..6].copy_from_slice(&self.event.to_le_bytes());
        out[6..8].copy_from_slice(&self.value.to_le_bytes());
        out
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 8 {
            return None;
        }
        Some(Self {
            id: u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            event: u16::from_le_bytes([bytes[4], bytes[5]]),
            value: u16::from_le_bytes([bytes[6], bytes[7]]),
        })
    }
}

struct PortState {
    rx_pending: VecDeque<u8>,
    guest_open: bool,
    host_open: bool,
    tx_bytes: u64,
    rx_bytes: u64,
}

impl PortState {
    fn new() -> Self {
        Self {
            rx_pending: VecDeque::new(),
            guest_open: false,
            host_open: false,
            tx_bytes: 0,
            rx_bytes: 0,
        }
    }

    fn push_rx(&mut self, bytes: &[u8]) {
        let available = MAX_RX_BUFFER_BYTES.saturating_sub(self.rx_pending.len());
        let take = bytes.len().min(available);
        self.rx_pending.extend(&bytes[..take]);
    }
}

/// Returns `(rx_queue_index, tx_queue_index)` for `port` under multiport layout.
pub const fn port_queue_indices(port: u32) -> (u16, u16) {
    if port == 0 {
        (0, 1)
    } else {
        let rx = (port as u16) * 2 + 2;
        (rx, rx + 1)
    }
}

/// Virtio-console device with multiport support.
pub struct VirtioConsole {
    max_nr_ports: u32,
    queues: Vec<VirtQueue>,
    ports: Vec<PortState>,
    ctrl_pending: VecDeque<ControlMessage>,
    backend: Box<dyn ConsoleBackend>,
    negotiated: u64,
    needs_reset: bool,
    device_ready: bool,
}

impl VirtioConsole {
    /// Creates a multiport virtio-console device exposing `max_nr_ports` ports (`0..max_nr_ports`).
    ///
    /// Panics if `max_nr_ports == 0` or `max_nr_ports > 64`.
    pub fn new(max_nr_ports: u32, backend: Box<dyn ConsoleBackend>) -> Self {
        assert!(
            (1..=64).contains(&max_nr_ports),
            "virtio-console port count must be in 1..=64"
        );
        let queue_count = (max_nr_ports as usize) * 2 + 2;
        let queues = (0..queue_count)
            .map(|i| VirtQueue::new(i as u16, QUEUE_MAX_SIZE))
            .collect();
        let ports = (0..max_nr_ports).map(|_| PortState::new()).collect();
        Self {
            max_nr_ports,
            queues,
            ports,
            ctrl_pending: VecDeque::new(),
            backend,
            negotiated: 0,
            needs_reset: false,
            device_ready: false,
        }
    }

    fn config_bytes(&self) -> [u8; CONFIG_SIZE] {
        let mut cfg = [0u8; CONFIG_SIZE];
        cfg[0..2].copy_from_slice(&80u16.to_le_bytes()); // cols
        cfg[2..4].copy_from_slice(&25u16.to_le_bytes()); // rows
        cfg[4..8].copy_from_slice(&self.max_nr_ports.to_le_bytes());
        cfg
    }

    fn push_ctrl(&mut self, msg: ControlMessage) {
        if self.ctrl_pending.len() < MAX_CTRL_QUEUE {
            self.ctrl_pending.push_back(msg);
        }
    }

    fn flush_ctrl_rx(&mut self, memory: &dyn GuestMemory) -> bool {
        let mut used = false;
        while let Some(msg) = self.ctrl_pending.front().copied() {
            let mut chain = match self.queues[2].pop(memory) {
                Ok(Some(chain)) => chain,
                Ok(None) => break,
                Err(_) => {
                    self.needs_reset = true;
                    break;
                }
            };
            let head = chain.head();
            let bytes = msg.to_bytes();
            let mut written = 0usize;
            while written < bytes.len() {
                match chain.next(memory) {
                    Ok(Some(desc)) if desc.flags.contains(DescriptorFlags::WRITE) => {
                        let space = (desc.length as usize).min(bytes.len() - written);
                        if memory
                            .write_guest(desc.address, &bytes[written..written + space])
                            .is_err()
                        {
                            self.needs_reset = true;
                            break;
                        }
                        written += space;
                    }
                    Ok(Some(_)) => continue,
                    Ok(None) => break,
                    Err(_) => {
                        self.needs_reset = true;
                        break;
                    }
                }
            }
            if self.queues[2]
                .add_used(memory, head, written as u32)
                .is_err()
            {
                self.needs_reset = true;
                break;
            }
            self.ctrl_pending.pop_front();
            used = true;
        }
        used
    }

    fn process_ctrl_tx(&mut self, memory: &dyn GuestMemory) -> bool {
        let mut used = false;
        loop {
            let mut chain = match self.queues[3].pop(memory) {
                Ok(Some(chain)) => chain,
                Ok(None) => break,
                Err(_) => {
                    self.needs_reset = true;
                    break;
                }
            };
            let head = chain.head();
            let mut buf = Vec::with_capacity(8);
            loop {
                match chain.next(memory) {
                    Ok(Some(desc)) if !desc.flags.contains(DescriptorFlags::WRITE) => {
                        if buf.len() >= 8 {
                            continue;
                        }
                        let take = (desc.length as usize).min(8 - buf.len());
                        let mut tmp = vec![0u8; take];
                        if memory.read_guest(desc.address, &mut tmp).is_ok() {
                            buf.extend_from_slice(&tmp);
                        }
                    }
                    Ok(Some(_)) => continue,
                    Ok(None) => break,
                    Err(_) => {
                        self.needs_reset = true;
                        break;
                    }
                }
            }
            if let Some(msg) = ControlMessage::from_bytes(&buf) {
                self.handle_ctrl_message(msg);
            }
            if self.queues[3].add_used(memory, head, 0).is_err() {
                self.needs_reset = true;
                break;
            }
            used = true;
        }
        if self.flush_ctrl_rx(memory) {
            used = true;
        }
        used
    }

    fn handle_ctrl_message(&mut self, msg: ControlMessage) {
        match msg.event {
            event::DEVICE_READY if msg.value != 0 && !self.device_ready => {
                self.device_ready = true;
                for port in 0..self.max_nr_ports {
                    self.push_ctrl(ControlMessage {
                        id: port,
                        event: event::PORT_ADD,
                        value: 0,
                    });
                }
            }
            event::PORT_READY if msg.value != 0 => {
                if (msg.id as usize) < self.ports.len() {
                    // Mark every port as a console port so Linux exposes /dev/hvc<id>.
                    self.push_ctrl(ControlMessage {
                        id: msg.id,
                        event: event::CONSOLE_PORT,
                        value: 1,
                    });
                    if self.backend.port_connected(msg.id) {
                        self.ports[msg.id as usize].host_open = true;
                        self.push_ctrl(ControlMessage {
                            id: msg.id,
                            event: event::PORT_OPEN,
                            value: 1,
                        });
                    }
                }
            }
            event::PORT_OPEN => {
                if let Some(state) = self.ports.get_mut(msg.id as usize) {
                    let open = msg.value != 0;
                    state.guest_open = open;
                    self.backend.on_port_open(msg.id, open);
                }
            }
            _ => {}
        }
    }

    fn flush_port_rx(&mut self, port: u32, memory: &dyn GuestMemory) -> bool {
        let (rx_idx, _) = port_queue_indices(port);
        let mut used = false;
        while !self.ports[port as usize].rx_pending.is_empty() {
            let mut chain = match self.queues[rx_idx as usize].pop(memory) {
                Ok(Some(chain)) => chain,
                Ok(None) => break,
                Err(_) => {
                    self.needs_reset = true;
                    break;
                }
            };
            let head = chain.head();
            let mut written = 0usize;
            while !self.ports[port as usize].rx_pending.is_empty() {
                match chain.next(memory) {
                    Ok(Some(desc)) if desc.flags.contains(DescriptorFlags::WRITE) => {
                        let space =
                            (desc.length as usize).min(self.ports[port as usize].rx_pending.len());
                        if space == 0 {
                            continue;
                        }
                        let chunk: Vec<u8> = self.ports[port as usize]
                            .rx_pending
                            .drain(..space)
                            .collect();
                        if memory.write_guest(desc.address, &chunk).is_err() {
                            self.needs_reset = true;
                            break;
                        }
                        written += space;
                        self.ports[port as usize].rx_bytes = self.ports[port as usize]
                            .rx_bytes
                            .saturating_add(space as u64);
                    }
                    Ok(Some(_)) => continue,
                    Ok(None) => break,
                    Err(_) => {
                        self.needs_reset = true;
                        break;
                    }
                }
            }
            if self.queues[rx_idx as usize]
                .add_used(memory, head, written as u32)
                .is_err()
            {
                self.needs_reset = true;
                break;
            }
            used = true;
        }
        used
    }

    fn process_port_tx(&mut self, port: u32, memory: &dyn GuestMemory) -> bool {
        let (_, tx_idx) = port_queue_indices(port);
        let mut used = false;
        loop {
            let mut chain = match self.queues[tx_idx as usize].pop(memory) {
                Ok(Some(chain)) => chain,
                Ok(None) => break,
                Err(_) => {
                    self.needs_reset = true;
                    break;
                }
            };
            let head = chain.head();
            let mut data = Vec::new();
            loop {
                match chain.next(memory) {
                    Ok(Some(desc)) if !desc.flags.contains(DescriptorFlags::WRITE) => {
                        let remaining = MAX_TX_BYTES.saturating_sub(data.len());
                        let take = (desc.length as usize).min(remaining);
                        if take == 0 {
                            continue;
                        }
                        let mut tmp = vec![0u8; take];
                        if memory.read_guest(desc.address, &mut tmp).is_ok() {
                            data.extend_from_slice(&tmp);
                        }
                    }
                    Ok(Some(_)) => continue,
                    Ok(None) => break,
                    Err(_) => {
                        self.needs_reset = true;
                        break;
                    }
                }
            }
            if !data.is_empty() {
                self.ports[port as usize].tx_bytes = self.ports[port as usize]
                    .tx_bytes
                    .saturating_add(data.len() as u64);
                let mut reply = Vec::new();
                self.backend.on_tx(port, &data, &mut reply);
                if !reply.is_empty() {
                    self.ports[port as usize].push_rx(&reply);
                }
            }
            if self.queues[tx_idx as usize]
                .add_used(memory, head, 0)
                .is_err()
            {
                self.needs_reset = true;
                break;
            }
            used = true;
        }
        if self.flush_port_rx(port, memory) {
            used = true;
        }
        used
    }

    fn queue_to_port(&self, index: u16) -> Option<(u32, bool)> {
        match index {
            0 => Some((0, false)),
            1 => Some((0, true)),
            2 | 3 => None,
            n => {
                let port = ((n - 2) / 2) as u32;
                if port < self.max_nr_ports {
                    Some((port, n % 2 == 1))
                } else {
                    None
                }
            }
        }
    }
}

impl VirtioDevice for VirtioConsole {
    fn device_id(&self) -> u32 {
        DEVICE_ID
    }

    fn device_features(&self) -> u64 {
        features::VIRTIO_F_VERSION_1 | VIRTIO_CONSOLE_F_MULTIPORT
    }

    fn read_config(&self, offset: u32, size: AccessSize) -> Result<u64> {
        let len = usize::from(size.bytes());
        let start = offset as usize;
        let end = start
            .checked_add(len)
            .ok_or_else(|| Error::InvalidConfig("console config offset overflow".to_owned()))?;
        let cfg = self.config_bytes();
        if end > cfg.len() {
            return Ok(0);
        }
        let mut value = 0u64;
        for (i, &b) in cfg[start..end].iter().enumerate() {
            value |= u64::from(b) << (i * 8);
        }
        Ok(value)
    }

    fn write_config(&mut self, _offset: u32, _size: AccessSize, _value: u64) -> Result<()> {
        Ok(())
    }

    fn queue_count(&self) -> u16 {
        self.queues.len() as u16
    }

    fn queue(&mut self, index: u16) -> Option<&mut VirtQueue> {
        self.queues.get_mut(index as usize)
    }

    fn set_driver_features(&mut self, features: u64) -> Result<()> {
        let supported = self.device_features();
        if features & !supported != 0 {
            return Err(Error::InvalidConfig(
                "virtio-console driver accepted unsupported features".to_owned(),
            ));
        }
        self.negotiated = features;
        Ok(())
    }

    fn set_status(&mut self, _status: u8) -> Result<()> {
        Ok(())
    }

    fn handle_notify(&mut self, index: u16, memory: &dyn GuestMemory) -> Result<bool> {
        let mut used = match index {
            2 => self.flush_ctrl_rx(memory),
            3 => self.process_ctrl_tx(memory),
            other => match self.queue_to_port(other) {
                Some((port, true)) => self.process_port_tx(port, memory),
                Some((port, false)) => self.flush_port_rx(port, memory),
                None => false,
            },
        };
        if index == 0 {
            for _ in 0..8 {
                let Some((port, data)) = self.backend.poll_rx() else {
                    break;
                };
                if (port as usize) < self.ports.len() && !data.is_empty() {
                    self.ports[port as usize].push_rx(&data);
                    if self.flush_port_rx(port, memory) {
                        used = true;
                    }
                }
            }
        }
        Ok(used)
    }

    fn diagnostics(&self) -> Option<String> {
        let mut summary = format!(
            "console ports={} ready={}",
            self.max_nr_ports, self.device_ready
        );
        if let Some(extra) = self.backend.diagnostics() {
            summary.push(' ');
            summary.push_str(&extra);
        }
        Some(summary)
    }

    fn take_needs_reset(&mut self) -> bool {
        let flag = self.needs_reset;
        self.needs_reset = false;
        flag
    }

    fn reset(&mut self) {
        for queue in &mut self.queues {
            queue.reset();
        }
        for port in &mut self.ports {
            port.rx_pending.clear();
            port.guest_open = false;
            port.host_open = false;
        }
        self.ctrl_pending.clear();
        self.negotiated = 0;
        self.needs_reset = false;
        self.device_ready = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct EchoBackend;
    impl ConsoleBackend for EchoBackend {
        fn port_connected(&self, port: u32) -> bool {
            port == 18 || port == 19
        }
        fn on_tx(&mut self, port: u32, data: &[u8], out: &mut Vec<u8>) {
            if port == 18 {
                out.extend_from_slice(data);
            }
        }
    }

    #[test]
    fn config_reports_multiport_and_sub_dword_reads() {
        let dev = VirtioConsole::new(20, Box::new(EchoBackend));
        assert_eq!(dev.device_id(), DEVICE_ID);
        assert_eq!(dev.queue_count(), 42);
        assert_eq!(dev.read_config(0, AccessSize::Word).unwrap(), 80);
        assert_eq!(dev.read_config(2, AccessSize::Word).unwrap(), 25);
        assert_eq!(dev.read_config(4, AccessSize::Dword).unwrap(), 20);
        assert_eq!(dev.read_config(4, AccessSize::Byte).unwrap(), 20);
        assert_eq!(dev.read_config(12, AccessSize::Dword).unwrap(), 0);
    }

    #[test]
    fn port_queue_mapping_matches_virtio_spec() {
        assert_eq!(port_queue_indices(0), (0, 1));
        assert_eq!(port_queue_indices(1), (4, 5));
        assert_eq!(port_queue_indices(18), (38, 39));
        assert_eq!(port_queue_indices(19), (40, 41));
        let dev = VirtioConsole::new(20, Box::new(EchoBackend));
        assert_eq!(dev.queue_to_port(0), Some((0, false)));
        assert_eq!(dev.queue_to_port(1), Some((0, true)));
        assert_eq!(dev.queue_to_port(2), None);
        assert_eq!(dev.queue_to_port(3), None);
        assert_eq!(dev.queue_to_port(38), Some((18, false)));
        assert_eq!(dev.queue_to_port(39), Some((18, true)));
    }

    #[test]
    fn device_ready_announces_ports_and_opens_connected_ports() {
        let mut dev = VirtioConsole::new(20, Box::new(EchoBackend));
        dev.handle_ctrl_message(ControlMessage {
            id: 0,
            event: event::DEVICE_READY,
            value: 1,
        });
        assert_eq!(dev.ctrl_pending.len(), 20);
        assert_eq!(dev.ctrl_pending[0].event, event::PORT_ADD);
        assert_eq!(dev.ctrl_pending[19].id, 19);
        dev.ctrl_pending.clear();

        dev.handle_ctrl_message(ControlMessage {
            id: 17,
            event: event::PORT_READY,
            value: 1,
        });
        assert_eq!(dev.ctrl_pending.len(), 1);
        assert_eq!(dev.ctrl_pending[0].id, 17);
        assert_eq!(dev.ctrl_pending[0].event, event::CONSOLE_PORT);
        dev.ctrl_pending.clear();

        dev.handle_ctrl_message(ControlMessage {
            id: 18,
            event: event::PORT_READY,
            value: 1,
        });
        assert_eq!(dev.ctrl_pending.len(), 2);
        assert_eq!(dev.ctrl_pending[0].id, 18);
        assert_eq!(dev.ctrl_pending[0].event, event::CONSOLE_PORT);
        assert_eq!(dev.ctrl_pending[1].id, 18);
        assert_eq!(dev.ctrl_pending[1].event, event::PORT_OPEN);
        assert_eq!(dev.ctrl_pending[1].value, 1);

        dev.reset();
        assert!(!dev.device_ready);
        assert!(dev.ctrl_pending.is_empty());
    }
}
