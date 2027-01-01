//! Standalone JSON-RPC 2.0 over stdio Language Server Protocol server for Dart.
//!
//! Uses only `std` and `serde_json` so the `dart-rust-lsp` binary stays small,
//! fast to start, and completely independent from `egui`/`eframe`.

use dart_analysis::{
    AnalysisDiagnostic, CodeAction, CompletionItem, DocumentSymbol, Location, TextEdit, Workspace,
    WorkspaceEdit, WorkspaceSymbol,
};
use dart_syntax::position::Position;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

/// Server version reported in LSP `initialize` and `--version`.
pub const SERVER_VERSION: &str = "0.1.0";

/// Server name reported in LSP `initialize` and diagnostic `source` fields.
pub const SERVER_NAME: &str = "dart-rust-lsp";

/// Run the LSP server loop on stdin/stdout until `exit` or EOF.
/// Returns process exit code (0 after graceful `shutdown` + `exit`).
pub fn run_stdio() -> i32 {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();
    let mut server = Server::new();

    loop {
        match read_message(&mut reader) {
            Ok(Some(msg)) => {
                if server.handle_message(msg, &mut writer) {
                    return if server.shutdown_requested { 0 } else { 1 };
                }
            }
            Ok(None) => return if server.shutdown_requested { 0 } else { 0 },
            Err(_) => return 1,
        }
    }
}

/// JSON metadata describing the native Dart LSP plugin.
pub fn manifest_json() -> Value {
    json!({
        "id": "com.ruststudio.dart.native",
        "name": "Native Dart (Rust)",
        "version": SERVER_VERSION,
        "languageId": "dart",
        "extensions": [".dart"],
        "command": SERVER_NAME,
        "args": [],
        "supportLevel": "syntax+analysis+lsp",
        "description": "Original Rust-native Dart 3 lexer, error-recovering parser, incremental analyzer, formatter, and LSP server.",
        "capabilities": [
            "diagnostics",
            "completion",
            "hover",
            "definition",
            "references",
            "documentSymbol",
            "workspaceSymbol",
            "rename",
            "prepareRename",
            "signatureHelp",
            "codeAction",
            "formatting"
        ],
        "limitations": [
            "No Dart VM, compiler, or runtime execution yet (separate milestone).",
            "No Flutter rendering engine yet (separate milestone).",
            "Conservative literal type checking only; not full Dart sound type inference.",
            "No dart:* SDK source resolution without an external SDK."
        ]
    })
}

/// Stateful protocol handler (publicly testable with any `Write` sink).
pub struct Server {
    workspace: Workspace,
    shutdown_requested: bool,
}

impl Default for Server {
    fn default() -> Self {
        Self::new()
    }
}

impl Server {
    pub fn new() -> Self {
        Self {
            workspace: Workspace::new(None),
            shutdown_requested: false,
        }
    }

    /// Process a single JSON-RPC message; returns `true` when the loop should exit.
    pub fn handle_message(&mut self, msg: Value, out: &mut impl Write) -> bool {
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);

        if self.shutdown_requested && method != "exit" {
            if id.is_some() {
                send_error(out, id, -32600, "Server is shutting down".to_string());
            }
            return false;
        }

