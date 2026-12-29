use std::{
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener},
    sync::{atomic::AtomicBool, mpsc, Arc},
    time::{Duration, Instant},
};

use crate::{
    packet::{
        build_ipv4_frame, build_udp_frame, parse_ipv4_frame, parse_tcp, parse_udp,
        transport_checksum, PROTO_ICMP, PROTO_TCP, PROTO_UDP,
    },
    FrameQueue, NetworkBackend, NetworkConfig, NetworkPort,
};

const GUEST_MAC: [u8; 6] = [0x02, 0x00, 0x00, 0x00, 0x00, 0x01];
const GUEST_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 15);
const GATEWAY_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);

fn start(config: NetworkConfig) -> (NetworkBackend, NetworkPort) {
    let backend =
        NetworkBackend::start(config, Arc::new(AtomicBool::new(false))).expect("start backend");
    let port = backend.port();
    (backend, port)
}

fn wait_frame(port: &NetworkPort, timeout: Duration) -> Option<Vec<u8>> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(frame) = port.pop_rx() {
            return Some(frame);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn dhcp_payload(message_type: u8, requested_ip: Option<Ipv4Addr>) -> Vec<u8> {
    let mut payload = vec![0u8; 300];
    payload[0] = 1;
    payload[1] = 1;
    payload[2] = 6;
    payload[4..8].copy_from_slice(&0xabcd_1234u32.to_be_bytes());
    payload[28..34].copy_from_slice(&GUEST_MAC);
    payload[236..240].copy_from_slice(&[99, 130, 83, 99]);
    let mut options = vec![53, 1, message_type];
    if let Some(ip) = requested_ip {
        options.extend([50, 4]);
        options.extend(ip.octets());
    }
    options.extend([54, 4, 10, 0, 2, 2, 255]);
    payload[240..240 + options.len()].copy_from_slice(&options);
    payload.truncate(240 + options.len());
    payload
}

fn dhcp_frame(gateway_mac: [u8; 6], message_type: u8) -> Vec<u8> {
    build_udp_frame(
        GUEST_MAC,
        gateway_mac,
        Ipv4Addr::UNSPECIFIED,
        Ipv4Addr::BROADCAST,
        68,
        67,
        &dhcp_payload(message_type, None),
    )
    .unwrap()
}

fn tcp_syn_frame(gateway_mac: [u8; 6], dst_ip: Ipv4Addr, dst_port: u16) -> Vec<u8> {
    let mut segment = vec![0u8; 20];
    segment[0..2].copy_from_slice(&40000u16.to_be_bytes());
    segment[2..4].copy_from_slice(&dst_port.to_be_bytes());
    segment[4..8].copy_from_slice(&1000u32.to_be_bytes());
    segment[12] = 5 << 4;
    segment[13] = 0x02;
    segment[14..16].copy_from_slice(&64240u16.to_be_bytes());
    let checksum = transport_checksum(GUEST_IP, dst_ip, PROTO_TCP, &segment);
    segment[16..18].copy_from_slice(&checksum.to_be_bytes());
    build_ipv4_frame(
        GUEST_MAC,
        gateway_mac,
        GUEST_IP,
        dst_ip,
        PROTO_TCP,
        64,
        &segment,
    )
    .unwrap()
}

#[test]
fn config_validation_rejects_invalid_values() {
    let config = NetworkConfig::new();
    assert!(config.validate().is_ok());
    assert!(config.clone().with_prefix(0).validate().is_err());
    assert!(config.clone().with_prefix(31).validate().is_err());
    let mut broadcast_mac = config.clone();
    broadcast_mac.mac[0] |= 1;
    assert!(broadcast_mac.validate().is_err());
    assert!(config
        .clone()
        .with_gateway(Ipv4Addr::new(10, 0, 3, 2))
        .validate()
        .is_err());
    assert!(config.clone().with_gateway(GUEST_IP).validate().is_err());
    assert!(config
        .clone()
        .with_upstream_dns(Vec::new())
        .validate()
        .is_err());
    assert!(config
        .clone()
        .with_max_tcp_connections(0)
        .validate()
        .is_err());
    assert!(config.clone().with_max_udp_flows(65).validate().is_err());
    assert!(config.with_allow_host_loopback(true).validate().is_ok());
}

#[test]
fn frame_queue_is_bounded_and_fifo() {
    let queue = FrameQueue::new(2, 100);
    assert!(queue.push(vec![1, 2, 3]));
    assert!(queue.push(vec![4]));
    assert!(!queue.push(vec![5]));
    assert_eq!(queue.dropped(), 1);
    assert_eq!(queue.pop(), Some(vec![1, 2, 3]));
    assert_eq!(queue.pop(), Some(vec![4]));
    assert_eq!(queue.pop(), None);
    assert!(!queue.push(vec![0; 101]));
}

#[test]
fn dhcp_discover_and_request_get_offer_and_ack() {
    let config = NetworkConfig::new();
    let (backend, port) = start(config.clone());
    assert!(port.link_up());
    port.push_tx(dhcp_frame(config.mac, 1));
    let offer = wait_frame(&port, Duration::from_secs(2)).expect("DHCP offer");
    let parsed = parse_ipv4_frame(&offer).unwrap();
    assert_eq!(parsed.proto, PROTO_UDP);
    assert_eq!(parsed.src_ip, GATEWAY_IP);
    let (src_port, dst_port, body) = parse_udp(parsed.payload).unwrap();
    assert_eq!((src_port, dst_port), (67, 68));
    assert_eq!(&body[16..20], &[10, 0, 2, 15]);
    assert!(body[240..].windows(3).any(|w| w == [53, 1, 2]));
    assert!(body[240..].windows(6).any(|w| w == [6, 4, 10, 0, 2, 2]));

    port.push_tx(dhcp_frame(config.mac, 3));
    let ack = wait_frame(&port, Duration::from_secs(2)).expect("DHCP ack");
    let parsed = parse_ipv4_frame(&ack).unwrap();
    let (_, _, body) = parse_udp(parsed.payload).unwrap();
    assert!(body[240..].windows(3).any(|w| w == [53, 1, 5]));
    let status = backend.status();
    assert!(status.dhcp_replies >= 2);
    assert!(status.rx_frames >= 2);
    assert!(status.tx_frames >= 2);
}

#[test]
fn icmp_echo_to_gateway_gets_reply() {
    let config = NetworkConfig::new();
    let (backend, port) = start(config.clone());
    let mut icmp = vec![8, 0, 0, 0, 0x12, 0x34, 0, 1, 1, 2, 3, 4];
    let sum = {
        let mut s = 0u32;
        for chunk in icmp.chunks(2) {
            s += u32::from(if chunk.len() == 2 {
                u16::from_be_bytes([chunk[0], chunk[1]])
            } else {
                u16::from_be_bytes([chunk[0], 0])
            });
        }
        while s >> 16 != 0 {
            s = (s & 0xffff) + (s >> 16);
        }
        !(s as u16)
    };
    icmp[2..4].copy_from_slice(&sum.to_be_bytes());
    let frame = build_ipv4_frame(
        GUEST_MAC, config.mac, GUEST_IP, GATEWAY_IP, PROTO_ICMP, 64, &icmp,
    )
    .unwrap();
    port.push_tx(frame);
    let reply = wait_frame(&port, Duration::from_secs(2)).expect("ICMP reply");
    let parsed = parse_ipv4_frame(&reply).unwrap();
    assert_eq!(parsed.proto, PROTO_ICMP);
    assert_eq!(parsed.src_ip, GATEWAY_IP);
    assert_eq!(parsed.dst_ip, GUEST_IP);
    assert_eq!(parsed.payload[0], 0);
    assert!(backend.status().tx_frames >= 1);
}

#[test]
fn malformed_frames_are_dropped_without_crashing() {
    let config = NetworkConfig::new();
    let (backend, port) = start(config.clone());
    port.push_tx(vec![0u8; 3]);
    port.push_tx(vec![0u8; 14]);
    let mut bad = tcp_syn_frame(config.mac, Ipv4Addr::new(93, 184, 216, 34), 80);
    bad[14 + 10] ^= 0xff;
    port.push_tx(bad);
    // Oversized frame is rejected before entering the queue.
    assert!(!port.push_tx(vec![0u8; 2000]));
    assert!(wait_frame(&port, Duration::from_millis(100)).is_none());
    let status = backend.status();
    assert!(status.malformed_frames >= 3);
}

#[test]
fn rejected_destinations_get_tcp_reset() {
    let config = NetworkConfig::new();
    let (backend, port) = start(config.clone());
    // Private destination outside the gateway is blocked by default.
    port.push_tx(tcp_syn_frame(config.mac, Ipv4Addr::new(192, 168, 1, 1), 80));
    let reset = wait_frame(&port, Duration::from_secs(2)).expect("external reset");
    let parsed = parse_ipv4_frame(&reset).unwrap();
    assert_eq!(parsed.src_ip, Ipv4Addr::new(192, 168, 1, 1));
    assert_eq!(parsed.dst_ip, GUEST_IP);
    let tcp = parse_tcp(parsed.payload).unwrap();
    assert_eq!(tcp.flags & 0x04, 0x04, "RST flag");
    assert_eq!(tcp.flags & 0x10, 0x10, "ACK flag");
    let status = backend.status();
    assert_eq!(status.tcp_connections_total, 0);

    // Gateway services are not exposed to the guest without explicit opt-in.
    port.push_tx(tcp_syn_frame(config.mac, GATEWAY_IP, 8080));
    let reset = wait_frame(&port, Duration::from_secs(2)).expect("gateway reset");
    let parsed = parse_ipv4_frame(&reset).unwrap();
    assert_eq!(parsed.src_ip, GATEWAY_IP);
    let tcp = parse_tcp(parsed.payload).unwrap();
    assert_eq!(tcp.flags & 0x04, 0x04);
}

#[test]
fn disable_and_shutdown_release_resources() {
    let config = NetworkConfig::new();
    let (backend, port) = start(config.clone());
    let handle = backend.handle();
    handle.set_enabled(false);
    let deadline = Instant::now() + Duration::from_secs(2);
    while port.link_up() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!port.link_up());
    // Frames are not answered while the link is down.
    port.push_tx(dhcp_frame(config.mac, 1));
    assert!(wait_frame(&port, Duration::from_millis(150)).is_none());
    handle.set_enabled(true);
    let deadline = Instant::now() + Duration::from_secs(2);
    while !port.link_up() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(port.link_up());
    port.push_tx(dhcp_frame(config.mac, 1));
    assert!(wait_frame(&port, Duration::from_secs(2)).is_some());

    let status = backend.status();
    assert_eq!(status.tcp_connections, 0);
    assert_eq!(status.udp_flows, 0);
    backend.shutdown();
}

