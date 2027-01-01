//! Shared MCP server state: workspaces, open documents, jobs, live-session
//! snapshots, logcat streams and debug runtimes.

use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::jobs::{self, Job, JobStore};

pub type ToolErr = (i32, String);
pub type ToolOut = Result<Outcome, ToolErr>;

/// One tool call's result before the JSON-RPC layer wraps it.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub text: String,
    pub structured: Value,
    pub is_error: bool,
}

impl Outcome {
    pub fn ok(text: impl Into<String>, structured: Value) -> Self {
        Self {
            text: text.into(),
            structured,
            is_error: false,
        }
    }

    pub fn plain(text: impl Into<String>) -> Self {
        let text = text.into();
        let structured = json!({ "text": text });
        Self {
            text,
            structured,
            is_error: false,
        }
    }

    pub fn failed(text: impl Into<String>, structured: Value) -> Self {
        Self {
            text: text.into(),
            structured,
            is_error: true,
        }
    }

    pub fn failed_text(text: impl Into<String>) -> Self {
        let text = text.into();
        let structured = json!({ "text": text });
        Self {
            text,
            structured,
            is_error: true,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct McpConfig {
    pub session: Option<PathBuf>,
    pub token: Option<String>,
}

/// One open MCP document. The editor model is the IDE's own `Document`, so
/// encoding, versions, undo history and disk-conflict checks match the GUI.
pub struct DocEntry {
    pub id: String,
    pub doc: crate::studio::Document,
    /// Opened from a live IDE session snapshot: read-only for MCP edits.
    pub live: bool,
    pub language: Option<String>,
}

pub struct LspHandle {
    pub language: String,
    /// Identity of the running server (`kotlin-lsp` or `plugin:<id>`).
    pub provider: String,
    /// Workspace root the server was started in.
    pub root: PathBuf,
    pub client: crate::lsp::LspClient,
    /// Last text signature sent per document path key.
    pub sent: HashMap<String, (u64, usize)>,
}

pub struct Workspace {
    pub id: String,
    pub root: PathBuf,
    pub opened_ms: u64,
    pub docs: Vec<DocEntry>,
    pub next_doc: u64,
    pub file_cache: Option<(Vec<String>, bool)>,
    pub sync: Arc<Mutex<Option<crate::sync::SyncReport>>>,
    pub sync_ms: Option<u64>,
    pub lsp: Option<LspHandle>,
}

impl Workspace {
    pub fn new(id: String, root: PathBuf) -> Self {
        Self {
            id,
            root,
            opened_ms: now_ms(),
            docs: Vec::new(),
            next_doc: 0,
            file_cache: None,
            sync: Arc::new(Mutex::new(None)),
            sync_ms: None,
            lsp: None,
        }
    }

    pub fn next_doc_id(&mut self) -> String {
        self.next_doc += 1;
        format!("doc{}", self.next_doc)
    }

    pub fn doc_by_id(&self, id: &str) -> Option<usize> {
        self.docs.iter().position(|entry| entry.id == id)
    }

    pub fn doc_by_path(&self, path: &Path) -> Option<usize> {
        let key = normalize_key(path);
        self.docs
            .iter()
            .position(|entry| normalize_key(&entry.doc.path) == key)
    }

    pub fn display(&self, path: &Path) -> String {
        relative_display(&self.root, path)
    }

    pub fn invalidate_file_cache(&mut self) {
        self.file_cache = None;
    }

    pub fn list_files(&mut self, max: usize) -> (Vec<String>, bool) {
        if self.file_cache.is_none() {
            self.file_cache = Some(walk_relative_files(&self.root, 100_000));
        }
        let (all, walk_truncated) = self.file_cache.as_ref().expect("cache was just filled");
        let truncated = *walk_truncated || all.len() > max;
        (all.iter().take(max).cloned().collect(), truncated)
    }

    /// Open (or reuse) one document inside this workspace.
    pub fn open_doc(
        &mut self,
        path: &Path,
        live: bool,
        live_text: Option<String>,
    ) -> Result<usize, ToolErr> {
        if let Some(index) = self.doc_by_path(path) {
            if live && !self.docs[index].live {
                if let Some(text) = live_text {
                    let doc = &mut self.docs[index].doc;
                    if doc.text != text {
                        doc.text = text;
                        doc.version += 1;
                    }
                    self.docs[index].live = true;
                }
            }
            return Ok(index);
        }
        let document = if live {
            let text = live_text.unwrap_or_default();
            if path.is_file() {
                let mut doc = crate::studio::Document::open(path).map_err(|error| {
                    (-32603, format!("could not read {}: {error}", display_path(path)))
                })?;
                if doc.text != text {
                    doc.text = text;
                    doc.version += 1;
                }
                doc
            } else {
                crate::studio::Document::from_text(path, text, crate::encoding::Encoding::Utf8)
            }
        } else {
            crate::studio::Document::open(path).map_err(|error| {
                (-32603, format!("could not read {}: {error}", display_path(path)))
            })?
        };
        let id = self.next_doc_id();
        let language = crate::lsp::language_id(path).map(str::to_string);
        self.docs.push(DocEntry {
            id,
            doc: document,
            live,
            language,
        });
        Ok(self.docs.len() - 1)
    }

    pub fn live_doc_texts(&self) -> Vec<(String, String)> {
        self.docs
            .iter()
            .filter(|entry| entry.live)
            .map(|entry| {
                (
                    display_path(&entry.doc.path),
                    entry.doc.text.clone(),
                )
            })
            .collect()
    }
}

pub struct LogcatSession {
    pub id: String,
    pub serial: String,
    pub adb: PathBuf,
    pub running: Arc<AtomicBool>,
    pub cancel: Arc<AtomicBool>,
    pub buffer: Arc<Mutex<LogcatBuffer>>,
    pub query: crate::logcatfilter::Query,
    pub processes: crate::logcatfilter::ProcessTable,
    pub handle: Option<std::thread::JoinHandle<()>>,
}

pub struct LogcatBuffer {
    pub lines: VecDeque<(u64, String)>,
    pub next_seq: u64,
    pub bytes: usize,
    pub dropped: u64,
}

impl LogcatBuffer {
    pub fn new() -> Self {
        Self {
            lines: VecDeque::new(),
            next_seq: 0,
            bytes: 0,
            dropped: 0,
        }
    }

    pub fn push(&mut self, line: String) {
        const MAX_LINES: usize = 50_000;
        const MAX_BYTES: usize = 4 * 1024 * 1024;
        let seq = self.next_seq;
        self.next_seq += 1;
        self.bytes += line.len() + 1;
        self.lines.push_back((seq, line));
        while self.lines.len() > MAX_LINES || (self.bytes > MAX_BYTES && self.lines.len() > 1) {
            if let Some((_, dropped)) = self.lines.pop_front() {
                self.bytes = self.bytes.saturating_sub(dropped.len() + 1);
                self.dropped += 1;
            } else {
                break;
            }
        }
    }
}

impl LogcatSession {
    pub fn stop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        self.running.store(false, Ordering::SeqCst);
    }
}

pub struct DebugManager {
    pub next: u64,
    pub sessions: Vec<DebugRuntime>,
    pub active: Option<String>,
}

impl Default for DebugManager {
    fn default() -> Self {
        Self {
            next: 0,
            sessions: Vec::new(),
            active: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct FrameRef {
    pub frame_id: u64,
    pub class_id: u64,
    pub method_id: u64,
    pub index: u64,
}

pub struct DebugRuntime {
    pub id: String,
    pub project: Option<PathBuf>,
    pub serial: String,
    pub package: String,
    pub pid: u32,
    pub adb: PathBuf,
    pub port: u16,
    pub host_port: bool,
    pub owns_forward: bool,
    pub client: Option<crate::debugger_client::DebuggerClient<crate::jdwp_transport::TcpTransport>>,
    pub session: crate::debugger::DebugSession,
    pub id_size: usize,
    pub vm_summary: String,
    pub started_ms: u64,
    pub frame_details: Vec<FrameRef>,
    pub class_prepare_request: Option<u32>,
}

pub struct McpState {
    pub config: McpConfig,
    pub protocol_version: String,
    pub client_supports_structured: bool,
    pub workspaces: Vec<Workspace>,
    pub next_ws: u64,
    pub jobs: JobStore,
    pub logcats: Vec<LogcatSession>,
    pub next_logcat: u64,
    pub debug: DebugManager,
}

impl McpState {
    pub fn new(config: McpConfig) -> Self {
        Self {
            config,
            protocol_version: "2024-11-05".to_string(),
            client_supports_structured: false,
            workspaces: Vec::new(),
            next_ws: 0,
            jobs: JobStore::new(),
            logcats: Vec::new(),
            next_logcat: 0,
            debug: DebugManager::default(),
        }
    }

    pub fn shutdown(&mut self) {
        self.jobs.cancel_all();
        for logcat in &mut self.logcats {
            logcat.stop();
        }
        for runtime in &mut self.debug.sessions {
            if let Some(mut client) = runtime.client.take() {
                let dispose = crate::debugger::dispose_vm();
                let _ = client.execute(dispose.command_set, dispose.command, &dispose.data);
            }
            if runtime.owns_forward && !runtime.host_port {
                let _ = crate::adb::forward_remove(&runtime.adb, &runtime.serial, runtime.port);
            }
            runtime.session.stop();
        }
        self.debug.sessions.clear();
        self.debug.active = None;
    }

    pub fn ensure_workspace(&mut self, args: &Value) -> Result<usize, ToolErr> {
        if let Some(workspace) = args.get("workspace").and_then(Value::as_str) {
            if let Some(index) = self.workspaces.iter().position(|ws| ws.id == workspace) {
                return Ok(index);
            }
            let path = resolve_project_path(Path::new(workspace))
                .map_err(|message| (-32602, format!("unknown workspace: {workspace} ({message})")))?;
            return self.ensure_workspace_at(&path);
        }
        let project = project_from_args(args)?;
        self.ensure_workspace_at(&project)
    }

    pub fn ensure_workspace_at(&mut self, path: &Path) -> Result<usize, ToolErr> {
        let key = normalize_key(path);
        if let Some(index) = self
            .workspaces
            .iter()
            .position(|ws| normalize_key(&ws.root) == key)
        {
            return Ok(index);
        }
        self.next_ws += 1;
        let id = format!("ws{}", self.next_ws);
        self.workspaces.push(Workspace::new(id, path.to_path_buf()));
        Ok(self.workspaces.len() - 1)
    }

    pub fn root_for_args(&mut self, args: &Value) -> Result<(usize, PathBuf), ToolErr> {
        let index = self.ensure_workspace(args)?;
        let root = self.workspaces[index].root.clone();
        Ok((index, root))
    }

    /// Live session snapshot for `project`, when `--session` was configured.
    pub fn live_snapshot(
        &self,
        project: &Path,
    ) -> Result<Option<crate::sessionbridge::Snapshot>, ToolErr> {
        let Some(dir) = self.config.session.as_deref() else {
            return Ok(None);
        };
        let token = self
            .config
            .token
            .as_deref()
            .ok_or((-32602, "missing --token for --session".to_string()))?;
        let now = now_ms();
        match crate::sessionbridge::read_snapshot(
            dir,
            token,
            &project.display().to_string(),
            now,
            30_000,
        ) {
            Ok(snapshot) => Ok(Some(snapshot)),
            Err(crate::sessionbridge::Denial::Missing) => Ok(None),
            Err(denial) => Err((-32603, format!("session: {denial}"))),
        }
    }

    pub fn live_text_for(&self, project: &Path, path: &Path) -> Result<Option<String>, ToolErr> {
        let Some(snapshot) = self.live_snapshot(project)? else {
            return Ok(None);
        };
        let key = normalize_key(path);
        Ok(snapshot
            .documents
            .into_iter()
            .find(|(document, _)| normalize_key(Path::new(document)) == key)
            .map(|(_, text)| text))
    }

    /// Load a live session's open buffers into the workspace as read-only
    /// documents. Returns how many were added.
    pub fn load_live_docs(&mut self, index: usize) -> Result<usize, ToolErr> {
        let root = self.workspaces[index].root.clone();
        let Some(snapshot) = self.live_snapshot(&root)? else {
            return Ok(0);
        };
        let mut added = 0;
        for (path, text) in snapshot.documents {
            let raw = PathBuf::from(&path);
            let absolute = if raw.is_absolute() {
                clean_path(&raw)
            } else {
                normalize_lexical(&root.join(raw))
            };
            let workspace = &mut self.workspaces[index];
            if workspace.doc_by_path(&absolute).is_some() {
                continue;
            }
            let opened = workspace.open_doc(&absolute, true, Some(text));
            if opened.is_ok() {
                added += 1;
            }
        }
        Ok(added)
    }

    /// Project sources with open buffers and live IDE buffers taking priority.
    pub fn merged_sources(&self, workspace: &Workspace) -> Result<Vec<(String, String)>, ToolErr> {
        let mut files = collect_source_texts(&workspace.root);
        for entry in &workspace.docs {
            let path = display_path(&entry.doc.path);
            let key = normalize_str(&path);
            match files
                .iter_mut()
                .find(|(known, _)| normalize_str(known) == key)
            {
                Some((_, slot)) => *slot = entry.doc.text.clone(),
                None => files.push((path, entry.doc.text.clone())),
            }
        }
        if let Some(snapshot) = self.live_snapshot(&workspace.root)? {
            for (path, text) in snapshot.documents {
                let key = normalize_str(&path);
                match files
                    .iter_mut()
                    .find(|(known, _)| normalize_str(known) == key)
                {
                    Some((_, slot)) => *slot = text,
                    None => files.push((path, text)),
                }
            }
        }
        // Stable order by path, as the GUI index expects.
        files.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(files)
    }
}

// ---------------------------------------------------------------- helpers

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

pub fn clean_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix("\\\\?\\") {
        if let Some(unc) = rest.strip_prefix("UNC\\") {
            return PathBuf::from(format!("\\\\{unc}"));
        }
        return PathBuf::from(rest);
    }
    path.to_path_buf()
}

pub fn display_path(path: &Path) -> String {
    clean_path(path).display().to_string().replace('\\', "/")
}

pub fn normalize_str(path: &str) -> String {
    path.replace('\\', "/").to_ascii_lowercase()
}

pub fn normalize_key(path: &Path) -> String {
    path.display()
        .to_string()
        .replace('\\', "/")
        .to_ascii_lowercase()
}

pub fn resolve_project_path(dir: &Path) -> Result<PathBuf, String> {
    if !dir.is_dir() {
        return Err(format!(
            "project directory does not exist: {}",
            dir.display()
        ));
    }
    std::path::absolute(dir)
        .map(|path| clean_path(&path))
        .map_err(|error| format!("could not resolve project directory {}: {error}", dir.display()))
}

pub fn project_from_args(args: &Value) -> Result<PathBuf, ToolErr> {
    let project = args
        .get("project")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .ok_or((-32602, "missing project argument".to_string()))?;
    resolve_project_path(&project).map_err(|message| (-32602, message))
}

pub fn arg_str(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(str::to_string)
}

pub fn req_str(args: &Value, key: &str) -> Result<String, ToolErr> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or((-32602, format!("missing {key} argument")))
}

pub fn opt_bool(args: &Value, key: &str, default: bool) -> Result<bool, ToolErr> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value
            .as_bool()
            .ok_or((-32602, format!("{key} must be true or false"))),
    }
}

pub fn req_bool(args: &Value, key: &str) -> Result<bool, ToolErr> {
    args.get(key)
        .and_then(Value::as_bool)
        .ok_or((-32602, format!("missing {key} argument (true or false)")))
}

pub fn req_u64(args: &Value, key: &str) -> Result<u64, ToolErr> {
    args.get(key)
        .and_then(Value::as_u64)
        .ok_or((-32602, format!("missing {key} argument")))
}

pub fn opt_u64(args: &Value, key: &str, default: u64) -> Result<u64, ToolErr> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value
            .as_u64()
            .ok_or((-32602, format!("{key} must be a non-negative integer"))),
    }
}

