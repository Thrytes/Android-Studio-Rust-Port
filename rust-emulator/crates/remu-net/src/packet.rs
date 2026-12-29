//! Ethernet/IPv4/TCP/UDP parsing, validation and frame rewriting.
//!
//! All parsers are bounds-checked and never trust lengths or header fields
//! from the guest. Rewrites preserve TCP options and URN fields by editing
//! the existing frame in place and recomputing checksums.

use std::net::Ipv4Addr;

/// Ethernet header length (without FCS).
pub(crate) const ETH_HEADER: usize = 14;
/// IPv4 protocol number for ICMP.
pub(crate) const PROTO_ICMP: u8 = 1;
/// IPv4 protocol number for TCP.
pub(crate) const PROTO_TCP: u8 = 6;
/// IPv4 protocol number for UDP.
pub(crate) const PROTO_UDP: u8 = 17;
/// EtherType IPv4.
pub(crate) const ETHERTYPE_IPV4: u16 = 0x0800;
/// EtherType ARP.
pub(crate) const ETHERTYPE_ARP: u16 = 0x0806;
/// Maximum IPv4 MTU accepted from or sent to the guest.
pub(crate) const MAX_IP_MTU: usize = 1500;
/// Maximum Ethernet frame size without FCS.
pub(crate) const MAX_FRAME: usize = ETH_HEADER + MAX_IP_MTU;

/// One parsed, validated IPv4 Ethernet frame.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ipv4Frame<'a> {
    /// Source MAC.
    pub src_mac: [u8; 6],
    /// IPv4 source address.
    pub src_ip: Ipv4Addr,
    /// IPv4 destination address.
    pub dst_ip: Ipv4Addr,
    /// IPv4 protocol number.
    pub proto: u8,
    /// IPv4 header length in bytes.
    pub ip_header_len: usize,
    /// Total IPv4 packet length in bytes.
    pub total_len: usize,
    /// The transport payload (IPv4 total length minus header).
    pub payload: &'a [u8],
}

/// Returns the IPv4 frame ethertype and validates the IPv4 header.
///
/// Rejects non-IPv4 frames, truncated headers, bad header checksums, IP
/// fragments and payloads larger than [`MAX_IP_MTU`].
pub(crate) fn parse_ipv4_frame(frame: &[u8]) -> Option<Ipv4Frame<'_>> {
    if frame.len() < ETH_HEADER + 20 || frame.len() > MAX_FRAME {
        return None;
    }
    if u16::from_be_bytes([frame[12], frame[13]]) != ETHERTYPE_IPV4 {
        return None;
    }
    let ip = &frame[ETH_HEADER..];
    if ip[0] >> 4 != 4 {
        return None;
    }
    let ihl = usize::from(ip[0] & 0x0f) * 4;
    if ihl < 20 || ihl > ip.len() {
        return None;
    }
    let total_len = usize::from(u16::from_be_bytes([ip[2], ip[3]]));
    if total_len < ihl || total_len > MAX_IP_MTU || ETH_HEADER + total_len > frame.len() {
        return None;
    }
    // Reject IP fragments: transport proxies only handle whole datagrams.
    let flags_frag = u16::from_be_bytes([ip[6], ip[7]]);
    if flags_frag & 0x3fff != 0 {
        return None;
    }
    if !ipv4_checksum_valid(&ip[..ihl]) {
        return None;
    }
    let mut src = [0u8; 4];
    let mut dst = [0u8; 4];
    src.copy_from_slice(&ip[12..16]);
    dst.copy_from_slice(&ip[16..20]);
    let mut src_mac = [0u8; 6];
    src_mac.copy_from_slice(&frame[6..12]);
    Some(Ipv4Frame {
        src_mac,
        src_ip: Ipv4Addr::from(src),
        dst_ip: Ipv4Addr::from(dst),
        proto: ip[9],
        ip_header_len: ihl,
        total_len,
        payload: &ip[ihl..total_len],
    })
}

/// Returns true for an Ethernet ARP frame with a complete payload.
pub(crate) fn parse_arp(frame: &[u8]) -> Option<()> {
    if frame.len() < ETH_HEADER + 28 || frame.len() > MAX_FRAME {
        return None;
    }
    if u16::from_be_bytes([frame[12], frame[13]]) != ETHERTYPE_ARP {
        return None;
    }
    Some(())
}