        match method {
            "initialize" => {
                let root = extract_root_path(&params);
                self.workspace = Workspace::new(root.clone());
                if let Some(root_path) = root.as_deref() {
                    let pkg_roots = load_package_config(root_path);
                    if !pkg_roots.is_empty() {
                        self.workspace.set_package_roots(pkg_roots);
                    }
                    self.workspace.index_root();
                }
                send_response(
                    out,
                    id,
                    json!({
                        "serverInfo": {
                            "name": SERVER_NAME,
                            "version": SERVER_VERSION
                        },
                        "capabilities": {
                            "textDocumentSync": {
                                "openClose": true,
                                "change": 2
                            },
                            "completionProvider": {
                                "resolveProvider": false,
                                "triggerCharacters": [".", "@", "$"]
                            },
                            "hoverProvider": true,
                            "definitionProvider": true,
                            "referencesProvider": true,
                            "documentSymbolProvider": true,
                            "workspaceSymbolProvider": true,
                            "renameProvider": {
                                "prepareProvider": true
                            },
                            "signatureHelpProvider": {
                                "triggerCharacters": ["(", ","]
                            },
                            "codeActionProvider": true,
                            "documentFormattingProvider": true
                        }
                    }),
                );
            }
            "initialized" => {}
            "shutdown" => {
                self.shutdown_requested = true;
                send_response(out, id, Value::Null);
            }
            "exit" => {
                return true;
            }
            "textDocument/didOpen" => {
                let td = &params["textDocument"];
                if let (Some(uri), Some(text)) = (td["uri"].as_str(), td["text"].as_str()) {
                    let version = td["version"].as_i64().unwrap_or(1) as i32;
                    let path = uri_to_path(uri);
                    let diags = self.workspace.did_open(&path, version, text.to_string());
                    publish_diagnostics(out, uri, &diags);
                }
            }
            "textDocument/didChange" => {
                let td = &params["textDocument"];
                if let Some(uri) = td["uri"].as_str() {
                    let version = td["version"].as_i64().unwrap_or(0) as i32;
                    let path = uri_to_path(uri);
                    let mut diags = None;
                    let mut batch_failed = false;
                    if let Some(changes) = params["contentChanges"].as_array() {
                        for change in changes {
                            if let Some(range) = change.get("range").filter(|r| r.is_object()) {
                                let (Some(start_obj), Some(end_obj)) = (
                                    range.get("start").filter(|v| v.is_object()),
                                    range.get("end").filter(|v| v.is_object()),
                                ) else {
                                    batch_failed = true;
                                    break;
                                };
                                let start = parse_pos(start_obj);
                                let end = parse_pos(end_obj);
                                let text = change["text"].as_str().unwrap_or("");
                                match self.workspace.apply_incremental_change(
                                    &path, version, start, end, text,
                                ) {
                                    Some(d) => diags = Some(d),
                                    None => {
                                        batch_failed = true;
                                        break;
                                    }
                                }
                            } else if let Some(full_text) = change["text"].as_str() {
                                diags = Some(self.workspace.did_change(
                                    &path,
                                    version,
                                    full_text.to_string(),
                                ));
                            }
                        }
                    }
                    if !batch_failed {
                        if let Some(diags) = diags {
                            publish_diagnostics(out, uri, &diags);
                        }
                    }
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = params["textDocument"]["uri"].as_str() {
                    let path = uri_to_path(uri);
                    self.workspace.did_close(&path);
                    publish_diagnostics(out, uri, &[]);
                }
            }
            "textDocument/completion" => {
                let result = extract_doc_pos(&params)
                    .map(|(path, pos)| {
                        let items: Vec<Value> = self
                            .workspace
                            .complete(&path, pos)
                            .iter()
                            .map(completion_to_json)
                            .collect();
                        json!({"isIncomplete": false, "items": items})
                    })
                    .unwrap_or(Value::Null);
                send_response(out, id, result);
            }
            "textDocument/hover" => {
                let result = extract_doc_pos(&params)
                    .and_then(|(path, pos)| self.workspace.hover(&path, pos))
                    .map(|h| {
                        json!({
                            "contents": {"kind": "markdown", "value": h.markdown},
                            "range": range_to_json(h.start, h.end)
                        })
                    })
                    .unwrap_or(Value::Null);
                send_response(out, id, result);
            }
            "textDocument/definition" => {
                let result = extract_doc_pos(&params)
                    .map(|(path, pos)| {
                        let locs: Vec<Value> = self
                            .workspace
                            .definition(&path, pos)
                            .iter()
                            .map(location_to_json)
                            .collect();
                        Value::Array(locs)
                    })
                    .unwrap_or_else(|| json!([]));
                send_response(out, id, result);
            }
            "textDocument/references" => {
                let include_decl = params["context"]["includeDeclaration"]
                    .as_bool()
                    .unwrap_or(true);
                let result = extract_doc_pos(&params)
                    .map(|(path, pos)| {
                        let locs: Vec<Value> = self
                            .workspace
                            .references(&path, pos, include_decl)
                            .iter()
                            .map(location_to_json)
                            .collect();
                        Value::Array(locs)
                    })
                    .unwrap_or_else(|| json!([]));
                send_response(out, id, result);
            }
            "textDocument/documentSymbol" => {
                let result = params["textDocument"]["uri"]
                    .as_str()
                    .map(|uri| {
                        let path = uri_to_path(uri);
                        let syms: Vec<Value> = self
                            .workspace
                            .document_symbols(&path)
                            .iter()
                            .map(doc_symbol_to_json)
                            .collect();
                        Value::Array(syms)
                    })
                    .unwrap_or_else(|| json!([]));
                send_response(out, id, result);
            }
            "workspace/symbol" => {
                let query = params["query"].as_str().unwrap_or("");
                let syms: Vec<Value> = self
                    .workspace
                    .workspace_symbols(query)
                    .iter()
                    .map(ws_symbol_to_json)
                    .collect();
                send_response(out, id, Value::Array(syms));
            }
            "textDocument/prepareRename" => {
                let result = extract_doc_pos(&params)
                    .and_then(|(path, pos)| self.workspace.prepare_rename(&path, pos))
                    .map(|(start, end, placeholder)| {
                        json!({
                            "range": range_to_json(start, end),
                            "placeholder": placeholder
                        })
                    })
                    .unwrap_or(Value::Null);
                send_response(out, id, result);
            }
            "textDocument/signatureHelp" => {
                let result = extract_doc_pos(&params)
                    .and_then(|(path, pos)| self.workspace.signature_help(&path, pos))
                    .map(|info| {
                        let params_json: Vec<Value> = info
                            .parameters
                            .iter()
                            .map(|p| json!({"label": p}))
                            .collect();
                        let mut sig = json!({
                            "label": info.label,
                            "parameters": params_json
                        });
                        if let Some(doc) = info.documentation {
                            sig["documentation"] = json!({"kind": "markdown", "value": doc});
                        }
                        json!({
                            "signatures": [sig],
                            "activeSignature": 0,
                            "activeParameter": info.active_parameter
                        })
                    })
                    .unwrap_or(Value::Null);
                send_response(out, id, result);
            }
            "workspace/didChangeWatchedFiles" => {
                // Handle FileChangeType (1=Created, 2=Changed, 3=Deleted) without touching open buffers.
                if let Some(changes) = params["changes"].as_array() {
                    for ch in changes {
                        let Some(uri) = ch["uri"].as_str() else {
                            continue;
                        };
                        let path = uri_to_path(uri);
                        let is_dart = path
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("dart"));
                        if !is_dart || self.workspace.is_open(&path) {
                            continue;
                        }
                        match ch["type"].as_u64().unwrap_or(2) {
                            1 | 2 => self.workspace.refresh_closed(&path),
                            3 => self.workspace.remove_doc(&path),
                            _ => {}
                        }
                    }
                }
            }
            "textDocument/rename" => {
                let new_name = params["newName"].as_str().unwrap_or("");
                let result = extract_doc_pos(&params)
                    .and_then(|(path, pos)| self.workspace.rename(&path, pos, new_name))
                    .map(|edit| workspace_edit_to_json(&edit))
                    .unwrap_or(Value::Null);
                send_response(out, id, result);
            }
            "textDocument/codeAction" => {
                let result = params["textDocument"]["uri"]
                    .as_str()
                    .map(|uri| {
                        let path = uri_to_path(uri);
                        let pos = if params.get("range").is_some() {
                            parse_pos(&params["range"]["start"])
                        } else {
                            parse_pos(&params["position"])
                        };
                        let actions: Vec<Value> = self
                            .workspace
                            .code_actions(&path, pos)
                            .iter()
                            .map(code_action_to_json)
                            .collect();
                        Value::Array(actions)
                    })
                    .unwrap_or_else(|| json!([]));
                send_response(out, id, result);
            }
            "textDocument/formatting" => {
                let opts = dart_syntax::formatter::FormatOptions {
                    indent_size: params["options"]["tabSize"].as_u64().unwrap_or(2) as usize,
                    insert_spaces: params["options"]["insertSpaces"].as_bool().unwrap_or(true),
                };
                let result = params["textDocument"]["uri"]
                    .as_str()
                    .map(|uri| {
                        let path = uri_to_path(uri);
                        let edits: Vec<Value> = self
                            .workspace
                            .format_with_options(&path, opts)
                            .iter()
                            .map(text_edit_to_json)
                            .collect();
                        Value::Array(edits)
                    })
                    .unwrap_or_else(|| json!([]));
                send_response(out, id, result);
            }
            _ => {
                if id.is_some() {
                    send_error(out, id, -32601, format!("Method not found: {method}"));
                }
            }
        }
        false
    }
}

