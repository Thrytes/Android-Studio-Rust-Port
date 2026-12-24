//! Debug Adapter Protocol (DAP) client for plugin debug adapters.
//!
//! The Dart/Flutter adapter speaks DAP: JSON messages framed by HTTP-style
//! headers (`Content-Length: 42`, a blank line, then the body). This module
//! owns the adapter child process, writes framed requests to its stdin and
//! parses the messages it prints on stdout.
//!
//! Everything is std-only: request bodies are built by hand and `arguments`
//! is passed through as JSON text supplied by the caller. The framing matches
//! [`crate::dartdebug::launch_frame`]: `seq` is the first member of the
//! request object and `Content-Length` counts UTF-8 bytes.

use std::io::{BufRead, Write};
use std::process::{Child, Command, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Largest DAP message body accepted from an adapter; the length is supplied
/// by the child process, so it is capped before allocating.
const MAX_MESSAGE_BYTES: usize = 64 * 1024 * 1024;

/// How long [`DapClient::kill`] waits for the adapter's root child to be
/// reaped after terminating its process tree.
const CHILD_WAIT_TIMEOUT: Duration = Duration::from_secs(5);

/// How long [`DapClient::kill`] waits for the event reader to observe EOF
/// after the adapter's process tree has been terminated.
const READER_JOIN_TIMEOUT: Duration = Duration::from_secs(2);

/// A running debug adapter and the sequence number of the last request sent.
pub struct DapClient {
    child: Child,
    seq: u32,
    /// Adapter stdout, buffered once so a read never loses bytes between calls.
    output: Option<std::io::BufReader<std::process::ChildStdout>>,
    /// Background reader started by [`DapClient::start_with_events`]; `None`
    /// for clients from [`DapClient::start`], which read stdout on demand.
    events: Option<JoinHandle<()>>,
}

impl DapClient {
    /// Start `command` as a debug adapter with piped stdin, stdout and stderr.
    ///
    /// The console window is hidden on Windows so the adapter never flashes
    /// over the IDE.
    pub fn start(mut command: Command) -> Result<DapClient, String> {
        crate::processext::hide_window(&mut command);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|error| format!("start debug adapter: {error}"))?;
        let output = child.stdout.take().map(std::io::BufReader::new);
        Ok(DapClient {
            child,
            seq: 0,
            output,
            events: None,
        })
    }

    /// Start `command` like [`DapClient::start`], but stream adapter messages
    /// from a background thread over a channel.
    ///
    /// The child is spawned with the same hidden-window, piped-stdio setup as
    /// [`DapClient::start`]. Its stdout is moved into a reader thread that
    /// parses framed messages with [`read_message`] and sends every message
    /// body over the returned receiver. The client keeps the child and its
    /// stdin, but no stdout reader: in this mode
    /// [`DapClient::read_adapter_message`] returns the "debug adapter has no
    /// stdout" error, so callers consume events from the channel instead.
    ///
    /// The reader thread ends when the adapter closes its output or the
    /// receiver is dropped. [`DapClient::kill`] terminates the adapter's whole
    /// process tree and waits (bounded) for the reader, so in the normal case
    /// the channel is already closed when `kill` returns; dropping an
    /// event-mode client kills the adapter and waits for the thread as well.
    pub fn start_with_events(
        mut command: Command,
    ) -> Result<(DapClient, std::sync::mpsc::Receiver<String>), String> {
        crate::processext::hide_window(&mut command);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|error| format!("start debug adapter: {error}"))?;
        let stdout = match child.stdout.take() {
            Some(stdout) => stdout,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("debug adapter has no stdout".to_string());
            }
        };
        let (sender, receiver) = std::sync::mpsc::channel();
        let reader = std::thread::Builder::new()
            .name("dap-event-reader".to_string())
            .spawn(move || {
                let mut output = std::io::BufReader::new(stdout);
                while let Ok((_length, body)) = read_message(&mut output) {
                    if sender.send(body).is_err() {
                        // Receiver dropped: nobody can consume more events.
                        break;
                    }
                }
            });
        let events = match reader {
            Ok(thread) => thread,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("start DAP event reader: {error}"));
            }
        };
        Ok((
            DapClient {
                child,
                seq: 0,
                output: None,
                events: Some(events),
            },
            receiver,
        ))
    }

    /// Send one DAP request and return its sequence number.
    ///
    /// `command` is a DAP command such as `initialize` or `setBreakpoints`;
    /// `arguments_json` is the request's `arguments` object as JSON text. An
    /// empty string is sent as `{}`.
    pub fn send(&mut self, command: &str, arguments_json: &str) -> Result<u32, String> {
        let (frame, seq) = build_frame(command, arguments_json, self.seq.wrapping_add(1));
        let stdin = self
            .child
            .stdin
            .as_mut()
            .ok_or("debug adapter has no stdin")?;
        stdin
            .write_all(frame.as_bytes())
            .map_err(|error| format!("write DAP request: {error}"))?;
        stdin
            .flush()
            .map_err(|error| format!("flush DAP request: {error}"))?;
        self.seq = seq;
        Ok(seq)
    }

    /// Send `initialize` and return the adapter's response body.
    ///
    /// The adapter is told which client is talking to it (`rstudio`) and which
    /// debug language it serves (`dart`). Reading the response before the
    /// caller sends `launch` keeps the DAP request order the Dart adapter
    /// expects.
    pub fn initialize(&mut self, adapter_id: &str) -> Result<String, String> {
        self.send("initialize", &initialize_arguments(adapter_id))?;
        let (_, response) = self.read_adapter_message()?;
        Ok(response)
    }

    /// Read one framed message from the adapter's stdout.
    ///
    /// The buffered reader lives on the client, so a message split across
    /// several reads (or two messages arriving together) is never lost.
    pub fn read_adapter_message(&mut self) -> Result<(String, String), String> {
        let output = self.output.as_mut().ok_or("debug adapter has no stdout")?;
        read_message(output)
    }

    /// Stop the adapter and its descendants. Best effort: errors are ignored
    /// but the child is always reaped.
    ///
    /// Adapters such as `flutter.bat` run under `cmd.exe`, which spawns the
    /// real adapter (`dart.exe`) as a grandchild that inherits stdout. Killing
    /// only the direct child would leave that grandchild alive and holding the
    /// pipe, so on Windows the tree is terminated with `taskkill /T /F /PID`
    /// (the same approach as the run launcher's `cancel`); only this adapter's
    /// PID tree is targeted.
    ///
    /// The event reader started by [`DapClient::start_with_events`] is waited
    /// for at most [`READER_JOIN_TIMEOUT`]. Normally the tree kill closes
    /// stdout, the reader hits EOF and is joined, and the channel is closed
    /// when this returns. If the reader is still blocked after the timeout
    /// (for example because some surviving process still holds the pipe), its
    /// handle is detached and `kill` returns anyway so the UI cannot hang; the
    /// detached thread exits on its own once the pipe closes, and until then
    /// the event channel may stay open.
    pub fn kill(&mut self) {
        let pid = self.child.id();
        #[cfg(windows)]
        let tree_stopped = kill_process_tree(pid);
        #[cfg(not(windows))]
        let tree_stopped = {
            let _ = pid;
            false
        };
        if !tree_stopped {
            let _ = self.child.kill();
        }
        let deadline = Instant::now() + CHILD_WAIT_TIMEOUT;
        let mut exited = false;
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => {
                    exited = true;
                    break;
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                _ => break,
            }
        }
        if !exited {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        // Take the handle: a second kill, or the Drop that follows it, has
        // nothing left to join.
        if let Some(events) = self.events.take() {
            let deadline = Instant::now() + READER_JOIN_TIMEOUT;
            while !events.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            if events.is_finished() {
                let _ = events.join();
            }
            // Otherwise drop the handle: the reader is detached instead of
            // blocking kill forever on a pipe that never reaches EOF.
        }
    }

    /// One-line description, e.g. `DAP adapter (pid 42, 3 requests sent)`.
    pub fn summary(&self) -> String {
        summary_text(self.child.id(), self.seq)
    }

    /// Check whether the adapter's root child already exited.
    ///
    /// Returns a short description (` (exit code 1)` or ` (terminated)`) when
    /// the child ended on its own, so the session poll can report an
    /// unexpected exit even when the event reader is still waiting on a pipe
    /// held open by a surviving grandchild.
    pub fn try_exit(&mut self) -> Option<String> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(match status.code() {
                Some(code) => format!(" (exit code {code})"),
                None => " (terminated)".to_string(),
            }),
            _ => None,
        }
    }
}

