//! Runs the project's own Gradle wrapper and streams its output.
//!
//! The wrapper is a `.bat` file, which Windows cannot execute directly, so it is
//! launched through `cmd.exe /C`. `current_dir` is set to the project root, which
//! is what makes install paths containing spaces work: no path ever goes through
//! a shell string.

use std::collections::VecDeque;
use std::io::BufReader;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;

/// How many trailing lines of build output are kept for the failure message.
const TAIL_LINES: usize = 120;

#[derive(Debug)]
pub struct BuildFailure {
    pub reason: String,
    pub tail: Vec<String>,
}

impl std::fmt::Display for BuildFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.reason)
    }
}

impl BuildFailure {
    /// Tasks Gradle marked as failed, parsed from the output tail.
    pub fn failed_tasks(&self) -> Vec<String> {
        failed_tasks(&self.tail)
    }
}

/// Gradle arguments for `task`, in the order the wrapper expects.
pub fn gradle_args(task: &str, offline: bool, rerun: bool) -> Vec<String> {
    let mut args = vec!["--console=plain".to_string()];
    if offline {
        args.push("--offline".to_string());
    }
    if rerun {
        args.push("--rerun-tasks".to_string());
    }
    args.push(task.to_string());
    args
}

fn spawn_wrapper(
    project: &Path,
    gradlew: &Path,
    task: &str,
    offline: bool,
    rerun: bool,
) -> std::io::Result<std::process::Child> {
    let args = gradle_args(task, offline, rerun);

    #[cfg(windows)]
    let mut cmd = {
        // Run `gradlew.bat` relative to the child's working directory (the
        // project root). An absolute path would have to go through a cmd
        // command line, where `&` in a folder name is a separator.
        let _ = gradlew;
        let mut c = Command::new("cmd.exe");
        c.arg("/C").arg(".\\gradlew.bat").args(&args);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new(gradlew);
        c.args(&args);
        c
    };

    hide_window(&mut cmd);
    cmd.current_dir(project)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

/// Keep the child process from opening a console window on Windows.
fn hide_window(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

/// Lines from `reader`, replacing invalid UTF-8 instead of failing the stream.
fn lossy_lines<R: std::io::BufRead>(reader: R) -> impl Iterator<Item = std::io::Result<String>> {
    reader.split(b'\n').map(|line| {
        line.map(|mut bytes| {
            if bytes.last() == Some(&b'\r') {
                bytes.pop();
            }
            String::from_utf8_lossy(&bytes).into_owned()
        })
    })
}

/// Build the variant selected by `task`. Returns `Err` when the build did not
/// succeed, so the caller never proceeds to deployment.
pub fn run(project: &Path, task: &str) -> Result<(), BuildFailure> {
    run_with_options(project, task, false, false)
}

/// Rebuild `task` from scratch without deploying: every task action reruns,
/// but nothing is installed or launched. This is the standalone workspace
/// rebuild path, separate from [`run`].
pub fn rebuild(project: &Path, task: &str, offline: bool) -> Result<(), BuildFailure> {
    run_with_options(project, task, offline, true)
}

/// Build with explicit Gradle options: `offline` adds `--offline`, `rerun`
/// adds `--rerun-tasks` (Rebuild).
pub fn run_with_options(
    project: &Path,
    task: &str,
    offline: bool,
    rerun: bool,
) -> Result<(), BuildFailure> {
    run_inner(project, task, offline, rerun, TAIL_LINES).map(|_| ())
}

/// Run a build keeping at most `max_lines` output lines in memory.
///
/// Every line is still streamed to stdout. On success the retained tail is
/// returned (useful for a log view); on failure [`BuildFailure::tail`] is the
/// same bounded tail and the reason names the failed tasks. `max_lines == 0`
/// keeps nothing.
pub fn run_bounded(
    project: &Path,
    task: &str,
    offline: bool,
    rerun: bool,
    max_lines: usize,
) -> Result<Vec<String>, BuildFailure> {
    run_inner(project, task, offline, rerun, max_lines)
}

/// Shared build runner with a bounded ring buffer for the output tail.
fn run_inner(
    project: &Path,
    task: &str,
    offline: bool,
    rerun: bool,
    max_lines: usize,
) -> Result<Vec<String>, BuildFailure> {
    let gradlew = project.join("gradlew.bat");
    if !gradlew.is_file() {
        return Err(BuildFailure {
            reason: format!(
                "no Gradle wrapper found at {} - a project directory must contain gradlew.bat",
                gradlew.display()
            ),
            tail: Vec::new(),
        });
    }

    println!("==> build: {}", task);
    println!("    project: {}", project.display());
    println!("    wrapper: {}", gradlew.display());
    println!();

    let mut child =
        spawn_wrapper(project, &gradlew, task, offline, rerun).map_err(|e| BuildFailure {
            reason: format!("could not start the Gradle wrapper: {e}"),
            tail: Vec::new(),
        })?;

    // Reader threads forward complete lines so output appears while the build runs.
    let (tx, rx) = mpsc::channel::<String>();
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            for line in lossy_lines(BufReader::new(out)) {
                match line {
                    Ok(line) => {
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(format!("[rstudio] {e}"));
                        break;
                    }
                }
            }
        }));
    }
    if let Some(err) = child.stderr.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            for line in lossy_lines(BufReader::new(err)) {
                match line {
                    Ok(line) => {
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(format!("[rstudio] {e}"));
                        break;
                    }
                }
            }
        }));
    }
    drop(tx);

    // Ring buffer: the oldest line is dropped once the cap is reached, so a
    // long build keeps its most useful end without growing without bound.
    let mut tail: VecDeque<String> = VecDeque::with_capacity(max_lines.min(TAIL_LINES));
    while let Ok(line) = rx.recv() {
        println!("{line}");
        if max_lines == 0 {
            continue;
        }
        if tail.len() == max_lines {
            tail.pop_front();
        }
        tail.push_back(line);
    }
    for reader in readers {
        let _ = reader.join();
    }

    let status = match child.wait() {
        Ok(status) => status,
        Err(e) => {
            return Err(BuildFailure {
                reason: format!("could not read the Gradle process status: {e}"),
                tail: tail.into_iter().collect(),
            })
        }
    };

    if status.success() {
        println!();
        println!("==> build: OK");
        Ok(tail.into_iter().collect())
    } else {
        let tail: Vec<String> = tail.into_iter().collect();
        let failed = failed_tasks(&tail);
        let mut reason = format!(
            "Gradle build failed ({}).",
            match status.code() {
                Some(code) => format!("exit code {code}"),
                None => "terminated".to_string(),
            }
        );
        if !failed.is_empty() {
            reason.push_str(&format!(" Failed task(s): {}.", failed.join(", ")));
        }
        Err(BuildFailure { reason, tail })
    }
}

