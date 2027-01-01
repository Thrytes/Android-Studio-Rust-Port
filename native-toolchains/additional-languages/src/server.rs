//! Shared headless LSP server for all additional language profiles.

use crate::engine;
use crate::languages::{detect, find_by_id, LanguageConfig};
use crate::protocol::*;
use crate::types::{apply_change, position_to_byte, Position, Range, Symbol};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};

const MAX_DOCUMENTS: usize = 256;
const MAX_DOCUMENT_BYTES: usize = 8 * 1024 * 1024;

struct Document {
    text: String,
    version: i64,
    language: &'static LanguageConfig,
    symbols: Vec<Symbol>,
}

#[derive(Default)]
pub struct LanguageServer {
    docs: BTreeMap<String, Document>,
    root_uri: Option<String>,
    shutdown_requested: bool,
    exit_requested: bool,
}

fn project_prefix(uri: &str) -> &str {
    // Isolate distinct roots under common workspace layouts (e.g. file:///proj_a/... vs file:///proj_b/...).
    // Files directly at `file:///foo.py` share the root `"file:///"`.
    let stripped = uri.strip_prefix("file:///").unwrap_or(uri);
    if let Some((first, _)) = stripped.split_once('/') {
        &uri[..uri.len() - stripped.len() + first.len()]
    } else {
        "file:///"
    }
}

fn same_project(root_uri: Option<&str>, active_uri: &str, other_uri: &str) -> bool {
    if let Some(root) = root_uri {
        let r = root.trim_end_matches('/');
        if active_uri.starts_with(r) {
            return other_uri.starts_with(r);
        }
    }
    project_prefix(active_uri) == project_prefix(other_uri)
}

