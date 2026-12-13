//! Stop the deployed app independently of the local run process.
//!
//! The toolbar's stop currently cancels the build/run process inside the IDE,
//! which does not guarantee the app on the device stops - a run started
//! outside the IDE, or a process that outlived its launcher, keeps running.
//! This module models that deployed run and builds the force-stop command for
//! the selected serial so "stop" means the app, not just the local task.

/// One deployed run of an app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunState {
    /// Run configuration or task label, shown in the toolbar.
    pub task: String,
    /// True while the app process is considered alive on the device.
    pub running: bool,
}

/// Mark the run stopped.
///
/// Stopping is idempotent: the state is replaced, never toggled, so a second
/// click cannot accidentally report the app as running again.
pub fn stop(state: &RunState) -> RunState {
    RunState {
        task: state.task.clone(),
        running: false,
    }
}

/// Whether a stop action applies: only a running app can be stopped.
pub fn can_stop(state: &RunState) -> bool {
    state.running
}

/// Force-stop command for `package` on the exact device `serial`.
///
/// The serial is required rather than optional: with several devices attached
/// `adb shell` would pick one silently and stop the app on the wrong device.
pub fn command(serial: &str, package: &str) -> String {
    format!("adb -s {serial} shell am force-stop {package}")
}

/// One-line toolbar status.
pub fn summary(state: &RunState) -> String {
    let status = if state.running { "running" } else { "stopped" };
    format!("{}: {status}", state.task)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(task: &str) -> RunState {
        RunState {
            task: task.to_string(),
            running: true,
        }
    }

    #[test]
    fn running_state_can_be_stopped() {
        let state = running("app");
        assert!(can_stop(&state));
    }

    #[test]
    fn stopped_state_cannot_be_stopped_again() {
        let state = stop(&running("app"));
        assert!(!can_stop(&state));
        assert_eq!(state, stop(&state));
    }

    #[test]
    fn stop_keeps_the_task_label() {
        let state = stop(&running("app"));
        assert_eq!(state.task, "app");
        assert!(!state.running);
    }

    #[test]
    fn command_targets_serial_and_package() {
        assert_eq!(
            command("emulator-5554", "com.example.app"),
            "adb -s emulator-5554 shell am force-stop com.example.app"
        );
    }

    #[test]
    fn summary_reflects_the_state() {
        assert_eq!(summary(&running("app")), "app: running");
        assert_eq!(summary(&stop(&running("app"))), "app: stopped");
    }
}