// ------------------------------------------------------------------ JSON-RPC framing

/// Read one `Content-Length` framed JSON-RPC message.
pub fn read_message(reader: &mut impl BufRead) -> std::io::Result<Option<Value>> {
    let mut content_length: Option<usize> = None;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<usize>().ok();
            }
        }
    }
    let len = match content_length {
        Some(len) if len <= 64 * 1024 * 1024 => len,
        _ => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "missing or oversized Content-Length",
            ))
        }
    };
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    let val: Value = serde_json::from_slice(&body)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    Ok(Some(val))
}

fn write_message(out: &mut impl Write, payload: &Value) {
    if let Ok(bytes) = serde_json::to_vec(payload) {
        let header = format!("Content-Length: {}\r\n\r\n", bytes.len());
        let _ = out.write_all(header.as_bytes());
        let _ = out.write_all(&bytes);
        let _ = out.flush();
    }
}

fn send_response(out: &mut impl Write, id: Option<Value>, result: Value) {
    if let Some(id) = id {
        write_message(out, &json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }
}

fn send_error(out: &mut impl Write, id: Option<Value>, code: i64, message: String) {
    if let Some(id) = id {
        write_message(
            out,
            &json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}),
        );
    }
}

fn publish_diagnostics(out: &mut impl Write, uri: &str, diags: &[AnalysisDiagnostic]) {
    let arr: Vec<Value> = diags
        .iter()
        .map(|d| {
            json!({
                "range": range_to_json(d.start, d.end),
                "severity": d.severity as u64,
                "code": d.code,
                "source": SERVER_NAME,
                "message": d.message
            })
        })
        .collect();
    write_message(
        out,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": uri,
                "diagnostics": arr
            }
        }),
    );
}

