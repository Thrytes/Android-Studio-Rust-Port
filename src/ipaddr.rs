//! IP address and `host:port` parsing for device connection dialogs.
//!
//! Addresses are typed by hand, so the parsers are deliberately strict about
//! the shapes they accept and return `None` instead of panicking. IPv6 supports
//! the full form, one `::` compression, and an embedded IPv4 tail such as
//! `::ffff:192.168.1.1`.

/// Parse a dotted-quad IPv4 address.
///
/// Each octet must be decimal, in `0..=255`, and may not have leading zeros:
/// `192.168.001.1` is ambiguous with octal on some platforms, so it is rejected
/// rather than guessed.
pub fn parse_ipv4(text: &str) -> Option<[u8; 4]> {
    let mut octets = [0u8; 4];
    let mut parts = text.split('.');

    for octet in &mut octets {
        *octet = parse_octet(parts.next()?)?;
    }

    // A fifth component means this was not a four-octet address.
    if parts.next().is_some() {
        return None;
    }

    Some(octets)
}

/// Parse one decimal IPv4 octet.
fn parse_octet(part: &str) -> Option<u8> {
    if part.is_empty() || part.len() > 3 || !part.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    // Reject leading zeros: "010" could mean decimal 10 or octal 8.
    if part.len() > 1 && part.starts_with('0') {
        return None;
    }

    part.parse::<u16>()
        .ok()
        .filter(|value| *value <= 255)
        .map(|value| value as u8)
}

/// Parse an IPv6 address in full or `::`-compressed form.
///
/// At most one `::` is allowed, and it must stand for at least one zero group.
/// An embedded IPv4 tail is accepted only at the end, where it counts as two
/// 16-bit groups.
pub fn parse_ipv6(text: &str) -> Option<[u16; 8]> {
    if text.is_empty() {
        return None;
    }

    // An IPv4 tail is only legal at the end. Replace it with the two 16-bit
    // groups it occupies so the rest of the parser only sees hex groups.
    let normalized = if text.contains('.') {
        let (head, tail) = text.rsplit_once(':')?;
        let ipv4 = parse_ipv4(tail)?;
        let high = (u16::from(ipv4[0]) << 8) | u16::from(ipv4[1]);
        let low = (u16::from(ipv4[2]) << 8) | u16::from(ipv4[3]);
        format!("{head}:{high:x}:{low:x}")
    } else {
        text.to_string()
    };

    parse_ipv6_groups(&normalized)
}

/// Parse the hex-group portion of an IPv6 address.
fn parse_ipv6_groups(text: &str) -> Option<[u16; 8]> {
    // `split_once` would only consume the first `::`; reject a second one
    // explicitly so "1::2::3" cannot be silently misread.
    if text.matches("::").count() > 1 {
        return None;
    }

    let mut result = [0u16; 8];

    if let Some((left, right)) = text.split_once("::") {
        let left = parse_groups(left)?;
        let right = parse_groups(right)?;

        // `::` must represent at least one zero group.
        if left.len() + right.len() >= 8 {
            return None;
        }

        result[..left.len()].copy_from_slice(&left);
        let right_start = 8 - right.len();
        result[right_start..].copy_from_slice(&right);
    } else {
        let groups = parse_groups(text)?;
        if groups.len() != 8 {
            return None;
        }
        result.copy_from_slice(&groups);
    }

    Some(result)
}

/// Split a colon-separated group list. An empty side is valid around `::`.
fn parse_groups(text: &str) -> Option<Vec<u16>> {
    if text.is_empty() {
        return Some(Vec::new());
    }

    text.split(':').map(parse_hex_group).collect()
}

/// Parse one 1-4 digit hexadecimal IPv6 group.
fn parse_hex_group(part: &str) -> Option<u16> {
    if part.is_empty() || part.len() > 4 || !part.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }

    u16::from_str_radix(part, 16).ok()
}