pub fn mcp_timeout_secs(args: &Value, default_secs: u64, max_secs: u64) -> Result<u64, ToolErr> {
    let secs = match args.get("timeout_secs") {
        None | Some(Value::Null) => default_secs,
        Some(value) => value
            .as_u64()
            .ok_or((-32602, "timeout_secs must be a positive integer".to_string()))?,
    };
    if secs == 0 || secs > max_secs {
        return Err((
            -32602,
            format!("timeout_secs must be between 1 and {max_secs}"),
        ));
    }
    Ok(secs)
}

pub fn mcp_timeout(args: &Value, default_secs: u64) -> Result<Duration, ToolErr> {
    let secs = match args.get("timeout_secs") {
        None | Some(Value::Null) => default_secs,
        Some(value) => value
            .as_u64()
            .ok_or((-32602, "timeout_secs must be a positive integer".to_string()))?,
    };
    if secs == 0 || secs > 600 {
        return Err((-32602, "timeout_secs must be between 1 and 600".to_string()));
    }
    Ok(Duration::from_secs(secs))
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn strip_prefix_ci(path: &Path, base: &Path) -> Option<PathBuf> {
    let path_parts: Vec<_> = path.components().collect();
    let base_parts: Vec<_> = base.components().collect();
    if path_parts.len() < base_parts.len() {
        return None;
    }
    for (part, base_part) in path_parts.iter().zip(&base_parts) {
        let left = part.as_os_str().to_string_lossy().to_ascii_lowercase();
        let right = base_part.as_os_str().to_string_lossy().to_ascii_lowercase();
        if left != right {
            return None;
        }
    }
    let mut out = PathBuf::new();
    for part in &path_parts[base_parts.len()..] {
        out.push(part.as_os_str());
    }
    Some(out)
}

/// Resolve `requested` inside `root`, refusing `..` and symlink escapes.
/// The returned path keeps the project root's spelling and need not exist.
pub fn resolve_in_project(root: &Path, requested: &str) -> Result<PathBuf, ToolErr> {
    if requested.trim().is_empty() {
        return Err((-32602, "path must not be empty".to_string()));
    }
    let root_abs =
        std::path::absolute(root).map_err(|error| (-32603, format!("could not resolve project root: {error}")))?;
    let candidate = if Path::new(requested).is_absolute() {
        PathBuf::from(requested)
    } else {
        root_abs.join(requested)
    };
    let root_norm = normalize_lexical(&root_abs);
    let candidate_norm = normalize_lexical(&candidate);
    let relative = strip_prefix_ci(&candidate_norm, &root_norm).ok_or_else(|| {
        (
            -32602,
            format!("path escapes the project root: {requested}"),
        )
    })?;

    // Existing path or nearest existing ancestor must canonicalise inside root.
    let canon_root = fs::canonicalize(&root_norm)
        .map_err(|error| (-32603, format!("could not resolve project root: {error}")))?;
    let mut probe = candidate_norm.clone();
    loop {
        if probe.exists() {
            break;
        }
        let Some(parent) = probe.parent() else {
            break;
        };
        if parent == probe {
            break;
        }
        probe = parent.to_path_buf();
    }
    if let Ok(anchor) = fs::canonicalize(&probe) {
        if !anchor.starts_with(&canon_root) {
            return Err((
                -32602,
                format!("path escapes the project root: {requested}"),
            ));
        }
    }
    Ok(root_abs.join(relative))
}

/// Convert a requested path (absolute inside the project or relative) into a
/// clean project-relative string for `fileops`.
pub fn relative_arg(root: &Path, requested: &str) -> Result<String, ToolErr> {
    if requested.trim().is_empty() {
        return Err((-32602, "path must not be empty".to_string()));
    }
    let path = Path::new(requested);
    let relative = if path.is_absolute() {
        let root_abs = std::path::absolute(root)
            .map_err(|error| (-32603, format!("could not resolve project root: {error}")))?;
        let root_norm = normalize_lexical(&root_abs);
        let candidate_norm = normalize_lexical(path);
        strip_prefix_ci(&candidate_norm, &root_norm).ok_or_else(|| {
            (
                -32602,
                format!("path escapes the project root: {requested}"),
            )
        })?
    } else {
        let candidate = normalize_lexical(&root.join(path));
        let root_abs = std::path::absolute(root)
            .map_err(|error| (-32603, format!("could not resolve project root: {error}")))?;
        let root_norm = normalize_lexical(&root_abs);
        strip_prefix_ci(&candidate, &root_norm).ok_or_else(|| {
            (
                -32602,
                format!("path escapes the project root: {requested}"),
            )
        })?
    };
    Ok(relative.display().to_string().replace('\\', "/"))
}

pub fn relative_display(root: &Path, path: &Path) -> String {
    let root_norm = normalize_lexical(root);
    let path_norm = normalize_lexical(path);
    if let Some(relative) = strip_prefix_ci(&path_norm, &root_norm) {
        return relative.display().to_string().replace('\\', "/");
    }
    display_path(path)
}

pub fn read_text_file(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|error| format!("{error}"))?;
    Ok(crate::encoding::decode(&bytes).text)
}