fn arp_request() -> Vec<u8> {
    let mut frame = vec![0u8; 42];
    frame[0..6].fill(0xff);
    frame[6..12].copy_from_slice(&GUEST_MAC);
    frame[12..14].copy_from_slice(&0x0806u16.to_be_bytes());
    let arp = &mut frame[14..];
    arp[0..2].copy_from_slice(&1u16.to_be_bytes());
    arp[2..4].copy_from_slice(&0x0800u16.to_be_bytes());
    arp[4] = 6;
    arp[5] = 4;
    arp[6..8].copy_from_slice(&1u16.to_be_bytes());
    arp[8..14].copy_from_slice(&GUEST_MAC);
    arp[14..18].copy_from_slice(&GUEST_IP.octets());
    arp[24..28].copy_from_slice(&GATEWAY_IP.octets());
    frame
}

fn answer_arp_request(port: &NetworkPort, gateway_mac: [u8; 6], request: &[u8]) -> bool {
    if request.len() < 42
        || u16::from_be_bytes([request[12], request[13]]) != 0x0806
        || u16::from_be_bytes([request[20], request[21]]) != 1
        || request[38..42] != GUEST_IP.octets()
    {
        return false;
    }
    let mut reply = vec![0u8; 42];
    reply[0..6].copy_from_slice(&request[22..28]);
    reply[6..12].copy_from_slice(&gateway_mac);
    reply[12..14].copy_from_slice(&0x0806u16.to_be_bytes());
    let arp = &mut reply[14..];
    arp[0..2].copy_from_slice(&1u16.to_be_bytes());
    arp[2..4].copy_from_slice(&0x0800u16.to_be_bytes());
    arp[4] = 6;
    arp[5] = 4;
    arp[6..8].copy_from_slice(&2u16.to_be_bytes());
    arp[8..14].copy_from_slice(&gateway_mac);
    arp[14..18].copy_from_slice(&GATEWAY_IP.octets());
    arp[18..24].copy_from_slice(&request[22..28]);
    arp[24..28].copy_from_slice(&GUEST_IP.octets());
    port.push_tx(reply);
    true
}

