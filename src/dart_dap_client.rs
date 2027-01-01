//! Pure-Rust stdio client for the native `dart-rust-dap` Debug Adapter
//! Protocol server. Kept free of `egui` types so `Studio` remains headless.

use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;

const MAX_DAP_FRAME_BYTES: usize = 16 * 1024 * 1024;
const MAX_OUTPUT_LINES: usize = 500;

/// Environment variable overriding the `dart-rust-dap` binary path.
pub const ENV_VAR: &str = "RUSTUDIO_DART_DAP";

/// Lifecycle state of a native Dart debug session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DapSessionState {
    Starting,
    Running,
    Paused { reason: String },
    Exited { exit_code: i64 },
    Terminated,
}

/// One stack frame received from `stackTrace`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DapFrame {
    pub id: u64,
    pub name: String,
    pub path: Option<PathBuf>,
    pub line: u32,
    pub column: u32,
}

/// One local variable received from `variables`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DapVariable {
    pub name: String,
    pub value: String,
    pub type_name: String,
}

enum ReaderItem {
    Message(Value),
    Eof,
    Error(String),
}

/// Live stdio DAP client attached to a `dart-rust-dap` child process.
pub struct DartDapClient {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<ReaderItem>,
    next_seq: u64,
    pub program: PathBuf,
    pub state: DapSessionState,
    pub frames: Vec<DapFrame>,
    pub selected_frame_id: Option<u64>,
    pub variables: Vec<DapVariable>,
    pub output: VecDeque<String>,
    pub last_error: Option<String>,
}

