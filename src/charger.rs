//! Charger connection simulation for a running device.
//!
//! Unplugging the virtual charger should leave the reported battery level alone
//! while the system delivers a power-disconnected broadcast. Keeping the
//! command builders, parser and summary here makes that sequence testable
//! without a device.

/// Command that removes the virtual AC charger.
pub fn unplug_command(serial: &str) -> String {
    format!("adb -s {serial} shell dumpsys battery unplug")
}

/// Command that plugs the virtual AC charger back in.
pub fn plug_command(serial: &str) -> String {
    format!("adb -s {serial} shell dumpsys battery set ac 1")
}

/// Broadcast that matches the charger transition.
pub fn action_for(ac: bool) -> &'static str {
    if ac {
        "android.intent.action.ACTION_POWER_CONNECTED"
    } else {
        "android.intent.action.ACTION_POWER_DISCONNECTED"
    }
}

/// Parse the fields of `dumpsys battery` that matter for a charger transition.
///
/// Missing or malformed values keep the defaults so a partial dump never claims
/// the device is charging.
pub fn parse_battery(text: &str) -> (u32, bool, bool) {
    let mut level = 0;
    let mut ac = false;
    let mut usb = false;

    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "level" => level = value.parse().unwrap_or(0),
            "AC powered" => ac = value.eq_ignore_ascii_case("true"),
            "USB powered" => usb = value.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }

    (level, ac, usb)
}

/// Whether unplugging left the reported level fixed.
pub fn level_unchanged(before: u32, after: u32) -> bool {
    before == after
}

/// One-line state after parsing a battery dump.
pub fn summary(text: &str) -> String {
    let (level, ac, _) = parse_battery(text);
    if ac {
        format!("level {level}, ac plugged")
    } else {
        format!("level {level}, on battery")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AC_DUMP: &str = "\
Current Battery Service state:
  AC powered: true
  USB powered: false
  level: 87
";

    #[test]
    fn unplug_command_targets_serial() {
        assert_eq!(
            unplug_command("emulator-5554"),
            "adb -s emulator-5554 shell dumpsys battery unplug"
        );
    }

    #[test]
    fn plug_command_targets_serial() {
        assert_eq!(
            plug_command("emulator-5554"),
            "adb -s emulator-5554 shell dumpsys battery set ac 1"
        );
    }

    #[test]
    fn actions_match_charger_state() {
        assert_eq!(
            action_for(true),
            "android.intent.action.ACTION_POWER_CONNECTED"
        );
        assert_eq!(
            action_for(false),
            "android.intent.action.ACTION_POWER_DISCONNECTED"
        );
    }

    #[test]
    fn parses_ac_powered_dump() {
        assert_eq!(parse_battery(AC_DUMP), (87, true, false));
    }

    #[test]
    fn parses_usb_powered_dump() {
        let text = "  AC powered: false\n  USB powered: true\n  level: 42\n";
        assert_eq!(parse_battery(text), (42, false, true));
    }

    #[test]
    fn parse_defaults_when_fields_are_missing() {
        let text = "Current Battery Service state:\n  voltage: 4200\n";
        assert_eq!(parse_battery(text), (0, false, false));
    }

    #[test]
    fn level_unchanged_compares_before_and_after() {
        assert!(level_unchanged(87, 87));
        assert!(!level_unchanged(87, 86));
    }

    #[test]
    fn summary_reports_plugged_state() {
        assert_eq!(summary(AC_DUMP), "level 87, ac plugged");
    }

    #[test]
    fn summary_reports_unplugged_state() {
        let text = "  AC powered: false\n  level: 87\n";
        assert_eq!(summary(text), "level 87, on battery");
    }

    #[test]
    fn empty_text_uses_defaults() {
        assert_eq!(parse_battery(""), (0, false, false));
        assert_eq!(summary(""), "level 0, on battery");
    }
}