impl Drop for DapClient {
    fn drop(&mut self) {
        // Event-mode clients own a reader thread: shut the child down so the
        // thread sees EOF and the channel closes. Plain clients keep the
        // historical drop behavior (the adapter runs until `kill`).
        if self.events.is_some() {
            self.kill();
        }
    }
}

/// Read one DAP message from `reader`.
///
/// Parses the header block up to the blank line, requires a
/// `Content-Length` header and then reads exactly that many bytes as the
/// JSON body. Returns `(content_length, body)`: the header's value as written
/// (trimmed) and the body text. A closed pipe, a malformed header line or a
/// short body is reported as a readable error.
pub fn read_message(reader: &mut impl BufRead) -> Result<(String, String), String> {
    let mut content_length: Option<(String, usize)> = None;
    loop {
        let mut line = String::new();
        let count = reader
            .read_line(&mut line)
            .map_err(|error| format!("read DAP header: {error}"))?;
        if count == 0 {
            return Err("debug adapter closed its output".to_string());
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            break;
        }
        match parse_header(line) {
            Some((key, value)) if key.eq_ignore_ascii_case("Content-Length") => {
                let length = value
                    .parse::<usize>()
                    .map_err(|_| format!("DAP Content-Length is not a number: {value:?}"))?;
                content_length = Some((value.to_string(), length));
            }
            // Other headers (`Content-Type`, ...) carry nothing we need.
            Some(_) => {}
            None => return Err(format!("malformed DAP header line: {line:?}")),
        }
    }
    let (value, length) = content_length.ok_or("DAP message has no Content-Length header")?;
    if length > MAX_MESSAGE_BYTES {
        return Err(format!(
            "DAP message of {length} bytes exceeds the {MAX_MESSAGE_BYTES}-byte limit"
        ));
    }
    let mut body = vec![0u8; length];
    reader
        .read_exact(&mut body)
        .map_err(|error| format!("read DAP body of {length} byte(s): {error}"))?;
    let body =
        String::from_utf8(body).map_err(|error| format!("DAP body is not UTF-8: {error}"))?;
    Ok((value, body))
}

