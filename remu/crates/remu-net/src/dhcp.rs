//! Minimal IPv4 DHCP server for the user-mode network.
//!
//! Serves exactly one lease to the configured guest address with the gateway
//! as router and DNS server. Replies are built as complete Ethernet frames.

use std::net::Ipv4Addr;

use crate::packet::{build_udp_frame, parse_udp};

const BOOTP_MIN: usize = 240;
const MAGIC_COOKIE: [u8; 4] = [99, 130, 83, 99];
const DHCP_SERVER_PORT: u16 = 67;
const DHCP_CLIENT_PORT: u16 = 68;
const DHCP_DISCOVER: u8 = 1;
const DHCP_OFFER: u8 = 2;
const DHCP_REQUEST: u8 = 3;
const DHCP_ACK: u8 = 5;
const DHCP_NAK: u8 = 6;

/// Parameters needed to answer DHCP requests.
#[derive(Debug, Clone)]
pub(crate) struct DhcpConfig {
    /// Address offered to the guest.
    pub guest_ip: Ipv4Addr,
    /// Gateway, DHCP server and DNS address.
    pub gateway: Ipv4Addr,
    /// DNS address advertised to the guest.
    pub dns: Ipv4Addr,
    /// Prefix length.
    pub prefix: u8,
    /// Broadcast address.
    pub broadcast: Ipv4Addr,
}

/// Parses and answers a DHCP client message.
///
/// `payload` is the UDP payload of a frame addressed to port 67, `src_ip` is
/// the IPv4 source address (0.0.0.0 during discover), and `client_mac` is the
/// Ethernet source MAC. Returns the complete Ethernet reply frame.
pub(crate) fn handle_dhcp(
    payload: &[u8],
    src_ip: Ipv4Addr,
    client_mac: [u8; 6],
    gateway_mac: [u8; 6],
    cfg: &DhcpConfig,
) -> Option<Vec<u8>> {
    if payload.len() < BOOTP_MIN || payload[0] != 1 || payload[1] != 1 || payload[2] != 6 {
        return None;
    }
    if payload[236..240] != MAGIC_COOKIE {
        return None;
    }
    let mut message_type = None;
    let mut requested_ip = None;
    let mut server_id = None;
    let mut index = 240usize;
    while index < payload.len() {
        let code = payload[index];
        index += 1;
        if code == 0 {
            continue;
        }
        if code == 255 {
            break;
        }
        let len = *payload.get(index)? as usize;
        index += 1;
        if index + len > payload.len() {
            return None;
        }
        let value = &payload[index..index + len];
        match code {
            53 if len == 1 => message_type = Some(value[0]),
            50 if len == 4 => {
                requested_ip = Some(Ipv4Addr::new(value[0], value[1], value[2], value[3]))
            }
            54 if len == 4 => {
                server_id = Some(Ipv4Addr::new(value[0], value[1], value[2], value[3]))
            }
            _ => {}
        }
        index += len;
    }
    let reply_type = match message_type? {
        DHCP_DISCOVER => DHCP_OFFER,
        DHCP_REQUEST => {
            if requested_ip.is_some_and(|ip| ip != cfg.guest_ip)
                || server_id.is_some_and(|ip| ip != cfg.gateway)
            {
                DHCP_NAK
            } else {
                DHCP_ACK
            }
        }
        _ => return None,
    };
    let broadcast =
        src_ip.is_unspecified() || u16::from_be_bytes([payload[10], payload[11]]) & 0x8000 != 0;
    let reply_ip = if broadcast {
        Ipv4Addr::BROADCAST
    } else if !src_ip.is_unspecified() {
        src_ip
    } else {
        cfg.guest_ip
    };
    let reply_mac = if broadcast { [0xff; 6] } else { client_mac };
    let mut body = vec![0u8; 300];
    body[0] = 2; // BOOTREPLY
    body[1] = 1;
    body[2] = 6;
    body[3] = payload[3];
    body[4..8].copy_from_slice(&payload[4..8]); // xid
    body[8..10].copy_from_slice(&payload[8..10]);
    body[10..12].copy_from_slice(&payload[10..12]); // flags
    body[12..16].copy_from_slice(&payload[12..16]); // ciaddr
    if reply_type != DHCP_NAK {
        body[16..20].copy_from_slice(&cfg.guest_ip.octets());
    }
    body[20..24].copy_from_slice(&cfg.gateway.octets());
    body[24..28].copy_from_slice(&payload[24..28]); // giaddr
    body[28..34].copy_from_slice(&client_mac);
    body[236..240].copy_from_slice(&MAGIC_COOKIE);
    let mut options = Vec::with_capacity(64);
    options.extend([53, 1, reply_type]);
    options.extend([54, 4]);
    options.extend(cfg.gateway.octets());
    if reply_type != DHCP_NAK {
        let mask = prefix_to_mask(cfg.prefix);
        options.extend([51, 4]);
        options.extend(86_400u32.to_be_bytes());
        options.extend([1, 4]);
        options.extend(mask.octets());
        options.extend([3, 4]);
        options.extend(cfg.gateway.octets());
        options.extend([6, 4]);
        options.extend(cfg.dns.octets());
        options.extend([28, 4]);
        options.extend(cfg.broadcast.octets());
        options.extend([58, 4]);
        options.extend(43_200u32.to_be_bytes());
        options.extend([59, 4]);
        options.extend(75_600u32.to_be_bytes());
        let domain = b"remu.local";
        options.push(15);
        options.push(domain.len() as u8);
        options.extend_from_slice(domain);
    }
    options.push(255);
    if 240 + options.len() > body.len() {
        body.resize(240 + options.len(), 0);
    }
    body[240..240 + options.len()].copy_from_slice(&options);
    let total_len = 240 + options.len();
    build_udp_frame(
        gateway_mac,
        reply_mac,
        cfg.gateway,
        reply_ip,
        DHCP_SERVER_PORT,
        DHCP_CLIENT_PORT,
        &body[..total_len],
    )
}

