//! Generic Gradle task runner model.
//!
//! Running a Gradle task and deploying an Android build are different jobs:
//! the runner only needs a task name, its arguments, and a streamed log, while
//! deployment needs a device, an APK and install flags. This module keeps the
//! generic half separate so any Gradle task (test, lint, bundle, clean) can be
//! driven without pulling in Android deployment code.

/// The family of work a Gradle task performs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskKind {
    /// Builds or installs a variant (`assemble*`, `install*`, `connected*`).
    Assemble,
    /// Runs tests (`test*`).
    Test,
    /// Runs Android lint (`lint*`).
    Lint,
    /// Packages an app bundle (`bundle*`).
    Bundle,
    /// Removes build outputs (`clean`).
    Clean,
    /// Anything the runner does not recognise.
    Custom,
}

/// Maximum number of output lines kept for one task run.
pub(crate) const MAX_LINES: usize = 5000;

/// Classify a task name into its kind.
///
/// Project-prefixed names (`:app:assembleDebug`) are classified by their last
/// segment so a task means the same thing in every module. `connected*` is
/// checked with the assemble family before `test*` because
/// `connectedAndroidTest` is a device deploy even though it runs tests.
pub fn classify(task: &str) -> TaskKind {
    let name = task.rsplit(':').next().unwrap_or(task);

    if name.starts_with("assemble") || name.starts_with("install") || name.starts_with("connected")
    {
        TaskKind::Assemble
    } else if name.starts_with("test") {
        TaskKind::Test
    } else if name.starts_with("lint") {
        TaskKind::Lint
    } else if name.starts_with("bundle") {
        TaskKind::Bundle
    } else if name == "clean" {
        TaskKind::Clean
    } else {
        TaskKind::Custom
    }
}

/// Whether a task of this kind may deploy to a device.
///
/// Only Assemble covers `install*` and `connected*` tasks, which push an APK
/// to a device. Test, Lint, Bundle and Clean produce local artifacts or
/// reports, so they must never trigger a deploy. The answer is "may", not
/// "always": a plain `assembleDebug` builds without installing.
pub fn deploys(kind: TaskKind) -> bool {
    kind == TaskKind::Assemble
}

/// Command-line arguments for one Gradle invocation.
///
/// `--console=plain` comes first so the output is line-oriented and can be
/// streamed, then caller flags, then the task itself (Gradle requires options
/// before task names).
pub fn command_args(task: &str, extra: &[String]) -> Vec<String> {
    let mut args = Vec::with_capacity(extra.len() + 2);
    args.push("--console=plain".to_string());
    args.extend(extra.iter().cloned());
    args.push(task.to_string());
    args
}

/// Live state of one task run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    /// Streamed output lines, bounded to [`MAX_LINES`].
    pub lines: Vec<String>,
    /// Process exit code, `None` while the task is still running.
    pub exit_code: Option<i32>,
    /// True when the user stopped the run.
    pub cancelled: bool,
}

/// One-word state of a run: `"cancelled"`, `"failed"`, `"succeeded"` or
/// `"running"`.
///
/// Cancellation wins over the exit code because a stopped process may still
/// report a code. A non-zero code is a failure, zero is success, and no code
/// yet means the task is still running.
pub fn exit_state(output: &Output) -> &'static str {
    if output.cancelled {
        "cancelled"
    } else {
        match output.exit_code {
            Some(0) => "succeeded",
            Some(_) => "failed",
            None => "running",
        }
    }
}

/// Append one output line, keeping at most [`MAX_LINES`] lines.
///
/// A long build prints unbounded output; the oldest lines are dropped first
/// because the failure that matters is usually at the end of the log.
pub fn stream_line(output: &mut Output, line: &str) {
    if output.lines.len() >= MAX_LINES {
        let excess = output.lines.len() - MAX_LINES + 1;
        output.lines.drain(..excess);
    }
    output.lines.push(line.to_string());
}

/// One-line result shown in the task list, e.g.
/// `:app:testDebugUnitTest: succeeded (exit 0), 120 line(s)`.
///
/// A run without an exit code prints `none` so the summary is still complete
/// while the task is running.
pub fn summary(task: &str, output: &Output) -> String {
    let exit = match output.exit_code {
        Some(code) => code.to_string(),
        None => "none".to_string(),
    };
    format!(
        "{task}: {} (exit {exit}), {} line(s)",
        exit_state(output),
        output.lines.len()
    )
}

