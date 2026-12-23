//! Foreground service fixture check (RS-598).
//!
//! Starting an eligible fixture service is only half the check: the service
//! must also post the notification the user sees, and the system must report
//! it as foreground. This module builds the adb commands, gates the start on
//! the API 34 foreground service type requirement, and reads the notification
//! and service state out of the device dumps. Everything is std only and free
//! of crate references, so the file can be compiled and tested on its own as a
//! crate root.

/// adb command that starts `service` in `package` as a foreground service.
pub fn start_command(serial: &str, package: &str, service: &str) -> String {
    format!("adb -s {serial} shell am start-foreground-service -n {package}/{service}")
}

/// adb command that stops the foreground service again, so a fixture run
/// leaves no running service behind.
pub fn stop_command(serial: &str, package: &str, service: &str) -> String {
    format!("adb -s {serial} shell am stop-service -n {package}/{service}")
}

/// Whether the fixture service may be started on the target.
///
/// From API 34 the platform rejects a foreground service that declares no
/// type, so that failure is reported here instead of as an opaque device
/// error after the start command.
pub fn eligible(target_sdk: u32, has_type: bool) -> Result<(), String> {
    if target_sdk >= 34 && !has_type {
        return Err("foreground service type is required on API 34+".to_string());
    }
    Ok(())
}

/// Extract the (title, text) pair from a dumpsys notification block.
///
/// Only lines carrying the two extras are read: a dump interleaves many
/// `NotificationRecord`s, and a block missing either field is not the
/// notification this fixture expects.
pub fn parse_notification(text: &str) -> Option<(String, String)> {
    let mut title = None;
    let mut body = None;

    for line in text.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("android.title=") {
            title = Some(extra_value(value));
        } else if let Some(value) = line.strip_prefix("android.text=") {
            body = Some(extra_value(value));
        }
    }

    Some((title?, body?))
}

/// Normalise one dumped extra value.
///
/// dumpsys renders CharSequence extras in a debug wrapper such as
/// `CharSequence (Fixture title)`; unwrap it so callers compare real text.
fn extra_value(value: &str) -> String {
    let value = value.trim();
    match value.strip_prefix("CharSequence (") {
        Some(inner) => inner.strip_suffix(')').unwrap_or(inner).trim().to_string(),
        None => value.to_string(),
    }
}

/// adb command that dumps notifications without redaction.
pub fn notification_command(serial: &str) -> String {
    format!("adb -s {serial} shell dumpsys notification --noredact")
}

/// adb command that dumps services for `package`.
pub fn services_command(serial: &str, package: &str) -> String {
    format!("adb -s {serial} shell dumpsys activity services {package}")
}

/// Commands to start the fixture and collect its notification and service state.
///
/// The eligibility gate runs first so an API 34 service without a type fails
/// before anything is started.
pub fn start_plan(
    serial: &str,
    package: &str,
    service: &str,
    target_sdk: u32,
    has_type: bool,
) -> Result<Vec<String>, String> {
    eligible(target_sdk, has_type)?;
    Ok(vec![
        start_command(serial, package, service),
        notification_command(serial),
        services_command(serial, package),
    ])
}

/// Verify the posted notification text and the foreground service state.
pub fn verify(
    expected_title: &str,
    expected_text: &str,
    notification_dump: &str,
    service_dump: &str,
) -> Result<(), String> {
    let Some((title, text)) = parse_notification(notification_dump) else {
        return Err("No fixture notification in the dump.".to_string());
    };
    if title != expected_title || text != expected_text {
        return Err(format!(
            "Notification '{title}' / '{text}' != expected '{expected_title}' / '{expected_text}'."
        ));
    }
    if !is_foreground(service_dump) {
        return Err("Service is not reported as foreground.".to_string());
    }
    Ok(())
}

/// One-line identity of the fixture service under test.
pub fn summary(package: &str, service: &str) -> String {
    format!("{package}/{service}")
}

