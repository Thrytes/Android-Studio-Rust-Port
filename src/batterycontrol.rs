//! Low-battery simulation for a running emulator or device.
//!
//! `adb shell dumpsys battery` both reports the current state and accepts
//! overrides. A low-battery scenario is therefore: set the level, unplug the
//! charger, exercise the app, then reset. Keeping the command builders here
//! makes that order explicit and testable without a device.

/// Battery state as reported by `dumpsys battery`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Battery {
    pub level: u32,
    pub ac_powered: bool,
    pub status: String,
}

fn status_name(code: u32) -> String {
    match code {
        2 => "Charging",
        3 => "Discharging",
        4 => "Not charging",
        5 => "Full",
        // 1 is "Unknown"; so is anything the platform might add later.
        _ => "Unknown",
    }
    .to_string()
}

/// Parse the output of `dumpsys battery`.
///
/// Missing or malformed fields keep the defaults (level 0, no AC, "Unknown")
/// so a partial dump never invents a charge state.
pub fn parse(status: &str) -> Battery {
    let mut battery = Battery {
        level: 0,
        ac_powered: false,
        status: "Unknown".to_string(),
    };

    for line in status.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "level" => battery.level = value.parse().unwrap_or(0),
            "AC powered" => battery.ac_powered = value.eq_ignore_ascii_case("true"),
            "status" => battery.status = status_name(value.parse().unwrap_or(1)),
            _ => {}
        }
    }

    battery
}

/// Override the reported charge level. The emulator rejects values above 100.
pub fn set_command(serial: &str, level: u32) -> String {
    format!(
        "adb -s {serial} shell dumpsys battery set level {}",
        level.min(100)
    )
}

/// Make the device believe the charger was removed.
pub fn unplug_command(serial: &str) -> String {
    format!("adb -s {serial} shell dumpsys battery unplug")
}

/// Drop all overrides and return to the real battery state.
pub fn restore_command(serial: &str) -> String {
    format!("adb -s {serial} shell dumpsys battery reset")
}

/// One-line charge indicator, for example `[####------] 40%`.
///
/// `width` is the number of cells; a zero width still renders one cell so the
/// bar remains readable. Any non-zero level shows at least one `#`, otherwise
/// a 1% battery at width 10 would look empty.
pub fn level_bar(level: u32, width: usize) -> String {
    let level = level.min(100);
    let width = width.max(1);
    let mut filled = (level as usize * width) / 100;
    if level > 0 && filled == 0 {
        filled = 1;
    }
    format!(
        "[{}{}] {level}%",
        "#".repeat(filled),
        "-".repeat(width - filled)
    )
}

/// Charge level at or below which the low-battery plan should be used.
pub fn is_low(level: u32) -> bool {
    level <= 15
}

/// Commands that simulate a low battery and always restore afterwards.
///
/// Restore is last on purpose: callers can run the plan as-is and leave the
/// device in a clean state even when the middle command fails.
pub fn low_battery_plan(serial: &str, level: u32) -> Vec<String> {
    vec![
        set_command(serial, level),
        unplug_command(serial),
        restore_command(serial),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMPSYS: &str = "\
Current Battery Service state:
  AC powered: true
  USB powered: false
  Wireless powered: false
  status: 2
  health: 2
  present: true
  level: 87
  scale: 100
  voltage: 4200
  temperature: 280
  technology: Li-ion
";

    #[test]
    fn parses_full_dumpsys_output() {
        let battery = parse(DUMPSYS);
        assert_eq!(battery.level, 87);
        assert!(battery.ac_powered);
        assert_eq!(battery.status, "Charging");
    }

    #[test]
    fn parse_defaults_when_fields_are_missing() {
        let battery = parse("Current Battery Service state:\n  voltage: 4200\n");
        assert_eq!(battery.level, 0);
        assert!(!battery.ac_powered);
        assert_eq!(battery.status, "Unknown");
    }

    #[test]
    fn maps_status_codes() {
        assert_eq!(parse("status: 1").status, "Unknown");
        assert_eq!(parse("status: 2").status, "Charging");
        assert_eq!(parse("status: 3").status, "Discharging");
        assert_eq!(parse("status: 4").status, "Not charging");
        assert_eq!(parse("status: 5").status, "Full");
        assert_eq!(parse("status: 99").status, "Unknown");
    }

    #[test]
    fn set_command_clamps_level() {
        assert_eq!(
            set_command("emulator-5554", 42),
            "adb -s emulator-5554 shell dumpsys battery set level 42"
        );
        assert_eq!(
            set_command("emulator-5554", 150),
            "adb -s emulator-5554 shell dumpsys battery set level 100"
        );
    }

    #[test]
    fn unplug_command_targets_serial() {
        assert_eq!(
            unplug_command("emulator-5554"),
            "adb -s emulator-5554 shell dumpsys battery unplug"
        );
    }

    #[test]
    fn restore_command_targets_serial() {
        assert_eq!(
            restore_command("emulator-5554"),
            "adb -s emulator-5554 shell dumpsys battery reset"
        );
    }

    #[test]
    fn level_bar_full_empty_and_half() {
        assert_eq!(level_bar(100, 10), "[##########] 100%");
        assert_eq!(level_bar(0, 10), "[----------] 0%");
        assert_eq!(level_bar(50, 10), "[#####-----] 50%");
        assert_eq!(level_bar(40, 10), "[####------] 40%");
    }

    #[test]
    fn level_bar_clamps_level_and_width() {
        assert_eq!(level_bar(150, 10), "[##########] 100%");
        assert_eq!(level_bar(40, 0), "[#] 40%");
        assert_eq!(level_bar(1, 10), "[#---------] 1%");
    }

    #[test]
    fn is_low_uses_fifteen_percent_threshold() {
        assert!(is_low(0));
        assert!(is_low(15));
        assert!(!is_low(16));
    }

    #[test]
    fn plan_orders_set_unplug_then_restore() {
        let plan = low_battery_plan("emulator-5554", 5);
        assert_eq!(
            plan,
            vec![
                "adb -s emulator-5554 shell dumpsys battery set level 5".to_string(),
                "adb -s emulator-5554 shell dumpsys battery unplug".to_string(),
                "adb -s emulator-5554 shell dumpsys battery reset".to_string(),
            ]
        );
        assert!(plan.last().unwrap().ends_with("battery reset"));
    }
}