impl LanguageServer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn exit_requested(&self) -> bool {
        self.exit_requested
    }

    fn update(&mut self, method: &str, params: &Value) -> Option<Value> {
        let td = &params["textDocument"];
        let uri = td["uri"].as_str()?;
        match method {
            "textDocument/didOpen" => {
                let language = td["languageId"]
                    .as_str()
                    .and_then(find_by_id)
                    .or_else(|| detect(&decode_uri(uri)?))?;
                let version = td["version"].as_i64()?;
                let text = td["text"].as_str()?;
                if text.len() > MAX_DOCUMENT_BYTES {
                    return None;
                }
                if let Some(existing) = self.docs.get(uri) {
                    if version <= existing.version {
                        return None;
                    }
                } else if self.docs.len() >= MAX_DOCUMENTS {
                    return None;
                }
                let syms = engine::symbols(language, text);
                self.docs.insert(
                    uri.to_string(),
                    Document {
                        text: text.to_string(),
                        version,
                        language,
                        symbols: syms,
                    },
                );
            }
            "textDocument/didChange" => {
                let doc = self.docs.get_mut(uri)?;
                let version = td["version"].as_i64()?;
                if version <= doc.version {
                    return None;
                }
                let mut text = doc.text.clone();
                for edit in params["contentChanges"].as_array()? {
                    let replacement = edit["text"].as_str()?;
                    let range = match edit.get("range") {
                        Some(value) => Some(serde_json::from_value::<Range>(value.clone()).ok()?),
                        None => None,
                    };
                    text = apply_change(&text, range, replacement)?;
                }
                doc.symbols = engine::symbols(doc.language, &text);
                doc.text = text;
                doc.version = version;
            }
            "textDocument/didClose" => {
                self.docs.remove(uri)?;
                return Some(notify(
                    "textDocument/publishDiagnostics",
                    json!({"uri": uri, "diagnostics": []}),
                ));
            }
            _ => return None,
        }
        let doc = self.docs.get(uri)?;
        let diagnostics: Vec<Value> = engine::diagnostics(doc.language, &doc.text)
            .into_iter()
            .map(|d| {
                json!({
                    "range": d.range,
                    "severity": d.severity,
                    "message": d.message,
                    "source": d.source.unwrap_or_else(|| "rstudio-lang-lsp".to_string())
                })
            })
            .collect();
        Some(notify(
            "textDocument/publishDiagnostics",
            json!({
                "uri": uri,
                "version": doc.version,
                "diagnostics": diagnostics
            }),
        ))
    }

    fn request(&mut self, id: &Value, method: &str, params: &Value) -> Option<Value> {
        match method {
            "initialize" => {
                if let Some(root) = params["rootUri"].as_str() {
                    if !root.is_empty() {
                        self.root_uri = Some(root.to_string());
                    }
                }
                return Some(result(
                    id,
                    json!({
                        "capabilities": {
                            "textDocumentSync": 2,
                            "documentSymbolProvider": true,
                            "completionProvider": {"triggerCharacters": [".", ":", "/", " "]},
                            "hoverProvider": true,
                            "definitionProvider": true,
                            "referencesProvider": true,
                            "renameProvider": {"prepareProvider": true},
                            "codeActionProvider": true,
                            "documentFormattingProvider": true,
                            "workspaceSymbolProvider": true
                        },
                        "serverInfo": {"name": "rstudio-lang-lsp", "version": env!("CARGO_PKG_VERSION")}
                    }),
                ))
            }
            "shutdown" => {
                self.shutdown_requested = true;
                return Some(result(id, Value::Null));
            }
            "textDocument/documentSymbol"
            | "textDocument/formatting"
            | "textDocument/hover"
            | "textDocument/completion"
            | "textDocument/definition"
            | "textDocument/references"
            | "textDocument/prepareRename"
            | "textDocument/rename"
            | "textDocument/codeAction" => {}
            "workspace/symbol" => {
                let query = params["query"].as_str().unwrap_or("").to_lowercase();
                let mut items = Vec::new();
                for (uri, doc) in &self.docs {
                    for symbol in &doc.symbols {
                        if query.is_empty() || symbol.name.to_lowercase().contains(&query) {
                            items.push(json!({
                                "name": symbol.name,
                                "kind": symbol.kind,
                                "location": {"uri": uri, "range": symbol.range}
                            }));
                            if items.len() >= 200 {
                                return Some(result(id, Value::Array(items)));
                            }
                        }
                    }
                }
                return Some(result(id, Value::Array(items)));
            }
            _ => return Some(error(id, -32601, "Unknown method")),
        }

        let uri = params["textDocument"]["uri"].as_str()?;
        let doc = self.docs.get(uri)?;
        let text = &doc.text;
        let language = doc.language;
        let location = |range: Range| json!({"uri": uri, "range": range});
        let answer = match method {
            "textDocument/documentSymbol" => {
                let symbols: Vec<Value> = doc
                    .symbols
                    .iter()
                    .map(|symbol| {
                        json!({
                            "name": symbol.name,
                            "kind": symbol.kind,
                            "range": symbol.range,
                            "selectionRange": symbol.range
                        })
                    })
                    .collect();
                Value::Array(symbols)
            }
            "textDocument/formatting" => {
                let tab_size = params["options"]["tabSize"].as_u64().unwrap_or(4) as usize;
                let tab_significant = matches!(language.id, "makefile" | "go" | "csv");
                let insert_spaces = !tab_significant
                    && params["options"]["insertSpaces"].as_bool().unwrap_or(false);
                match engine::format_with_options(text, tab_size, insert_spaces) {
                    Ok(new_text) if new_text != *text => {
                        let range = crate::types::byte_range_to_range(text, 0, text.len());
                        json!([{"range": range, "newText": new_text}])
                    }
                    _ => json!([]),
                }
            }
            "textDocument/codeAction" => {
                let full_range = crate::types::byte_range_to_range(text, 0, text.len());
                let actions: Vec<Value> = engine::quick_fixes(text)
                    .into_iter()
                    .map(|(title, new_text)| {
                        json!({
                            "title": title,
                            "kind": "quickfix",
                            "edit": {
                                "changes": {
                                    uri: [{"range": full_range, "newText": new_text}]
                                }
                            }
                        })
                    })
                    .collect();
                Value::Array(actions)
            }
            _ => {
                let position = serde_json::from_value::<Position>(params["position"].clone()).ok()?;
                let byte = position_to_byte(text, position)?;
                match method {
                    "textDocument/hover" => {
                        let local = engine::hover(language, text, byte);
                        let value = if let Some(ref text_md) = local {
                            if text_md.contains("no symbol found in this document") {
                                // Cross-file hover fallback across open documents of the same language.
                                let ident = engine::preparable_rename(language, text, byte).map(|(n, _)| n);
                                let cross = ident.and_then(|name| {
                                    self.docs.iter().find_map(|(other_uri, other_doc)| {
                                        if other_uri == uri || other_doc.language.id != language.id {
                                            return None;
                                        }
                                        let sym = engine::symbols(other_doc.language, &other_doc.text)
                                            .into_iter()
                                            .find(|s| s.name == name)?;
                                        let fname = other_uri.rsplit('/').next().unwrap_or(other_uri);
                                        Some(format!(
                                            "**{}** `{}` — defined in `{}` (line {})",
                                            crate::languages::symbol_kind_name(sym.kind),
                                            sym.name,
                                            fname,
                                            sym.range.start.line + 1
                                        ))
                                    })
                                });
                                cross.or(local)
                            } else {
                                local
                            }
                        } else {
                            None
                        };
                        value
                            .map(|v| json!({"contents": {"kind": "markdown", "value": v}}))
                            .unwrap_or(Value::Null)
                    }
                    "textDocument/completion" => {
                        let mut seen = std::collections::HashSet::new();
                        let mut items: Vec<Value> = engine::completion(language, text, byte)
                            .into_iter()
                            .map(|item| {
                                seen.insert(item.label.clone());
                                json!({
                                    "label": item.label,
                                    "insertText": item.insert_text,
                                    "detail": item.detail
                                })
                            })
                            .collect();
                        // Merge cross-file symbols from open documents of the same language/project,
                        // plus dot-completion members from cross-file type definitions!
                        if let Some((recv, prefix)) = engine::dot_receiver(text, byte) {
                            let cursor_line = position.line;
                            let ty = engine::infer_type(language, text, &recv, cursor_line).unwrap_or(recv);
                            for (other_uri, other_doc) in &self.docs {
                                if other_uri == uri || other_doc.language.id != language.id || !same_project(self.root_uri.as_deref(), uri, other_uri) {
                                    continue;
                                }
                                for (m, det) in engine::members_of_type(&other_doc.text, &ty) {
                                    if m.to_lowercase().starts_with(&prefix) && seen.insert(m.clone()) {
                                        items.push(json!({"label": m, "insertText": m, "detail": det}));
                                    }
                                }
                            }
                        } else {
                            for (other_uri, other_doc) in &self.docs {
                                if other_uri == uri || other_doc.language.id != language.id || !same_project(self.root_uri.as_deref(), uri, other_uri) {
                                    continue;
                                }
                                let fname = other_uri.rsplit('/').next().unwrap_or(other_uri);
                                for sym in &other_doc.symbols {
                                    if seen.insert(sym.name.clone()) && items.len() < 200 {
                                        items.push(json!({
                                            "label": sym.name,
                                            "insertText": sym.name,
                                            "detail": format!(
                                                "{} (from {})",
                                                crate::languages::symbol_kind_name(sym.kind),
                                                fname
                                            )
                                        }));
                                    }
                                }
                            }
                        }
                        Value::Array(items)
                    }
                    "textDocument/definition" => {
                        if let Some(range) = engine::definition(language, text, byte) {
                            location(range)
                        } else if let Some((name, _)) = engine::preparable_rename(language, text, byte) {
                            let imports = engine::imported_stems(text);
                            let active_dir = uri.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
                            let mut best: Option<(i32, Value)> = None;
                            for (other_uri, other_doc) in &self.docs {
                                if other_uri == uri || other_doc.language.id != language.id {
                                    continue;
                                }
                                let Some(sym) = other_doc.symbols.iter().find(|s| s.name == name) else {
                                    continue;
                                };
                                let fname = other_uri.rsplit('/').next().unwrap_or(other_uri);
                                let stem = fname.split('.').next().unwrap_or(fname).to_ascii_lowercase();
                                let same_dir = other_uri.rsplit_once('/').map(|(d, _)| d).unwrap_or("") == active_dir;
                                let in_proj = same_project(self.root_uri.as_deref(), uri, other_uri);
                                let score = (if in_proj { 8 } else { 0 })
                                    + (if imports.contains(&stem) { 4 } else { 0 })
                                    + (if same_dir { 2 } else { 0 });
                                if best.as_ref().is_none_or(|(s, _)| score > *s) {
                                    best = Some((score, json!({"uri": other_uri, "range": sym.range})));
                                }
                            }
                            best.map(|(_, v)| v).unwrap_or(Value::Null)
                        } else {
                            Value::Null
                        }
                    }
                    "textDocument/prepareRename" => engine::preparable_rename(language, text, byte)
                        .map(|(name, range)| json!({"range": range, "placeholder": name}))
                        .unwrap_or(Value::Null),
                    "textDocument/rename" => {
                        let new_name = params["newName"].as_str()?.trim();
                        if new_name.is_empty() || new_name.contains(char::is_whitespace) {
                            return Some(error(id, -32602, "Invalid rename identifier"));
                        }
                        let Some((old_name, _)) = engine::preparable_rename(language, text, byte) else {
                            return Some(error(id, -32602, "Cannot rename keyword or non-identifier"));
                        };
                        let (local_ranges, is_local_scope) = engine::scoped_references(language, text, byte);
                        let mut changes = serde_json::Map::new();
                        if is_local_scope {
                            let edits: Vec<Value> = local_ranges
                                .into_iter()
                                .map(|r| json!({"range": r, "newText": new_name}))
                                .collect();
                            if !edits.is_empty() {
                                changes.insert(uri.to_string(), Value::Array(edits));
                            }
                        } else {
                            for (doc_uri, doc_ref) in &self.docs {
                                if doc_ref.language.id != language.id || !same_project(self.root_uri.as_deref(), uri, doc_uri) {
                                    continue;
                                }
                                let edits: Vec<Value> = engine::occurrences_of(doc_ref.language, &doc_ref.text, &old_name)
                                    .into_iter()
                                    .map(|r| json!({"range": r, "newText": new_name}))
                                    .collect();
                                if !edits.is_empty() {
                                    changes.insert(doc_uri.clone(), Value::Array(edits));
                                }
                            }
                        }
                        json!({"changes": changes})
                    }
                    _ => {
                        let declaration = engine::definition(language, text, byte);
                        let include = params["context"]["includeDeclaration"].as_bool().unwrap_or(false);
                        let (local_ranges, is_local_scope) = engine::scoped_references(language, text, byte);
                        let mut references: Vec<Value> = local_ranges
                            .into_iter()
                            .filter(|range| include || Some(*range) != declaration)
                            .map(location)
                            .collect();
                        if !is_local_scope {
                            if let Some((name, _)) = engine::preparable_rename(language, text, byte) {
                                for (other_uri, other_doc) in &self.docs {
                                    if other_uri == uri || other_doc.language.id != language.id || !same_project(self.root_uri.as_deref(), uri, other_uri) {
                                        continue;
                                    }
                                    for r in engine::occurrences_of(other_doc.language, &other_doc.text, &name) {
                                        references.push(json!({"uri": other_uri, "range": r}));
                                    }
                                }
                            }
                        }
                        Value::Array(references)
                    }
                }
            }
        };
        Some(result(id, answer))
    }

    /// Handle one JSON-RPC message. Returns the reply, if any.
    pub fn handle_message(&mut self, message: &Value) -> Option<Value> {
        let id = &message["id"];
        let method = message["method"].as_str();
        let params = &message["params"];
        if message["jsonrpc"] != "2.0"
            || method.is_none()
            || !(id.is_null() || id.is_string() || id.is_number())
        {
            return Some(error(&Value::Null, -32600, "Invalid request"));
        }
        if message.get("id").is_none() {
            match method {
                Some("exit") => {
                    self.exit_requested = true;
                    return None;
                }
                Some("$/cancelRequest") | Some("initialized") | Some("workspace/didChangeConfiguration") => {
                    return None;
                }
                _ => {}
            }
            if self.shutdown_requested {
                return None;
            }
            return self.update(method.unwrap_or_default(), params);
        }
        if self.shutdown_requested {
            return Some(error(id, -32600, "Shut down"));
        }
        Some(
            self.request(id, method.unwrap_or_default(), params)
                .unwrap_or_else(|| error(id, -32602, "Invalid parameters or unopened document")),
        )
    }
}

