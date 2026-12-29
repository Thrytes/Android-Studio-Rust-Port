//! User-mode IPv4 networking for REMU's virtio-net device.
//!
//! The crate provides a bounded frame bridge between a virtio-net device and a
//! single event-driven worker thread. The worker uses `smoltcp` for ARP and
//! terminated guest TCP connections, bridges those connections to non-blocking
//! host sockets through `mio`, and implements DHCP, DNS forwarding, UDP NAT
//! and gateway ICMP echo replies directly. No host configuration, driver,
//! administrator right or external VM runtime is needed.

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

mod backend;
mod dhcp;
mod packet;

use std::{
    collections::VecDeque,
    io,
    net::Ipv4Addr,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, MutexGuard,
    },
    thread::JoinHandle,
};

use mio::Waker;

pub use backend::NetworkBackend;

/// Default virtual Ethernet MAC address (QEMU/Android style, locally administered).
pub const DEFAULT_MAC: [u8; 6] = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
/// Default guest IPv4 address.
pub const DEFAULT_GUEST_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 15);
/// Default gateway address.
pub const DEFAULT_GATEWAY_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);
/// Default advertised DNS address (the gateway).
pub const DEFAULT_DNS_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);
/// Default upstream DNS servers used by the DNS forwarder.
pub const DEFAULT_UPSTREAM_DNS: [Ipv4Addr; 2] =
    [Ipv4Addr::new(8, 8, 8, 8), Ipv4Addr::new(1, 1, 1, 1)];
/// Maximum number of frames in either device queue.
pub(crate) const MAX_QUEUE_FRAMES: usize = 256;
/// Maximum total bytes in either device frame queue.
pub(crate) const MAX_QUEUE_BYTES: usize = 512 * 1024;

/// Configuration for the user-mode network backend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkConfig {
    /// Whether the network link is enabled at start.
    pub enabled: bool,
    /// Virtual Ethernet MAC address of the gateway interface.
    pub mac: [u8; 6],
    /// IPv4 address offered to the guest by DHCP.
    pub guest_ip: Ipv4Addr,
    /// Gateway address (also the DHCP server and default advertised DNS).
    pub gateway: Ipv4Addr,
    /// IPv4 prefix length of the guest subnet.
    pub prefix: u8,
    /// DNS address advertised to the guest and answered by the forwarder.
    pub dns: Ipv4Addr,
    /// Host DNS servers used for forwarded queries. First is tried first.
    pub upstream_dns: Vec<Ipv4Addr>,
    /// Allow guest connections to gateway `10.0.2.2:port` to reach host
    /// `127.0.0.1:port`. Disabled by default.
    pub allow_host_loopback: bool,
    /// Maximum concurrent guest TCP connections (1..=64).
    pub max_tcp_connections: usize,
    /// Maximum concurrent UDP flows (1..=64).
    pub max_udp_flows: usize,
}

impl NetworkConfig {
    /// Creates the default safe configuration: public IPv4 NAT only, no host
    /// loopback access.
    pub fn new() -> Self {
        Self {
            enabled: true,
            mac: DEFAULT_MAC,
            guest_ip: DEFAULT_GUEST_IP,
            gateway: DEFAULT_GATEWAY_IP,
            prefix: 24,
            dns: DEFAULT_DNS_IP,
            upstream_dns: DEFAULT_UPSTREAM_DNS.to_vec(),
            allow_host_loopback: false,
            max_tcp_connections: 32,
            max_udp_flows: 32,
        }
    }

    /// Sets whether the link is enabled at start.
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Enables or disables explicit guest access to host loopback services.
    pub fn with_allow_host_loopback(mut self, allow: bool) -> Self {
        self.allow_host_loopback = allow;
        self
    }

    /// Sets the DNS servers used for forwarded queries.
    pub fn with_upstream_dns(mut self, servers: Vec<Ipv4Addr>) -> Self {
        self.upstream_dns = servers;
        self
    }

    /// Sets the guest IPv4 address.
    pub fn with_guest_ip(mut self, ip: Ipv4Addr) -> Self {
        self.guest_ip = ip;
        self
    }