/// Parse one DAP header line into its key and value.
///
/// Same rules as [`crate::dartdebug::parse_adapter_output`]: keys are limited
/// to ASCII letters, digits and `-`, both sides are trimmed, and anything
/// else (blank separator, JSON body lines, malformed lines) is `None`.
pub fn parse_header(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once(':')?;
    let key = key.trim();
    let value = value.trim();
    if key.is_empty() || value.is_empty() {
        return None;
    }
    if !key
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
    {
        return None;
    }
    Some((key, value))
}

/// The `initialize` arguments Studio sends to a Dart adapter.
pub(crate) fn initialize_arguments(adapter_id: &str) -> String {
    format!(
        "{{\"clientID\":\"rstudio\",\"adapterID\":\"{}\"}}",
        crate::dartdebug::escape_json(adapter_id)
    )
}

/// Build one framed DAP request and return it with its sequence number.
///
/// The body is
/// `{"seq":N,"type":"request","command":...,"arguments":...}` and the
/// `Content-Length` header counts UTF-8 bytes, matching
/// `dartdebug::launch_frame`. Pure so the wire format is testable without a
/// child process.
fn build_frame(command: &str, arguments_json: &str, seq: u32) -> (String, u32) {
    let arguments = arguments_json.trim();
    let arguments = if arguments.is_empty() {
        "{}"
    } else {
        arguments
    };
    let body = format!(
        "{{\"seq\":{seq},\"type\":\"request\",\"command\":\"{}\",\"arguments\":{arguments}}}",
        crate::dartdebug::escape_json(command)
    );
    (format!("Content-Length: {}\r\n\r\n{body}", body.len()), seq)
}

