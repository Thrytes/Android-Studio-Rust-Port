//! DAP session helpers for plugin debug adapters.
//!
//! [`crate::dapclient`] owns the adapter process and the message framing;
//! [`crate::dartdebug`] resolves the adapter and builds the launch request.
//! This module turns framed adapter messages into plain values the Studio can
//! apply to its debugger model, and builds the arguments of the requests a
//! session sends after launch (`setBreakpoints`, `configurationDone`,
//! `threads`, `stackTrace`, `scopes`, `variables`, stepping and teardown).
//!
//! Everything here is pure: it parses JSON text and builds JSON text and never
//! touches a process, so the protocol mapping is testable on its own.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// Most adapter messages handled in one UI poll. The rest stay queued for the
/// next frame so a busy adapter cannot stall the edit loop.
pub const MAX_EVENTS_PER_POLL: usize = 64;

/// One request sent to the adapter and not answered yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingDapRequest {
    /// Sequence number the request was sent with.
    pub seq: u32,
    /// DAP command such as `setBreakpoints` or `threads`.
    pub command: String,
    /// Source file for a `setBreakpoints` request, so the response can be
    /// written back to that file's breakpoints.
    pub path: Option<PathBuf>,
}

/// A framed adapter message the session acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    /// A response to a client request. `success` is false when the adapter
    /// rejected the request; `message` carries the adapter's explanation.
    Response {
        request_seq: u64,
        command: String,
        success: bool,
        message: Option<String>,
        /// The response `body` as JSON text (`{}` when absent).
        body: String,
    },
    /// An adapter event such as `initialized` or `stopped`.
    Event {
        event: String,
        /// The event `body` as JSON text (`{}` when absent).
        body: String,
    },
    /// A message the session does not handle (telemetry, reverse requests).
    Other,
}

/// Classify one adapter message body.
pub fn classify(body: &str) -> Result<Incoming, String> {
    let value: Value =
        serde_json::from_str(body).map_err(|error| format!("invalid DAP JSON: {error}"))?;
    match value.get("type").and_then(Value::as_str) {
        Some("response") => {
            let request_seq = value.get("request_seq").and_then(as_u64).unwrap_or(0);
            let command = value
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let success = value
                .get("success")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let message = value
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_string);
            let body = value
                .get("body")
                .map(Value::to_string)
                .unwrap_or_else(|| "{}".to_string());
            Ok(Incoming::Response {
                request_seq,
                command,
                success,
                message,
                body,
            })
        }
        Some("event") => {
            let event = value
                .get("event")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let body = value
                .get("body")
                .map(Value::to_string)
                .unwrap_or_else(|| "{}".to_string());
            Ok(Incoming::Event { event, body })
        }
        _ => Ok(Incoming::Other),
    }
}

fn parse_body(body: &str) -> Value {
    serde_json::from_str(body).unwrap_or(Value::Null)
}

fn as_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|number| u64::try_from(number).ok()))
        .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
}

/// A `stopped` event: the debuggee paused on `thread_id` (when given).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoppedEvent {
    pub thread_id: Option<u64>,
    pub reason: String,
    pub all_threads_stopped: bool,
}

