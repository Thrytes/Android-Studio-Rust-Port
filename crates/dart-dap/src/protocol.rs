//! DAP JSON-RPC-like Content-Length framed transport and request dispatcher.

use crate::controller::{BreakpointController, DebugSnapshot, FrameSnapshot};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::PathBuf;

const MAX_DAP_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Stateful DAP protocol session managing sequence numbers, capabilities,
/// breakpoints, and snapshot inspection.
pub struct DapSession {
    next_seq: u64,
    pub controller: BreakpointController,
    pub launched_program: Option<PathBuf>,
    pub stop_on_entry: bool,
    pub terminated: bool,
}

impl Default for DapSession {
    fn default() -> Self {
        Self::new()
    }
}

impl DapSession {
    pub fn new() -> Self {
        Self {
            next_seq: 1,
            controller: BreakpointController::new(),
            launched_program: None,
            stop_on_entry: false,
            terminated: false,
        }
    }

    fn alloc_seq(&mut self) -> u64 {
        let s = self.next_seq;
        self.next_seq += 1;
        s
    }

    /// Emit a DAP event message.
    pub fn emit_event(&mut self, out: &mut impl Write, event: &str, body: Value) {
        let seq = self.alloc_seq();
        write_dap_message(
            out,
            &json!({
                "seq": seq,
                "type": "event",
                "event": event,
                "body": body
            }),
        );
    }

    /// Emit a DAP `stopped` event from a VM pause snapshot.
    pub fn emit_stopped(&mut self, out: &mut impl Write, snapshot: DebugSnapshot) {
        let reason = snapshot.reason.clone();
        self.controller.last_snapshot = Some(snapshot);
        self.emit_event(
            out,
            "stopped",
            json!({
                "reason": reason,
                "threadId": 1,
                "allThreadsStopped": true
            }),
        );
    }

    fn reply(&mut self, out: &mut impl Write, req_seq: u64, command: &str, body: Value) {
        let seq = self.alloc_seq();
        write_dap_message(
            out,
            &json!({
                "seq": seq,
                "type": "response",
                "request_seq": req_seq,
                "success": true,
                "command": command,
                "body": body
            }),
        );
    }

    fn reply_error(&mut self, out: &mut impl Write, req_seq: u64, command: &str, message: &str) {
        let seq = self.alloc_seq();
        write_dap_message(
            out,
            &json!({
                "seq": seq,
                "type": "response",
                "request_seq": req_seq,
                "success": false,
                "command": command,
                "message": message
            }),
        );
    }

