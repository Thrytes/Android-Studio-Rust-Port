//! Headless LSP server shared by the Rust-native Kotlin, Java and C++ toolchains.
//!
//! Supports both in-process dispatch ([`NativeLspServer::handle_message`]) and
//! standard Content-Length framed stdio ([`serve_stdio`]). Never spawns an
//! external JVM, compiler or Gradle process.

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};

use serde_json::{json, Value};

use super::diag::Diagnostic;
use super::java;
use super::kotlin;
use super::source::{Position, SourceText, Span};
use super::{definition_at, enclosing_symbol, Symbol, SymbolKind};

/// Language served by an open document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Kotlin,
    Java,
    Cpp,
}

impl Language {
    /// Detect language from an LSP `languageId` or file URI extension.
    pub fn detect(language_id: Option<&str>, uri: &str) -> Option<Self> {
        if let Some(id) = language_id {
            match id.to_ascii_lowercase().as_str() {
                "kotlin" | "kt" | "kts" => return Some(Self::Kotlin),
                "java" => return Some(Self::Java),
                "cpp" | "c" | "c++" | "c-plus-plus" | "cxx" | "hxx" | "hpp" | "cc" | "hh" | "objc++" | "objcpp" => return Some(Self::Cpp),
                _ => {}
            }
        }
        let lower = uri.to_ascii_lowercase();
        if lower.ends_with(".kt") || lower.ends_with(".kts") {
            Some(Self::Kotlin)
        } else if lower.ends_with(".java") {
            Some(Self::Java)
        } else if lower.ends_with(".cpp")
            || lower.ends_with(".cxx")
            || lower.ends_with(".cc")
            || lower.ends_with(".c++")
            || lower.ends_with(".hpp")
            || lower.ends_with(".hxx")
            || lower.ends_with(".h")
            || lower.ends_with(".hh")
            || lower.ends_with(".c")
        {
            Some(Self::Cpp)
        } else {
            None
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Kotlin => "kotlin",
            Self::Java => "java",
            Self::Cpp => "cpp",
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
            Language::Cpp => {
                let parsed = super::cpp::parser::parse(source.text());
                let syms = super::cpp::symbols(&parsed);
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
                        "textDocumentSync": 2,
                        "documentSymbolProvider": true,
                        "definitionProvider": true,
                        "hoverProvider": true,
                        "referencesProvider": true,
                        "workspaceSymbolProvider": true,
                        "renameProvider": { "prepareProvider": true },
                        "codeActionProvider": true,
                        "codeLensProvider": true,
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
                // Stale-version guard: ignore an older didOpen for an
                // already-open document.
                if let Some(existing) = self.docs.get(&uri) {
                    if let (Some(v), Some(ev)) = (version, existing.version) {
                        if v <= ev {
                            return Vec::new();
                        }
                    }
                }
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
                let version = td.get("version").and_then(Value::as_i64);
                // Stale-version guard: ignore older updates.
                let Some((existing_language, existing_text, existing_version)) =
                    self.docs.get(&uri).map(|d| {
                        (d.language, d.source.text().to_string(), d.version)
                    })
                else {
                    return Vec::new();
                };
                if let (Some(v), Some(ev)) = (version, existing_version) {
                    if v <= ev {
                        return Vec::new();
                    }
                }
                let mut text = existing_text;
                let mut changed = false;
                if let Some(arr) = params["contentChanges"].as_array() {
                    for change in arr {
                        // Incremental ranged change (element of the change list
                        // with a `range` field): apply it, never fall back to
                        // full-text.
                        if let Some(range) = change.get("range") {
                            let new_text = change.get("text").and_then(Value::as_str).unwrap_or("");
                            let src = SourceText::new(text.as_str());
                            let start = range.get("start").and_then(|value| lsp_position(Some(value)));
                            let end = range.get("end").and_then(|value| lsp_position(Some(value)));
                            if let (Some(s), Some(e)) = (start, end) {
                                let s_off = src.offset(s.line, s.character);
                                let e_off = src.offset(e.line, e.character);
                                if s_off <= e_off && e_off <= text.len() {
                                    text.replace_range(s_off..e_off, new_text);
                                    changed = true;
                                }
                            }
                            continue;
                        }
                        // Full-text change (last-wins semantics).
                        if let Some(full) = change.get("text").and_then(Value::as_str) {
                            text = full.to_string();
                            changed = true;
                        }
                    }
                }
                if !changed {
                    return Vec::new();
                }
                let doc = DocumentState::analyze(uri.clone(), existing_language, version, text);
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
            "textDocument/references" => {
                let uri = params["textDocument"].get("uri").and_then(Value::as_str);
                let pos = lsp_position(params.get("position"));
                let include_decl = params
                    .get("context")
                    .and_then(|c| c.get("includeDeclaration"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let result = match (uri, pos) {
                    (Some(u), Some(p)) => self.references(u, p, include_decl),
                    _ => Value::Array(Vec::new()),
                };
                response_or_empty(id, result)
            }
            "textDocument/codeLens" => {
                let uri = params["textDocument"].get("uri").and_then(Value::as_str);
                let result = uri
                    .and_then(|u| self.docs.get(u))
                    .map(|doc| self.code_lens(doc))
                    .unwrap_or_else(|| Value::Array(Vec::new()));
                response_or_empty(id, result)
            }
            "workspace/symbol" => {
                let query = params.get("query").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
                let mut items = Vec::new();
                for doc in self.docs.values() {
                    for sym in &doc.symbols {
                        if query.is_empty() || sym.name.to_ascii_lowercase().contains(&query) {
                            items.push(json!({
                                "name": sym.name,
                                "kind": lsp_symbol_kind(sym.kind),
                                "location": location_json(&doc.uri, &doc.source, &sym.name_span)
                            }));
                            if items.len() >= 200 {
                                break;
                            }
                        }
                    }
                    if items.len() >= 200 {
                        break;
                    }
                }
                response_or_empty(id, Value::Array(items))
            }
            "textDocument/prepareRename" => {
                let uri = params["textDocument"].get("uri").and_then(Value::as_str);
                let pos = lsp_position(params.get("position"));
                let result = match (uri.and_then(|u| self.docs.get(u)), pos) {
                    (Some(doc), Some(p)) => self.prepare_rename(doc, p).unwrap_or(Value::Null),
                    _ => Value::Null,
                };
                response_or_empty(id, result)
            }
            "textDocument/rename" => {
                let uri = params["textDocument"].get("uri").and_then(Value::as_str);
                let pos = lsp_position(params.get("position"));
                let new_name = params.get("newName").and_then(Value::as_str).unwrap_or("").trim();
                if new_name.is_empty() || !new_name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    return match id {
                        Some(id) => vec![json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32602, "message": "Invalid rename identifier" }
                        })],
                        None => Vec::new(),
                    };
                }
                let result = match (uri.and_then(|u| self.docs.get(u)), pos) {
                    (Some(doc), Some(p)) => self.rename(doc, p, new_name),
                    _ => Value::Null,
                };
                response_or_empty(id, result)
            }
            "textDocument/codeAction" => {
                let uri = params["textDocument"].get("uri").and_then(Value::as_str);
                let result = uri
                    .and_then(|u| self.docs.get(u))
                    .map(|doc| self.code_actions(doc))
                    .unwrap_or_else(|| Value::Array(Vec::new()));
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
            Language::Cpp => &[
                ("#include", 14, "preprocessor"),
                ("namespace", 14, "keyword"),
                ("struct", 14, "keyword"),
                ("class", 14, "keyword"),
                ("auto", 14, "keyword"),
                ("const", 14, "keyword"),
                ("return", 14, "keyword"),
                ("std", 9, "namespace"),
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

    fn references(&self, uri: &str, pos: Position, include_decl: bool) -> Value {
        let Some(doc) = self.docs.get(uri) else {
            return Value::Array(Vec::new());
        };
        let offset = doc.source.offset(pos.line, pos.character);
        let Some(ident) = ident_at(doc.source.text(), offset) else {
            return Value::Array(Vec::new());
        };
        if ident.is_empty() {
            return Value::Array(Vec::new());
        }
        let decl_spans: Vec<Span> = doc
            .symbols
            .iter()
            .filter(|s| s.name == ident)
            .map(|s| s.name_span)
            .collect();
        let mut locations = Vec::new();
        for other in self.docs.values() {
            if other.language != doc.language {
                continue;
            }
            for span in find_identifier_occurrences(other.source.text(), ident) {
                if !include_decl && other.uri == doc.uri && decl_spans.contains(&span) {
                    continue;
                }
                locations.push(location_json(&other.uri, &other.source, &span));
            }
        }
        Value::Array(locations)
    }

    fn code_lens(&self, doc: &DocumentState) -> Value {
        // Kotlin-only: a lens per @Composable / @Preview annotation line so the
        // editor can preview or jump to the composable body.
        if doc.language != Language::Kotlin {
            return Value::Array(Vec::new());
        }
        let text = doc.source.text();
        let mut lenses = Vec::new();
        for annotation in ["@Composable", "@Preview"] {
            let mut cursor = 0;
            while let Some(found) = text[cursor..].find(annotation) {
                let start = cursor + found;
                let line_start = text[..start].rfind('\n').map(|j| j + 1).unwrap_or(0);
                let line_end = text[start..]
                    .find('\n')
                    .map(|j| start + j)
                    .unwrap_or(text.len());
                let span = Span::new(line_start, line_end);
                let title = if annotation == "@Preview" {
                    "Preview"
                } else {
                    "Compose"
                };
                lenses.push(json!({
                    "range": range_json(&doc.source, &span),
                    "command": {
                        "title": title,
                        "command": if annotation == "@Preview" {
                            "rstudio.kotlin.preview"
                        } else {
                            "rstudio.kotlin.compose"
                        },
                        "arguments": []
                    }
                }));
                cursor = start + annotation.len();
            }
        }
        Value::Array(lenses)
    }

    fn is_reserved_keyword(lang: Language, ident: &str) -> bool {
        match lang {
            Language::Kotlin => matches!(
                ident,
                "class" | "fun" | "val" | "var" | "package" | "import" | "return" | "if" | "else"
                    | "for" | "while" | "when" | "object" | "interface" | "null" | "true" | "false"
                    | "this" | "super" | "is" | "in" | "as" | "override" | "private" | "public"
                    | "internal" | "protected" | "data" | "sealed" | "enum" | "companion"
            ),
            Language::Java => matches!(
                ident,
                "class" | "public" | "private" | "protected" | "static" | "final" | "void"
                    | "package" | "import" | "return" | "if" | "else" | "for" | "while" | "switch"
                    | "case" | "new" | "interface" | "extends" | "implements" | "null" | "true"
                    | "false" | "this" | "super" | "int" | "long" | "boolean" | "double" | "float"
            ),
            Language::Cpp => matches!(
                ident,
                "class" | "struct" | "namespace" | "void" | "int" | "return" | "if" | "else"
                    | "for" | "while" | "const" | "auto" | "nullptr" | "true" | "false" | "this"
            ),
        }
    }

    fn prepare_rename(&self, doc: &DocumentState, pos: Position) -> Option<Value> {
        let offset = doc.source.offset(pos.line, pos.character);
        let ident = ident_at(doc.source.text(), offset)?;
        if ident.is_empty() || Self::is_reserved_keyword(doc.language, ident) {
            return None;
        }
        let span = find_identifier_occurrences(doc.source.text(), ident)
            .into_iter()
            .find(|s| s.start <= offset && offset <= s.end)?;
        Some(json!({
            "range": range_json(&doc.source, &span),
            "placeholder": ident
        }))
    }

    fn rename(&self, doc: &DocumentState, pos: Position, new_name: &str) -> Value {
        let offset = doc.source.offset(pos.line, pos.character);
        let Some(ident) = ident_at(doc.source.text(), offset) else {
            return Value::Null;
        };
        if ident.is_empty() || Self::is_reserved_keyword(doc.language, ident) {
            return Value::Null;
        }
        let mut changes = serde_json::Map::new();
        for other in self.docs.values() {
            if other.language != doc.language {
                continue;
            }
            let edits: Vec<Value> = find_identifier_occurrences(other.source.text(), ident)
                .into_iter()
                .map(|span| json!({ "range": range_json(&other.source, &span), "newText": new_name }))
                .collect();
            if !edits.is_empty() {
                changes.insert(other.uri.clone(), Value::Array(edits));
            }
        }
        json!({ "changes": changes })
    }

    fn code_actions(&self, doc: &DocumentState) -> Value {
        if !matches!(doc.language, Language::Kotlin | Language::Java) {
            return Value::Array(Vec::new());
        }
        let text = doc.source.text();
        let mut actions = Vec::new();
        let mut byte_pos = 0usize;
        for raw_line in text.split_inclusive('\n') {
            let line = raw_line.trim_end_matches(&['\r', '\n'][..]);
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("import ") {
                let imp = rest.trim_end_matches(';').trim();
                if !imp.ends_with(".*") && !imp.contains(" as ") {
                    let simple = imp.rsplit('.').next().unwrap_or("");
                    if !simple.is_empty() {
                        // Count occurrences outside this import line.
                        let body_before = &text[..byte_pos];
                        let body_after = &text[byte_pos + raw_line.len()..];
                        let used = !find_identifier_occurrences(body_before, simple).is_empty()
                            || !find_identifier_occurrences(body_after, simple).is_empty();
                        if !used {
                            let span = Span::new(byte_pos, byte_pos + raw_line.len());
                            let mut changes = serde_json::Map::new();
                            changes.insert(
                                doc.uri.clone(),
                                json!([{ "range": range_json(&doc.source, &span), "newText": "" }]),
                            );
                            actions.push(json!({
                                "title": format!("Remove unused import '{imp}'"),
                                "kind": "quickfix.unusedImport",
                                "edit": { "changes": changes }
                            }));
                        }
                    }
                }
            }
            byte_pos += raw_line.len();
        }
        Value::Array(actions)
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
        SymbolKind::Namespace => 3,
        SymbolKind::Constant => 14,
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
        SymbolKind::Namespace => 9,
        SymbolKind::Constant => 21,
    }
}

/// Find every whole-word occurrence of `ident` as a `Span`, in source order.
fn find_identifier_occurrences(text: &str, ident: &str) -> Vec<Span> {
    let bytes = text.as_bytes();
    let needle = ident.as_bytes();
    let mut spans = Vec::new();
    if needle.is_empty() || bytes.len() < needle.len() {
        return spans;
    }
    let is_id = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$';
    let mut i = 0;
    while i + needle.len() <= bytes.len() {
        if &bytes[i..i + needle.len()] == needle {
            let before_ok = i == 0 || !is_id(bytes[i - 1]);
            let end = i + needle.len();
            let after_ok = end >= bytes.len() || !is_id(bytes[end]);
            if before_ok && after_ok {
                spans.push(Span::new(i, end));
                i = end;
                continue;
            }
        }
        i += 1;
    }
    spans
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
    fn stale_did_open_and_did_change_are_ignored() {
        let mut server = NativeLspServer::new();
        let uri = "file:///app/stale.kt";
        let src = "package com.example\n\nfun hello() {}\n";
        server.handle_message(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": "kotlin",
                    "version": 5,
                    "text": src
                }
            }
        }));

