//! Emulator launch lifecycle for the Device Manager.
//!
//! The emulator is an external process: it starts, registers with ADB, boots,
//! and only then accepts a deployment. This module keeps that lifecycle in one
//! place so the window can show it and refuse to deploy to a half-booted
//! device. Nothing here spawns a process; callers feed observed events into
//! [`EmulatorLaunch::apply`].

/// Lifecycle of one emulator launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmulatorState {
    Stopped,
    Starting,
    WaitingForAdb,
    Booting,
    Ready,
    Stopping,
    Failed,
    Disconnected,
}

/// Something observed about the emulator process or its ADB connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmulatorEvent {
    ProcessStarted,
    /// ADB listed the emulator serial. The first report is the transport
    /// showing up; a later report of the same serial means it is online.
    AdbAppeared(String),
    BootCompleted,
    StopRequested,
    ProcessExited(i32),
    AdbLost,
    Error(String),
}

/// One AVD launch, tracked independently so two emulators cannot be confused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmulatorLaunch {
    pub avd: String,
    pub state: EmulatorState,
    pub serial: Option<String>,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
}

impl EmulatorLaunch {
    pub fn new(avd: &str) -> Self {
        Self {
            avd: avd.to_string(),
            state: EmulatorState::Stopped,
            serial: None,
            exit_code: None,
            error: None,
        }
    }

    /// Feed one observed event into the state machine.
    ///
    /// Events that do not apply to the current state are ignored rather than
    /// treated as errors: the process watcher and the ADB poller run
    /// independently and can report late or out of order.
    pub fn apply(&mut self, event: EmulatorEvent) {
        match event {
            EmulatorEvent::ProcessStarted => self.on_process_started(),
            EmulatorEvent::AdbAppeared(serial) => self.on_adb_appeared(&serial),
            EmulatorEvent::BootCompleted => self.on_boot_completed(),
            EmulatorEvent::StopRequested => self.on_stop_requested(),
            EmulatorEvent::ProcessExited(code) => self.on_process_exited(code),
            EmulatorEvent::AdbLost => self.on_adb_lost(),
            EmulatorEvent::Error(message) => self.on_error(message),
        }
    }

    fn on_process_started(&mut self) {
        // Only a settled launch can start; a duplicate ProcessStarted must not
        // reset a launch that is already under way.
        if self.state == EmulatorState::Stopped {
            self.state = EmulatorState::Starting;
            self.serial = None;
            self.exit_code = None;
            self.error = None;
        }
    }

    fn on_adb_appeared(&mut self, serial: &str) {
        match self.state {
            EmulatorState::Starting => {
                self.serial = Some(serial.to_string());
                self.state = EmulatorState::WaitingForAdb;
            }
            // The same emulator reports twice: first as a transport (offline),
            // then as an online device. Only the online report starts the boot
            // wait, and another emulator's serial must never be adopted.
            EmulatorState::WaitingForAdb => match self.serial.as_deref() {
                Some(tracked) if tracked != serial => {}
                _ => {
                    self.serial = Some(serial.to_string());
                    self.state = EmulatorState::Booting;
                }
            },
            // The bridge came back while the process stayed alive. The boot
            // property decides Ready again; the serial must still match.
            EmulatorState::Disconnected => match self.serial.as_deref() {
                Some(tracked) if tracked != serial => {}
                _ => {
                    self.serial = Some(serial.to_string());
                    self.state = EmulatorState::Booting;
                }
            },
            _ => {}
        }
    }

    fn on_boot_completed(&mut self) {
        // ADB being reachable is not enough; this event is only emitted after
        // `sys.boot_completed=1`, so the device is usable here.
        if self.state == EmulatorState::Booting {
            self.state = EmulatorState::Ready;
        }
    }

