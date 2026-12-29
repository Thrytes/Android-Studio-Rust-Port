//! Modern virtio-net device (device ID 1) over virtio-mmio.
//!
//! Only `VIRTIO_F_VERSION_1`, `VIRTIO_NET_F_MAC` and `VIRTIO_NET_F_STATUS` are
//! offered. The device has two split queues (0 = receiveq1, 1 = transmitq1),
//! uses the 12-byte modern `virtio_net_hdr` layout, and performs no checksum
//! or segmentation offload. Every descriptor chain is validated before guest
//! memory is touched, and all queue memory is bounded by the queue size.

use remu_core::{address::GuestAddress, AccessSize, Error, Result};
use remu_net::NetworkPort;

use crate::{
    device::{features, VirtioDevice},
    queue::{DescriptorChain, DescriptorFlags, GuestMemory, VirtQueue},
};

/// Virtio network device ID.
pub const DEVICE_ID: u32 = 1;
/// Queue capacity for both receiveq1 and transmitq1.
pub const QUEUE_SIZE: u16 = 256;
/// Size of the modern (version 1) `virtio_net_hdr`.
pub const HEADER_LEN: usize = 12;
/// Maximum Ethernet frame size without FCS.
pub const MAX_FRAME: usize = 1514;
/// `VIRTIO_NET_F_CSUM` (not offered).
pub const VIRTIO_NET_F_CSUM: u64 = 1 << 0;
/// `VIRTIO_NET_F_MAC`.
pub const VIRTIO_NET_F_MAC: u64 = crate::device::features::VIRTIO_NET_F_MAC;
/// `VIRTIO_NET_F_STATUS`.
pub const VIRTIO_NET_F_STATUS: u64 = crate::device::features::VIRTIO_NET_F_STATUS;
/// `VIRTIO_NET_F_MRG_RXBUF` (not offered).
pub const VIRTIO_NET_F_MRG_RXBUF: u64 = 1 << 15;
/// `VIRTIO_NET_F_MTU` (not offered).
pub const VIRTIO_NET_F_MTU: u64 = 1 << 3;
/// `VIRTIO_NET_F_GUEST_CSUM` (not offered).
pub const VIRTIO_NET_F_GUEST_CSUM: u64 = 1 << 1;
/// `VIRTIO_NET_F_GSO` (not offered).
pub const VIRTIO_NET_F_GSO: u64 = 1 << 6;
/// `VIRTIO_NET_F_GUEST_TSO4` (not offered).
pub const VIRTIO_NET_F_GUEST_TSO4: u64 = 1 << 7;
/// `VIRTIO_NET_F_GUEST_TSO6` (not offered).
pub const VIRTIO_NET_F_GUEST_TSO6: u64 = 1 << 8;
/// `VIRTIO_NET_F_GUEST_ECN` (not offered).
pub const VIRTIO_NET_F_GUEST_ECN: u64 = 1 << 9;
/// `VIRTIO_NET_F_GUEST_UFO` (not offered).
pub const VIRTIO_NET_F_GUEST_UFO: u64 = 1 << 10;
/// `VIRTIO_NET_F_HOST_TSO4` (not offered).
pub const VIRTIO_NET_F_HOST_TSO4: u64 = 1 << 11;
/// `VIRTIO_NET_F_HOST_TSO6` (not offered).
pub const VIRTIO_NET_F_HOST_TSO6: u64 = 1 << 12;
/// `VIRTIO_NET_F_HOST_ECN` (not offered).
pub const VIRTIO_NET_F_HOST_ECN: u64 = 1 << 13;
/// `VIRTIO_NET_F_HOST_UFO` (not offered).
pub const VIRTIO_NET_F_HOST_UFO: u64 = 1 << 14;
/// `VIRTIO_NET_F_MQ` (not offered).
pub const VIRTIO_NET_F_MQ: u64 = 1 << 22;
/// `VIRTIO_NET_F_CTRL_VQ` (not offered).
pub const VIRTIO_NET_F_CTRL_VQ: u64 = 1 << 17;
/// `VIRTIO_NET_S_LINK_UP`.
pub const VIRTIO_NET_S_LINK_UP: u16 = 1;

/// Features offered by this device. Everything else is rejected.
pub const OFFERED_FEATURES: u64 =
    features::VIRTIO_F_VERSION_1 | VIRTIO_NET_F_MAC | VIRTIO_NET_F_STATUS;

