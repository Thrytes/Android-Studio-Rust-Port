//! Minimal LSP client: JSON-RPC over a child process's stdio.
//!
//! This is the boundary that lets the IDE delegate language intelligence to an
//! external server instead of reimplementing it. The client is deliberately
//! small: initialize handshake, full-text document sync, published diagnostics
//! and go-to-definition. Anything else is one method at a time.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// LSP diagnostic severity, ordered worst first so `min` picks what matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
    Hint,
}

impl Severity {
    fn from_lsp(value: u64) -> Self {
        match value {
            1 => Self::Error,
            2 => Self::Warning,
            3 => Self::Info,
            _ => Self::Hint,
        }
    }
}

/// One diagnostic published by the server. Lines and columns are 0-based LSP
/// positions; columns count UTF-16 code units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub line: usize,
    /// Last line of the range; equal to `line` for a single-line diagnostic.
    pub end_line: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub severity: Severity,
    pub message: String,
    pub source: Option<String>,
}

/// A go-to-definition target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub path: PathBuf,
    pub line: usize,
    pub character: usize,
}

/// One edit returned by the server, in LSP coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub start_line: usize,
    pub start_col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub new_text: String,
}

/// One completion candidate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub detail: Option<String>,
    pub insert_text: String,
    /// Exact replacement range when the server supplies one.
    pub text_edit: Option<TextEdit>,
}

/// A command the server can execute.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandAction {
    pub command: String,
    pub arguments: Vec<Value>,
}

/// A quick fix or intention offered at the caret.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeAction {
    pub title: String,
    pub kind: Option<String>,
    pub edit: Option<WorkspaceEdit>,
    pub command: Option<CommandAction>,
}

/// Edits grouped by file.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceEdit {
    pub changes: Vec<(PathBuf, Vec<TextEdit>)>,
}

/// Parameter info for the call at the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignatureHelp {
    pub signatures: Vec<String>,
    pub active_signature: usize,
    pub active_parameter: Option<usize>,
}

/// One node of the server's document outline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentSymbol {
    pub name: String,
    /// LSP SymbolKind (5 class, 6 method, 10 enum, 11 interface, 12 function...).
    pub kind: u64,
    /// 0-based line of the symbol.
    pub line: usize,
    pub children: Vec<DocumentSymbol>,
}

/// One project-wide symbol search hit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolInfo {
    pub name: String,
    pub kind: u64,
    pub location: Location,
}

/// Provider capabilities advertised in the initialize result.
///
/// Only what the server actually said is recorded: a provider it did not
/// advertise is never listed, so the status line cannot promise a feature the
/// server will not answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerCapabilities {
    /// Advertised capabilities as stable, human-readable labels.
    labels: Vec<String>,
    /// textDocumentSync change kind: 1 full, 2 incremental.
    sync_kind: u8,
    /// Whether the server advertised `documentFormattingProvider`.
    document_formatting: bool,
    /// Whether the server advertised `rangeFormattingProvider`.
    range_formatting: bool,
}

impl ServerCapabilities {
    /// Read the capabilities object of an initialize result.
    pub fn parse(initialized: &Value) -> Self {
        let sync_kind = server_sync_kind(initialized);
        let mut labels = Vec::new();
        let mut document_formatting = false;
        let mut range_formatting = false;
        if let Some(map) = initialized["capabilities"].as_object() {
            for (key, value) in map {
                if key == "textDocumentSync" {
                    labels.push(
                        if sync_kind == 2 {
                            "incremental sync"
                        } else {
                            "full sync"
                        }
                        .to_string(),
                    );
                    continue;
                }
                // Booleans say yes/no; an object carries options and still
                // means the provider exists. Strings/numbers are not providers.
                let supported = value.as_bool().unwrap_or_else(|| value.is_object());
                if !supported {
                    continue;
                }
                if key == "documentFormattingProvider" {
                    document_formatting = true;
                }
                if key == "rangeFormattingProvider" {
                    range_formatting = true;
                }
                let base = key.strip_suffix("Provider").unwrap_or(key);
                labels.push(spaced_words(base));
            }
        }
        labels.sort();
        Self {
            labels,
            sync_kind,
            document_formatting,
            range_formatting,
        }
    }

    /// Advertised capability labels, sorted.
    pub fn labels(&self) -> &[String] {
        &self.labels
    }

    /// Whether the server advertised one label.
    pub fn supports(&self, label: &str) -> bool {
        self.labels.iter().any(|known| known == label)
    }

    /// The server's textDocumentSync change kind: 1 full, 2 incremental.
    pub fn sync_kind(&self) -> u8 {
        self.sync_kind
    }

    /// Whether the server advertised whole-document formatting.
    pub fn supports_document_formatting(&self) -> bool {
        self.document_formatting
    }

    /// Whether the server advertised range formatting.
    pub fn supports_range_formatting(&self) -> bool {
        self.range_formatting
    }

    /// One-line list for the status bar.
    pub fn summary(&self) -> String {
        self.labels.join(", ")
    }
}