    fn on_stop_requested(&mut self) {
        // A disconnected emulator can still have a live process behind it, so
        // it may be stopped too. A launch marked Failed by a startup timeout
        // also still owns its process until it exits.
        if matches!(
            self.state,
            EmulatorState::Starting
                | EmulatorState::WaitingForAdb
                | EmulatorState::Booting
                | EmulatorState::Ready
                | EmulatorState::Disconnected
                | EmulatorState::Failed
        ) {
            self.state = EmulatorState::Stopping;
        }
    }

    fn on_process_exited(&mut self, code: i32) {
        self.exit_code = Some(code);
        match self.state {
            EmulatorState::Stopping => {
                if code == 0 {
                    self.state = EmulatorState::Stopped;
                    self.serial = None;
                } else {
                    self.state = EmulatorState::Failed;
                    self.error = Some(format!("emulator exited with code {code} while stopping"));
                }
            }
            EmulatorState::Starting
            | EmulatorState::WaitingForAdb
            | EmulatorState::Booting
            | EmulatorState::Ready
            | EmulatorState::Disconnected => {
                if code == 0 {
                    self.state = EmulatorState::Stopped;
                    self.serial = None;
                } else {
                    self.state = EmulatorState::Failed;
                    self.error = Some(format!("emulator exited with code {code}"));
                }
            }
            // Late reports after a stop or failure must not reopen the machine.
            EmulatorState::Stopped | EmulatorState::Failed => {}
        }
    }

    fn on_adb_lost(&mut self) {
        // Losing ADB makes the device undeployable even if the process is
        // still alive. This applies before boot too: the process stays owned
        // (only Stop or exit settles it), but the bridge must return and boot
        // must be confirmed again before the device is Ready.
        if matches!(
            self.state,
            EmulatorState::Starting
                | EmulatorState::WaitingForAdb
                | EmulatorState::Booting
                | EmulatorState::Ready
        ) {
            self.state = EmulatorState::Disconnected;
        }
    }

    fn on_error(&mut self, message: String) {
        self.error = Some(message);
        self.state = EmulatorState::Failed;
    }

    /// True while the launch is between process start and a settled state.
    pub fn is_busy(&self) -> bool {
        matches!(
            self.state,
            EmulatorState::Starting
                | EmulatorState::WaitingForAdb
                | EmulatorState::Booting
                | EmulatorState::Stopping
        )
    }

    /// Deployment is allowed only after the boot property has been observed.
    pub fn deployable(&self) -> bool {
        self.state == EmulatorState::Ready
    }
}

/// True only when `getprop` reports `sys.boot_completed=1`.
///
/// ADB can list a device long before Android has finished booting, so callers
/// must wait for this property and not for the device state alone.
pub fn boot_completed(getprop_output: &str) -> bool {
    getprop_output.lines().any(|line| {
        let line = line.trim();
        // `getprop` with no key prints `[name]: [value]`; scripts often pass
        // the flattened `name=value` form.
        if let Some((key, value)) = bracket_pair(line) {
            return key == "sys.boot_completed" && value == "1";
        }
        match line.split_once('=') {
            Some((key, value)) => key.trim() == "sys.boot_completed" && value.trim() == "1",
            None => false,
        }
    })
}

/// True when a `getprop sys.boot_completed` query reports `1`.
///
/// With the key on the command line `getprop` prints only the bare value
/// (`1`), so [`boot_completed`] alone would reject it. Use this for that
/// single-key query; use [`boot_completed`] for `getprop` dumps and
/// `name=value` text.
pub fn boot_property_is_set(output: &str) -> bool {
    output
        .lines()
        .any(|line| line.trim() == "1" || boot_completed(line))
}

fn bracket_pair(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix('[')?;
    let (key, rest) = rest.split_once("]: [")?;
    let value = rest.strip_suffix(']')?;
    Some((key, value))
}

/// Result of a bounded wait for an emulator to finish booting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BootOutcome {
    /// `sys.boot_completed=1` was observed.
    Booted,
    /// The deadline passed while the device still reported an unfinished boot.
    TimedOut {
        serial: String,
        timeout: std::time::Duration,
    },
    /// The poll itself failed; retrying would not help.
    AdbError { serial: String, message: String },
}