/// Returns the IPv4 network mask for a prefix length.
pub(crate) fn prefix_to_mask(prefix: u8) -> Ipv4Addr {
    let mask = if prefix == 0 {
        0
    } else if prefix >= 32 {
        u32::MAX
    } else {
        u32::MAX << (32 - prefix)
    };
    Ipv4Addr::from(mask)
}

/// Handles a UDP packet destined to the DHCP server port, if it is one.
///
/// Returns `Some(Some(frame))` for a valid request that has a reply,
/// `Some(None)` for a valid frame that needs no reply, and `None` when the
/// packet is not DHCP.
pub(crate) fn maybe_handle_dhcp(
    udp_payload: &[u8],
    src_ip: Ipv4Addr,
    client_mac: [u8; 6],
    gateway_mac: [u8; 6],
    cfg: &DhcpConfig,
) -> Option<Option<Vec<u8>>> {
    let (src_port, dst_port, body) = parse_udp(udp_payload)?;
    if dst_port != DHCP_SERVER_PORT || src_port != DHCP_CLIENT_PORT {
        return None;
    }
    Some(handle_dhcp(body, src_ip, client_mac, gateway_mac, cfg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::{parse_ipv4_frame, ETH_HEADER};

    fn request(message_type: u8, requested_ip: Option<Ipv4Addr>) -> Vec<u8> {
        let mut p = vec![0u8; 300];
        p[0] = 1;
        p[1] = 1;
        p[2] = 6;
        p[4..8].copy_from_slice(&0x1234_5678u32.to_be_bytes());
        p[28..34].copy_from_slice(&[2, 0, 0, 0, 0, 1]);
        p[236..240].copy_from_slice(&MAGIC_COOKIE);
        let mut opts = vec![53, 1, message_type];
        if let Some(ip) = requested_ip {
            opts.extend([50, 4]);
            opts.extend(ip.octets());
        }
        opts.extend([54, 4, 10, 0, 2, 2, 255]);
        p[240..240 + opts.len()].copy_from_slice(&opts);
        p[..240 + opts.len()].to_vec()
    }

    #[test]
    fn discover_gets_offer_with_lease_options() {
        let cfg = DhcpConfig {
            guest_ip: Ipv4Addr::new(10, 0, 2, 15),
            gateway: Ipv4Addr::new(10, 0, 2, 2),
            dns: Ipv4Addr::new(10, 0, 2, 2),
            prefix: 24,
            broadcast: Ipv4Addr::new(10, 0, 2, 255),
        };
        let reply = handle_dhcp(
            &request(DHCP_DISCOVER, None),
            Ipv4Addr::UNSPECIFIED,
            [2, 0, 0, 0, 0, 1],
            [0x52, 0x54, 0, 0x12, 0x34, 0x56],
            &cfg,
        )
        .unwrap();
        let frame = parse_ipv4_frame(&reply).unwrap();
        assert_eq!(frame.dst_ip, Ipv4Addr::BROADCAST);
        let (src, dst, body) = parse_udp(frame.payload).unwrap();
        assert_eq!((src, dst), (67, 68));
        assert_eq!(body[0], 2);
        assert_eq!(&body[16..20], &[10, 0, 2, 15]);
        assert!(body[240..].windows(3).any(|w| w == [53, 1, DHCP_OFFER]));
        assert!(body[240..].windows(6).any(|w| w == [6, 4, 10, 0, 2, 2]));
        assert!(reply.len() > ETH_HEADER + 20);
    }

    #[test]
    fn request_gets_ack_and_wrong_address_gets_nak() {
        let cfg = DhcpConfig {
            guest_ip: Ipv4Addr::new(10, 0, 2, 15),
            gateway: Ipv4Addr::new(10, 0, 2, 2),
            dns: Ipv4Addr::new(10, 0, 2, 2),
            prefix: 24,
            broadcast: Ipv4Addr::new(10, 0, 2, 255),
        };
        let reply = handle_dhcp(
            &request(DHCP_REQUEST, Some(Ipv4Addr::new(10, 0, 2, 15))),
            Ipv4Addr::UNSPECIFIED,
            [2, 0, 0, 0, 0, 1],
            [0x52, 0x54, 0, 0x12, 0x34, 0x56],
            &cfg,
        )
        .unwrap();
        let frame = parse_ipv4_frame(&reply).unwrap();
        let (_, _, body) = parse_udp(frame.payload).unwrap();
        assert!(body[240..].windows(3).any(|w| w == [53, 1, DHCP_ACK]));
        let nak = handle_dhcp(
            &request(DHCP_REQUEST, Some(Ipv4Addr::new(10, 0, 2, 99))),
            Ipv4Addr::UNSPECIFIED,
            [2, 0, 0, 0, 0, 1],
            [0x52, 0x54, 0, 0x12, 0x34, 0x56],
            &cfg,
        )
        .unwrap();
        let frame = parse_ipv4_frame(&nak).unwrap();
        let (_, _, body) = parse_udp(frame.payload).unwrap();
        assert!(body[240..].windows(3).any(|w| w == [53, 1, DHCP_NAK]));
    }

    #[test]
    fn ignores_malformed_and_non_dhcp_packets() {
        let cfg = DhcpConfig {
            guest_ip: Ipv4Addr::new(10, 0, 2, 15),
            gateway: Ipv4Addr::new(10, 0, 2, 2),
            dns: Ipv4Addr::new(10, 0, 2, 2),
            prefix: 24,
            broadcast: Ipv4Addr::new(10, 0, 2, 255),
        };
        assert!(handle_dhcp(
            &[0; 10],
            Ipv4Addr::UNSPECIFIED,
            [2, 0, 0, 0, 0, 1],
            [1; 6],
            &cfg
        )
        .is_none());
        let mut bad = request(DHCP_DISCOVER, None);
        bad[236] = 0;
        assert!(handle_dhcp(
            &bad,
            Ipv4Addr::UNSPECIFIED,
            [2, 0, 0, 0, 0, 1],
            [1; 6],
            &cfg
        )
        .is_none());
        assert_eq!(prefix_to_mask(24), Ipv4Addr::new(255, 255, 255, 0));
    }
}
