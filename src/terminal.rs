//! A shell process behind the Terminal tool window.
//!
//! The process is owned by the session: output arrives on channels from reader
//! threads, input is written to its stdin, and dropping the terminal stops it.
//!
//! This module is dependency-free on purpose (std only, no `crate::`
//! references) so it can be verified on its own:
//! `rustc --edition 2021 --test src\terminal.rs`.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;

/// Bounded line log for terminal output.
///
/// Oldest lines are dropped once the line or byte budget is exceeded, so a
/// long-running shell cannot grow the log without limit.
pub struct LogBuffer {
    lines: VecDeque<String>,
    bytes: usize,
}

const MAX_LOG_LINES: usize = 4_000;
const MAX_LOG_BYTES: usize = 512 * 1024;

impl LogBuffer {
    fn new() -> Self {
        Self {
            lines: VecDeque::new(),
            bytes: 0,
        }
    }

    fn push(&mut self, line: String) {
        self.bytes += line.len() + 1;
        self.lines.push_back(line);
        while self.lines.len() > MAX_LOG_LINES
            || (self.bytes > MAX_LOG_BYTES && self.lines.len() > 1)
        {
            if let Some(old) = self.lines.pop_front() {
                self.bytes = self.bytes.saturating_sub(old.len() + 1);
            } else {
                break;
            }
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &String> {
        self.lines.iter()
    }
}

pub struct Terminal {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<String>,
    log: LogBuffer,
}

impl Terminal {
    /// Start `command` in `directory` with piped stdio.
    pub fn start(mut command: Command, directory: &Path) -> Result<Self, String> {
        command
            .current_dir(directory)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("could not start terminal: {e}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "terminal has no stdin".to_string())?;

        let (tx, rx) = channel::<String>();
        if let Some(stdout) = child.stdout.take() {
            let tx = tx.clone();
            thread::spawn(move || pump(stdout, tx));
        }
        if let Some(stderr) = child.stderr.take() {
            thread::spawn(move || pump(stderr, tx));
        }

        Ok(Self {
            child,
            stdin,
            rx,
            log: LogBuffer::new(),
        })
    }

    /// Run one command line in the shell.
    pub fn send(&mut self, line: &str) -> Result<(), String> {
        writeln!(self.stdin, "{line}").map_err(|e| format!("terminal closed: {e}"))?;
        self.stdin
            .flush()
            .map_err(|e| format!("terminal closed: {e}"))
    }

    /// Send Ctrl+C to the running shell.
    ///
    /// On Windows there is no signal to raise through a pipe, so the interrupt
    /// is the Ctrl+C byte (0x03) written to the shell's stdin and flushed. A
    /// shell that has already exited has no stdin to interrupt.
    pub fn interrupt(&mut self) -> Result<(), String> {
        if !self.is_running() {
            return Err("terminal is not running".to_string());
        }
        self.stdin
            .write_all(&[0x03])
            .map_err(|e| format!("terminal closed: {e}"))?;
        self.stdin
            .flush()
            .map_err(|e| format!("terminal closed: {e}"))
    }

    /// Move pending output into the log, at most `limit` lines per call.
    pub fn poll(&mut self, limit: usize) {
        let mut count = 0;
        while count < limit {
            match self.rx.try_recv() {
                Ok(line) => {
                    self.log.push(line);
                    count += 1;
                }
                Err(_) => break,
            }
        }
    }

    pub fn log(&self) -> &LogBuffer {
        &self.log
    }

    /// Whether the shell is still running. Reaps it once it has exited.
    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Kill the shell and reap it. An already-finished shell is a no-op.
    pub fn stop(&mut self) -> Result<(), String> {
        match self.child.try_wait() {
            Ok(Some(_)) => Ok(()),
            Ok(None) => {
                self.child
                    .kill()
                    .map_err(|e| format!("could not stop terminal: {e}"))?;
                self.child
                    .wait()
                    .map(|_| ())
                    .map_err(|e| format!("could not reap terminal: {e}"))
            }
            Err(e) => Err(format!("could not check terminal: {e}")),
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// Read a stream line by line, decoding invalid UTF-8 lossily so one bad byte
/// does not hide every later line.
fn pump(stream: impl std::io::Read, tx: Sender<String>) {
    let mut reader = BufReader::new(stream);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_until(b'\n', &mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if buffer.last() == Some(&b'\n') {
                    buffer.pop();
                }
                if buffer.last() == Some(&b'\r') {
                    buffer.pop();
                }
                if tx
                    .send(String::from_utf8_lossy(&buffer).into_owned())
                    .is_err()
                {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// A terminal around `cmd /C echo hi`, already waited until it exited and
    /// its output reached the log.
    #[cfg(windows)]
    fn finished_terminal() -> Terminal {
        let mut command = Command::new("cmd.exe");
        command.args(["/C", "echo hi"]);
        let mut terminal =
            Terminal::start(command, &std::env::temp_dir()).expect("cmd should start");

        let deadline = Instant::now() + Duration::from_secs(10);
        while terminal.is_running() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!terminal.is_running(), "short-lived command should finish");

        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            terminal.poll(10);
            if terminal.log().iter().any(|line| line == "hi") {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            terminal.log().iter().any(|line| line == "hi"),
            "output missing: {:?}",
            terminal.log().iter().collect::<Vec<_>>()
        );
        terminal
    }

    #[cfg(windows)]
    #[test]
    fn interrupt_errs_once_the_child_is_gone() {
        let mut terminal = finished_terminal();
        let error = terminal
            .interrupt()
            .expect_err("interrupt on a finished child must fail");
        assert!(error.contains("not running"), "unexpected error: {error}");
    }

    #[cfg(windows)]
    #[test]
    fn stop_on_a_finished_child_is_ok_and_idempotent() {
        let mut terminal = finished_terminal();
        terminal
            .stop()
            .expect("stopping a finished child is a no-op");
        terminal.stop().expect("stopping twice stays a no-op");
        assert!(!terminal.is_running());
    }
}