fn skipped_dir(name: &str) -> bool {
    matches!(
        name,
        "build"
            | ".gradle"
            | ".git"
            | ".idea"
            | "node_modules"
            | "target"
            | ".kotlin"
            | ".cxx"
            | ".externalNativeBuild"
    )
}

fn collect_source_paths(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if !skipped_dir(&entry.file_name().to_string_lossy()) {
                collect_source_paths(&path, out);
            }
        } else if matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("kt" | "java" | "xml" | "rs")
        ) {
            out.push(path);
        }
    }
}

/// Kotlin/Java/XML/Rust sources as `(path, text)`, in sorted path order.
pub fn collect_source_texts(root: &Path) -> Vec<(String, String)> {
    let mut paths = Vec::new();
    collect_source_paths(root, &mut paths);
    paths
        .into_iter()
        .filter_map(|path| {
            let text = read_text_file(&path).ok()?;
            Some((display_path(&path), text))
        })
        .collect()
}

fn walk_relative_files(root: &Path, limit: usize) -> (Vec<String>, bool) {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>, limit: usize, truncated: &mut bool) {
        if out.len() >= limit {
            *truncated = true;
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            if out.len() >= limit {
                *truncated = true;
                return;
            }
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().to_string();
            if file_type.is_dir() {
                if !skipped_dir(&name) && !name.starts_with(".git") {
                    walk(root, &path, out, limit, truncated);
                }
            } else if file_type.is_file() {
                out.push(relative_display(root, &path));
            }
        }
    }
    let mut out = Vec::new();
    let mut truncated = false;
    walk(root, root, &mut out, limit, &mut truncated);
    (out, truncated)
}