/// Parses a TCP header with bounds checking; returns the payload slice.
pub(crate) fn parse_tcp(payload: &[u8]) -> Option<TcpHeader> {
    if payload.len() < 20 {
        return None;
    }
    let data_offset = usize::from(payload[12] >> 4) * 4;
    if data_offset < 20 || data_offset > payload.len() {
        return None;
    }
    let src_port = u16::from_be_bytes([payload[0], payload[1]]);
    let dst_port = u16::from_be_bytes([payload[2], payload[3]]);
    Some(TcpHeader {
        src_port,
        dst_port,
        seq: u32::from_be_bytes([payload[4], payload[5], payload[6], payload[7]]),
        flags: payload[13],
    })
}

/// Validated TCP header view.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TcpHeader {
    /// Source port.
    pub src_port: u16,
    /// Destination port.
    pub dst_port: u16,
    /// Sequence number.
    pub seq: u32,
    /// TCP flags byte.
    pub flags: u8,
}

/// Parses a UDP header and returns `(src_port, dst_port, payload)`.
pub(crate) fn parse_udp(payload: &[u8]) -> Option<(u16, u16, &[u8])> {
    if payload.len() < 8 {
        return None;
    }
    let src_port = u16::from_be_bytes([payload[0], payload[1]]);
    let dst_port = u16::from_be_bytes([payload[2], payload[3]]);
    let length = usize::from(u16::from_be_bytes([payload[4], payload[5]]));
    if length < 8 || length > payload.len() {
        return None;
    }
    Some((src_port, dst_port, &payload[8..length]))
}

/// Returns true for a TCP SYN without ACK.
pub(crate) fn is_tcp_syn(header: &TcpHeader) -> bool {
    header.flags & 0x02 != 0 && header.flags & 0x10 == 0
}

/// Standard ones-complement sum used by IPv4, TCP, UDP and ICMP.
fn checksum_sum(bytes: &[u8]) -> u32 {
    let mut sum = 0u32;
    for chunk in bytes.chunks(2) {
        let word = if chunk.len() == 2 {
            u16::from_be_bytes([chunk[0], chunk[1]])
        } else {
            u16::from_be_bytes([chunk[0], 0])
        };
        sum += u32::from(word);
        sum = (sum & 0xffff) + (sum >> 16);
    }
    sum
}

/// Computes an IPv4 header checksum over a header whose checksum field is zero.
pub(crate) fn ipv4_checksum(header: &[u8]) -> u16 {
    let sum = checksum_sum(header);
    let folded = (sum & 0xffff) + (sum >> 16);
    !(folded as u16)
}

/// Validates an IPv4 header including its checksum field.
pub(crate) fn ipv4_checksum_valid(header: &[u8]) -> bool {
    let sum = checksum_sum(header);
    ((sum & 0xffff) + (sum >> 16)) as u16 == 0xffff
}