    /// Sets the gateway address.
    pub fn with_gateway(mut self, ip: Ipv4Addr) -> Self {
        self.gateway = ip;
        self
    }

    /// Sets the prefix length.
    pub fn with_prefix(mut self, prefix: u8) -> Self {
        self.prefix = prefix;
        self
    }

    /// Sets the maximum concurrent TCP connections.
    pub fn with_max_tcp_connections(mut self, limit: usize) -> Self {
        self.max_tcp_connections = limit;
        self
    }

    /// Sets the maximum concurrent UDP flows.
    pub fn with_max_udp_flows(mut self, limit: usize) -> Self {
        self.max_udp_flows = limit;
        self
    }

    /// Validates the configuration and returns a descriptive error if invalid.
    pub fn validate(&self) -> io::Result<()> {
        let bad = |message: &str| io::Error::new(io::ErrorKind::InvalidInput, message.to_owned());
        if self.prefix == 0 || self.prefix > 30 {
            return Err(bad("network prefix must be between 1 and 30"));
        }
        if self.mac == [0; 6] || self.mac[0] & 1 != 0 {
            return Err(bad("network MAC must be a nonzero unicast address"));
        }
        let mask = u32::from(dhcp::prefix_to_mask(self.prefix));
        let subnet = |ip: Ipv4Addr| u32::from(ip) & mask;
        let network = u32::from(self.guest_ip) & mask;
        let broadcast = network | !mask;
        for (name, ip) in [
            ("guest IP", self.guest_ip),
            ("gateway", self.gateway),
            ("DNS", self.dns),
        ] {
            if ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() || ip.is_loopback() {
                return Err(bad(&format!("{name} {ip} is not a usable unicast address")));
            }
            if subnet(ip) != network {
                return Err(bad(&format!(
                    "{name} {ip} is outside guest subnet {}/{}, network {network:#x}",
                    self.prefix, broadcast
                )));
            }
            if u32::from(ip) == network || u32::from(ip) == broadcast {
                return Err(bad(&format!(
                    "{name} {ip} is the subnet network or broadcast"
                )));
            }
        }
        if self.gateway == self.guest_ip || self.dns == self.guest_ip {
            return Err(bad("gateway and DNS must differ from the guest IP"));
        }
        if self.upstream_dns.is_empty() {
            return Err(bad("at least one upstream DNS server is required"));
        }
        if self
            .upstream_dns
            .iter()
            .any(|ip| ip.is_unspecified() || ip.is_multicast())
        {
            return Err(bad("upstream DNS server address is invalid"));
        }
        if self.max_tcp_connections == 0 || self.max_tcp_connections > 64 {
            return Err(bad("max TCP connections must be between 1 and 64"));
        }
        if self.max_udp_flows == 0 || self.max_udp_flows > 64 {
            return Err(bad("max UDP flows must be between 1 and 64"));
        }
        Ok(())
    }

    /// Broadcast address of the guest subnet.
    pub fn broadcast(&self) -> Ipv4Addr {
        let mask = u32::from(dhcp::prefix_to_mask(self.prefix));
        Ipv4Addr::from((u32::from(self.guest_ip) & mask) | !mask)
    }
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self::new()
    }
}

/// Snapshot of network backend state for diagnostics and IDE integration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkStatus {
    /// Configured link enable flag.
    pub enabled: bool,
    /// True when the link is enabled and the worker is running.
    pub link_up: bool,
    /// True while the worker thread is alive.
    pub running: bool,
    /// Virtual interface MAC.
    pub mac: [u8; 6],
    /// Guest IPv4 address.
    pub guest_ip: Ipv4Addr,
    /// Gateway IPv4 address.
    pub gateway: Ipv4Addr,
    /// Prefix length.
    pub prefix: u8,
    /// Advertised DNS address.
    pub dns: Ipv4Addr,
    /// Explicit host loopback access flag.
    pub allow_host_loopback: bool,
    /// Active TCP connections.
    pub tcp_connections: usize,
    /// Active UDP flows.
    pub udp_flows: usize,
    /// Guest frames accepted from the device queue.
    pub rx_frames: u64,
    /// Frames delivered to the guest RX queue.
    pub tx_frames: u64,
    /// Frames dropped by bounded queues, routing or resource limits.
    pub dropped_frames: u64,
    /// Frames rejected as malformed or unsupported.
    pub malformed_frames: u64,
    /// DHCP replies sent.
    pub dhcp_replies: u64,
    /// DNS queries forwarded.
    pub dns_queries: u64,
    /// Total TCP connections created since start.
    pub tcp_connections_total: u64,
    /// Total UDP flows created since start.
    pub udp_flows_total: u64,
    /// Last backend error, if any.
    pub last_error: Option<String>,
}