/// Broad project-type detection used by `workspace_open` and configuration.
pub fn detect_project_kind(root: &Path) -> String {
    let has_wrapper = root.join("gradlew.bat").is_file() || root.join("gradlew").is_file();
    let has_gradle_files = root.join("settings.gradle.kts").is_file()
        || root.join("settings.gradle").is_file()
        || root.join("build.gradle.kts").is_file()
        || root.join("build.gradle").is_file();
    if has_wrapper || has_gradle_files {
        let android_manifest = root.join("app").join("src").join("main").join("AndroidManifest.xml").is_file()
            || root.join("AndroidManifest.xml").is_file();
        let android_build = ["build.gradle", "build.gradle.kts", "app/build.gradle", "app/build.gradle.kts"]
            .iter()
            .any(|name| {
                fs::read_to_string(root.join(name))
                    .map(|text| text.contains("com.android.") || text.contains("com.android.tools.build"))
                    .unwrap_or(false)
            });
        if android_manifest || android_build {
            return "android-gradle".to_string();
        }
        return "gradle".to_string();
    }
    if root.join("Cargo.toml").is_file() {
        return "rust".to_string();
    }
    if root.join("pubspec.yaml").is_file() {
        return "flutter".to_string();
    }
    if root.join("package.json").is_file() {
        return "node".to_string();
    }
    if root.join("pyproject.toml").is_file() || root.join("requirements.txt").is_file() {
        return "python".to_string();
    }
    "generic".to_string()
}

