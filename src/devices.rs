//! Device-manager parsing and classification for adb and emulator output.
//!
//! The Android tools report devices as loosely structured text: a serial, a
//! state, and optional `key:value` fields. This module turns that text into
//! typed values for the Device Manager and MCP tools. It never assumes the
//! output is well-formed, so unexpected lines are skipped or reported as
//! disconnected instead of panicking.
//!
//! Classification is separate from the transport:
//! - Connection type is only how ADB reaches the device (`usb`, `tcp`).
//! - Device kind and provider come from confirmed evidence: the official
//!   emulator serial format, active REMU instance metadata, or (as a
//!   supplement for TCP ADB devices) Android guest properties.
//! - Ambiguous TCP devices are reported as `unknown`, never guessed.

use std::collections::HashMap;
use std::path::Path;

/// What the device is, not how it is connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Physical,
    Emulator,
    Unknown,
}

impl DeviceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DeviceKind::Physical => "physical",
            DeviceKind::Emulator => "emulator",
            DeviceKind::Unknown => "unknown",
        }
    }
}

/// How ADB reaches the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceConnection {
    Usb,
    Tcp,
    Unknown,
}

impl DeviceConnection {
    pub fn as_str(self) -> &'static str {
        match self {
            DeviceConnection::Usb => "usb",
            DeviceConnection::Tcp => "tcp",
            DeviceConnection::Unknown => "unknown",
        }
    }
}

/// Which implementation owns the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceProvider {
    Physical,
    AndroidEmulator,
    Remu,
    Unknown,
}

impl DeviceProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            DeviceProvider::Physical => "physical",
            DeviceProvider::AndroidEmulator => "android-emulator",
            DeviceProvider::Remu => "remu",
            DeviceProvider::Unknown => "unknown",
        }
    }
}

/// The emulator engine behind a virtual device.
///
/// REMU Standard is the current engine. `Lite` is reserved for future REMU
/// Lite discovery through the shared engine API; discovery does not assume
/// Lite exposes ADB today.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceEngine {
    Standard,
    Lite,
}

impl DeviceEngine {
    pub fn as_str(self) -> &'static str {
        match self {
            DeviceEngine::Standard => "standard",
            DeviceEngine::Lite => "lite",
        }
    }
}

/// Classification derived for one device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceClassification {
    pub kind: DeviceKind,
    pub connection: DeviceConnection,
    pub provider: DeviceProvider,
    pub engine: Option<DeviceEngine>,
}

/// One active REMU ADB endpoint discovered from REMU metadata.
///
/// `serial` is `None` when the engine reports no ADB endpoint (for example a
/// future REMU Lite instance). Such an endpoint never matches `adb devices`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemuEndpoint {
    pub instance: String,
    pub serial: Option<String>,
    pub engine: DeviceEngine,
}

impl RemuEndpoint {
    /// Build discovery input from the shared engine API record.
    pub fn from_engine(
        instance: impl Into<String>,
        engine: DeviceEngine,
        adb_serial: Option<String>,
    ) -> Self {
        Self {
            instance: instance.into(),
            serial: adb_serial,
            engine,
        }
    }
}

/// The connection state shown in the Device Manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceState {
    Online,
    Offline,
    Unauthorized,
    Booting,
    Disconnected,
}

/// One device row, including the details filled in by later adb queries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub serial: String,
    pub kind: DeviceKind,
    pub connection: DeviceConnection,
    pub provider: DeviceProvider,
    pub engine: Option<DeviceEngine>,
    pub state: DeviceState,
    pub model: String,
    pub android_version: String,
    pub api_level: Option<u32>,
    pub avd: Option<String>,
}

/// True for the official Android Emulator serial format (`emulator-<port>`).
pub fn is_official_emulator_serial(serial: &str) -> bool {
    match serial.strip_prefix("emulator-") {
        Some(port) => !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()),
        None => false,
    }
}

