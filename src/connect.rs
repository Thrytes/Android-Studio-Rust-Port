//! Connection state for adb devices and wireless discovery.
//!
//! adb speaks in loosely structured text: daemon notices, a header, and rows
//! whose trailing fields vary by transport. Parsing is intentionally forgiving
//! so an unexpected line is skipped instead of taking down the Device Manager.
//! The module is std-only and has no crate-internal dependencies, so it can be
//! compiled and tested on its own.

/// The transport state shown for one device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Disconnected,
    Connecting,
    Connected,
    Unauthorized,
    Offline,
    Failed,
}

/// One device row from `adb devices -l`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectTarget {
    pub serial: String,
    pub state: ConnectionState,
    pub model: String,
    /// TCP address for wireless transports; `None` for USB and emulators.
    pub address: Option<String>,
    pub emulator: bool,
}

/// Parse `adb devices -l`.
///
/// Header and daemon lines are ignored. Unknown states stay visible as
/// [`ConnectionState::Failed`] instead of making an attached transport
/// silently disappear.
pub fn classify(adb_devices_output: &str) -> Vec<ConnectTarget> {
    let mut targets = Vec::new();

    for line in adb_devices_output.lines() {
        let line = line.trim();
        if is_device_noise(line) {
            continue;
        }

        let mut fields = line.split_whitespace();
        let (Some(serial), Some(state)) = (fields.next(), fields.next()) else {
            continue;
        };

        // adb prints `model:` with underscores wherever the marketing name
        // contains spaces.
        let model = fields
            .filter_map(|field| field.strip_prefix("model:"))
            .next()
            .map(|model| model.replace('_', " "))
            .filter(|model| !model.is_empty())
            .unwrap_or_else(|| "Unknown".to_string());

        let emulator = serial.starts_with("emulator-");
        targets.push(ConnectTarget {
            serial: serial.to_string(),
            state: connection_state(state),
            model,
            address: wireless_address(serial),
            emulator,
        });
    }

    targets
}

/// Header and daemon chatter that is not a device row.
fn is_device_noise(line: &str) -> bool {
    line.is_empty()
        || line.starts_with('*')
        || line.starts_with("List of devices")
        || line.starts_with("adb server")
        || line.starts_with("adb:")
}

fn connection_state(state: &str) -> ConnectionState {
    match state {
        "device" => ConnectionState::Connected,
        "unauthorized" => ConnectionState::Unauthorized,
        "offline" => ConnectionState::Offline,
        "connecting" | "authorizing" => ConnectionState::Connecting,
        "disconnected" => ConnectionState::Disconnected,
        // Bootloader/recovery/vendor transports are attached but not usable
        // for app work; Failed keeps them visible without pretending.
        _ => ConnectionState::Failed,
    }
}

/// A wireless serial is `host:port`; USB serials are opaque text and emulators
/// have their own stable prefix.
fn wireless_address(serial: &str) -> Option<String> {
    if serial.starts_with("emulator-") || !is_tcp_address(serial) {
        return None;
    }
    Some(serial.to_string())
}

fn is_tcp_address(value: &str) -> bool {
    let Some((host, port)) = value.rsplit_once(':') else {
        return false;
    };
    !host.is_empty()
        && port.chars().all(|c| c.is_ascii_digit())
        && port.parse::<u16>().is_ok()
}

/// One service from `adb mdns services`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdnsService {
    pub name: String,
    pub service_type: String,
    pub address: String,
}

/// Parse `adb mdns services`.
///
/// The command prefixes the rows with a human-readable header. Rows must have
/// exactly the three adb columns and a TCP address; anything else is malformed
/// and skipped rather than shown as connectable.
pub fn mdns_services(output: &str) -> Vec<MdnsService> {
    let mut services = Vec::new();

    for line in output.lines() {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with("List of discovered mdns services")
            || line.starts_with('*')
        {
            continue;
        }

        let mut fields = line.split_whitespace();
        let (Some(name), Some(service_type), Some(address)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if fields.next().is_some() || !is_tcp_address(address) {
            continue;
        }

        services.push(MdnsService {
            name: name.to_string(),
            service_type: service_type.to_string(),
            address: address.to_string(),
        });
    }

    services
}

/// Pairing endpoints advertised by `adb mdns services`.
pub fn pairing_services(output: &str) -> Vec<MdnsService> {
    mdns_services(output)
        .into_iter()
        .filter(|service| service.service_type == "_adb-tls-pairing._tcp")
        .collect()
}

/// Difference between two device snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reconcile {
    pub added: Vec<ConnectTarget>,
    pub removed: Vec<ConnectTarget>,
    pub unchanged: Vec<ConnectTarget>,
}