pub fn sync_model_json(project: &Path, model: &crate::sync::ProjectModel) -> Value {
    json!({
        "project": display_path(project),
        "gradle": model.gradle.clone(),
        "agp": model.agp.clone(),
        "variants": model.variants.iter().map(|variant| json!({
            "module": variant.module_name.clone(),
            "modulePath": variant.module_path.clone(),
            "name": variant.name.clone(),
            "applicationId": variant.application_id.clone(),
            "task": variant.task(),
            "moduleDir": display_path(&variant.module_dir),
            "buildType": variant.build_type.clone(),
        })).collect::<Vec<_>>(),
        "libraries": model.library_modules.clone(),
    })
}

pub fn sync_report_json(project: &Path, report: &crate::sync::SyncReport) -> Value {
    let mut value = sync_model_json(project, &report.model);
    value["dependencies"] = json!(report
        .dependencies
        .iter()
        .map(|dependency| json!({
            "owner": dependency.owner,
            "target": dependency.target,
            "project": dependency.project,
            "label": dependency.label(),
        }))
        .collect::<Vec<_>>());
    value
}

/// Cached or freshly synced project model for workspace `index`.
pub fn workspace_model(
    state: &McpState,
    index: usize,
    sync_if_missing: bool,
) -> Result<crate::sync::ProjectModel, ToolErr> {
    let workspace = &state.workspaces[index];
    if let Some(report) = workspace.sync.lock().ok().and_then(|slot| slot.clone()) {
        return Ok(report.model);
    }
    if !sync_if_missing {
        return Err((
            -32603,
            format!(
                "workspace {} has no synced Gradle model; call gradle_sync or workspace_sync first",
                workspace.id
            ),
        ));
    }
    let report = crate::sync::sync_project_report(&workspace.root)
        .map_err(|message| (-32603, format!("sync failed: {message}")))?;
    let model = report.model.clone();
    if let Ok(mut slot) = workspace.sync.lock() {
        *slot = Some(report);
    }
    Ok(model)
}