/// Terminate `pid` and its descendants on Windows, never other processes.
///
/// Same approach as the run launcher's tree kill: `taskkill /T /F` targets
/// exactly this adapter's PID tree, so `flutter.bat`'s `cmd.exe` and the
/// `dart.exe` grandchild it started are both stopped without touching other
/// processes. Returns whether the OS reported the tree as stopped. Off
/// Windows the caller falls back to killing the direct child.
fn kill_process_tree(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(windows)]
    {
        let mut command = Command::new("taskkill");
        command.args(["/PID", &pid.to_string(), "/T", "/F"]);
        crate::processext::hide_window(&mut command);
        command
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        false
    }
}

/// One-line adapter description; split from [`DapClient::summary`] so it can
/// be tested without a child process.
fn summary_text(pid: u32, seq: u32) -> String {
    let plural = if seq == 1 { "request" } else { "requests" };
    format!("DAP adapter (pid {pid}, {seq} {plural} sent)")
}

// When this file is compiled on its own with `rustc --test`, the crate root is
// this module, so the `crate::processext` path above needs a stand-in. The real
// helper lives in `src/processext.rs`; inside the crate this nested shim is
// unused.
#[cfg(test)]
mod processext {
    #![allow(dead_code)]

    /// Test stand-in: the real helper only sets Windows creation flags.
    pub fn hide_window(_command: &mut std::process::Command) {}
}

// Same stand-in for `crate::pluginlsp` in the real-adapter test: the real
// helper resolves PATH entries and Windows batch shims (flutter.bat) and lives
// in `src/pluginlsp.rs`; inside the crate this nested shim is unused.
#[cfg(test)]
mod pluginlsp {
    #![allow(dead_code)]