    /// Handle one DAP request message. Returns `true` when the session should terminate.
    pub fn handle_message(&mut self, msg: Value, out: &mut impl Write) -> bool {
        let req_seq = msg["seq"].as_u64().unwrap_or(0);
        let command = msg["command"].as_str().unwrap_or("");
        let args = &msg["arguments"];

        match command {
            "initialize" => {
                self.reply(
                    out,
                    req_seq,
                    "initialize",
                    json!({
                        "supportsConfigurationDoneRequest": true,
                        "supportsEvaluateForHovers": false,
                        "supportsStepBack": false,
                        "supportsTerminateRequest": true,
                        "supportsConditionalBreakpoints": false
                    }),
                );
                self.emit_event(out, "initialized", json!({}));
            }
            "launch" => {
                if let Some(prog) = args["program"].as_str() {
                    self.launched_program = Some(PathBuf::from(prog));
                    self.stop_on_entry = args["stopOnEntry"].as_bool().unwrap_or(false);
                    if self.stop_on_entry {
                        self.controller.request_pause();
                    }
                    self.reply(out, req_seq, "launch", json!({}));
                } else {
                    self.reply_error(out, req_seq, "launch", "Missing 'program' argument");
                }
            }
            "configurationDone" => {
                self.reply(out, req_seq, "configurationDone", json!({}));
            }
            "setBreakpoints" => {
                let path = PathBuf::from(args["source"]["path"].as_str().unwrap_or(""));
                let mut lines = Vec::new();
                let mut conds = Vec::new();
                if let Some(arr) = args["breakpoints"].as_array() {
                    for bp in arr {
                        if let Some(line) = bp["line"].as_u64() {
                            lines.push(line as u32);
                            conds.push(bp["condition"].as_str().map(str::to_string));
                        }
                    }
                }
                let set = self.controller.set_breakpoints(&path, &lines, &conds);
                let body_bps: Vec<Value> = set
                    .iter()
                    .map(|bp| {
                        json!({
                            "id": bp.id,
                            "verified": bp.verified,
                            "line": bp.line
                        })
                    })
                    .collect();
                self.reply(out, req_seq, "setBreakpoints", json!({"breakpoints": body_bps}));
            }
            "threads" => {
                self.reply(
                    out,
                    req_seq,
                    "threads",
                    json!({"threads": [{"id": 1, "name": "main"}]}),
                );
            }
            "stackTrace" => {
                let frames: Vec<Value> = self
                    .controller
                    .last_snapshot
                    .as_ref()
                    .map(|s| s.frames.iter().map(frame_to_json).collect())
                    .unwrap_or_default();
                let total = frames.len();
                self.reply(
                    out,
                    req_seq,
                    "stackTrace",
                    json!({"stackFrames": frames, "totalFrames": total}),
                );
            }
            "scopes" => {
                let frame_id = args["frameId"].as_u64().unwrap_or(1);
                self.reply(
                    out,
                    req_seq,
                    "scopes",
                    json!({
                        "scopes": [{
                            "name": "Locals",
                            "variablesReference": frame_id,
                            "expensive": false
                        }]
                    }),
                );
            }
            "variables" => {
                let var_ref = args["variablesReference"].as_u64().unwrap_or(0);
                let vars: Vec<Value> = self
                    .controller
                    .last_snapshot
                    .as_ref()
                    .and_then(|s| s.frames.iter().find(|f| f.id == var_ref))
                    .map(|f| {
                        f.locals
                            .iter()
                            .map(|v| {
                                json!({
                                    "name": v.name,
                                    "value": v.value,
                                    "type": v.type_name,
                                    "variablesReference": 0
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.reply(out, req_seq, "variables", json!({"variables": vars}));
            }
            "continue" => {
                self.controller.request_continue();
                self.reply(out, req_seq, "continue", json!({"allThreadsContinued": true}));
            }
            "pause" => {
                self.controller.request_pause();
                self.reply(out, req_seq, "pause", json!({}));
            }
            "next" => {
                let depth = self
                    .controller
                    .last_snapshot
                    .as_ref()
                    .map(|s| s.frames.len())
                    .unwrap_or(1);
                self.controller.request_step_over(depth);
                self.reply(out, req_seq, "next", json!({}));
            }
            "stepIn" => {
                self.controller.request_step_in();
                self.reply(out, req_seq, "stepIn", json!({}));
            }
            "stepOut" => {
                let depth = self
                    .controller
                    .last_snapshot
                    .as_ref()
                    .map(|s| s.frames.len())
                    .unwrap_or(1);
                self.controller.request_step_out(depth);
                self.reply(out, req_seq, "stepOut", json!({}));
            }
            "disconnect" | "terminate" => {
                self.controller.request_stop();
                self.terminated = true;
                self.reply(out, req_seq, command, json!({}));
                self.emit_event(out, "terminated", json!({}));
                return true;
            }
            other => {
                self.reply_error(out, req_seq, other, &format!("Unsupported DAP command: {other}"));
            }
        }
        false
    }
}

fn frame_to_json(frame: &FrameSnapshot) -> Value {
    let mut obj = json!({
        "id": frame.id,
        "name": frame.name,
        "line": frame.line,
        "column": frame.column
    });
    if let Some(ref p) = frame.source_path {
        obj["source"] = json!({"path": p.to_string_lossy()});
    }
    obj
}

/// Read one `Content-Length` framed DAP JSON message.
pub fn read_dap_message(reader: &mut impl BufRead) -> std::io::Result<Option<Value>> {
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
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "missing or oversized DAP Content-Length",
        )
    })?;
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// Write one `Content-Length` framed DAP JSON message.
pub fn write_dap_message(out: &mut impl Write, payload: &Value) {
    if let Ok(bytes) = serde_json::to_vec(payload) {
        let header = format!("Content-Length: {}\r\n\r\n", bytes.len());
        let _ = out.write_all(header.as_bytes());
        let _ = out.write_all(&bytes);
        let _ = out.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::VariableSnapshot;

    #[test]
    fn initialize_breakpoints_stack_variables_and_terminate() {
        let mut session = DapSession::new();
        let mut out = Vec::new();
        assert!(!session.handle_message(
            json!({"seq": 1, "type": "request", "command": "initialize"}),
            &mut out
        ));
        let mut cursor = std::io::Cursor::new(&out);
        let init_resp = read_dap_message(&mut cursor).unwrap().unwrap();
        assert_eq!(init_resp["success"], true);
        let init_evt = read_dap_message(&mut cursor).unwrap().unwrap();
        assert_eq!(init_evt["event"], "initialized");

        out.clear();
        session.handle_message(
            json!({
                "seq": 2,
                "type": "request",
                "command": "setBreakpoints",
                "arguments": {"source": {"path": "main.dart"}, "breakpoints": [{"line": 4}]}
            }),
            &mut out,
        );
        assert!(session.controller.has_breakpoint(std::path::Path::new("main.dart"), 4));

        // Simulate VM pause snapshot.
        out.clear();
        session.emit_stopped(
            &mut out,
            DebugSnapshot {
                reason: "breakpoint".to_string(),
                frames: vec![FrameSnapshot {
                    id: 1,
                    name: "main".to_string(),
                    source_path: Some(PathBuf::from("main.dart")),
                    line: 4,
                    column: 1,
                    locals: vec![VariableSnapshot {
                        name: "x".to_string(),
                        value: "42".to_string(),
                        type_name: "int".to_string(),
                    }],
                }],
            },
        );
        out.clear();
        session.handle_message(
            json!({"seq": 3, "type": "request", "command": "variables", "arguments": {"variablesReference": 1}}),
            &mut out,
        );
        let resp = read_dap_message(&mut std::io::Cursor::new(&out)).unwrap().unwrap();
        assert_eq!(resp["body"]["variables"][0]["name"], "x");
        assert_eq!(resp["body"]["variables"][0]["value"], "42");

        out.clear();
        assert!(session.handle_message(
            json!({"seq": 4, "type": "request", "command": "disconnect"}),
            &mut out
        ));
        assert!(session.terminated);
    }
}
