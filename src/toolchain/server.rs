//! Headless LSP server shared by the Rust-native Kotlin and Java toolchains.
//!
//! Supports both in-process dispatch ([`NativeLspServer::handle_message`]) and
//! standard Content-Length framed stdio ([`serve_stdio`]). Never spawns an
//! external JVM or compiler.

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};

use serde_json::{json, Value};

use crate::native_toolchain::diag::Diagnostic;
use crate::native_toolchain::java;
use crate::native_toolchain::kotlin;
use crate::native_toolchain::source::{Position, SourceText, Span};
use crate::native_toolchain::{definition_at, enclosing_symbol, Symbol, SymbolKind};

/// Language served by an open document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Kotlin,
    Java,
}

impl Language {
    /// Detect language from an LSP `languageId` or file URI extension.
    pub fn detect(language_id: Option<&str>, uri: &str) -> Option<Self> {
        if let Some(id) = language_id {
            match id.to_ascii_lowercase().as_str() {
                "kotlin" | "kt" | "kts" => return Some(Self::Kotlin),
                "java" => return Some(Self::Java),
                _ => {}
            }
        }
        let lower = uri.to_ascii_lowercase();
        if lower.ends_with(".kt") || lower.ends_with(".kts") {
            Some(Self::Kotlin)
        } else if lower.ends_with(".java") {
            Some(Self::Java)
        } else {
            None
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Kotlin => "kotlin",
            Self::Java => "java",
        }
    }
}

/// Parsed analysis snapshot for one open document.
#[derive(Clone, Debug)]
pub struct DocumentState {
    pub uri: String,
    pub language: Language,
    pub version: Option<i64>,
    pub source: SourceText,
    pub symbols: Vec<Symbol>,
    pub diagnostics: Vec<Diagnostic>,
}

impl DocumentState {
    pub fn analyze(
        uri: String,
        language: Language,
        version: Option<i64>,
        text: impl Into<String>,
    ) -> Self {
        let source = SourceText::new(text);
        let (symbols, diagnostics) = match language {
            Language::Kotlin => {
                let parsed = kotlin::parser::parse(source.text());
                let syms = kotlin::symbols(&parsed);
                (syms, parsed.diagnostics)
            }
            Language::Java => {
                let parsed = java::parser::parse(source.text());
                let syms = java::symbols(&parsed);
                (syms, parsed.diagnostics)
            }
        };
        Self {
            uri,
            language,
            version,
            source,
            symbols,
            diagnostics,
        }
    }
}

/// Stateless-transport LSP server holding open documents in memory.
#[derive(Default)]
pub struct NativeLspServer {
    docs: BTreeMap<String, DocumentState>,
    shutdown_requested: bool,
    exit_requested: bool,
}

