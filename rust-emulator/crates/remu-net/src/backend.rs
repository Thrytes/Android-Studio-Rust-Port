//! Event-driven user-mode network worker.

use std::{
    collections::{HashMap, VecDeque},
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4},
    sync::{atomic::AtomicBool, atomic::Ordering, Arc, Mutex},
    time::{Duration, Instant},
};

use mio::{
    event::Event,
    net::{TcpStream, UdpSocket},
    Events, Interest, Poll, Token, Waker,
};
use smoltcp::{
    iface::{Config as IfaceConfig, Interface, PollResult, SocketHandle, SocketSet},
    phy::{ChecksumCapabilities, Device, DeviceCapabilities, Medium, RxToken, TxToken},
    socket::tcp::{self, RecvError, State},
    storage::RingBuffer,
    time::{Duration as SmolDuration, Instant as SmolInstant},
    wire::{EthernetAddress, HardwareAddress, IpCidr, Ipv4Cidr},
};

use crate::{
    dhcp::{self, DhcpConfig},
    lock_stats,
    packet::{
        build_icmp_echo_reply, build_tcp_reset, build_udp_frame, is_tcp_syn, parse_arp,
        parse_ipv4_frame, parse_tcp, parse_udp, rewrite_tcp, ETHERTYPE_ARP, ETHERTYPE_IPV4,
        ETH_HEADER, MAX_FRAME, PROTO_ICMP, PROTO_TCP, PROTO_UDP,
    },
    FrameQueue, NetworkConfig, NetworkControl, NetworkHandle, NetworkPort, NetworkStatus, Shared,
    Stats, WorkerPort, MAX_QUEUE_BYTES, MAX_QUEUE_FRAMES,
};

const TCP_RX_BUFFER: usize = 32 * 1024;
const TCP_TX_BUFFER: usize = 32 * 1024;
const GUEST_TO_HOST_LIMIT: usize = 64 * 1024;
const HOST_TO_GUEST_LIMIT: usize = 64 * 1024;
const MAX_UDP_PAYLOAD: usize = 1472;
const MAX_UDP_DATAGRAMS_PER_EVENT: usize = 32;
const TCP_IDLE_TIMEOUT: Duration = Duration::from_secs(120);
const TCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const UDP_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const WAKER_TOKEN: Token = Token(0);

struct SmolDevice {
    rx: VecDeque<Vec<u8>>,
    tx: VecDeque<Vec<u8>>,
}

impl SmolDevice {
    fn new() -> Self {
        Self {
            rx: VecDeque::new(),
            tx: VecDeque::new(),
        }
    }
}

struct SmolRxToken {
    frame: Vec<u8>,
}

impl RxToken for SmolRxToken {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        f(&self.frame)
    }
}

struct SmolTxToken<'a> {
    queue: &'a mut VecDeque<Vec<u8>>,
}

impl TxToken for SmolTxToken<'_> {
    fn consume<R, F>(self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        let mut buffer = vec![0u8; len];
        let result = f(&mut buffer);
        if len <= MAX_FRAME && self.queue.len() < 64 {
            self.queue.push_back(buffer);
        }
        result
    }
}

impl Device for SmolDevice {
    type RxToken<'a>
        = SmolRxToken
    where
        Self: 'a;
    type TxToken<'a>
        = SmolTxToken<'a>
    where
        Self: 'a;

    fn receive(
        &mut self,
        _timestamp: SmolInstant,
    ) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let frame = self.rx.pop_front()?;
        Some((
            SmolRxToken { frame },
            SmolTxToken {
                queue: &mut self.tx,
            },
        ))
    }

    fn transmit(&mut self, _timestamp: SmolInstant) -> Option<Self::TxToken<'_>> {
        Some(SmolTxToken {
            queue: &mut self.tx,
        })
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ethernet;
        caps.max_transmission_unit = MAX_FRAME;
        caps.max_burst_size = Some(8);
        caps.checksum = ChecksumCapabilities::default();
        caps
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct FlowKey {
    src: SocketAddrV4,
    dst: SocketAddrV4,
}

enum RouteDecision {
    Forward {
        host_remote: SocketAddr,
        guest_facing: SocketAddrV4,
    },
    Reject,
}

struct TcpFlow {
    key: FlowKey,
    socket: SocketHandle,
    proxy_port: u16,
    guest_facing: SocketAddrV4,
    stream: Option<TcpStream>,
    connecting: bool,
    host_connected: bool,
    host_read_closed: bool,
    read_paused: bool,
    guest_fin: bool,
    guest_close_sent: bool,
    host_write_shutdown: bool,
    guest_to_host: VecDeque<u8>,
    host_to_guest: VecDeque<u8>,
    read_interest: bool,
    write_interest: bool,
    aborted: bool,
    abort_poll_done: bool,
    last_activity: Instant,
    created: Instant,
}

struct UdpFlow {
    key: FlowKey,
    guest_facing: SocketAddrV4,
    host_remote: SocketAddr,
    socket: UdpSocket,
    last_activity: Instant,
}

struct Worker {
    port: WorkerPort,
    poll: Poll,
    iface: Interface,
    device: SmolDevice,
    sockets: SocketSet<'static>,
    tcp_flows: Vec<Option<TcpFlow>>,
    udp_flows: Vec<Option<UdpFlow>>,
    tcp_map: HashMap<FlowKey, usize>,
    udp_map: HashMap<FlowKey, usize>,
    proxy_ports: HashMap<u16, usize>,
    next_proxy_port: u32,
    guest_mac: Option<[u8; 6]>,
    start: Instant,
}

