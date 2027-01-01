//! Standalone stdio Debug Adapter Protocol (DAP) server (`dart-rust-dap`).
//!
//! Launches a Dart program on the native `dart-vm` in a worker thread, honors
//! live breakpoints and stepping (`continue`, `next`, `stepIn`, `stepOut`,
//! `pause`), serves `threads`, `stackTrace`, `scopes`, and `variables` while
//! paused, streams program output via DAP `output` events, and exits cleanly
//! on `disconnect` / `terminate` or EOF.

use dart_dap::{
    read_dap_message, write_dap_message, BreakpointController, DebugSnapshot, FrameSnapshot,
    VariableSnapshot,
};
use dart_vm::{compile_source, DebugAction as VmAction, DebugFrame, DebugHook, Vm};
use serde_json::{json, Value};
use std::io::{self, BufReader, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

enum LoopEvent {
    ClientRequest(Value),
    ClientEof,
    VmPaused(DebugSnapshot),
    VmFinished {
        stdout: Vec<String>,
        error: Option<String>,
    },
}

enum VmControl {
    Resume,
    Stop,
}

struct InteractiveVmHook {
    program_path: PathBuf,
    controller: Arc<Mutex<BreakpointController>>,
    event_tx: Sender<LoopEvent>,
    control_rx: Receiver<VmControl>,
}

impl DebugHook for InteractiveVmHook {
    fn on_instruction(&mut self, line: u32, _func: &str, frames: &[DebugFrame]) -> VmAction {
        let pause_reason = {
            let Ok(mut ctrl) = self.controller.lock() else {
                return VmAction::Stop;
            };
            if matches!(ctrl.action(), dart_dap::DebugAction::Stop) {
                return VmAction::Stop;
            }
            ctrl.should_pause(&self.program_path, line, frames.len())
        };

        if let Some(reason) = pause_reason {
            let dap_frames: Vec<FrameSnapshot> = frames
                .iter()
                .enumerate()
                .map(|(idx, f)| FrameSnapshot {
                    id: (idx as u64) + 1,
                    name: f.function.clone(),
                    source_path: Some(self.program_path.clone()),
                    line: f.line,
                    column: 1,
                    locals: f
                        .locals
                        .iter()
                        .map(|(name, val)| VariableSnapshot {
                            name: name.clone(),
                            value: val.to_dart_string(),
                            type_name: val.type_name().to_string(),
                        })
                        .collect(),
                })
                .collect();
            let snapshot = DebugSnapshot {
                reason: reason.to_string(),
                frames: dap_frames,
            };
            if let Ok(mut ctrl) = self.controller.lock() {
                ctrl.last_snapshot = Some(snapshot.clone());
            }
            if self.event_tx.send(LoopEvent::VmPaused(snapshot)).is_err() {
                return VmAction::Stop;
            }
            return match self.control_rx.recv() {
                Ok(VmControl::Resume) => VmAction::Continue,
                Ok(VmControl::Stop) | Err(_) => VmAction::Stop,
            };
        }

        VmAction::Continue
    }
}

struct ServerState {
    next_seq: u64,
    controller: Arc<Mutex<BreakpointController>>,
    launched_program: Option<PathBuf>,
    stop_on_entry: bool,
    vm_started: bool,
    vm_paused: bool,
    vm_finished: bool,
    vm_control_tx: Option<Sender<VmControl>>,
    vm_handle: Option<thread::JoinHandle<()>>,
}

impl ServerState {
    fn new() -> Self {
        Self {
            next_seq: 1,
            controller: Arc::new(Mutex::new(BreakpointController::new())),
            launched_program: None,
            stop_on_entry: false,
            vm_started: false,
            vm_paused: false,
            vm_finished: false,
            vm_control_tx: None,
            vm_handle: None,
        }
    }

    fn alloc_seq(&mut self) -> u64 {
        let s = self.next_seq;
        self.next_seq += 1;
        s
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

    fn emit_event(&mut self, out: &mut impl Write, event: &str, body: Value) {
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

    fn spawn_vm(&mut self, event_tx: &Sender<LoopEvent>) -> Result<(), String> {
        let Some(program_path) = self.launched_program.clone() else {
            return Err("No program specified in launch request".to_string());
        };
        let source = std::fs::read_to_string(&program_path)
            .map_err(|e| format!("Failed to read '{}': {e}", program_path.display()))?;

        let (control_tx, control_rx) = mpsc::channel();
        self.vm_control_tx = Some(control_tx);
        self.vm_started = true;
        self.vm_finished = false;

        let controller = Arc::clone(&self.controller);
        let tx = event_tx.clone();
        let handle = thread::spawn(move || {
            let compiled = match compile_source(&source) {
                Ok(c) => c,
                Err(e) => {
                    let _ = tx.send(LoopEvent::VmFinished {
                        stdout: Vec::new(),
                        error: Some(format!("Compile error: {e:?}")),
                    });
                    return;
                }
            };
            let mut vm = Vm::new(compiled);
            vm.set_debug_hook(Box::new(InteractiveVmHook {
                program_path,
                controller,
                event_tx: tx.clone(),
                control_rx,
            }));
            let err = vm.run().err().map(|e| format!("{e:?}"));
            let _ = tx.send(LoopEvent::VmFinished {
                stdout: std::mem::take(&mut vm.stdout),
                error: err,
            });
        });
        self.vm_handle = Some(handle);
        Ok(())
    }

    fn resume_vm(&mut self) {
        if self.vm_paused {
            self.vm_paused = false;
            if let Some(ref tx) = self.vm_control_tx {
                let _ = tx.send(VmControl::Resume);
            }
        }
    }

    fn stop_vm(&mut self) {
        if let Ok(mut ctrl) = self.controller.lock() {
            ctrl.request_stop();
        }
        if let Some(ref tx) = self.vm_control_tx {
            let _ = tx.send(VmControl::Stop);
        }
        self.vm_paused = false;
    }

    fn handle_request(
        &mut self,
        msg: Value,
        out: &mut impl Write,
        event_tx: &Sender<LoopEvent>,
    ) -> bool {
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
                        if let Ok(mut ctrl) = self.controller.lock() {
                            ctrl.request_pause();
                        }
                    }
                    self.reply(out, req_seq, "launch", json!({}));
                } else {
                    self.reply_error(out, req_seq, "launch", "Missing 'program' argument");
                }
            }
            "configurationDone" => {
                self.reply(out, req_seq, "configurationDone", json!({}));
                if !self.vm_started && self.launched_program.is_some() {
                    if let Err(err) = self.spawn_vm(event_tx) {
                        self.emit_event(
                            out,
                            "output",
                            json!({"category": "stderr", "output": format!("{err}\n")}),
                        );
                        self.emit_event(out, "exited", json!({"exitCode": 1}));
                        self.emit_event(out, "terminated", json!({}));
                        self.vm_finished = true;
                    }
                }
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
                let body_bps: Vec<Value> = if let Ok(mut ctrl) = self.controller.lock() {
                    ctrl.set_breakpoints(&path, &lines, &conds)
                        .iter()
                        .map(|bp| {
                            json!({
                                "id": bp.id,
                                "verified": bp.verified,
                                "line": bp.line
                            })
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                self.reply(
                    out,
                    req_seq,
                    "setBreakpoints",
                    json!({"breakpoints": body_bps}),
                );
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
                    .lock()
                    .ok()
                    .and_then(|ctrl| ctrl.last_snapshot.clone())
                    .map(|snap| snap.frames.iter().map(frame_to_json).collect())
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
                    .lock()
                    .ok()
                    .and_then(|ctrl| ctrl.last_snapshot.clone())
                    .and_then(|snap| snap.frames.into_iter().find(|f| f.id == var_ref))
                    .map(|f| {
                        f.locals
                            .into_iter()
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
                if let Ok(mut ctrl) = self.controller.lock() {
                    ctrl.request_continue();
                }
                self.reply(
                    out,
                    req_seq,
                    "continue",
                    json!({"allThreadsContinued": true}),
                );
                self.resume_vm();
            }
            "pause" => {
                if let Ok(mut ctrl) = self.controller.lock() {
                    ctrl.request_pause();
                }
                self.reply(out, req_seq, "pause", json!({}));
            }
            "next" => {
                if let Ok(mut ctrl) = self.controller.lock() {
                    let depth = ctrl
                        .last_snapshot
                        .as_ref()
                        .map(|s| s.frames.len())
                        .unwrap_or(1);
                    ctrl.request_step_over(depth);
                }
                self.reply(out, req_seq, "next", json!({}));
                self.resume_vm();
            }
            "stepIn" => {
                if let Ok(mut ctrl) = self.controller.lock() {
                    ctrl.request_step_in();
                }
                self.reply(out, req_seq, "stepIn", json!({}));
                self.resume_vm();
            }
            "stepOut" => {
                if let Ok(mut ctrl) = self.controller.lock() {
                    let depth = ctrl
                        .last_snapshot
                        .as_ref()
                        .map(|s| s.frames.len())
                        .unwrap_or(1);
                    ctrl.request_step_out(depth);
                }
                self.reply(out, req_seq, "stepOut", json!({}));
                self.resume_vm();
            }
            "disconnect" | "terminate" => {
                self.stop_vm();
                self.reply(out, req_seq, command, json!({}));
                self.emit_event(out, "terminated", json!({}));
                return true;
            }
            other => {
                self.reply_error(
                    out,
                    req_seq,
                    other,
                    &format!("Unsupported DAP command: {other}"),
                );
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

fn main() {
    let (event_tx, event_rx) = mpsc::channel::<LoopEvent>();
    let stdin_tx = event_tx.clone();
    thread::spawn(move || {
        let stdin = io::stdin();
        let mut reader = BufReader::new(stdin.lock());
        loop {
            match read_dap_message(&mut reader) {
                Ok(Some(msg)) => {
                    if stdin_tx.send(LoopEvent::ClientRequest(msg)).is_err() {
                        break;
                    }
                }
                Ok(None) | Err(_) => {
                    let _ = stdin_tx.send(LoopEvent::ClientEof);
                    break;
                }
            }
        }
    });

    let stdout = io::stdout();
    let mut out = stdout.lock();
    let mut state = ServerState::new();

    while let Ok(evt) = event_rx.recv() {
        match evt {
            LoopEvent::ClientRequest(msg) => {
                if state.handle_request(msg, &mut out, &event_tx) {
                    break;
                }
            }
            LoopEvent::ClientEof => {
                state.stop_vm();
                break;
            }
            LoopEvent::VmPaused(snapshot) => {
                state.vm_paused = true;
                let reason = snapshot.reason;
                state.emit_event(
                    &mut out,
                    "stopped",
                    json!({
                        "reason": reason,
                        "threadId": 1,
                        "allThreadsStopped": true
                    }),
                );
            }
            LoopEvent::VmFinished { stdout: lines, error } => {
                state.vm_paused = false;
                state.vm_finished = true;
                for line in lines {
                    state.emit_event(
                        &mut out,
                        "output",
                        json!({"category": "stdout", "output": format!("{line}\n")}),
                    );
                }
                let exit_code = if let Some(err) = error {
                    state.emit_event(
                        &mut out,
                        "output",
                        json!({"category": "stderr", "output": format!("{err}\n")}),
                    );
                    1
                } else {
                    0
                };
                state.emit_event(&mut out, "exited", json!({"exitCode": exit_code}));
                state.emit_event(&mut out, "terminated", json!({}));
            }
        }
    }

    state.stop_vm();
    if let Some(handle) = state.vm_handle.take() {
        let _ = handle.join();
    }
}