impl NativeLspServer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn document(&self, uri: &str) -> Option<&DocumentState> {
        self.docs.get(uri)
    }

    pub fn should_exit(&self) -> bool {
        self.exit_requested
    }

    pub fn is_shutdown(&self) -> bool {
        self.shutdown_requested
    }

    /// Handle one JSON-RPC message and return zero or more outgoing messages
    /// (responses and/or `publishDiagnostics` notifications).
    pub fn handle_message(&mut self, msg: &Value) -> Vec<Value> {
        let method = match msg.get("method").and_then(Value::as_str) {
            Some(m) => m,
            None => return Vec::new(),
        };
        let id = msg.get("id").cloned();
        let params = msg.get("params").unwrap_or(&Value::Null);

        match method {
            "initialize" => {
                let result = json!({
                    "capabilities": {
                        "textDocumentSync": 1,
                        "documentSymbolProvider": true,
                        "definitionProvider": true,
                        "hoverProvider": true,
                        "completionProvider": {
                            "triggerCharacters": [".", "@"]
                        }
                    },
                    "serverInfo": {
                        "name": "rust-studio-native-lsp",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                });
                response_or_empty(id, result)
            }
            "initialized" => Vec::new(),
            "shutdown" => {
                self.shutdown_requested = true;
                response_or_empty(id, Value::Null)
            }
            "exit" => {
                self.exit_requested = true;
                Vec::new()
            }
            "textDocument/didOpen" => {
                let td = &params["textDocument"];
                let uri = match td.get("uri").and_then(Value::as_str) {
                    Some(u) => u.to_string(),
                    None => return Vec::new(),
                };
                let lang = match Language::detect(td.get("languageId").and_then(Value::as_str), &uri)
                {
                    Some(l) => l,
                    None => return Vec::new(),
                };
                let text = td.get("text").and_then(Value::as_str).unwrap_or("");
                let version = td.get("version").and_then(Value::as_i64);
                let doc = DocumentState::analyze(uri.clone(), lang, version, text);
                let notif = publish_diagnostics(&doc);
                self.docs.insert(uri, doc);
                vec![notif]
            }
            "textDocument/didChange" => {
                let td = &params["textDocument"];
                let uri = match td.get("uri").and_then(Value::as_str) {
                    Some(u) => u.to_string(),
                    None => return Vec::new(),
                };
                let Some(existing) = self.docs.get(&uri) else {
                    return Vec::new();
                };
                let text = params["contentChanges"]
                    .as_array()
                    .and_then(|arr| arr.last())
                    .and_then(|change| change.get("text"))
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| existing.source.text());
                let version = td.get("version").and_then(Value::as_i64);
                let doc = DocumentState::analyze(uri.clone(), existing.language, version, text);
                let notif = publish_diagnostics(&doc);
                self.docs.insert(uri, doc);
                vec![notif]
            }
            "textDocument/didClose" => {
                let uri = match params["textDocument"].get("uri").and_then(Value::as_str) {
                    Some(u) => u.to_string(),
                    None => return Vec::new(),
                };
                self.docs.remove(&uri);
                vec![json!({
                    "jsonrpc": "2.0",
                    "method": "textDocument/publishDiagnostics",
                    "params": {
                        "uri": uri,
                        "diagnostics": []
                    }
                })]
            }
            "textDocument/documentSymbol" => {
                let uri = params["textDocument"].get("uri").and_then(Value::as_str);
                let result = uri
                    .and_then(|u| self.docs.get(u))
                    .map(document_symbols_json)
                    .unwrap_or_else(|| Value::Array(Vec::new()));
                response_or_empty(id, result)
            }
            "textDocument/definition" => {
                let uri = params["textDocument"].get("uri").and_then(Value::as_str);
                let pos = lsp_position(params.get("position"));
                let result = match (uri, pos) {
                    (Some(u), Some(p)) => self.definition(u, p).unwrap_or(Value::Null),
                    _ => Value::Null,
                };
                response_or_empty(id, result)
            }
            "textDocument/hover" => {
                let uri = params["textDocument"].get("uri").and_then(Value::as_str);
                let pos = lsp_position(params.get("position"));
                let result = match (uri, pos) {
                    (Some(u), Some(p)) => self.hover(u, p).unwrap_or(Value::Null),
                    _ => Value::Null,
                };
                response_or_empty(id, result)
            }
            "textDocument/completion" => {
                let uri = params["textDocument"].get("uri").and_then(Value::as_str);
                let result = uri
                    .and_then(|u| self.docs.get(u))
                    .map(|doc| self.completions(doc))
                    .unwrap_or_else(|| json!({ "isIncomplete": false, "items": [] }));
                response_or_empty(id, result)
            }
            _ => {
                if let Some(id) = id {
                    vec![json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {
                            "code": -32601,
                            "message": format!("Method not found: {method}")
                        }
                    })]
                } else {
                    Vec::new()
                }
            }
        }
    }

    fn definition(&self, uri: &str, pos: Position) -> Option<Value> {
        let doc = self.docs.get(uri)?;
        let offset = doc.source.offset(pos.line, pos.character);

        // Prefer matching the identifier under cursor against symbols in this
        // document, then across other open documents.
        if let Some(ident) = ident_at(doc.source.text(), offset) {
            if let Some(sym) = doc.symbols.iter().find(|s| s.name == ident) {
                return Some(location_json(&doc.uri, &doc.source, &sym.name_span));
            }
            for other in self.docs.values() {
                if other.uri != doc.uri && other.language == doc.language {
                    if let Some(sym) = other.symbols.iter().find(|s| s.name == ident) {
                        return Some(location_json(&other.uri, &other.source, &sym.name_span));
                    }
                }
            }
        }

        let (_, span) = definition_at(&doc.symbols, offset)?;
        Some(location_json(&doc.uri, &doc.source, &span))
    }

    fn hover(&self, uri: &str, pos: Position) -> Option<Value> {
        let doc = self.docs.get(uri)?;
        let offset = doc.source.offset(pos.line, pos.character);

        let sym = ident_at(doc.source.text(), offset)
            .and_then(|ident| {
                doc.symbols.iter().find(|s| s.name == ident).or_else(|| {
                    self.docs
                        .values()
                        .filter(|o| o.uri != doc.uri && o.language == doc.language)
                        .find_map(|o| o.symbols.iter().find(|s| s.name == ident))
                })
            })
            .or_else(|| enclosing_symbol(&doc.symbols, offset))?;

        let scope_suffix = match &sym.scope {
            Some(scope) => format!(" in `{scope}`"),
            None => String::new(),
        };
        let markdown = format!(
            "```{}\n{} {}\n```{scope_suffix}",
            doc.language.label(),
            sym.kind.label(),
            sym.name
        );
        Some(json!({
            "contents": {
                "kind": "markdown",
                "value": markdown
            },
            "range": range_json(&doc.source, &sym.name_span)
        }))
    }

    fn completions(&self, doc: &DocumentState) -> Value {
        let mut items = Vec::new();
        let mut seen = std::collections::BTreeSet::new();

        for sym in &doc.symbols {
            if seen.insert(sym.name.clone()) {
                items.push(json!({
                    "label": sym.name,
                    "kind": completion_kind(sym.kind),
                    "detail": match &sym.scope {
                        Some(scope) => format!("{} ({scope})", sym.kind.label()),
                        None => sym.kind.label().to_string(),
                    }
                }));
            }
        }
        for other in self.docs.values() {
            if other.uri == doc.uri || other.language != doc.language {
                continue;
            }
            for sym in &other.symbols {
                if seen.insert(sym.name.clone()) {
                    items.push(json!({
                        "label": sym.name,
                        "kind": completion_kind(sym.kind),
                        "detail": format!("{} ({})", sym.kind.label(), other.uri)
                    }));
                }
            }
        }

        let extras: &[(&str, u64, &str)] = match doc.language {
            Language::Kotlin => &[
                ("@Composable", 14, "Compose annotation"),
                ("@Preview", 14, "Compose preview annotation"),
                ("Modifier", 7, "Compose UI Modifier"),
                ("remember", 3, "Compose state helper"),
                ("mutableStateOf", 3, "Compose state holder"),
                ("fun", 14, "keyword"),
                ("val", 14, "keyword"),
                ("var", 14, "keyword"),
                ("data class", 14, "keyword"),
                ("suspend", 14, "keyword"),
            ],
            Language::Java => &[
                ("@Override", 14, "Java annotation"),
                ("@Nullable", 14, "AndroidX annotation"),
                ("@NonNull", 14, "AndroidX annotation"),
                ("public", 14, "keyword"),
                ("private", 14, "keyword"),
                ("protected", 14, "keyword"),
                ("static", 14, "keyword"),
                ("final", 14, "keyword"),
                ("class", 14, "keyword"),
                ("interface", 14, "keyword"),
            ],
        };
        for (label, kind, detail) in extras {
            if seen.insert((*label).to_string()) {
                items.push(json!({
                    "label": label,
                    "kind": kind,
                    "detail": detail
                }));
            }
        }

        json!({
            "isIncomplete": false,
            "items": items
        })
    }
}