fn tcp_frame(
    gateway_mac: [u8; 6],
    src_port: u16,
    dst_port: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    payload: &[u8],
) -> Vec<u8> {
    let mut segment = vec![0u8; 20 + payload.len()];
    segment[0..2].copy_from_slice(&src_port.to_be_bytes());
    segment[2..4].copy_from_slice(&dst_port.to_be_bytes());
    segment[4..8].copy_from_slice(&seq.to_be_bytes());
    segment[8..12].copy_from_slice(&ack.to_be_bytes());
    segment[12] = 5 << 4;
    segment[13] = flags;
    segment[14..16].copy_from_slice(&64240u16.to_be_bytes());
    segment[20..].copy_from_slice(payload);
    let checksum = transport_checksum(GUEST_IP, GATEWAY_IP, PROTO_TCP, &segment);
    segment[16..18].copy_from_slice(&checksum.to_be_bytes());
    build_ipv4_frame(
        GUEST_MAC,
        gateway_mac,
        GUEST_IP,
        GATEWAY_IP,
        PROTO_TCP,
        64,
        &segment,
    )
    .unwrap()
}

fn wait_tcp_frame(
    port: &NetworkPort,
    gateway_mac: [u8; 6],
    timeout: Duration,
    predicate: impl Fn(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(frame) = port.pop_rx() {
            if answer_arp_request(port, gateway_mac, &frame) {
                continue;
            }
            if predicate(&frame) {
                return Some(frame);
            }
            continue;
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn tcp_proxy_roundtrip_and_shutdown_cleanup() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind host listener");
    let host_port = listener.local_addr().unwrap().port();
    let (done_tx, done_rx) = mpsc::channel();
    let server = std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        let _ = done_tx.send(false);
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(_) => {
                    let _ = done_tx.send(false);
                    return;
                }
            }
        };
        stream.set_nonblocking(true).unwrap();
        let mut request = Vec::new();
        let mut buffer = [0u8; 64];
        let mut replied = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            match stream.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    request.extend_from_slice(&buffer[..n]);
                    if request.windows(4).any(|w| w == b"ping") {
                        replied = stream.write_all(b"pong\n").is_ok();
                        break;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(_) => break,
            }
        }
        // After backend shutdown the bridged host connection must be closed.
        let mut closed = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            match stream.read(&mut buffer) {
                Ok(0) => {
                    closed = true;
                    break;
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(_) => break,
            }
        }
        let _ = done_tx.send(replied && closed);
    });

    let config = NetworkConfig::new().with_allow_host_loopback(true);
    let (backend, port) = start(config.clone());
    let handle = backend.handle();
    port.push_tx(arp_request());
    let arp_reply = wait_frame(&port, Duration::from_secs(2)).expect("ARP reply");
    assert_eq!(u16::from_be_bytes([arp_reply[12], arp_reply[13]]), 0x0806);

    let client_port = 40000u16;
    let client_isn = 1000u32;
    port.push_tx(tcp_frame(
        config.mac,
        client_port,
        host_port,
        client_isn,
        0,
        0x02,
        b"",
    ));
    let syn_ack = wait_tcp_frame(&port, config.mac, Duration::from_secs(3), |frame| {
        parse_ipv4_frame(frame)
            .and_then(|parsed| parse_tcp(parsed.payload).map(|tcp| tcp.flags & 0x12 == 0x12))
            .unwrap_or(false)
    })
    .expect("SYN-ACK");
    let parsed = parse_ipv4_frame(&syn_ack).unwrap();
    assert_eq!(parsed.src_ip, GATEWAY_IP);
    let syn_tcp = parse_tcp(parsed.payload).unwrap();
    assert_eq!(syn_tcp.src_port, host_port);
    assert_eq!(syn_tcp.dst_port, client_port);
    let server_seq = syn_tcp.seq.wrapping_add(1);
    let client_seq = client_isn.wrapping_add(1);

    port.push_tx(tcp_frame(
        config.mac,
        client_port,
        host_port,
        client_seq,
        server_seq,
        0x10,
        b"",
    ));
    port.push_tx(tcp_frame(
        config.mac,
        client_port,
        host_port,
        client_seq,
        server_seq,
        0x18,
        b"ping",
    ));
    let response = wait_tcp_frame(&port, config.mac, Duration::from_secs(3), |frame| {
        let Some(parsed) = parse_ipv4_frame(frame) else {
            return false;
        };
        if parsed.proto != PROTO_TCP {
            return false;
        }
        let header = usize::from(parsed.payload[12] >> 4) * 4;
        parsed.payload.len() > header && parsed.payload[header..].windows(4).any(|w| w == b"pong")
    })
    .expect("proxied response");
    let parsed = parse_ipv4_frame(&response).unwrap();
    assert_eq!(parsed.src_ip, GATEWAY_IP);
    let response_tcp = parse_tcp(parsed.payload).unwrap();
    assert_eq!(response_tcp.src_port, host_port);
    assert_eq!(response_tcp.dst_port, client_port);
    assert!(backend.status().tcp_connections_total >= 1);

    backend.shutdown();
    let status = handle.status();
    assert!(!status.running);
    assert!(!status.link_up);
    assert_eq!(status.tcp_connections, 0);
    assert_eq!(status.udp_flows, 0);
    assert!(
        done_rx
            .recv_timeout(Duration::from_secs(7))
            .expect("server cleanup"),
        "server must receive the request, reply, and see the bridged connection close on shutdown"
    );
    server.join().unwrap();
}