impl DartDapClient {
    /// Spawn `dart-rust-dap`, run the DAP handshake (`initialize`,
    /// `setBreakpoints`, `launch`, `configurationDone`), and return the live session.
    pub fn start(
        program: &Path,
        breakpoints: &[u32],
        explicit_bin: Option<&Path>,
    ) -> Result<Self, String> {
        let bin = locate(explicit_bin).ok_or_else(|| {
            format!(
                "dart-rust-dap not found; build it with `cargo build -p dart-dap` or set {ENV_VAR}"
            )
        })?;
        let mut command = Command::new(&bin);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        crate::processext::hide_window(&mut command);
        let mut child = command
            .spawn()
            .map_err(|e| format!("failed to spawn {}: {e}", bin.display()))?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "dart-rust-dap stdin unavailable".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "dart-rust-dap stdout unavailable".to_string())?;

        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                match read_frame(&mut reader) {
                    Ok(Some(msg)) => {
                        if tx.send(ReaderItem::Message(msg)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => {
                        let _ = tx.send(ReaderItem::Eof);
                        break;
                    }
                    Err(e) => {
                        let _ = tx.send(ReaderItem::Error(e.to_string()));
                        break;
                    }
                }
            }
        });

        let mut client = Self {
            child,
            stdin,
            rx,
            next_seq: 1,
            program: program.to_path_buf(),
            state: DapSessionState::Starting,
            frames: Vec::new(),
            selected_frame_id: None,
            variables: Vec::new(),
            output: VecDeque::new(),
            last_error: None,
        };

        client.send_request("initialize", json!({}))?;
        client.set_breakpoints(program, breakpoints)?;
        client.send_request(
            "launch",
            json!({
                "program": program.to_string_lossy(),
                "stopOnEntry": false
            }),
        )?;
        client.send_request("configurationDone", json!({}))?;
        client.state = DapSessionState::Running;
        Ok(client)
    }

    pub fn is_active(&self) -> bool {
        !matches!(
            self.state,
            DapSessionState::Terminated | DapSessionState::Exited { .. }
        )
    }

    pub fn is_paused(&self) -> bool {
        matches!(self.state, DapSessionState::Paused { .. })
    }

    pub fn set_breakpoints(&mut self, path: &Path, lines: &[u32]) -> Result<(), String> {
        let bps: Vec<Value> = lines.iter().map(|&line| json!({"line": line})).collect();
        self.send_request(
            "setBreakpoints",
            json!({
                "source": {"path": path.to_string_lossy()},
                "breakpoints": bps
            }),
        )
    }

    pub fn continue_run(&mut self) -> Result<(), String> {
        self.frames.clear();
        self.variables.clear();
        self.selected_frame_id = None;
        self.state = DapSessionState::Running;
        self.send_request("continue", json!({"threadId": 1}))
    }

    pub fn step_over(&mut self) -> Result<(), String> {
        self.state = DapSessionState::Running;
        self.send_request("next", json!({"threadId": 1}))
    }

    pub fn step_in(&mut self) -> Result<(), String> {
        self.state = DapSessionState::Running;
        self.send_request("stepIn", json!({"threadId": 1}))
    }

    pub fn step_out(&mut self) -> Result<(), String> {
        self.state = DapSessionState::Running;
        self.send_request("stepOut", json!({"threadId": 1}))
    }

    pub fn pause(&mut self) -> Result<(), String> {
        self.send_request("pause", json!({"threadId": 1}))
    }

    pub fn select_frame(&mut self, frame_id: u64) -> Result<(), String> {
        self.selected_frame_id = Some(frame_id);
        self.variables.clear();
        self.send_request("variables", json!({"variablesReference": frame_id}))
    }

    pub fn disconnect(&mut self) {
        let _ = self.send_request("disconnect", json!({}));
        self.state = DapSessionState::Terminated;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Drain pending DAP events and responses from the background reader thread.
    pub fn poll(&mut self) {
        let mut fetch_stack = false;
        let mut fetch_vars_for: Option<u64> = None;

        while let Ok(item) = self.rx.try_recv() {
            match item {
                ReaderItem::Message(msg) => {
                    let kind = msg["type"].as_str().unwrap_or("");
                    if kind == "event" {
                        let evt = msg["event"].as_str().unwrap_or("");
                        let body = &msg["body"];
                        match evt {
                            "stopped" => {
                                let reason =
                                    body["reason"].as_str().unwrap_or("stopped").to_string();
                                self.state = DapSessionState::Paused { reason };
                                fetch_stack = true;
                            }
                            "output" => {
                                let text = body["output"].as_str().unwrap_or("");
                                for line in text.lines() {
                                    if self.output.len() >= MAX_OUTPUT_LINES {
                                        self.output.pop_front();
                                    }
                                    let prefix = match body["category"].as_str() {
                                        Some("stderr") => "[stderr] ",
                                        _ => "",
                                    };
                                    self.output.push_back(format!("{prefix}{line}"));
                                }
                            }
                            "exited" => {
                                let code = body["exitCode"].as_i64().unwrap_or(0);
                                self.state = DapSessionState::Exited { exit_code: code };
                            }
                            "terminated" => {
                                if !matches!(self.state, DapSessionState::Exited { .. }) {
                                    self.state = DapSessionState::Terminated;
                                }
                            }
                            _ => {}
                        }
                    } else if kind == "response" {
                        let cmd = msg["command"].as_str().unwrap_or("");
                        if msg["success"] == false {
                            let err = msg["message"]
                                .as_str()
                                .unwrap_or("DAP request failed")
                                .to_string();
                            self.last_error = Some(err);
                            continue;
                        }
                        let body = &msg["body"];
                        match cmd {
                            "stackTrace" => {
                                self.frames.clear();
                                if let Some(arr) = body["stackFrames"].as_array() {
                                    for f in arr {
                                        let id = f["id"].as_u64().unwrap_or(0);
                                        let name =
                                            f["name"].as_str().unwrap_or("<fn>").to_string();
                                        let line = f["line"].as_u64().unwrap_or(0) as u32;
                                        let column = f["column"].as_u64().unwrap_or(1) as u32;
                                        let path = f["source"]["path"].as_str().map(PathBuf::from);
                                        self.frames.push(DapFrame {
                                            id,
                                            name,
                                            path,
                                            line,
                                            column,
                                        });
                                    }
                                }
                                if let Some(first) = self.frames.first() {
                                    self.selected_frame_id = Some(first.id);
                                    fetch_vars_for = Some(first.id);
                                }
                            }
                            "variables" => {
                                self.variables.clear();
                                if let Some(arr) = body["variables"].as_array() {
                                    for v in arr {
                                        self.variables.push(DapVariable {
                                            name: v["name"].as_str().unwrap_or("").to_string(),
                                            value: v["value"].as_str().unwrap_or("").to_string(),
                                            type_name: v["type"].as_str().unwrap_or("").to_string(),
                                        });
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                ReaderItem::Eof => {
                    if self.is_active() {
                        self.state = DapSessionState::Terminated;
                    }
                    break;
                }
                ReaderItem::Error(err) => {
                    self.last_error = Some(err);
                    self.state = DapSessionState::Terminated;
                    break;
                }
            }
        }

        if fetch_stack {
            let _ = self.send_request("stackTrace", json!({"threadId": 1}));
        }
        if let Some(frame_id) = fetch_vars_for {
            let _ = self.send_request("variables", json!({"variablesReference": frame_id}));
        }
    }

    fn send_request(&mut self, command: &str, arguments: Value) -> Result<(), String> {
        let seq = self.next_seq;
        self.next_seq += 1;
        let payload = json!({
            "seq": seq,
            "type": "request",
            "command": command,
            "arguments": arguments
        });
        let bytes = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
        let header = format!("Content-Length: {}\r\n\r\n", bytes.len());
        self.stdin
            .write_all(header.as_bytes())
            .and_then(|_| self.stdin.write_all(&bytes))
            .and_then(|_| self.stdin.flush())
            .map_err(|e| format!("failed to send DAP '{command}': {e}"))
    }
}

impl Drop for DartDapClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Locate the `dart-rust-dap` executable.
pub fn locate(explicit: Option<&Path>) -> Option<PathBuf> {
    let binary_name = if cfg!(windows) {
        "dart-rust-dap.exe"
    } else {
        "dart-rust-dap"
    };

    if let Some(path) = explicit {
        if path.is_file() {
            return Some(path.to_path_buf());
        }
    }
    if let Some(value) = std::env::var_os(ENV_VAR) {
        let configured = PathBuf::from(&value);
        if configured.is_file() {
            return Some(configured);
        }
        let candidate = configured.join(binary_name);
        if candidate.is_file() {
            return Some(candidate);
        }
        let bin_candidate = configured.join("bin").join(binary_name);
        if bin_candidate.is_file() {
            return Some(bin_candidate);
        }
    }
    if let Some(tools) = crate::plugincatalog::managed_tools_root() {
        let managed = tools.join("bin").join(binary_name);
        if managed.is_file() {
            return Some(managed);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(binary_name);
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    which("dart-rust-dap")
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let extensions: &[&str] = if cfg!(windows) {
        &["exe", "cmd", "bat"]
    } else {
        &[""]
    };
    for directory in std::env::split_paths(&path) {
        for extension in extensions {
            let candidate = if extension.is_empty() {
                directory.join(name)
            } else {
                directory.join(format!("{name}.{extension}"))
            };
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn read_frame(reader: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut len: Option<usize> = None;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                len = v.trim().parse::<usize>().ok();
            }
        }
    }
    let len = len.filter(|&n| n <= MAX_DAP_FRAME_BYTES).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "missing or oversized DAP Content-Length",
        )
    })?;
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}