fn decode_uri(uri: &str) -> Option<String> {
    let mut bytes = uri.bytes();
    let mut out = Vec::new();
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            let high = (bytes.next()? as char).to_digit(16)?;
            let low = (bytes.next()? as char).to_digit(16)?;
            (high * 16 + low) as u8
        } else {
            b
        });
    }
    String::from_utf8(out).ok()
}

pub fn run_stdio(mut reader: impl BufRead, mut writer: impl Write) -> io::Result<()> {
    let mut server = LanguageServer::new();
    while let Some(frame) = read_message(&mut reader)? {
        let Ok(message) = frame else {
            write_message(&mut writer, &error(&Value::Null, -32700, "Parse error"))?;
            continue;
        };
        let reply = server.handle_message(&message);
        if let Some(reply) = reply {
            write_message(&mut writer, &reply)?;
        }
        if server.exit_requested() {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(server: &mut LanguageServer, uri: &str, language: &str, version: i64, text: &str) -> Option<Value> {
        server.handle_message(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": uri, "languageId": language, "version": version, "text": text}}
        }))
    }

    #[test]
    fn lifecycle_stale_versions_and_close() {
        let mut server = LanguageServer::new();
        let init = server
            .handle_message(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}))
            .unwrap();
        assert_eq!(init["result"]["capabilities"]["textDocumentSync"], 2);
        let published = open(&mut server, "file:///a.nim", "nim", 2, "proc hi() = discard\n").unwrap();
        assert_eq!(published["method"], "textDocument/publishDiagnostics");
        // Stale open/change versions are ignored.
        assert!(open(&mut server, "file:///a.nim", "nim", 1, "broken").is_none());
        let stale = server.handle_message(&json!({
            "jsonrpc": "2.0", "method": "textDocument/didChange",
            "params": {"textDocument": {"uri": "file:///a.nim", "version": 2}, "contentChanges": [{"text": "bad"}]}
        }));
        assert!(stale.is_none());
        let changed = server.handle_message(&json!({
            "jsonrpc": "2.0", "method": "textDocument/didChange",
            "params": {"textDocument": {"uri": "file:///a.nim", "version": 3}, "contentChanges": [
                {"range": {"start": {"line": 0, "character": 5}, "end": {"line": 0, "character": 7}}, "text": "bye"}
            ]}
        })).unwrap();
        assert_eq!(changed["params"]["version"], 3);
        let syms = server.handle_message(&json!({
            "jsonrpc": "2.0", "id": 2, "method": "textDocument/documentSymbol",
            "params": {"textDocument": {"uri": "file:///a.nim"}}
        })).unwrap();
        assert_eq!(syms["result"][0]["name"], "bye");
        let closed = server.handle_message(&json!({
            "jsonrpc": "2.0", "method": "textDocument/didClose",
            "params": {"textDocument": {"uri": "file:///a.nim"}}
        })).unwrap();
        assert_eq!(closed["params"]["diagnostics"], json!([]));
    }

    #[test]
    fn cross_file_definition_references_rename_and_code_actions() {
        let mut server = LanguageServer::new();
        let _ = server.handle_message(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}));
        open(&mut server, "file:///defs.py", "python", 1, "def helper(x):\n    return x\n");
        open(&mut server, "file:///app.py", "python", 1, "y = helper(1)  ");

        // Cross-file go-to-definition from app.py into defs.py
        let def = server.handle_message(&json!({
            "jsonrpc": "2.0", "id": 2, "method": "textDocument/definition",
            "params": {"textDocument": {"uri": "file:///app.py"}, "position": {"line": 0, "character": 6}}
        })).unwrap();
        assert_eq!(def["result"]["uri"], "file:///defs.py");

        // Cross-file hover shows defining filename
        let hov = server.handle_message(&json!({
            "jsonrpc": "2.0", "id": 3, "method": "textDocument/hover",
            "params": {"textDocument": {"uri": "file:///app.py"}, "position": {"line": 0, "character": 6}}
        })).unwrap();
        assert!(hov["result"]["contents"]["value"].as_str().unwrap().contains("defs.py"));

        // Safe prepareRename rejects keywords
        let prep_kw = server.handle_message(&json!({
            "jsonrpc": "2.0", "id": 4, "method": "textDocument/prepareRename",
            "params": {"textDocument": {"uri": "file:///defs.py"}, "position": {"line": 0, "character": 1}}
        })).unwrap();
        assert!(prep_kw["result"].is_null());

        // Cross-file rename edits both defs.py and app.py
        let ren = server.handle_message(&json!({
            "jsonrpc": "2.0", "id": 5, "method": "textDocument/rename",
            "params": {"textDocument": {"uri": "file:///app.py"}, "position": {"line": 0, "character": 6}, "newName": "compute"}
        })).unwrap();
        assert!(ren["result"]["changes"]["file:///defs.py"].as_array().unwrap().len() == 1);
        assert!(ren["result"]["changes"]["file:///app.py"].as_array().unwrap().len() == 1);

        // Quick-fix codeAction trims trailing ws and adds EOF newline
        let ca = server.handle_message(&json!({
            "jsonrpc": "2.0", "id": 6, "method": "textDocument/codeAction",
            "params": {"textDocument": {"uri": "file:///app.py"}, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 15}}, "context": {"diagnostics": []}}
        })).unwrap();
        assert!(!ca["result"].as_array().unwrap().is_empty());
    }

    #[test]
    fn import_ranking_disambiguates_shadowed_cross_file_symbols() {
        let mut server = LanguageServer::new();
        let _ = server.handle_message(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}));
        open(&mut server, "file:///p1/alpha.py", "python", 1, "def render():\n    return 1\n");
        open(&mut server, "file:///p1/beta.py", "python", 1, "def render():\n    return 2\n");
        open(&mut server, "file:///p1/main.py", "python", 1, "from beta import render\nrender()\n");

        let def = server.handle_message(&json!({
            "jsonrpc": "2.0", "id": 2, "method": "textDocument/definition",
            "params": {"textDocument": {"uri": "file:///p1/main.py"}, "position": {"line": 1, "character": 2}}
        })).unwrap();
        assert_eq!(def["result"]["uri"], "file:///p1/beta.py", "expected imported beta.py to win over alpha.py");
    }

    #[test]
    fn makefile_formatting_preserves_leading_tabs() {
        let mut server = LanguageServer::new();
        let _ = server.handle_message(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}));
        open(&mut server, "file:///Makefile", "makefile", 1, "all: build   \n\nbuild:\n\tcargo build");
        let fmt = server.handle_message(&json!({
            "jsonrpc": "2.0", "id": 2, "method": "textDocument/formatting",
            "params": {
                "textDocument": {"uri": "file:///Makefile"},
                "options": {"tabSize": 4, "insertSpaces": true}
            }
        })).unwrap();
        let new_text = fmt["result"][0]["newText"].as_str().unwrap();
        assert_eq!(new_text, "all: build\n\nbuild:\n\tcargo build\n");
    }

    #[test]
    fn scoped_local_rename_type_hover_dot_completion_and_project_isolation() {
        let mut server = LanguageServer::new();
        let _ = server.handle_message(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"rootUri": "file:///projA"}}));

        // Scoped local rename inside Rust fn a() must NOT touch fn b()'s `count`
        let rs_code = "struct User {\n    email: String,\n    age: u32,\n}\nfn a() {\n    let count = 1;\n    let _ = count + 1;\n}\nfn b() {\n    let count = 9;\n    let _ = count;\n}\nfn c() {\n    let u: User = User::new();\n    u.\n}\n";
        open(&mut server, "file:///projA/main.rs", "rust", 1, rs_code);
        let ren = server.handle_message(&json!({
            "jsonrpc": "2.0", "id": 2, "method": "textDocument/rename",
            "params": {"textDocument": {"uri": "file:///projA/main.rs"}, "position": {"line": 5, "character": 9}, "newName": "total"}
        })).unwrap();
        let edits = ren["result"]["changes"]["file:///projA/main.rs"].as_array().unwrap();
        assert_eq!(edits.len(), 2, "expected only fn a()'s 2 occurrences of count, got {edits:?}");
        assert!(edits.iter().all(|e| e["range"]["start"]["line"].as_u64().unwrap() < 8));

        // Type inference surfaced in hover for `u`
        let hov = server.handle_message(&json!({
            "jsonrpc": "2.0", "id": 3, "method": "textDocument/hover",
            "params": {"textDocument": {"uri": "file:///projA/main.rs"}, "position": {"line": 14, "character": 4}}
        })).unwrap();
        assert!(hov["result"]["contents"]["value"].as_str().unwrap().contains("User"));

        // Dot completion after `u.` surfaces User fields
        let comp = server.handle_message(&json!({
            "jsonrpc": "2.0", "id": 4, "method": "textDocument/completion",
            "params": {"textDocument": {"uri": "file:///projA/main.rs"}, "position": {"line": 14, "character": 6}}
        })).unwrap();
        let labels: Vec<&str> = comp["result"].as_array().unwrap().iter().filter_map(|x| x["label"].as_str()).collect();
        assert!(labels.contains(&"email") && labels.contains(&"age"), "got {labels:?}");

        // Multi-project isolation: projB must not be touched by projA top-level rename
        open(&mut server, "file:///projA/util.py", "python", 1, "def helper():\n    return 1\n");
        open(&mut server, "file:///projB/other.py", "python", 1, "def helper():\n    return 2\n");
        let iso_ren = server.handle_message(&json!({
            "jsonrpc": "2.0", "id": 5, "method": "textDocument/rename",
            "params": {"textDocument": {"uri": "file:///projA/util.py"}, "position": {"line": 0, "character": 5}, "newName": "assist"}
        })).unwrap();
        let changed = iso_ren["result"]["changes"].as_object().unwrap();
        assert!(changed.contains_key("file:///projA/util.py") && !changed.contains_key("file:///projB/other.py"));
    }
}