fn invalid(details: &str) -> Error {
    Error::Device {
        device: "virtio-net",
        details: details.to_owned(),
    }
}

/// Virtio-net device backed by a bounded [`NetworkPort`].
///
/// A detached device (created with [`VirtioNet::detached`]) has no backend:
/// its link is down, transmit frames are dropped and it never receives frames.
/// It exists so guests that expect two Ethernet devices (Cuttlefish's buried
/// management NIC plus the framework-managed Ethernet NIC) keep a stable
/// interface naming order while only one device carries traffic.
pub struct VirtioNet {
    port: Option<NetworkPort>,
    mac: [u8; 6],
    queues: [VirtQueue; 2],
    negotiated: u64,
    device_status: u8,
    pending_chain: Option<DescriptorChain>,
    pending_chain_pin: Option<remu_core::DmaPin>,
    pending_frame: Option<Vec<u8>>,
    rx_packets: u64,
    tx_packets: u64,
    rx_dropped: u64,
    broken: bool,
}

impl VirtioNet {
    /// Creates a network device connected to `port`.
    pub fn new(port: NetworkPort) -> Self {
        let mac = port.mac();
        Self {
            port: Some(port),
            mac,
            queues: [VirtQueue::new(0, QUEUE_SIZE), VirtQueue::new(1, QUEUE_SIZE)],
            negotiated: 0,
            device_status: 0,
            pending_chain: None,
            pending_chain_pin: None,
            pending_frame: None,
            rx_packets: 0,
            tx_packets: 0,
            rx_dropped: 0,
            broken: false,
        }
    }

    /// Creates a detached device with a fixed MAC and link down.
    pub fn detached(mac: [u8; 6]) -> Self {
        Self {
            port: None,
            mac,
            queues: [VirtQueue::new(0, QUEUE_SIZE), VirtQueue::new(1, QUEUE_SIZE)],
            negotiated: 0,
            device_status: 0,
            pending_frame: None,
            pending_chain: None,
            pending_chain_pin: None,
            rx_packets: 0,
            tx_packets: 0,
            rx_dropped: 0,
            broken: false,
        }
    }

    /// Returns a cloneable control/status handle for the network backend.
    pub fn port(&self) -> Option<NetworkPort> {
        self.port.clone()
    }

    fn link_up(&self) -> bool {
        self.port.as_ref().is_some_and(NetworkPort::link_up)
    }

    fn config(&self) -> [u8; 16] {
        let mut cfg = [0u8; 16];
        cfg[..6].copy_from_slice(&self.mac);
        let link_status = if self.link_up() {
            VIRTIO_NET_S_LINK_UP
        } else {
            0
        };
        cfg[6..8].copy_from_slice(&link_status.to_le_bytes());
        cfg
    }