// ------------------------------------------------------------------ Conversions

fn extract_root_path(params: &Value) -> Option<PathBuf> {
    if let Some(uri) = params["rootUri"].as_str() {
        return Some(uri_to_path(uri));
    }
    if let Some(uri) = params["workspaceFolders"][0]["uri"].as_str() {
        return Some(uri_to_path(uri));
    }
    params["rootPath"].as_str().map(PathBuf::from)
}

fn extract_doc_pos(params: &Value) -> Option<(PathBuf, Position)> {
    let uri = params["textDocument"]["uri"].as_str()?;
    let pos = parse_pos(&params["position"]);
    Some((uri_to_path(uri), pos))
}

fn parse_pos(val: &Value) -> Position {
    Position::new(
        val["line"].as_u64().unwrap_or(0) as u32,
        val["character"].as_u64().unwrap_or(0) as u32,
    )
}

fn pos_to_json(p: Position) -> Value {
    json!({"line": p.line, "character": p.character})
}

fn range_to_json(start: Position, end: Position) -> Value {
    json!({"start": pos_to_json(start), "end": pos_to_json(end)})
}

fn location_to_json(loc: &Location) -> Value {
    json!({
        "uri": path_to_uri(&loc.path),
        "range": range_to_json(loc.start, loc.end)
    })
}

fn completion_to_json(item: &CompletionItem) -> Value {
    let mut obj = json!({
        "label": item.label,
        "kind": item.kind as u64,
        "insertText": item.insert_text,
    });
    if let Some(detail) = &item.detail {
        obj["detail"] = Value::String(detail.clone());
    }
    if let Some(doc) = &item.documentation {
        obj["documentation"] = json!({"kind": "markdown", "value": doc});
    }
    obj
}