/// True when the serial looks like an ADB TCP transport (`host:port` or mDNS
/// wireless debugging service name).
pub fn is_tcp_serial(serial: &str) -> bool {
    if let Some((host, port)) = serial.rsplit_once(':') {
        if !host.is_empty() && !port.is_empty() && port.parse::<u16>().is_ok() {
            return true;
        }
    }
    let lower = serial.to_ascii_lowercase();
    lower.contains("_adb-tls-connect") || lower.contains("._adb._tcp")
}

/// Transport type derived only from the serial shape.
pub fn connection_of(serial: &str) -> DeviceConnection {
    if is_official_emulator_serial(serial) || is_tcp_serial(serial) {
        DeviceConnection::Tcp
    } else if serial.contains(':') || serial.is_empty() {
        DeviceConnection::Unknown
    } else {
        DeviceConnection::Usb
    }
}

/// Classify one device from serial shape plus confirmed evidence.
///
/// `props` holds Android guest properties for this serial, when they could be
/// read. They are supplementary: a TCP device with QEMU-like properties but
/// no confirmed REMU endpoint stays `unknown`, and a TCP device without usable
/// properties also stays `unknown`.
pub fn classification(
    serial: &str,
    props: Option<&HashMap<String, String>>,
    remu: &[RemuEndpoint],
) -> DeviceClassification {
    let connection = connection_of(serial);
    if is_official_emulator_serial(serial) {
        return DeviceClassification {
            kind: DeviceKind::Emulator,
            connection,
            provider: DeviceProvider::AndroidEmulator,
            engine: Some(DeviceEngine::Standard),
        };
    }
    if let Some(endpoint) = remu.iter().find(|endpoint| {
        endpoint
            .serial
            .as_deref()
            .is_some_and(|endpoint_serial| remu_serial_matches(serial, endpoint_serial))
    }) {
        return DeviceClassification {
            kind: DeviceKind::Emulator,
            connection,
            provider: DeviceProvider::Remu,
            engine: Some(endpoint.engine),
        };
    }
    match connection {
        DeviceConnection::Usb => DeviceClassification {
            kind: DeviceKind::Physical,
            connection,
            provider: DeviceProvider::Physical,
            engine: None,
        },
        DeviceConnection::Tcp => match props {
            Some(map) if is_qemu_props(map) => DeviceClassification {
                kind: DeviceKind::Unknown,
                connection,
                provider: DeviceProvider::Unknown,
                engine: None,
            },
            Some(map) if looks_like_physical_props(map) => DeviceClassification {
                kind: DeviceKind::Physical,
                connection,
                provider: DeviceProvider::Physical,
                engine: None,
            },
            _ => DeviceClassification {
                kind: DeviceKind::Unknown,
                connection,
                provider: DeviceProvider::Unknown,
                engine: None,
            },
        },
        DeviceConnection::Unknown => DeviceClassification {
            kind: DeviceKind::Unknown,
            connection,
            provider: DeviceProvider::Unknown,
            engine: None,
        },
    }
}

fn split_host_port(serial: &str) -> Option<(&str, u16)> {
    let (host, port) = serial.rsplit_once(':')?;
    let port = port.parse::<u16>().ok()?;
    (!host.is_empty() && port > 0).then_some((host, port))
}

fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim_matches(|ch| ch == '[' || ch == ']').to_ascii_lowercase();
    matches!(trimmed.as_str(), "127.0.0.1" | "localhost" | "::1")
}

/// Exact serial match, or the same loopback host and port.
fn remu_serial_matches(adb_serial: &str, endpoint_serial: &str) -> bool {
    if adb_serial == endpoint_serial {
        return true;
    }
    match (
        split_host_port(adb_serial),
        split_host_port(endpoint_serial),
    ) {
        (Some((adb_host, adb_port)), Some((endpoint_host, endpoint_port))) => {
            adb_port == endpoint_port
                && is_loopback_host(adb_host)
                && is_loopback_host(endpoint_host)
        }
        _ => false,
    }
}