    /// Fills receive buffers from the backend egress queue.
    fn service_rx(&mut self, memory: &dyn GuestMemory) -> Result<bool> {
        if !self.queues[0].ready() || self.port.is_none() {
            return Ok(false);
        }
        let mut used_any = false;
        let iterations = usize::from(self.queues[0].size());
        for _ in 0..iterations {
            if self.pending_chain.is_none() {
                match self.queues[0].pop(memory)? {
                    Some(chain) => {
                        let pin = if let Some(table) = self.queues[0].descriptor_table() {
                            let bytes = usize::from(self.queues[0].size()).saturating_mul(16);
                            memory.pin_guest(table, bytes)?
                        } else {
                            None
                        };
                        self.pending_chain_pin = pin;
                        self.pending_chain = Some(chain);
                    }
                    None => break,
                }
            }
            if self.pending_frame.is_none() {
                match self.port.as_ref().and_then(NetworkPort::pop_rx) {
                    Some(frame) => {
                        if frame.is_empty() || frame.len() > MAX_FRAME {
                            self.rx_dropped = self.rx_dropped.saturating_add(1);
                            continue;
                        }
                        self.pending_frame = Some(frame);
                    }
                    None => break,
                }
            }
            let Some(chain) = self.pending_chain.take() else {
                break;
            };
            let Some(frame) = self.pending_frame.take() else {
                self.pending_chain = Some(chain);
                break;
            };
            self.pending_chain_pin = None;
            let head = chain.head();
            let mut spans: Vec<(GuestAddress, u32)> = Vec::with_capacity(4);
            let mut total = 0usize;
            let mut chain = chain;
            let mut malformed = false;
            loop {
                match chain.next(memory) {
                    Ok(Some(descriptor)) => {
                        if !descriptor.flags.contains(DescriptorFlags::WRITE) {
                            malformed = true;
                            break;
                        }
                        total = total.saturating_add(descriptor.length as usize);
                        spans.push((descriptor.address, descriptor.length));
                    }
                    Ok(None) => break,
                    Err(error) => return Err(error),
                }
            }
            if malformed {
                return Err(invalid("receive descriptor is not device-writable"));
            }
            let needed = HEADER_LEN + frame.len();
            if total < needed {
                // A too-small receive buffer drops the packet but stays valid.
                self.queues[0].add_used(memory, head, 0)?;
                self.rx_dropped = self.rx_dropped.saturating_add(1);
                used_any = true;
                continue;
            }
            let mut packet = Vec::with_capacity(needed);
            let mut header = [0u8; HEADER_LEN];
            // No MRG_RXBUF: the device MUST set num_buffers to 1.
            header[10..12].copy_from_slice(&1u16.to_le_bytes());
            packet.extend_from_slice(&header);
            packet.extend_from_slice(&frame);
            let mut offset = 0usize;
            for (address, length) in spans {
                if offset >= packet.len() {
                    break;
                }
                let count = (length as usize).min(packet.len() - offset);
                if count > 0 {
                    memory.write_guest(address, &packet[offset..offset + count])?;
                    offset += count;
                }
            }
            if offset != packet.len() {
                return Err(invalid("receive buffer spans are shorter than advertised"));
            }
            self.queues[0].add_used(memory, head, needed as u32)?;
            self.rx_packets = self.rx_packets.saturating_add(1);
            used_any = true;
        }
        if used_any {
            Ok(self.queues[0].should_notify(memory)?)
        } else {
            Ok(false)
        }
    }

    /// Consumes guest transmit buffers and passes frames to the backend.
    fn service_tx(&mut self, memory: &dyn GuestMemory) -> Result<bool> {
        if !self.queues[1].ready() {
            return Ok(false);
        }
        let mut used_any = false;
        let iterations = usize::from(self.queues[1].size());
        let limit = HEADER_LEN + MAX_FRAME;
        for _ in 0..iterations {
            let Some(mut chain) = self.queues[1].pop(memory)? else {
                break;
            };
            let head = chain.head();
            let mut bytes: Vec<u8> = Vec::new();
            let mut total = 0usize;
            let mut malformed = false;
            loop {
                match chain.next(memory) {
                    Ok(Some(descriptor)) => {
                        if descriptor.flags.contains(DescriptorFlags::WRITE) {
                            malformed = true;
                            break;
                        }
                        let length = descriptor.length as usize;
                        let room = limit.saturating_sub(bytes.len());
                        let count = length.min(room);
                        if count > 0 {
                            let start = bytes.len();
                            bytes.resize(start + count, 0);
                            memory.read_guest(descriptor.address, &mut bytes[start..])?;
                        }
                        total = total.saturating_add(length);
                    }
                    Ok(None) => break,
                    Err(error) => return Err(error),
                }
            }
            if malformed {
                return Err(invalid("transmit descriptor is not device-readable"));
            }
            if total >= HEADER_LEN && total <= limit && bytes.len() >= HEADER_LEN {
                let flags = bytes[0];
                let gso_type = bytes[1];
                // No offload features are advertised: software checksums only.
                if flags == 0 && gso_type == 0 {
                    let frame = &bytes[HEADER_LEN..];
                    if !frame.is_empty() && frame.len() <= MAX_FRAME {
                        if let Some(port) = &self.port {
                            if port.push_tx(frame.to_vec()) {
                                self.tx_packets = self.tx_packets.saturating_add(1);
                            }
                        }
                    }
                }
            }
            self.queues[1].add_used(memory, head, 0)?;
            used_any = true;
        }
        if used_any {
            Ok(self.queues[1].should_notify(memory)?)
        } else {
            Ok(false)
        }
    }

    fn service(&mut self, index: u16, memory: &dyn GuestMemory) -> Result<bool> {
        match index {
            0 => self.service_rx(memory),
            1 => self.service_tx(memory),
            _ => Ok(false),
        }
    }
}

impl VirtioDevice for VirtioNet {
    fn device_id(&self) -> u32 {
        DEVICE_ID
    }

    fn device_features(&self) -> u64 {
        OFFERED_FEATURES
    }