        // Older didOpen must be ignored.
        let out = server.handle_message(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": "kotlin",
                    "version": 2,
                    "text": "package com.example\n\nfun stale() {}\n"
                }
            }
        }));
        assert!(out.is_empty(), "stale didOpen must publish nothing");

        // Older didChange must be ignored.
        let out = server.handle_message(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": uri, "version": 3 },
                "contentChanges": [{ "text": "package com.example\n\nfun stale() {}\n" }]
            }
        }));
        assert!(out.is_empty(), "stale didChange must publish nothing");

        // Newer didChange must apply.
        let out = server.handle_message(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": uri, "version": 6 },
                "contentChanges": [{ "text": "package com.example\n\nfun updated() {}\n" }]
            }
        }));
        assert_eq!(out.len(), 1, "fresh didChange must publish diagnostics");
        let doc = server.document(uri).expect("document should be open");
        assert!(doc.source.text().contains("updated"));
    }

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
    fn cpp_symbols_and_completions() {
        let mut server = NativeLspServer::new();
        let uri = "file:///app/main.cpp";
        let src = "#include <iostream>\n\nnamespace App {\nclass Foo {\npublic:\n  void bar() {}\n};\n}\n\nvoid baz() {\n  Foo f;\n}\n";
        let open_out = server.handle_message(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": "cpp",
                    "version": 1,
                    "text": src
                }
            }
        }));
        assert_eq!(open_out.len(), 1);
        assert_eq!(open_out[0]["method"], "textDocument/publishDiagnostics");

        let syms = server.handle_message(&json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "textDocument/documentSymbol",
            "params": { "textDocument": { "uri": uri } }
        }));
        let names: Vec<&str> = syms[0]["result"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["name"].as_str())
            .collect();
        assert!(names.contains(&"App"), "missing App in {names:?}");
        assert!(names.contains(&"baz"), "missing baz in {names:?}");

        let comp = server.handle_message(&json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "textDocument/completion",
            "params": { "textDocument": { "uri": uri } }
        }));
        let labels: Vec<&str> = comp[0]["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["label"].as_str())
            .collect();
        assert!(labels.contains(&"namespace"));
        assert!(labels.contains(&"baz"));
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

    #[test]
    fn workspace_symbol_rename_and_unused_import_quick_fix() {
        let mut server = NativeLspServer::new();
        let a_uri = "file:///proj/Repo.kt";
        let b_uri = "file:///proj/Screen.kt";
        let a_src = "package com.ex\nimport java.util.UUID\nimport com.ex.Used\nclass Repo {\n    fun loadData(): Int = 1\n    fun x(u: Used) {}\n}\n";
        let b_src = "package com.ex\nfun screen(r: Repo) = r.loadData()\n";
        server.handle_message(&json!({
            "jsonrpc": "2.0", "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": a_uri, "languageId": "kotlin", "version": 1, "text": a_src } }
        }));
        server.handle_message(&json!({
            "jsonrpc": "2.0", "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": b_uri, "languageId": "kotlin", "version": 1, "text": b_src } }
        }));

        // workspace/symbol
        let ws = server.handle_message(&json!({
            "jsonrpc": "2.0", "id": 10, "method": "workspace/symbol",
            "params": { "query": "load" }
        }));
        assert!(ws[0]["result"].as_array().unwrap().iter().any(|s| s["name"] == "loadData"));

        // prepareRename rejects keyword `class`
        let kw = server.handle_message(&json!({
            "jsonrpc": "2.0", "id": 11, "method": "textDocument/prepareRename",
            "params": { "textDocument": { "uri": a_uri }, "position": { "line": 3, "character": 1 } }
        }));
        assert!(kw[0]["result"].is_null());

        // cross-file rename updates both Repo.kt and Screen.kt
        let rn = server.handle_message(&json!({
            "jsonrpc": "2.0", "id": 12, "method": "textDocument/rename",
            "params": { "textDocument": { "uri": a_uri }, "position": { "line": 4, "character": 10 }, "newName": "fetchData" }
        }));
        let changes = rn[0]["result"]["changes"].as_object().unwrap();
        assert!(changes.contains_key(a_uri) && changes.contains_key(b_uri));

        // unused import quick-fix flags UUID, keeps Used
        let ca = server.handle_message(&json!({
            "jsonrpc": "2.0", "id": 13, "method": "textDocument/codeAction",
            "params": { "textDocument": { "uri": a_uri }, "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 6, "character": 0 } }, "context": { "diagnostics": [] } }
        }));
        let titles: Vec<&str> = ca[0]["result"].as_array().unwrap().iter().filter_map(|a| a["title"].as_str()).collect();
        assert!(titles.iter().any(|t| t.contains("UUID")), "got {titles:?}");
        assert!(!titles.iter().any(|t| t.contains("Used")), "got {titles:?}");
    }
}
