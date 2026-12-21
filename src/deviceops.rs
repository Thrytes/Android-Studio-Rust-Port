//! Device operation service model shared by the emulator, adb, device
//! management and inspection controls.
//!
//! An operation is the unit of work the device tools pass around: which serial,
//! which [`Op`], the argument, and the state it reached. The queue keeps that
//! bookkeeping in one place so the UI can show progress without owning adb
//! itself. Everything is std only and free of crate references, so this file
//! compiles and tests on its own as a crate root.

/// One kind of work that can be sent to a connected device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Install,
    Uninstall,
    Pull,
    Push,
    Shell,
    Screenshot,
    Reboot,
    Wipe,
}

/// Lifecycle of an [`Operation`] from enqueue to outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpState {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

/// A single device operation and the state it reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    pub serial: String,
    pub op: Op,
    pub argument: String,
    pub state: OpState,
    pub detail: String,
}

/// Whether `op` can destroy data or leave the device unusable.
///
/// Wipe erases the emulator's user data, Uninstall removes an app together
/// with its data, and Reboot interrupts whatever is running on the device.
/// These are the only operations that require the caller to repeat the intent
/// back with a `confirm:` argument, so a stray click cannot lose work.
pub fn destructive(op: Op) -> bool {
    matches!(op, Op::Wipe | Op::Uninstall | Op::Reboot)
}

/// Check that `selected` is one of the `available` device serials.
///
/// The serial is returned on success so callers can keep using the value they
/// validated instead of re-reading the selection, which may have changed.
pub fn validate_target(selected: &str, available: &[String]) -> Result<String, String> {
    if available.iter().any(|serial| serial == selected) {
        Ok(selected.to_string())
    } else {
        Err(format!("device {selected} is not connected"))
    }
}

/// Build the adb command line(s) for `op` on `serial`.
///
/// Destructive operations require `argument` to start with `confirm:`. The
/// prefix is authorization metadata, not an adb argument, so it is stripped
/// before the command is built. This makes an accidental wipe impossible to
/// trigger with the same string as a harmless shell command.
pub fn plan(serial: &str, op: Op, argument: &str) -> Result<Vec<String>, String> {
    let argument = argument.trim();
    let argument = if destructive(op) {
        argument
            .strip_prefix("confirm:")
            .map(str::trim)
            .ok_or_else(|| {
                format!(
                    "{op:?} on {serial} needs explicit authorization: prefix the argument with confirm:"
                )
            })?
    } else {
        argument
    };

    let line = match op {
        Op::Install => adb_line(serial, "install -r", argument),
        Op::Uninstall => adb_line(serial, "uninstall", argument),
        Op::Pull => adb_line(serial, "pull", argument),
        Op::Push => adb_line(serial, "push", argument),
        Op::Shell => adb_line(serial, "shell", argument),
        Op::Screenshot => {
            let capture = adb_line(serial, "exec-out screencap -p", "");
            if argument.is_empty() {
                capture
            } else {
                // screencap emits PNG bytes; the redirect keeps them out of
                // the terminal and writes the file the inspector will open.
                format!("{capture} > {argument}")
            }
        }
        Op::Reboot => adb_line(serial, "reboot", argument),
        Op::Wipe => format!("adb -s {serial} emu avd data wipe"),
    };

    Ok(vec![line])
}

/// `adb -s <serial> <verb> [argument]`, without a trailing space.
fn adb_line(serial: &str, verb: &str, argument: &str) -> String {
    if argument.is_empty() {
        format!("adb -s {serial} {verb}")
    } else {
        format!("adb -s {serial} {verb} {argument}")
    }
}

/// Operations waiting for, or currently using, a device.
pub struct Queue {
    operations: Vec<Operation>,
}

impl Queue {
    pub fn new() -> Queue {
        Queue {
            operations: Vec::new(),
        }
    }

    /// Append `operation` and return its index for [`Queue::finish`].
    pub fn enqueue(&mut self, operation: Operation) -> usize {
        self.operations.push(operation);
        self.operations.len() - 1
    }

    /// Take the oldest queued operation and mark it running.
    ///
    /// Marking it running before returning means a second call cannot hand the
    /// same work to another worker.
    // Inherent queue method: taking work mutates queue state, not iteration.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<Operation> {
        let operation = self
            .operations
            .iter_mut()
            .find(|operation| operation.state == OpState::Queued)?;
        operation.state = OpState::Running;
        Some(operation.clone())
    }

    /// Record the outcome of the operation at `index`.
    ///
    /// A missing index is ignored: a worker may report after the queue was
    /// cleared or the row was removed, and that late result must not crash the
    /// UI.
    pub fn finish(&mut self, index: usize, state: OpState, detail: &str) {
        if let Some(operation) = self.operations.get_mut(index) {
            operation.state = state;
            operation.detail = detail.to_string();
        }
    }

    /// Number of operations that have not reached a terminal state.
    ///
    /// Running work still counts: the busy indicator stays on until every
    /// started operation reports back.
    pub fn pending(&self) -> usize {
        self.operations
            .iter()
            .filter(|operation| matches!(operation.state, OpState::Queued | OpState::Running))
            .count()
    }

    pub fn all(&self) -> &[Operation] {
        &self.operations
    }
}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