/// Tasks Gradle marked as failed, in first-seen order.
///
/// Reads the `> Task :app:x FAILED` line and the later
/// `Execution failed for task ':app:x'.` summary, so one failure is reported
/// once even when Gradle prints both.
pub fn failed_tasks(lines: &[String]) -> Vec<String> {
    let mut tasks: Vec<String> = Vec::new();
    for line in lines {
        let line = line.trim_start();
        let task = if let Some(rest) = line.strip_prefix("> Task ") {
            rest.split_whitespace()
                .next()
                .filter(|_| rest.contains("FAILED"))
        } else if let Some(rest) = line.strip_prefix("Execution failed for task ") {
            rest.trim()
                .strip_prefix('\'')
                .and_then(|rest| rest.split('\'').next())
        } else {
            None
        };
        if let Some(task) = task {
            let task = task.trim();
            if !task.is_empty() && !tasks.iter().any(|seen| seen == task) {
                tasks.push(task.to_string());
            }
        }
    }
    tasks
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn gradle_args_keep_the_task_last() {
        assert_eq!(
            gradle_args(":app:assembleDebug", false, false),
            vec!["--console=plain", ":app:assembleDebug"]
        );
        assert_eq!(
            gradle_args(":app:assembleDebug", true, true),
            vec![
                "--console=plain",
                "--offline",
                "--rerun-tasks",
                ":app:assembleDebug"
            ]
        );
    }

    #[test]
    fn failed_tasks_reads_both_gradle_spellings() {
        let lines = vec![
            "> Task :app:preBuild".to_string(),
            "> Task :app:compileDebugKotlin FAILED".to_string(),
            "Execution failed for task ':app:mergeDebugResources'.".to_string(),
            "> Task :app:compileDebugKotlin FAILED".to_string(),
            "FAILURE: Build failed with an exception.".to_string(),
        ];
        assert_eq!(
            failed_tasks(&lines),
            vec![":app:compileDebugKotlin", ":app:mergeDebugResources"]
        );
    }

    #[test]
    fn failed_tasks_ignores_successful_and_unrelated_lines() {
        let lines = vec![
            "> Task :app:assembleDebug".to_string(),
            "BUILD SUCCESSFUL in 2s".to_string(),
            "Execution failed for task ':app:lintDebug'.".to_string(),
        ];
        assert_eq!(failed_tasks(&lines), vec![":app:lintDebug"]);
    }

    #[test]
    fn build_failure_surfaces_tasks_from_its_tail() {
        let failure = BuildFailure {
            reason: "Gradle build failed (exit code 1).".to_string(),
            tail: vec!["> Task :app:lintDebug FAILED".to_string()],
        };
        assert_eq!(failure.failed_tasks(), vec![":app:lintDebug"]);
        assert_eq!(failure.to_string(), failure.reason);
    }

    #[test]
    fn rebuild_reports_a_missing_wrapper_without_spawning() {
        let project = std::env::temp_dir().join("rstudio_rs095_missing_wrapper");
        let failure = rebuild(&project, ":app:assembleDebug", true).unwrap_err();
        assert!(failure.reason.contains("gradlew.bat"), "{}", failure.reason);
        assert!(failure.tail.is_empty());
        assert!(failure.failed_tasks().is_empty());
    }

    #[test]
    fn lossy_lines_replaces_invalid_utf8_and_strips_crlf() {
        let input: &[u8] = b"ok\r\nbad \xff byte\n";
        let lines: Vec<String> = lossy_lines(input).map(Result::unwrap).collect();
        assert_eq!(lines, vec!["ok", "bad \u{FFFD} byte"]);
    }

    /// Unique temp project directory for one test.
    fn scratch(label: &str) -> PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "rstudio-build-{label}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Stub `gradlew.bat` that echoes `lines` lines and exits with `exit_code`.
    #[cfg(windows)]
    fn write_wrapper(dir: &Path, lines: usize, exit_code: i32) {
        let mut script = String::from("@echo off\r\n");
        for index in 1..=lines {
            script.push_str(&format!("echo line {index}\r\n"));
        }
        if exit_code != 0 {
            // `^>` escapes the redirection so the line reaches stdout.
            script.push_str("echo ^> Task :app:compileDebugKotlin FAILED\r\n");
        }
        script.push_str(&format!("exit /b {exit_code}\r\n"));
        std::fs::write(dir.join("gradlew.bat"), script).unwrap();
    }

    #[test]
    #[cfg(windows)]
    fn run_bounded_keeps_only_the_last_cap_lines() {
        let project = scratch("bounded");
        write_wrapper(&project, 20, 0);
        let tail = run_bounded(&project, ":app:assembleDebug", false, false, 5).unwrap();
        assert_eq!(
            tail,
            vec!["line 16", "line 17", "line 18", "line 19", "line 20"]
        );

        // A zero cap streams but retains nothing.
        let empty = run_bounded(&project, ":app:assembleDebug", false, false, 0).unwrap();
        assert!(empty.is_empty());
        let _ = std::fs::remove_dir_all(&project);
    }

    #[test]
    #[cfg(windows)]
    fn run_bounded_reports_failed_tasks_with_a_bounded_tail() {
        let project = scratch("bounded-failure");
        write_wrapper(&project, 10, 1);
        let failure = run_bounded(&project, ":app:assembleDebug", false, false, 3).unwrap_err();
        assert_eq!(failure.tail.len(), 3);
        assert!(
            failure.reason.contains(":app:compileDebugKotlin"),
            "{}",
            failure.reason
        );
        assert_eq!(failure.failed_tasks(), vec![":app:compileDebugKotlin"]);
        let _ = std::fs::remove_dir_all(&project);
    }

    #[test]
    fn run_bounded_missing_wrapper_does_not_spawn() {
        let project = scratch("bounded-missing");
        let failure = run_bounded(&project, ":app:assembleDebug", false, false, 5).unwrap_err();
        assert!(failure.reason.contains("gradlew.bat"), "{}", failure.reason);
        assert!(failure.tail.is_empty());
        let _ = std::fs::remove_dir_all(&project);
    }
}
