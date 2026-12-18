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

/// Captured outputs of one deploy-only run, in plan order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outputs {
    /// Output of `am force-stop`.
    pub stop: String,
    /// Output of `adb install -r`.
    pub install: String,
    /// Output of `pm list packages`.
    pub packages: String,
    /// Output of `pidof <package>`; empty means the app is not running.
    pub pid: String,
}

/// A successfully installed artifact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deployed {
    /// Package that was installed.
    pub package: String,
    /// APK path adb reported, or `Success`.
    pub artifact: String,
}

/// Whether `pidof` output proves the app has no running process.
pub fn is_stopped(pid_output: &str) -> bool {
    pid_output.trim().is_empty()
}

/// Interpret the outputs of [`plan`] after its commands ran.
///
/// The install must succeed, `pm list packages` must name the exact package,
/// and `pidof` must be empty so the app really was left stopped. Returns the
/// package and the artifact adb reported.
pub fn finish(package: &str, outputs: &Outputs) -> Result<Deployed, String> {
    if let Some(problem) = stop_problem(&outputs.stop) {
        return Err(problem);
    }
    let artifact = parse_install_result(&outputs.install)?;
    if !verify_installed(&outputs.packages, package) {
        return Err(format!("{package} is not installed after the deploy"));
    }
    if !is_stopped(&outputs.pid) {
        return Err(format!("{package} is still running after the deploy"));
    }
    Ok(Deployed {
        package: package.to_string(),
        artifact,
    })
}

/// Error text from a force-stop output that reports a failure.
fn stop_problem(output: &str) -> Option<String> {
    let text = output.trim();
    if text.is_empty() {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if lower.contains("error") || lower.contains("exception") || lower.contains("failure") {
        Some(format!("could not stop the app: {text}"))
    } else {
        None
    }
}

/// Run the deploy-only sequence through `run` and interpret the result.
///
/// `run` is the caller's device transport - adb in the app, a closure in tests
/// - so the module owns the sequence without spawning a process: force-stop,
/// install, list packages, check the process. A failed command aborts
/// immediately, and [`finish`] proves the install succeeded while the app was
/// left stopped.
pub fn deploy<F>(serial: &str, apk: &str, package: &str, mut run: F) -> Result<Deployed, String>
where
    F: FnMut(&str) -> Result<String, String>,
{
    let stop = run(&stop_command(serial, package))?;
    let install = run(&install_command(serial, apk))?;
    let packages = run(&format!("adb -s {serial} shell pm list packages"))?;
    let pid = run(&format!("adb -s {serial} shell pidof {package}"))?;
    finish(
        package,
        &Outputs {
            stop,
            install,
            packages,
            pid,
        },
    )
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

    fn outputs() -> Outputs {
        Outputs {
            stop: String::new(),
            install: "Performing Streamed Install\nSuccess\n".to_string(),
            packages: "package:com.example.app\npackage:com.other\n".to_string(),
            pid: String::new(),
        }
    }

    #[test]
    fn finish_accepts_an_installed_and_stopped_app() {
        assert_eq!(
            finish("com.example.app", &outputs()),
            Ok(Deployed {
                package: "com.example.app".to_string(),
                artifact: "Success".to_string(),
            })
        );
    }

    #[test]
    fn finish_reports_the_installed_artifact_path() {
        let outputs = Outputs {
            install: "app-debug.apk\nSuccess\n".to_string(),
            ..outputs()
        };
        assert_eq!(
            finish("com.example.app", &outputs).unwrap().artifact,
            "app-debug.apk"
        );
    }

    #[test]
    fn finish_rejects_a_failed_install() {
        let outputs = Outputs {
            install: "Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]\n".to_string(),
            ..outputs()
        };
        let error = finish("com.example.app", &outputs).unwrap_err();
        assert!(
            error.contains("INSTALL_FAILED_INSUFFICIENT_STORAGE"),
            "{error}"
        );
    }

    #[test]
    fn finish_rejects_a_missing_or_prefix_package() {
        let missing = Outputs {
            packages: "package:com.example.app.debug\n".to_string(),
            ..outputs()
        };
        let error = finish("com.example.app", &missing).unwrap_err();
        assert!(error.contains("not installed"), "{error}");
    }

    #[test]
    fn finish_rejects_an_app_that_is_still_running() {
        let running = Outputs {
            pid: "1234\n".to_string(),
            ..outputs()
        };
        let error = finish("com.example.app", &running).unwrap_err();
        assert!(error.contains("still running"), "{error}");
        assert!(!is_stopped(&running.pid));
        assert!(is_stopped("  \n"));
    }

    #[test]
    fn finish_reports_a_failed_stop() {
        let failed = Outputs {
            stop: "error: device offline\n".to_string(),
            ..outputs()
        };
        let error = finish("com.example.app", &failed).unwrap_err();
        assert!(error.contains("could not stop"), "{error}");
    }

    #[test]
    fn deploy_runs_the_install_only_sequence_and_leaves_the_app_stopped() {
        let mut commands = Vec::new();
        let deployed = deploy(
            "emulator-5554",
            "app-debug.apk",
            "com.example.app",
            |command| {
                commands.push(command.to_string());
                Ok(if command.contains("install -r") {
                    "Success\n".to_string()
                } else if command.contains("pm list packages") {
                    "package:com.example.app\n".to_string()
                } else {
                    String::new()
                })
            },
        )
        .unwrap();

        assert_eq!(deployed.package, "com.example.app");
        assert_eq!(deployed.artifact, "Success");
        assert_eq!(commands.len(), 4);
        assert!(commands[0].contains("force-stop com.example.app"));
        assert!(commands[1].contains("install -r app-debug.apk"));
        assert!(commands[2].contains("pm list packages"));
        assert!(commands[3].contains("pidof com.example.app"));
        assert!(!has_launch_step(&commands));
    }

    #[test]
    fn deploy_stops_at_a_failed_command() {
        let mut commands = Vec::new();
        let error = deploy(
            "emulator-5554",
            "app-debug.apk",
            "com.example.app",
            |command| {
                commands.push(command.to_string());
                if command.contains("install -r") {
                    Err("error: device offline".to_string())
                } else {
                    Ok(String::new())
                }
            },
        )
        .unwrap_err();
        assert!(error.contains("offline"), "{error}");
        assert_eq!(commands.len(), 2, "nothing runs after the failed install");
    }

    #[test]
    fn deploy_rejects_an_app_that_is_still_running() {
        let error = deploy(
            "emulator-5554",
            "app-debug.apk",
            "com.example.app",
            |command| {
                if command.contains("pidof") {
                    Ok("4321\n".to_string())
                } else if command.contains("pm list packages") {
                    Ok("package:com.example.app\n".to_string())
                } else if command.contains("install -r") {
                    Ok("Success\n".to_string())
                } else {
                    Ok(String::new())
                }
            },
        )
        .unwrap_err();
        assert!(error.contains("still running"), "{error}");
    }
}
