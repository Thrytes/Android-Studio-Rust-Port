//! Wear phone pairing assistant (parity catalog RS-741).
//!
//! A Wear emulator and a phone only exchange Data Layer messages after the
//! two devices have been introduced to each other. This module keeps that
//! flow as plain strings: parse the device list, build the pairing plan, send
//! a message from the phone, and check the log on the receiving side.
//!
//! It is std-only and has no crate-internal dependencies, so it also compiles
//! and tests as its own crate root:
//! `rustc --edition 2021 --test src/wearpair.rs`.

const PHONE: &str = "phone";
const WEAR: &str = "wear";

/// adb's usual local endpoint for the first emulator.
const DEFAULT_PAIR_ADDRESS: &str = "127.0.0.1:5555";

/// Phone-side companion app. Its store page is a stable entry point whether
/// or not the app is already installed; the pairing UI takes over from there.
const COMPANION_URI: &str =
    "https://play.google.com/store/apps/details?id=com.google.android.apps.wear.companion";

/// One adb device that can take part in Wear pairing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// adb serial, for example `emulator-5554` or `192.168.1.5:5555`.
    pub serial: String,
    /// `phone` or `wear`.
    pub kind: String,
}

/// Parse `serial kind` lines, keeping only the two Wear pairing roles.
///
/// The result is sorted by serial so the UI and the generated commands do not
/// depend on the order adb happened to print the devices. Malformed lines are
/// skipped: a line with a third field could be an `adb devices` row whose
/// state is not a role, and guessing would pair the wrong device.
pub fn parse(text: &str) -> Vec<Device> {
    let mut devices: Vec<Device> = text
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let serial = fields.next()?;
            let kind = fields.next()?.to_ascii_lowercase();
            if fields.next().is_some() || (kind != PHONE && kind != WEAR) {
                return None;
            }
            Some(Device {
                serial: serial.to_string(),
                kind,
            })
        })
        .collect();
    devices.sort_by(|a, b| a.serial.cmp(&b.serial));
    devices
}

/// A TCP endpoint from a wireless adb serial such as `192.168.1.5:5555`.
///
/// Emulator serials are names, not addresses, so they fall back to the local
/// emulator endpoint instead of being passed to `adb pair` as a fake host.
fn pairing_address(serial: &str) -> String {
    if let Some((host, port)) = serial.rsplit_once(':') {
        if !host.is_empty() && port.parse::<u16>().is_ok() {
            return serial.to_string();
        }
    }
    DEFAULT_PAIR_ADDRESS.to_string()
}

/// Commands for pairing a Wear emulator with a phone.
///
/// `adb pair` asks for the short code shown by the Wear pairing UI, so the
/// code is deliberately not part of the plan: it is a one-time credential and
/// must not be stored in a command list or a log. The second step opens the
/// phone companion, which drives the watch-side pairing.
pub fn pair_plan(phone: &Device, wear: &Device) -> Vec<String> {
    vec![
        format!(
            "adb -s {} pair {}",
            wear.serial,
            pairing_address(&phone.serial)
        ),
        format!(
            "adb -s {} shell am start -a android.intent.action.VIEW -d \"{}\"",
            phone.serial, COMPANION_URI
        ),
    ]
}

/// Broadcast a Data Layer style message from the phone.
///
/// Both extras are quoted because `am` splits unquoted arguments on
/// whitespace; without the quotes a path or payload with a space would only
/// arrive as its first word.
pub fn datalayer_message(phone: &str, path: &str, payload: &str) -> String {
    format!(
        "adb -s {phone} shell am broadcast -a com.example.WEAR_MESSAGE --es path {} --es payload {}",
        shell_quote(path),
        shell_quote(payload)
    )
}

/// Quote one value for the device shell's double-quoted string.
///
/// Backslash is escaped first, then the characters that still have meaning
/// inside double quotes. Keeping the value one shell word is what makes the
/// `--es` extra survive intact.
fn shell_quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for ch in value.chars() {
        if matches!(ch, '\\' | '"' | '$' | '`') {
            quoted.push('\\');
        }
        quoted.push(ch);
    }
    quoted.push('"');
    quoted
}

/// True when the received log contains the expected payload.
///
/// An empty expectation is rejected: every log contains the empty string, so
/// accepting it would report a missing message as delivered.
pub fn verify_message(received: &str, expected: &str) -> bool {
    !expected.is_empty() && received.contains(expected)
}

/// One-line device count, for example `2 device(s): 1 phone, 1 wear`.
pub fn summary(devices: &[Device]) -> String {
    let phones = devices
        .iter()
        .filter(|device| device.kind.eq_ignore_ascii_case(PHONE))
        .count();
    let wears = devices
        .iter()
        .filter(|device| device.kind.eq_ignore_ascii_case(WEAR))
        .count();
    format!("{} device(s): {phones} phone, {wears} wear", devices.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(serial: &str, kind: &str) -> Device {
        Device {
            serial: serial.to_string(),
            kind: kind.to_string(),
        }
    }

    #[test]
    fn parse_two_devices_sorted_by_serial() {
        let devices = parse("emulator-5556 phone\nemulator-5554 wear\n");
        assert_eq!(
            devices,
            vec![
                device("emulator-5554", "wear"),
                device("emulator-5556", "phone"),
            ]
        );
    }

    #[test]
    fn parse_skips_noise_and_unknown_roles() {
        let devices = parse(
            "List of devices attached\n\
             emulator-5554 watch\n\
             emulator-5556 phone extra\n\
             \n",
        );
        assert!(devices.is_empty());
    }

    #[test]
    fn pair_plan_pairs_wear_then_starts_phone_companion() {
        let phone = device("emulator-5556", "phone");
        let wear = device("emulator-5554", "wear");
        let plan = pair_plan(&phone, &wear);

        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0], "adb -s emulator-5554 pair 127.0.0.1:5555");
        assert!(plan[1].starts_with("adb -s emulator-5556 shell am start"));
    }

    #[test]
    fn pair_plan_uses_a_wireless_phone_serial_as_the_address() {
        let phone = device("192.168.1.5:4455", "phone");
        let wear = device("emulator-5554", "wear");
        let plan = pair_plan(&phone, &wear);

        assert_eq!(plan[0], "adb -s emulator-5554 pair 192.168.1.5:4455");
    }

    #[test]
    fn datalayer_command_has_quoted_path_and_payload() {
        assert_eq!(
            datalayer_message("emulator-5556", "/wear/message", "hello"),
            "adb -s emulator-5556 shell am broadcast -a com.example.WEAR_MESSAGE \
             --es path \"/wear/message\" --es payload \"hello\""
        );
        assert!(datalayer_message("phone", "/chat", "hello world")
            .contains("--es payload \"hello world\""));
    }

    #[test]
    fn verify_message_requires_the_expected_payload() {
        let received = "12-13 10:00:00.000  1234  1234 I Wearable: payload=hello world";
        assert!(verify_message(received, "hello world"));
        assert!(!verify_message(received, "goodbye"));
        assert!(!verify_message(received, ""));
    }

    #[test]
    fn summary_counts_phones_and_wears() {
        let devices = [
            device("emulator-5556", "phone"),
            device("emulator-5554", "wear"),
        ];
        assert_eq!(summary(&devices), "2 device(s): 1 phone, 1 wear");
    }

    #[test]
    fn empty_input_is_harmless() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 device(s): 0 phone, 0 wear");
    }
}
