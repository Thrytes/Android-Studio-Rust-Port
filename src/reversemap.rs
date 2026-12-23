//! ADB reverse port mapping bookkeeping (parity catalog RS-584).
//!
//! `adb reverse` is the mirror image of `adb forward`: the device (remote) port
//! is the identity of the mapping and traffic is tunneled back to a host
//! (local) port, so an app on the device can reach a development server on
//! this machine through `127.0.0.1`. This module is deliberately standalone: it
//! uses only `std`, so it can also be compiled as its own crate root, and it
//! treats adb output as untrusted text - malformed lines are skipped, never a
//! panic.

/// One active reverse mapping: a device port tunneled to a host port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reverse {
    pub serial: String,
    pub remote: u16,
    pub local: u16,
}

/// The adb command that creates a reverse mapping.
pub fn command(serial: &str, remote: u16, local: u16) -> String {
    format!("adb -s {serial} reverse tcp:{remote} tcp:{local}")
}

/// The adb command that removes the reverse mapping bound to `remote`.
///
/// Unlike a forward, the serial is required: reverse removal is scoped to one
/// device, and the device port is the identity of the mapping.
pub fn remove_command(serial: &str, remote: u16) -> String {
    format!("adb -s {serial} reverse --remove tcp:{remote}")
}

/// Parse one `tcp:` port token, rejecting the prefix-less form adb also prints
/// for other transport kinds (jdwp, localabstract, ...).
fn port(token: &str) -> Option<u16> {
    token.strip_prefix("tcp:")?.parse().ok()
}

/// Parse `adb reverse --list` output.
///
/// Each line is `<serial> tcp:<remote> tcp:<local>`. Anything else - a header,
/// a blank line, a non-TCP mapping, an out-of-range port - is skipped. The
/// result is sorted by remote port, then serial, so callers see a stable order.
pub fn parse(text: &str) -> Vec<Reverse> {
    let mut mappings: Vec<Reverse> = text
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let serial = fields.next()?;
            let remote = port(fields.next()?)?;
            let local = port(fields.next()?)?;
            // Extra fields mean the line is not a plain reverse listing.
            if fields.next().is_some() {
                return None;
            }
            Some(Reverse {
                serial: serial.to_string(),
                remote,
                local,
            })
        })
        .collect();
    // Remote port is the primary key; serial breaks ties for a conflicted port.
    mappings.sort_by(|a, b| {
        a.remote
            .cmp(&b.remote)
            .then_with(|| a.serial.cmp(&b.serial))
    });
    mappings
}

/// URL the app on the device calls to reach the host server.
///
/// The device sees the tunneled port on its own loopback, so the host address
/// never appears in the URL.
pub fn device_url(reverse: &Reverse) -> String {
    format!("http://127.0.0.1:{}", reverse.remote)
}

/// Ordered steps to exercise a device test through a reverse tunnel.
///
/// The mapping is created first and removed last, so the tunnel stays alive
/// for the whole test even when the test command fails.
pub fn plan(serial: &str, remote: u16, local: u16) -> Vec<String> {
    vec![
        command(serial, remote, local),
        format!("run the device test against http://127.0.0.1:{remote}"),
        remove_command(serial, remote),
    ]
}

/// The mapping for `serial`/`remote`, if it is active.
pub fn find<'a>(items: &'a [Reverse], serial: &str, remote: u16) -> Option<&'a Reverse> {
    items
        .iter()
        .find(|item| item.serial == serial && item.remote == remote)
}

/// A reverse mapping together with whether it still has to be removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tunnel {
    pub serial: String,
    pub remote: u16,
    pub local: u16,
    /// False once the removal command has been handed out.
    pub active: bool,
}

impl Tunnel {
    pub fn new(serial: &str, remote: u16, local: u16) -> Self {
        Self {
            serial: serial.to_string(),
            remote,
            local,
            active: true,
        }
    }

    /// Command that creates the mapping.
    pub fn create_command(&self) -> String {
        command(&self.serial, self.remote, self.local)
    }

