//! ADB port forwarding bookkeeping.
//!
//! `adb forward` maps a host (local) TCP port to a device (remote) port on one
//! selected device. The local port is the identity of a mapping - adb refuses a
//! second forward on the same local port - so the helpers here key everything
//! by it. This module is deliberately standalone: it uses only `std`, so it can
//! also be compiled as its own crate root, and it treats adb output as
//! untrusted text - malformed lines are skipped, never a panic.

/// One active forward: a host port bound to a device port on a serial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forward {
    pub serial: String,
    pub local: u16,
    pub remote: u16,
}

/// The adb command that creates a forward.
pub fn command(serial: &str, local: u16, remote: u16) -> String {
    format!("adb -s {serial} forward tcp:{local} tcp:{remote}")
}

/// The adb command that removes the forward bound to `local`.
///
/// adb identifies a forward by its local port, so no serial is needed.
pub fn remove_command(local: u16) -> String {
    format!("adb forward --remove tcp:{local}")
}

/// Parse one `tcp:` port token, rejecting the prefix-less form adb also prints
/// for other transport kinds (jdwp, localabstract, ...).
fn port(token: &str) -> Option<u16> {
    token.strip_prefix("tcp:")?.parse().ok()
}

/// Parse `adb forward --list` output.
///
/// Each line is `<serial> tcp:<local> tcp:<remote>`. Anything else - a header,
/// a blank line, a non-TCP mapping, an out-of-range port - is skipped. The
/// result is sorted by local port, then serial, so callers see a stable order.
pub fn parse(text: &str) -> Vec<Forward> {
    let mut forwards: Vec<Forward> = text
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let serial = fields.next()?;
            let local = port(fields.next()?)?;
            let remote = port(fields.next()?)?;
            // Extra fields mean the line is not a plain forward listing.
            if fields.next().is_some() {
                return None;
            }
            Some(Forward {
                serial: serial.to_string(),
                local,
                remote,
            })
        })
        .collect();
    // Local port is the primary key; serial breaks ties for a conflicted port.
    forwards.sort_by(|a, b| a.local.cmp(&b.local).then_with(|| a.serial.cmp(&b.serial)));
    forwards
}

/// Local ports claimed by more than one forward, sorted and deduplicated.
pub fn conflicts(forwards: &[Forward]) -> Vec<u16> {
    let mut locals: Vec<u16> = forwards.iter().map(|f| f.local).collect();
    locals.sort_unstable();
    let mut out = Vec::new();
    let mut index = 0;
    while index < locals.len() {
        let mut end = index + 1;
        while end < locals.len() && locals[end] == locals[index] {
            end += 1;
        }
        if end - index > 1 {
            out.push(locals[index]);
        }
        index = end;
    }
    out
}

/// Drop the mapping bound to `local`, keeping every other mapping in order.
pub fn remove(forwards: &[Forward], local: u16) -> Vec<Forward> {
    forwards.iter().filter(|f| f.local != local).cloned().collect()
}

/// One-line overview: total forwards, distinct devices, conflicted ports.
pub fn summary(forwards: &[Forward]) -> String {
    let mut serials: Vec<&str> = forwards.iter().map(|f| f.serial.as_str()).collect();
    serials.sort_unstable();
    serials.dedup();
    format!(
        "{} forward(s) on {} device(s), {} conflict(s)",
        forwards.len(),
        serials.len(),
        conflicts(forwards).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_selects_device_and_ports() {
        assert_eq!(
            command("abc123", 8080, 9090),
            "adb -s abc123 forward tcp:8080 tcp:9090"
        );
    }

    #[test]
    fn remove_command_names_local_port() {
        assert_eq!(remove_command(8080), "adb forward --remove tcp:8080");
    }

    #[test]
    fn parse_sorts_by_local_then_serial() {
        let text = "b tcp:9090 tcp:1\na tcp:8080 tcp:2\nb tcp:8080 tcp:3\n";
        let forwards = parse(text);
        assert_eq!(
            forwards,
            vec![
                Forward { serial: "a".into(), local: 8080, remote: 2 },
                Forward { serial: "b".into(), local: 8080, remote: 3 },
                Forward { serial: "b".into(), local: 9090, remote: 1 },
            ]
        );
    }

    #[test]
    fn parse_skips_malformed_lines() {
        let text = "\n\
            header nonsense\n\
            abc123 tcp:8080\n\
            abc123 tcp:8080 udp:9090\n\
            abc123 tcp:notaport tcp:9090\n\
            abc123 tcp:70000 tcp:9090\n\
            abc123 jdwp:1234 tcp:9090\n\
            good tcp:5000 tcp:6000 extra\n\
            abc123 tcp:8080 tcp:9090\n";
        assert_eq!(
            parse(text),
            vec![Forward { serial: "abc123".into(), local: 8080, remote: 9090 }]
        );
    }

    #[test]
    fn conflicts_none_and_one() {
        let distinct = vec![
            Forward { serial: "a".into(), local: 8080, remote: 1 },
            Forward { serial: "b".into(), local: 9090, remote: 2 },
        ];
        assert!(conflicts(&distinct).is_empty());

        let shared = vec![
            Forward { serial: "a".into(), local: 8080, remote: 1 },
            Forward { serial: "b".into(), local: 8080, remote: 2 },
            Forward { serial: "b".into(), local: 9090, remote: 3 },
        ];
        assert_eq!(conflicts(&shared), vec![8080]);
    }

    #[test]
    fn remove_keeps_others() {
        let forwards = vec![
            Forward { serial: "a".into(), local: 8080, remote: 1 },
            Forward { serial: "b".into(), local: 9090, remote: 2 },
            Forward { serial: "b".into(), local: 7070, remote: 3 },
        ];
        assert_eq!(
            remove(&forwards, 9090),
            vec![
                Forward { serial: "a".into(), local: 8080, remote: 1 },
                Forward { serial: "b".into(), local: 7070, remote: 3 },
            ]
        );
        // Removing an absent port changes nothing.
        assert_eq!(remove(&forwards, 1234), forwards);
    }

    #[test]
    fn summary_counts_forwards_devices_conflicts() {
        let forwards = vec![
            Forward { serial: "a".into(), local: 8080, remote: 1 },
            Forward { serial: "b".into(), local: 8080, remote: 2 },
            Forward { serial: "b".into(), local: 9090, remote: 3 },
        ];
        assert_eq!(summary(&forwards), "3 forward(s) on 2 device(s), 1 conflict(s)");
    }

    #[test]
    fn empty_input_is_harmless() {
        assert!(parse("").is_empty());
        assert!(conflicts(&[]).is_empty());
        assert!(remove(&[], 8080).is_empty());
        assert_eq!(summary(&[]), "0 forward(s) on 0 device(s), 0 conflict(s)");
    }
}