    fn read_config(&self, offset: u32, size: AccessSize) -> Result<u64> {
        let cfg = self.config();
        let count = (size.bytes() as usize).min(8);
        let mut out = [0u8; 8];
        for (index, byte) in out[..count].iter_mut().enumerate() {
            *byte = usize::try_from(offset)
                .ok()
                .and_then(|start| start.checked_add(index))
                .and_then(|position| cfg.get(position))
                .copied()
                .unwrap_or(0);
        }
        Ok(u64::from_le_bytes(out))
    }

    fn write_config(&mut self, _offset: u32, _size: AccessSize, _value: u64) -> Result<()> {
        // MAC and status are device-owned; guest writes are ignored safely.
        Ok(())
    }

    fn queue_count(&self) -> u16 {
        2
    }

    fn queue(&mut self, index: u16) -> Option<&mut VirtQueue> {
        self.queues.get_mut(usize::from(index))
    }

    fn set_driver_features(&mut self, driver_features: u64) -> Result<()> {
        let unsupported = driver_features & !OFFERED_FEATURES;
        if unsupported != 0 {
            return Err(Error::Device {
                device: "virtio-net",
                details: format!("driver requested unsupported features {unsupported:#x}"),
            });
        }
        self.negotiated = driver_features;
        Ok(())
    }

    fn set_status(&mut self, new_status: u8) -> Result<()> {
        self.device_status = new_status;
        Ok(())
    }

    fn handle_notify(&mut self, index: u16, memory: &dyn GuestMemory) -> Result<bool> {
        if self.broken {
            return Ok(false);
        }
        match self.service(index, memory) {
            Ok(irq) => Ok(irq),
            Err(_) => {
                self.broken = true;
                Ok(false)
            }
        }
    }

    fn queue_indices(&self) -> Option<(u16, u16)> {
        Some(self.queues[0].indices())
    }

    fn diagnostics(&self) -> Option<String> {
        let mut text = format!(
            "virtio-net mac={:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x} link={} status={:#x} negotiated={:#x} queues={}/{} rx={} tx={} rx_dropped={} pending={} broken={}",
            self.mac[0],
            self.mac[1],
            self.mac[2],
            self.mac[3],
            self.mac[4],
            self.mac[5],
            self.link_up(),
            self.device_status,
            self.negotiated,
            u8::from(self.queues[0].ready()),
            u8::from(self.queues[1].ready()),
            self.rx_packets,
            self.tx_packets,
            self.rx_dropped,
            u8::from(self.pending_chain.is_some() || self.pending_frame.is_some()),
            self.broken,
        );
        if let Some(port) = &self.port {
            let status = port.status();
            text.push_str(&format!(
                " | tcp={}/{} udp={} frames_rx={} frames_tx={} dropped={} malformed={} dhcp={} dns={} last_error={:?}",
                status.tcp_connections,
                status.tcp_connections_total,
                status.udp_flows,
                status.rx_frames,
                status.tx_frames,
                status.dropped_frames,
                status.malformed_frames,
                status.dhcp_replies,
                status.dns_queries,
                status.last_error,
            ));
        }
        Some(text)
    }

    fn take_needs_reset(&mut self) -> bool {
        self.broken
    }