/// Parse a `stopped` event body.
pub fn stopped_event(body: &str) -> StoppedEvent {
    let value = parse_body(body);
    StoppedEvent {
        thread_id: value.get("threadId").and_then(as_u64),
        reason: value
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("stopped")
            .to_string(),
        all_threads_stopped: value
            .get("allThreadsStopped")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

/// One thread row from a `threads` response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DapThread {
    pub id: u64,
    pub name: String,
}

/// Parse the body of a `threads` response.
pub fn threads(body: &str) -> Vec<DapThread> {
    let value = parse_body(body);
    value
        .get("threads")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let id = item.get("id").and_then(as_u64)?;
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    Some(DapThread { id, name })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One stack frame from a `stackTrace` response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DapFrame {
    pub id: u64,
    pub name: String,
    pub source_path: Option<String>,
    pub source_name: Option<String>,
    pub line: usize,
    pub column: Option<usize>,
}

/// Parse the body of a `stackTrace` response.
pub fn stack_frames(body: &str) -> Vec<DapFrame> {
    let value = parse_body(body);
    value
        .get("stackFrames")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let id = item.get("id").and_then(as_u64)?;
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let source = item.get("source");
                    let source_path = source
                        .and_then(|source| source.get("path"))
                        .and_then(Value::as_str)
                        .filter(|path| !path.trim().is_empty())
                        .map(str::to_string);
                    let source_name = source
                        .and_then(|source| source.get("name"))
                        .and_then(Value::as_str)
                        .filter(|name| !name.trim().is_empty())
                        .map(str::to_string);
                    let line = item
                        .get("line")
                        .and_then(as_u64)
                        .and_then(|line| usize::try_from(line).ok())
                        .unwrap_or(0);
                    let column = item
                        .get("column")
                        .and_then(as_u64)
                        .and_then(|column| usize::try_from(column).ok());
                    Some(DapFrame {
                        id,
                        name,
                        source_path,
                        source_name,
                        line,
                        column,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One scope row from a `scopes` response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DapScope {
    pub name: String,
    pub variables_reference: u64,
    pub expensive: bool,
}

/// Parse the body of a `scopes` response.
pub fn scopes(body: &str) -> Vec<DapScope> {
    let value = parse_body(body);
    value
        .get("scopes")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| {
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let variables_reference =
                        item.get("variablesReference").and_then(as_u64).unwrap_or(0);
                    let expensive = item
                        .get("expensive")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    DapScope {
                        name,
                        variables_reference,
                        expensive,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One variable row from a `variables` response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DapVariable {
    pub name: String,
    pub value: String,
}

/// Parse the body of a `variables` response.
pub fn variables(body: &str) -> Vec<DapVariable> {
    let value = parse_body(body);
    value
        .get("variables")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let name = item.get("name").and_then(Value::as_str)?.to_string();
                    let value = match item.get("value") {
                        Some(Value::String(text)) => text.clone(),
                        Some(other) if !other.is_null() => other.to_string(),
                        _ => String::new(),
                    };
                    Some(DapVariable { name, value })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One breakpoint result from a `setBreakpoints` response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DapBreakpointResult {
    pub verified: bool,
    pub line: Option<usize>,
    pub message: Option<String>,
}

/// Parse the body of a `setBreakpoints` response.
pub fn breakpoint_results(body: &str) -> Vec<DapBreakpointResult> {
    let value = parse_body(body);
    value
        .get("breakpoints")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| DapBreakpointResult {
                    verified: item
                        .get("verified")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    line: item
                        .get("line")
                        .and_then(as_u64)
                        .and_then(|line| usize::try_from(line).ok()),
                    message: item
                        .get("message")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The text of an `output` event body, when present.
pub fn output_text(body: &str) -> Option<String> {
    let value = parse_body(body);
    value
        .get("output")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// The exit code of an `exited` event body, when present.
pub fn exit_code(body: &str) -> Option<i64> {
    let value = parse_body(body);
    value.get("exitCode").and_then(Value::as_i64).or_else(|| {
        value
            .get("exitCode")
            .and_then(as_u64)
            .and_then(|n| i64::try_from(n).ok())
    })
}

/// Whether `path` is a source file of `language` (`.dart` for `dart`).
pub fn is_language_source(path: &Path, language: &str) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case(language))
}

/// The DAP language for a plugin run configuration.
///
/// A plugin contributes its own `[contributes.dap.<language>]` adapters. The
/// adapter for the configuration is chosen from the same plugin in this order:
/// a language equal to the run key, then `dart` for a Dart/Flutter plugin or
/// key, then the plugin's first DAP adapter. `None` when the plugin contributes
/// no debug adapter, so the configuration cannot be debugged.
pub fn language_for_run(
    plugin: &str,
    key: &str,
    registry: &crate::pluginregistry::Registry,
) -> Option<String> {
    let adapters: Vec<&crate::pluginregistry::ServerSpec> = registry
        .dap
        .iter()
        .filter(|adapter| adapter.plugin == plugin)
        .collect();
    if adapters.is_empty() {
        return None;
    }
    if let Some(exact) = adapters
        .iter()
        .find(|adapter| adapter.language.eq_ignore_ascii_case(key))
    {
        return Some(exact.language.clone());
    }
    let mentions_dart = |text: &str| {
        let lower = text.to_ascii_lowercase();
        lower.contains("dart") || lower.contains("flutter")
    };
    if mentions_dart(plugin) || mentions_dart(key) {
        if let Some(dart) = adapters
            .iter()
            .find(|adapter| adapter.language.eq_ignore_ascii_case("dart"))
        {
            return Some(dart.language.clone());
        }
    }
    Some(adapters[0].language.clone())
}

/// `setBreakpoints` arguments for one file: the normalized forward-slash path
/// and one entry per line, sorted and deduplicated by the caller.
pub fn set_breakpoints_arguments(path: &Path, lines: &[usize]) -> String {
    let path_text = path.to_string_lossy().replace('\\', "/");
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let points = lines
        .iter()
        .map(|line| format!("{{\"line\":{line}}}"))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"source\":{{\"name\":\"{}\",\"path\":\"{}\"}},\"breakpoints\":[{points}]}}",
        crate::dartdebug::escape_json(&name),
        crate::dartdebug::escape_json(&path_text)
    )
}

/// `continue` arguments for one thread.
pub fn continue_arguments(thread_id: u64) -> String {
    format!("{{\"threadId\":{thread_id}}}")
}

/// `next`, `stepIn` or `stepOut` arguments for one thread.
pub fn step_arguments(thread_id: u64) -> String {
    format!("{{\"threadId\":{thread_id}}}")
}

/// `pause` arguments for one thread.
pub fn pause_arguments(thread_id: u64) -> String {
    format!("{{\"threadId\":{thread_id}}}")
}

/// `stackTrace` arguments for one thread, bounded to a useful depth.
pub fn stack_trace_arguments(thread_id: u64) -> String {
    format!("{{\"threadId\":{thread_id},\"startFrame\":0,\"levels\":50}}")
}

/// `scopes` arguments for one frame.
pub fn scopes_arguments(frame_id: u64) -> String {
    format!("{{\"frameId\":{frame_id}}}")
}

/// `variables` arguments for one scope reference.
pub fn variables_arguments(reference: u64) -> String {
    format!("{{\"variablesReference\":{reference}}}")
}

/// `disconnect` arguments. The debuggee is terminated on purpose: Rust Studio
/// owns the adapter child and does not leave a launched app behind.
pub fn disconnect_arguments(terminate_debuggee: bool) -> String {
    format!("{{\"restart\":false,\"terminateDebuggee\":{terminate_debuggee}}}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pluginregistry::Registry;

    #[test]
    fn classify_reads_a_successful_response() {
        let message = classify(
            r#"{"seq":3,"type":"response","request_seq":2,"success":true,"command":"launch"}"#,
        )
        .unwrap();
        assert_eq!(
            message,
            Incoming::Response {
                request_seq: 2,
                command: "launch".to_string(),
                success: true,
                message: None,
                body: "{}".to_string(),
            }
        );
    }

    #[test]
    fn classify_keeps_a_rejection_message_and_body() {
        let message = classify(
            r#"{"type":"response","request_seq":7,"success":false,"command":"setBreakpoints","message":"bad path","body":{"breakpoints":[]}}"#,
        )
        .unwrap();
        match message {
            Incoming::Response {
                request_seq,
                command,
                success,
                message,
                body,
            } => {
                assert_eq!(request_seq, 7);
                assert_eq!(command, "setBreakpoints");
                assert!(!success);
                assert_eq!(message.as_deref(), Some("bad path"));
                assert!(body.contains("breakpoints"), "{body}");
            }
            other => panic!("expected response, got {other:?}"),
        }
    }

    #[test]
    fn classify_reads_an_event_and_ignores_other_messages() {
        let event =
            classify(r#"{"type":"event","event":"stopped","body":{"reason":"breakpoint"}}"#)
                .unwrap();
        match event {
            Incoming::Event { event, body } => {
                assert_eq!(event, "stopped");
                assert!(body.contains("breakpoint"), "{body}");
            }
            other => panic!("expected event, got {other:?}"),
        }
        assert_eq!(
            classify(r#"{"type":"request","command":"runInTerminal"}"#).unwrap(),
            Incoming::Other
        );
        assert!(classify("not json")
            .unwrap_err()
            .contains("invalid DAP JSON"));
    }

    #[test]
    fn stopped_event_reads_the_thread_and_reason() {
        let event = stopped_event(r#"{"reason":"step","threadId":4,"allThreadsStopped":true}"#);
        assert_eq!(event.thread_id, Some(4));
        assert_eq!(event.reason, "step");
        assert!(event.all_threads_stopped);
        let bare = stopped_event("{}");
        assert_eq!(bare.thread_id, None);
        assert_eq!(bare.reason, "stopped");
    }

    #[test]
    fn threads_and_frames_are_parsed_in_order() {
        let threads = threads(r#"{"threads":[{"id":1,"name":"main"},{"id":2,"name":"isolate"}]}"#);
        assert_eq!(threads.len(), 2);
        assert_eq!(threads[0].id, 1);
        assert_eq!(threads[1].name, "isolate");

        let frames = stack_frames(
            r#"{"stackFrames":[{"id":100,"name":"main","source":{"name":"main.dart","path":"C:/app/lib/main.dart"},"line":12,"column":3},{"id":101,"name":"_runApp","line":0}]}"#,
        );
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].id, 100);
        assert_eq!(
            frames[0].source_path.as_deref(),
            Some("C:/app/lib/main.dart")
        );
        assert_eq!(frames[0].line, 12);
        assert_eq!(frames[0].column, Some(3));
        assert_eq!(frames[1].source_path, None);
        assert_eq!(frames[1].line, 0);
    }

    #[test]
    fn scopes_variables_and_breakpoints_are_parsed() {
        let scopes = scopes(
            r#"{"scopes":[{"name":"Locals","variablesReference":1000,"expensive":false},{"name":"Globals","variablesReference":1001,"expensive":true}]}"#,
        );
        assert_eq!(scopes.len(), 2);
        assert_eq!(scopes[0].name, "Locals");
        assert_eq!(scopes[0].variables_reference, 1000);
        assert!(scopes[1].expensive);

        let variables = variables(
            r#"{"variables":[{"name":"count","value":"2"},{"name":"label","value":"hi"}]}"#,
        );
        assert_eq!(
            variables,
            vec![
                DapVariable {
                    name: "count".to_string(),
                    value: "2".to_string()
                },
                DapVariable {
                    name: "label".to_string(),
                    value: "hi".to_string()
                }
            ]
        );

        let results = breakpoint_results(
            r#"{"breakpoints":[{"verified":true,"line":12},{"verified":false,"message":"no code"}]}"#,
        );
        assert!(results[0].verified);
        assert_eq!(results[0].line, Some(12));
        assert!(!results[1].verified);
        assert_eq!(results[1].message.as_deref(), Some("no code"));
    }

    #[test]
    fn output_and_exit_events_are_read() {
        assert_eq!(
            output_text(r#"{"category":"stdout","output":"hello\n"}"#),
            Some("hello\n".to_string())
        );
        assert_eq!(output_text("{}"), None);
        assert_eq!(exit_code(r#"{"exitCode":3}"#), Some(3));
        assert_eq!(exit_code("{}"), None);
    }

    #[test]
    fn set_breakpoints_arguments_use_forward_slashes_and_sorted_lines() {
        let args = set_breakpoints_arguments(Path::new(r"C:\work\app\lib\main.dart"), &[12, 4]);
        assert_eq!(
            args,
            r#"{"source":{"name":"main.dart","path":"C:/work/app/lib/main.dart"},"breakpoints":[{"line":12},{"line":4}]}"#
        );
    }

    #[test]
    fn request_arguments_match_the_dap_shapes() {
        assert_eq!(continue_arguments(1), r#"{"threadId":1}"#);
        assert_eq!(step_arguments(2), r#"{"threadId":2}"#);
        assert_eq!(pause_arguments(3), r#"{"threadId":3}"#);
        assert_eq!(
            stack_trace_arguments(4),
            r#"{"threadId":4,"startFrame":0,"levels":50}"#
        );
        assert_eq!(scopes_arguments(100), r#"{"frameId":100}"#);
        assert_eq!(variables_arguments(1000), r#"{"variablesReference":1000}"#);
        assert_eq!(
            disconnect_arguments(true),
            r#"{"restart":false,"terminateDebuggee":true}"#
        );
    }

    #[test]
    fn is_language_source_matches_the_extension_case_insensitively() {
        assert!(is_language_source(Path::new("lib/main.dart"), "dart"));
        assert!(is_language_source(Path::new("lib/main.DART"), "dart"));
        assert!(!is_language_source(Path::new("lib/main.kt"), "dart"));
        assert!(!is_language_source(Path::new("lib/dart"), "dart"));
    }

    #[test]
    fn language_for_run_selects_the_dart_adapter_of_the_flutter_plugin() {
        let mut registry = Registry::new();
        registry.add_manifest(&crate::pluginmanifest::parse(
            "id = \"dart-flutter\"\napi = 305\n\
             [contributes.dap.dart]\ncommand = \"flutter\"\nargs = [\"debug-adapter\"]\n\
             [contributes.run.flutter]\nlabel = \"Flutter Run\"\ncommand = \"flutter run -d {device}\"\n",
        )
        .unwrap());
        assert_eq!(
            language_for_run("dart-flutter", "flutter", &registry).as_deref(),
            Some("dart")
        );
        assert_eq!(
            language_for_run("dart-flutter", "other", &registry).as_deref(),
            Some("dart")
        );
        assert_eq!(language_for_run("python-lsp", "python", &registry), None);
        assert_eq!(
            language_for_run("dart-flutter", "flutter", &Registry::new()),
            None
        );
    }
}