/// Whether `dumpsys activity services` reports the service as foreground.
///
/// State flags are space padded, so whole tokens are compared rather than
/// searching for a substring that could match a longer flag.
pub fn is_foreground(text: &str) -> bool {
    text.lines().any(|line| {
        line.split_whitespace()
            .any(|token| token == "isForeground=true")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTIFICATION_DUMP: &str = "\
NotificationRecord(0x0f1c pkg=com.example.fixture user=0)
  extras={
    android.title=CharSequence (Fixture running)
    android.text=CharSequence (Foreground service active)
  }
";

    #[test]
    fn start_command_targets_serial_package_and_service() {
        assert_eq!(
            start_command("emulator-5554", "com.example.fixture", ".FixtureService"),
            "adb -s emulator-5554 shell am start-foreground-service -n com.example.fixture/.FixtureService"
        );
    }

    #[test]
    fn stop_command_targets_serial_package_and_service() {
        assert_eq!(
            stop_command("emulator-5554", "com.example.fixture", ".FixtureService"),
            "adb -s emulator-5554 shell am stop-service -n com.example.fixture/.FixtureService"
        );
    }

    #[test]
    fn eligible_old_sdk_without_type_is_ok() {
        assert_eq!(eligible(33, false), Ok(()));
    }

    #[test]
    fn eligible_34_without_type_is_err() {
        assert_eq!(
            eligible(34, false),
            Err("foreground service type is required on API 34+".to_string())
        );
    }

    #[test]
    fn eligible_34_with_type_is_ok() {
        assert_eq!(eligible(34, true), Ok(()));
    }

    #[test]
    fn parse_notification_reads_title_and_text() {
        assert_eq!(
            parse_notification(NOTIFICATION_DUMP),
            Some((
                "Fixture running".to_string(),
                "Foreground service active".to_string()
            ))
        );
    }

    #[test]
    fn parse_notification_without_extras_is_none() {
        assert_eq!(parse_notification("NotificationRecord(0x0f1c)\n"), None);
    }

    #[test]
    fn summary_joins_package_and_service() {
        assert_eq!(
            summary("com.example.fixture", ".FixtureService"),
            "com.example.fixture/.FixtureService"
        );
    }

    #[test]
    fn is_foreground_reads_service_dump() {
        let text = "  ServiceRecord{1a2b u0 com.example.fixture/.FixtureService}\n    isForeground=true foregroundId=42\n";
        assert!(is_foreground(text));
    }

    #[test]
    fn is_foreground_false_when_service_is_background() {
        let text = "  ServiceRecord{1a2b u0 com.example.fixture/.FixtureService}\n    isForeground=false\n";
        assert!(!is_foreground(text));
    }

    #[test]
    fn empty_dumps_yield_nothing() {
        assert_eq!(parse_notification(""), None);
        assert!(!is_foreground(""));
    }

    const SERVICE_DUMP: &str = "\
  ServiceRecord{1a2b u0 com.example.fixture/.FixtureService}
    isForeground=true foregroundId=42
";

    #[test]
    fn start_plan_is_gated_and_ordered() {
        let plan = start_plan(
            "emulator-5554",
            "com.example.fixture",
            ".FixtureService",
            33,
            false,
        )
        .unwrap();
        assert_eq!(plan.len(), 3);
        assert!(plan[0].contains("start-foreground-service"));
        assert!(plan[1].contains("dumpsys notification"));
        assert!(plan[2].contains("dumpsys activity services"));
        // API 34 without a type is refused before anything starts.
        assert!(start_plan(
            "emulator-5554",
            "com.example.fixture",
            ".FixtureService",
            34,
            false
        )
        .is_err());
    }

    #[test]
    fn verify_accepts_notification_and_foreground() {
        assert_eq!(
            verify(
                "Fixture running",
                "Foreground service active",
                NOTIFICATION_DUMP,
                SERVICE_DUMP
            ),
            Ok(())
        );
    }

    #[test]
    fn verify_names_each_failure() {
        assert!(verify(
            "Fixture running",
            "Foreground service active",
            "",
            SERVICE_DUMP
        )
        .unwrap_err()
        .contains("No fixture notification"));
        assert!(verify(
            "Other title",
            "Foreground service active",
            NOTIFICATION_DUMP,
            SERVICE_DUMP
        )
        .unwrap_err()
        .contains("Other title"));
        assert!(verify(
            "Fixture running",
            "Foreground service active",
            NOTIFICATION_DUMP,
            "  ServiceRecord{} isForeground=false\n"
        )
        .unwrap_err()
        .contains("not reported as foreground"));
    }
}