// ----------------------------------------------------- synchronous capture

const MCP_OUTPUT_LIMIT: usize = 64 * 1024;

/// Output bytes rendered with CRLF folded to LF and bounded.
pub fn mcp_output_text(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    if text.len() <= MCP_OUTPUT_LIMIT {
        return text.trim_end_matches('\n').to_string();
    }
    let mut end = MCP_OUTPUT_LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}\n... truncated ({} bytes total)",
        &text[..end],
        bytes.len()
    )
}

pub struct McpCaptured {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub cancelled: bool,
}

impl McpCaptured {
    pub fn describe(&self, timeout: Duration) -> String {
        let status = if self.cancelled {
            "cancelled".to_string()
        } else if self.timed_out {
            format!("timed out after {}s", timeout.as_secs())
        } else {
            match self.code {
                Some(code) => format!("exit code: {code}"),
                None => "terminated without an exit code".to_string(),
            }
        };
        let stream = |label: &str, text: &str| {
            if text.trim().is_empty() {
                format!("--- {label} ---\n(empty)")
            } else {
                format!("--- {label} ---\n{text}")
            }
        };
        format!(
            "{status}\n{}\n{}",
            stream("stdout", &self.stdout),
            stream("stderr", &self.stderr)
        )
    }
}

/// Run one hidden child in `cwd`, capture bounded stdout/stderr, and kill the
/// process tree on timeout or cancellation.
pub fn run_captured(
    command: &mut Command,
    cwd: &Path,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<McpCaptured, String> {
    use std::process::Stdio;

    command
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::processext::hide_window(command);
    let mut child = command
        .spawn()
        .map_err(|error| format!("could not start command: {error}"))?;
    let out_pipe = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            bytes
        })
    });
    let err_pipe = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            bytes
        })
    });
    let deadline = Instant::now() + timeout;
    let mut status = None;
    let mut timed_out = false;
    let mut cancelled = false;
    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
            cancelled = true;
            break;
        }
        match child.try_wait() {
            Ok(Some(finished)) => {
                status = Some(finished);
                break;
            }
            Ok(None) => {}
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("could not wait for command: {error}"));
            }
        }
        if Instant::now() >= deadline {
            timed_out = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if timed_out || cancelled {
        let pid = child.id();
        jobs::kill_pid_tree(pid);
        let _ = child.kill();
        status = child.wait().ok();
    }
    let stdout = out_pipe
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let stderr = err_pipe
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    Ok(McpCaptured {
        code: status.and_then(|finished| finished.code()),
        stdout: mcp_output_text(&stdout),
        stderr: mcp_output_text(&stderr),
        timed_out,
        cancelled,
    })
}