fn doc_symbol_to_json(sym: &DocumentSymbol) -> Value {
    let mut obj = json!({
        "name": sym.name,
        "kind": sym.kind as u64,
        "range": range_to_json(sym.start, sym.end),
        "selectionRange": range_to_json(sym.selection_start, sym.selection_end),
        "children": sym.children.iter().map(doc_symbol_to_json).collect::<Vec<_>>()
    });
    if let Some(detail) = &sym.detail {
        obj["detail"] = Value::String(detail.clone());
    }
    obj
}

fn ws_symbol_to_json(sym: &WorkspaceSymbol) -> Value {
    let mut obj = json!({
        "name": sym.name,
        "kind": sym.kind as u64,
        "location": location_to_json(&sym.location)
    });
    if let Some(c) = &sym.container {
        obj["containerName"] = Value::String(c.clone());
    }
    obj
}

fn text_edit_to_json(edit: &TextEdit) -> Value {
    json!({
        "range": range_to_json(edit.start, edit.end),
        "newText": edit.new_text
    })
}

fn workspace_edit_to_json(edit: &WorkspaceEdit) -> Value {
    let mut changes = serde_json::Map::new();
    for (path, edits) in &edit.changes {
        let uri = path_to_uri(path);
        let arr: Vec<Value> = edits.iter().map(text_edit_to_json).collect();
        changes.insert(uri, Value::Array(arr));
    }
    json!({"changes": changes})
}

fn code_action_to_json(action: &CodeAction) -> Value {
    json!({
        "title": action.title,
        "kind": action.kind,
        "edit": workspace_edit_to_json(&action.edit)
    })
}

/// Convert a `file://` URI into a local `PathBuf`, handling percent-encoding
/// and Windows drive-letter paths (`file:///C:/foo` or `file:///c%3A/foo`).
pub fn uri_to_path(uri: &str) -> PathBuf {
    let Some(rest) = uri.strip_prefix("file://") else {
        return PathBuf::from(uri);
    };
    let decoded = percent_decode(rest);
    #[cfg(windows)]
    {
        if decoded.starts_with('/') {
            let s = decoded.strip_prefix('/').unwrap_or(&decoded);
            if s.as_bytes().get(1) == Some(&b':') {
                return PathBuf::from(s.replace('/', "\\"));
            }
            return PathBuf::from(decoded.replace('/', "\\"));
        }
        // UNC authority: `file://server/share/path` -> `\\server\share\path`
        return PathBuf::from(format!(r"\\{}", decoded.replace('/', "\\")));
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(decoded)
    }
}