/// Serve LSP messages over Content-Length framed streams until `exit` or EOF.
pub fn serve_stdio<R: BufRead, W: Write>(mut reader: R, mut writer: W) -> io::Result<()> {
    let mut server = NativeLspServer::new();
    while let Some(msg) = read_lsp_frame(&mut reader)? {
        for out in server.handle_message(&msg) {
            write_lsp_frame(&mut writer, &out)?;
        }
        if server.should_exit() {
            break;
        }
    }
    Ok(())
}

/// Read one Content-Length framed JSON-RPC message. Returns `Ok(None)` on EOF.
pub fn read_lsp_frame<R: BufRead>(reader: &mut R) -> io::Result<Option<Value>> {
    let mut content_length: Option<usize> = None;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, val)) = trimmed.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = val.trim().parse::<usize>().ok();
            }
        }
    }
    let len = content_length.ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "missing Content-Length header")
    })?;
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    let value = serde_json::from_slice(&buf)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(Some(value))
}

/// Write one Content-Length framed JSON-RPC message.
pub fn write_lsp_frame<W: Write>(writer: &mut W, msg: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(msg)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

fn response_or_empty(id: Option<Value>, result: Value) -> Vec<Value> {
    match id {
        Some(id) => vec![json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result
        })],
        None => Vec::new(),
    }
}

