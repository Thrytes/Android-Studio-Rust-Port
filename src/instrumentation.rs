//! Instrumentation test-runner support for `adb shell am instrument`.
//!
//! The Test Runner drives Android instrumentation tests through adb: it checks
//! that a device is connected, builds the `am instrument` command, and parses
//! the free-form console output into a typed result. adb output is never
//! guaranteed to be well-formed, so every parser skips what it does not
//! understand and returns an "unknown" outcome instead of panicking.

/// One device and the instrumentation target to run on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstrumentTarget {
    pub serial: String,
    pub package: String,
    pub runner: String,
}

/// The outcome of one instrumentation run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstrumentResult {
    Ok { tests: u32 },
    Failed { failures: u32, message: String },
    Crashed(String),
}

/// Build the `package/runner` component that `am instrument` expects.
pub fn runner_component(package: &str, runner: &str) -> String {
    format!("{package}/{runner}")
}

/// Build the adb arguments for an instrumentation run.
///
/// `-w` waits for the run to finish and `-r` keeps the raw output, which the
/// result parser needs. The optional class filter limits the run to one test
/// class, matching Android Studio's "run this class" action.
pub fn instrument_args(target: &InstrumentTarget, class: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = [
        "-s",
        &target.serial,
        "shell",
        "am",
        "instrument",
        "-w",
        "-r",
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect();

    if let Some(class) = class {
        args.push("-e".to_string());
        args.push("class".to_string());
        args.push(class.to_string());
    }

    args.push(runner_component(&target.package, &target.runner));
    args
}

/// Whether `adb devices` lists `serial` in the usable `device` state.
///
/// The serial must match exactly: `emulator-555` is not `emulator-5554`.
/// Devices in `unauthorized`, `offline` or any other state are not usable.
pub fn is_connected(devices_output: &str, serial: &str) -> bool {
    for line in devices_output.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('*') || line.starts_with("List of devices") {
            continue;
        }

        let mut fields = line.split_whitespace();
        let (Some(found), Some(state)) = (fields.next(), fields.next()) else {
            continue;
        };

        if found == serial && state == "device" {
            return true;
        }
    }

    false
}

/// Parse the console output of `am instrument -w -r`.
///
/// The final summary decides the result: `OK (n test)` is a pass and
/// `Failures: n` is a failure. A crash only prints `INSTRUMENTATION_FAILED` or
/// a `shortMsg=`, so those lines are kept verbatim as the crash message.
/// Output without any recognizable summary is reported as crashed: a run with
/// no verdict must never be shown as passing.
pub fn parse_result(output: &str) -> InstrumentResult {
    let mut failures_banner: Option<String> = None;
    let mut last_line = String::new();

    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        last_line = line.to_string();

        if line.contains("INSTRUMENTATION_FAILED") || line.contains("shortMsg=") {
            return InstrumentResult::Crashed(line.to_string());
        }

        if let Some(tests) = ok_count(line) {
            return InstrumentResult::Ok { tests };
        }

        if let Some(failures) = failure_count(line) {
            return InstrumentResult::Failed {
                failures,
                message: line.to_string(),
            };
        }

        // `FAILURES!!!` can stand alone with the counts on the next line.
        if line.starts_with("FAILURES!!!") && failures_banner.is_none() {
            failures_banner = Some(line.to_string());
        }
    }

    match failures_banner {
        Some(message) => InstrumentResult::Failed {
            failures: 0,
            message,
        },
        None => InstrumentResult::Crashed(last_line),
    }
}

/// The serial of a device that adb reported as gone mid-run.
///
/// adb quotes the serial in transport errors such as
/// `error: device 'emulator-5554' not found`. The tail after the quote must
/// describe a transport problem so an unrelated quoted name is not mistaken
/// for a disconnected device.
pub fn interrupted_serial(output: &str) -> Option<String> {
    const QUOTED_DEVICE: &str = "device '";

    for line in output.lines() {
        let line = line.trim();
        let Some(start) = line.find(QUOTED_DEVICE) else {
            continue;
        };
        let rest = &line[start + QUOTED_DEVICE.len()..];
        let Some(end) = rest.find('\'') else {
            continue;
        };
        let serial = &rest[..end];
        if serial.is_empty() {
            continue;
        }

        let tail = &rest[end + 1..];
        if ["not found", "offline", "unauthorized", "disconnected"]
            .iter()
            .any(|reason| tail.contains(reason))
        {
            return Some(serial.to_string());
        }
    }

    None
}

fn ok_count(line: &str) -> Option<u32> {
    first_number(line.strip_prefix("OK (")?)
}

fn failure_count(line: &str) -> Option<u32> {
    let (_, rest) = line.split_once("Failures:")?;
    first_number(rest)
}