    fn reset(&mut self) {
        self.negotiated = 0;
        self.device_status = 0;
        self.pending_chain = None;
        self.pending_chain_pin = None;
        self.pending_frame = None;
        self.broken = false;
        for queue in &mut self.queues {
            queue.reset();
        }
        if let Some(port) = &self.port {
            port.request_reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::VirtioDevice;
    use remu_core::address::GuestAddress;
    use remu_net::{NetworkBackend, NetworkConfig};
    use std::{
        cell::RefCell,
        sync::{atomic::AtomicBool, Arc},
    };

    const MEMORY_SIZE: usize = 0x10000;
    const RX_TABLE: u64 = 0x1000;
    const TX_TABLE: u64 = 0x2000;
    const RX_AVAIL: u64 = 0x3000;
    const RX_USED: u64 = 0x4000;
    const TX_AVAIL: u64 = 0x5000;
    const TX_USED: u64 = 0x6000;
    const BUFFER: u64 = 0x7000;

    struct Memory {
        bytes: RefCell<Vec<u8>>,
    }

    impl Memory {
        fn new() -> Self {
            Self {
                bytes: RefCell::new(vec![0u8; MEMORY_SIZE]),
            }
        }
    }

    impl GuestMemory for Memory {
        fn read_guest(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()> {
            let bytes = self.bytes.borrow();
            let start = gpa.raw() as usize;
            let source = bytes
                .get(start..start + buffer.len())
                .ok_or_else(|| invalid("test read out of range"))?;
            buffer.copy_from_slice(source);
            Ok(())
        }

        fn write_guest(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()> {
            let mut bytes = self.bytes.borrow_mut();
            let start = gpa.raw() as usize;
            let destination = bytes
                .get_mut(start..start + buffer.len())
                .ok_or_else(|| invalid("test write out of range"))?;
            destination.copy_from_slice(buffer);
            Ok(())
        }
    }

    fn write_u16(memory: &Memory, address: u64, value: u16) {
        memory
            .write_guest(GuestAddress::new(address), &value.to_le_bytes())
            .unwrap();
    }

    fn queue_geometry(memory: &Memory, table: u64, avail: u64, desc: u64, len: u32, flags: u16) {
        let mut entry = [0u8; 16];
        entry[..8].copy_from_slice(&desc.to_le_bytes());
        entry[8..12].copy_from_slice(&len.to_le_bytes());
        entry[12..14].copy_from_slice(&flags.to_le_bytes());
        memory
            .write_guest(GuestAddress::new(table), &entry)
            .unwrap();
        write_u16(memory, avail + 2, 1); // avail.idx
        write_u16(memory, avail + 4, 0); // ring[0] = head 0
    }

    fn ready_queue(queue: &mut VirtQueue, table: u64, avail: u64, used: u64) {
        queue.set_size(4).unwrap();
        queue
            .set_descriptor_table(GuestAddress::new(table))
            .unwrap();
        queue.set_driver_ring(GuestAddress::new(avail)).unwrap();
        queue.set_device_ring(GuestAddress::new(used)).unwrap();
        queue.set_ready(true).unwrap();
    }

    fn dhcp_discover_frame(guest_mac: [u8; 6]) -> Vec<u8> {
        let mut dhcp = vec![0u8; 300];
        dhcp[0] = 1;
        dhcp[1] = 1;
        dhcp[2] = 6;
        dhcp[28..34].copy_from_slice(&guest_mac);
        dhcp[236..240].copy_from_slice(&[99, 130, 83, 99]);
        dhcp[240..244].copy_from_slice(&[53, 1, 1, 255]);
        let udp_len = 8 + dhcp.len();
        let mut udp = vec![0u8; udp_len];
        udp[0..2].copy_from_slice(&68u16.to_be_bytes());
        udp[2..4].copy_from_slice(&67u16.to_be_bytes());
        udp[4..6].copy_from_slice(&(udp_len as u16).to_be_bytes());
        udp[8..].copy_from_slice(&dhcp);
        let mut ip = vec![0u8; 20 + udp.len()];
        ip[0] = 0x45;
        ip[2..4].copy_from_slice(&((20 + udp.len()) as u16).to_be_bytes());
        ip[6] = 0x40;
        ip[8] = 64;
        ip[9] = 17;
        ip[16..20].copy_from_slice(&[255, 255, 255, 255]);
        ip[20..].copy_from_slice(&udp);
        let sum = {
            let mut sum = 0u32;
            for index in (0..20).step_by(2) {
                sum += u32::from(u16::from_be_bytes([ip[index], ip[index + 1]]));
            }
            let mut folded = (sum & 0xffff) + (sum >> 16);
            folded = (folded & 0xffff) + (folded >> 16);
            !(folded as u16)
        };
        ip[10..12].copy_from_slice(&sum.to_be_bytes());
        let mut frame = vec![0u8; 14 + ip.len()];
        frame[0..6].copy_from_slice(&[0xff; 6]);
        frame[6..12].copy_from_slice(&guest_mac);
        frame[12..14].copy_from_slice(&0x0800u16.to_be_bytes());
        frame[14..].copy_from_slice(&ip);
        frame
    }

    #[test]
    fn features_config_and_link_state() {
        let backend =
            NetworkBackend::start(NetworkConfig::new(), Arc::new(AtomicBool::new(false))).unwrap();
        let mut device = VirtioNet::new(backend.port());
        assert_eq!(device.device_id(), 1);
        assert_eq!(
            device.device_features(),
            features::VIRTIO_F_VERSION_1 | VIRTIO_NET_F_MAC | VIRTIO_NET_F_STATUS
        );
        assert_eq!(device.queue_count(), 2);
        assert_eq!(
            device.read_config(0, AccessSize::Dword).unwrap() as u32,
            0x1200_5452
        );
        assert_eq!(
            device.read_config(4, AccessSize::Word).unwrap() as u16,
            0x5634
        );
        assert_eq!(device.read_config(6, AccessSize::Word).unwrap(), 1);
        assert!(device
            .set_driver_features(features::VIRTIO_F_VERSION_1 | VIRTIO_NET_F_MRG_RXBUF)
            .is_err());
        assert!(device.set_driver_features(OFFERED_FEATURES).is_ok());
        backend.handle().set_enabled(false);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while device.read_config(6, AccessSize::Word).unwrap() != 0
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(device.read_config(6, AccessSize::Word).unwrap(), 0);
    }

    #[test]
    fn tx_to_rx_round_trip_uses_header_and_packet() {
        let config = NetworkConfig::new();
        let backend =
            NetworkBackend::start(config.clone(), Arc::new(AtomicBool::new(false))).unwrap();
        let mut device = VirtioNet::new(backend.port());
        let memory = Memory::new();
        let guest_mac = [0x02, 0, 0, 0, 0, 1];

        // Guest TX: DHCP discover inside a 12-byte header.
        let frame = dhcp_discover_frame(guest_mac);
        let mut tx = vec![0u8; HEADER_LEN];
        tx.extend_from_slice(&frame);
        memory
            .write_guest(GuestAddress::new(BUFFER + 0x200), &tx)
            .unwrap();

        // Configure transmit queue 1 with a single device-readable descriptor.
        queue_geometry(
            &memory,
            TX_TABLE,
            TX_AVAIL,
            BUFFER + 0x200,
            tx.len() as u32,
            0,
        );
        ready_queue(&mut device.queues[1], TX_TABLE, TX_AVAIL, TX_USED);
        assert!(device.handle_notify(1, &memory).unwrap());

        // Configure receive queue 0 with a 2048-byte device-writable buffer.
        queue_geometry(&memory, RX_TABLE, RX_AVAIL, BUFFER, 2048, 2);
        ready_queue(&mut device.queues[0], RX_TABLE, RX_AVAIL, RX_USED);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut got = false;
        while std::time::Instant::now() < deadline {
            if device.handle_notify(0, &memory).unwrap() {
                got = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(got, "DHCP reply should reach the RX queue");
        let mut received = vec![0u8; 2048];
        memory
            .read_guest(GuestAddress::new(BUFFER), &mut received)
            .unwrap();
        assert_eq!(&received[10..12], &1u16.to_le_bytes());
        let reply = &received[HEADER_LEN..];
        assert_eq!(u16::from_be_bytes([reply[12], reply[13]]), 0x0800);
        assert_eq!(reply[14 + 9], 17);
        assert_eq!(u16::from_be_bytes([reply[14 + 20], reply[14 + 21]]), 67);
        assert_eq!(device.queue_indices(), Some((1, 1)));
        backend.shutdown();
    }

    #[test]
    fn malformed_descriptors_trigger_reset_not_panic() {
        let backend =
            NetworkBackend::start(NetworkConfig::new(), Arc::new(AtomicBool::new(false))).unwrap();
        let mut device = VirtioNet::new(backend.port());
        let memory = Memory::new();
        let guest_mac = [0x02, 0, 0, 0, 0, 1];
        let frame = dhcp_discover_frame(guest_mac);
        let mut tx = vec![0u8; HEADER_LEN];
        tx.extend_from_slice(&frame);
        memory
            .write_guest(GuestAddress::new(BUFFER + 0x200), &tx)
            .unwrap();
        queue_geometry(
            &memory,
            TX_TABLE,
            TX_AVAIL,
            BUFFER + 0x200,
            tx.len() as u32,
            0,
        );
        ready_queue(&mut device.queues[1], TX_TABLE, TX_AVAIL, TX_USED);
        assert!(device.handle_notify(1, &memory).unwrap());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !backend.port().has_rx() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(backend.port().has_rx());
        // Receive queue descriptor without WRITE flag: rejected and broken.
        queue_geometry(&memory, RX_TABLE, RX_AVAIL, BUFFER, 2048, 0);
        ready_queue(&mut device.queues[0], RX_TABLE, RX_AVAIL, RX_USED);
        assert!(!device.handle_notify(0, &memory).unwrap());
        assert!(device.take_needs_reset());
        device.reset();
        assert!(!device.take_needs_reset());
        assert_eq!(device.negotiated, 0);
    }
}