fn publish_diagnostics(doc: &DocumentState) -> Value {
    let diags: Vec<Value> = doc
        .diagnostics
        .iter()
        .map(|d| d.to_lsp(&doc.source, &doc.uri))
        .collect();
    let mut params = json!({
        "uri": doc.uri,
        "diagnostics": diags
    });
    if let Some(version) = doc.version {
        params["version"] = json!(version);
    }
    json!({
        "jsonrpc": "2.0",
        "method": "textDocument/publishDiagnostics",
        "params": params
    })
}

fn document_symbols_json(doc: &DocumentState) -> Value {
    let mut top: Vec<&Symbol> = Vec::new();
    let mut children_by_scope: BTreeMap<&str, Vec<&Symbol>> = BTreeMap::new();
    for sym in &doc.symbols {
        match sym.scope.as_deref() {
            Some(scope) => children_by_scope.entry(scope).or_default().push(sym),
            None => top.push(sym),
        }
    }
    let arr: Vec<Value> = top
        .into_iter()
        .map(|sym| {
            let children: Vec<Value> = children_by_scope
                .remove(sym.name.as_str())
                .unwrap_or_default()
                .into_iter()
                .map(|c| symbol_json(&doc.source, c, Vec::new()))
                .collect();
            symbol_json(&doc.source, sym, children)
        })
        .collect();
    Value::Array(arr)
}

fn symbol_json(source: &SourceText, sym: &Symbol, children: Vec<Value>) -> Value {
    let mut value = json!({
        "name": sym.name,
        "kind": lsp_symbol_kind(sym.kind),
        "range": range_json(source, &sym.span),
        "selectionRange": range_json(source, &sym.name_span)
    });
    if !children.is_empty() {
        value["children"] = Value::Array(children);
    }
    value
}

fn location_json(uri: &str, source: &SourceText, span: &Span) -> Value {
    json!({
        "uri": uri,
        "range": range_json(source, span)
    })
}

fn range_json(source: &SourceText, span: &Span) -> Value {
    let start = source.position(span.start);
    let end = source.position(span.end);
    json!({
        "start": { "line": start.line, "character": start.character },
        "end": { "line": end.line, "character": end.character }
    })
}

fn lsp_position(value: Option<&Value>) -> Option<Position> {
    let value = value?;
    Some(Position {
        line: value.get("line")?.as_u64()? as usize,
        character: value.get("character")?.as_u64()? as usize,
    })
}

fn lsp_symbol_kind(kind: SymbolKind) -> u64 {
    match kind {
        SymbolKind::Class | SymbolKind::DataClass | SymbolKind::Annotation => 5,
        SymbolKind::Interface => 11,
        SymbolKind::Object => 2,
        SymbolKind::Enum => 10,
        SymbolKind::Function => 12,
        SymbolKind::Property => 7,
        SymbolKind::Constructor => 9,
        SymbolKind::TypeAlias => 26,
        SymbolKind::Import | SymbolKind::Package => 2,
    }
}

fn completion_kind(kind: SymbolKind) -> u64 {
    match kind {
        SymbolKind::Class | SymbolKind::DataClass | SymbolKind::Annotation | SymbolKind::Object => 7,
        SymbolKind::Interface => 8,
        SymbolKind::Enum => 13,
        SymbolKind::Function => 3,
        SymbolKind::Property => 10,
        SymbolKind::Constructor => 4,
        SymbolKind::TypeAlias => 25,
        SymbolKind::Import | SymbolKind::Package => 9,
    }
}