fn is_qemu_props(map: &HashMap<String, String>) -> bool {
    let truthy = |key: &str| {
        map.get(key)
            .is_some_and(|value| matches!(value.trim(), "1" | "true" | "yes"))
    };
    if truthy("ro.kernel.qemu") || truthy("ro.boot.qemu") {
        return true;
    }
    if map
        .get("ro.hardware")
        .is_some_and(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "ranchu" | "goldfish" | "cutf_cvm" | "cuttlefish"
            )
        })
    {
        return true;
    }
    map.get("ro.build.characteristics")
        .is_some_and(|value| value.to_ascii_lowercase().contains("emulator"))
}

fn looks_like_physical_props(map: &HashMap<String, String>) -> bool {
    let keys = [
        "ro.product.manufacturer",
        "ro.product.brand",
        "ro.product.model",
        "ro.product.device",
        "ro.hardware",
    ];
    keys.iter().any(|key| {
        map.get(*key)
            .is_some_and(|value| !value.trim().is_empty())
    })
}

/// Parse the output of `adb devices -l`.
///
/// Lines that are not device rows (the header, daemon notices, or a serial
/// without a state) are ignored. Unknown states are kept as `Disconnected` so
/// a device that is still attached does not silently disappear from the list.
///
/// This pure parse uses serial shape only. TCP devices start as `unknown`;
/// [`discover`] and [`classification`] refine them with live metadata.
pub fn parse_devices(output: &str) -> Vec<DeviceInfo> {
    let mut devices = Vec::new();

    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('*') || line.starts_with("List of devices") {
            continue;
        }

        let mut fields = line.split_whitespace();
        let (Some(serial), Some(state)) = (fields.next(), fields.next()) else {
            continue;
        };

        let connection = connection_of(serial);
        let (kind, provider, engine) = if is_official_emulator_serial(serial) {
            (
                DeviceKind::Emulator,
                DeviceProvider::AndroidEmulator,
                Some(DeviceEngine::Standard),
            )
        } else if connection == DeviceConnection::Usb {
            (DeviceKind::Physical, DeviceProvider::Physical, None)
        } else {
            (DeviceKind::Unknown, DeviceProvider::Unknown, None)
        };

        // adb prints `model:` with underscores instead of spaces.
        let model = fields
            .filter_map(|field| field.strip_prefix("model:"))
            .next()
            .map(|model| model.replace('_', " "))
            .filter(|model| !model.is_empty())
            .unwrap_or_else(|| "Unknown".to_string());

        devices.push(DeviceInfo {
            serial: serial.to_string(),
            kind,
            connection,
            provider,
            engine,
            state: parse_state(state),
            model,
            // These require a second round trip to the device (getprop).
            android_version: String::new(),
            api_level: None,
            avd: None,
        });
    }

    devices
}

fn parse_state(state: &str) -> DeviceState {
    match state {
        "device" => DeviceState::Online,
        "offline" => DeviceState::Offline,
        "unauthorized" => DeviceState::Unauthorized,
        // These transports are alive but Android is not ready for app work.
        "bootloader" | "recovery" | "sideload" | "rescue" | "booting" => DeviceState::Booting,
        _ => DeviceState::Disconnected,
    }
}

/// Parse `getprop` output into a key/value map.
pub fn parse_props(output: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in output.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix('[') {
            if let Some((key, value)) = rest.split_once("]: [") {
                if let Some(value) = value.strip_suffix(']') {
                    map.insert(key.to_string(), value.to_string());
                }
            }
        } else if let Some((key, value)) = line.split_once('=') {
            map.insert(key.trim().to_string(), value.trim().to_string());
        }
    }
    map
}

/// Read the active REMU endpoints and classify `adb devices -l` output.
///
/// `managed_serial` is the serial of a REMU process this process owns. Its
/// live child process is confirmed evidence even before metadata is readable.
pub fn discover(
    adb: &Path,
    remu: Option<&Path>,
    managed_serial: Option<&str>,
) -> Result<Vec<DeviceInfo>, String> {
    let raw = crate::adb::devices_long(adb)?;
    let mut endpoints = match remu {
        Some(exe) => crate::remu::discover_endpoints(exe),
        None => Vec::new(),
    };
    if let Some(serial) = managed_serial {
        if !serial.trim().is_empty() {
            endpoints.push(RemuEndpoint::from_engine(
                "managed",
                DeviceEngine::Standard,
                Some(serial.to_string()),
            ));
        }
    }
    Ok(classify_output(adb, &raw, &endpoints))
}