/// One-line queue overview, e.g.
/// `3 operation(s): 1 running, 1 queued, 1 failed`.
///
/// Zero-count states are omitted so the line stays short. Active work is
/// listed first, matching the order the device manager displays it.
pub fn summary(queue: &Queue) -> String {
    let count = |state: OpState| {
        queue
            .operations
            .iter()
            .filter(|operation| operation.state == state)
            .count()
    };

    let parts: Vec<String> = [
        (OpState::Running, "running"),
        (OpState::Queued, "queued"),
        (OpState::Succeeded, "succeeded"),
        (OpState::Failed, "failed"),
        (OpState::Cancelled, "cancelled"),
    ]
    .into_iter()
    .filter_map(|(state, label)| {
        let count = count(state);
        (count > 0).then(|| format!("{count} {label}"))
    })
    .collect();

    if parts.is_empty() {
        format!("{} operation(s)", queue.operations.len())
    } else {
        format!(
            "{} operation(s): {}",
            queue.operations.len(),
            parts.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn operation(serial: &str, op: Op, argument: &str) -> Operation {
        Operation {
            serial: serial.to_string(),
            op,
            argument: argument.to_string(),
            state: OpState::Queued,
            detail: String::new(),
        }
    }

    #[test]
    fn destructive_set_is_wipe_uninstall_and_reboot() {
        for op in [Op::Wipe, Op::Uninstall, Op::Reboot] {
            assert!(destructive(op), "{op:?} should be destructive");
        }
        for op in [Op::Install, Op::Pull, Op::Push, Op::Shell, Op::Screenshot] {
            assert!(!destructive(op), "{op:?} should not be destructive");
        }
    }

    #[test]
    fn validate_target_returns_a_connected_serial() {
        let available = vec!["emulator-5554".to_string(), "R58M12345".to_string()];

        assert_eq!(
            validate_target("R58M12345", &available),
            Ok("R58M12345".to_string())
        );
    }

    #[test]
    fn validate_target_reports_a_missing_device() {
        let available = vec!["emulator-5554".to_string()];

        assert_eq!(
            validate_target("R58M999", &available),
            Err("device R58M999 is not connected".to_string())
        );
    }

    #[test]
    fn plan_install_builds_an_adb_install_line() {
        let lines = plan("emulator-5554", Op::Install, "app-debug.apk").unwrap();

        assert_eq!(
            lines,
            vec!["adb -s emulator-5554 install -r app-debug.apk".to_string()]
        );
    }

    #[test]
    fn plan_wipe_without_confirm_is_an_error() {
        let error = plan("emulator-5554", Op::Wipe, "").unwrap_err();

        assert!(error.contains("confirm:"), "{error}");
        assert!(plan("emulator-5554", Op::Wipe, "yes").is_err());
    }

    #[test]
    fn plan_wipe_with_confirm_succeeds() {
        let lines = plan("emulator-5554", Op::Wipe, "confirm:").unwrap();

        assert_eq!(
            lines,
            vec!["adb -s emulator-5554 emu avd data wipe".to_string()]
        );
    }

    #[test]
    fn plan_strips_the_confirm_prefix_from_the_argument() {
        let lines = plan("R58M12345", Op::Uninstall, "confirm:com.example.app").unwrap();

        assert_eq!(
            lines,
            vec!["adb -s R58M12345 uninstall com.example.app".to_string()]
        );
    }

    #[test]
    fn queue_runs_operations_in_order() {
        let mut queue = Queue::new();
        assert_eq!(
            queue.enqueue(operation("emulator-5554", Op::Install, "app.apk")),
            0
        );
        assert_eq!(
            queue.enqueue(operation("emulator-5554", Op::Screenshot, "shot.png")),
            1
        );

        let first = queue.next().expect("first operation");
        assert_eq!(first.op, Op::Install);
        assert_eq!(queue.all()[0].state, OpState::Running);

        queue.finish(0, OpState::Succeeded, "installed");
        assert_eq!(queue.all()[0].state, OpState::Succeeded);
        assert_eq!(queue.all()[0].detail, "installed");

        let second = queue.next().expect("second operation");
        assert_eq!(second.op, Op::Screenshot);
        assert_eq!(second.state, OpState::Running);
        assert!(queue.next().is_none());
    }

    #[test]
    fn pending_counts_unfinished_operations() {
        let mut queue = Queue::new();
        assert_eq!(queue.pending(), 0);

        queue.enqueue(operation("emulator-5554", Op::Install, "app.apk"));
        queue.enqueue(operation("emulator-5554", Op::Shell, "getprop"));
        assert_eq!(queue.pending(), 2);

        queue.next();
        assert_eq!(queue.pending(), 2, "running work is still pending");

        queue.finish(0, OpState::Succeeded, "");
        assert_eq!(queue.pending(), 1);

        queue.finish(1, OpState::Cancelled, "");
        assert_eq!(queue.pending(), 0);
    }

    #[test]
    fn summary_counts_each_state() {
        let mut queue = Queue::new();
        for op in [Op::Install, Op::Shell, Op::Reboot] {
            queue.enqueue(operation("emulator-5554", op, ""));
        }
        queue.next();
        queue.finish(2, OpState::Failed, "reboot refused");

        assert_eq!(
            summary(&queue),
            "3 operation(s): 1 running, 1 queued, 1 failed"
        );
    }

    #[test]
    fn summary_of_an_empty_queue_is_zero() {
        assert_eq!(summary(&Queue::new()), "0 operation(s)");
    }
}