/// Read the first run of ASCII digits as a count.
///
/// Returns `None` for a missing or overflowing number instead of guessing.
fn first_number(text: &str) -> Option<u32> {
    let digits: String = text
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> InstrumentTarget {
        InstrumentTarget {
            serial: "emulator-5554".to_string(),
            package: "com.example.notes.test".to_string(),
            runner: "androidx.test.runner.AndroidJUnitRunner".to_string(),
        }
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    const DEVICES: &str = "List of devices attached\n\
        emulator-5554\tdevice\n\
        R58M12345\tunauthorized\n\
        192.168.1.5:5555\toffline\n";

    #[test]
    fn runner_component_joins_package_and_runner() {
        assert_eq!(
            runner_component(
                "com.example.notes.test",
                "androidx.test.runner.AndroidJUnitRunner"
            ),
            "com.example.notes.test/androidx.test.runner.AndroidJUnitRunner"
        );
        assert_eq!(runner_component("pkg", "Runner"), "pkg/Runner");
    }

    #[test]
    fn instrument_args_without_class() {
        assert_eq!(
            instrument_args(&target(), None),
            strings(&[
                "-s",
                "emulator-5554",
                "shell",
                "am",
                "instrument",
                "-w",
                "-r",
                "com.example.notes.test/androidx.test.runner.AndroidJUnitRunner",
            ])
        );
    }

    #[test]
    fn instrument_args_with_class() {
        assert_eq!(
            instrument_args(&target(), Some("com.example.notes.NotesTest")),
            strings(&[
                "-s",
                "emulator-5554",
                "shell",
                "am",
                "instrument",
                "-w",
                "-r",
                "-e",
                "class",
                "com.example.notes.NotesTest",
                "com.example.notes.test/androidx.test.runner.AndroidJUnitRunner",
            ])
        );
    }

    #[test]
    fn connected_requires_exact_serial_and_device_state() {
        assert!(is_connected(DEVICES, "emulator-5554"));
        assert!(!is_connected(DEVICES, "R58M12345"));
        assert!(!is_connected(DEVICES, "192.168.1.5:5555"));
        assert!(!is_connected(DEVICES, "emulator-555"));
        assert!(!is_connected(DEVICES, "missing"));
        assert!(!is_connected("", "emulator-5554"));
        assert!(!is_connected(
            "List of devices attached\n\n",
            "emulator-5554"
        ));
    }

    #[test]
    fn ok_summary_reports_test_count() {
        let output = "INSTRUMENTATION_STATUS: class=com.example.notes.NotesTest\n\
            Time: 0.05\n\
            OK (1 test)\n\
            INSTRUMENTATION_CODE: -1\n";
        assert_eq!(parse_result(output), InstrumentResult::Ok { tests: 1 });
        assert_eq!(
            parse_result("OK (0 tests)\n"),
            InstrumentResult::Ok { tests: 0 }
        );
    }

    #[test]
    fn failure_summary_reports_failure_count() {
        assert_eq!(
            parse_result("FAILURES!!! Tests run: 2, Failures: 1\n"),
            InstrumentResult::Failed {
                failures: 1,
                message: "FAILURES!!! Tests run: 2, Failures: 1".to_string(),
            }
        );
        assert_eq!(
            parse_result("FAILURES!!!\nTests run: 3, Failures: 2\n"),
            InstrumentResult::Failed {
                failures: 2,
                message: "Tests run: 3, Failures: 2".to_string(),
            }
        );
    }

    #[test]
    fn instrumentation_failed_is_a_crash() {
        let line = "INSTRUMENTATION_FAILED: com.example.notes.test/androidx.test.runner.AndroidJUnitRunner";
        assert_eq!(
            parse_result(&format!("{line}\n")),
            InstrumentResult::Crashed(line.to_string())
        );
    }

    #[test]
    fn short_msg_is_a_crash() {
        let output = "INSTRUMENTATION_RESULT: shortMsg=Process crashed.\n\
            INSTRUMENTATION_CODE: 0\n";
        assert_eq!(
            parse_result(output),
            InstrumentResult::Crashed(
                "INSTRUMENTATION_RESULT: shortMsg=Process crashed.".to_string()
            )
        );
    }

    #[test]
    fn empty_output_is_a_crash_not_a_pass() {
        assert_eq!(parse_result(""), InstrumentResult::Crashed(String::new()));
    }

    #[test]
    fn interrupted_serial_reads_quoted_serial() {
        assert_eq!(
            interrupted_serial("error: device 'emulator-5554' not found\n"),
            Some("emulator-5554".to_string())
        );
        assert_eq!(
            interrupted_serial("adb: device '192.168.1.5:5555' offline\n"),
            Some("192.168.1.5:5555".to_string())
        );
        assert_eq!(
            interrupted_serial("error: no devices/emulators found\n"),
            None
        );
        assert_eq!(interrupted_serial("List of devices attached\n"), None);
        assert_eq!(interrupted_serial(""), None);
    }
}