/// Parse `host:port`, `IPv4:port`, or `[IPv6]:port`.
///
/// The returned host never includes the IPv6 brackets. Empty hosts, ports
/// outside `u16`, and port zero are rejected because they are not dialable
/// endpoints. Surrounding whitespace is ignored.
pub fn parse_host_port(text: &str) -> Option<(String, u16)> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }

    // Brackets are the only unambiguous way to put an IPv6 literal next to a
    // port, so require a real IPv6 address inside them.
    if let Some(rest) = text.strip_prefix('[') {
        let (host, rest) = rest.split_once(']')?;
        let port = rest.strip_prefix(':')?;

        if host.is_empty() || parse_ipv6(host).is_none() {
            return None;
        }

        return Some((host.to_string(), parse_port(port)?));
    }

    // Without brackets only one colon is allowed. This keeps "::1:5555"
    // from being guessed as either a host or a port.
    let (host, port) = text.split_once(':')?;
    if host.is_empty() || host.contains(':') {
        return None;
    }

    Some((host.to_string(), parse_port(port)?))
}

/// Parse a decimal TCP/UDP port that can actually be dialed.
fn parse_port(text: &str) -> Option<u16> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    let port = text.parse::<u16>().ok()?;

    // Port zero asks a binder to choose a port; it is not a dial target.
    if port == 0 {
        None
    } else {
        Some(port)
    }
}

/// Render an IPv4 address in dotted-decimal form.
pub fn format_ipv4(addr: [u8; 4]) -> String {
    format!("{}.{}.{}.{}", addr[0], addr[1], addr[2], addr[3])
}