/// `rangeFormatting` -> `range formatting`, `hover` -> `hover`.
fn spaced_words(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (index, c) in name.chars().enumerate() {
        if c.is_uppercase() {
            if index > 0 {
                out.push(' ');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// The capabilities this client advertises in the initialize request.
///
/// `publishDiagnostics` must be advertised: typescript-language-server only
/// publishes diagnostics when the client says it supports them.
fn client_capabilities() -> Value {
    json!({
        "workspace": {"workspaceFolders": true},
        "window": {"workDoneProgress": false},
        "textDocument": {
            "synchronization": {"dynamicRegistration": false},
            "definition": {"dynamicRegistration": false, "linkSupport": false},
            "publishDiagnostics": {"relatedInformation": true}
        }
    })
}

/// A running language server plus the shared state its reader thread fills.
pub struct LspClient {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    pending: Arc<Mutex<HashMap<u64, Sender<Value>>>>,
    diagnostics: Arc<Mutex<HashMap<PathBuf, Vec<Diagnostic>>>>,
    versions: Arc<Mutex<HashMap<PathBuf, i32>>>,
    /// Text last sent per document, for minimal incremental changes.
    sent_text: Mutex<HashMap<PathBuf, String>>,
    /// What the server advertised in its initialize result.
    capabilities: Mutex<ServerCapabilities>,
    next_id: Mutex<u64>,
}

impl LspClient {
    /// Spawn `command` and complete the initialize handshake for `root`.
    pub fn start(command: Command, root: &Path) -> Result<Self, String> {
        Self::start_with_options(command, root, Value::Null)
    }

    /// Spawn `command` and initialize it with server-specific options (for
    /// example the Kotlin server's active-variant analysis settings).
    pub fn start_with_options(
        command: Command,
        root: &Path,
        options: Value,
    ) -> Result<Self, String> {
        Self::start_with_options_cancellable(command, root, options, None)
    }

    /// Like [`Self::start_with_options`], but the initialize handshake stops
    /// promptly when `cancel` becomes true. Used by plugin verification so a
    /// hung server cannot keep a cancelled setup job alive.
    pub fn start_with_options_cancellable(
        mut command: Command,
        root: &Path,
        options: Value,
        cancel: Option<&AtomicBool>,
    ) -> Result<Self, String> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("could not start language server: {e}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "language server has no stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "language server has no stdout".to_string())?;

        let stdin = Arc::new(Mutex::new(stdin));
        let pending: Arc<Mutex<HashMap<u64, Sender<Value>>>> = Arc::default();
        let diagnostics: Arc<Mutex<HashMap<PathBuf, Vec<Diagnostic>>>> = Arc::default();
        let versions: Arc<Mutex<HashMap<PathBuf, i32>>> = Arc::default();

        {
            let pending = Arc::clone(&pending);
            let diagnostics = Arc::clone(&diagnostics);
            let versions = Arc::clone(&versions);
            let stdin = Arc::clone(&stdin);
            thread::spawn(move || {
                let mut reader = BufReader::new(stdout);
                while let Ok(Some(message)) = read_message(&mut reader) {
                    let id = message.get("id").cloned();
                    let method = message
                        .get("method")
                        .and_then(Value::as_str)
                        .map(str::to_string);

                    match (id, method) {
                        // A response to one of our requests.
                        (Some(id), None) => {
                            let Some(id) = id.as_u64() else { continue };
                            let waiter = pending.lock().ok().and_then(|mut p| p.remove(&id));
                            if let Some(waiter) = waiter {
                                let _ = waiter.send(message);
                            }
                        }
                        // A request from the server. Answer it so the server
                        // never blocks on us; unsupported methods get null.
                        (Some(id), Some(method)) => {
                            let params = message.get("params").cloned().unwrap_or(Value::Null);
                            let result = match method.as_str() {
                                "workspace/configuration" => {
                                    let count = params
                                        .get("items")
                                        .and_then(Value::as_array)
                                        .map_or(0, Vec::len);
                                    Value::Array(vec![Value::Null; count])
                                }
                                _ => Value::Null,
                            };
                            let reply = json!({"jsonrpc": "2.0", "id": id, "result": result});
                            if let Ok(mut stdin) = stdin.lock() {
                                let _ = write_message(&mut *stdin, &reply);
                            }
                        }
                        // A notification.
                        (None, Some(method)) if method == "textDocument/publishDiagnostics" => {
                            if let Some(params) = message.get("params") {
                                if let Some((path, list)) = parse_publish(params) {
                                    let published = params.get("version").and_then(Value::as_i64);
                                    let current = versions
                                        .lock()
                                        .ok()
                                        .and_then(|map| map.get(&path).copied());
                                    // A late publish for an older document version
                                    // must not overwrite diagnostics from newer
                                    // edits the client already sent.
                                    if !published_is_stale(published, current) {
                                        if let Ok(mut map) = diagnostics.lock() {
                                            map.insert(path, list);
                                        }
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                // The stream ended (the server exited or was killed): wake
                // every pending request now instead of letting each one hit
                // its timeout, so stale work cannot outlive its server.
                if let Ok(mut pending) = pending.lock() {
                    for (_, waiter) in pending.drain() {
                        let _ = waiter
                            .send(json!({"jsonrpc": "2.0", "error": "language server exited"}));
                    }
                }
            });
        }

        let client = Self {
            child,
            stdin,
            pending,
            diagnostics,
            versions,
            sent_text: Mutex::new(HashMap::new()),
            capabilities: Mutex::new(ServerCapabilities::default()),
            next_id: Mutex::new(0),
        };

        let root_uri = path_to_uri(root);
        let root_name = root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let init_options = if options.is_null() {
            json!({})
        } else {
            options
        };
        let initialized = client.request_cancellable(
            "initialize",
            json!({
                "processId": std::process::id(),
                "clientInfo": {"name": "Rust Studio", "version": env!("CARGO_PKG_VERSION")},
                "rootUri": root_uri,
                "workspaceFolders": [{"uri": root_uri, "name": root_name}],
                "initializationOptions": init_options,
                "capabilities": client_capabilities()
            }),
            Duration::from_secs(60),
            cancel,
        )?;
        if let Ok(mut capabilities) = client.capabilities.lock() {
            *capabilities = ServerCapabilities::parse(&initialized);
        }
        client.notify("initialized", json!({}))?;
        Ok(client)
    }

    /// Send one request and wait for its response, up to `timeout`.
    pub fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        self.request_cancellable(method, params, timeout, None)
    }

    /// Send one request and wait for its response, aborting within ~50 ms when
    /// `cancel` is set.
    pub fn request_cancellable(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        cancel: Option<&AtomicBool>,
    ) -> Result<Value, String> {
        let id = {
            let mut next = self
                .next_id
                .lock()
                .map_err(|_| "language server id counter poisoned".to_string())?;
            *next += 1;
            *next
        };
        let (tx, rx) = channel();
        self.pending
            .lock()
            .map_err(|_| "language server pending map poisoned".to_string())?
            .insert(id, tx);
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        let deadline = std::time::Instant::now() + timeout;
        let message = loop {
            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                if let Ok(mut pending) = self.pending.lock() {
                    pending.remove(&id);
                }
                return Err(format!("{method}: cancelled"));
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                if let Ok(mut pending) = self.pending.lock() {
                    pending.remove(&id);
                }
                return Err(format!("{method}: no response from language server"));
            }
            let wait = remaining.min(Duration::from_millis(50));
            match rx.recv_timeout(wait) {
                Ok(message) => break message,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    if let Ok(mut pending) = self.pending.lock() {
                        pending.remove(&id);
                    }
                    return Err(format!("{method}: no response from language server"));
                }
            }
        };
        if let Some(error) = message.get("error") {
            Err(format!("{method}: {error}"))
        } else {
            Ok(message.get("result").cloned().unwrap_or(Value::Null))
        }
    }

    /// Send a notification (no response expected).
    pub fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    /// Ask the server to shut down, then send the `exit` notification.
    /// The child process is reaped when this client is dropped.
    pub fn shutdown(&self) -> Result<(), String> {
        let _ = self.request("shutdown", Value::Null, std::time::Duration::from_secs(5));
        let _ = self.notify("exit", Value::Null);
        Ok(())
    }

    fn send(&self, message: Value) -> Result<(), String> {
        let mut stdin = self
            .stdin
            .lock()
            .map_err(|_| "language server stdin poisoned".to_string())?;
        write_message(&mut *stdin, &message)
            .map_err(|e| format!("could not write to language server: {e}"))
    }

    /// Tell the server a document is open. Versions start at 1.
    pub fn did_open(&self, path: &Path, language_id: &str, text: &str) -> Result<(), String> {
        if let Ok(mut versions) = self.versions.lock() {
            versions.insert(path.to_path_buf(), 1);
        }
        let result = self.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": path_to_uri(path),
                    "languageId": language_id,
                    "version": 1,
                    "text": text
                }
            }),
        );
        if result.is_ok() {
            if let Ok(mut texts) = self.sent_text.lock() {
                texts.insert(path.to_path_buf(), text.to_string());
            }
        }
        result
    }

    /// Change notification. When the server advertised incremental sync, send
    /// only the smallest changed range; otherwise replace the whole document.
    pub fn did_change(&self, path: &Path, text: &str) -> Result<(), String> {
        let version = {
            let mut versions = self
                .versions
                .lock()
                .map_err(|_| "language server versions poisoned".to_string())?;
            let version = versions.entry(path.to_path_buf()).or_insert(0);
            *version += 1;
            *version
        };
        let old = self
            .sent_text
            .lock()
            .ok()
            .and_then(|texts| texts.get(path).cloned());
        let sync_kind = self
            .capabilities
            .lock()
            .map(|capabilities| capabilities.sync_kind)
            .unwrap_or(1);
        let change = if sync_kind == 2 {
            old.as_deref().and_then(|old| incremental_change(old, text))
        } else {
            None
        };
        let content_changes = match change {
            Some(edit) => json!([{
                "range": {
                    "start": {"line": edit.start_line, "character": edit.start_col},
                    "end": {"line": edit.end_line, "character": edit.end_col}
                },
                "text": edit.new_text
            }]),
            None => json!([{"text": text}]),
        };
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": path_to_uri(path), "version": version},
                "contentChanges": content_changes
            }),
        )?;
        if let Ok(mut texts) = self.sent_text.lock() {
            texts.insert(path.to_path_buf(), text.to_string());
        }
        Ok(())
    }

    /// Tell the server its workspace settings changed, e.g. after the active
    /// Android variant switched source roots and classpath.
    pub fn did_change_configuration(&self, settings: Value) -> Result<(), String> {
        self.notify(
            "workspace/didChangeConfiguration",
            json!({"settings": settings}),
        )
    }

    pub fn did_close(&self, path: &Path) -> Result<(), String> {
        if let Ok(mut versions) = self.versions.lock() {
            versions.remove(path);
        }
        if let Ok(mut texts) = self.sent_text.lock() {
            texts.remove(path);
        }
        // Diagnostics belong to the open document: drop them on close so a
        // stale list cannot reappear if the file is reopened later.
        if let Ok(mut map) = self.diagnostics.lock() {
            map.remove(path);
        }
        self.notify(
            "textDocument/didClose",
            json!({"textDocument": {"uri": path_to_uri(path)}}),
        )
    }

    /// Ask for the definition at a 0-based LSP position.
    pub fn definition(
        &self,
        path: &Path,
        line: usize,
        character: usize,
    ) -> Result<Vec<Location>, String> {
        let result = self.request(
            "textDocument/definition",
            json!({
                "textDocument": {"uri": path_to_uri(path)},
                "position": {"line": line, "character": character}
            }),
            Duration::from_secs(10),
        )?;
        Ok(parse_locations(&result))
    }

    /// Latest diagnostics for one document. An empty list means clean.
    pub fn diagnostics_for(&self, path: &Path) -> Vec<Diagnostic> {
        self.diagnostics
            .lock()
            .ok()
            .and_then(|map| map.get(path).cloned())
            .unwrap_or_default()
    }

    /// Quick documentation at a 0-based LSP position.
    pub fn hover(
        &self,
        path: &Path,
        line: usize,
        character: usize,
    ) -> Result<Option<String>, String> {
        let result = self.request(
            "textDocument/hover",
            json!({
                "textDocument": {"uri": path_to_uri(path)},
                "position": {"line": line, "character": character}
            }),
            Duration::from_secs(10),
        )?;
        Ok(parse_hover(&result))
    }

    /// Every reference to the symbol at a 0-based LSP position.
    pub fn references(
        &self,
        path: &Path,
        line: usize,
        character: usize,
        include_declaration: bool,
    ) -> Result<Vec<Location>, String> {
        let result = self.request(
            "textDocument/references",
            json!({
                "textDocument": {"uri": path_to_uri(path)},
                "position": {"line": line, "character": character},
                "context": {"includeDeclaration": include_declaration}
            }),
            Duration::from_secs(10),
        )?;
        Ok(parse_locations(&result))
    }

    /// Whole-document formatting edits.
    pub fn formatting(&self, path: &Path) -> Result<Vec<TextEdit>, String> {
        let result = self.request(
            "textDocument/formatting",
            json!({
                "textDocument": {"uri": path_to_uri(path)},
                "options": {"tabSize": 4, "insertSpaces": true}
            }),
            Duration::from_secs(10),
        )?;
        Ok(parse_text_edits(&result))
    }

    /// Formatting edits for a character range, leaving the rest alone.
    ///
    /// Used by Reformat Code when there is a selection; servers that do not
    /// support `textDocument/rangeFormatting` answer with an error, which the
    /// caller can fall back from.
    pub fn range_formatting(
        &self,
        path: &Path,
        text: &str,
        start: usize,
        end: usize,
    ) -> Result<Vec<TextEdit>, String> {
        let (start_line, start_character) = position_at(text, start);
        let (end_line, end_character) = position_at(text, end);
        let result = self.request(
            "textDocument/rangeFormatting",
            json!({
                "textDocument": {"uri": path_to_uri(path)},
                "range": {
                    "start": {"line": start_line, "character": start_character},
                    "end": {"line": end_line, "character": end_character}
                },
                "options": {"tabSize": 4, "insertSpaces": true}
            }),
            Duration::from_secs(10),
        )?;
        Ok(parse_text_edits(&result))
    }

    /// Completion candidates at a 0-based LSP position.
    pub fn completion(
        &self,
        path: &Path,
        line: usize,
        character: usize,
    ) -> Result<Vec<CompletionItem>, String> {
        let result = self.request(
            "textDocument/completion",
            json!({
                "textDocument": {"uri": path_to_uri(path)},
                "position": {"line": line, "character": character},
                "context": {"triggerKind": 1}
            }),
            Duration::from_secs(10),
        )?;
        Ok(parse_completions(&result))
    }

    /// Quick fixes / intentions at a position, given the diagnostics there.
    pub fn code_actions(
        &self,
        path: &Path,
        line: usize,
        character: usize,
        diagnostics: &[Diagnostic],
    ) -> Result<Vec<CodeAction>, String> {
        let diagnostics: Vec<Value> = diagnostics
            .iter()
            .map(|diagnostic| {
                json!({
                    "range": {
                        "start": {"line": diagnostic.line, "character": diagnostic.start_col},
                        "end": {"line": diagnostic.line, "character": diagnostic.end_col}
                    },
                    "severity": severity_to_lsp(diagnostic.severity),
                    "message": diagnostic.message,
                    "source": diagnostic.source,
                })
            })
            .collect();
        let result = self.request(
            "textDocument/codeAction",
            json!({
                "textDocument": {"uri": path_to_uri(path)},
                "range": {
                    "start": {"line": line, "character": character},
                    "end": {"line": line, "character": character}
                },
                "context": {"diagnostics": diagnostics}
            }),
            Duration::from_secs(10),
        )?;
        Ok(parse_code_actions(&result))
    }

    /// Run a server-side command (the second half of some code actions).
    pub fn execute_command(&self, command: &str, arguments: Vec<Value>) -> Result<(), String> {
        self.request(
            "workspace/executeCommand",
            json!({"command": command, "arguments": arguments}),
            Duration::from_secs(10),
        )?;
        Ok(())
    }

    /// Rename the symbol at a position. `None` means the server declined.
    pub fn rename(
        &self,
        path: &Path,
        line: usize,
        character: usize,
        new_name: &str,
    ) -> Result<Option<WorkspaceEdit>, String> {
        let result = self.request(
            "textDocument/rename",
            json!({
                "textDocument": {"uri": path_to_uri(path)},
                "position": {"line": line, "character": character},
                "newName": new_name
            }),
            Duration::from_secs(10),
        )?;
        Ok(parse_workspace_edit(&result))
    }

    /// Parameter info for the call at a position.
    pub fn signature_help(
        &self,
        path: &Path,
        line: usize,
        character: usize,
    ) -> Result<Option<SignatureHelp>, String> {
        let result = self.request(
            "textDocument/signatureHelp",
            json!({
                "textDocument": {"uri": path_to_uri(path)},
                "position": {"line": line, "character": character}
            }),
            Duration::from_secs(10),
        )?;
        Ok(parse_signature_help(&result))
    }

    /// Hierarchical outline of one document.
    pub fn document_symbols(&self, path: &Path) -> Result<Vec<DocumentSymbol>, String> {
        let result = self.request(
            "textDocument/documentSymbol",
            json!({"textDocument": {"uri": path_to_uri(path)}}),
            Duration::from_secs(10),
        )?;
        Ok(parse_document_symbols(&result))
    }

    /// Project-wide symbol search.
    pub fn workspace_symbols(&self, query: &str) -> Result<Vec<SymbolInfo>, String> {
        let result = self.request(
            "workspace/symbol",
            json!({"query": query}),
            Duration::from_secs(10),
        )?;
        Ok(parse_symbol_infos(&result))
    }

    /// Whether the server process is still alive.
    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// What the server advertised it can do.
    pub fn capabilities(&self) -> ServerCapabilities {
        self.capabilities
            .lock()
            .map(|capabilities| capabilities.clone())
            .unwrap_or_default()
    }

    /// One-line provider summary for the status bar.
    pub fn capability_summary(&self) -> String {
        self.capabilities().summary()
    }

    /// Whether the server advertised whole-document formatting.
    pub fn supports_document_formatting(&self) -> bool {
        self.capabilities().supports_document_formatting()
    }

    /// Whether the server advertised range formatting.
    pub fn supports_range_formatting(&self) -> bool {
        self.capabilities().supports_range_formatting()
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Final path component, accepting both `/` and `\` separators.
pub fn file_name_of(path: &Path) -> Option<&str> {
    let name = path.file_name()?.to_str()?;
    let tail = name.rsplit(['/', '\\']).next().unwrap_or(name);
    (!tail.is_empty()).then_some(tail)
}

/// Language id for a conventional file name that has no useful suffix.
///
/// Recognized special names win over the suffix table, so `Dockerfile.json`
/// stays Docker rather than reaching a JSON provider.
pub fn special_basename_language(name: &str) -> Option<&'static str> {
    if name.eq_ignore_ascii_case("Dockerfile")
        || name
            .get(..11)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("Dockerfile."))
    {
        return Some("dockerfile");
    }
    if name.eq_ignore_ascii_case("Makefile") || name.eq_ignore_ascii_case("GNUmakefile") {
        return Some("makefile");
    }
    if name.eq_ignore_ascii_case("CMakeLists.txt") {
        return Some("cmake");
    }
    if name.eq_ignore_ascii_case(".editorconfig") {
        return Some("editorconfig");
    }
    if name.eq_ignore_ascii_case(".bashrc") || name.eq_ignore_ascii_case(".bash_profile") {
        return Some("bash");
    }
    if name.eq_ignore_ascii_case("BUILD") || name.eq_ignore_ascii_case("WORKSPACE") {
        return Some("starlark");
    }
    None
}

/// Language id for a file the client is willing to sync.
pub fn language_id(path: &Path) -> Option<&'static str> {
    // Conventional names have no extension or carry a suffix that does not
    // describe the language, so they win over the suffix table.
    if let Some(name) = file_name_of(path) {
        if let Some(language) = special_basename_language(name) {
            return Some(language);
        }
    }
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "kt" | "kts" => Some("kotlin"),
        "java" => Some("java"),
        "xml" => Some("xml"),
        "gradle" => Some("groovy"),
        "dart" => Some("dart"),
        "py" => Some("python"),
        "ts" | "tsx" => Some("typescript"),
        "js" | "jsx" | "mjs" | "cjs" => Some("javascript"),
        "json" | "jsonc" => Some("json"),
        "yaml" | "yml" => Some("yaml"),
        "html" | "htm" => Some("html"),
        "css" => Some("css"),
        "md" | "markdown" => Some("markdown"),
        "rs" => Some("rust"),
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => Some("cpp"),
        "c" => Some("c"),
        "sh" => Some("shellscript"),
        "toml" => Some("toml"),
        "go" => Some("go"),
        "rb" => Some("ruby"),
        "php" => Some("php"),
        "swift" => Some("swift"),
        "cs" => Some("csharp"),
        "lua" => Some("lua"),
        "sql" => Some("sql"),
        "vue" => Some("vue"),
        "svelte" => Some("svelte"),
        "scss" => Some("scss"),
        "less" => Some("less"),
        "astro" => Some("astro"),
        "scala" | "sbt" | "sc" => Some("scala"),
        "ex" | "exs" => Some("elixir"),
        "hs" | "lhs" => Some("haskell"),
        "zig" => Some("zig"),
        "nix" => Some("nix"),
        "ml" | "mli" => Some("ocaml"),
        "fs" | "fsi" | "fsx" | "fsscript" => Some("fsharp"),
        "clj" | "cljs" | "cljc" | "edn" => Some("clojure"),
        "asm" | "s" => Some("asm"),
        "tex" | "bib" | "sty" | "cls" => Some("latex"),
        "typ" => Some("typst"),
        "prisma" => Some("prisma"),
        "f" | "for" | "f77" | "f90" | "f95" | "f03" | "f08" => Some("fortran"),
        "gleam" => Some("gleam"),
        "vim" => Some("vim"),
        "sol" => Some("solidity"),
        "rst" => Some("rst"),
        "cmake" => Some("cmake"),
        "r" => Some("r"),
        "pl" | "pm" | "t" => Some("perl"),
        "elm" => Some("elm"),
        "purs" => Some("purescript"),
        "jsonnet" | "libsonnet" => Some("jsonnet"),
        "cue" => Some("cue"),
        "robot" => Some("robotframework"),
        "bicep" => Some("bicep"),
        "luau" => Some("luau"),
        "vhd" | "vhdl" => Some("vhdl"),
        "v" | "sv" | "vh" => Some("verilog"),
        "erl" | "hrl" => Some("erlang"),
        _ => None,
    }
}

/// The worst severity per 0-based line, for gutter markers. A diagnostic that
/// spans several lines marks every line it covers.
pub fn worst_per_line(diagnostics: &[Diagnostic]) -> HashMap<usize, Severity> {
    let mut out: HashMap<usize, Severity> = HashMap::new();
    for diagnostic in diagnostics {
        let last = diagnostic.end_line.max(diagnostic.line);
        for line in diagnostic.line..=last {
            out.entry(line)
                .and_modify(|severity| *severity = (*severity).min(diagnostic.severity))
                .or_insert(diagnostic.severity);
        }
    }
    out
}

/// Local inspection findings for one buffer, as editor diagnostics.
///
/// The standalone engine (`crate::inspections`) runs on the buffer text, so
/// these update on every change even when no language server is configured.
/// Findings are line-level: the range spans the whole line (UTF-16 columns,
/// as LSP expects) and the source names the rule.
pub fn local_diagnostics(text: &str, extension: &str) -> Vec<Diagnostic> {
    crate::inspections::inspect(text, extension)
        .into_iter()
        .map(|finding| {
            let line = finding.line.saturating_sub(1);
            Diagnostic {
                line,
                end_line: line,
                start_col: 0,
                end_col: line_width_utf16(text, line),
                severity: match finding.severity {
                    crate::inspections::Severity::Error => Severity::Error,
                    crate::inspections::Severity::Warning => Severity::Warning,
                    crate::inspections::Severity::WeakWarning => Severity::Info,
                    crate::inspections::Severity::Hint => Severity::Hint,
                },
                message: finding.message,
                source: Some(format!("inspection:{}", finding.rule)),
            }
        })
        .collect()
}

/// Merge server diagnostics with local inspection diagnostics.
///
/// Both lists are kept (they can describe different problems on the same
/// line); an exact duplicate is shown once. The result is sorted by line and
/// column so the editor's marker order is stable.
pub fn merged_diagnostics(server: &[Diagnostic], local: &[Diagnostic]) -> Vec<Diagnostic> {
    let mut merged: Vec<Diagnostic> = server.to_vec();
    for diagnostic in local {
        if !merged.contains(diagnostic) {
            merged.push(diagnostic.clone());
        }
    }
    merged.sort_by_key(|diagnostic| {
        (
            diagnostic.line,
            diagnostic.start_col,
            diagnostic.end_line,
            diagnostic.end_col,
        )
    });
    merged
}

/// UTF-16 width of one 0-based line, for a line-level diagnostic range.
fn line_width_utf16(text: &str, line: usize) -> usize {
    text.lines()
        .nth(line)
        .map(|line| line.chars().map(char::len_utf16).sum())
        .unwrap_or(0)
}

/// Convert a character offset into the file into a 0-based LSP position.
/// Columns count UTF-16 code units, as the LSP default requires.
pub fn position_at(text: &str, offset: usize) -> (usize, usize) {
    let offset = offset.min(text.chars().count());
    let mut line = 0;
    let mut line_start = 0;
    for (index, ch) in text.chars().enumerate() {
        if index >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            line_start = index + 1;
        }
    }
    let character = text
        .chars()
        .skip(line_start)
        .take(offset - line_start)
        .map(char::len_utf16)
        .sum();
    (line, character)
}

/// Inverse of [`position_at`]: a 0-based LSP position to a character offset.
/// Characters past the end of a line clamp to the line end.
pub fn offset_at(text: &str, line: usize, character: usize) -> usize {
    let mut offset = 0;
    for (index, raw) in text.split_inclusive('\n').enumerate() {
        if index == line {
            let mut units = 0;
            for ch in raw.chars() {
                if units >= character || ch == '\n' {
                    return offset;
                }
                units += ch.len_utf16();
                offset += 1;
            }
            return offset;
        }
        offset += raw.chars().count();
    }
    offset
}

/// Apply server edits to `text`. Edits are applied from the end backwards so
/// earlier ranges stay valid; `None` means a range was outside the document.
pub fn apply_text_edits(text: &str, edits: &[TextEdit]) -> Option<String> {
    let length = text.chars().count();
    let mut ranges: Vec<(usize, usize, &str)> = edits
        .iter()
        .map(|edit| {
            (
                offset_at(text, edit.start_line, edit.start_col),
                offset_at(text, edit.end_line, edit.end_col),
                edit.new_text.as_str(),
            )
        })
        .collect();
    if ranges
        .iter()
        .any(|(start, end, _)| start > end || *end > length)
    {
        return None;
    }
    ranges.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut chars: Vec<char> = text.chars().collect();
    for (start, end, new_text) in ranges {
        chars.splice(start..end, new_text.chars());
    }
    Some(chars.into_iter().collect())
}

/// Resolve every file of a workspace edit before any of it is written.
///
/// `read` supplies the current text of a path - an open buffer's text wins
/// over disk - and returns `None` when the path cannot be edited. A path that
/// appears more than once is chained in order: its later edits apply to the
/// result of the earlier ones. The manifest is one `(path, new text)` entry
/// per changed file, in first-touch order; a file whose text would not change
/// is left out. `Err` names the first unresolved target: the caller must not
/// write anything.
pub fn stage_workspace_edit(
    edit: &WorkspaceEdit,
    mut read: impl FnMut(&Path) -> Option<String>,
) -> Result<Vec<(PathBuf, String)>, String> {
    // (path, text it had before this edit, text after the edits so far)
    let mut staged: Vec<(PathBuf, String, String)> = Vec::new();
    for (path, edits) in &edit.changes {
        let index = staged.iter().position(|(seen, _, _)| seen == path);
        let text = match index {
            Some(index) => staged[index].2.clone(),
            None => read(path).ok_or_else(|| {
                format!(
                    "{}: edit target is not open and cannot be read",
                    path.display()
                )
            })?,
        };
        let Some(after) = apply_text_edits(&text, edits) else {
            return Err(format!("Invalid edit range for {}", path.display()));
        };
        match index {
            Some(index) => staged[index].2 = after,
            None => staged.push((path.clone(), text, after)),
        }
    }
    Ok(staged
        .into_iter()
        .filter(|(_, before, after)| before != after)
        .map(|(path, _, after)| (path, after))
        .collect())
}

/// Accept one completion: returns the new text and the caret offset after it.
/// Uses the server's exact edit range when present, otherwise replaces the
/// identifier prefix before the caret.
pub fn apply_completion(
    text: &str,
    caret: usize,
    item: &CompletionItem,
) -> Option<(String, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let caret = caret.min(chars.len());
    if let Some(edit) = &item.text_edit {
        let start = offset_at(text, edit.start_line, edit.start_col);
        let end = offset_at(text, edit.end_line, edit.end_col);
        if start > end || end > chars.len() {
            return None;
        }
        let mut out = chars;
        out.splice(start..end, edit.new_text.chars());
        let caret = start + edit.new_text.chars().count();
        return Some((out.into_iter().collect(), caret));
    }
    let mut start = caret;
    while start > 0 && (chars[start - 1].is_alphanumeric() || chars[start - 1] == '_') {
        start -= 1;
    }
    let insert = if item.insert_text.is_empty() {
        item.label.clone()
    } else {
        item.insert_text.clone()
    };
    let mut out: Vec<char> = chars[..start].to_vec();
    out.extend(insert.chars());
    out.extend_from_slice(&chars[caret..]);
    let caret = start + insert.chars().count();
    Some((out.into_iter().collect(), caret))
}

/// The smallest single edit turning `old` into `new`, in LSP coordinates.
/// `None` when the texts are equal. Used for incremental document sync.
pub fn incremental_change(old: &str, new: &str) -> Option<TextEdit> {
    if old == new {
        return None;
    }
    let old_chars: Vec<char> = old.chars().collect();
    let new_chars: Vec<char> = new.chars().collect();
    let mut prefix = 0;
    while prefix < old_chars.len()
        && prefix < new_chars.len()
        && old_chars[prefix] == new_chars[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_chars.len() - prefix
        && suffix < new_chars.len() - prefix
        && old_chars[old_chars.len() - 1 - suffix] == new_chars[new_chars.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let start = position_at(old, prefix);
    let end = position_at(old, old_chars.len() - suffix);
    Some(TextEdit {
        start_line: start.0,
        start_col: start.1,
        end_line: end.0,
        end_col: end.1,
        new_text: new_chars[prefix..new_chars.len() - suffix].iter().collect(),
    })
}

/// The server's textDocumentSync change kind from its initialize result:
/// 1 (full, default) or 2 (incremental). 3 (none) is treated as full.
fn server_sync_kind(initialized: &Value) -> u8 {
    let sync = &initialized["capabilities"]["textDocumentSync"];
    let kind = sync
        .as_u64()
        .or_else(|| sync["change"].as_u64())
        .unwrap_or(1);
    if kind == 2 {
        2
    } else {
        1
    }
}

/// `file:///D:/dir/name.kt`, percent-encoded where needed.
pub fn path_to_uri(path: &Path) -> String {
    let mut text = path.to_string_lossy().replace('\\', "/");
    if !text.starts_with('/') {
        text.insert(0, '/');
    }
    format!("file://{}", percent_encode(&text))
}

/// Inverse of [`path_to_uri`].
pub fn uri_to_path(uri: &str) -> PathBuf {
    let rest = uri.strip_prefix("file://").unwrap_or(uri);
    let decoded = percent_decode(rest);
    if cfg!(windows) {
        PathBuf::from(decoded.trim_start_matches('/').replace('/', "\\"))
    } else {
        PathBuf::from(decoded)
    }
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(value) = u8::from_str_radix(&input[index + 1..index + 3], 16) {
                out.push(value);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn write_message(writer: &mut impl Write, message: &Value) -> std::io::Result<()> {
    let body = serde_json::to_vec(message)?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

fn read_message(reader: &mut impl BufRead) -> std::io::Result<Option<Value>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length:") {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let length = length.ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "missing Content-Length")
    })?;
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body)?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// Whether a published diagnostic list is older than the document version
/// last sent. Diagnostics without a version are accepted because several
/// servers omit it.
fn published_is_stale(published: Option<i64>, current: Option<i32>) -> bool {
    match (published, current) {
        (Some(published), Some(current)) => published < i64::from(current),
        _ => false,
    }
}

fn parse_publish(params: &Value) -> Option<(PathBuf, Vec<Diagnostic>)> {
    let uri = params.get("uri")?.as_str()?;
    let list = params.get("diagnostics")?.as_array()?;
    let diagnostics = list
        .iter()
        .map(|item| {
            let start = &item["range"]["start"];
            let end = &item["range"]["end"];
            Diagnostic {
                line: start["line"].as_u64().unwrap_or(0) as usize,
                end_line: end["line"].as_u64().unwrap_or(0) as usize,
                start_col: start["character"].as_u64().unwrap_or(0) as usize,
                end_col: end["character"].as_u64().unwrap_or(0) as usize,
                severity: item["severity"]
                    .as_u64()
                    .map(Severity::from_lsp)
                    .unwrap_or(Severity::Warning),
                message: item["message"].as_str().unwrap_or_default().to_string(),
                source: item["source"].as_str().map(str::to_string),
            }
        })
        .collect();
    Some((uri_to_path(uri), diagnostics))
}

fn parse_hover(value: &Value) -> Option<String> {
    let contents = value.get("contents")?;
    let text = match contents {
        Value::String(text) => text.clone(),
        Value::Object(map) => map
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        Value::Array(items) => {
            let parts: Vec<&str> = items
                .iter()
                .filter_map(|item| match item {
                    Value::String(text) => Some(text.as_str()),
                    Value::Object(map) => map.get("value").and_then(Value::as_str),
                    _ => None,
                })
                .collect();
            parts.join("\n")
        }
        _ => return None,
    };
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

fn parse_text_edits(value: &Value) -> Vec<TextEdit> {
    value
        .as_array()
        .map(|items| items.iter().filter_map(parse_text_edit).collect())
        .unwrap_or_default()
}

fn parse_text_edit(value: &Value) -> Option<TextEdit> {
    let new_text = value["newText"].as_str()?.to_string();
    // Plain TextEdit {range, newText} or InsertReplaceEdit {insert, replace, newText}.
    let range = if value["range"].is_object() {
        &value["range"]
    } else if value["insert"].is_object() {
        &value["insert"]
    } else {
        return None;
    };
    let start = &range["start"];
    let end = &range["end"];
    Some(TextEdit {
        start_line: start["line"].as_u64()? as usize,
        start_col: start["character"].as_u64()? as usize,
        end_line: end["line"].as_u64()? as usize,
        end_col: end["character"].as_u64()? as usize,
        new_text,
    })
}

fn parse_completions(value: &Value) -> Vec<CompletionItem> {
    let items = match value {
        Value::Array(items) => items.as_slice(),
        Value::Object(map) => map
            .get("items")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]),
        _ => return Vec::new(),
    };
    items
        .iter()
        .filter_map(|item| {
            let label = item["label"].as_str()?.to_string();
            Some(CompletionItem {
                detail: item["detail"].as_str().map(str::to_string),
                insert_text: item["insertText"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| label.clone()),
                text_edit: parse_text_edit(&item["textEdit"]),
                label,
            })
        })
        .collect()
}