    /// Test stand-in: exact PATH and batch-shim resolution needs the real crate.
    pub fn command_for(program: &str, args: &[String]) -> std::process::Command {
        let mut command = std::process::Command::new(program);
        command.args(args);
        command
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// Run `read_message` over an in-memory byte slice.
    fn read_all(input: &[u8]) -> Result<(String, String), String> {
        let mut reader = Cursor::new(input);
        read_message(&mut reader)
    }

    #[test]
    fn build_frame_writes_a_byte_accurate_content_length() {
        let (frame, seq) = build_frame("initialize", "{\"clientID\":\"studio\"}", 1);
        assert_eq!(seq, 1);
        let (header, body) = frame.split_once("\r\n\r\n").unwrap();
        assert_eq!(header, format!("Content-Length: {}", body.len()));
    }

    #[test]
    fn build_frame_counts_multibyte_bytes() {
        let (frame, _) = build_frame("launch", "{\"program\":\"C:/über/日本語/main.dart\"}", 2);
        let (header, body) = frame.split_once("\r\n\r\n").unwrap();
        assert_eq!(header, format!("Content-Length: {}", body.len()));
        assert!(body.len() > body.chars().count());
        assert!(body.contains("C:/über/日本語/main.dart"), "{body}");
    }

    #[test]
    fn build_frame_embeds_seq_type_command_and_arguments() {
        let (frame, seq) = build_frame("setBreakpoints", "{\"source\":{\"path\":\"a.dart\"}}", 7);
        assert_eq!(seq, 7);
        let body = frame.split_once("\r\n\r\n").unwrap().1;
        assert!(body.starts_with("{\"seq\":7,"), "{body}");
        assert!(body.contains("\"type\":\"request\""), "{body}");
        assert!(body.contains("\"command\":\"setBreakpoints\""), "{body}");
        assert!(body.contains("\"arguments\":{\"source\""), "{body}");
    }

    #[test]
    fn build_frame_defaults_empty_arguments_to_an_object() {
        for arguments in ["", "   "] {
            let (frame, _) = build_frame("disconnect", arguments, 3);
            let body = frame.split_once("\r\n\r\n").unwrap().1;
            assert!(body.ends_with("\"arguments\":{}}"), "{body}");
        }
    }

    #[test]
    fn build_frame_escapes_quotes_in_the_command() {
        let (frame, _) = build_frame("say \"hi\"", "{}", 1);
        let body = frame.split_once("\r\n\r\n").unwrap().1;
        assert!(body.contains("\"command\":\"say \\\"hi\\\"\""), "{body}");
    }

    #[test]
    fn initialize_arguments_name_studio_and_the_adapter() {
        assert_eq!(
            initialize_arguments("dart"),
            "{\"clientID\":\"rstudio\",\"adapterID\":\"dart\"}"
        );
        assert_eq!(
            initialize_arguments("my \"adapter\""),
            "{\"clientID\":\"rstudio\",\"adapterID\":\"my \\\"adapter\\\"\"}"
        );
    }

    #[test]
    fn read_message_reads_a_valid_frame() {
        let input = b"Content-Length: 9\r\n\r\n{\"seq\":1}";
        assert_eq!(
            read_all(input).unwrap(),
            ("9".to_string(), "{\"seq\":1}".to_string())
        );
    }

    #[test]
    fn read_message_accepts_extra_headers_and_bare_lf() {
        let input =
            b"Content-Type: application/vscode-jsonrpc; charset=utf-8\nContent-Length: 2\n\n{}";
        assert_eq!(
            read_all(input).unwrap(),
            ("2".to_string(), "{}".to_string())
        );
    }

    #[test]
    fn read_message_rejects_a_malformed_header() {
        let error = read_all(b"Content Length 42\r\n\r\n").unwrap_err();
        assert!(error.contains("malformed DAP header"), "{error}");
    }

    #[test]
    fn read_message_rejects_empty_input() {
        let error = read_all(b"").unwrap_err();
        assert!(error.contains("closed its output"), "{error}");
    }

    #[test]
    fn read_message_rejects_a_missing_content_length() {
        let error = read_all(b"Content-Type: application/json\r\n\r\n{}").unwrap_err();
        assert!(error.contains("no Content-Length"), "{error}");
    }

    #[test]
    fn read_message_rejects_a_non_numeric_content_length() {
        let error = read_all(b"Content-Length: abc\r\n\r\n").unwrap_err();
        assert!(error.contains("not a number"), "{error}");
    }

    #[test]
    fn read_message_rejects_a_truncated_body() {
        let error = read_all(b"Content-Length: 10\r\n\r\n{}").unwrap_err();
        assert!(error.contains("read DAP body"), "{error}");
    }

    #[test]
    fn read_message_rejects_an_oversized_content_length_before_allocating() {
        let input = format!("Content-Length: {}\r\n\r\n", MAX_MESSAGE_BYTES + 1);
        let error = read_all(input.as_bytes()).unwrap_err();
        assert!(error.contains("exceeds"), "{error}");
        assert!(error.contains(&MAX_MESSAGE_BYTES.to_string()), "{error}");
    }

    #[test]
    fn parse_header_returns_key_and_value() {
        assert_eq!(
            parse_header("Content-Length: 42"),
            Some(("Content-Length", "42"))
        );
        assert_eq!(
            parse_header("Content-Type: application/vscode-jsonrpc; charset=utf-8"),
            Some(("Content-Type", "application/vscode-jsonrpc; charset=utf-8"))
        );
    }

    #[test]
    fn parse_header_trims_spaces_and_crlf() {
        assert_eq!(
            parse_header("  Content-Length :  7 \r"),
            Some(("Content-Length", "7"))
        );
    }

    #[test]
    fn parse_header_rejects_non_headers() {
        assert_eq!(parse_header(""), None);
        assert_eq!(parse_header("   "), None);
        assert_eq!(parse_header("just text"), None);
        assert_eq!(parse_header("{\"type\": \"event\"}"), None);
        assert_eq!(parse_header(": 42"), None);
        assert_eq!(parse_header("Content-Length:"), None);
        assert_eq!(parse_header("Content Length: 42"), None);
    }

    #[test]
    fn summary_text_counts_requests() {
        assert_eq!(summary_text(42, 0), "DAP adapter (pid 42, 0 requests sent)");
        assert_eq!(summary_text(42, 1), "DAP adapter (pid 42, 1 request sent)");
        assert_eq!(summary_text(42, 3), "DAP adapter (pid 42, 3 requests sent)");
    }

    /// Fake adapter for the event-channel tests: after one request line it
    /// emits two framed events, then stays alive until the client kills it.
    #[cfg(windows)]
    const FAKE_EVENT_ADAPTER: &str = r#"
$stdin = [Console]::In
$stdout = [Console]::Out
$null = $stdin.ReadLine()
$events = @(
    '{"seq":1,"type":"event","event":"initialized"}',
    '{"seq":2,"type":"event","event":"stopped","body":{"reason":"breakpoint"}}'
)
foreach ($body in $events) {
    $bytes = [Text.Encoding]::UTF8.GetByteCount($body)
    $stdout.Write("Content-Length: $bytes`r`n`r`n$body")
    $stdout.Flush()
}
Start-Sleep -Seconds 60
"#;

    /// Unique scratch directory per test and process; `name` keeps tests that
    /// run in parallel apart.
    #[cfg(windows)]
    fn scratch(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir()
            .join("opencode-dapclient-tests")
            .join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    /// Write [`FAKE_EVENT_ADAPTER`] into `root` and return the hidden
    /// PowerShell command that runs it.
    #[cfg(windows)]
    fn event_adapter_command(root: &std::path::Path) -> Command {
        let script = root.join("fake_event_adapter.ps1");
        std::fs::write(&script, FAKE_EVENT_ADAPTER).unwrap();
        let mut command = Command::new("powershell");
        command.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ]);
        command.arg(script);
        command
    }