/// Default per-user plugin folder, or an explicit `plugins_dir` argument.
pub fn plugins_dir(args: &Value) -> Result<PathBuf, ToolErr> {
    if let Some(dir) = args.get("plugins_dir").and_then(Value::as_str) {
        if dir.trim().is_empty() {
            return Err((-32602, "plugins_dir must not be empty".to_string()));
        }
        return std::path::absolute(PathBuf::from(dir))
            .map(|path| clean_path(&path))
            .map_err(|error| (-32602, format!("could not resolve plugins_dir: {error}")));
    }
    let base = std::env::var("APPDATA").map_err(|_| {
        (
            -32603,
            "APPDATA is not set, so there is no plugin folder; pass plugins_dir".to_string(),
        )
    })?;
    Ok(PathBuf::from(base).join("RustStudio").join("plugins"))
}

/// Load a fresh plugin registry for `dir` if it exists.
pub fn plugin_registry(dir: &Path) -> Option<crate::pluginregistry::Registry> {
    if !dir.is_dir() {
        return None;
    }
    let mut registry = crate::pluginregistry::Registry::new();
    registry.load_dir(dir);
    Some(registry)
}

pub fn find_job(state: &McpState, args: &Value, key: &str) -> Result<Arc<Job>, ToolErr> {
    let id = req_str(args, key)?;
    state
        .jobs
        .get(&id)
        .ok_or((-32602, format!("unknown job: {id}")))
}