fn severity_to_lsp(severity: Severity) -> u64 {
    match severity {
        Severity::Error => 1,
        Severity::Warning => 2,
        Severity::Info => 3,
        Severity::Hint => 4,
    }
}

fn parse_code_actions(value: &Value) -> Vec<CodeAction> {
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let title = item["title"].as_str()?.to_string();
            // Top-level Command form: {title, command: "name", arguments}.
            if item["command"].is_string() {
                return Some(CodeAction {
                    title,
                    kind: None,
                    edit: None,
                    command: Some(CommandAction {
                        command: item["command"].as_str()?.to_string(),
                        arguments: item["arguments"].as_array().cloned().unwrap_or_default(),
                    }),
                });
            }
            // CodeAction form, optionally with a nested command.
            let command = &item["command"];
            Some(CodeAction {
                title,
                kind: item["kind"].as_str().map(str::to_string),
                edit: parse_workspace_edit(&item["edit"]),
                command: command["command"].as_str().map(|name| CommandAction {
                    command: name.to_string(),
                    arguments: command["arguments"].as_array().cloned().unwrap_or_default(),
                }),
            })
        })
        .collect()
}

fn parse_workspace_edit(value: &Value) -> Option<WorkspaceEdit> {
    let mut changes = Vec::new();
    if let Some(map) = value.get("changes").and_then(Value::as_object) {
        for (uri, edits) in map {
            changes.push((uri_to_path(uri), parse_text_edits(edits)));
        }
    }
    if let Some(items) = value.get("documentChanges").and_then(Value::as_array) {
        for item in items {
            let Some(uri) = item["textDocument"]["uri"].as_str() else {
                continue;
            };
            changes.push((uri_to_path(uri), parse_text_edits(&item["edits"])));
        }
    }
    if changes.is_empty() {
        None
    } else {
        Some(WorkspaceEdit { changes })
    }
}

