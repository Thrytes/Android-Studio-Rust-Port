use dart_dap::{read_dap_message, write_dap_message};
use serde_json::{json, Value};
use std::io::BufReader;
use std::process::{Command, Stdio};

#[test]
fn stdio_server_pauses_at_breakpoint_inspects_locals_and_exits() {
    let dir = std::env::temp_dir().join(format!("dart_dap_stdio_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("sample.dart");
    std::fs::write(
        &program,
        "\
int add(int a, int b) {
  final sum = a + b;
  return sum;
}

void main() {
  final total = add(3, 4);
  print(total);
}
",
    )
    .unwrap();

    let bin = env!("CARGO_BIN_EXE_dart-rust-dap");
    let mut child = Command::new(bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn dart-rust-dap");

    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let read_until = |stdout: &mut BufReader<_>, mut pred: Box<dyn FnMut(&Value) -> bool>| -> Value {
        loop {
            let msg = read_dap_message(stdout)
                .expect("valid DAP frame")
                .expect("unexpected EOF");
            if pred(&msg) {
                return msg;
            }
        }
    };

    write_dap_message(
        &mut stdin,
        &json!({"seq": 1, "type": "request", "command": "initialize"}),
    );
    let init_evt = read_until(&mut stdout, Box::new(|m| m["event"] == "initialized"));
    assert_eq!(init_evt["type"], "event");

    write_dap_message(
        &mut stdin,
        &json!({
            "seq": 2,
            "type": "request",
            "command": "setBreakpoints",
            "arguments": {
                "source": {"path": program.to_string_lossy()},
                "breakpoints": [{"line": 3}]
            }
        }),
    );
    let bp_resp = read_until(&mut stdout, Box::new(|m| m["command"] == "setBreakpoints"));
    assert_eq!(bp_resp["body"]["breakpoints"][0]["verified"], true);

    write_dap_message(
        &mut stdin,
        &json!({
            "seq": 3,
            "type": "request",
            "command": "launch",
            "arguments": {"program": program.to_string_lossy()}
        }),
    );
    let launch_resp = read_until(&mut stdout, Box::new(|m| m["command"] == "launch"));
    assert_eq!(launch_resp["success"], true);

    write_dap_message(
        &mut stdin,
        &json!({"seq": 4, "type": "request", "command": "configurationDone"}),
    );
    let stopped = read_until(&mut stdout, Box::new(|m| m["event"] == "stopped"));
    assert_eq!(stopped["body"]["reason"], "breakpoint");

    write_dap_message(
        &mut stdin,
        &json!({"seq": 5, "type": "request", "command": "stackTrace", "arguments": {"threadId": 1}}),
    );
    let stack_resp = read_until(&mut stdout, Box::new(|m| m["command"] == "stackTrace"));
    assert_eq!(stack_resp["body"]["stackFrames"][0]["name"], "add");
    assert_eq!(stack_resp["body"]["stackFrames"][0]["line"], 3);
    let frame_id = stack_resp["body"]["stackFrames"][0]["id"].as_u64().unwrap();

    write_dap_message(
        &mut stdin,
        &json!({"seq": 6, "type": "request", "command": "variables", "arguments": {"variablesReference": frame_id}}),
    );
    let vars_resp = read_until(&mut stdout, Box::new(|m| m["command"] == "variables"));
    let vars = vars_resp["body"]["variables"].as_array().unwrap();
    assert!(
        vars.iter().any(|v| v["name"] == "sum" && v["value"] == "7"),
        "vars: {vars:?}"
    );

    write_dap_message(
        &mut stdin,
        &json!({"seq": 7, "type": "request", "command": "continue", "arguments": {"threadId": 1}}),
    );
    let mut saw_output = false;
    let mut saw_terminated = false;
    while !saw_terminated {
        let msg = read_dap_message(&mut stdout).unwrap().unwrap();
        if msg["event"] == "output" && msg["body"]["output"] == "7\n" {
            saw_output = true;
        }
        if msg["event"] == "terminated" {
            saw_terminated = true;
        }
    }
    assert!(saw_output, "expected stdout '7\\n' event");

    write_dap_message(
        &mut stdin,
        &json!({"seq": 8, "type": "request", "command": "disconnect"}),
    );
    let status = child.wait().expect("wait dart-rust-dap");
    assert!(status.success(), "exit status: {status}");
    let _ = std::fs::remove_dir_all(&dir);
}