impl Worker {
    fn new(port: WorkerPort, poll: Poll) -> Self {
        let config = &port.shared.config;
        let mut device = SmolDevice::new();
        let mut iface_config =
            IfaceConfig::new(HardwareAddress::Ethernet(EthernetAddress(config.mac)));
        iface_config.random_seed = seed();
        let start = Instant::now();
        let mut iface = Interface::new(iface_config, &mut device, SmolInstant::from_millis(0));
        iface.update_ip_addrs(|addrs| {
            let _ = addrs.push(IpCidr::Ipv4(Ipv4Cidr::new(config.gateway, config.prefix)));
            if config.dns != config.gateway {
                let _ = addrs.push(IpCidr::Ipv4(Ipv4Cidr::new(config.dns, config.prefix)));
            }
        });
        let _ = iface.routes_mut().add_default_ipv4_route(config.gateway);
        let sockets = SocketSet::new(Vec::new());
        let tcp_limit = config.max_tcp_connections;
        let udp_limit = config.max_udp_flows;
        Self {
            port,
            poll,
            iface,
            device,
            sockets,
            tcp_flows: (0..tcp_limit).map(|_| None).collect(),
            udp_flows: (0..udp_limit).map(|_| None).collect(),
            tcp_map: HashMap::new(),
            udp_map: HashMap::new(),
            proxy_ports: HashMap::new(),
            next_proxy_port: 49152,
            guest_mac: None,
            start,
        }
    }

    fn smol_now(&self) -> SmolInstant {
        let ms = self.start.elapsed().as_millis().min(i64::MAX as u128) as i64;
        SmolInstant::from_millis(ms)
    }

    fn tcp_token(slot: usize) -> Token {
        Token(1 + slot)
    }

    fn udp_token(slot: usize, tcp_limit: usize) -> Token {
        Token(1 + tcp_limit + slot)
    }