impl NetworkStatus {
    /// Returns true when the link is up and the worker is running.
    pub fn is_ready(&self) -> bool {
        self.link_up && self.running
    }
}

#[derive(Default)]
pub(crate) struct Stats {
    pub tcp_connections: usize,
    pub udp_flows: usize,
    pub rx_frames: u64,
    pub tx_frames: u64,
    pub dropped_frames: u64,
    pub malformed_frames: u64,
    pub dhcp_replies: u64,
    pub dns_queries: u64,
    pub tcp_connections_total: u64,
    pub udp_flows_total: u64,
    pub last_error: Option<String>,
}

pub(crate) struct Shared {
    pub config: NetworkConfig,
    pub enabled: AtomicBool,
    pub running: AtomicBool,
    pub stop: AtomicBool,
    pub reset_flows: AtomicBool,
    pub stats: Mutex<Stats>,
    pub ingress: FrameQueue,
    pub egress: FrameQueue,
}

impl Shared {
    pub fn status(&self) -> NetworkStatus {
        let stats = lock_stats(&self.stats);
        let enabled = self.enabled.load(Ordering::Acquire);
        let running = self.running.load(Ordering::Acquire);
        NetworkStatus {
            enabled,
            link_up: enabled && running,
            running,
            mac: self.config.mac,
            guest_ip: self.config.guest_ip,
            gateway: self.config.gateway,
            prefix: self.config.prefix,
            dns: self.config.dns,
            allow_host_loopback: self.config.allow_host_loopback,
            tcp_connections: stats.tcp_connections,
            udp_flows: stats.udp_flows,
            rx_frames: stats.rx_frames,
            tx_frames: stats.tx_frames,
            dropped_frames: stats
                .dropped_frames
                .saturating_add(self.ingress.dropped())
                .saturating_add(self.egress.dropped()),
            malformed_frames: stats.malformed_frames,
            dhcp_replies: stats.dhcp_replies,
            dns_queries: stats.dns_queries,
            tcp_connections_total: stats.tcp_connections_total,
            udp_flows_total: stats.udp_flows_total,
            last_error: stats.last_error.clone(),
        }
    }
}

pub(crate) fn lock_stats(mutex: &Mutex<Stats>) -> MutexGuard<'_, Stats> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Bounded FIFO of Ethernet frames.
pub(crate) struct FrameQueue {
    inner: Mutex<QueueInner>,
    max_frames: usize,
    max_bytes: usize,
    dropped: AtomicU64,
}

struct QueueInner {
    frames: VecDeque<Vec<u8>>,
    bytes: usize,
}

impl FrameQueue {
    fn new(max_frames: usize, max_bytes: usize) -> Self {
        Self {
            inner: Mutex::new(QueueInner {
                frames: VecDeque::new(),
                bytes: 0,
            }),
            max_frames,
            max_bytes,
            dropped: AtomicU64::new(0),
        }
    }

    pub fn push(&self, frame: Vec<u8>) -> bool {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if frame.len() > self.max_bytes
            || inner.frames.len() >= self.max_frames
            || inner.bytes.saturating_add(frame.len()) > self.max_bytes
        {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        inner.bytes = inner.bytes.saturating_add(frame.len());
        inner.frames.push_back(frame);
        true
    }

    pub fn pop(&self) -> Option<Vec<u8>> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let frame = inner.frames.pop_front()?;
        inner.bytes = inner.bytes.saturating_sub(frame.len());
        Some(frame)
    }