/// Check that a task name can be passed to Gradle.
///
/// An empty name runs nothing, and whitespace would be split into several
/// arguments by the shell, so both are rejected.
pub fn validate_task(task: &str) -> Result<(), String> {
    if task.is_empty() {
        return Err("task name is empty".to_string());
    }
    if task.chars().any(char::is_whitespace) {
        return Err(format!("task name contains whitespace: {task:?}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output_with(exit_code: Option<i32>, lines: usize) -> Output {
        Output {
            lines: vec!["line".to_string(); lines],
            exit_code,
            cancelled: false,
        }
    }

    #[test]
    fn classify_each_kind() {
        assert_eq!(classify("assembleDebug"), TaskKind::Assemble);
        assert_eq!(classify("installDebug"), TaskKind::Assemble);
        // Device tests are deploys, not plain test tasks.
        assert_eq!(classify("connectedAndroidTest"), TaskKind::Assemble);
        assert_eq!(classify("testDebugUnitTest"), TaskKind::Test);
        assert_eq!(classify("lintDebug"), TaskKind::Lint);
        assert_eq!(classify("bundleRelease"), TaskKind::Bundle);
        assert_eq!(classify("clean"), TaskKind::Clean);
        assert_eq!(classify("signingReport"), TaskKind::Custom);
    }

    #[test]
    fn classify_ignores_project_prefix() {
        assert_eq!(classify(":app:assembleDebug"), TaskKind::Assemble);
        assert_eq!(classify(":app:testDebugUnitTest"), TaskKind::Test);
        assert_eq!(classify(":app:clean"), TaskKind::Clean);
    }

    #[test]
    fn deploys_only_assemble() {
        let kinds = [
            TaskKind::Assemble,
            TaskKind::Test,
            TaskKind::Lint,
            TaskKind::Bundle,
            TaskKind::Clean,
            TaskKind::Custom,
        ];

        for kind in kinds {
            assert_eq!(deploys(kind), kind == TaskKind::Assemble, "{kind:?}");
        }
    }

    #[test]
    fn command_args_puts_flags_before_task() {
        let extra = vec!["--offline".to_string(), "-q".to_string()];

        assert_eq!(
            command_args("assembleDebug", &extra),
            vec!["--console=plain", "--offline", "-q", "assembleDebug"]
        );
    }

    #[test]
    fn command_args_without_extra_flags() {
        assert_eq!(command_args("clean", &[]), vec!["--console=plain", "clean"]);
    }

    #[test]
    fn exit_state_each_case() {
        let running = output_with(None, 0);
        let succeeded = output_with(Some(0), 0);
        let failed = output_with(Some(1), 0);
        let cancelled = Output {
            lines: Vec::new(),
            exit_code: Some(0),
            cancelled: true,
        };

        assert_eq!(exit_state(&running), "running");
        assert_eq!(exit_state(&succeeded), "succeeded");
        assert_eq!(exit_state(&failed), "failed");
        // Cancellation wins even when the process reported a code.
        assert_eq!(exit_state(&cancelled), "cancelled");
    }

    #[test]
    fn stream_line_is_bounded_to_5000() {
        let mut output = Output::default();

        for index in 0..(MAX_LINES + 10) {
            stream_line(&mut output, &format!("line {index}"));
        }

        assert_eq!(output.lines.len(), MAX_LINES);
        // Oldest lines were dropped, newest kept.
        assert_eq!(output.lines[0], "line 10");
        assert_eq!(
            output.lines[MAX_LINES - 1],
            format!("line {}", MAX_LINES + 9)
        );
    }

    #[test]
    fn simulated_output_streams_and_summarises() {
        let mut output = Output::default();
        for line in [
            "> Task :app:testDebugUnitTest",
            "Compiling test sources",
            "> Task :app:testDebugUnitTest FAILED",
        ] {
            stream_line(&mut output, line);
        }
        output.exit_code = Some(1);

        assert_eq!(output.lines.len(), 3);
        assert_eq!(exit_state(&output), "failed");
        assert_eq!(
            summary(":app:testDebugUnitTest", &output),
            ":app:testDebugUnitTest: failed (exit 1), 3 line(s)"
        );
    }

    #[test]
    fn summary_matches_expected_format() {
        let output = output_with(Some(0), 120);

        assert_eq!(
            summary(":app:testDebugUnitTest", &output),
            ":app:testDebugUnitTest: succeeded (exit 0), 120 line(s)"
        );
    }

    #[test]
    fn summary_without_exit_code() {
        let output = Output::default();

        assert_eq!(
            summary("assembleDebug", &output),
            "assembleDebug: running (exit none), 0 line(s)"
        );
    }

    #[test]
    fn validate_accepts_plain_task() {
        assert_eq!(validate_task("assembleDebug"), Ok(()));
    }

    #[test]
    fn validate_rejects_empty_and_whitespace() {
        assert!(validate_task("").is_err());
        assert!(validate_task("assemble Debug").is_err());
        assert!(validate_task(" ").is_err());
    }

    #[test]
    fn empty_output_is_running_with_no_lines() {
        let output = Output::default();

        assert!(output.lines.is_empty());
        assert_eq!(output.exit_code, None);
        assert!(!output.cancelled);
        assert_eq!(exit_state(&output), "running");
        assert_eq!(
            summary("clean", &output),
            "clean: running (exit none), 0 line(s)"
        );
    }
}