    fn run(mut self) {
        let mut events = Events::with_capacity(128);
        let mut tick_budget;
        loop {
            if self.port.shared.stop.load(Ordering::Acquire) {
                break;
            }
            if self.port.shared.reset_flows.swap(false, Ordering::AcqRel) {
                self.close_all_flows();
                self.drop_ingress_frames();
                while self.port.shared.egress.pop().is_some() {
                    lock_stats(&self.port.shared.stats).dropped_frames += 1;
                }
            }
            let enabled = self.port.shared.enabled.load(Ordering::Acquire);
            if !enabled {
                self.close_all_flows();
                self.drop_ingress_frames();
                match self
                    .poll
                    .poll(&mut events, Some(Duration::from_millis(500)))
                {
                    Ok(()) => {}
                    Err(error) => self.record_error(&error),
                }
                continue;
            }
            tick_budget = 0;
            loop {
                let progressed = self.tick();
                tick_budget += 1;
                if !progressed || tick_budget >= 8 || self.port.shared.stop.load(Ordering::Acquire)
                {
                    break;
                }
            }
            if self.port.shared.stop.load(Ordering::Acquire) {
                break;
            }
            let timeout = self.next_timeout();
            match self.poll.poll(&mut events, Some(timeout)) {
                Ok(()) => {}
                Err(error) => {
                    self.record_error(&error);
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
            }
            for event in events.iter() {
                if self.port.shared.stop.load(Ordering::Acquire) {
                    break;
                }
                let token = event.token();
                if token == WAKER_TOKEN {
                    continue;
                }
                let index = token.0.saturating_sub(1);
                let tcp_limit = self.tcp_flows.len();
                if index < tcp_limit {
                    self.handle_tcp_event(index, event);
                } else if index < tcp_limit + self.udp_flows.len() {
                    self.handle_udp_event(index - tcp_limit, event);
                }
            }
        }
        self.close_all_flows();
        self.port.shared.running.store(false, Ordering::Release);
    }

    fn record_error(&self, error: &io::Error) {
        lock_stats(&self.port.shared.stats).last_error = Some(error.to_string());
    }

    fn drop_ingress_frames(&mut self) {
        while let Some(frame) = self.port.shared.ingress.pop() {
            let mut stats = lock_stats(&self.port.shared.stats);
            stats.rx_frames = stats.rx_frames.saturating_add(1);
            stats.dropped_frames = stats.dropped_frames.saturating_add(1);
            let _ = frame;
        }
    }

    fn next_timeout(&mut self) -> Duration {
        let has_flows = self.tcp_flows.iter().any(Option::is_some)
            || self.udp_flows.iter().any(Option::is_some);
        let fallback = if has_flows {
            Duration::from_millis(250)
        } else {
            Duration::from_millis(1000)
        };
        let mut timeout = fallback;
        let now = self.smol_now();
        if let Some(delay) = self.iface.poll_delay(now, &self.sockets) {
            let duration: Duration = delay.into();
            timeout = timeout.min(duration);
        }
        timeout.clamp(Duration::from_millis(1), fallback)
    }

    fn tick(&mut self) -> bool {
        let mut progress = false;
        for _ in 0..64 {
            let Some(frame) = self.port.pop_tx() else {
                break;
            };
            progress = true;
            self.handle_guest_frame(frame);
        }
        if progress && self.port.shared.stop.load(Ordering::Acquire) {
            return true;
        }
        progress |= self.pump_tcp_flows();
        progress |= self.poll_iface();
        progress |= self.pump_tcp_flows();
        progress |= self.expire_flows();
        progress
    }

    fn send_to_guest(&mut self, frame: Vec<u8>) {
        self.port.push_rx(frame);
    }

    fn push_to_interface(&mut self, frame: Vec<u8>) {
        if self.device.rx.len() < 64 {
            self.device.rx.push_back(frame);
        } else {
            lock_stats(&self.port.shared.stats).dropped_frames += 1;
        }
    }

    fn route_destination(&self, dst_ip: Ipv4Addr, dst_port: u16) -> RouteDecision {
        let config = &self.port.shared.config;
        let guest_facing = SocketAddrV4::new(dst_ip, dst_port);
        if dst_ip == config.gateway || dst_ip == config.dns {
            if dst_ip == config.dns && dst_port == 53 {
                let upstream = config.upstream_dns[0];
                return RouteDecision::Forward {
                    host_remote: SocketAddr::V4(SocketAddrV4::new(upstream, 53)),
                    guest_facing,
                };
            }
            if config.allow_host_loopback {
                return RouteDecision::Forward {
                    host_remote: SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, dst_port)),
                    guest_facing,
                };
            }
            return RouteDecision::Reject;
        }
        if is_forbidden_destination(dst_ip) {
            return RouteDecision::Reject;
        }
        RouteDecision::Forward {
            host_remote: SocketAddr::V4(guest_facing),
            guest_facing,
        }
    }

    fn handle_guest_frame(&mut self, mut frame: Vec<u8>) {
        if frame.len() < ETH_HEADER || frame.len() > MAX_FRAME {
            lock_stats(&self.port.shared.stats).malformed_frames += 1;
            return;
        }
        let ethertype = u16::from_be_bytes([frame[12], frame[13]]);
        if ethertype == ETHERTYPE_ARP {
            if parse_arp(&frame).is_some() {
                self.push_to_interface(frame);
            } else {
                lock_stats(&self.port.shared.stats).malformed_frames += 1;
            }
            return;
        }
        if ethertype != ETHERTYPE_IPV4 {
            // IPv6 and other ethertypes are intentionally unsupported.
            return;
        }
        let (src_ip, dst_ip, proto, src_mac, payload_start, payload_end) = {
            let Some(parsed) = parse_ipv4_frame(&frame) else {
                lock_stats(&self.port.shared.stats).malformed_frames += 1;
                return;
            };
            let start = ETH_HEADER + parsed.ip_header_len;
            let end = ETH_HEADER + parsed.total_len;
            (
                parsed.src_ip,
                parsed.dst_ip,
                parsed.proto,
                parsed.src_mac,
                start,
                end,
            )
        };
        if src_mac != [0; 6] && src_mac[0] & 1 == 0 {
            self.guest_mac = Some(src_mac);
        }
        match proto {
            PROTO_UDP => {
                self.handle_guest_udp(&frame, src_ip, dst_ip, src_mac, payload_start, payload_end)
            }
            PROTO_TCP => self.handle_guest_tcp(
                &mut frame,
                src_ip,
                dst_ip,
                src_mac,
                payload_start,
                payload_end,
            ),
            PROTO_ICMP => {
                let config = &self.port.shared.config;
                if dst_ip == config.gateway || dst_ip == config.dns {
                    let gateway_mac = config.mac;
                    if let Some(reply) = build_icmp_echo_reply(&frame, gateway_mac) {
                        self.send_to_guest(reply);
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_guest_udp(
        &mut self,
        frame: &[u8],
        src_ip: Ipv4Addr,
        dst_ip: Ipv4Addr,
        src_mac: [u8; 6],
        payload_start: usize,
        payload_end: usize,
    ) {
        let payload = &frame[payload_start..payload_end];
        let Some((src_port, dst_port, body)) = parse_udp(payload) else {
            lock_stats(&self.port.shared.stats).malformed_frames += 1;
            return;
        };
        if dst_port == 67 && src_port == 68 {
            let dhcp_config = {
                let config = &self.port.shared.config;
                DhcpConfig {
                    guest_ip: config.guest_ip,
                    gateway: config.gateway,
                    dns: config.dns,
                    prefix: config.prefix,
                    broadcast: config.broadcast(),
                }
            };
            let gateway_mac = self.port.shared.config.mac;
            if let Some(Some(reply)) =
                dhcp::maybe_handle_dhcp(payload, src_ip, src_mac, gateway_mac, &dhcp_config)
            {
                lock_stats(&self.port.shared.stats).dhcp_replies += 1;
                self.send_to_guest(reply);
            }
            return;
        }
        let (guest_facing, host_remote) = match self.route_destination(dst_ip, dst_port) {
            RouteDecision::Reject => {
                lock_stats(&self.port.shared.stats).dropped_frames += 1;
                return;
            }
            RouteDecision::Forward {
                guest_facing,
                host_remote,
            } => (guest_facing, host_remote),
        };
        if body.len() > MAX_UDP_PAYLOAD {
            lock_stats(&self.port.shared.stats).dropped_frames += 1;
            return;
        }
        if dst_ip == self.port.shared.config.dns && dst_port == 53 {
            lock_stats(&self.port.shared.stats).dns_queries += 1;
        }
        let key = FlowKey {
            src: SocketAddrV4::new(src_ip, src_port),
            dst: guest_facing,
        };
        let Some(slot) = self.ensure_udp_flow(key, guest_facing, host_remote) else {
            lock_stats(&self.port.shared.stats).dropped_frames += 1;
            return;
        };
        let Some(flow) = self.udp_flows[slot].as_mut() else {
            return;
        };
        match flow.socket.send_to(body, host_remote) {
            Ok(_) => flow.last_activity = Instant::now(),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                lock_stats(&self.port.shared.stats).dropped_frames += 1;
            }
            Err(_) => {
                lock_stats(&self.port.shared.stats).dropped_frames += 1;
            }
        }
    }

    fn ensure_udp_flow(
        &mut self,
        key: FlowKey,
        guest_facing: SocketAddrV4,
        host_remote: SocketAddr,
    ) -> Option<usize> {
        if let Some(&slot) = self.udp_map.get(&key) {
            if let Some(flow) = self.udp_flows[slot].as_mut() {
                flow.last_activity = Instant::now();
            }
            return Some(slot);
        }
        let slot = self.udp_flows.iter().position(Option::is_none)?;
        let mut socket = UdpSocket::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))).ok()?;
        let token = Self::udp_token(slot, self.tcp_flows.len());
        self.poll
            .registry()
            .register(&mut socket, token, Interest::READABLE)
            .ok()?;
        let now = Instant::now();
        self.udp_flows[slot] = Some(UdpFlow {
            key,
            guest_facing,
            host_remote,
            socket,
            last_activity: now,
        });
        self.udp_map.insert(key, slot);
        {
            let mut stats = lock_stats(&self.port.shared.stats);
            stats.udp_flows = self.udp_flows.iter().filter(|flow| flow.is_some()).count();
            stats.udp_flows_total = stats.udp_flows_total.saturating_add(1);
        }
        Some(slot)
    }

    fn destroy_udp_flow(&mut self, slot: usize, mut flow: UdpFlow) {
        if self.udp_map.get(&flow.key) == Some(&slot) {
            self.udp_map.remove(&flow.key);
        }
        let _ = self.poll.registry().deregister(&mut flow.socket);
        drop(flow);
        let mut stats = lock_stats(&self.port.shared.stats);
        let active = self
            .udp_flows
            .iter()
            .filter(|entry| entry.is_some())
            .count();
        stats.udp_flows = active;
    }

    fn handle_guest_tcp(
        &mut self,
        frame: &mut Vec<u8>,
        src_ip: Ipv4Addr,
        dst_ip: Ipv4Addr,
        _src_mac: [u8; 6],
        payload_start: usize,
        payload_end: usize,
    ) {
        let (src_port, dst_port, syn, seq) = {
            let Some(tcp) = parse_tcp(&frame[payload_start..payload_end]) else {
                lock_stats(&self.port.shared.stats).malformed_frames += 1;
                return;
            };
            (tcp.src_port, tcp.dst_port, is_tcp_syn(&tcp), tcp.seq)
        };
        let guest_facing_addr = SocketAddrV4::new(dst_ip, dst_port);
        let key = FlowKey {
            src: SocketAddrV4::new(src_ip, src_port),
            dst: guest_facing_addr,
        };
        if let Some(&slot) = self.tcp_map.get(&key) {
            let proxy_port = match self.tcp_flows[slot].as_ref() {
                Some(flow) if !flow.aborted => flow.proxy_port,
                _ => return,
            };
            let gateway = self.port.shared.config.gateway;
            if rewrite_tcp(frame, src_ip, src_port, gateway, proxy_port).is_some() {
                let frame = std::mem::take(frame);
                self.push_to_interface(frame);
            }
            return;
        }
        if !syn {
            if let RouteDecision::Reject = self.route_destination(dst_ip, dst_port) {
                let config = &self.port.shared.config;
                let guest_mac = self.guest_mac.unwrap_or(_src_mac);
                let tcp_info = parse_tcp(&frame[payload_start..payload_end]);
                if let Some(tcp_info) = tcp_info {
                    if let Some(reset) =
                        build_tcp_reset(guest_mac, config.mac, frame, &tcp_info, dst_ip, src_ip)
                    {
                        self.send_to_guest(reset);
                    }
                }
            }
            let _ = seq;
            return;
        }
        let (host_remote, guest_facing) = match self.route_destination(dst_ip, dst_port) {
            RouteDecision::Reject => {
                let config = &self.port.shared.config;
                let guest_mac = self.guest_mac.unwrap_or(_src_mac);
                let tcp_info = parse_tcp(&frame[payload_start..payload_end]);
                if let Some(tcp_info) = tcp_info {
                    if let Some(reset) =
                        build_tcp_reset(guest_mac, config.mac, frame, &tcp_info, dst_ip, src_ip)
                    {
                        self.send_to_guest(reset);
                    }
                }
                return;
            }
            RouteDecision::Forward {
                host_remote,
                guest_facing,
            } => (host_remote, guest_facing),
        };
        let Some(slot) = self.tcp_flows.iter().position(Option::is_none) else {
            lock_stats(&self.port.shared.stats).dropped_frames += 1;
            return;
        };
        let Some(proxy_port) = self.allocate_proxy_port() else {
            lock_stats(&self.port.shared.stats).dropped_frames += 1;
            return;
        };
        let mut stream = match TcpStream::connect(host_remote) {
            Ok(stream) => stream,
            Err(_) => {
                let config = &self.port.shared.config;
                let guest_mac = self.guest_mac.unwrap_or(_src_mac);
                let tcp_info = parse_tcp(&frame[payload_start..payload_end]);
                if let Some(tcp_info) = tcp_info {
                    if let Some(reset) =
                        build_tcp_reset(guest_mac, config.mac, frame, &tcp_info, dst_ip, src_ip)
                    {
                        self.send_to_guest(reset);
                    }
                }
                return;
            }
        };
        let token = Self::tcp_token(slot);
        if self
            .poll
            .registry()
            .register(&mut stream, token, Interest::WRITABLE)
            .is_err()
        {
            return;
        }
        let mut socket = tcp::Socket::new(
            RingBuffer::new(vec![0u8; TCP_RX_BUFFER]),
            RingBuffer::new(vec![0u8; TCP_TX_BUFFER]),
        );
        socket.set_nagle_enabled(false);
        socket.set_timeout(Some(SmolDuration::from_secs(TCP_IDLE_TIMEOUT.as_secs())));
        if socket.listen(proxy_port).is_err() {
            let _ = self.poll.registry().deregister(&mut stream);
            drop(stream);
            return;
        }
        let handle = self.sockets.add(socket);
        let now = Instant::now();
        let flow = TcpFlow {
            key,
            socket: handle,
            proxy_port,
            guest_facing,
            stream: Some(stream),
            connecting: true,
            host_connected: false,
            host_read_closed: false,
            read_paused: false,
            guest_fin: false,
            guest_close_sent: false,
            host_write_shutdown: false,
            guest_to_host: VecDeque::new(),
            host_to_guest: VecDeque::new(),
            read_interest: false,
            write_interest: true,
            aborted: false,
            abort_poll_done: false,
            last_activity: now,
            created: now,
        };
        self.tcp_flows[slot] = Some(flow);
        self.tcp_map.insert(key, slot);
        self.proxy_ports.insert(proxy_port, slot);
        {
            let mut stats = lock_stats(&self.port.shared.stats);
            stats.tcp_connections = self.tcp_flows.iter().filter(|f| f.is_some()).count();
            stats.tcp_connections_total = stats.tcp_connections_total.saturating_add(1);
        }
        let gateway = self.port.shared.config.gateway;
        if rewrite_tcp(frame, src_ip, src_port, gateway, proxy_port).is_some() {
            let frame = std::mem::take(frame);
            self.push_to_interface(frame);
        }
    }

    fn allocate_proxy_port(&mut self) -> Option<u16> {
        for _ in 0..4096u32 {
            let port = self.next_proxy_port as u16;
            self.next_proxy_port = if self.next_proxy_port >= 65_000 {
                49_152
            } else {
                self.next_proxy_port + 1
            };
            if port < 49_152 || self.proxy_ports.contains_key(&port) {
                continue;
            }
            return Some(port);
        }
        None
    }

    fn pump_tcp_flows(&mut self) -> bool {
        let mut progress = false;
        let now = Instant::now();
        for slot in 0..self.tcp_flows.len() {
            let Some(mut flow) = self.tcp_flows[slot].take() else {
                continue;
            };
            let mut remove = false;
            let mut abort = false;
            let token = Self::tcp_token(slot);

            if flow.aborted {
                let state = self.sockets.get_mut::<tcp::Socket>(flow.socket).state();
                if matches!(state, State::Closed) {
                    if flow.abort_poll_done {
                        remove = true;
                    } else {
                        flow.abort_poll_done = true;
                        progress = true;
                    }
                }
                if remove {
                    self.destroy_tcp_flow(slot, flow);
                } else {
                    self.tcp_flows[slot] = Some(flow);
                }
                continue;
            }

            // Drain data received from the guest into the host write buffer.
            {
                let socket = self.sockets.get_mut::<tcp::Socket>(flow.socket);
                let mut buffer = [0u8; 8192];
                loop {
                    if flow.guest_to_host.len() >= GUEST_TO_HOST_LIMIT {
                        break;
                    }
                    match socket.recv_slice(&mut buffer) {
                        Ok(0) => break,
                        Ok(n) => {
                            flow.guest_to_host.extend(&buffer[..n]);
                            flow.last_activity = now;
                            progress = true;
                            if n < buffer.len() {
                                break;
                            }
                        }
                        Err(RecvError::Finished) => {
                            if !flow.guest_fin {
                                flow.guest_fin = true;
                                progress = true;
                            }
                            break;
                        }
                        Err(_) => break,
                    }
                }
                let state = socket.state();
                if matches!(state, State::Closed | State::TimeWait) {
                    remove = true;
                }
            }
            if remove {
                self.destroy_tcp_flow(slot, flow);
                continue;
            }

            // Flush data from the guest to the host socket once connected. While
            // a non-blocking connect is still pending the bytes stay buffered in
            // guest_to_host; writing early fails with NotConnected on Windows.
            if flow.host_connected && !flow.connecting {
                if let Some(stream) = flow.stream.as_mut() {
                    loop {
                        if flow.guest_to_host.is_empty() {
                            break;
                        }
                        let (first, _) = flow.guest_to_host.as_slices();
                        let written = {
                            let mut writer = &*stream;
                            writer.write(first)
                        };
                        match written {
                            Ok(0) => {
                                abort = true;
                                break;
                            }
                            Ok(n) => {
                                flow.guest_to_host.drain(..n);
                                flow.last_activity = now;
                                progress = true;
                            }
                            Err(error)
                                if matches!(
                                    error.kind(),
                                    io::ErrorKind::WouldBlock | io::ErrorKind::NotConnected
                                ) =>
                            {
                                break;
                            }
                            Err(_) => {
                                abort = true;
                                break;
                            }
                        }
                    }
                }
            }
            if abort {
                self.abort_tcp_flow(&mut flow);
                self.tcp_flows[slot] = Some(flow);
                progress = true;
                continue;
            }

            if flow.host_connected
                && !flow.connecting
                && flow.guest_fin
                && flow.guest_to_host.is_empty()
                && !flow.host_write_shutdown
            {
                if let Some(stream) = flow.stream.as_mut() {
                    let _ = stream.shutdown(Shutdown::Write);
                    flow.host_write_shutdown = true;
                    progress = true;
                }
            }

            // Move host data into the smoltcp socket transmit buffer.
            {
                let socket = self.sockets.get_mut::<tcp::Socket>(flow.socket);
                let mut buffer = [0u8; 8192];
                loop {
                    if flow.host_to_guest.is_empty() || !socket.can_send() {
                        break;
                    }
                    let count = flow.host_to_guest.len().min(buffer.len());
                    for (index, byte) in flow.host_to_guest.iter().take(count).enumerate() {
                        buffer[index] = *byte;
                    }
                    match socket.send_slice(&buffer[..count]) {
                        Ok(0) => break,
                        Ok(sent) => {
                            flow.host_to_guest.drain(..sent);
                            flow.last_activity = now;
                            progress = true;
                        }
                        Err(_) => break,
                    }
                }
                if flow.host_connected
                    && flow.host_read_closed
                    && flow.host_to_guest.is_empty()
                    && !flow.guest_close_sent
                    && (socket.may_send() || socket.state() == State::CloseWait)
                {
                    socket.close();
                    flow.guest_close_sent = true;
                    progress = true;
                }
            }

            // Rearm the host read side after backpressure clears.
            if flow.read_paused
                && flow.host_to_guest.len() < HOST_TO_GUEST_LIMIT / 2
                && !flow.host_read_closed
                && !flow.connecting
            {
                if let Some(stream) = flow.stream.as_mut() {
                    if self
                        .poll
                        .registry()
                        .reregister(stream, token, Interest::READABLE.add(Interest::WRITABLE))
                        .is_ok()
                    {
                        flow.read_paused = false;
                        flow.read_interest = true;
                        flow.write_interest = true;
                        progress = true;
                    }
                }
            }

            // If the host socket can no longer read or write and both paths are
            // drained, drop it while keeping the smoltcp state.
            if flow.host_write_shutdown
                && flow.host_read_closed
                && flow.guest_to_host.is_empty()
                && flow.host_to_guest.is_empty()
            {
                flow.host_connected = false;
            }

            self.tcp_flows[slot] = Some(flow);
        }
        progress
    }

    fn abort_tcp_flow(&mut self, flow: &mut TcpFlow) {
        {
            let socket = self.sockets.get_mut::<tcp::Socket>(flow.socket);
            socket.abort();
        }
        if let Some(mut stream) = flow.stream.take() {
            let _ = self.poll.registry().deregister(&mut stream);
            drop(stream);
        }
        flow.aborted = true;
        flow.abort_poll_done = false;
        flow.connecting = false;
        flow.host_connected = false;
        flow.guest_to_host.clear();
        flow.host_to_guest.clear();
        flow.read_interest = false;
        flow.write_interest = false;
    }

    fn destroy_tcp_flow(&mut self, slot: usize, mut flow: TcpFlow) {
        if self.tcp_map.get(&flow.key) == Some(&slot) {
            self.tcp_map.remove(&flow.key);
        }
        if self.proxy_ports.get(&flow.proxy_port) == Some(&slot) {
            self.proxy_ports.remove(&flow.proxy_port);
        }
        if let Some(mut stream) = flow.stream.take() {
            let _ = self.poll.registry().deregister(&mut stream);
            drop(stream);
        }
        let _ = self.sockets.remove(flow.socket);
        let mut stats = lock_stats(&self.port.shared.stats);
        stats.tcp_connections = self
            .tcp_flows
            .iter()
            .filter(|entry| entry.is_some())
            .count();
    }

    fn handle_tcp_event(&mut self, slot: usize, event: &Event) {
        let Some(mut flow) = self.tcp_flows[slot].take() else {
            return;
        };
        if flow.aborted {
            self.tcp_flows[slot] = Some(flow);
            return;
        }
        let token = Self::tcp_token(slot);
        let mut abort = false;
        let now = Instant::now();
        if flow.connecting {
            if event.is_writable()
                || event.is_readable()
                || event.is_error()
                || event.is_read_closed()
                || event.is_write_closed()
            {
                let mut connected = false;
                let mut connecting = true;
                if let Some(stream) = flow.stream.as_mut() {
                    match stream.take_error() {
                        Ok(None) => match stream.peer_addr() {
                            Ok(_) => {
                                connected = true;
                                connecting = false;
                            }
                            Err(error)
                                if matches!(
                                    error.kind(),
                                    io::ErrorKind::WouldBlock | io::ErrorKind::NotConnected
                                ) => {}
                            Err(_) => {
                                connecting = false;
                                abort = true;
                            }
                        },
                        Ok(Some(_)) | Err(_) => {
                            connecting = false;
                            abort = true;
                        }
                    }
                    if connected {
                        if self
                            .poll
                            .registry()
                            .reregister(stream, token, Interest::READABLE.add(Interest::WRITABLE))
                            .is_err()
                        {
                            abort = true;
                        } else {
                            flow.read_interest = true;
                            flow.write_interest = true;
                        }
                    } else if connecting && event.is_error() {
                        let _ = self
                            .poll
                            .registry()
                            .reregister(stream, token, Interest::WRITABLE);
                    }
                } else {
                    abort = true;
                }
                if connected {
                    flow.connecting = false;
                    flow.host_connected = true;
                    flow.last_activity = now;
                } else if !connecting {
                    abort = true;
                }
            }
        } else if let Some(stream) = flow.stream.as_mut() {
            let mut stream_error = false;
            if (event.is_readable() || event.is_read_closed())
                && !flow.host_read_closed
                && !flow.read_paused
            {
                let mut buffer = [0u8; 8192];
                loop {
                    if flow.host_to_guest.len() >= HOST_TO_GUEST_LIMIT {
                        flow.read_paused = true;
                        break;
                    }
                    match stream.read(&mut buffer) {
                        Ok(0) => {
                            flow.host_read_closed = true;
                            break;
                        }
                        Ok(n) => {
                            flow.host_to_guest.extend(&buffer[..n]);
                            flow.last_activity = now;
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                        Err(_) => {
                            stream_error = true;
                            break;
                        }
                    }
                }
            }
            if event.is_writable() && flow.host_connected && !flow.guest_to_host.is_empty() {
                loop {
                    if flow.guest_to_host.is_empty() {
                        break;
                    }
                    let (first, _) = flow.guest_to_host.as_slices();
                    let written = {
                        let mut writer = &*stream;
                        writer.write(first)
                    };
                    match written {
                        Ok(0) => {
                            stream_error = true;
                            break;
                        }
                        Ok(n) => {
                            flow.guest_to_host.drain(..n);
                            flow.last_activity = now;
                        }
                        Err(error)
                            if matches!(
                                error.kind(),
                                io::ErrorKind::WouldBlock | io::ErrorKind::NotConnected
                            ) =>
                        {
                            break;
                        }
                        Err(_) => {
                            stream_error = true;
                            break;
                        }
                    }
                }
            }
            if event.is_error() || event.is_write_closed() {
                match stream.take_error() {
                    Ok(None) => {
                        if event.is_write_closed() {
                            stream_error = true;
                        }
                    }
                    Ok(Some(_)) | Err(_) => stream_error = true,
                }
            }
            // Do not mark host_read_closed from the event flag alone: when the
            // guest buffer is full (read_paused) the host stream still holds
            // unread bytes. EOF is only recorded when read() returns 0.
            if stream_error {
                abort = true;
            }
        }
        if abort {
            self.abort_tcp_flow(&mut flow);
        }
        self.tcp_flows[slot] = Some(flow);
    }

    fn handle_udp_event(&mut self, slot: usize, event: &Event) {
        if !event.is_readable() {
            return;
        }
        let Some(mut flow) = self.udp_flows[slot].take() else {
            return;
        };
        let guest_mac = self.guest_mac;
        let gateway_mac = self.port.shared.config.mac;
        let mut buffer = [0u8; 2048];
        for _ in 0..MAX_UDP_DATAGRAMS_PER_EVENT {
            match flow.socket.recv_from(&mut buffer) {
                Ok((n, source)) => {
                    if source != flow.host_remote {
                        continue;
                    }
                    flow.last_activity = Instant::now();
                    if n == 0 || n > MAX_UDP_PAYLOAD {
                        continue;
                    }
                    let Some(guest_mac) = guest_mac else {
                        continue;
                    };
                    if let Some(frame) = build_udp_frame(
                        gateway_mac,
                        guest_mac,
                        flow.guest_facing.ip().to_owned(),
                        flow.key.src.ip().to_owned(),
                        flow.guest_facing.port(),
                        flow.key.src.port(),
                        &buffer[..n],
                    ) {
                        self.port.push_rx(frame);
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
        self.udp_flows[slot] = Some(flow);
    }

    fn poll_iface(&mut self) -> bool {
        let now = self.smol_now();
        let result = self.iface.poll(now, &mut self.device, &mut self.sockets);
        let mut progress = result != PollResult::None;
        while let Some(mut frame) = self.device.tx.pop_front() {
            progress = true;
            if frame.len() < ETH_HEADER || frame.len() > MAX_FRAME {
                lock_stats(&self.port.shared.stats).malformed_frames += 1;
                continue;
            }
            let ethertype = u16::from_be_bytes([frame[12], frame[13]]);
            if ethertype == ETHERTYPE_ARP {
                self.send_to_guest(frame);
                continue;
            }
            if ethertype != ETHERTYPE_IPV4 {
                continue;
            }
            let (src_ip, dst_ip, src_port, dst_port) = {
                let Some(parsed) = parse_ipv4_frame(&frame) else {
                    lock_stats(&self.port.shared.stats).malformed_frames += 1;
                    continue;
                };
                if parsed.proto != PROTO_TCP {
                    continue;
                }
                let Some(tcp) = parse_tcp(parsed.payload) else {
                    lock_stats(&self.port.shared.stats).malformed_frames += 1;
                    continue;
                };
                (parsed.src_ip, parsed.dst_ip, tcp.src_port, tcp.dst_port)
            };
            let _ = src_ip;
            let Some(&slot) = self.proxy_ports.get(&src_port) else {
                continue;
            };
            let Some(flow) = self.tcp_flows[slot].as_ref() else {
                continue;
            };
            if dst_ip != *flow.key.src.ip() || dst_port != flow.key.src.port() {
                continue;
            }
            let guest_facing = flow.guest_facing;
            if rewrite_tcp(
                &mut frame,
                guest_facing.ip().to_owned(),
                guest_facing.port(),
                dst_ip,
                dst_port,
            )
            .is_some()
            {
                self.send_to_guest(frame);
            }
        }
        progress
    }

    fn expire_flows(&mut self) -> bool {
        let now = Instant::now();
        let mut progress = false;
        for slot in 0..self.tcp_flows.len() {
            let expired = match self.tcp_flows[slot].as_ref() {
                Some(flow) if !flow.aborted => {
                    if flow.connecting {
                        now.saturating_duration_since(flow.created) >= TCP_CONNECT_TIMEOUT
                    } else {
                        now.saturating_duration_since(flow.last_activity) >= TCP_IDLE_TIMEOUT
                    }
                }
                _ => false,
            };
            if expired {
                if let Some(mut flow) = self.tcp_flows[slot].take() {
                    self.abort_tcp_flow(&mut flow);
                    self.tcp_flows[slot] = Some(flow);
                    progress = true;
                }
            }
        }
        for slot in 0..self.udp_flows.len() {
            let expired = self.udp_flows[slot].as_ref().is_some_and(|flow| {
                now.saturating_duration_since(flow.last_activity) >= UDP_IDLE_TIMEOUT
            });
            if expired {
                if let Some(flow) = self.udp_flows[slot].take() {
                    self.destroy_udp_flow(slot, flow);
                    progress = true;
                }
            }
        }
        progress
    }

    fn close_all_flows(&mut self) {
        for slot in 0..self.tcp_flows.len() {
            if let Some(flow) = self.tcp_flows[slot].take() {
                self.destroy_tcp_flow(slot, flow);
            }
        }
        for slot in 0..self.udp_flows.len() {
            if let Some(flow) = self.udp_flows[slot].take() {
                self.destroy_udp_flow(slot, flow);
            }
        }
        self.tcp_map.clear();
        self.udp_map.clear();
        self.proxy_ports.clear();
        self.device.rx.clear();
        self.device.tx.clear();
        let mut stats = lock_stats(&self.port.shared.stats);
        stats.tcp_connections = 0;
        stats.udp_flows = 0;
    }
}

fn is_forbidden_destination(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_unspecified()
        || octets[0] == 0
        || octets[0] >= 224
        || (octets[0] == 100 && (octets[1] & 0xc0) == 64)
}

fn seed() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0x5245_4d55);
    let pid = u64::from(std::process::id());
    nanos ^ pid.wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

/// Running user-mode network backend.
///
/// Create one with [`NetworkBackend::start`], give its [`NetworkPort`] to the
/// virtio-net device, and keep the backend (or its [`NetworkHandle`]) alive
/// for the lifetime of the VM. Dropping the backend stops the worker and
/// releases every socket and flow.
pub struct NetworkBackend {
    control: NetworkControl,
    port: NetworkPort,
    handle: NetworkHandle,
}

impl NetworkBackend {
    /// Validates `config`, starts the worker thread and returns the backend.
    ///
    /// `pending` is the machine's wake flag; it is set and the current thread
    /// is unparked before each `pending` notification when RX frames need
    /// guest processing.
    pub fn start(config: NetworkConfig, pending: Arc<AtomicBool>) -> io::Result<Self> {
        config.validate()?;
        let poll = Poll::new()?;
        let waker = Arc::new(Waker::new(poll.registry(), WAKER_TOKEN)?);
        let shared = Arc::new(Shared {
            config: config.clone(),
            enabled: AtomicBool::new(config.enabled),
            running: AtomicBool::new(true),
            stop: AtomicBool::new(false),
            reset_flows: AtomicBool::new(false),
            stats: Mutex::new(Stats::default()),
            ingress: FrameQueue::new(MAX_QUEUE_FRAMES, MAX_QUEUE_BYTES),
            egress: FrameQueue::new(MAX_QUEUE_FRAMES, MAX_QUEUE_BYTES),
        });
        let port = NetworkPort {
            shared: shared.clone(),
            waker: waker.clone(),
        };
        let handle = NetworkHandle {
            shared: shared.clone(),
            waker: waker.clone(),
        };
        let worker_port = WorkerPort {
            shared: shared.clone(),
            pending,
            vm: std::thread::current(),
        };
        let worker_poll = poll;
        let worker = std::thread::Builder::new()
            .name("remu-net".to_owned())
            .spawn(move || Worker::new(worker_port, worker_poll).run())?;
        let control = NetworkControl {
            waker,
            shared,
            worker: Some(worker),
        };
        Ok(Self {
            control,
            port,
            handle,
        })
    }

    /// Device-facing frame port.
    pub fn port(&self) -> NetworkPort {
        self.port.clone()
    }

    /// Control and status handle that can be shared with a session API.
    pub fn handle(&self) -> NetworkHandle {
        self.handle.clone()
    }

    /// Current network status.
    pub fn status(&self) -> NetworkStatus {
        self.handle.status()
    }

    /// Stops the worker and releases all network resources.
    pub fn shutdown(mut self) {
        self.control.stop();
    }
}