impl BootOutcome {
    /// True only when the device finished booting.
    pub fn booted(&self) -> bool {
        matches!(self, Self::Booted)
    }

    /// Human-readable error naming the serial and, for a timeout, the limit.
    pub fn error(&self) -> Option<String> {
        match self {
            Self::Booted => None,
            Self::TimedOut { serial, timeout } => Some(format!(
                "emulator {serial} did not finish booting within {} ms",
                timeout.as_millis()
            )),
            Self::AdbError { serial, message } => Some(format!(
                "adb failed for {serial} while waiting for boot: {message}"
            )),
        }
    }
}

/// Poll for boot completion, sleeping `poll_interval` between attempts.
///
/// `poll` returns the `getprop sys.boot_completed` output for the serial. The
/// wait ends on the first booted result, an adb error, or when the logical
/// elapsed time reaches `timeout`; a zero interval is treated as 1 ms so the
/// loop is always bounded. This wrapper sleeps for real.
pub fn wait_for_boot(
    serial: &str,
    timeout: std::time::Duration,
    poll_interval: std::time::Duration,
    poll: impl FnMut(&str) -> Result<String, String>,
) -> BootOutcome {
    wait_for_boot_with(serial, timeout, poll_interval, poll, std::thread::sleep)
}

/// [`wait_for_boot`] with an injected sleep, so tests stay instant.
pub fn wait_for_boot_with(
    serial: &str,
    timeout: std::time::Duration,
    poll_interval: std::time::Duration,
    mut poll: impl FnMut(&str) -> Result<String, String>,
    mut sleep: impl FnMut(std::time::Duration),
) -> BootOutcome {
    let interval = if poll_interval.is_zero() {
        std::time::Duration::from_millis(1)
    } else {
        poll_interval
    };
    let mut elapsed = std::time::Duration::ZERO;
    loop {
        match poll(serial) {
            Ok(output) if boot_property_is_set(&output) => return BootOutcome::Booted,
            Ok(_) => {}
            Err(message) => {
                return BootOutcome::AdbError {
                    serial: serial.to_string(),
                    message,
                }
            }
        }
        elapsed = elapsed.saturating_add(interval);
        if elapsed >= timeout {
            return BootOutcome::TimedOut {
                serial: serial.to_string(),
                timeout,
            };
        }
        sleep(interval);
    }
}

/// Command-line arguments for `emulator.exe`.
///
/// A cold boot ignores the saved snapshot so the AVD starts from a known disk
/// image; a warm boot keeps it and only skips the boot animation.
pub fn launch_args(avd: &str, cold_boot: bool) -> Vec<String> {
    let boot_flag = if cold_boot {
        "-no-snapshot-load"
    } else {
        "-no-boot-anim"
    };
    vec![
        "-avd".to_string(),
        avd.to_string(),
        boot_flag.to_string(),
        "-netdelay".to_string(),
        "none".to_string(),
        "-netspeed".to_string(),
        "full".to_string(),
    ]
}

/// Duplicate-launch prevention: AVD names identify a running emulator.
pub fn is_running(running_avds: &[String], avd: &str) -> bool {
    running_avds.iter().any(|running| running == avd)
}

