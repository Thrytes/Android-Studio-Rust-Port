//! Deploy an APK without launching it.
//!
//! The deploy-only flow is force-stop, install, done: the artifact lands on the
//! device but the app stays stopped. That is what automation wants when the next
//! step is a test run or a manual inspection rather than a UI session. Command
//! builders and output parsers live here so the order is explicit and testable
//! without a device.

/// Stop the app before its APK is replaced.
///
/// `am force-stop` also clears the process state, so "left stopped" stays true
/// after the install instead of the old process surviving with a stale APK.
pub fn stop_command(serial: &str, package: &str) -> String {
    format!("adb -s {serial} shell am force-stop {package}")
}

/// Install (replace) the APK, keeping its data.
pub fn install_command(serial: &str, apk: &str) -> String {
    format!("adb -s {serial} install -r {apk}")
}

/// The deploy-only plan: force-stop first, then install.
///
/// There is deliberately no launch command at the end - that is the whole
/// point of this flow. `has_launch_step` lets callers assert that.
pub fn plan(serial: &str, apk: &str, package: &str) -> Vec<String> {
    vec![stop_command(serial, package), install_command(serial, apk)]
}

/// Parse the output of `adb install`.
///
/// Failure lines are `Failure [INSTALL_FAILED_...]`; the code inside the
/// brackets is the actionable part, so it becomes the error reason. On success
/// adb may echo the APK path above `Success`, and callers prefer that path for
/// logging when it is present.
pub fn parse_install_result(output: &str) -> Result<String, String> {
    for line in output.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Failure") {
            let reason = rest
                .trim()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .trim();
            return Err(if reason.is_empty() {
                "adb install failed".to_string()
            } else {
                reason.to_string()
            });
        }
    }

    if output.lines().any(|line| line.trim() == "Success") {
        if let Some(apk) = output
            .lines()
            .map(str::trim)
            .find(|line| line.ends_with(".apk"))
        {
            return Ok(apk.to_string());
        }
        return Ok("Success".to_string());
    }

    let trimmed = output.trim();
    Err(if trimmed.is_empty() {
        "empty adb install output".to_string()
    } else {
        trimmed.to_string()
    })
}

/// Whether `pm list packages` reports the package as installed.
///
/// The comparison is exact on purpose: a prefix match would treat
/// `package:com.example.app.debug` as proof that `com.example.app` is present.
pub fn verify_installed(pm_output: &str, package: &str) -> bool {
    let expected = format!("package:{package}");
    pm_output.lines().any(|line| line.trim() == expected)
}

/// One-line result for logs and notifications.
pub fn summary(plan: &[String]) -> String {
    format!("deploy-only: {} step(s), app left stopped", plan.len())
}

/// Whether any step would launch the app.
///
/// `am start` is the explicit launcher; `monkey` is the other common way
/// tooling starts an app, so both count as a launch.
pub fn has_launch_step(plan: &[String]) -> bool {
    plan.iter()
        .any(|step| step.contains("am start") || step.contains("monkey"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_command_targets_serial_and_package() {
        assert_eq!(
            stop_command("emulator-5554", "com.example.app"),
            "adb -s emulator-5554 shell am force-stop com.example.app"
        );
    }

    #[test]
    fn install_command_replaces_apk() {
        assert_eq!(
            install_command("emulator-5554", "app/build/outputs/apk/debug/app-debug.apk"),
            "adb -s emulator-5554 install -r app/build/outputs/apk/debug/app-debug.apk"
        );
    }

    #[test]
    fn plan_stops_then_installs_and_never_launches() {
        let steps = plan(
            "emulator-5554",
            "app-debug.apk",
            "com.example.app",
        );
        assert_eq!(
            steps,
            vec![
                "adb -s emulator-5554 shell am force-stop com.example.app".to_string(),
                "adb -s emulator-5554 install -r app-debug.apk".to_string(),
            ]
        );
        assert!(!has_launch_step(&steps));
    }

    #[test]
    fn parses_success_without_apk_path() {
        assert_eq!(
            parse_install_result("Performing Streamed Install\nSuccess\n"),
            Ok("Success".to_string())
        );
    }

    #[test]
    fn parses_success_with_apk_path_line() {
        let output = "Performing Streamed Install\napp-debug.apk\nSuccess\n";
        assert_eq!(
            parse_install_result(output),
            Ok("app-debug.apk".to_string())
        );
    }

    #[test]
    fn parses_failure_reason() {
        let output =
            "Performing Streamed Install\nFailure [INSTALL_FAILED_INSUFFICIENT_STORAGE]\n";
        let err = parse_install_result(output).unwrap_err();
        assert!(err.contains("INSTALL_FAILED_INSUFFICIENT_STORAGE"), "got: {err}");
    }

    #[test]
    fn verify_installed_matches_exact_package_line() {
        let pm = "package:com.example.app\npackage:com.other\n";
        assert!(verify_installed(pm, "com.example.app"));
    }

    #[test]
    fn verify_installed_rejects_prefix_and_missing_package() {
        let pm = "package:com.example.app.debug\npackage:com.other\n";
        assert!(!verify_installed(pm, "com.example.app"));
        assert!(!verify_installed(pm, "com.absent"));
    }

    #[test]
    fn summary_reports_step_count_and_stopped_app() {
        let steps = plan("emulator-5554", "app-debug.apk", "com.example.app");
        assert_eq!(summary(&steps), "deploy-only: 2 step(s), app left stopped");
    }

    #[test]
    fn has_launch_step_detects_am_start_and_monkey() {
        assert!(has_launch_step(&[
            "adb -s emulator-5554 shell am start -n com.example.app/.Main".to_string()
        ]));
        assert!(has_launch_step(&[
            "adb -s emulator-5554 shell monkey -p com.example.app 1".to_string()
        ]));
        assert!(!has_launch_step(&[
            "adb -s emulator-5554 install -r app-debug.apk".to_string()
        ]));
    }
}
