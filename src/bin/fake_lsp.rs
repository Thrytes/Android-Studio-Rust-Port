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
    let mut configuration = Value::Null;

    while let Some(message) = read_message(&mut reader) {
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let id = message.get("id").cloned();
        match method.as_str() {
            "initialize" => reply(
                &mut out,
                id,
                json!({"capabilities": {
                    "textDocumentSync": 1,
                    "definitionProvider": true,
                    "hoverProvider": true,
                    "referencesProvider": true,
                    "documentFormattingProvider": true
                }}),
            ),
            "initialized" => {}
            "textDocument/didOpen" => {
                let text_document = &message["params"]["textDocument"];
                let uri = text_document["uri"].as_str().unwrap_or("").to_string();
                let text = text_document["text"].as_str().unwrap_or("").to_string();
                let line = text
                    .lines()
                    .position(|line| line.contains("missing"))
                    .unwrap_or(0);
                texts.insert(uri.clone(), text);
                notify(
                    &mut out,
                    "textDocument/publishDiagnostics",
                    json!({
                        "uri": uri,
                        "diagnostics": [{
                            "range": {"start": {"line": line, "character": 4}, "end": {"line": line, "character": 11}},
                            "severity": 1,
                            "source": "fake-lsp",
                            "message": "unresolved reference: missing"
                        }]
                    }),
                );
            }
            "textDocument/didChange" => {
                let text_document = &message["params"]["textDocument"];
                let uri = text_document["uri"].as_str().unwrap_or("").to_string();
                if let Some(text) = message["params"]["contentChanges"][0]["text"].as_str() {
                    texts.insert(uri, text.to_string());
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