/// Map an ADB serial to its AVD, using the exact serial only.
///
/// Several emulators are usually attached at once, so falling back to the
/// first instance would deploy to the wrong device.
pub fn map_serial(instances: &[(String, String)], serial: &str) -> Option<String> {
    instances
        .iter()
        .find(|(instance_serial, _)| instance_serial == serial)
        .map(|(_, avd)| avd.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn booting_launch(avd: &str, serial: &str) -> EmulatorLaunch {
        let mut launch = EmulatorLaunch::new(avd);
        launch.apply(EmulatorEvent::ProcessStarted);
        launch.apply(EmulatorEvent::AdbAppeared(serial.to_string()));
        launch.apply(EmulatorEvent::AdbAppeared(serial.to_string()));
        launch
    }

    fn has_pair(args: &[String], first: &str, second: &str) -> bool {
        args.windows(2)
            .any(|pair| pair[0] == first && pair[1] == second)
    }

    #[test]
    fn happy_path_reaches_ready() {
        let mut launch = EmulatorLaunch::new("Pixel_7");
        assert_eq!(launch.state, EmulatorState::Stopped);
        assert!(!launch.is_busy());
        assert!(!launch.deployable());

        launch.apply(EmulatorEvent::ProcessStarted);
        assert_eq!(launch.state, EmulatorState::Starting);
        assert!(launch.is_busy());

        launch.apply(EmulatorEvent::AdbAppeared("emulator-5554".to_string()));
        assert_eq!(launch.state, EmulatorState::WaitingForAdb);
        assert_eq!(launch.serial.as_deref(), Some("emulator-5554"));

        launch.apply(EmulatorEvent::AdbAppeared("emulator-5554".to_string()));
        assert_eq!(launch.state, EmulatorState::Booting);
        assert!(!launch.deployable());

        launch.apply(EmulatorEvent::BootCompleted);
        assert_eq!(launch.state, EmulatorState::Ready);
        assert!(launch.deployable());
        assert!(!launch.is_busy());
    }

    #[test]
    fn early_exit_goes_to_failed() {
        let mut launch = EmulatorLaunch::new("Pixel_7");
        launch.apply(EmulatorEvent::ProcessStarted);
        launch.apply(EmulatorEvent::ProcessExited(1));
        assert_eq!(launch.state, EmulatorState::Failed);
        assert_eq!(launch.exit_code, Some(1));
        assert!(!launch.is_busy());
        assert!(!launch.deployable());
    }

    #[test]
    fn error_event_goes_to_failed() {
        let mut launch = EmulatorLaunch::new("Pixel_7");
        launch.apply(EmulatorEvent::ProcessStarted);
        launch.apply(EmulatorEvent::Error("emulator.exe not found".to_string()));
        assert_eq!(launch.state, EmulatorState::Failed);
        assert_eq!(launch.error.as_deref(), Some("emulator.exe not found"));
    }

    #[test]
    fn boot_timeout_stays_in_booting() {
        // No BootCompleted arrives: the launch must stay busy and undeployable
        // instead of treating ADB connectivity as a finished boot.
        let launch = booting_launch("Pixel_7", "emulator-5554");
        assert_eq!(launch.state, EmulatorState::Booting);
        assert!(launch.is_busy());
        assert!(!launch.deployable());
    }

    #[test]
    fn duplicate_launch_is_prevented() {
        let running = vec!["Pixel_7".to_string(), "Pixel_8".to_string()];
        assert!(is_running(&running, "Pixel_7"));
        assert!(!is_running(&running, "Pixel_9"));
        assert!(!is_running(&[], "Pixel_7"));
    }

    #[test]
    fn serial_maps_to_exact_emulator_not_first() {
        let instances = vec![
            ("emulator-5554".to_string(), "Pixel_7".to_string()),
            ("emulator-5556".to_string(), "Pixel_8".to_string()),
        ];
        assert_eq!(
            map_serial(&instances, "emulator-5556").as_deref(),
            Some("Pixel_8")
        );
        assert_eq!(
            map_serial(&instances, "emulator-5554").as_deref(),
            Some("Pixel_7")
        );
        assert_eq!(map_serial(&instances, "emulator-9999"), None);
    }

    #[test]
    fn another_serial_does_not_take_over_the_launch() {
        let mut launch = EmulatorLaunch::new("Pixel_7");
        launch.apply(EmulatorEvent::ProcessStarted);
        launch.apply(EmulatorEvent::AdbAppeared("emulator-5554".to_string()));
        launch.apply(EmulatorEvent::AdbAppeared("emulator-5556".to_string()));
        assert_eq!(launch.state, EmulatorState::WaitingForAdb);
        assert_eq!(launch.serial.as_deref(), Some("emulator-5554"));
    }

    #[test]
    fn deployable_only_in_ready() {
        let mut launch = EmulatorLaunch::new("Pixel_7");
        assert!(!launch.deployable());
        launch.apply(EmulatorEvent::ProcessStarted);
        assert!(!launch.deployable());
        launch.apply(EmulatorEvent::AdbAppeared("emulator-5554".to_string()));
        assert!(!launch.deployable());
        launch.apply(EmulatorEvent::AdbAppeared("emulator-5554".to_string()));
        assert!(!launch.deployable());
        launch.apply(EmulatorEvent::BootCompleted);
        assert!(launch.deployable());
        launch.apply(EmulatorEvent::StopRequested);
        assert!(!launch.deployable());
    }

    #[test]
    fn cold_boot_args_skip_the_snapshot() {
        let args = launch_args("Pixel_7", true);
        assert!(args.iter().any(|arg| arg == "-avd"));
        assert!(args.iter().any(|arg| arg == "Pixel_7"));
        assert!(args.iter().any(|arg| arg == "-no-snapshot-load"));
        assert!(!args.iter().any(|arg| arg == "-no-boot-anim"));
        assert!(has_pair(&args, "-netdelay", "none"));
        assert!(has_pair(&args, "-netspeed", "full"));
    }

    #[test]
    fn warm_boot_args_skip_the_animation() {
        let args = launch_args("Pixel_7", false);
        assert!(args.iter().any(|arg| arg == "-no-boot-anim"));
        assert!(!args.iter().any(|arg| arg == "-no-snapshot-load"));
        assert!(has_pair(&args, "-netdelay", "none"));
        assert!(has_pair(&args, "-netspeed", "full"));
    }

    #[test]
    fn stop_flow_settles_back_to_stopped() {
        let mut launch = booting_launch("Pixel_7", "emulator-5554");
        launch.apply(EmulatorEvent::BootCompleted);
        launch.apply(EmulatorEvent::StopRequested);
        assert_eq!(launch.state, EmulatorState::Stopping);
        assert!(launch.is_busy());
        launch.apply(EmulatorEvent::ProcessExited(0));
        assert_eq!(launch.state, EmulatorState::Stopped);
        assert!(!launch.is_busy());
    }

    #[test]
    fn adb_lost_after_ready_disconnects() {
        let mut launch = booting_launch("Pixel_7", "emulator-5554");
        launch.apply(EmulatorEvent::BootCompleted);
        launch.apply(EmulatorEvent::AdbLost);
        assert_eq!(launch.state, EmulatorState::Disconnected);
        assert!(!launch.deployable());
        assert!(!launch.is_busy());
    }

    #[test]
    fn adb_lost_during_boot_disconnects_but_keeps_the_process_owned() {
        let mut launch = booting_launch("Pixel_7", "emulator-5554");
        launch.apply(EmulatorEvent::AdbLost);
        assert_eq!(launch.state, EmulatorState::Disconnected);
        assert_eq!(launch.serial.as_deref(), Some("emulator-5554"));
        assert!(!launch.deployable());
        // Stop still works: the process is alive behind the lost bridge.
        launch.apply(EmulatorEvent::StopRequested);
        assert_eq!(launch.state, EmulatorState::Stopping);
    }

    #[test]
    fn bridge_return_moves_disconnected_back_to_booting_for_the_same_serial() {
        let mut launch = booting_launch("Pixel_7", "emulator-5554");
        launch.apply(EmulatorEvent::BootCompleted);
        launch.apply(EmulatorEvent::AdbLost);
        launch.apply(EmulatorEvent::AdbAppeared("emulator-5556".to_string()));
        assert_eq!(launch.state, EmulatorState::Disconnected);
        launch.apply(EmulatorEvent::AdbAppeared("emulator-5554".to_string()));
        assert_eq!(launch.state, EmulatorState::Booting);
        assert!(!launch.deployable());
        launch.apply(EmulatorEvent::BootCompleted);
        assert_eq!(launch.state, EmulatorState::Ready);
    }

    #[test]
    fn boot_completed_requires_the_property() {
        assert!(boot_completed("sys.boot_completed=1\n"));
        assert!(boot_completed("sys.boot_completed=1\r\n"));
        assert!(boot_completed("[sys.boot_completed]: [1]\n"));
        assert!(!boot_completed("sys.boot_completed=0\n"));
        assert!(!boot_completed("dev.bootcomplete=1\n"));
        assert!(!boot_completed("device\n"));
        assert!(!boot_completed("1\n"));
        assert!(!boot_completed(""));
    }

    #[test]
    fn boot_property_is_set_accepts_the_bare_getprop_value() {
        // `adb shell getprop sys.boot_completed` prints just the value.
        assert!(boot_property_is_set("1\n"));
        assert!(boot_property_is_set("1\r\n"));
        assert!(boot_property_is_set("sys.boot_completed=1\n"));
        assert!(!boot_property_is_set("0\n"));
        assert!(!boot_property_is_set("device\n"));
        assert!(!boot_property_is_set(""));
    }

    #[test]
    fn wait_for_boot_returns_when_the_property_is_set() {
        let mut polls = 0;
        let mut sleeps = 0;
        let outcome = wait_for_boot_with(
            "emulator-5554",
            std::time::Duration::from_millis(100),
            std::time::Duration::from_millis(10),
            |_| {
                polls += 1;
                Ok("sys.boot_completed=1".to_string())
            },
            |_| sleeps += 1,
        );
        assert_eq!(outcome, BootOutcome::Booted);
        assert!(outcome.booted());
        assert_eq!(outcome.error(), None);
        assert_eq!((polls, sleeps), (1, 0));
    }

    #[test]
    fn wait_for_boot_times_out_with_serial_and_timeout() {
        let mut polls = 0;
        let mut sleeps = 0;
        let outcome = wait_for_boot_with(
            "emulator-5556",
            std::time::Duration::from_millis(3),
            std::time::Duration::from_millis(1),
            |_| {
                polls += 1;
                Ok("sys.boot_completed=0".to_string())
            },
            |_| sleeps += 1,
        );
        assert_eq!(
            outcome,
            BootOutcome::TimedOut {
                serial: "emulator-5556".to_string(),
                timeout: std::time::Duration::from_millis(3),
            }
        );
        assert_eq!((polls, sleeps), (3, 2));
        let message = outcome.error().unwrap();
        assert!(message.contains("emulator-5556"), "{message}");
        assert!(message.contains("3 ms"), "{message}");
    }

    #[test]
    fn wait_for_boot_stops_on_an_adb_error() {
        let mut calls = 0;
        let mut sleeps = 0;
        let outcome = wait_for_boot_with(
            "emulator-5554",
            std::time::Duration::from_secs(1),
            std::time::Duration::from_millis(5),
            |_| {
                calls += 1;
                if calls == 1 {
                    Ok("sys.boot_completed=0".to_string())
                } else {
                    Err("device offline".to_string())
                }
            },
            |_| sleeps += 1,
        );
        assert_eq!(
            outcome,
            BootOutcome::AdbError {
                serial: "emulator-5554".to_string(),
                message: "device offline".to_string(),
            }
        );
        assert_eq!((calls, sleeps), (2, 1));
        assert!(outcome.error().unwrap().contains("device offline"));
    }

    #[test]
    fn wait_for_boot_zero_interval_and_timeout_are_bounded() {
        let mut polls = 0;
        let outcome = wait_for_boot_with(
            "serial",
            std::time::Duration::ZERO,
            std::time::Duration::ZERO,
            |_| {
                polls += 1;
                Ok(String::new())
            },
            |_| {},
        );
        assert!(matches!(outcome, BootOutcome::TimedOut { .. }));
        assert_eq!(polls, 1);
    }
}
