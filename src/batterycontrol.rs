//! Low-battery simulation for a running emulator or device.
//!
//! `adb shell dumpsys battery` both reports the current state and accepts
//! overrides. A low-battery scenario is therefore: set the level, unplug the
//! charger, exercise the app, then reset. Keeping the command builders here
//! makes that order explicit and testable without a device. [`run_simulation`]
//! drives the whole sequence through a caller-supplied adb executor and checks
//! each step against the guest's own `dumpsys battery` output.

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

/// Command that prints the state [`parse`] and [`charging`] read.
pub fn status_command(serial: &str) -> String {
    format!("adb -s {serial} shell dumpsys battery")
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

/// Whether any charger (AC, USB or wireless) is connected in `dumpsys` output.
///
/// [`parse`] keeps only the AC flag, but an unplugged emulator can still report
/// USB or wireless power, so the applied check has to read all three.
pub fn charging(status: &str) -> bool {
    status.lines().any(|line| {
        let Some((key, value)) = line.split_once(':') else {
            return false;
        };
        matches!(
            key.trim(),
            "AC powered" | "USB powered" | "Wireless powered"
        ) && value.trim().eq_ignore_ascii_case("true")
    })
}

/// Whether the guest reports the simulated battery: the level was applied
/// (clamped like [`set_command`]) and no charger is connected.
pub fn override_applied(status: &str, level: u32) -> bool {
    parse(status).level == level.min(100) && !charging(status)
}

/// Whether the guest is back to `original` after [`restore_command`].
///
/// Compares the charge level and charger flag - the two things the scenario
/// overrides. The status code is not compared because it follows the real
/// battery, which may legitimately change between capture and reset.
pub fn override_restored(status: &str, original: &Battery) -> bool {
    let battery = parse(status);
    battery.level == original.level && battery.ac_powered == original.ac_powered
}

/// The guest state a simulation overrides, captured before applying it.
///
/// [`Battery`] keeps the fields the IDE displays, while `charging` remembers
/// every power source: an emulator that is unplugged from AC can still report
/// USB power, and a restore check that only looked at AC would miss it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub battery: Battery,
    pub charging: bool,
}

/// Capture the state that [`restore_command`] has to bring back.
pub fn snapshot(status: &str) -> Snapshot {
    Snapshot {
        battery: parse(status),
        charging: charging(status),
    }
}

/// Apply/restore commands and checks for one low-battery simulation.
///
/// The commands are held together with the captured state so the checks after
/// applying and after restoring use the same numbers that were sent to the
/// guest. Nothing here talks to a device; [`run_simulation`] supplies the
/// executor and the interactive device controls can drive the steps by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Simulation {
    pub serial: String,
    pub level: u32,
    pub original: Snapshot,
}

impl Simulation {
    /// Bind a simulation for `serial` to the guest state in `status`.
    pub fn capture(serial: &str, level: u32, status: &str) -> Self {
        Self {
            serial: serial.to_string(),
            level,
            original: snapshot(status),
        }
    }

    /// Commands that put the guest into the simulated low-battery state.
    ///
    /// The charger is removed after the level is set: a charging device keeps
    /// reporting the real charge, so the level override only takes effect
    /// once every power source is off.
    pub fn apply_commands(&self) -> Vec<String> {
        vec![
            set_command(&self.serial, self.level),
            unplug_command(&self.serial),
        ]
    }

    /// Command that returns the guest to the captured state.
    pub fn restore_command(&self) -> String {
        restore_command(&self.serial)
    }

    /// Check the guest dump after [`Self::apply_commands`] ran.
    pub fn applied(&self, status: &str) -> Result<(), String> {
        let expected = self.level.min(100);
        let battery = parse(status);
        if battery.level != expected {
            return Err(format!(
                "Battery level is {}%, expected {expected}%.",
                battery.level
            ));
        }
        if charging(status) {
            return Err(
                "The device still reports a charger; unplug it before testing.".to_string(),
            );
        }
        Ok(())
    }

    /// Check the guest dump after [`Self::restore_command`] ran.
    pub fn restored(&self, status: &str) -> Result<(), String> {
        let battery = parse(status);
        if battery.level != self.original.battery.level {
            return Err(format!(
                "Battery level is {}%, expected the original {}%.",
                battery.level, self.original.battery.level
            ));
        }
        if charging(status) != self.original.charging {
            return Err("Charger state differs from the captured state.".to_string());
        }
        Ok(())
    }
}