    #[cfg(windows)]
    #[test]
    fn start_with_events_streams_bodies_over_the_channel() {
        let root = scratch("streams");
        let (mut client, receiver) = DapClient::start_with_events(event_adapter_command(&root))
            .expect("event-mode adapter starts");

        // Event mode owns stdout in the reader thread: the blocking read API
        // is documented to fail instead of racing the thread for the pipe.
        let error = client.read_adapter_message().unwrap_err();
        assert!(error.contains("no stdout"), "{error}");

        // One request line wakes the fake adapter; its two events must arrive
        // on the channel with no read_adapter_message call.
        client.send("launch", "{}").unwrap();
        let timeout = std::time::Duration::from_secs(60);
        assert_eq!(
            receiver.recv_timeout(timeout).expect("first event body"),
            "{\"seq\":1,\"type\":\"event\",\"event\":\"initialized\"}"
        );
        assert_eq!(
            receiver.recv_timeout(timeout).expect("second event body"),
            "{\"seq\":2,\"type\":\"event\",\"event\":\"stopped\",\"body\":{\"reason\":\"breakpoint\"}}"
        );

        // kill joins the reader thread: the channel must be closed already
        // when it returns, so no thread is left behind.
        client.kill();
        assert!(matches!(
            receiver.recv_timeout(std::time::Duration::from_secs(10)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        ));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn dropping_the_event_client_closes_the_channel() {
        let root = scratch("drop");
        let (client, receiver) = DapClient::start_with_events(event_adapter_command(&root))
            .expect("event-mode adapter starts");
        drop(client);
        assert!(matches!(
            receiver.recv_timeout(std::time::Duration::from_secs(10)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Fake adapter that writes nothing and stays alive: the event reader is
    /// parked inside `read_message` until the client kills the child.
    #[cfg(windows)]
    const SILENT_EVENT_ADAPTER: &str = r#"
Start-Sleep -Seconds 120
"#;

    #[cfg(windows)]
    #[test]
    fn kill_while_the_reader_is_mid_read_returns_without_deadlock() {
        let root = scratch("kill-race");
        let script = root.join("silent_event_adapter.ps1");
        std::fs::write(&script, SILENT_EVENT_ADAPTER).unwrap();
        let mut command = Command::new("powershell");
        command.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ]);
        command.arg(&script);
        let (client, receiver) =
            DapClient::start_with_events(command).expect("event-mode adapter starts");

        // The adapter is silent, so after this pause the reader thread is
        // blocked reading the stdout pipe: exactly the mid-read state kill
        // has to break by terminating the child.
        std::thread::sleep(std::time::Duration::from_millis(300));

        let (done, finished) = std::sync::mpsc::channel();
        let killer = std::thread::spawn(move || {
            let mut client = client;
            let started = std::time::Instant::now();
            client.kill();
            let elapsed = started.elapsed();
            // Both must be no-ops: kill took the JoinHandle, so neither a
            // second kill nor Drop can join the reader thread again.
            client.kill();
            drop(client);
            let _ = done.send(elapsed);
        });
        let elapsed = finished
            .recv_timeout(std::time::Duration::from_secs(15))
            .expect("kill returned while the reader was mid-read (no deadlock)");
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "kill took {elapsed:?}"
        );
        killer.join().unwrap();

        // kill joined the reader: the event channel is already closed.
        assert!(matches!(
            receiver.recv_timeout(std::time::Duration::from_secs(10)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        ));

        let _ = std::fs::remove_dir_all(&root);
    }

    /// Batch adapter shaped like `flutter.bat`: `cmd.exe /c` runs the batch,
    /// which starts a PowerShell grandchild that inherits stdout (holding the
    /// event pipe open) and publishes its own PID before sleeping.
    #[cfg(windows)]
    const TREE_EVENT_ADAPTER: &str = "@echo off\r\npowershell -NoProfile -NonInteractive -Command \"$PID | Set-Content -Encoding ascii grandchild.pid; Start-Sleep -Seconds 120\"\r\n";

    /// Whether `pid` is currently listed by Windows.
    #[cfg(windows)]
    fn process_exists(pid: u32) -> bool {
        let mut command = Command::new("tasklist");
        command.args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]);
        crate::processext::hide_window(&mut command);
        command
            .output()
            .map(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .any(|line| line.contains(&format!("\"{pid}\"")))
            })
            .unwrap_or(false)
    }

    #[cfg(windows)]
    #[test]
    fn kill_stops_grandchild_holding_stdout_and_returns_bounded() {
        let root = scratch("kill-tree");
        let adapter = root.join("tree_adapter.bat");
        std::fs::write(&adapter, TREE_EVENT_ADAPTER).unwrap();
        let mut command = Command::new("cmd");
        // Full path: `cmd /c relative.bat` fails when
        // `NoDefaultCurrentDirectoryInExePath` is set in the environment.
        command
            .current_dir(&root)
            .args(["/c", &adapter.display().to_string()]);
        let (client, receiver) =
            DapClient::start_with_events(command).expect("batch adapter starts");
        // Wait until the grandchild is running and has published its PID.
        let pid_path = root.join("grandchild.pid");
        let deadline = Instant::now() + Duration::from_secs(30);
        let grandchild_pid = loop {
            if let Some(pid) = std::fs::read_to_string(&pid_path)
                .ok()
                .and_then(|text| text.trim().parse::<u32>().ok())
            {
                break pid;
            }
            assert!(
                Instant::now() < deadline,
                "grandchild did not publish its pid"
            );
            std::thread::sleep(Duration::from_millis(25));
        };
        assert!(
            process_exists(grandchild_pid),
            "grandchild {grandchild_pid} should be running before kill"
        );

        // Kill from another thread: without the process-tree kill, the
        // grandchild keeps stdout open, the reader never sees EOF and the
        // old unbounded join() never returns.
        let (done, finished) = std::sync::mpsc::channel();
        let killer = std::thread::spawn(move || {
            let mut client = client;
            let started = Instant::now();
            client.kill();
            let _ = done.send(started.elapsed());
        });
        let elapsed = match finished.recv_timeout(Duration::from_secs(15)) {
            Ok(elapsed) => elapsed,
            Err(error) => {
                // Clean up so a failed run does not leak the sleeping
                // grandchild for two minutes.
                let mut cleanup = Command::new("taskkill");
                cleanup.args(["/PID", &grandchild_pid.to_string(), "/T", "/F"]);
                crate::processext::hide_window(&mut cleanup);
                let _ = cleanup.output();
                panic!("kill hung on a grandchild holding stdout: {error}");
            }
        };
        assert!(
            elapsed < Duration::from_secs(5),
            "kill took {elapsed:?} with a grandchild holding stdout"
        );
        killer.join().unwrap();

        // The tree kill closed stdout, so the reader finished and the event
        // channel is already closed when kill returns.
        assert!(matches!(
            receiver.recv_timeout(Duration::from_secs(10)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        ));

        let deadline = Instant::now() + Duration::from_secs(5);
        while process_exists(grandchild_pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            !process_exists(grandchild_pid),
            "grandchild {grandchild_pid} survived kill"
        );
        drop(receiver);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Real-adapter check: `flutter debug-adapter` answers an `initialize`
    /// request. Ignored by default and opt-in through
    /// `RUST_STUDIO_REAL_FLUTTER=1`, like the other real-tool tests:
    ///
    /// ```text
    /// $env:RUST_STUDIO_REAL_FLUTTER='1'
    /// cargo test --locked --lib real_flutter_debug_adapter -- --ignored --nocapture
    /// ```
    #[cfg(windows)]
    #[ignore = "needs Flutter on PATH and RUST_STUDIO_REAL_FLUTTER=1; run with --ignored"]
    #[test]
    fn real_flutter_debug_adapter_answers_initialize() {
        // Fail fast with one readable line when the real environment is absent.
        if std::env::var("RUST_STUDIO_REAL_FLUTTER").as_deref() != Ok("1") {
            panic!("real_flutter_debug_adapter requires RUST_STUDIO_REAL_FLUTTER=1");
        }
        let command = crate::pluginlsp::command_for("flutter", &["debug-adapter".to_string()]);
        let mut client = DapClient::start(command)
            .expect("flutter debug-adapter starts (is the Flutter SDK on PATH?)");
        // Kill before asserting: a failed handshake must not leave the adapter
        // running.
        let response = client.initialize("dart");
        client.kill();
        let response = response.expect("the adapter answers initialize");
        println!("initialize response ({} bytes): {response}", response.len());

        // Only the DAP shape is asserted: the body is adapter-owned (it lists
        // the adapter's capabilities) and is never hardcoded here.
        let body = response.trim();
        assert!(!body.is_empty(), "the adapter answered with an empty body");
        assert!(
            body.starts_with('{') && body.ends_with('}'),
            "the answer is not a JSON object: {response}"
        );
        let compact: String = body
            .chars()
            .filter(|ch| !ch.is_ascii_whitespace())
            .collect();
        assert!(compact.contains("\"type\":\"response\""), "{response}");
        assert!(compact.contains("\"command\":\"initialize\""), "{response}");
        assert!(compact.contains("\"success\":true"), "{response}");
    }

    // `start`/`send`/`kill` need a real child process and a pipe: the ignored
    // real-adapter test covers them when a Flutter toolchain is available, and
    // the tests above cover the pure wire format (`build_frame`), the parser
    // (`read_message`, `parse_header`) and the summary text without spawning.
}