/// Classify one raw `adb devices -l` listing with live REMU endpoints.
///
/// Online TCP devices that are not official emulators and do not match a REMU
/// endpoint get one supplementary `getprop` read. USB, official emulator and
/// confirmed REMU devices need no guest-property query.
pub fn classify_output(adb: &Path, raw: &str, endpoints: &[RemuEndpoint]) -> Vec<DeviceInfo> {
    let mut devices = parse_devices(raw);
    for device in &mut devices {
        let official = is_official_emulator_serial(&device.serial);
        let matched_remu = endpoints.iter().any(|endpoint| {
            endpoint
                .serial
                .as_deref()
                .is_some_and(|serial| remu_serial_matches(&device.serial, serial))
        });
        let mut props = None;
        if device.connection == DeviceConnection::Tcp
            && !official
            && !matched_remu
            && device.state == DeviceState::Online
        {
            if let Ok(output) = crate::adb::shell(adb, &device.serial, "getprop") {
                let map = parse_props(&output);
                let (version, api) = parse_getprop(&output);
                if !version.is_empty() {
                    device.android_version = version;
                }
                device.api_level = api;
                props = Some(map);
            }
        }
        let classified = classification(&device.serial, props.as_ref(), endpoints);
        device.kind = classified.kind;
        device.connection = classified.connection;
        device.provider = classified.provider;
        device.engine = classified.engine;
    }
    devices
}

/// Serials attached but not yet authorized, in listing order.
///
/// adb reports these as `unauthorized`: the USB debugging prompt is waiting
/// on the device screen, so every command to them is refused.
pub fn awaiting_approval(devices: &[DeviceInfo]) -> Vec<String> {
    devices
        .iter()
        .filter(|device| device.state == DeviceState::Unauthorized)
        .map(|device| device.serial.clone())
        .collect()
}

/// One-line instruction naming the device that needs approval.
///
/// `None` when every attached device is past the authorization step.
pub fn approval_hint(devices: &[DeviceInfo]) -> Option<String> {
    let waiting = awaiting_approval(devices);
    let first = waiting.first()?;
    let more = if waiting.len() > 1 {
        format!(" (and {} more)", waiting.len() - 1)
    } else {
        String::new()
    };
    Some(format!(
        "{first}{more} is awaiting USB debugging approval - allow it on the device screen."
    ))
}

/// Extract the Android release and API level from `getprop` output.
///
/// Missing or malformed values stay empty/`None`: the Device Manager can still
/// show the device and retry later rather than dropping the whole row.
pub fn parse_getprop(output: &str) -> (String, Option<u32>) {
    let mut release = String::new();
    let mut api_level = None;

    for line in output.lines() {
        // Both `key=value` fixtures and real `[key]: [value]` output.
        let line = line.trim();
        let (key, value) = if let Some(rest) = line.strip_prefix('[') {
            match rest.find("]: [") {
                Some(close) => (
                    &rest[..close],
                    rest[close + 4..]
                        .strip_suffix(']')
                        .unwrap_or(&rest[close + 4..]),
                ),
                None => continue,
            }
        } else {
            match line.split_once('=') {
                Some((key, value)) => (key.trim(), value),
                None => continue,
            }
        };
        if key == "ro.build.version.release" {
            release = value.trim().to_string();
        } else if key == "ro.build.version.sdk" {
            api_level = value.trim().parse::<u32>().ok();
        }
    }

    (release, api_level)
}

/// Read the AVD name from `adb -s <serial> emu avd name`.
///
/// The console ends a successful answer with `OK`; the name is the first
/// non-empty line before it.
pub fn avd_name_from_console(output: &str) -> Option<String> {
    output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && *line != "OK")
        .map(str::to_string)
}