fn ident_at(text: &str, offset: usize) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let is_id = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$';
    let mut anchor = offset.min(bytes.len());
    if anchor == bytes.len() || !is_id(bytes[anchor]) {
        if anchor > 0 && is_id(bytes[anchor - 1]) {
            anchor -= 1;
        } else {
            return None;
        }
    }
    let mut start = anchor;
    while start > 0 && is_id(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = anchor;
    while end < bytes.len() && is_id(bytes[end]) {
        end += 1;
    }
    if start < end {
        Some(&text[start..end])
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_advertises_capabilities() {
        let mut server = NativeLspServer::new();
        let out = server.handle_message(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["result"]["capabilities"]["documentSymbolProvider"], true);
        assert_eq!(out[0]["result"]["capabilities"]["definitionProvider"], true);
        assert_eq!(out[0]["result"]["capabilities"]["hoverProvider"], true);
    }

    #[test]
    fn kotlin_compose_symbols_hover_and_completion() {
        let mut server = NativeLspServer::new();
        let uri = "file:///app/MainActivity.kt";
        let src = "package com.example\n\n@Composable\nfun Greeting(name: String) {}\n\nclass MainActivity {\n  val title: String = \"Hi\"\n}\n";
        let open_out = server.handle_message(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": "kotlin",
                    "version": 1,
                    "text": src
                }
            }
        }));
        assert_eq!(open_out.len(), 1);
        assert_eq!(open_out[0]["method"], "textDocument/publishDiagnostics");
        assert!(open_out[0]["params"]["diagnostics"].as_array().unwrap().is_empty());

        let syms = server.handle_message(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/documentSymbol",
            "params": { "textDocument": { "uri": uri } }
        }));
        let names: Vec<&str> = syms[0]["result"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["name"].as_str())
            .collect();
        assert!(names.contains(&"Greeting"), "missing Greeting in {names:?}");
        assert!(names.contains(&"MainActivity"), "missing MainActivity in {names:?}");

        let hover = server.handle_message(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/hover",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": 3, "character": 6 }
            }
        }));
        let hover_text = hover[0]["result"]["contents"]["value"].as_str().unwrap();
        assert!(hover_text.contains("Greeting"), "unexpected hover: {hover_text}");

        let comp = server.handle_message(&json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/completion",
            "params": { "textDocument": { "uri": uri } }
        }));
        let labels: Vec<&str> = comp[0]["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["label"].as_str())
            .collect();
        assert!(labels.contains(&"@Composable"));
        assert!(labels.contains(&"Greeting"));
    }

    #[test]
    fn java_diagnostics_and_definition_round_trip() {
        let mut server = NativeLspServer::new();
        let uri = "file:///app/MainActivity.java";
        let broken = "public class MainActivity {\n  private int count;\n";
        let open_out = server.handle_message(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": "java",
                    "version": 1,
                    "text": broken
                }
            }
        }));
        let diags = open_out[0]["params"]["diagnostics"].as_array().unwrap();
        assert!(!diags.is_empty(), "expected missing brace diagnostic");

        let fixed = "public class MainActivity {\n  private int count;\n  public void onCreate() {}\n}\n";
        let change_out = server.handle_message(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": uri, "version": 2 },
                "contentChanges": [{ "text": fixed }]
            }
        }));
        assert!(change_out[0]["params"]["diagnostics"].as_array().unwrap().is_empty());

        let def = server.handle_message(&json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "textDocument/definition",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": 2, "character": 16 }
            }
        }));
        assert_eq!(def[0]["result"]["uri"], uri);
        assert_eq!(def[0]["result"]["range"]["start"]["line"], 2);
    }

    #[test]
    fn stdio_framing_round_trips() {
        let req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        });
        let exit = json!({ "jsonrpc": "2.0", "method": "exit" });
        let mut input = Vec::new();
        write_lsp_frame(&mut input, &req).unwrap();
        write_lsp_frame(&mut input, &exit).unwrap();

        let mut output = Vec::new();
        serve_stdio(io::Cursor::new(input), &mut output).unwrap();
        let reply = read_lsp_frame(&mut io::Cursor::new(output))
            .unwrap()
            .expect("expected initialize response");
        assert_eq!(reply["id"], 1);
        assert_eq!(reply["result"]["serverInfo"]["name"], "rust-studio-native-lsp");
    }
}