fn parse_signature_help(value: &Value) -> Option<SignatureHelp> {
    let signatures: Vec<String> = value
        .get("signatures")?
        .as_array()?
        .iter()
        .filter_map(|item| item["label"].as_str().map(str::to_string))
        .collect();
    if signatures.is_empty() {
        return None;
    }
    let active_signature =
        (value["activeSignature"].as_u64().unwrap_or(0) as usize).min(signatures.len() - 1);
    let active_parameter = value["activeParameter"].as_u64().map(|v| v as usize);
    Some(SignatureHelp {
        signatures,
        active_signature,
        active_parameter,
    })
}

fn parse_document_symbols(value: &Value) -> Vec<DocumentSymbol> {
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    items.iter().filter_map(parse_document_symbol).collect()
}

fn parse_document_symbol(value: &Value) -> Option<DocumentSymbol> {
    let name = value["name"].as_str()?.to_string();
    let kind = value["kind"].as_u64().unwrap_or(0);
    // DocumentSymbol carries selectionRange; flat SymbolInformation carries location.
    let line = value["selectionRange"]["start"]["line"]
        .as_u64()
        .or_else(|| value["range"]["start"]["line"].as_u64())
        .or_else(|| value["location"]["range"]["start"]["line"].as_u64())
        .unwrap_or(0) as usize;
    let children = value["children"]
        .as_array()
        .map(|items| items.iter().filter_map(parse_document_symbol).collect())
        .unwrap_or_default();
    Some(DocumentSymbol {
        name,
        kind,
        line,
        children,
    })
}

