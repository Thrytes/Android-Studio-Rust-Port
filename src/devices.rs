//! Device-manager parsing for adb and emulator console output.
//!
//! The Android tools report devices as loosely structured text: a serial, a
//! state, and optional `key:value` fields. This module turns that text into
//! typed values for the Device Manager. It never assumes the output is
//! well-formed, so unexpected lines are skipped or reported as disconnected
//! instead of panicking.

/// How a device is attached: a real device or an Android emulator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Physical,
    Emulator,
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
    pub state: DeviceState,
    pub model: String,
    pub android_version: String,
    pub api_level: Option<u32>,
    pub avd: Option<String>,
}

/// Parse the output of `adb devices -l`.
///
/// Lines that are not device rows (the header, daemon notices, or a serial
/// without a state) are ignored. Unknown states are kept as `Disconnected` so
/// a device that is still attached does not silently disappear from the list.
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

        // The serial is the only reliable discriminator: emulator ports use
        // the `emulator-` prefix, while USB and wireless devices do not.
        let kind = if serial.starts_with("emulator-") {
            DeviceKind::Emulator
        } else {
            DeviceKind::Physical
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
        DeviceInfo {
            serial: serial.to_string(),
            kind: DeviceKind::Physical,
            state,
            model: "Unknown".to_string(),
            android_version: String::new(),
            api_level: None,
            avd: None,
        }
    }

    #[test]
    fn empty_output_has_no_devices() {
        assert!(parse_devices("").is_empty());
        assert!(parse_devices("List of devices attached\n\n").is_empty());
    }

    #[test]
    fn multiple_devices_keep_their_kind_and_state() {
        let output = "List of devices attached\n\
            emulator-5554          device product:sdk_gphone64_x86_64 model:Pixel_10a device:emu64xa transport_id:1\n\
            R58M12345              unauthorized\n\
            192.168.1.5:5555       device\n\
            OFFLINE123             offline\n";

        let devices = parse_devices(output);
        assert_eq!(devices.len(), 4);

        assert_eq!(devices[0].serial, "emulator-5554");
        assert_eq!(devices[0].kind, DeviceKind::Emulator);
        assert_eq!(devices[0].state, DeviceState::Online);
        assert_eq!(devices[0].model, "Pixel 10a");
        assert_eq!(devices[0].android_version, "");
        assert_eq!(devices[0].api_level, None);
        assert_eq!(devices[0].avd, None);

        assert_eq!(devices[1].serial, "R58M12345");
        assert_eq!(devices[1].state, DeviceState::Unauthorized);
        assert_eq!(devices[1].model, "Unknown");

        assert_eq!(devices[2].serial, "192.168.1.5:5555");
        assert_eq!(devices[2].kind, DeviceKind::Physical);
        assert_eq!(devices[2].state, DeviceState::Online);

        assert_eq!(devices[3].serial, "OFFLINE123");
        assert_eq!(devices[3].state, DeviceState::Offline);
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

    /// A real phone prints `[key]: [value]`, not `key=value`.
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
}
