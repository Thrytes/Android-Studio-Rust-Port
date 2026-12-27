//! Test stand-in for `kotlin-lsp`: just enough LSP over stdio to exercise the
//! client without a JVM. It answers initialize, publishes one diagnostic per
//! opened document, and answers hover, references, definition and formatting
//! requests from the text it has been sent.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};

fn main() {
    let stdin = std::io::stdin();
    let mut reader = BufReader::new(stdin.lock());
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut texts: HashMap<String, String> = HashMap::new();
    let mut versions: HashMap<String, i64> = HashMap::new();
    let mut configuration = Value::Null;
    // Last `textDocument/rangeFormatting` range, readable back by a test.
    let mut last_range = Value::Null;
    // Optional artificial delay for cancellation tests. Read once at startup so
    // changing the parent environment later does not affect a running server.
    let initialize_delay_ms = std::env::var("RUSTUDIO_FAKE_LSP_INIT_DELAY_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);

    while let Some(message) = read_message(&mut reader) {
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let id = message.get("id").cloned();
        match method.as_str() {
            "initialize" => {
                if initialize_delay_ms > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(initialize_delay_ms));
                }
                reply(
                    &mut out,
                    id,
                    json!({"capabilities": {
                        "textDocumentSync": 1,
                        "definitionProvider": true,
                        "hoverProvider": true,
                        "referencesProvider": true,
                        "documentFormattingProvider": true,
                        "rangeFormattingProvider": true
                    }}),
                )
            }
            "initialized" => {}
            "textDocument/didOpen" => {
                let text_document = &message["params"]["textDocument"];
                let uri = text_document["uri"].as_str().unwrap_or("").to_string();
                let text = text_document["text"].as_str().unwrap_or("").to_string();
                let version = text_document["version"].as_i64().unwrap_or(1);
                texts.insert(uri.clone(), text.clone());
                versions.insert(uri.clone(), version);
                publish_diagnostics(&mut out, &uri, &text, Some(version));
            }
            "textDocument/didChange" => {
                let text_document = &message["params"]["textDocument"];
                let uri = text_document["uri"].as_str().unwrap_or("").to_string();
                if let Some(text) = message["params"]["contentChanges"][0]["text"].as_str() {
                    let version = text_document["version"]
                        .as_i64()
                        .or_else(|| versions.get(&uri).map(|v| v + 1))
                        .unwrap_or(1);
                    texts.insert(uri.clone(), text.to_string());
                    versions.insert(uri.clone(), version);
                    // Republish after every change: a fixed document clears
                    // its old diagnostics, like a real server.
                    publish_diagnostics(&mut out, &uri, text, Some(version));
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = message["params"]["textDocument"]["uri"].as_str() {
                    texts.remove(uri);
                }
            }
            "textDocument/hover" => {
                let uri = message["params"]["textDocument"]["uri"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                let first_line = texts
                    .get(&uri)
                    .and_then(|text| text.lines().next())
                    .unwrap_or("")
                    .to_string();
                reply(
                    &mut out,
                    id,
                    json!({"contents": {"kind": "markdown", "value": format!("hover: {first_line}")}}),
                );
            }
            "textDocument/references" => {
                let uri = message["params"]["textDocument"]["uri"].clone();
                reply(
                    &mut out,
                    id,
                    json!([{"uri": uri, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}}}]),
                );
            }
            "textDocument/formatting" => {
                let uri = message["params"]["textDocument"]["uri"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                let first_line = texts
                    .get(&uri)
                    .and_then(|text| text.split('\n').next())
                    .unwrap_or("")
                    .to_string();
                let formatted = first_line.replace("  ", " ");
                if formatted == first_line {
                    reply(&mut out, id, json!([]));
                } else {
                    let width: usize = first_line.chars().map(char::len_utf16).sum();
                    reply(
                        &mut out,
                        id,
                        json!([{
                            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": width}},
                            "newText": formatted
                        }]),
                    );
                }
            }
            "textDocument/completion" => {
                reply(
                    &mut out,
                    id,
                    json!({"isIncomplete": false, "items": [
                        {"label": "missing", "kind": 3, "detail": "fun missing()"},
                        {"label": "main", "kind": 3, "insertText": "main()"}
                    ]}),
                );
            }
            "textDocument/rangeFormatting" => {
                let uri = message["params"]["textDocument"]["uri"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                let range = message["params"]["range"].clone();
                last_range = range.clone();
                let line = range["start"]["line"].as_u64().unwrap_or(0) as usize;
                let first_line = texts
                    .get(&uri)
                    .and_then(|text| text.lines().nth(line))
                    .unwrap_or("");
                let width: usize = first_line.chars().map(char::len_utf16).sum();
                // One edit: the first line of the requested range, indented.
                reply(
                    &mut out,
                    id,
                    json!([{
                        "range": {"start": {"line": line, "character": 0}, "end": {"line": line, "character": width}},
                        "newText": format!("    {first_line}")
                    }]),
                );
            }
            "rustStudio/lastRangeFormatting" => reply(&mut out, id, last_range.clone()),
            "textDocument/codeAction" => {
                let uri = message["params"]["textDocument"]["uri"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                reply(
                    &mut out,
                    id,
                    json!([{
                        "title": "Replace with main()",
                        "kind": "quickfix",
                        "edit": {"changes": {uri: [{
                            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}},
                            "newText": "main"
                        }]}}
                    }]),
                );
            }
            "workspace/executeCommand" => reply(&mut out, id, Value::Null),
            // Remember the last settings push so a test can read it back.
            "workspace/didChangeConfiguration" => {
                configuration = message["params"]["settings"].clone();
            }
            "rustStudio/configuration" => reply(&mut out, id, configuration.clone()),
            "textDocument/signatureHelp" => {
                reply(
                    &mut out,
                    id,
                    json!({
                        "signatures": [
                            {"label": "fun missing(count: Int)", "parameters": [{"label": "count: Int"}]},
                            {"label": "fun missing(count: Int, label: String)"}
                        ],
                        "activeSignature": 0,
                        "activeParameter": 0
                    }),
                );
            }
            "textDocument/documentSymbol" => {
                reply(
                    &mut out,
                    id,
                    json!([
                        {"name": "Sample", "kind": 5,
                         "range": {"start": {"line": 0, "character": 0}, "end": {"line": 2, "character": 1}},
                         "selectionRange": {"start": {"line": 0, "character": 6}, "end": {"line": 0, "character": 12}},
                         "children": [
                            {"name": "main()", "kind": 12,
                             "range": {"start": {"line": 1, "character": 4}, "end": {"line": 1, "character": 16}},
                             "selectionRange": {"start": {"line": 1, "character": 8}, "end": {"line": 1, "character": 14}}}
                         ]}
                    ]),
                );
            }
            "workspace/symbol" => {
                let query = message["params"]["query"].as_str().unwrap_or("");
                let uri = texts.keys().next().cloned().unwrap_or_default();
                reply(
                    &mut out,
                    id,
                    json!([{"name": format!("{query}Symbol"), "kind": 12,
                            "location": {"uri": uri, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 4}}}}]),
                );
            }
            "textDocument/rename" => {
                let uri = message["params"]["textDocument"]["uri"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                let new_name = message["params"]["newName"].as_str().unwrap_or("");
                reply(
                    &mut out,
                    id,
                    json!({"changes": {uri: [{
                        "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}},
                        "newText": new_name
                    }]}}),
                );
            }
            "textDocument/definition" => {
                let uri = message["params"]["textDocument"]["uri"].clone();
                reply(
                    &mut out,
                    id,
                    json!({"uri": uri, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}}}),
                );
            }
            "shutdown" => reply(&mut out, id, Value::Null),
            "exit" => break,
            // Test hooks: die mid-request, and answer only after a delay so a
            // client can time out while the reply is still in flight.
            "rustStudio/crash" => std::process::exit(0),
            // Test hook: publish a diagnostic list for an explicit document
            // version so a client can prove stale publishes are ignored.
            "rustStudio/publishVersioned" => {
                let params = &message["params"];
                let uri = params["uri"].as_str().unwrap_or("").to_string();
                let version = params["version"].as_i64();
                let message_text = params["message"].as_str();
                let diagnostics = match message_text {
                    Some(text) => json!([{
                        "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}},
                        "severity": 1,
                        "source": "fake-lsp",
                        "message": text
                    }]),
                    None => json!([]),
                };
                let mut published = json!({"uri": uri, "diagnostics": diagnostics});
                if let Some(version) = version {
                    published["version"] = json!(version);
                }
                notify(&mut out, "textDocument/publishDiagnostics", published);
                reply(&mut out, id, Value::Null);
            }
            "rustStudio/echoAfter" => {
                let delay = message["params"]["delayMs"].as_u64().unwrap_or(0);
                std::thread::sleep(std::time::Duration::from_millis(delay));
                reply(&mut out, id, message["params"]["value"].clone());
            }
            _ => {
                if let Some(id) = id {
                    reply(&mut out, Some(id), Value::Null);
                }
            }
        }
    }
}