/// Compare two snapshots by serial.
///
/// A state change is both a removal of the old row and an addition of the new
/// one: callers that key UI state by serial must see the transition instead of
/// treating the device as unchanged. Every list is sorted by serial so the
/// result does not depend on adb's row order.
pub fn reconcile(previous: &[ConnectTarget], current: &[ConnectTarget]) -> Reconcile {
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut unchanged = Vec::new();

    for target in current {
        match previous.iter().find(|old| old.serial == target.serial) {
            Some(old) if old.state != target.state => {
                added.push(target.clone());
                removed.push(old.clone());
            }
            Some(_) => unchanged.push(target.clone()),
            None => added.push(target.clone()),
        }
    }

    // Serials present in both snapshots were handled above; only vanished
    // transports belong in `removed` now.
    for old in previous {
        if !current.iter().any(|target| target.serial == old.serial) {
            removed.push(old.clone());
        }
    }

    sort_by_serial(&mut added);
    sort_by_serial(&mut removed);
    sort_by_serial(&mut unchanged);

    Reconcile {
        added,
        removed,
        unchanged,
    }
}

fn sort_by_serial(targets: &mut [ConnectTarget]) {
    targets.sort_by(|a, b| a.serial.cmp(&b.serial));
}

/// Keep an explicit selection only while that exact device is connected.
///
/// Returning another connected serial would make a stale selection operate on
/// the wrong hardware, so there is deliberately no fallback.
pub fn stable_selection(targets: &[ConnectTarget], selected: Option<&str>) -> Option<String> {
    let serial = selected?;
    targets
        .iter()
        .find(|target| target.serial == serial && target.state == ConnectionState::Connected)
        .map(|target| target.serial.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(serial: &str, state: ConnectionState) -> ConnectTarget {
        ConnectTarget {
            serial: serial.to_string(),
            state,
            model: "Unknown".to_string(),
            address: wireless_address(serial),
            emulator: serial.starts_with("emulator-"),
        }
    }

    fn serials(targets: &[ConnectTarget]) -> Vec<&str> {
        targets
            .iter()
            .map(|target| target.serial.as_str())
            .collect()
    }

    #[test]
    fn empty_output_has_no_targets() {
        assert!(classify("").is_empty());
        assert!(classify("List of devices attached\n\n").is_empty());
        assert!(classify("* daemon not running; starting now\n").is_empty());
        assert!(classify("only-a-serial\n").is_empty());
    }

    #[test]
    fn mixed_devices_keep_their_state_and_details() {
        let output = "List of devices attached\n\
            emulator-5554          device product:sdk_gphone64_x86_64 model:Pixel_10a device:emu64xa transport_id:1\n\
            R58M12345              unauthorized usb:1-1\n\
            192.168.1.5:5555       device product:phone model:SM_G991B transport_id:2\n\
            OFFLINE123             offline\n";

        let targets = classify(output);
        assert_eq!(targets.len(), 4);

        assert_eq!(targets[0].serial, "emulator-5554");
        assert_eq!(targets[0].state, ConnectionState::Connected);
        assert_eq!(targets[0].model, "Pixel 10a");
        assert_eq!(targets[0].address, None);
        assert!(targets[0].emulator);

        assert_eq!(targets[1].serial, "R58M12345");
        assert_eq!(targets[1].state, ConnectionState::Unauthorized);
        assert_eq!(targets[1].model, "Unknown");
        assert_eq!(targets[1].address, None);
        assert!(!targets[1].emulator);

        assert_eq!(targets[2].serial, "192.168.1.5:5555");
        assert_eq!(targets[2].state, ConnectionState::Connected);
        assert_eq!(targets[2].model, "SM G991B");
        assert_eq!(targets[2].address.as_deref(), Some("192.168.1.5:5555"));
        assert!(!targets[2].emulator);

        assert_eq!(targets[3].serial, "OFFLINE123");
        assert_eq!(targets[3].state, ConnectionState::Offline);
    }

    #[test]
    fn wireless_address_is_only_set_for_tcp_serials() {
        let targets = classify(
            "USB123 device\n\
             emulator-5554 device\n\
             192.168.1.5:5555 device\n\
             phone.local:5555 device\n\
             not-an-address:abc device\n",
        );

        assert_eq!(targets[0].address, None);
        assert_eq!(targets[1].address, None);
        assert_eq!(targets[2].address.as_deref(), Some("192.168.1.5:5555"));
        assert_eq!(targets[3].address.as_deref(), Some("phone.local:5555"));
        assert_eq!(targets[4].address, None);
    }

    #[test]
    fn model_underscores_become_spaces() {
        let targets = classify(
            "SERIAL1 device model:SM_G991B\n\
             SERIAL2 device model:Pixel_10_Pro\n\
             SERIAL3 device\n\
             SERIAL4 device model:\n",
        );

        assert_eq!(targets[0].model, "SM G991B");
        assert_eq!(targets[1].model, "Pixel 10 Pro");
        assert_eq!(targets[2].model, "Unknown");
        assert_eq!(targets[3].model, "Unknown");
    }

    #[test]
    fn mdns_parsing_skips_header_and_malformed_rows() {
        let output = "List of discovered mdns services\n\
            adb-ABC123\t_adb-tls-connect._tcp\t192.168.1.5:5555\n\
            adb-PAIR99\t_adb-tls-pairing._tcp\t192.168.1.5:37123\n\
            malformed\n\
            broken\ttype-only\n\
            extra\tfield\t192.168.1.5:5555\tignored\n\
            no-address\t_adb-tls-connect._tcp\tnot-an-address\n";

        let services = mdns_services(output);
        assert_eq!(services.len(), 2);
        assert_eq!(services[0].name, "adb-ABC123");
        assert_eq!(services[0].service_type, "_adb-tls-connect._tcp");
        assert_eq!(services[0].address, "192.168.1.5:5555");
        assert_eq!(services[1].name, "adb-PAIR99");
    }

    #[test]
    fn pairing_filter_keeps_only_pairing_services() {
        let output = "List of discovered mdns services\n\
            adb-ABC123\t_adb-tls-connect._tcp\t192.168.1.5:5555\n\
            adb-PAIR99\t_adb-tls-pairing._tcp\t192.168.1.5:37123\n\
            adb-PAIR00\t_adb-tls-pairing._tcp\t192.168.1.6:37123\n";

        let pairing = pairing_services(output);
        assert_eq!(pairing.len(), 2);
        assert!(pairing
            .iter()
            .all(|service| service.service_type == "_adb-tls-pairing._tcp"));
        assert_eq!(pairing[0].name, "adb-PAIR99");
        assert_eq!(pairing[1].name, "adb-PAIR00");
    }

    #[test]
    fn reconcile_reports_additions_removals_and_state_changes() {
        let previous = vec![
            target("C", ConnectionState::Connected),
            target("A", ConnectionState::Connected),
            target("B", ConnectionState::Offline),
        ];
        let current = vec![
            target("D", ConnectionState::Unauthorized),
            target("B", ConnectionState::Connected),
            target("A", ConnectionState::Connected),
        ];

        let diff = reconcile(&previous, &current);
        assert_eq!(serials(&diff.added), vec!["B", "D"]);
        assert_eq!(serials(&diff.removed), vec!["B", "C"]);
        assert_eq!(serials(&diff.unchanged), vec!["A"]);

        // The changed device appears on both sides with the old and new state.
        assert_eq!(diff.added[0].state, ConnectionState::Connected);
        assert_eq!(diff.removed[0].state, ConnectionState::Offline);
    }

    #[test]
    fn stable_selection_never_redirects() {
        let targets = vec![
            target("A", ConnectionState::Offline),
            target("B", ConnectionState::Connected),
            target("C", ConnectionState::Unauthorized),
        ];

        assert_eq!(
            stable_selection(&targets, Some("B")),
            Some("B".to_string())
        );
        assert_eq!(stable_selection(&targets, Some("A")), None);
        assert_eq!(stable_selection(&targets, Some("C")), None);
        assert_eq!(stable_selection(&targets, Some("GONE")), None);
        assert_eq!(stable_selection(&targets, None), None);
    }
}
