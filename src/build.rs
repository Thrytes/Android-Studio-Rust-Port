//! Runs the project's own Gradle wrapper and streams its output.
//!
//! The wrapper is a `.bat` file, which Windows cannot execute directly, so it is
//! launched through `cmd.exe /C`. `current_dir` is set to the project root, which
//! is what makes install paths containing spaces work: no path ever goes through
//! a shell string.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;

/// How many trailing lines of build output are kept for the failure message.
const TAIL_LINES: usize = 120;

pub struct BuildFailure {
    pub reason: String,
    pub tail: Vec<String>,
}

impl std::fmt::Display for BuildFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.reason)
    }
}

/// Quote one argument for `cmd.exe /C`.
fn cmd_arg(arg: &str) -> String {
    if arg.is_empty() {
        return "\"\"".to_string();
    }
    let needs_quotes = arg
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '&' | '|' | '<' | '>' | '^' | '(' | ')'));
    if needs_quotes {
        format!("\"{}\"", arg)
    } else {
        arg.to_string()
    }
}

/// Build the command-line string for `cmd.exe /C`.
///
/// cmd strips the first and last quote of the line, so a quoted program path has
/// to be wrapped once more: `cmd /C ""C:\a b\gradlew.bat" arg"`.
fn cmd_line(program: &Path, args: &[String]) -> String {
    let prog = program.to_string_lossy().to_string();
    let mut line = String::new();
    line.push('"');
    line.push('"');
    line.push_str(&prog);
    line.push('"');
    for arg in args {
        line.push(' ');
        line.push_str(&cmd_arg(arg));
    }
    line.push('"');
    line
}

fn spawn_wrapper(
    project: &Path,
    gradlew: &Path,
    task: &str,
) -> std::io::Result<std::process::Child> {
    let args = vec!["--console=plain".to_string(), task.to_string()];

    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("cmd.exe");
        c.arg("/C").raw_arg(cmd_line(gradlew, &args));
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new(gradlew);
        c.args(&args);
        c
    };

    cmd.current_dir(project)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

/// Build the variant selected by `task`. Returns `Err` when the build did not
/// succeed, so the caller never proceeds to deployment.
pub fn run(project: &Path, task: &str) -> Result<(), BuildFailure> {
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

    let mut child = spawn_wrapper(project, &gradlew, task).map_err(|e| BuildFailure {
        reason: format!("could not start the Gradle wrapper: {e}"),
        tail: Vec::new(),
    })?;

    // Reader threads forward complete lines so output appears while the build runs.
    let (tx, rx) = mpsc::channel::<String>();
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        }));
    }
    if let Some(err) = child.stderr.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        }));
    }
    drop(tx);

    let mut tail: VecDeque<String> = VecDeque::with_capacity(TAIL_LINES);
    while let Ok(line) = rx.recv() {
        println!("{line}");
        if tail.len() == TAIL_LINES {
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
        Ok(())
    } else {
        Err(BuildFailure {
            reason: format!(
                "Gradle build failed ({}). Stopping before deployment.",
                match status.code() {
                    Some(code) => format!("exit code {code}"),
                    None => "terminated".to_string(),
                }
            ),
            tail: tail.into_iter().collect(),
        })
    }
}