/// Convert a local path into a `file://` URI.
pub fn path_to_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    // Handle Windows extended-length UNC and local verbatim prefixes emitted by canonicalize().
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        let forward = percent_encode_path(&unc.replace('\\', "/"));
        return format!("file://{forward}");
    }
    let cleaned = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    if let Some(unc) = cleaned.strip_prefix(r"\\") {
        let forward = percent_encode_path(&unc.replace('\\', "/"));
        return format!("file://{forward}");
    }
    let forward = cleaned.replace('\\', "/");
    let encoded = percent_encode_path(&forward);
    if encoded.starts_with('/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode_path(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b':' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Parse `.dart_tool/package_config.json` (version 2) when present.
fn load_package_config(root: &Path) -> HashMap<String, PathBuf> {
    let mut map = HashMap::new();
    let config_path = root.join(".dart_tool").join("package_config.json");
    let Ok(bytes) = std::fs::read(&config_path) else {
        return map;
    };
    let Ok(val) = serde_json::from_slice::<Value>(&bytes) else {
        return map;
    };
    let config_dir = config_path.parent().unwrap_or(root);
    let Some(packages) = val["packages"].as_array() else {
        return map;
    };
    for pkg in packages {
        let Some(name) = pkg["name"].as_str() else {
            continue;
        };
        let Some(root_uri) = pkg["rootUri"].as_str() else {
            continue;
        };
        let pkg_uri = pkg["packageUri"].as_str().unwrap_or("lib/");
        let base = if root_uri.starts_with("file://") {
            uri_to_path(root_uri)
        } else {
            config_dir.join(root_uri)
        };
        let lib_dir = base.join(pkg_uri.trim_end_matches('/'));
        if lib_dir.is_dir() {
            map.insert(name.to_string(), lib_dir);
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_encoding_and_windows_paths() {
        let p = uri_to_path("file:///c%3A/my%20project/lib/main.dart");
        let s = p.to_string_lossy();
        assert!(s.contains("my project"), "{s}");
        assert!(s.contains("main.dart"), "{s}");
    }

    #[test]
    fn server_handles_initialize_and_shutdown() {
        let mut server = Server::new();
        let mut out = Vec::new();
        assert!(!server.handle_message(
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            &mut out
        ));
        let parsed = read_message(&mut std::io::Cursor::new(&out))
            .unwrap()
            .unwrap();
        assert_eq!(parsed["result"]["capabilities"]["hoverProvider"], true);
        assert_eq!(parsed["result"]["capabilities"]["textDocumentSync"]["change"], 2);

        out.clear();
        assert!(!server.handle_message(
            json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown"}),
            &mut out
        ));
        assert!(server.handle_message(json!({"jsonrpc": "2.0", "method": "exit"}), &mut out));
    }

    #[test]
    fn regression_post_shutdown_rejects_requests_and_range_null_replaces_doc() {
        let mut server = Server::new();
        let mut out = Vec::new();
        server.handle_message(
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            &mut out,
        );
        out.clear();

        // Open with version 0 (valid per LSP).
        let uri = "file:///C:/tmp/version_zero.dart";
        server.handle_message(
            json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": {"textDocument": {"uri": uri, "languageId": "dart", "version": 0, "text": "void old() {}\n"}}
            }),
            &mut out,
        );
        out.clear();

        // didChange with `"range": null` must do full replacement, not prepend at (0,0).
        server.handle_message(
            json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didChange",
                "params": {
                    "textDocument": {"uri": uri, "version": 1},
                    "contentChanges": [{"range": null, "text": "void fresh() {}\n"}]
                }
            }),
            &mut out,
        );
        assert_eq!(server.workspace.text(&uri_to_path(uri)), Some("void fresh() {}\n"));

        // Requests after shutdown return JSON-RPC -32600.
        out.clear();
        server.handle_message(json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown"}), &mut out);
        out.clear();
        server.handle_message(
            json!({"jsonrpc": "2.0", "id": 3, "method": "textDocument/hover", "params": {}}),
            &mut out,
        );
        let parsed = read_message(&mut std::io::Cursor::new(&out))
            .unwrap()
            .unwrap();
        assert_eq!(parsed["error"]["code"], -32600, "{parsed}");
    }

    #[test]
    fn regression_watched_files_respects_open_version_zero() {
        let dir = std::env::temp_dir().join(format!("dart-watch-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("open.dart");
        std::fs::write(&file, "void onDisk() {}\n").unwrap();
        let uri = path_to_uri(&file);

        let mut server = Server::new();
        let mut out = Vec::new();
        server.handle_message(
            json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": {"textDocument": {"uri": uri, "languageId": "dart", "version": 0, "text": "void inMemory() {}\n"}}
            }),
            &mut out,
        );
        server.handle_message(
            json!({
                "jsonrpc": "2.0",
                "method": "workspace/didChangeWatchedFiles",
                "params": {"changes": [{"uri": uri, "type": 2}]}
            }),
            &mut out,
        );
        // Open doc at version 0 must keep its in-memory text.
        assert_eq!(server.workspace.text(&file), Some("void inMemory() {}\n"));
        assert!(server.workspace.is_open(&file));

        // Deletion event on an open doc must not evict it either.
        server.handle_message(
            json!({
                "jsonrpc": "2.0",
                "method": "workspace/didChangeWatchedFiles",
                "params": {"changes": [{"uri": uri, "type": 3}]}
            }),
            &mut out,
        );
        assert!(server.workspace.is_open(&file));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn regression_unc_uri_roundtrip() {
        let p = PathBuf::from(r"\\?\UNC\server\share\proj\main.dart");
        let uri = path_to_uri(&p);
        assert_eq!(uri, "file://server/share/proj/main.dart");
        assert_eq!(uri_to_path(&uri), PathBuf::from(r"\\server\share\proj\main.dart"));
    }
}