    /// Command that removes the mapping, exactly once.
    ///
    /// The second call returns `None`: removing a mapping twice would only
    /// print an error, and a caller cleaning up in several places should not.
    pub fn finish(&mut self) -> Option<String> {
        if !self.active {
            return None;
        }
        self.active = false;
        Some(remove_command(&self.serial, self.remote))
    }
}

/// One-line overview: total mappings and distinct devices.
pub fn summary(items: &[Reverse]) -> String {
    let mut serials: Vec<&str> = items.iter().map(|item| item.serial.as_str()).collect();
    serials.sort_unstable();
    serials.dedup();
    format!("{} reverse(s) on {} device(s)", items.len(), serials.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_selects_device_and_ports() {
        assert_eq!(
            command("abc123", 8080, 3000),
            "adb -s abc123 reverse tcp:8080 tcp:3000"
        );
    }

    #[test]
    fn remove_command_names_device_and_remote_port() {
        assert_eq!(
            remove_command("abc123", 8080),
            "adb -s abc123 reverse --remove tcp:8080"
        );
    }

    #[test]
    fn parse_sorts_by_remote_then_serial() {
        let text = "b tcp:9090 tcp:1\na tcp:8080 tcp:2\nb tcp:8080 tcp:3\n";
        assert_eq!(
            parse(text),
            vec![
                Reverse {
                    serial: "a".into(),
                    remote: 8080,
                    local: 2
                },
                Reverse {
                    serial: "b".into(),
                    remote: 8080,
                    local: 3
                },
                Reverse {
                    serial: "b".into(),
                    remote: 9090,
                    local: 1
                },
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
            abc123 tcp:8080 tcp:3000\n";
        assert_eq!(
            parse(text),
            vec![Reverse {
                serial: "abc123".into(),
                remote: 8080,
                local: 3000
            }]
        );
    }

    #[test]
    fn device_url_uses_remote_port() {
        let mapping = Reverse {
            serial: "abc123".into(),
            remote: 8080,
            local: 3000,
        };
        assert_eq!(device_url(&mapping), "http://127.0.0.1:8080");
    }

    #[test]
    fn plan_sets_tests_then_removes() {
        assert_eq!(
            plan("abc123", 8080, 3000),
            vec![
                "adb -s abc123 reverse tcp:8080 tcp:3000".to_string(),
                "run the device test against http://127.0.0.1:8080".to_string(),
                "adb -s abc123 reverse --remove tcp:8080".to_string(),
            ]
        );
    }

    #[test]
    fn summary_counts_mappings_and_devices() {
        let items = vec![
            Reverse {
                serial: "a".into(),
                remote: 8080,
                local: 1,
            },
            Reverse {
                serial: "b".into(),
                remote: 9090,
                local: 2,
            },
        ];
        assert_eq!(summary(&items), "2 reverse(s) on 2 device(s)");
    }

    #[test]
    fn empty_input_is_harmless() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 reverse(s) on 0 device(s)");
        assert!(find(&[], "a", 1).is_none());
    }

    #[test]
    fn find_matches_serial_and_remote_port() {
        let items = parse("a tcp:8080 tcp:1\nb tcp:8080 tcp:2\n");
        assert_eq!(find(&items, "a", 8080).unwrap().local, 1);
        assert_eq!(find(&items, "b", 8080).unwrap().local, 2);
        assert!(find(&items, "a", 9090).is_none());
        assert!(find(&items, "c", 8080).is_none());
    }

    #[test]
    fn tunnel_removes_exactly_once() {
        let mut tunnel = Tunnel::new("abc123", 8080, 3000);
        assert_eq!(
            tunnel.create_command(),
            "adb -s abc123 reverse tcp:8080 tcp:3000"
        );
        assert!(tunnel.active);
        assert_eq!(
            tunnel.finish(),
            Some("adb -s abc123 reverse --remove tcp:8080".to_string())
        );
        assert!(!tunnel.active);
        assert_eq!(tunnel.finish(), None);
    }
}