fn parse_symbol_infos(value: &Value) -> Vec<SymbolInfo> {
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let name = item["name"].as_str()?.to_string();
            let kind = item["kind"].as_u64().unwrap_or(0);
            let uri = item["location"]["uri"].as_str()?;
            let start = &item["location"]["range"]["start"];
            Some(SymbolInfo {
                name,
                kind,
                location: Location {
                    path: uri_to_path(uri),
                    line: start["line"].as_u64().unwrap_or(0) as usize,
                    character: start["character"].as_u64().unwrap_or(0) as usize,
                },
            })
        })
        .collect()
}

fn parse_locations(result: &Value) -> Vec<Location> {
    match result {
        Value::Array(items) => items.iter().filter_map(parse_location).collect(),
        other => parse_location(other).into_iter().collect(),
    }
}

fn parse_location(value: &Value) -> Option<Location> {
    if let Some(uri) = value.get("uri").and_then(Value::as_str) {
        let start = &value["range"]["start"];
        return Some(Location {
            path: uri_to_path(uri),
            line: start["line"].as_u64()? as usize,
            character: start["character"].as_u64()? as usize,
        });
    }
    // LocationLink
    let uri = value.get("targetUri").and_then(Value::as_str)?;
    let start = &value["targetSelectionRange"]["start"];
    Some(Location {
        path: uri_to_path(uri),
        line: start["line"].as_u64()? as usize,
        character: start["character"].as_u64()? as usize,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_diagnostics_older_than_the_document_version_are_stale() {
        assert!(published_is_stale(Some(1), Some(2)));
        assert!(!published_is_stale(Some(2), Some(2)));
        assert!(!published_is_stale(Some(3), Some(2)));
        // Missing version or no sent version: accepted as before.
        assert!(!published_is_stale(None, Some(2)));
        assert!(!published_is_stale(Some(1), None));
    }

    #[test]
    fn framing_roundtrip() {
        let message = json!({"jsonrpc": "2.0", "method": "x", "params": {"a": 1}});
        let mut buffer = Vec::new();
        write_message(&mut buffer, &message).unwrap();
        assert!(buffer.starts_with(b"Content-Length: "));
        let mut reader = BufReader::new(buffer.as_slice());
        assert_eq!(read_message(&mut reader).unwrap().unwrap(), message);
    }

    #[test]
    fn start_explains_a_missing_server_binary() {
        // An unavailable provider must fail with a readable reason instead of
        // panicking; the studio records it, disables the integration and keeps
        // editing.
        let command = Command::new("rstudio-definitely-missing-lsp-server");
        let Err(error) = LspClient::start(command, std::env::temp_dir().as_path()) else {
            panic!("a missing server binary must not start a client");
        };
        assert!(error.contains("could not start language server"), "{error}");
    }

    #[test]
    fn file_uri_preserves_spaces_and_drive() {
        let path = Path::new("D:\\PROJECTS\\ANDROID STUDIO RUST PORT\\src\\main.kt");
        let uri = path_to_uri(path);
        assert_eq!(
            uri,
            "file:///D:/PROJECTS/ANDROID%20STUDIO%20RUST%20PORT/src/main.kt"
        );
        #[cfg(windows)]
        assert_eq!(uri_to_path(&uri), path);
    }

    #[test]
    fn position_counts_utf16_units() {
        let text = "a\nb\u{1F600}c";
        assert_eq!(position_at(text, 0), (0, 0));
        // After 'b' (char offset 3): line 1, column 1.
        assert_eq!(position_at(text, 3), (1, 1));
        // After the emoji (char offset 4): the emoji is two UTF-16 units.
        assert_eq!(position_at(text, 4), (1, 3));
        // Past the end clamps instead of panicking.
        assert_eq!(position_at(text, 99), (1, 4));
    }

    #[test]
    fn diagnostics_parse_and_rank() {
        let params = json!({
            "uri": "file:///D:/x/Sample.kt",
            "diagnostics": [
                {"range": {"start": {"line": 2, "character": 1}, "end": {"line": 2, "character": 4}}, "severity": 2, "message": "warn"},
                {"range": {"start": {"line": 2, "character": 1}, "end": {"line": 2, "character": 4}}, "severity": 1, "message": "err"}
            ]
        });
        let (path, diagnostics) = parse_publish(&params).unwrap();
        assert!(path.ends_with("Sample.kt"));
        assert_eq!(diagnostics.len(), 2);
        // The exact range survives the parse.
        assert_eq!(diagnostics[0].line, 2);
        assert_eq!(diagnostics[0].end_line, 2);
        assert_eq!(diagnostics[0].start_col, 1);
        assert_eq!(diagnostics[0].end_col, 4);
        let worst = worst_per_line(&diagnostics);
        assert_eq!(worst.get(&2), Some(&Severity::Error));
    }

    #[test]
    fn a_multiline_diagnostic_keeps_its_exact_range() {
        let params = json!({
            "uri": "file:///D:/x/Sample.kt",
            "diagnostics": [
                {"range": {"start": {"line": 2, "character": 5}, "end": {"line": 4, "character": 10}}, "severity": 1, "message": "multi"}
            ]
        });
        let (_, diagnostics) = parse_publish(&params).unwrap();
        assert_eq!(diagnostics[0].line, 2);
        assert_eq!(diagnostics[0].end_line, 4);
        assert_eq!(diagnostics[0].start_col, 5);
        assert_eq!(diagnostics[0].end_col, 10);

        // Every covered line gets the gutter marker; nothing past the range.
        let worst = worst_per_line(&diagnostics);
        for line in 2..=4 {
            assert_eq!(worst.get(&line), Some(&Severity::Error), "line {line}");
        }
        assert_eq!(worst.get(&5), None);
    }

    #[test]
    fn locations_parse_array_object_and_link() {
        let array = json!([
            {"uri": "file:///D:/a.kt", "range": {"start": {"line": 1, "character": 2}, "end": {"line": 1, "character": 5}}},
            {"targetUri": "file:///D:/b.kt", "targetSelectionRange": {"start": {"line": 3, "character": 0}, "end": {"line": 3, "character": 4}}}
        ]);
        let locations = parse_locations(&array);
        assert_eq!(locations.len(), 2);
        assert_eq!(locations[0].line, 1);
        assert!(locations[1].path.ends_with("b.kt"));
        assert_eq!(locations[1].line, 3);

        let single = json!({"uri": "file:///D:/c.kt", "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}}});
        assert_eq!(parse_locations(&single).len(), 1);
        assert!(parse_locations(&Value::Null).is_empty());
    }

    #[test]
    fn offset_at_counts_utf16_units() {
        let text = "a\u{1F600}b\nc";
        // The emoji is one char but two UTF-16 units.
        assert_eq!(offset_at(text, 0, 3), 2);
        assert_eq!(offset_at(text, 1, 0), 4);
        // Past the end of a line clamps to its end.
        assert_eq!(offset_at(text, 0, 99), 3);
    }

    #[test]
    fn text_edits_apply_backwards() {
        let text = "line one\nline two\nline three";
        let edits = vec![
            TextEdit {
                start_line: 2,
                start_col: 0,
                end_line: 2,
                end_col: 4,
                new_text: "LINE".to_string(),
            },
            TextEdit {
                start_line: 0,
                start_col: 5,
                end_line: 0,
                end_col: 8,
                new_text: "1".to_string(),
            },
        ];
        assert_eq!(
            apply_text_edits(text, &edits).unwrap(),
            "line 1\nline two\nLINE three"
        );
        let outside = vec![TextEdit {
            start_line: 9,
            start_col: 0,
            end_line: 9,
            end_col: 1,
            new_text: "x".to_string(),
        }];
        assert!(apply_text_edits(text, &outside).is_some());
    }

    fn workspace_edit(changes: Vec<(&str, Vec<TextEdit>)>) -> WorkspaceEdit {
        WorkspaceEdit {
            changes: changes
                .into_iter()
                .map(|(path, edits)| (PathBuf::from(path), edits))
                .collect(),
        }
    }

    fn insert(line: usize, new_text: &str) -> TextEdit {
        TextEdit {
            start_line: line,
            start_col: 0,
            end_line: line,
            end_col: 0,
            new_text: new_text.to_string(),
        }
    }

    #[test]
    fn workspace_edit_stages_only_changed_files() {
        let edit = workspace_edit(vec![
            ("A.kt", vec![insert(0, "1")]),
            ("B.kt", vec![insert(0, "")]), // resolves to the same text
        ]);
        let staged = stage_workspace_edit(&edit, |path| {
            Some(if path == Path::new("A.kt") {
                "one\n".to_string()
            } else {
                "two\n".to_string()
            })
        })
        .unwrap();
        assert_eq!(staged, vec![(PathBuf::from("A.kt"), "1one\n".to_string())]);
    }

    #[test]
    fn workspace_edit_refuses_one_bad_range() {
        // The second file's range ends before it starts; the first is valid.
        let edit = workspace_edit(vec![
            ("A.kt", vec![insert(0, "x")]),
            (
                "B.kt",
                vec![TextEdit {
                    start_line: 1,
                    start_col: 0,
                    end_line: 0,
                    end_col: 0,
                    new_text: "y".to_string(),
                }],
            ),
        ]);
        let error = stage_workspace_edit(&edit, |_| Some("abc\ndef".to_string())).unwrap_err();
        assert!(error.contains("B.kt"), "{error}");
    }

    #[test]
    fn workspace_edit_refuses_unreadable_target() {
        let edit = workspace_edit(vec![
            ("A.kt", vec![insert(0, "x")]),
            ("Gone.kt", vec![insert(0, "y")]),
        ]);
        let error = stage_workspace_edit(&edit, |path| {
            (path == Path::new("A.kt")).then(|| "abc".to_string())
        })
        .unwrap_err();
        assert!(error.contains("Gone.kt"), "{error}");
        assert!(error.contains("cannot be read"), "{error}");
    }

    #[test]
    fn workspace_edit_chains_repeated_paths() {
        let replace = |new_text: &str| TextEdit {
            start_line: 0,
            start_col: 0,
            end_line: 0,
            end_col: 1,
            new_text: new_text.to_string(),
        };
        let edit = workspace_edit(vec![
            ("A.kt", vec![replace("b")]),
            ("A.kt", vec![replace("c")]),
        ]);
        let staged = stage_workspace_edit(&edit, |_| Some("a".to_string())).unwrap();
        assert_eq!(staged, vec![(PathBuf::from("A.kt"), "c".to_string())]);
    }

    #[test]
    fn hover_parses_string_markup_and_array() {
        assert_eq!(parse_hover(&json!({"contents": "plain"})).unwrap(), "plain");
        assert_eq!(
            parse_hover(&json!({"contents": {"kind": "markdown", "value": "**bold**"}})).unwrap(),
            "**bold**"
        );
        assert_eq!(
            parse_hover(&json!({"contents": ["a", {"value": "b"}]})).unwrap(),
            "a\nb"
        );
        assert!(parse_hover(&json!({"contents": ""})).is_none());
        assert!(parse_hover(&Value::Null).is_none());
    }

    #[test]
    fn completions_parse_list_and_array_forms() {
        let list = json!({"isIncomplete": false, "items": [
            {"label": "missing", "detail": "fun missing()", "textEdit": {"range": {"start": {"line": 1, "character": 4}, "end": {"line": 1, "character": 11}}, "newText": "missing"}},
            {"label": "main", "insertText": "main()"}
        ]});
        let items = parse_completions(&list);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].label, "missing");
        assert_eq!(items[0].text_edit.as_ref().unwrap().start_col, 4);
        assert_eq!(items[1].insert_text, "main()");

        let array = json!([{"label": "only"}]);
        assert_eq!(parse_completions(&array).len(), 1);
        assert!(parse_completions(&Value::Null).is_empty());
    }

    #[test]
    fn completion_applies_exact_edit_or_word_prefix() {
        let text = "fun main() {\n    miss\n}\n";
        let caret = 21; // after "miss"
        let exact = CompletionItem {
            label: "missing".to_string(),
            detail: None,
            insert_text: "missing".to_string(),
            text_edit: Some(TextEdit {
                start_line: 1,
                start_col: 4,
                end_line: 1,
                end_col: 8,
                new_text: "missing()".to_string(),
            }),
        };
        let (new, new_caret) = apply_completion(text, caret, &exact).unwrap();
        assert_eq!(new, "fun main() {\n    missing()\n}\n");
        assert_eq!(new_caret, 26);

        let fallback = CompletionItem {
            label: "missing".to_string(),
            detail: None,
            insert_text: "missing".to_string(),
            text_edit: None,
        };
        let (new, new_caret) = apply_completion(text, caret, &fallback).unwrap();
        assert_eq!(new, "fun main() {\n    missing\n}\n");
        assert_eq!(new_caret, 24);
    }

    #[test]
    fn code_actions_parse_edits_and_commands() {
        let value = json!([
            {"title": "Replace", "kind": "quickfix", "edit": {"changes": {"file:///D:/a.kt": [{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}}, "newText": "main"}]}}},
            {"title": "Run command", "command": "org.example.fix", "arguments": [1]},
            {"title": "Nested", "edit": {"documentChanges": [{"textDocument": {"uri": "file:///D:/b.kt"}, "edits": [{"range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 1}}, "newText": "x"}]}]}, "command": {"command": "nested.cmd", "arguments": []}}
        ]);
        let actions = parse_code_actions(&value);
        assert_eq!(actions.len(), 3);
        let edit = actions[0].edit.as_ref().unwrap();
        assert_eq!(edit.changes[0].0, uri_to_path("file:///D:/a.kt"));
        assert_eq!(
            actions[1].command.as_ref().unwrap().command,
            "org.example.fix"
        );
        assert_eq!(
            actions[2].edit.as_ref().unwrap().changes[0].1[0].start_line,
            1
        );
        assert_eq!(actions[2].command.as_ref().unwrap().command, "nested.cmd");
        assert_eq!(severity_to_lsp(Severity::Error), 1);
    }

    #[test]
    fn signature_help_parse_clamps_active() {
        let value =
            json!({"signatures": [{"label": "a()"}], "activeSignature": 9, "activeParameter": 1});
        let help = parse_signature_help(&value).unwrap();
        assert_eq!(help.active_signature, 0);
        assert_eq!(help.active_parameter, Some(1));
        assert!(parse_signature_help(&json!({"signatures": []})).is_none());
        assert!(parse_signature_help(&Value::Null).is_none());
    }

    #[test]
    fn incremental_change_reconstructs_new_text() {
        let cases = [
            ("fun main() {}", "fun main() { }"),
            ("abc", "abc\n"),
            ("abc\n", "abc"),
            ("line\n", "line\nnew\n"),
            ("a\u{1F600}b", "a\u{1F600}xb"),
            ("", "hello"),
            ("hello", ""),
            ("fun  main", "fun main"),
        ];
        for (old, new) in cases {
            match incremental_change(old, new) {
                Some(edit) => {
                    assert_eq!(
                        apply_text_edits(old, &[edit]).unwrap(),
                        new,
                        "old={old:?} new={new:?}"
                    );
                }
                None => assert_eq!(old, new),
            }
        }
        assert!(incremental_change("same", "same").is_none());
    }

    #[test]
    fn server_sync_kind_reads_number_and_object() {
        assert_eq!(
            server_sync_kind(&json!({"capabilities": {"textDocumentSync": 2}})),
            2
        );
        assert_eq!(
            server_sync_kind(&json!({"capabilities": {"textDocumentSync": {"change": 2}}})),
            2
        );
        assert_eq!(
            server_sync_kind(&json!({"capabilities": {"textDocumentSync": 1}})),
            1
        );
        assert_eq!(server_sync_kind(&json!({"capabilities": {}})), 1);
    }

    #[test]
    fn capabilities_list_only_what_the_server_advertised() {
        let initialized = json!({"capabilities": {
            "textDocumentSync": {"change": 2},
            "hoverProvider": true,
            "definitionProvider": true,
            "referencesProvider": false,
            "completionProvider": {"triggerCharacters": ["."]},
            "renameProvider": null,
            "positionEncoding": "utf-16"
        }});
        let capabilities = ServerCapabilities::parse(&initialized);
        assert_eq!(capabilities.sync_kind(), 2);
        assert_eq!(
            capabilities.labels().to_vec(),
            vec![
                "completion".to_string(),
                "definition".to_string(),
                "hover".to_string(),
                "incremental sync".to_string()
            ]
        );
        assert!(capabilities.supports("completion"));
        assert!(!capabilities.supports("references"));
        assert!(!capabilities.supports("rename"));
        assert_eq!(
            capabilities.summary(),
            "completion, definition, hover, incremental sync"
        );

        // Nothing advertised: nothing promised.
        let empty = ServerCapabilities::parse(&json!({"capabilities": {}}));
        assert_eq!(empty.sync_kind(), 1);
        assert!(empty.labels().is_empty());
        assert_eq!(empty.summary(), "");
        assert!(!empty.supports_document_formatting());
        assert!(!empty.supports_range_formatting());

        let formatting = ServerCapabilities::parse(&json!({
            "capabilities": {
                "documentFormattingProvider": true,
                "rangeFormattingProvider": {"workDoneProgress": false},
                "hoverProvider": false
            }
        }));
        assert!(formatting.supports_document_formatting());
        assert!(formatting.supports_range_formatting());

        // The client side of the handshake asks for published diagnostics:
        // typescript-language-server suppresses them unless the client
        // advertises support.
        let requested = client_capabilities();
        assert_eq!(
            requested["textDocument"]["publishDiagnostics"]["relatedInformation"],
            json!(true)
        );
    }

    #[test]
    fn capability_names_are_spaced_words() {
        assert_eq!(spaced_words("hover"), "hover");
        assert_eq!(spaced_words("rangeFormatting"), "range formatting");
        assert_eq!(spaced_words("documentFormatting"), "document formatting");
        assert_eq!(spaced_words("codeAction"), "code action");
        assert_eq!(spaced_words("workspaceSymbol"), "workspace symbol");
    }

    #[test]
    fn document_symbols_parse_nested_and_flat() {
        let nested = json!([
            {"name": "Screen", "kind": 5, "selectionRange": {"start": {"line": 3, "character": 0}}, "range": {"start": {"line": 3, "character": 0}}, "children": [
                {"name": "show()", "kind": 6, "selectionRange": {"start": {"line": 5, "character": 2}}, "range": {"start": {"line": 5, "character": 2}}}
            ]}
        ]);
        let symbols = parse_document_symbols(&nested);
        assert_eq!(symbols.len(), 1);
        assert_eq!(symbols[0].name, "Screen");
        assert_eq!(symbols[0].line, 3);
        assert_eq!(symbols[0].children[0].name, "show()");
        assert_eq!(symbols[0].children[0].line, 5);

        let flat = json!([
            {"name": "main", "kind": 12, "location": {"uri": "file:///D:/a.kt", "range": {"start": {"line": 7, "character": 4}}}}
        ]);
        let symbols = parse_document_symbols(&flat);
        assert_eq!(symbols[0].line, 7);
    }

    #[test]
    fn workspace_symbols_parse_locations() {
        let value = json!([
            {"name": "Sample", "kind": 5, "location": {"uri": "file:///D:/a.kt", "range": {"start": {"line": 2, "character": 6}}}},
            {"name": "main", "kind": 12, "location": {"uri": "file:///D:/b.kt", "range": {"start": {"line": 0, "character": 0}}}}
        ]);
        let infos = parse_symbol_infos(&value);
        assert_eq!(infos.len(), 2);
        assert_eq!(infos[0].name, "Sample");
        assert_eq!(infos[0].location.line, 2);
        assert!(infos[1].location.path.ends_with("b.kt"));
        assert!(parse_symbol_infos(&Value::Null).is_empty());
    }

    #[test]
    fn local_inspections_become_editor_diagnostics() {
        // Trailing whitespace after an emoji: the range is the line in UTF-16.
        let text = "val x = \"😀\"  \n";
        let diagnostics = local_diagnostics(text, "kt");
        assert!(!diagnostics.is_empty());
        let trailing = diagnostics
            .iter()
            .find(|diagnostic| {
                diagnostic.source.as_deref() == Some("inspection:trailing-whitespace")
            })
            .expect("trailing whitespace finding");
        assert_eq!(trailing.line, 0);
        assert_eq!(trailing.start_col, 0);
        // 13 characters, 14 UTF-16 units (the emoji takes two).
        assert_eq!(trailing.end_col, 14);

        // TODO is a hint on its own line.
        let todo = local_diagnostics("// TODO: later\n", "kt");
        assert!(todo
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Hint));
    }

    #[test]
    fn merged_diagnostics_keeps_both_sources_and_sorts() {
        let server = vec![Diagnostic {
            line: 1,
            end_line: 2,
            start_col: 4,
            end_col: 8,
            severity: Severity::Error,
            message: "server".to_string(),
            source: Some("lsp".to_string()),
        }];
        let local = vec![
            Diagnostic {
                line: 0,
                end_line: 0,
                start_col: 0,
                end_col: 3,
                severity: Severity::Hint,
                message: "todo".to_string(),
                source: Some("inspection:todo".to_string()),
            },
            server[0].clone(),
        ];
        let merged = merged_diagnostics(&server, &local);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].line, 0);
        assert_eq!(merged[1], server[0]);
    }

    #[test]
    fn language_id_maps_python_files() {
        assert_eq!(language_id(Path::new("scripts/build.py")), Some("python"));
    }

    #[test]
    fn language_id_maps_typescript_files() {
        assert_eq!(language_id(Path::new("src/app.ts")), Some("typescript"));
        assert_eq!(language_id(Path::new("src/App.tsx")), Some("typescript"));
    }

    #[test]
    fn language_id_keeps_the_dart_mapping() {
        assert_eq!(language_id(Path::new("lib/main.dart")), Some("dart"));
    }

    #[test]
    fn language_id_is_none_for_unknown_extensions() {
        assert_eq!(language_id(Path::new("data.xyz")), None);
        assert_eq!(language_id(Path::new("no-extension")), None);
    }

    #[test]
    fn language_id_maps_javascript_files() {
        for file in ["src/app.js", "src/App.jsx", "src/mod.mjs", "src/lib.cjs"] {
            assert_eq!(language_id(Path::new(file)), Some("javascript"), "{file}");
        }
    }

    #[test]
    fn language_id_maps_json_files() {
        assert_eq!(language_id(Path::new("config/settings.json")), Some("json"));
        assert_eq!(language_id(Path::new("tsconfig.jsonc")), Some("json"));
    }

    #[test]
    fn language_id_maps_yaml_files() {
        assert_eq!(language_id(Path::new("ci/build.yaml")), Some("yaml"));
        assert_eq!(language_id(Path::new("ci/build.yml")), Some("yaml"));
    }

    #[test]
    fn language_id_maps_html_files() {
        assert_eq!(language_id(Path::new("web/index.html")), Some("html"));
        assert_eq!(language_id(Path::new("web/legacy.htm")), Some("html"));
    }

    #[test]
    fn language_id_maps_css_files() {
        assert_eq!(language_id(Path::new("web/style.css")), Some("css"));
    }

    #[test]
    fn language_id_maps_markdown_files() {
        assert_eq!(language_id(Path::new("README.md")), Some("markdown"));
        assert_eq!(
            language_id(Path::new("docs/guide.markdown")),
            Some("markdown")
        );
    }

    #[test]
    fn language_id_maps_rust_files() {
        assert_eq!(language_id(Path::new("src/main.rs")), Some("rust"));
    }

    #[test]
    fn language_id_maps_cpp_files() {
        for file in [
            "src/main.cpp",
            "src/a.cc",
            "src/b.cxx",
            "include/a.hpp",
            "include/b.hh",
        ] {
            assert_eq!(language_id(Path::new(file)), Some("cpp"), "{file}");
        }
    }

    #[test]
    fn language_id_maps_c_files() {
        assert_eq!(language_id(Path::new("native/main.c")), Some("c"));
    }

    #[test]
    fn language_id_maps_shell_files() {
        assert_eq!(
            language_id(Path::new("scripts/build.sh")),
            Some("shellscript")
        );
    }

    #[test]
    fn language_id_maps_toml_files() {
        assert_eq!(language_id(Path::new("Cargo.toml")), Some("toml"));
    }

    #[test]
    fn language_id_ignores_extension_case() {
        assert_eq!(language_id(Path::new("data.JSON")), Some("json"));
        assert_eq!(language_id(Path::new("config.YAML")), Some("yaml"));
        assert_eq!(language_id(Path::new("notes.unknownext")), None);
    }

    #[test]
    fn language_id_maps_go_files() {
        assert_eq!(language_id(Path::new("cmd/server.go")), Some("go"));
    }

    #[test]
    fn language_id_maps_ruby_files() {
        assert_eq!(language_id(Path::new("script.rb")), Some("ruby"));
    }

    #[test]
    fn language_id_maps_php_files() {
        assert_eq!(language_id(Path::new("public/index.php")), Some("php"));
    }

    #[test]
    fn language_id_maps_swift_files() {
        assert_eq!(language_id(Path::new("Sources/App.swift")), Some("swift"));
    }

    #[test]
    fn language_id_maps_csharp_files() {
        assert_eq!(language_id(Path::new("src/Program.cs")), Some("csharp"));
    }

    #[test]
    fn language_id_maps_lua_files() {
        assert_eq!(language_id(Path::new("init.lua")), Some("lua"));
    }

    #[test]
    fn language_id_maps_sql_files() {
        assert_eq!(language_id(Path::new("migrations/001.sql")), Some("sql"));
    }

    #[test]
    fn language_id_maps_conventional_basenames() {
        for (file, language) in [
            ("Dockerfile", "dockerfile"),
            ("docker/Dockerfile", "dockerfile"),
            ("Dockerfile.dev", "dockerfile"),
            ("dockerfile.prod", "dockerfile"),
            ("Dockerfile.json", "dockerfile"),
            ("Makefile", "makefile"),
            ("GNUmakefile", "makefile"),
            ("CMakeLists.txt", "cmake"),
            (".editorconfig", "editorconfig"),
            (".bashrc", "bash"),
            (".bash_profile", "bash"),
            ("BUILD", "starlark"),
            ("WORKSPACE", "starlark"),
            ("MAKEFILE", "makefile"),
            ("dockerfile.DEV", "dockerfile"),
            ("C:\\work\\Dockerfile.dev", "dockerfile"),
            ("C:/work/Makefile", "makefile"),
        ] {
            assert_eq!(language_id(Path::new(file)), Some(language), "{file}");
        }
        assert_eq!(language_id(Path::new("notes.txt")), None);
        assert_eq!(language_id(Path::new("README.txt")), None);
        assert_eq!(language_id(Path::new(".gitignore")), None);
        assert_eq!(language_id(Path::new(".env")), None);
    }

    #[test]
    fn language_id_maps_vue_files() {
        assert_eq!(language_id(Path::new("src/App.vue")), Some("vue"));
    }

    #[test]
    fn language_id_maps_svelte_files() {
        assert_eq!(language_id(Path::new("src/App.svelte")), Some("svelte"));
    }

    #[test]
    fn language_id_maps_scss_files() {
        assert_eq!(language_id(Path::new("styles/main.scss")), Some("scss"));
    }

    #[test]
    fn language_id_maps_less_files() {
        assert_eq!(language_id(Path::new("styles/main.less")), Some("less"));
    }

    #[test]
    fn language_id_ignores_extension_case_for_go() {
        assert_eq!(language_id(Path::new("main.GO")), Some("go"));
        assert_eq!(language_id(Path::new("main.unknown")), None);
    }
}
