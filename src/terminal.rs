//! A shell process behind the Terminal tool window.
//!
//! The process is owned by the session: output arrives on channels from reader
//! threads, input is written to its stdin, and dropping the terminal stops it.

use std::io::{BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;

use crate::studio::LogBuffer;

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

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.stop();
    }
}

fn pump(stream: impl std::io::Read, tx: Sender<String>) {
    for line in crate::lines::lossy_lines(BufReader::new(stream)) {
        match line {
            Ok(line) => {
                if tx.send(line).is_err() {
                    break;
                }
            }
            Err(_) => break,
        }
    }
}