/// Choose the device to act on.
///
/// An explicit selection is honored exactly, even when that device is
/// disconnected. Falling back to another online device would make a stale
/// selection silently operate on the wrong hardware. With no selection, the
/// first online device is the natural default.
pub fn choose<'a>(devices: &'a [DeviceInfo], selected: Option<&str>) -> Option<&'a DeviceInfo> {
    match selected {
        Some(serial) => devices.iter().find(|device| device.serial == serial),
        None => devices
            .iter()
            .find(|device| device.state == DeviceState::Online),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(serial: &str, state: DeviceState) -> DeviceInfo {
        let classification = classification(serial, None, &[]);
        DeviceInfo {
            serial: serial.to_string(),
            kind: classification.kind,
            connection: classification.connection,
            provider: classification.provider,
            engine: classification.engine,
            state,
            model: "Unknown".to_string(),
            android_version: String::new(),
            api_level: None,
            avd: None,
        }
    }

    fn props(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn empty_output_has_no_devices() {
        assert!(parse_devices("").is_empty());
        assert!(parse_devices("List of devices attached\n\n").is_empty());
    }

    #[test]
    fn serial_shape_separates_transport_from_classification() {
        let output = "List of devices attached\n\
            emulator-5554          device product:sdk_gphone64_x86_64 model:Pixel_10a device:emu64xa transport_id:1\n\
            R58M12345              unauthorized\n\
            192.168.1.5:5555       device\n\
            OFFLINE123             offline\n";

        let devices = parse_devices(output);
        assert_eq!(devices.len(), 4);

        assert_eq!(devices[0].serial, "emulator-5554");
        assert_eq!(devices[0].kind, DeviceKind::Emulator);
        assert_eq!(devices[0].provider, DeviceProvider::AndroidEmulator);
        assert_eq!(devices[0].engine, Some(DeviceEngine::Standard));
        assert_eq!(devices[0].connection, DeviceConnection::Tcp);
        assert_eq!(devices[0].state, DeviceState::Online);
        assert_eq!(devices[0].model, "Pixel 10a");

        assert_eq!(devices[1].serial, "R58M12345");
        assert_eq!(devices[1].kind, DeviceKind::Physical);
        assert_eq!(devices[1].provider, DeviceProvider::Physical);
        assert_eq!(devices[1].connection, DeviceConnection::Usb);
        assert_eq!(devices[1].state, DeviceState::Unauthorized);

        // A TCP serial alone does not prove a physical phone or an emulator.
        assert_eq!(devices[2].serial, "192.168.1.5:5555");
        assert_eq!(devices[2].kind, DeviceKind::Unknown);
        assert_eq!(devices[2].provider, DeviceProvider::Unknown);
        assert_eq!(devices[2].connection, DeviceConnection::Tcp);
        assert_eq!(devices[2].state, DeviceState::Online);

        assert_eq!(devices[3].serial, "OFFLINE123");
        assert_eq!(devices[3].kind, DeviceKind::Physical);
        assert_eq!(devices[3].state, DeviceState::Offline);
    }

    #[test]
    fn confirmed_remu_endpoint_is_emulator_with_provider_and_engine() {
        let endpoint = RemuEndpoint::from_engine("phone1", DeviceEngine::Standard, Some("127.0.0.1:43210".to_string()));
        let classified = classification("127.0.0.1:43210", None, std::slice::from_ref(&endpoint));
        assert_eq!(classified.kind, DeviceKind::Emulator);
        assert_eq!(classified.provider, DeviceProvider::Remu);
        assert_eq!(classified.engine, Some(DeviceEngine::Standard));
        assert_eq!(classified.connection, DeviceConnection::Tcp);

        // Dynamic ports and loopback spelling still match the active endpoint.
        let localhost = classification("localhost:43210", None, std::slice::from_ref(&endpoint));
        assert_eq!(localhost.provider, DeviceProvider::Remu);
        // A different port is not the same instance.
        let other = classification("127.0.0.1:43211", None, std::slice::from_ref(&endpoint));
        assert_eq!(other.kind, DeviceKind::Unknown);
    }

    #[test]
    fn multiple_remu_instances_match_their_own_ports() {
        let endpoints = vec![
            RemuEndpoint::from_engine("one", DeviceEngine::Standard, Some("127.0.0.1:41001".to_string())),
            RemuEndpoint::from_engine("two", DeviceEngine::Standard, Some("127.0.0.1:41002".to_string())),
        ];
        assert_eq!(
            classification("127.0.0.1:41001", None, &endpoints).provider,
            DeviceProvider::Remu
        );
        assert_eq!(
            classification("127.0.0.1:41002", None, &endpoints).provider,
            DeviceProvider::Remu
        );
        assert_eq!(
            classification("127.0.0.1:41003", None, &endpoints).kind,
            DeviceKind::Unknown
        );
    }

    #[test]
    fn offline_remu_endpoint_keeps_its_confirmed_classification() {
        let endpoint = RemuEndpoint::from_engine("one", DeviceEngine::Standard, Some("127.0.0.1:41001".to_string()));
        let mut devices = parse_devices("127.0.0.1:41001 offline\n");
        devices[0].kind = classification(&devices[0].serial, None, std::slice::from_ref(&endpoint)).kind;
        devices[0].provider = classification(&devices[0].serial, None, std::slice::from_ref(&endpoint)).provider;
        assert_eq!(devices[0].state, DeviceState::Offline);
        assert_eq!(devices[0].kind, DeviceKind::Emulator);
        assert_eq!(devices[0].provider, DeviceProvider::Remu);
    }

    #[test]
    fn stale_or_stopped_remu_metadata_does_not_claim_a_tcp_device() {
        // Discovery excludes stopped instances, so the classifier receives no
        // endpoint. The adb row remains unknown.
        let classified = classification("127.0.0.1:41001", None, &[]);
        assert_eq!(classified.kind, DeviceKind::Unknown);
        assert_eq!(classified.provider, DeviceProvider::Unknown);

        // Even with stale metadata, an inactive endpoint is represented by
        // absence, and a future Lite endpoint without ADB has no serial.
        let lite = RemuEndpoint::from_engine("lite1", DeviceEngine::Lite, None);
        let classified = classification("127.0.0.1:41001", None, std::slice::from_ref(&lite));
        assert_eq!(classified.kind, DeviceKind::Unknown);
    }

    #[test]
    fn wireless_phone_props_classify_physical_only_as_supplement() {
        let phone = props(&[
            ("ro.product.manufacturer", "Google"),
            ("ro.product.model", "Pixel 8"),
            ("ro.hardware", "shiba"),
        ]);
        let classified = classification("192.168.1.20:5555", Some(&phone), &[]);
        assert_eq!(classified.kind, DeviceKind::Physical);
        assert_eq!(classified.provider, DeviceProvider::Physical);
        assert_eq!(classified.connection, DeviceConnection::Tcp);

        // No properties: the transport alone is not proof.
        let missing = classification("192.168.1.20:5555", None, &[]);
        assert_eq!(missing.kind, DeviceKind::Unknown);
    }

    #[test]
    fn ambiguous_qemu_like_tcp_device_is_unknown() {
        let emulator_like = props(&[
            ("ro.kernel.qemu", "1"),
            ("ro.hardware", "ranchu"),
            ("ro.product.model", "sdk_gphone64_x86_64"),
        ]);
        let classified = classification("10.0.0.9:5555", Some(&emulator_like), &[]);
        assert_eq!(classified.kind, DeviceKind::Unknown);
        assert_eq!(classified.provider, DeviceProvider::Unknown);
        assert_eq!(classified.connection, DeviceConnection::Tcp);
    }

    #[test]
    fn usb_phone_is_physical_regardless_of_props() {
        let classified = classification("R58M12345", None, &[]);
        assert_eq!(classified.kind, DeviceKind::Physical);
        assert_eq!(classified.provider, DeviceProvider::Physical);
        assert_eq!(classified.connection, DeviceConnection::Usb);
        assert_eq!(classified.engine, None);
    }

    #[test]
    fn official_emulator_is_never_reclassified_as_remu() {
        let endpoint = RemuEndpoint::from_engine("one", DeviceEngine::Standard, Some("127.0.0.1:5554".to_string()));
        let classified = classification("emulator-5554", None, std::slice::from_ref(&endpoint));
        assert_eq!(classified.kind, DeviceKind::Emulator);
        assert_eq!(classified.provider, DeviceProvider::AndroidEmulator);
        assert_eq!(classified.engine, Some(DeviceEngine::Standard));
    }

    #[test]
    fn model_underscores_become_spaces() {
        let devices =
            parse_devices("SERIAL1 device model:SM_G991B\nSERIAL2 device model:Pixel_10_Pro\n");

        assert_eq!(devices[0].model, "SM G991B");
        assert_eq!(devices[1].model, "Pixel 10 Pro");
    }

    #[test]
    fn getprop_parses_release_and_api_level() {
        assert_eq!(
            parse_getprop("ro.build.version.release=15\nro.build.version.sdk=35\n"),
            ("15".to_string(), Some(35))
        );
        assert_eq!(
            parse_getprop("ro.build.version.sdk=35\r\n"),
            (String::new(), Some(35))
        );
        assert_eq!(parse_getprop(""), (String::new(), None));
        assert_eq!(
            parse_getprop("ro.build.version.release=\nro.build.version.sdk=not-a-number\n"),
            (String::new(), None)
        );
    }

    #[test]
    fn console_avd_name_skips_ok_and_blank_lines() {
        assert_eq!(
            avd_name_from_console("\nPixel_10a\nOK\n"),
            Some("Pixel_10a".to_string())
        );
        assert_eq!(avd_name_from_console("OK\n"), None);
        assert_eq!(avd_name_from_console(""), None);
    }

    #[test]
    fn choose_prefers_first_online_device_when_none_selected() {
        let devices = vec![
            device("OFFLINE", DeviceState::Offline),
            device("ONLINE1", DeviceState::Online),
            device("ONLINE2", DeviceState::Online),
        ];

        assert_eq!(
            choose(&devices, None).map(|device| device.serial.as_str()),
            Some("ONLINE1")
        );
    }

    #[test]
    fn choose_never_redirects_a_disconnected_selection() {
        let devices = vec![
            device("ONLINE", DeviceState::Online),
            device("OFFLINE", DeviceState::Offline),
        ];

        assert_eq!(
            choose(&devices, Some("OFFLINE")).map(|device| device.serial.as_str()),
            Some("OFFLINE")
        );
        assert_eq!(choose(&devices, Some("GONE")), None);
    }
}

#[cfg(test)]
mod device_output_tests {
    use super::*;

    #[test]
    fn awaiting_approval_names_unauthorized_serials() {
        let devices =
            parse_devices("R58M1 unauthorized\nemulator-5554 device\nR58M2 unauthorized\n");
        assert_eq!(awaiting_approval(&devices), vec!["R58M1", "R58M2"]);
        let hint = approval_hint(&devices).unwrap();
        assert!(hint.starts_with("R58M1"), "{hint}");
        assert!(hint.contains("1 more"), "{hint}");
        assert!(hint.contains("USB debugging"), "{hint}");
    }

    #[test]
    fn approval_hint_is_silent_when_every_device_is_authorized() {
        let devices = parse_devices("R58M1 device\n");
        assert!(awaiting_approval(&devices).is_empty());
        assert_eq!(approval_hint(&devices), None);
    }

    #[test]
    fn parses_real_device_bracket_output() {
        let text = "[ro.build.version.release]: [9]\n[ro.build.version.sdk]: [28]\n";
        assert_eq!(parse_getprop(text), ("9".to_string(), Some(28)));
    }

    #[test]
    fn parse_props_reads_bracket_and_equals_formats() {
        let map = parse_props("[ro.product.model]: [Pixel 8]\nro.hardware=shiba\n");
        assert_eq!(map.get("ro.product.model").map(String::as_str), Some("Pixel 8"));
        assert_eq!(map.get("ro.hardware").map(String::as_str), Some("shiba"));
    }
}