fn reply(out: &mut impl Write, id: Option<Value>, result: Value) {
    let Some(id) = id else { return };
    write_message(out, &json!({"jsonrpc": "2.0", "id": id, "result": result}));
}

fn notify(out: &mut impl Write, method: &str, params: Value) {
    write_message(
        out,
        &json!({"jsonrpc": "2.0", "method": method, "params": params}),
    );
}

/// One diagnostic while the text still has `missing`, none once it is fixed.
fn publish_diagnostics(out: &mut impl Write, uri: &str, text: &str, version: Option<i64>) {
    let diagnostics = if text.contains("missing") {
        let line = text
            .lines()
            .position(|line| line.contains("missing"))
            .unwrap_or(0);
        json!([{
            "range": {"start": {"line": line, "character": 4}, "end": {"line": line, "character": 11}},
            "severity": 1,
            "source": "fake-lsp",
            "message": "unresolved reference: missing"
        }])
    } else {
        json!([])
    };
    let mut params = json!({"uri": uri, "diagnostics": diagnostics});
    if let Some(version) = version {
        params["version"] = json!(version);
    }
    notify(out, "textDocument/publishDiagnostics", params);
}

fn write_message(out: &mut impl Write, message: &Value) {
    let body = serde_json::to_vec(message).unwrap();
    let _ = write!(out, "Content-Length: {}\r\n\r\n", body.len());
    let _ = out.write_all(&body);
    let _ = out.flush();
}

fn read_message(reader: &mut impl BufRead) -> Option<Value> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length:") {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let mut body = vec![0u8; length?];
    std::io::Read::read_exact(reader, &mut body).ok()?;
    serde_json::from_slice(&body).ok()
}