/// Whether an IPv4 address is private, loopback, or link-local.
///
/// Covers RFC 1918 space (`10/8`, `172.16/12`, `192.168/16`), loopback
/// (`127/8`), and the link-local block (`169.254/16`).
pub fn is_private(addr: [u8; 4]) -> bool {
    match addr {
        [10, ..] => true,
        [172, second, ..] if (16..=31).contains(&second) => true,
        [192, 168, ..] => true,
        [127, ..] => true,
        [169, 254, ..] => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipv4_accepts_dotted_quad() {
        assert_eq!(parse_ipv4("192.168.1.5"), Some([192, 168, 1, 5]));
        assert_eq!(parse_ipv4("0.0.0.0"), Some([0, 0, 0, 0]));
        assert_eq!(
            parse_ipv4("255.255.255.255"),
            Some([255, 255, 255, 255])
        );
    }

    #[test]
    fn ipv4_rejects_malformed_octets() {
        for text in [
            "",
            "1.2.3",
            "1.2.3.4.5",
            "1.2.3.",
            ".1.2.3",
            "1..3.4",
            "256.1.1.1",
            "1.2.3.999",
            "01.2.3.4",
            "1.2.3.04",
            "1.2.3.-1",
            "1.2.3.a",
            "1.2.3.4 ",
        ] {
            assert_eq!(parse_ipv4(text), None, "{text}");
        }
    }

    #[test]
    fn ipv6_parses_full_and_compressed_forms() {
        assert_eq!(
            parse_ipv6("2001:0db8:0000:0000:0000:ff00:0042:8329"),
            Some([0x2001, 0x0db8, 0, 0, 0, 0xff00, 0x0042, 0x8329])
        );
        assert_eq!(
            parse_ipv6("2001:db8::ff00:42:8329"),
            Some([0x2001, 0x0db8, 0, 0, 0, 0xff00, 0x0042, 0x8329])
        );
        assert_eq!(parse_ipv6("::"), Some([0u16; 8]));
        assert_eq!(parse_ipv6("::1"), Some([0, 0, 0, 0, 0, 0, 0, 1]));
        assert_eq!(parse_ipv6("1::"), Some([1, 0, 0, 0, 0, 0, 0, 0]));
    }

    #[test]
    fn ipv6_parses_embedded_ipv4_tail() {
        assert_eq!(
            parse_ipv6("::ffff:192.168.1.1"),
            Some([0, 0, 0, 0, 0, 0xffff, 0xc0a8, 0x0101])
        );
        assert_eq!(
            parse_ipv6("0:0:0:0:0:ffff:192.168.1.1"),
            Some([0, 0, 0, 0, 0, 0xffff, 0xc0a8, 0x0101])
        );
        assert_eq!(
            parse_ipv6("2001:db8::192.0.2.1"),
            Some([0x2001, 0x0db8, 0, 0, 0, 0, 0xc000, 0x0201])
        );
    }

    #[test]
    fn ipv6_rejects_double_compression_and_bad_shapes() {
        for text in [
            "1::2::3",
            "::1::",
            "1:::2",
            "::::",
            "",
            "1:2:3:4:5:6:7",
            "1:2:3:4:5:6:7:8:9",
            "1:2:3:4:5:6:7:8::",
            "::1:2:3:4:5:6:7:8",
            "gggg::1",
            "1:2:3:4:5:6:7:12345",
            ":1:2:3:4:5:6:7:8",
            "1:2:3:4:5:6:7:8:",
        ] {
            assert_eq!(parse_ipv6(text), None, "{text}");
        }
    }

    #[test]
    fn ipv6_rejects_bad_embedded_ipv4_tail() {
        for text in [
            "192.168.1.1",
            "::ffff:192.168.1",
            "::ffff:192.168.1.256",
            "::ffff:192.168.1.01",
            "::ffff:192.168.1.1:80",
        ] {
            assert_eq!(parse_ipv6(text), None, "{text}");
        }
    }

    #[test]
    fn host_port_accepts_supported_forms() {
        assert_eq!(
            parse_host_port("192.168.1.5:5555"),
            Some(("192.168.1.5".to_string(), 5555))
        );
        assert_eq!(
            parse_host_port("[::1]:5555"),
            Some(("::1".to_string(), 5555))
        );
        assert_eq!(
            parse_host_port("[2001:db8::1]:443"),
            Some(("2001:db8::1".to_string(), 443))
        );
        assert_eq!(
            parse_host_port("localhost:8080"),
            Some(("localhost".to_string(), 8080))
        );
        assert_eq!(
            parse_host_port("  host:080  "),
            Some(("host".to_string(), 80))
        );
    }

    #[test]
    fn host_port_rejects_empty_host_and_bad_ports() {
        for text in [
            "",
            ":5555",
            "host:",
            "host:0",
            "host:65536",
            "host:abc",
            "host:1:2",
            "::1:5555",
            "[::1]",
            "[::1]:0",
            "[]:5555",
            "[not-ipv6]:5555",
        ] {
            assert_eq!(parse_host_port(text), None, "{text}");
        }
    }

    #[test]
    fn format_ipv4_uses_dotted_decimal() {
        assert_eq!(format_ipv4([192, 168, 1, 5]), "192.168.1.5");
        assert_eq!(format_ipv4([0, 0, 0, 0]), "0.0.0.0");
    }

    #[test]
    fn private_ranges_are_detected() {
        assert!(is_private([10, 0, 0, 1]));
        assert!(!is_private([9, 255, 255, 255]));
        assert!(!is_private([11, 0, 0, 0]));

        assert!(is_private([172, 16, 0, 1]));
        assert!(is_private([172, 31, 255, 255]));
        assert!(!is_private([172, 15, 255, 255]));
        assert!(!is_private([172, 32, 0, 0]));

        assert!(is_private([192, 168, 0, 1]));
        assert!(!is_private([192, 169, 0, 1]));

        assert!(is_private([127, 0, 0, 1]));
        assert!(!is_private([126, 255, 255, 255]));

        assert!(is_private([169, 254, 1, 2]));
        assert!(!is_private([169, 253, 1, 2]));

        assert!(!is_private([8, 8, 8, 8]));
    }
}