/// Computes a TCP/UDP checksum over the pseudo header and segment. The
/// segment's checksum field must be zero before calling.
pub(crate) fn transport_checksum(src: Ipv4Addr, dst: Ipv4Addr, proto: u8, segment: &[u8]) -> u16 {
    let mut pseudo = [0u8; 12];
    pseudo[..4].copy_from_slice(&src.octets());
    pseudo[4..8].copy_from_slice(&dst.octets());
    pseudo[8] = 0;
    pseudo[9] = proto;
    let len = segment.len() as u16;
    pseudo[10..12].copy_from_slice(&len.to_be_bytes());
    let mut sum = checksum_sum(&pseudo);
    sum += checksum_sum(segment);
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn read_ip(frame: &[u8]) -> Option<(usize, Ipv4Addr, Ipv4Addr)> {
    let parsed = parse_ipv4_frame(frame)?;
    Some((parsed.ip_header_len, parsed.src_ip, parsed.dst_ip))
}

/// Rewrites the IPv4/TCP source/destination addresses and ports of a frame in
/// place and recomputes both checksums. Existing TCP options are preserved.
pub(crate) fn rewrite_tcp(
    frame: &mut [u8],
    new_src_ip: Ipv4Addr,
    new_src_port: u16,
    new_dst_ip: Ipv4Addr,
    new_dst_port: u16,
) -> Option<()> {
    let (ihl, _, _) = read_ip(frame)?;
    let total_len = usize::from(u16::from_be_bytes([
        frame[ETH_HEADER + 2],
        frame[ETH_HEADER + 3],
    ]));
    if ihl + 20 > total_len || ETH_HEADER + total_len > frame.len() {
        return None;
    }
    let tcp = ETH_HEADER + ihl;
    frame[ETH_HEADER + 12..ETH_HEADER + 16].copy_from_slice(&new_src_ip.octets());
    frame[ETH_HEADER + 16..ETH_HEADER + 20].copy_from_slice(&new_dst_ip.octets());
    frame[tcp..tcp + 2].copy_from_slice(&new_src_port.to_be_bytes());
    frame[tcp + 2..tcp + 4].copy_from_slice(&new_dst_port.to_be_bytes());
    // IPv4 header checksum.
    frame[ETH_HEADER + 10] = 0;
    frame[ETH_HEADER + 11] = 0;
    let ip_checksum = ipv4_checksum(&frame[ETH_HEADER..ETH_HEADER + ihl]);
    frame[ETH_HEADER + 10..ETH_HEADER + 12].copy_from_slice(&ip_checksum.to_be_bytes());
    // TCP checksum.
    frame[tcp + 16] = 0;
    frame[tcp + 17] = 0;
    let tcp_checksum = transport_checksum(
        new_src_ip,
        new_dst_ip,
        PROTO_TCP,
        &frame[tcp..ETH_HEADER + total_len],
    );
    frame[tcp + 16..tcp + 18].copy_from_slice(&tcp_checksum.to_be_bytes());
    Some(())
}

/// Builds an Ethernet + IPv4 + UDP frame.
pub(crate) fn build_udp_frame(
    src_mac: [u8; 6],
    dst_mac: [u8; 6],
    src_ip: Ipv4Addr,
    dst_ip: Ipv4Addr,
    src_port: u16,
    dst_port: u16,
    payload: &[u8],
) -> Option<Vec<u8>> {
    let udp_len = 8usize.checked_add(payload.len())?;
    if udp_len > u16::MAX as usize || ETH_HEADER + 20 + udp_len > MAX_FRAME {
        return None;
    }
    let mut udp = vec![0u8; udp_len];
    udp[0..2].copy_from_slice(&src_port.to_be_bytes());
    udp[2..4].copy_from_slice(&dst_port.to_be_bytes());
    udp[4..6].copy_from_slice(&(udp_len as u16).to_be_bytes());
    udp[8..].copy_from_slice(payload);
    let mut checksum = transport_checksum(src_ip, dst_ip, PROTO_UDP, &udp);
    if checksum == 0 {
        checksum = 0xffff;
    }
    udp[6..8].copy_from_slice(&checksum.to_be_bytes());
    build_ipv4_frame(src_mac, dst_mac, src_ip, dst_ip, PROTO_UDP, 64, &udp)
}

/// Builds an Ethernet + IPv4 frame from a transport segment.
pub(crate) fn build_ipv4_frame(
    src_mac: [u8; 6],
    dst_mac: [u8; 6],
    src_ip: Ipv4Addr,
    dst_ip: Ipv4Addr,
    proto: u8,
    ttl: u8,
    payload: &[u8],
) -> Option<Vec<u8>> {
    let total = 20usize.checked_add(payload.len())?;
    if total > MAX_IP_MTU {
        return None;
    }
    let mut frame = vec![0u8; ETH_HEADER + total];
    frame[0..6].copy_from_slice(&dst_mac);
    frame[6..12].copy_from_slice(&src_mac);
    frame[12..14].copy_from_slice(&ETHERTYPE_IPV4.to_be_bytes());
    let ip = &mut frame[ETH_HEADER..];
    ip[0] = 0x45;
    ip[1] = 0;
    ip[2..4].copy_from_slice(&(total as u16).to_be_bytes());
    ip[4..6].copy_from_slice(&0x5245u16.to_be_bytes());
    ip[6] = 0x40; // Don't fragment.
    ip[8] = ttl;
    ip[9] = proto;
    ip[12..16].copy_from_slice(&src_ip.octets());
    ip[16..20].copy_from_slice(&dst_ip.octets());
    ip[20..].copy_from_slice(payload);
    let checksum = ipv4_checksum(&ip[..20]);
    ip[10..12].copy_from_slice(&checksum.to_be_bytes());
    Some(frame)
}

/// Builds a TCP RST|ACK response for a guest SYN to a rejected destination.
pub(crate) fn build_tcp_reset(
    guest_mac: [u8; 6],
    gateway_mac: [u8; 6],
    frame: &[u8],
    header: &TcpHeader,
    remote_ip: Ipv4Addr,
    guest_ip: Ipv4Addr,
) -> Option<Vec<u8>> {
    let parsed = parse_ipv4_frame(frame)?;
    let mut seg = vec![0u8; 20];
    seg[0..2].copy_from_slice(&header.dst_port.to_be_bytes());
    seg[2..4].copy_from_slice(&header.src_port.to_be_bytes());
    seg[4..8].copy_from_slice(&0u32.to_be_bytes());
    let ack = header.seq.wrapping_add(1);
    seg[8..12].copy_from_slice(&ack.to_be_bytes());
    seg[12] = 5 << 4;
    seg[13] = 0x14; // RST | ACK
    seg[14..16].copy_from_slice(&0u16.to_be_bytes());
    let mut checksum = transport_checksum(remote_ip, guest_ip, PROTO_TCP, &seg);
    if checksum == 0 {
        checksum = 0xffff;
    }
    seg[16..18].copy_from_slice(&checksum.to_be_bytes());
    let _ = parsed;
    build_ipv4_frame(
        gateway_mac,
        guest_mac,
        remote_ip,
        guest_ip,
        PROTO_TCP,
        64,
        &seg,
    )
}

/// Builds an ICMP echo reply for a guest ping to the gateway.
pub(crate) fn build_icmp_echo_reply(frame: &[u8], gateway_mac: [u8; 6]) -> Option<Vec<u8>> {
    let parsed = parse_ipv4_frame(frame)?;
    if parsed.proto != PROTO_ICMP {
        return None;
    }
    let icmp = parsed.payload;
    if icmp.len() < 8 || icmp[0] != 8 || icmp[1] != 0 {
        return None;
    }
    let mut reply = icmp.to_vec();
    reply[0] = 0;
    reply[2] = 0;
    reply[3] = 0;
    let sum = checksum_sum(&reply);
    let folded = ((sum & 0xffff) + (sum >> 16)) as u16;
    let checksum = !folded;
    reply[2..4].copy_from_slice(&checksum.to_be_bytes());
    build_ipv4_frame(
        gateway_mac,
        parsed.src_mac,
        parsed.dst_ip,
        parsed.src_ip,
        PROTO_ICMP,
        64,
        &reply,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tcp_frame() -> Vec<u8> {
        let mut seg = vec![0u8; 20 + 3];
        seg[0..2].copy_from_slice(&12345u16.to_be_bytes());
        seg[2..4].copy_from_slice(&80u16.to_be_bytes());
        seg[4..8].copy_from_slice(&77u32.to_be_bytes());
        seg[12] = 5 << 4;
        seg[13] = 0x02;
        seg[14..16].copy_from_slice(&64240u16.to_be_bytes());
        seg[20..].copy_from_slice(b"abc");
        let mut checksum = transport_checksum(
            Ipv4Addr::new(10, 0, 2, 15),
            Ipv4Addr::new(93, 184, 216, 34),
            PROTO_TCP,
            &seg,
        );
        if checksum == 0 {
            checksum = 0xffff;
        }
        seg[16..18].copy_from_slice(&checksum.to_be_bytes());
        build_ipv4_frame(
            [1, 2, 3, 4, 5, 6],
            [0x52, 0x54, 0, 0x12, 0x34, 0x56],
            Ipv4Addr::new(10, 0, 2, 15),
            Ipv4Addr::new(93, 184, 216, 34),
            PROTO_TCP,
            64,
            &seg,
        )
        .unwrap()
    }

    #[test]
    fn parses_and_rewrites_tcp_preserving_payload() {
        let mut frame = sample_tcp_frame();
        let parsed = parse_ipv4_frame(&frame).unwrap();
        let tcp = parse_tcp(parsed.payload).unwrap();
        assert_eq!(tcp.src_port, 12345);
        assert_eq!(tcp.dst_port, 80);
        assert_eq!(&parsed.payload[20..], b"abc");
        rewrite_tcp(
            &mut frame,
            Ipv4Addr::new(10, 0, 2, 15),
            12345,
            Ipv4Addr::new(10, 0, 2, 2),
            49152,
        )
        .unwrap();
        let parsed = parse_ipv4_frame(&frame).unwrap();
        assert_eq!(parsed.dst_ip, Ipv4Addr::new(10, 0, 2, 2));
        let tcp = parse_tcp(parsed.payload).unwrap();
        assert_eq!(tcp.dst_port, 49152);
        assert_eq!(&parsed.payload[20..], b"abc");
        assert_eq!(tcp.seq, 77);
    }

    #[test]
    fn rejects_bad_lengths_checksums_and_fragments() {
        let frame = sample_tcp_frame();
        assert!(parse_ipv4_frame(&frame[..20]).is_none());
        let mut bad = frame.clone();
        bad[ETH_HEADER + 10] ^= 0xff;
        assert!(parse_ipv4_frame(&bad).is_none());
        let mut frag = frame.clone();
        frag[ETH_HEADER + 6] |= 0x20;
        // Recompute the header checksum so only fragmentation rejects it.
        frag[ETH_HEADER + 10] = 0;
        frag[ETH_HEADER + 11] = 0;
        let sum = ipv4_checksum(&frag[ETH_HEADER..ETH_HEADER + 20]);
        frag[ETH_HEADER + 10..ETH_HEADER + 12].copy_from_slice(&sum.to_be_bytes());
        assert!(parse_ipv4_frame(&frag).is_none());
        let mut trunc = frame.clone();
        trunc[ETH_HEADER + 3] = trunc[ETH_HEADER + 3].wrapping_add(1);
        assert!(parse_ipv4_frame(&trunc).is_none());
    }

    #[test]
    fn validates_udp_bounds_and_builds_checked_frames() {
        let payload = b"hello";
        let frame = build_udp_frame(
            [1, 2, 3, 4, 5, 6],
            [0x52, 0x54, 0, 0x12, 0x34, 0x56],
            Ipv4Addr::new(10, 0, 2, 2),
            Ipv4Addr::new(10, 0, 2, 15),
            53,
            5353,
            payload,
        )
        .unwrap();
        let parsed = parse_ipv4_frame(&frame).unwrap();
        let (src, dst, body) = parse_udp(parsed.payload).unwrap();
        assert_eq!((src, dst, body), (53, 5353, payload.as_slice()));
        assert!(parse_udp(&[0; 7]).is_none());
        let mut bad = parsed.payload.to_vec();
        bad[4..6].copy_from_slice(&100u16.to_be_bytes());
        assert!(parse_udp(&bad).is_none());
    }

    #[test]
    fn icmp_echo_reply_swaps_addresses_and_checksum() {
        let mut icmp = vec![8, 0, 0, 0, 0x12, 0x34, 0, 1, 1, 2, 3, 4];
        let sum = checksum_sum(&icmp);
        let checksum = !(((sum & 0xffff) + (sum >> 16)) as u16);
        icmp[2..4].copy_from_slice(&checksum.to_be_bytes());
        let frame = build_ipv4_frame(
            [1, 2, 3, 4, 5, 6],
            [0x52, 0x54, 0, 0x12, 0x34, 0x56],
            Ipv4Addr::new(10, 0, 2, 15),
            Ipv4Addr::new(10, 0, 2, 2),
            PROTO_ICMP,
            64,
            &icmp,
        )
        .unwrap();
        let reply = build_icmp_echo_reply(&frame, [0x52, 0x54, 0, 0x12, 0x34, 0x56]).unwrap();
        let parsed = parse_ipv4_frame(&reply).unwrap();
        assert_eq!(parsed.src_ip, Ipv4Addr::new(10, 0, 2, 2));
        assert_eq!(parsed.dst_ip, Ipv4Addr::new(10, 0, 2, 15));
        assert_eq!(parsed.payload[0], 0);
        let sum = checksum_sum(parsed.payload);
        assert_eq!(((sum & 0xffff) + (sum >> 16)) as u16, 0xffff);
    }
}