    pub fn is_empty(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .frames
            .is_empty()
    }

    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

/// Cloneable control and status handle for a running network backend.
#[derive(Clone)]
pub struct NetworkHandle {
    pub(crate) shared: Arc<Shared>,
    pub(crate) waker: Arc<Waker>,
}

impl NetworkHandle {
    /// Returns a consistent snapshot of the current network status.
    pub fn status(&self) -> NetworkStatus {
        self.shared.status()
    }

    /// Returns the immutable configuration.
    pub fn config(&self) -> &NetworkConfig {
        &self.shared.config
    }

    /// Enables or disables the link at runtime. Disabling closes active flows
    /// and reports link down to the virtio-net config space.
    pub fn set_enabled(&self, enabled: bool) {
        if self.shared.enabled.swap(enabled, Ordering::AcqRel) != enabled {
            let _ = self.waker.wake();
        }
    }

    /// Returns whether the link is currently enabled.
    pub fn is_enabled(&self) -> bool {
        self.shared.enabled.load(Ordering::Acquire)
    }
}

/// Device-facing bounded frame port for virtio-net.
#[derive(Clone)]
pub struct NetworkPort {
    pub(crate) shared: Arc<Shared>,
    pub(crate) waker: Arc<Waker>,
}

impl NetworkPort {
    /// Virtual interface MAC address.
    pub fn mac(&self) -> [u8; 6] {
        self.shared.config.mac
    }

    /// Link state for virtio-net config space.
    pub fn link_up(&self) -> bool {
        self.shared.enabled.load(Ordering::Acquire) && self.shared.running.load(Ordering::Acquire)
    }

    /// Current backend status.
    pub fn status(&self) -> NetworkStatus {
        self.shared.status()
    }

    /// Queues a guest Ethernet frame for the host worker. Returns false when
    /// the bounded queue is full (backpressure/drop, never blocks).
    pub fn push_tx(&self, frame: Vec<u8>) -> bool {
        if frame.is_empty() || frame.len() > packet::MAX_FRAME {
            self.shared
                .stats
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .malformed_frames += 1;
            return false;
        }
        let queued = self.shared.ingress.push(frame);
        if queued {
            let _ = self.waker.wake();
        }
        queued
    }

    /// Returns true when a frame is waiting for the guest RX queue.
    pub fn has_rx(&self) -> bool {
        !self.shared.egress.is_empty()
    }

    /// Pops the next frame for delivery to the guest RX queue.
    pub fn pop_rx(&self) -> Option<Vec<u8>> {
        self.shared.egress.pop()
    }

    /// Requests that the worker close all active flows and discard queued
    /// frames after a device reset. Does not change the link state.
    pub fn request_reset(&self) {
        if !self.shared.reset_flows.swap(true, Ordering::AcqRel) {
            let _ = self.waker.wake();
        }
    }
}

/// Worker-visible reference to the queues and host side.
pub(crate) struct WorkerPort {
    pub shared: Arc<Shared>,
    pub pending: Arc<AtomicBool>,
    pub vm: std::thread::Thread,
}

impl WorkerPort {
    pub fn push_rx(&self, frame: Vec<u8>) -> bool {
        if frame.len() > packet::MAX_FRAME || !self.shared.egress.push(frame) {
            lock_stats(&self.shared.stats).dropped_frames += 1;
            return false;
        }
        lock_stats(&self.shared.stats).tx_frames += 1;
        if !self.pending.swap(true, Ordering::AcqRel) {
            self.vm.unpark();
        }
        true
    }

    pub fn pop_tx(&self) -> Option<Vec<u8>> {
        let frame = self.shared.ingress.pop()?;
        lock_stats(&self.shared.stats).rx_frames += 1;
        Some(frame)
    }
}

/// Handle returned by [`NetworkBackend::start`]; dropping it stops the worker
/// and releases all host sockets and guest flows.
pub struct NetworkControl {
    pub(crate) waker: Arc<Waker>,
    pub(crate) shared: Arc<Shared>,
    pub(crate) worker: Option<JoinHandle<()>>,
}

impl NetworkControl {
    /// Stops the worker and joins it, releasing all network resources.
    pub fn shutdown(mut self) {
        self.stop();
    }

    pub(crate) fn stop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        let _ = self.waker.wake();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.shared.running.store(false, Ordering::Release);
    }
}

impl Drop for NetworkControl {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests;