/// Run one low-battery simulation end to end through `exec`.
///
/// `exec` runs one adb command and returns its output. The original state is
/// captured first, the level is applied and verified, and the guest is reset
/// afterwards even when a command or the check fails - a device left at 5%
/// would poison every later run. Returns the captured state on success.
pub fn run_simulation(
    serial: &str,
    level: u32,
    mut exec: impl FnMut(&str) -> Result<String, String>,
) -> Result<Snapshot, String> {
    let status = exec(&status_command(serial))?;
    let simulation = Simulation::capture(serial, level, &status);

    let applied = (|| {
        for command in simulation.apply_commands() {
            exec(&command)?;
        }
        let status = exec(&status_command(serial))?;
        simulation.applied(&status)
    })();

    // Restore unconditionally: a failure above may have left the override on.
    let restored = exec(&simulation.restore_command())
        .and_then(|_| exec(&status_command(serial)))
        .and_then(|status| simulation.restored(&status))
        .map_err(|error| format!("Could not restore the battery: {error}"));

    applied?;
    restored.map(|()| simulation.original)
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

    #[test]
    fn charging_reads_every_power_source() {
        assert!(charging("AC powered: true"));
        assert!(charging("USB powered: true"));
        assert!(charging("Wireless powered: true"));
        assert!(!charging(
            "AC powered: false\nUSB powered: false\nWireless powered: false"
        ));
        assert!(!charging("level: 50"));
    }

    #[test]
    fn override_is_verified_from_the_guest_dump() {
        let applied = "level: 5\nAC powered: false\nUSB powered: false\nstatus: 3";
        assert!(override_applied(applied, 5));
        assert!(!override_applied(applied, 6));
        // Still charging: the override did not take effect.
        assert!(!override_applied("level: 5\nAC powered: true", 5));
        // The command clamps above 100, and the check follows it.
        assert!(override_applied("level: 100\nAC powered: false", 150));
    }

    #[test]
    fn restoration_is_verified_against_the_captured_state() {
        let original = parse(DUMPSYS);
        assert!(override_restored(DUMPSYS, &original));
        assert!(!override_restored("level: 5\nAC powered: false", &original));
    }

    #[test]
    fn status_command_prints_the_battery_dump() {
        assert_eq!(
            status_command("emulator-5554"),
            "adb -s emulator-5554 shell dumpsys battery"
        );
    }

    #[test]
    fn snapshot_keeps_the_level_and_every_power_source() {
        let state = snapshot("level: 42\nAC powered: false\nUSB powered: true");
        assert_eq!(state.battery.level, 42);
        assert!(!state.battery.ac_powered);
        assert!(state.charging);
    }

    #[test]
    fn simulation_builds_apply_and_restore_commands() {
        let simulation = Simulation::capture("emulator-5554", 5, DUMPSYS);
        assert_eq!(
            simulation.apply_commands(),
            vec![
                "adb -s emulator-5554 shell dumpsys battery set level 5".to_string(),
                "adb -s emulator-5554 shell dumpsys battery unplug".to_string(),
            ]
        );
        assert_eq!(
            simulation.restore_command(),
            "adb -s emulator-5554 shell dumpsys battery reset"
        );
    }

    #[test]
    fn applied_check_reads_the_guest_dump() {
        let simulation = Simulation::capture("s", 5, DUMPSYS);
        assert_eq!(simulation.applied("level: 5\nAC powered: false"), Ok(()));

        let error = simulation
            .applied("level: 6\nAC powered: false")
            .unwrap_err();
        assert!(error.contains("5%"), "{error}");

        let error = simulation
            .applied("level: 5\nAC powered: true")
            .unwrap_err();
        assert!(error.contains("charger"), "{error}");

        // The command clamps above 100, and the check follows it.
        let clamped = Simulation::capture("s", 150, DUMPSYS);
        assert_eq!(clamped.applied("level: 100\nAC powered: false"), Ok(()));
    }

    #[test]
    fn restored_check_compares_the_captured_state() {
        let simulation = Simulation::capture("s", 5, DUMPSYS);
        assert_eq!(simulation.restored(DUMPSYS), Ok(()));

        let error = simulation
            .restored("level: 6\nAC powered: true")
            .unwrap_err();
        assert!(error.contains("87%"), "{error}");

        // parse() sees the same level and AC flag, but USB power is still on.
        let unplugged =
            Simulation::capture("s", 5, "level: 87\nAC powered: false\nUSB powered: false");
        let error = unplugged
            .restored("level: 87\nAC powered: false\nUSB powered: true")
            .unwrap_err();
        assert!(error.contains("Charger"), "{error}");
    }

    /// A battery guest that answers the commands the simulation sends.
    struct FakeGuest {
        level: u32,
        ac: bool,
        usb: bool,
        commands: Vec<String>,
        fail_on: Option<&'static str>,
        ignore_unplug: bool,
    }

    impl FakeGuest {
        fn new() -> Self {
            Self {
                level: 87,
                ac: true,
                usb: false,
                commands: Vec::new(),
                fail_on: None,
                ignore_unplug: false,
            }
        }

        fn dump(&self) -> String {
            format!(
                "level: {}\nAC powered: {}\nUSB powered: {}\nWireless powered: false",
                self.level, self.ac, self.usb
            )
        }

        fn exec(&mut self, command: &str) -> Result<String, String> {
            self.commands.push(command.to_string());
            if let Some(fragment) = self.fail_on {
                if command.contains(fragment) {
                    return Err("device offline".to_string());
                }
            }
            if command.ends_with("shell dumpsys battery") {
                Ok(self.dump())
            } else if let Some(level) =
                command.strip_prefix("adb -s emulator-5554 shell dumpsys battery set level ")
            {
                self.level = level.parse().unwrap();
                Ok(String::new())
            } else if command.ends_with("shell dumpsys battery unplug") {
                if !self.ignore_unplug {
                    self.ac = false;
                    self.usb = false;
                }
                Ok(String::new())
            } else if command.ends_with("shell dumpsys battery reset") {
                self.level = 87;
                self.ac = true;
                self.usb = false;
                Ok(String::new())
            } else {
                Err(format!("unexpected command: {command}"))
            }
        }
    }

    #[test]
    fn run_simulation_applies_and_restores_the_guest() {
        let mut guest = FakeGuest::new();
        let original = run_simulation("emulator-5554", 5, |command| guest.exec(command)).unwrap();

        assert_eq!(original.battery.level, 87);
        assert!(original.charging);
        // The guest is back in its original state.
        assert_eq!(guest.level, 87);
        assert!(guest.ac);
        assert_eq!(
            guest.commands,
            vec![
                "adb -s emulator-5554 shell dumpsys battery".to_string(),
                "adb -s emulator-5554 shell dumpsys battery set level 5".to_string(),
                "adb -s emulator-5554 shell dumpsys battery unplug".to_string(),
                "adb -s emulator-5554 shell dumpsys battery".to_string(),
                "adb -s emulator-5554 shell dumpsys battery reset".to_string(),
                "adb -s emulator-5554 shell dumpsys battery".to_string(),
            ]
        );
    }

    #[test]
    fn run_simulation_restores_after_a_rejected_override() {
        let mut guest = FakeGuest::new();
        guest.ignore_unplug = true;
        let error = run_simulation("emulator-5554", 5, |command| guest.exec(command)).unwrap_err();

        assert!(error.contains("charger"), "{error}");
        // Reset still ran, so the level override does not outlive the failure.
        assert_eq!(guest.level, 87);
        assert!(guest
            .commands
            .iter()
            .any(|command| command.ends_with("battery reset")));
    }

    #[test]
    fn run_simulation_restores_after_a_failed_command() {
        let mut guest = FakeGuest::new();
        guest.fail_on = Some("unplug");
        let error = run_simulation("emulator-5554", 5, |command| guest.exec(command)).unwrap_err();

        assert_eq!(error, "device offline");
        assert_eq!(guest.level, 87);
        assert!(guest
            .commands
            .iter()
            .any(|command| command.ends_with("battery reset")));
    }

    #[test]
    fn run_simulation_reports_a_failed_restore() {
        let mut guest = FakeGuest::new();
        guest.fail_on = Some("reset");
        let error = run_simulation("emulator-5554", 5, |command| guest.exec(command)).unwrap_err();

        assert!(error.contains("Could not restore the battery"), "{error}");
    }
}
