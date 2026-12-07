//! State and behaviour behind the Rust Studio window.
//!
//! Free of egui types so the edit-save-run loop can be exercised headlessly. The
//! GUI renders this state; every action the window offers lives here.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::thread;

/// Directories that are generated or irrelevant and never shown in the tree.
pub const SKIP_DIRS: &[&str] = &[
    "build",
    ".gradle",
    ".git",
    ".idea",
    ".cxx",
    "node_modules",
    "target",
    ".kotlin",
];

pub const MAX_LOG_LINES: usize = 4_000;
pub const MAX_LOG_BYTES: usize = 512 * 1024;
const MAX_TREE_ENTRIES: usize = 20_000;

// ---------------------------------------------------------------- file tree

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileNode {
    pub path: PathBuf,
    /// Display name; package chains are compacted into `a.b.c`.
    pub name: String,
    pub depth: usize,
    pub is_dir: bool,
}

fn read_dir_sorted(dir: &Path) -> Vec<(bool, String, PathBuf)> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<(bool, String, PathBuf)> = read
        .flatten()
        .map(|entry| {
            let path = entry.path();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            (is_dir, entry.file_name().to_string_lossy().to_string(), path)
        })
        .filter(|(is_dir, name, _)| {
            if !*is_dir {
                return true;
            }
            !SKIP_DIRS.contains(&name.as_str()) && !name.starts_with('.')
        })
        .collect();
    entries.sort_by(|a, b| (!a.0, a.1.to_lowercase()).cmp(&(!b.0, b.1.to_lowercase())));
    entries
}

/// Flatten the project for display, skipping generated directories and
/// compacting a single-child Java/Kotlin package chain into one row.
pub fn scan_tree(root: &Path) -> Vec<FileNode> {
    let mut out = Vec::new();
    walk(root, 0, &mut out);
    out
}

/// Follow `dev -> rstudio -> fixture` style chains and return the compacted
/// label plus the deepest directory.
fn compact_package(dir: &Path, first: &str) -> (String, PathBuf) {
    let mut label = first.to_string();
    let mut path = dir.to_path_buf();
    loop {
        let entries = read_dir_sorted(&path);
        let dirs: Vec<&(bool, String, PathBuf)> = entries.iter().filter(|e| e.0).collect();
        let files = entries.iter().filter(|e| !e.0).count();
        if dirs.len() == 1 && files == 0 {
            label.push('.');
            label.push_str(&dirs[0].1);
            path = dirs[0].2.clone();
        } else {
            break;
        }
    }
    (label, path)
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<FileNode>) {
    if out.len() >= MAX_TREE_ENTRIES {
        return;
    }
    for (is_dir, name, path) in read_dir_sorted(dir) {
        if out.len() >= MAX_TREE_ENTRIES {
            return;
        }
        if !is_dir {
            out.push(FileNode {
                path,
                name,
                depth,
                is_dir: false,
            });
            continue;
        }

        // `java`/`kotlin` are source roots: show the package chain without the
        // root's own name, e.g. `dev.rstudio.fixture`.
        if (name == "java" || name == "kotlin") && depth > 0 {
            let (label, deepest) = compact_package(&path, &name);
            if label.contains('.') {
                let package_label = label[name.len() + 1..].to_string();
                out.push(FileNode {
                    path: deepest.clone(),
                    name: package_label,
                    depth,
                    is_dir: true,
                });
                walk(&deepest, depth + 1, out);
                continue;
            }
        }

        out.push(FileNode {
            path: path.clone(),
            name,
            depth,
            is_dir: true,
        });
        walk(&path, depth + 1, out);
    }
}

// ------------------------------------------------------------------ document

#[derive(Clone, Debug)]
pub struct Document {
    pub path: PathBuf,
    pub text: String,
    saved_text: String,
}

impl Document {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let text = fs::read_to_string(path)?;
        Ok(Self {
            path: path.to_path_buf(),
            saved_text: text.clone(),
            text,
        })
    }

    pub fn dirty(&self) -> bool {
        self.text != self.saved_text
    }

    pub fn save(&mut self) -> std::io::Result<()> {
        fs::write(&self.path, &self.text)?;
        self.saved_text = self.text.clone();
        Ok(())
    }

    pub fn revert(&mut self) {
        self.text = self.saved_text.clone();
    }

    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| self.path.display().to_string())
    }

    pub fn extension(&self) -> String {
        self.path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
    }
}

// -------------------------------------------------------------- run configs

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunConfig {
    pub label: &'static str,
    pub task: &'static str,
}

pub fn fixture_configs() -> Vec<RunConfig> {
    vec![
        RunConfig {
            label: "Free Debug",
            task: ":app:assembleFreeDebug",
        },
        RunConfig {
            label: "Pro Debug",
            task: ":app:assembleProDebug",
        },
    ]
}

/// The rule the CLI enforces, applied before a wrapper can start.
pub fn validate_task(task: &str) -> Result<(), String> {
    let task = task.trim();
    if task.is_empty() {
        return Err("Enter an assemble task, for example :app:assembleDebug".into());
    }
    if task.contains(char::is_whitespace) {
        return Err("A Gradle task cannot contain spaces".into());
    }
    let leaf = task.trim_start_matches(':').rsplit(':').next().unwrap_or("");
    let lower = leaf.to_lowercase();
    if !lower.starts_with("assemble") || leaf.len() <= "assemble".len() {
        return Err(format!(
            "`{leaf}` is not an assemble<Variant> task; use something like :app:assembleFreeDebug"
        ));
    }
    Ok(())
}

// ----------------------------------------------------------------------- log

pub struct LogBuffer {
    lines: VecDeque<String>,
    bytes: usize,
}

impl Default for LogBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl LogBuffer {
    pub fn new() -> Self {
        Self {
            lines: VecDeque::new(),
            bytes: 0,
        }
    }

    pub fn push(&mut self, line: String) {
        self.bytes += line.len() + 1;
        self.lines.push_back(line);
        while self.lines.len() > MAX_LOG_LINES || (self.bytes > MAX_LOG_BYTES && self.lines.len() > 1)
        {
            if let Some(old) = self.lines.pop_front() {
                self.bytes = self.bytes.saturating_sub(old.len() + 1);
            } else {
                break;
            }
        }
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.bytes = 0;
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn iter(&self) -> impl Iterator<Item = &String> {
        self.lines.iter()
    }

    pub fn text(&self) -> String {
        self.lines.iter().cloned().collect::<Vec<_>>().join("\n")
    }
}

// --------------------------------------------------------------------- runs

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunPhase {
    Idle,
    Running,
    Succeeded,
    Failed,
}

pub struct Run {
    pub task: String,
    pub phase: RunPhase,
    pub exit_code: Option<i32>,
    pub log: LogBuffer,
    child: Option<Child>,
    rx: Receiver<String>,
}

impl Run {
    pub fn start(cli: &Path, project: &Path, task: &str) -> std::io::Result<Self> {
        let mut command = Command::new(cli);
        command
            .arg("run")
            .arg("--project")
            .arg(project)
            .arg("--task")
            .arg(task)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }

        let mut child = command.spawn()?;
        let (tx, rx) = channel::<String>();

        if let Some(stdout) = child.stdout.take() {
            let tx_out = tx.clone();
            thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    let _ = tx_out.send(line);
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            let tx_err = tx;
            thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    let _ = tx_err.send(line);
                }
            });
        }

        Ok(Self {
            task: task.to_string(),
            phase: RunPhase::Running,
            exit_code: None,
            log: LogBuffer::new(),
            child: Some(child),
            rx,
        })
    }

    pub fn is_running(&self) -> bool {
        self.phase == RunPhase::Running
    }

    pub fn poll(&mut self) {
        loop {
            match self.rx.try_recv() {
                Ok(line) => self.log.push(line),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }

        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    self.exit_code = status.code();
                    self.phase = if status.success() {
                        RunPhase::Succeeded
                    } else {
                        RunPhase::Failed
                    };
                    self.child = None;
                    for line in self.rx.try_iter() {
                        self.log.push(line);
                    }
                }
                Ok(None) => {}
                Err(_) => {
                    self.phase = RunPhase::Failed;
                    self.child = None;
                }
            }
        }
    }
}

// ------------------------------------------------------------------ switches

// ------------------------------------------------------------------- find

/// Find-in-file state. Offsets are character offsets, matching egui's text
/// cursor coordinates rather than bytes.
#[derive(Clone, Debug, Default)]
pub struct FindState {
    pub open: bool,
    pub query: String,
    pub case_sensitive: bool,
    pub matches: Vec<usize>,
    pub active: usize,
    /// Request keyboard focus on the next frame (set when the bar opens).
    pub focus: bool,
}

/// Non-overlapping matches of `query` in `text`, as character offsets.
pub fn find_all(text: &str, query: &str, case_sensitive: bool) -> Vec<usize> {
    if query.is_empty() {
        return Vec::new();
    }
    let hay: Vec<char> = text.chars().collect();
    let needle: Vec<char> = query.chars().collect();
    if needle.len() > hay.len() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        let hit = needle.iter().enumerate().all(|(k, n)| {
            let h = hay[i + k];
            if case_sensitive {
                h == *n
            } else {
                h.eq_ignore_ascii_case(n)
            }
        });
        if hit {
            out.push(i);
            i += needle.len();
        } else {
            i += 1;
        }
    }
    out
}

/// 1-based line and column for a character offset.
pub fn line_col_at(text: &str, offset: usize) -> (usize, usize) {
    let mut line = 1;
    let mut column = 1;
    for (index, c) in text.chars().enumerate() {
        if index >= offset {
            break;
        }
        if c == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

/// Character offset of a 1-based line/column, clamped to the end of the text.
pub fn offset_of(text: &str, line: usize, column: usize) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let mut current = 1;
    let mut index = 0;
    while current < line && index < chars.len() {
        if chars[index] == '\n' {
            current += 1;
        }
        index += 1;
    }
    let offset = index + column.saturating_sub(1);
    offset.min(chars.len())
}

fn text_hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Byte span of a 1-based line: `(start, end_including_newline, content_end)`.
fn line_span(text: &str, line: usize) -> Option<(usize, usize, usize)> {
    if line == 0 {
        return None;
    }
    if text.is_empty() {
        return (line == 1).then_some((0, 0, 0));
    }
    let mut start = 0;
    for (index, raw) in text.split_inclusive('\n').enumerate() {
        let end = start + raw.len();
        let content_end = start + raw.trim_end_matches('\n').len();
        if index + 1 == line {
            return Some((start, end, content_end));
        }
        start = end;
    }
    None
}

/// Which tab the Build tool window shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BuildTab {
    #[default]
    Build,
    Problems,
    Logcat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchChoice {
    Save,
    Discard,
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingSwitch {
    Project(PathBuf),
    CloseTab(PathBuf),
}

// ------------------------------------------------------------------ settings

fn settings_path() -> Option<PathBuf> {
    let base = std::env::var("APPDATA").ok()?;
    Some(
        PathBuf::from(base)
            .join("RustStudio")
            .join("workspace.json"),
    )
}

fn settings_json() -> serde_json::Value {
    let Some(path) = settings_path() else {
        return serde_json::json!({});
    };
    let Ok(text) = fs::read_to_string(path) else {
        return serde_json::json!({});
    };
    serde_json::from_str(&text).unwrap_or_else(|_| serde_json::json!({}))
}

fn write_settings(value: &serde_json::Value) {
    let Some(path) = settings_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, value.to_string());
}

/// Store the current tool-window sizes so the next launch opens the same way.
pub fn save_ui_sizes(project_width: f32, build_height: f32) {
    let mut value = settings_json();
    if !value.is_object() {
        value = serde_json::json!({});
    }
    value["ui"] = serde_json::json!({
        "project_width": project_width,
        "build_height": build_height,
    });
    write_settings(&value);
}

fn load_settings() -> HashMap<String, String> {
    settings_json()
        .get("last_file")
        .and_then(|v| v.as_object())
        .map(|map| {
            map.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

/// Remembered tool-window sizes (project pane width, build pane height).
fn load_ui_sizes() -> (f32, f32) {
    let value = settings_json();
    let ui = value.get("ui");
    let width = ui
        .and_then(|u| u.get("project_width"))
        .and_then(|v| v.as_f64())
        .unwrap_or(300.0) as f32;
    let height = ui
        .and_then(|u| u.get("build_height"))
        .and_then(|v| v.as_f64())
        .unwrap_or(210.0) as f32;
    (width.clamp(160.0, 900.0), height.clamp(90.0, 600.0))
}

/// Persist the open tabs and the active one, so a restart lands the developer
/// back where they were.
fn remember_open_files(project: &Path, files: &[PathBuf], active: &Path) {
    let mut value = settings_json();
    if !value.is_object() {
        value = serde_json::json!({});
    }

    let mut last: HashMap<String, String> = load_settings();
    last.insert(
        project.display().to_string(),
        active.display().to_string(),
    );
    value["last_file"] = serde_json::json!(last);

    let mut open: HashMap<String, Vec<String>> = HashMap::new();
    if let Some(map) = value
        .get("open_files")
        .and_then(|v| v.as_object())
        .cloned()
    {
        for (project_key, list) in map {
            if let Some(items) = list.as_array() {
                open.insert(
                    project_key,
                    items
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect(),
                );
            }
        }
    }
    open.insert(
        project.display().to_string(),
        files.iter().map(|f| f.display().to_string()).collect(),
    );
    value["open_files"] = serde_json::json!(open);
    write_settings(&value);
}

/// Drop a project's saved tab list (all tabs closed) without touching `last_file`.
fn forget_open_files(project: &Path) {
    let mut value = settings_json();
    if !value.is_object() {
        return;
    }
    let key = project.display().to_string();
    if let Some(map) = value.get_mut("open_files").and_then(|v| v.as_object_mut()) {
        map.remove(&key);
    }
    write_settings(&value);
}

fn saved_last_file(project: &Path) -> Option<PathBuf> {
    let map = load_settings();
    let entry = map.get(&project.display().to_string())?;
    let path = PathBuf::from(entry);
    if path.is_file() {
        Some(path)
    } else {
        None
    }
}

/// Tabs saved for this project from a previous session.
fn saved_open_files(project: &Path) -> Vec<PathBuf> {
    let Some(path) = settings_path() else {
        return Vec::new();
    };
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    value
        .get("open_files")
        .and_then(|v| v.get(project.display().to_string()))
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(PathBuf::from))
                .filter(|p| p.is_file())
                .collect()
        })
        .unwrap_or_default()
}

/// Projects the Welcome screen offers, most recent first. Missing folders are
/// dropped so a deleted project does not linger in the list.
fn load_recent_projects() -> Vec<PathBuf> {
    settings_json()
        .get("recent_projects")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str())
                .map(PathBuf::from)
                .filter(|path| path.is_dir())
                .collect()
        })
        .unwrap_or_default()
}

fn remember_recent_projects(projects: &[PathBuf]) {
    let mut value = settings_json();
    if !value.is_object() {
        value = serde_json::json!({});
    }
    let paths: Vec<String> = projects
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    value["recent_projects"] = serde_json::json!(paths);
    write_settings(&value);
}

// ------------------------------------------------------------------- studio

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Banner {
    Error(String),
    Info(String),
}

pub struct Studio {
    pub project: Option<PathBuf>,
    /// Projects opened before, most recent first (Welcome screen).
    pub recent_projects: Vec<PathBuf>,
    pub tree: Vec<FileNode>,
    pub collapsed: HashSet<PathBuf>,
    /// Open editor buffers, in tab order.
    pub tabs: Vec<Document>,
    pub active_tab: usize,
    pub configs: Vec<RunConfig>,
    pub selected_config: usize,
    pub custom_task: String,
    pub use_custom: bool,
    pub edit_configs_open: bool,
    pub run: Option<Run>,
    pub banner: Option<Banner>,
    pub pending: Option<PendingSwitch>,
    pub cli: PathBuf,
    /// Tool windows.
    pub show_project: bool,
    pub show_build: bool,
    pub show_structure: bool,
    pub autoscroll: bool,
    /// Build tool window tab.
    pub build_tab: BuildTab,
    /// Devices reported by ADB for the device selector and Logcat.
    pub devices: Vec<crate::adb::Device>,
    pub devices_loaded: bool,
    pub device_error: Option<String>,
    pub selected_device: Option<String>,
    /// Running `adb logcat` for the selected device.
    pub logcat: Option<crate::adb::LogcatStream>,
    pub logcat_serial: Option<String>,
    pub logcat_log: LogBuffer,
    pub logcat_filter: String,
    pub logcat_level: crate::adb::LogLevel,
    pub logcat_error: Option<String>,
    /// Find in file.
    pub find: FindState,
    /// A character offset to reveal in the editor after the next frame.
    pub caret: Option<(PathBuf, usize)>,
    /// Go to File dialog.
    pub goto_file_open: bool,
    pub goto_file_query: String,
    pub goto_file_focus: bool,
    /// File Structure popup (Ctrl+F12) for the active editor.
    pub file_structure_open: bool,
    pub file_structure_query: String,
    pub file_structure_index: usize,
    pub file_structure_focus: bool,
    /// Recent Files popup (Ctrl+E), most recent first, per project.
    pub recent_files: Vec<PathBuf>,
    pub recent_files_open: bool,
    pub recent_files_query: String,
    pub recent_files_index: usize,
    pub recent_files_focus: bool,
    /// Outline of the active file, refreshed when its text changes.
    pub structure_cache: Vec<crate::structure::Item>,
    structure_key: Option<(PathBuf, u64)>,
    /// Editor navigation history for Back/Forward.
    pub history: Vec<(PathBuf, usize)>,
    pub history_index: Option<usize>,
    /// Cursor position in the active editor, 1-based (line, column).
    pub cursor: (usize, usize),
    /// A file/line to reveal in the editor after the next frame (set by
    /// clicking a build error).
    pub goto: Option<(PathBuf, usize)>,
    /// Remembered tool-window sizes.
    pub project_width: f32,
    pub build_height: f32,
    pub structure_height: f32,
    pub restore_session: bool,
}

impl Studio {
    pub fn new(cli: PathBuf) -> Self {
        let (project_width, build_height) = load_ui_sizes();
        Self {
            project: None,
            recent_projects: load_recent_projects(),
            tree: Vec::new(),
            collapsed: HashSet::new(),
            tabs: Vec::new(),
            active_tab: 0,
            configs: fixture_configs(),
            selected_config: 0,
            custom_task: String::new(),
            use_custom: false,
            edit_configs_open: false,
            run: None,
            banner: None,
            pending: None,
            cli,
            show_project: true,
            show_build: false,
            show_structure: false,
            autoscroll: true,
            build_tab: BuildTab::Build,
            devices: Vec::new(),
            devices_loaded: false,
            device_error: None,
            selected_device: None,
            logcat: None,
            logcat_serial: None,
            logcat_log: LogBuffer::new(),
            logcat_filter: String::new(),
            logcat_level: crate::adb::LogLevel::default(),
            logcat_error: None,
            find: FindState::default(),
            caret: None,
            goto_file_open: false,
            goto_file_query: String::new(),
            goto_file_focus: false,
            file_structure_open: false,
            file_structure_query: String::new(),
            file_structure_index: 0,
            file_structure_focus: false,
            recent_files: Vec::new(),
            recent_files_open: false,
            recent_files_query: String::new(),
            recent_files_index: 0,
            recent_files_focus: false,
            structure_cache: Vec::new(),
            structure_key: None,
            history: Vec::new(),
            history_index: None,
            cursor: (1, 1),
            goto: None,
            project_width,
            build_height,
            structure_height: 240.0,
            restore_session: true,
        }
    }

    pub fn task(&self) -> Result<String, String> {
        if self.use_custom {
            validate_task(&self.custom_task)?;
            Ok(self.custom_task.trim().to_string())
        } else {
            self.configs
                .get(self.selected_config)
                .map(|c| c.task.to_string())
                .ok_or_else(|| "No run configuration selected".to_string())
        }
    }

    /// Label shown in the toolbar dropdown.
    pub fn task_label(&self) -> String {
        if self.use_custom {
            if self.custom_task.trim().is_empty() {
                "Custom".to_string()
            } else {
                self.custom_task.trim().to_string()
            }
        } else {
            self.configs
                .get(self.selected_config)
                .map(|c| c.label.to_string())
                .unwrap_or_else(|| "Select configuration".to_string())
        }
    }

    pub fn is_running(&self) -> bool {
        self.run.as_ref().map(Run::is_running).unwrap_or(false)
    }

    pub fn doc(&self) -> Option<&Document> {
        self.tabs.get(self.active_tab)
    }

    pub fn doc_mut(&mut self) -> Option<&mut Document> {
        self.tabs.get_mut(self.active_tab)
    }

    pub fn request_project(&mut self, dir: &Path) {
        if self.tabs.iter().any(Document::dirty) {
            self.pending = Some(PendingSwitch::Project(dir.to_path_buf()));
        } else {
            self.load_project(dir);
        }
    }

    pub fn load_project(&mut self, dir: &Path) {
        // Normalise so the session file keys the project the same way whether it
        // was opened from the CLI as `./fixtures/demo-app` or via the picker.
        let absolute = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
        let dir = absolute.as_path();
        if !dir.is_dir() {
            self.banner = Some(Banner::Error(format!(
                "Not a directory: {}",
                dir.display()
            )));
            return;
        }
        self.project = Some(dir.to_path_buf());
        self.recent_projects.retain(|p| p != dir);
        self.recent_projects.insert(0, dir.to_path_buf());
        self.recent_projects.truncate(10);
        remember_recent_projects(&self.recent_projects);
        self.tree = scan_tree(dir);
        self.tabs.clear();
        self.active_tab = 0;
        self.history.clear();
        self.history_index = None;
        self.collapsed.clear();
        self.banner = None;
        self.run = None;
        self.find = FindState::default();
        self.caret = None;
        self.goto_file_open = false;
        self.goto_file_query.clear();
        self.file_structure_open = false;
        self.recent_files.clear();
        self.recent_files_open = false;
        self.structure_cache.clear();
        self.structure_key = None;
        self.build_tab = BuildTab::Build;

        if self.restore_session {
            for file in saved_open_files(dir) {
                self.open_tab(&file);
            }
            if let Some(active) = saved_last_file(dir) {
                self.open_tab(&active);
            }
        }
    }

    pub fn request_file(&mut self, path: &Path) {
        if self.tabs.iter().any(|d| d.path == path) {
            if let Some(index) = self.tabs.iter().position(|d| d.path == path) {
                self.focus_tab(index);
            }
            return;
        }
        self.open_tab(path);
    }

    pub fn open_tab(&mut self, path: &Path) {
        if let Some(index) = self.tabs.iter().position(|d| d.path == path) {
            self.focus_tab(index);
            return;
        }
        match Document::open(path) {
            Ok(doc) => {
                self.tabs.push(doc);
                self.active_tab = self.tabs.len() - 1;
                self.banner = None;
                self.remember_tabs();
                self.record_history(path, 1);
                self.remember_recent_file(path);
            }
            Err(e) => {
                self.banner = Some(Banner::Error(format!(
                    "Could not open {}: {e}",
                    path.display()
                )))
            }
        }
    }

    /// Open `path` and place the caret on `line` (1-based).
    pub fn open_at_line(&mut self, path: &Path, line: usize) {
        self.open_tab(path);
        let line = line.max(1);
        self.goto = Some((path.to_path_buf(), line));
        self.caret = None;
        self.cursor = (line, 1);
        self.record_history(path, line);
    }

    pub fn select_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.focus_tab(index);
            self.cursor = (1, 1);
            self.remember_tabs();
        }
    }

    /// Make `index` active, remember it as recent, and record the switch so
    /// Back returns to the file the developer was previously looking at.
    fn focus_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        let changed = self.active_tab != index;
        self.active_tab = index;
        let path = self.tabs[index].path.clone();
        self.remember_recent_file(&path);
        if changed {
            self.record_history(&path, 1);
            self.remember_tabs();
        }
    }

    fn remember_tabs(&self) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let files: Vec<PathBuf> = self.tabs.iter().map(|d| d.path.clone()).collect();
        if let Some(active) = self.tabs.get(self.active_tab) {
            remember_open_files(&project, &files, &active.path);
        } else {
            // All tabs closed; do not restore them on the next launch.
            forget_open_files(&project);
        }
    }

    pub fn request_close_tab(&mut self, index: usize) {
        let Some(doc) = self.tabs.get(index) else {
            return;
        };
        if doc.dirty() {
            self.pending = Some(PendingSwitch::CloseTab(doc.path.clone()));
        } else {
            self.close_tab_at(index);
        }
    }

    fn close_tab_at(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len().saturating_sub(1);
        }
        self.cursor = (1, 1);
        self.remember_tabs();
    }

    pub fn resolve_pending(&mut self, choice: SwitchChoice) {
        let Some(pending) = self.pending.clone() else {
            return;
        };

        if choice == SwitchChoice::Cancel {
            self.pending = None;
            return;
        }

        // The affected buffer: the tab being closed, or the dirty tab(s) for a
        // project switch.
        let target_index = match &pending {
            PendingSwitch::CloseTab(path) => self.tabs.iter().position(|d| &d.path == path),
            PendingSwitch::Project(_) => {
                let active = self.active_tab.min(self.tabs.len().saturating_sub(1));
                Some(active)
            }
        };

        if choice == SwitchChoice::Save {
            if let Some(index) = target_index {
                if let Some(doc) = self.tabs.get_mut(index) {
                    if let Err(e) = doc.save() {
                        self.banner = Some(Banner::Error(format!("Save failed: {e}")));
                        self.pending = None;
                        return;
                    }
                }
            }
        }

        self.pending = None;
        match pending {
            PendingSwitch::Project(path) => {
                for doc in self.tabs.iter_mut() {
                    if choice == SwitchChoice::Discard {
                        doc.revert();
                    }
                }
                self.load_project(&path);
            }
            PendingSwitch::CloseTab(path) => {
                if let Some(index) = self.tabs.iter().position(|d| d.path == path) {
                    if choice == SwitchChoice::Discard {
                        if let Some(doc) = self.tabs.get_mut(index) {
                            doc.revert();
                        }
                    }
                    self.close_tab_at(index);
                }
            }
        }
    }

    pub fn save_active(&mut self) -> Result<(), String> {
        let Some(doc) = self.doc_mut() else {
            return Ok(());
        };
        if !doc.dirty() {
            return Ok(());
        }
        doc.save()
            .map_err(|e| format!("Save failed, so Run did not start: {e}"))
    }

    /// Save every dirty buffer, then start the selected configuration.
    pub fn run_active(&mut self) -> Result<(), String> {
        if self.is_running() {
            return Err("A run is already in progress".into());
        }
        let project = self
            .project
            .clone()
            .ok_or_else(|| "Open a project first".to_string())?;
        let task = self.task()?;

        for doc in self.tabs.iter_mut() {
            if doc.dirty() {
                doc.save().map_err(|e| {
                    format!(
                        "Save failed for {}, so Run did not start: {e}",
                        doc.file_name()
                    )
                })?;
            }
        }

        match Run::start(&self.cli, &project, &task) {
            Ok(run) => {
                self.banner = None;
                self.run = Some(run);
                // Build opens when a run starts; the user can hide it again.
                self.show_build = true;
                Ok(())
            }
            Err(e) => {
                let message = format!("Could not start the build: {e}");
                self.banner = Some(Banner::Error(message.clone()));
                Err(message)
            }
        }
    }

    pub fn poll(&mut self) {
        if let Some(run) = self.run.as_mut() {
            run.poll();
        }
    }

    /// Called after polling so a failure surfaces the Build tool window.
    pub fn sync_tool_windows(&mut self) {
        if let Some(run) = self.run.as_ref() {
            if run.phase == RunPhase::Failed {
                self.show_build = true;
            }
        }
    }

    pub fn visible_tree(&self) -> Vec<&FileNode> {
        let mut hidden_until_depth: Option<usize> = None;
        let mut out = Vec::new();
        for node in &self.tree {
            if let Some(depth) = hidden_until_depth {
                if node.depth > depth {
                    continue;
                }
                hidden_until_depth = None;
            }
            out.push(node);
            if node.is_dir && self.collapsed.contains(&node.path) {
                hidden_until_depth = Some(node.depth);
            }
        }
        out
    }

    pub fn status_line(&self) -> String {
        match self.run.as_ref() {
            None => "Ready".to_string(),
            Some(run) => match run.phase {
                RunPhase::Running => format!("Running {}", run.task),
                RunPhase::Succeeded => "Build succeeded and launched".to_string(),
                RunPhase::Failed => "Run failed".to_string(),
                RunPhase::Idle => "Ready".to_string(),
            },
        }
    }

    /// Breadcrumb components for the active file, relative to the project.
    pub fn breadcrumbs(&self) -> Vec<String> {
        let Some(doc) = self.doc() else {
            return Vec::new();
        };
        let mut parts = Vec::new();
        if let Some(project) = self.project.as_ref() {
            if let Ok(relative) = doc.path.strip_prefix(project) {
                for component in relative.components() {
                    parts.push(component.as_os_str().to_string_lossy().to_string());
                }
                return parts;
            }
        }
        vec![doc.file_name()]
    }

    /// Toggle a tool window by name, used by the rail and shortcuts.
    pub fn toggle_project(&mut self) {
        self.show_project = !self.show_project;
    }

    pub fn toggle_build(&mut self) {
        self.show_build = !self.show_build;
    }

    pub fn toggle_structure(&mut self) {
        self.show_structure = !self.show_structure;
    }

    // ------------------------------------------------------------- devices

    /// Ask ADB which devices are attached. Called when the device menu or
    /// Logcat is opened, never on every frame.
    pub fn refresh_devices(&mut self) {
        self.devices_loaded = true;
        let listed = crate::adb::locate(None).and_then(|adb| crate::adb::list_devices(&adb));
        match listed {
            Ok(devices) => {
                self.device_error = None;
                if let Some(selected) = &self.selected_device {
                    if !devices
                        .iter()
                        .any(|d| d.serial == *selected && d.state == "device")
                    {
                        self.selected_device = None;
                    }
                }
                if self.selected_device.is_none() {
                    self.selected_device = devices
                        .iter()
                        .find(|d| d.state == "device")
                        .map(|d| d.serial.clone());
                }
                self.devices = devices;
            }
            Err(message) => {
                self.devices.clear();
                self.device_error = Some(message);
            }
        }
    }

    pub fn device_label(&self) -> String {
        self.selected_device
            .clone()
            .unwrap_or_else(|| "No devices".to_string())
    }

    // -------------------------------------------------------------- logcat

    pub fn start_logcat(&mut self) {
        if self.logcat.is_some() {
            return;
        }
        self.refresh_devices();
        let Some(serial) = self.selected_device.clone() else {
            self.logcat_error = Some(match &self.device_error {
                Some(error) => error.clone(),
                None => "No devices attached. Connect a device or start an emulator.".to_string(),
            });
            return;
        };
        match crate::adb::locate(None) {
            Ok(adb) => match crate::adb::LogcatStream::start(&adb, &serial) {
                Ok(stream) => {
                    self.logcat = Some(stream);
                    self.logcat_serial = Some(serial);
                    self.logcat_error = None;
                }
                Err(message) => self.logcat_error = Some(message),
            },
            Err(message) => self.logcat_error = Some(message),
        }
    }

    pub fn stop_logcat(&mut self) {
        if let Some(mut stream) = self.logcat.take() {
            stream.stop();
        }
    }

    /// Drain the logcat channel without blocking the frame.
    pub fn poll_logcat(&mut self) {
        let Some(stream) = self.logcat.as_mut() else {
            return;
        };
        let lines = stream.poll(200);
        let exited = stream.exited();
        let serial = self.logcat_serial.clone().unwrap_or_default();
        let drained = lines.is_empty();
        for line in lines {
            self.logcat_log.push(line);
        }
        // Keep the stream until its queued tail has been read.
        if exited && drained {
            self.logcat = None;
            self.logcat_error = Some(format!("logcat on {serial} ended"));
        }
    }

    /// Whether a logcat line passes the priority and text filters.
    pub fn logcat_visible(&self, line: &str) -> bool {
        if let Some(level) = crate::adb::LogLevel::of_line(line) {
            if level < self.logcat_level {
                return false;
            }
        }
        let needle = self.logcat_filter.trim().to_lowercase();
        needle.is_empty() || line.to_lowercase().contains(&needle)
    }

    /// Close the current project and return to the Welcome screen.
    pub fn close_project(&mut self) {
        self.project = None;
        self.tree.clear();
        self.tabs.clear();
        self.active_tab = 0;
        self.run = None;
        self.banner = None;
        self.pending = None;
        self.find = FindState::default();
        self.caret = None;
        self.goto = None;
        self.structure_cache.clear();
        self.structure_key = None;
        self.file_structure_open = false;
        self.recent_files_open = false;
        self.history.clear();
        self.history_index = None;
    }

    // ------------------------------------------------------------- history

    fn record_history(&mut self, path: &Path, line: usize) {
        let entry = (path.to_path_buf(), line.max(1));
        if let Some(index) = self.history_index {
            self.history.truncate(index + 1);
            if self.history.last() == Some(&entry) {
                self.history_index = Some(self.history.len() - 1);
                return;
            }
            // Opening a file and then jumping inside it is one destination.
            if let Some(last) = self.history.last_mut() {
                if last.0 == entry.0 {
                    *last = entry;
                    self.history_index = Some(self.history.len() - 1);
                    return;
                }
            }
        }
        self.history.push(entry);
        if self.history.len() > 100 {
            self.history.remove(0);
        }
        self.history_index = Some(self.history.len() - 1);
    }

    /// Open a file at a line without creating a new history entry.
    fn reveal_without_history(&mut self, path: &Path, line: usize) {
        if !path.is_file() {
            return;
        }
        if let Some(index) = self.tabs.iter().position(|doc| doc.path == path) {
            self.active_tab = index;
        } else if let Ok(doc) = Document::open(path) {
            self.tabs.push(doc);
            self.active_tab = self.tabs.len() - 1;
            self.remember_tabs();
            self.remember_recent_file(path);
        } else {
            return;
        }
        self.goto = Some((path.to_path_buf(), line.max(1)));
        self.caret = None;
        self.cursor = (line.max(1), 1);
    }

    pub fn can_nav_back(&self) -> bool {
        matches!(self.history_index, Some(index) if index > 0)
    }

    pub fn can_nav_forward(&self) -> bool {
        match self.history_index {
            Some(index) => index + 1 < self.history.len(),
            None => false,
        }
    }

    /// Go to the previous editor location, as Android Studio's Back arrow does.
    pub fn nav_back(&mut self) -> bool {
        let Some(index) = self.history_index else {
            return false;
        };
        if index == 0 {
            return false;
        }
        self.history_index = Some(index - 1);
        let (path, line) = self.history[index - 1].clone();
        self.reveal_without_history(&path, line);
        true
    }

    pub fn nav_forward(&mut self) -> bool {
        let Some(index) = self.history_index else {
            return false;
        };
        if index + 1 >= self.history.len() {
            return false;
        }
        self.history_index = Some(index + 1);
        let (path, line) = self.history[index + 1].clone();
        self.reveal_without_history(&path, line);
        true
    }

    // ------------------------------------------------------------ find in file

    pub fn open_find(&mut self) {
        self.find.open = true;
        self.find.focus = true;
        self.refresh_find();
    }

    pub fn close_find(&mut self) {
        self.find.open = false;
        self.find.focus = false;
    }

    /// Recompute matches for the active buffer, keeping the current match when
    /// it still exists.
    pub fn refresh_find(&mut self) {
        let case_sensitive = self.find.case_sensitive;
        let matches = match self.doc() {
            Some(doc) => find_all(&doc.text, &self.find.query, case_sensitive),
            None => Vec::new(),
        };
        if matches.is_empty() {
            self.find.active = 0;
        } else if self.find.active >= matches.len() {
            self.find.active = matches.len() - 1;
        }
        self.find.matches = matches;
    }

    /// Move to the next (or previous) match and place the caret on it.
    pub fn find_step(&mut self, backwards: bool) -> bool {
        self.refresh_find();
        if self.find.matches.is_empty() {
            return false;
        }
        let Some(doc) = self.doc() else {
            return false;
        };
        let path = doc.path.clone();
        let text = doc.text.clone();
        let caret = offset_of(&text, self.cursor.0, self.cursor.1);
        let matches = self.find.matches.clone();
        let on_match = matches.contains(&caret);
        let chosen = if backwards {
            if on_match {
                matches.iter().rposition(|m| *m < caret).unwrap_or(matches.len() - 1)
            } else {
                matches.iter().rposition(|m| *m <= caret).unwrap_or(matches.len() - 1)
            }
        } else if on_match {
            matches.iter().position(|m| *m > caret).unwrap_or(0)
        } else {
            matches.iter().position(|m| *m >= caret).unwrap_or(0)
        };

        let offset = matches[chosen];
        self.find.active = chosen;
        self.caret = Some((path, offset));
        self.cursor = line_col_at(&text, offset);
        true
    }

    pub fn find_label(&self) -> String {
        if self.find.query.is_empty() {
            return String::new();
        }
        if self.find.matches.is_empty() {
            return "No matches".to_string();
        }
        format!("{}/{}", self.find.active + 1, self.find.matches.len())
    }

    // ------------------------------------------------------------ go to file

    pub fn open_goto_file(&mut self) {
        self.goto_file_open = true;
        self.goto_file_query.clear();
        self.goto_file_focus = true;
    }

    /// Project files whose path or name matches `query`, best match first.
    pub fn file_candidates(&self, query: &str) -> Vec<(PathBuf, String)> {
        let project = self.project.as_deref();
        let needle = query.trim().to_lowercase();
        let mut hits: Vec<(u8, usize, PathBuf, String)> = Vec::new();
        for node in &self.tree {
            if node.is_dir {
                continue;
            }
            let relative = project
                .and_then(|root| node.path.strip_prefix(root).ok())
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|| node.name.clone());
            let name = node.name.to_lowercase();
            if !needle.is_empty() && !relative.to_lowercase().contains(&needle) {
                continue;
            }
            let rank = if needle.is_empty() {
                2
            } else if name.starts_with(&needle) {
                0
            } else if name.contains(&needle) {
                1
            } else {
                2
            };
            hits.push((rank, relative.len(), node.path.clone(), relative));
        }
        hits.sort_by(|a, b| (a.0, a.1, &a.3).cmp(&(b.0, b.1, &b.3)));
        hits.into_iter()
            .take(50)
            .map(|(_, _, path, relative)| (path, relative))
            .collect()
    }

    pub fn open_goto_file_path(&mut self, path: &Path) {
        self.goto_file_open = false;
        self.request_file(path);
    }

    // -------------------------------------------------------- file structure

    /// Open the File Structure popup for the active editor, as Ctrl+F12 does.
    pub fn open_file_structure(&mut self) {
        if self.doc().is_none() {
            return;
        }
        self.file_structure_open = true;
        self.file_structure_query.clear();
        self.file_structure_index = 0;
        self.file_structure_focus = true;
    }

    /// Outline entries matching the popup's filter, in file order.
    pub fn file_structure_items(&mut self) -> Vec<crate::structure::Item> {
        let query = self.file_structure_query.trim().to_lowercase();
        self.structure()
            .iter()
            .filter(|item| query.is_empty() || item.label.to_lowercase().contains(&query))
            .cloned()
            .collect()
    }

    pub fn choose_file_structure(&mut self, index: usize) {
        let line = self.file_structure_items().get(index).map(|item| item.line);
        if let Some(line) = line {
            if let Some(path) = self.doc().map(|doc| doc.path.clone()) {
                self.open_at_line(&path, line);
            }
        }
        self.file_structure_open = false;
    }

    // ----------------------------------------------------------- recent files

    fn remember_recent_file(&mut self, path: &Path) {
        self.recent_files.retain(|p| p != path);
        self.recent_files.insert(0, path.to_path_buf());
        self.recent_files.truncate(10);
    }

    pub fn open_recent_files(&mut self) {
        if self.recent_files.is_empty() {
            return;
        }
        self.recent_files_open = true;
        self.recent_files_query.clear();
        self.recent_files_index = 0;
        self.recent_files_focus = true;
    }

    pub fn recent_file_candidates(&self) -> Vec<PathBuf> {
        let query = self.recent_files_query.trim().to_lowercase();
        self.recent_files
            .iter()
            .filter(|path| {
                if query.is_empty() {
                    return true;
                }
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                name.contains(&query) || path.to_string_lossy().to_lowercase().contains(&query)
            })
            .cloned()
            .collect()
    }

    pub fn open_recent_file(&mut self, path: &Path) {
        self.recent_files_open = false;
        self.request_file(path);
    }

    /// Close every tab except `keep`; refuses when one of them has edits.
    pub fn close_other_tabs(&mut self, keep: usize) -> Result<(), String> {
        if keep >= self.tabs.len() {
            return Ok(());
        }
        if self
            .tabs
            .iter()
            .enumerate()
            .any(|(index, doc)| index != keep && doc.dirty())
        {
            return Err(
                "Save or discard changes in the other files before closing them.".to_string(),
            );
        }
        let keep_path = self.tabs[keep].path.clone();
        self.tabs.retain(|doc| doc.path == keep_path);
        self.active_tab = 0;
        self.remember_tabs();
        Ok(())
    }

    pub fn close_all_tabs(&mut self) -> Result<(), String> {
        if self.tabs.iter().any(Document::dirty) {
            return Err("Save or discard changes before closing all files.".to_string());
        }
        self.tabs.clear();
        self.active_tab = 0;
        self.remember_tabs();
        Ok(())
    }

    // --------------------------------------------------------- line commands

    /// `Ctrl+D`: copy the caret's line below it and keep the caret on the copy.
    pub fn duplicate_line(&mut self) {
        let (line, column) = self.cursor;
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let Some((start, end, content_end)) = line_span(&doc.text, line) else {
            return;
        };
        let snippet = doc.text[start..content_end].to_string();
        let mut insertion = String::new();
        if end == doc.text.len() && !doc.text.ends_with('\n') {
            insertion.push('\n');
        }
        insertion.push_str(&snippet);
        insertion.push('\n');
        doc.text.insert_str(end, &insertion);
        let width = snippet.chars().count() + 1;
        self.cursor = (line + 1, column.min(width));
        self.caret = None;
        self.goto = None;
    }

    /// `Ctrl+Y`: remove the caret's whole line.
    pub fn delete_line(&mut self) {
        let (line, column) = self.cursor;
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let Some((start, end, _)) = line_span(&doc.text, line) else {
            return;
        };
        doc.text.replace_range(start..end, "");
        // A trailing newline leaves an empty addressable last line, so count
        // newlines rather than `lines()` when clamping the caret.
        let max_line = doc.text.matches('\n').count() + 1;
        let new_line = line.min(max_line);
        let width = line_span(&doc.text, new_line)
            .map(|(start, _, content_end)| doc.text[start..content_end].chars().count() + 1)
            .unwrap_or(1);
        self.cursor = (new_line, column.min(width));
        self.caret = None;
        self.goto = None;
    }

    /// `Alt+Shift+Up/Down`: swap the caret's line with its neighbour.
    pub fn move_line(&mut self, down: bool) {
        let (line, column) = self.cursor;
        let Some(doc) = self.doc_mut() else {
            return;
        };
        if down {
            let Some((start, end, _)) = line_span(&doc.text, line) else {
                return;
            };
            if end >= doc.text.len() {
                return;
            }
            let Some((_, next_end, _)) = line_span(&doc.text, line + 1) else {
                return;
            };
            let current = doc.text[start..end].to_string();
            let next = doc.text[end..next_end].to_string();
            doc.text
                .replace_range(start..next_end, &format!("{next}{current}"));
            self.cursor = (line + 1, column);
        } else {
            if line <= 1 {
                return;
            }
            let Some((prev_start, prev_end, _)) = line_span(&doc.text, line - 1) else {
                return;
            };
            let Some((_, end, _)) = line_span(&doc.text, line) else {
                return;
            };
            let previous = doc.text[prev_start..prev_end].to_string();
            let current = doc.text[prev_end..end].to_string();
            let combined = if current.ends_with('\n') {
                format!("{current}{previous}")
            } else {
                format!("{current}\n{}", previous.trim_end_matches('\n'))
            };
            doc.text.replace_range(prev_start..end, &combined);
            self.cursor = (line - 1, column);
        }
        self.caret = None;
        self.goto = None;
    }

    /// `Ctrl+/`: comment or uncomment the caret's line.
    pub fn toggle_comment(&mut self) {
        let (line, column) = self.cursor;
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let is_xml = doc.extension() == "xml";
        let Some((start, _, content_end)) = line_span(&doc.text, line) else {
            return;
        };
        let original = doc.text[start..content_end].to_string();
        let indent = original.len() - original.trim_start().len();
        let body = &original[indent..];
        let replacement = if is_xml {
            if body.starts_with("<!--") && body.ends_with("-->") && body.len() >= 7 {
                let inner = &body[4..body.len() - 3];
                let inner = inner.strip_prefix(' ').unwrap_or(inner);
                let inner = inner.strip_suffix(' ').unwrap_or(inner);
                format!("{}{}", &original[..indent], inner)
            } else {
                format!("{}<!-- {} -->", &original[..indent], body)
            }
        } else if let Some(rest) = body.strip_prefix("//") {
            // Tolerate `//foo` as well as `// foo` when uncommenting.
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            format!("{}{}", &original[..indent], rest)
        } else {
            format!("{}// {}", &original[..indent], body)
        };
        let delta = replacement.chars().count() as isize - original.chars().count() as isize;
        doc.text.replace_range(start..content_end, &replacement);
        let column = (column as isize + delta).max(1) as usize;
        self.cursor = (line, column);
        self.caret = None;
        self.goto = None;
    }

    // ------------------------------------------------------------- structure

    /// Outline of the active file, parsed once per distinct buffer revision.
    pub fn structure(&mut self) -> &[crate::structure::Item] {
        let key = self.doc().map(|doc| (doc.path.clone(), text_hash(&doc.text)));
        if key != self.structure_key {
            let parsed = match self.doc() {
                Some(doc) => crate::structure::parse(&doc.text, &doc.extension()),
                None => Vec::new(),
            };
            self.structure_cache = parsed;
            self.structure_key = key;
        }
        &self.structure_cache
    }
}

/// Pull `path/File.java:18:` style locations out of a build log line and resolve
/// them against the project so the UI can offer to open them.
pub fn error_location(line: &str, project: Option<&Path>) -> Option<(PathBuf, usize)> {
    let bytes: Vec<char> = line.chars().collect();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == ':' {
            index += 1;
            continue;
        }
        // Find a token that looks like a source file reference.
        let start = index;
        let mut end = index;
        while end < bytes.len() && !bytes[end].is_whitespace() && bytes[end] != ':' {
            end += 1;
        }
        let token: String = bytes[start..end].iter().collect();
        let is_source = token.ends_with(".java")
            || token.ends_with(".kt")
            || token.ends_with(".xml")
            || token.ends_with(".gradle")
            || token.ends_with(".kts");
        if is_source
            && bytes.get(end) == Some(&':')
            && bytes.get(end + 1).map(|c| c.is_ascii_digit()) == Some(true)
        {
            let mut digits = String::new();
            let mut cursor = end + 1;
            while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                digits.push(bytes[cursor]);
                cursor += 1;
            }
            // Accept `file:line` only when a separator follows, so timestamps and
            // other colon-number pairs are ignored.
            let terminated = matches!(
                bytes.get(cursor),
                Some(':') | Some(')') | Some(',') | None
            );
            if terminated {
                let line_number: usize = digits.parse().ok()?;
                let raw = PathBuf::from(&token);
                let resolved = if raw.is_file() {
                    Some(raw)
                } else {
                    project
                        .and_then(|root| {
                            let relative = token.replace('\\', "/");
                            let mut candidate = root.to_path_buf();
                            for part in relative.split('/') {
                                if !part.is_empty() && part != "." {
                                    candidate.push(part);
                                }
                            }
                            if candidate.is_file() {
                                Some(candidate)
                            } else {
                                None
                            }
                        })
                        .or_else(|| {
                            // Fall back to a unique file name match in the project.
                            let root = project?;
                            find_by_name(root, &token)
                        })
                };
                if let Some(path) = resolved {
                    return Some((path, line_number));
                }
            }
            index = end.max(start + 1);
            continue;
        }
        index = if end == start { start + 1 } else { end };
    }
    None
}

fn find_by_name(dir: &Path, name: &str) -> Option<PathBuf> {
    let file_name = Path::new(name).file_name()?.to_string_lossy().to_string();
    fn visit(dir: &Path, file_name: &str, depth: usize) -> Option<PathBuf> {
        if depth > 8 {
            return None;
        }
        let entries = fs::read_dir(dir).ok()?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if SKIP_DIRS.contains(&entry.file_name().to_string_lossy().as_ref()) {
                    continue;
                }
                if let Some(found) = visit(&path, file_name, depth + 1) {
                    return Some(found);
                }
            } else if entry.file_name().to_string_lossy() == file_name {
                return Some(path);
            }
        }
        None
    }
    visit(dir, &file_name, 0)
}

/// Locate the CLI binary: explicit override, near the GUI executable, then PATH.
pub fn find_cli() -> PathBuf {
    if let Ok(explicit) = std::env::var("RSTUDIO_CLI") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return path;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent();
        for _ in 0..3 {
            let Some(current) = dir else { break };
            let candidate = current.join("rstudio.exe");
            if candidate.is_file() {
                return candidate;
            }
            dir = current.parent();
        }
    }
    PathBuf::from("rstudio")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rstudio-model-{}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst),
            name
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn studio_for(root: &Path) -> Studio {
        let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
        studio.restore_session = false;
        studio.load_project(root);
        studio
    }

    #[test]
    fn tree_skips_generated_directories() {
        let root = scratch("tree");
        fs::create_dir_all(root.join("app/src/main")).unwrap();
        fs::create_dir_all(root.join("app/build/outputs")).unwrap();
        fs::create_dir_all(root.join(".gradle")).unwrap();
        fs::write(root.join("settings.gradle.kts"), "").unwrap();
        fs::write(root.join("app/src/main/Main.java"), "").unwrap();

        let names: Vec<String> = scan_tree(&root).into_iter().map(|n| n.name).collect();
        assert!(names.contains(&"settings.gradle.kts".to_string()));
        assert!(names.contains(&"Main.java".to_string()));
        assert!(!names.contains(&"build".to_string()));
        assert!(!names.contains(&".gradle".to_string()));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn package_chains_are_compacted_to_one_row() {
        let root = scratch("package");
        let pkg = root.join("app/src/main/java/dev/rstudio/fixture");
        fs::create_dir_all(&pkg).unwrap();
        fs::write(pkg.join("MainActivity.java"), "class MainActivity {}").unwrap();

        let tree = scan_tree(&root);
        let labels: Vec<&str> = tree.iter().map(|n| n.name.as_str()).collect();
        assert!(
            labels.contains(&"dev.rstudio.fixture"),
            "expected compact package row, got {labels:?}"
        );
        assert!(
            !labels.contains(&"dev"),
            "intermediate package rows should be gone: {labels:?}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn tabs_keep_independent_buffers() {
        let root = scratch("tabs");
        let a = root.join("a.txt");
        let b = root.join("b.txt");
        fs::write(&a, "alpha").unwrap();
        fs::write(&b, "beta").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&a);
        studio.request_file(&b);
        assert_eq!(studio.tabs.len(), 2);
        assert_eq!(studio.doc().unwrap().file_name(), "b.txt");

        studio.doc_mut().unwrap().text = "beta edited".into();
        studio.select_tab(0);
        assert_eq!(studio.doc().unwrap().text, "alpha");
        studio.select_tab(1);
        assert_eq!(studio.doc().unwrap().text, "beta edited");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn closing_a_dirty_tab_asks_first() {
        let root = scratch("close");
        let a = root.join("a.txt");
        fs::write(&a, "alpha").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&a);
        studio.doc_mut().unwrap().text = "edited".into();

        studio.request_close_tab(0);
        assert_eq!(studio.tabs.len(), 1, "tab closed without asking");
        assert!(studio.pending.is_some());

        studio.resolve_pending(SwitchChoice::Cancel);
        assert_eq!(studio.tabs.len(), 1);
        assert_eq!(studio.doc().unwrap().text, "edited");

        studio.request_close_tab(0);
        studio.resolve_pending(SwitchChoice::Save);
        assert!(studio.tabs.is_empty());
        assert_eq!(fs::read_to_string(&a).unwrap(), "edited");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn discarding_a_closed_tab_leaves_the_file_alone() {
        let root = scratch("close-discard");
        let a = root.join("a.txt");
        fs::write(&a, "alpha").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&a);
        studio.doc_mut().unwrap().text = "edited".into();
        studio.request_close_tab(0);
        studio.resolve_pending(SwitchChoice::Discard);

        assert!(studio.tabs.is_empty());
        assert_eq!(fs::read_to_string(&a).unwrap(), "alpha");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn switching_projects_with_unsaved_edits_waits_for_a_decision() {
        let root = scratch("switch");
        let a = root.join("a.txt");
        fs::write(&a, "alpha").unwrap();
        let other = scratch("switch-other");

        let mut studio = studio_for(&root);
        studio.request_file(&a);
        studio.doc_mut().unwrap().text = "changed".into();

        studio.request_project(&other);
        assert_eq!(
            studio.project.as_ref().map(|p| p.display().to_string()),
            Some(root.display().to_string()),
            "project switched while an edit was unsaved"
        );
        studio.resolve_pending(SwitchChoice::Cancel);
        assert_eq!(studio.doc().unwrap().text, "changed");

        studio.request_project(&other);
        studio.resolve_pending(SwitchChoice::Save);
        assert_eq!(fs::read_to_string(&a).unwrap(), "changed");
        assert_eq!(
            studio.project.as_ref().map(|p| p.display().to_string()),
            Some(other.display().to_string())
        );

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&other);
    }

    #[test]
    fn invalid_custom_task_is_refused_before_starting_anything() {
        let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
        studio.use_custom = true;
        studio.custom_task = "clean".into();
        studio.project = Some(std::env::temp_dir());

        let err = studio.run_active().unwrap_err();
        assert!(err.contains("assemble<Variant>"), "{err}");
        assert!(studio.run.is_none());
    }

    #[test]
    fn failed_save_blocks_the_run() {
        let root = scratch("save-fail");
        let dir = root.join("gone");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        fs::write(&file, "a").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.doc_mut().unwrap().text = "edited".into();
        fs::remove_dir_all(&dir).unwrap();

        let err = studio.run_active().unwrap_err();
        assert!(err.contains("Run did not start"), "{err}");
        assert!(studio.run.is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn log_buffer_stays_bounded() {
        let mut log = LogBuffer::new();
        for i in 0..10_000 {
            log.push(format!("line {i} {}", "x".repeat(200)));
        }
        assert!(log.len() <= MAX_LOG_LINES);
        assert!(log.bytes() <= MAX_LOG_BYTES.max(201));
    }

    #[test]
    fn build_window_opens_on_run_and_can_be_hidden() {
        let root = scratch("toolwindow");
        let mut studio = studio_for(&root);
        assert!(!studio.show_build, "Build starts collapsed");

        studio.toggle_build();
        assert!(studio.show_build);
        studio.toggle_build();
        assert!(!studio.show_build);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn build_errors_resolve_to_a_file_and_line() {
        let root = scratch("errors");
        let pkg = root.join("app/src/main/java/dev/rstudio/fixture");
        fs::create_dir_all(&pkg).unwrap();
        let file = pkg.join("MainActivity.java");
        fs::write(&file, "class MainActivity {}").unwrap();

        // Absolute path, as Gradle prints it.
        let absolute = format!("{}:18: error: ';' expected", file.display());
        let found = error_location(&absolute, Some(&root)).expect("absolute location");
        assert_eq!(found.0, file);
        assert_eq!(found.1, 18);

        // Path relative to the project root, with forward slashes.
        let relative = "app/src/main/java/dev/rstudio/fixture/MainActivity.java:7: error: bad";
        let found = error_location(relative, Some(&root)).expect("relative location");
        assert_eq!(found.0, file);
        assert_eq!(found.1, 7);

        // Bare file name falls back to a project search.
        let bare = "MainActivity.java:3: error: bad";
        let found = error_location(bare, Some(&root)).expect("bare location");
        assert_eq!(found.0, file);
        assert_eq!(found.1, 3);

        // Ordinary log lines and timestamps are not locations.
        assert!(error_location("BUILD FAILED in 12s", Some(&root)).is_none());
        assert!(error_location("12:34:56 Starting build", Some(&root)).is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn opening_at_a_line_positions_the_caret() {
        let root = scratch("goto");
        let file = root.join("Main.java");
        fs::write(&file, "one\ntwo\nthree\n").unwrap();

        let mut studio = studio_for(&root);
        studio.open_at_line(&file, 3);
        assert_eq!(studio.cursor, (3, 1));
        assert_eq!(studio.goto, Some((file, 3)));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn breadcrumbs_follow_the_active_file() {
        let root = scratch("breadcrumbs");
        let pkg = root.join("app/src/main/java/dev/rstudio/fixture");
        fs::create_dir_all(&pkg).unwrap();
        let file = pkg.join("MainActivity.java");
        fs::write(&file, "class MainActivity {}").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        let trail = studio.breadcrumbs();
        assert_eq!(
            trail.last().map(String::as_str),
            Some("MainActivity.java")
        );
        assert!(trail.contains(&"java".to_string()));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn find_matches_respect_case_and_offsets() {
        let text = "alpha Beta alpha";
        assert_eq!(find_all(text, "alpha", false), vec![0, 11]);
        assert_eq!(find_all(text, "Alpha", false), vec![0, 11]);
        assert_eq!(find_all(text, "alpha", true), vec![0, 11]);
        assert_eq!(find_all(text, "ALPHA", true), Vec::<usize>::new());
        assert_eq!(find_all(text, "", false), Vec::<usize>::new());
        assert_eq!(line_col_at(text, 11), (1, 12));
        assert_eq!(offset_of(text, 1, 12), 11);
        assert_eq!(line_col_at("a\nb\nc", 4), (3, 1));
    }

    #[test]
    fn find_steps_through_every_match_and_wraps() {
        let root = scratch("find");
        let file = root.join("a.txt");
        fs::write(&file, "alpha beta alpha").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.find.open = true;
        studio.find.query = "alpha".into();
        studio.refresh_find();
        assert_eq!(studio.find_label(), "1/2");

        assert!(studio.find_step(false));
        assert_eq!(studio.cursor, (1, 12));
        assert_eq!(studio.find_label(), "2/2");
        assert!(studio.find_step(false));
        assert_eq!(studio.cursor, (1, 1));
        assert_eq!(studio.find_label(), "1/2");
        assert!(studio.find_step(true));
        assert_eq!(studio.find_label(), "2/2");

        studio.find.query = "nothing".into();
        studio.refresh_find();
        assert_eq!(studio.find_label(), "No matches");
        assert!(!studio.find_step(false));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn go_to_file_ranks_name_matches_first() {
        let root = scratch("goto");
        fs::create_dir_all(root.join("app/src")).unwrap();
        fs::write(root.join("app/src/strings.xml"), "").unwrap();
        fs::write(root.join("app/src/Main.java"), "").unwrap();
        fs::write(root.join("README.md"), "").unwrap();

        let studio = studio_for(&root);
        let hits = studio.file_candidates("strings");
        assert_eq!(hits.len(), 1);
        assert!(hits[0].1.ends_with("app/src/strings.xml"));
        assert!(hits[0].1.contains('/'), "candidates use project-relative paths");

        let all = studio.file_candidates("");
        assert!(all.len() >= 3, "empty query should list project files");
        assert!(studio.file_candidates("no-such-file").is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn structure_cache_follows_the_active_buffer() {
        let root = scratch("structure");
        let file = root.join("MainActivity.java");
        fs::write(&file, "class MainActivity {\n  void onCreate() {}\n}\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        let labels: Vec<String> = studio.structure().iter().map(|i| i.label.clone()).collect();
        assert!(labels.contains(&"MainActivity".to_string()));
        assert!(labels.contains(&"onCreate()".to_string()));

        studio.doc_mut().unwrap().text =
            "class MainActivity {\n  void onCreate() {}\n  void added() {}\n}\n".to_string();
        let labels: Vec<String> = studio.structure().iter().map(|i| i.label.clone()).collect();
        assert!(
            labels.contains(&"added()".to_string()),
            "outline did not refresh after an edit: {labels:?}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn history_walks_back_and_forward_between_edits() {
        let root = scratch("history");
        let a = root.join("a.txt");
        let b = root.join("b.txt");
        fs::write(&a, "alpha").unwrap();
        fs::write(&b, "beta\ngamma\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&a);
        studio.request_file(&b);
        studio.open_at_line(&b, 2);
        assert!(studio.can_nav_back());
        assert!(!studio.can_nav_forward());

        assert!(studio.nav_back());
        assert_eq!(studio.doc().map(|d| d.file_name()), Some("a.txt".to_string()));
        assert!(!studio.can_nav_back());
        assert!(studio.can_nav_forward());

        assert!(studio.nav_forward());
        assert_eq!(studio.doc().map(|d| d.file_name()), Some("b.txt".to_string()));
        assert_eq!(studio.cursor, (2, 1));
        assert!(!studio.nav_forward());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn closing_the_project_returns_to_the_welcome_state() {
        let root = scratch("close-project");
        let file = root.join("a.txt");
        fs::write(&file, "alpha").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);

        studio.close_project();
        assert!(studio.project.is_none());
        assert!(studio.tabs.is_empty());
        assert!(studio.tree.is_empty());
        assert!(!studio.can_nav_back());
        assert!(!studio.can_nav_forward());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn logcat_filter_applies_priority_and_text() {
        let root = scratch("logcat-filter");
        let mut studio = studio_for(&root);
        let info = "12-06 10:00:00.000  1  1 I Tag: hello";
        let error = "12-06 10:00:01.000  1  1 E Tag: crash now";
        studio.logcat_log.push(info.to_string());
        studio.logcat_log.push(error.to_string());
        studio
            .logcat_log
            .push("--------- beginning of main".to_string());

        assert!(studio.logcat_visible(info));
        studio.logcat_level = crate::adb::LogLevel::Warn;
        assert!(!studio.logcat_visible(info));
        assert!(studio.logcat_visible(error));
        assert!(studio.logcat_visible("--------- beginning of main"));

        studio.logcat_level = crate::adb::LogLevel::Verbose;
        studio.logcat_filter = "CRASH".to_string();
        assert!(!studio.logcat_visible(info));
        assert!(studio.logcat_visible(error));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn recent_files_are_newest_first_and_filterable() {
        let root = scratch("recent-files");
        let alpha = root.join("alpha.txt");
        let beta = root.join("beta.txt");
        fs::write(&alpha, "a").unwrap();
        fs::write(&beta, "b").unwrap();
        let mut studio = studio_for(&root);

        studio.request_file(&alpha);
        studio.request_file(&beta);
        assert_eq!(
            studio.recent_file_candidates(),
            vec![beta.clone(), alpha.clone()]
        );

        studio.recent_files_query = "ALP".to_string();
        assert_eq!(studio.recent_file_candidates(), vec![alpha.clone()]);

        assert_eq!(studio.close_all_tabs(), Ok(()));
        assert!(studio.tabs.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn close_others_keeps_one_tab_and_refuses_dirty_ones() {
        let root = scratch("close-others");
        let a = root.join("a.txt");
        let b = root.join("b.txt");
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&a);
        studio.request_file(&b);

        assert_eq!(studio.close_other_tabs(0), Ok(()));
        assert_eq!(studio.tabs.len(), 1);
        assert_eq!(studio.tabs[0].path, a);

        studio.request_file(&b);
        studio.tabs[1].text.push('!');
        assert!(studio.close_other_tabs(0).is_err());
        assert_eq!(studio.tabs.len(), 2, "dirty tabs must survive Close Others");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn editor_line_commands_edit_the_caret_line() {
        let root = scratch("line-commands");
        let file = root.join("a.txt");
        fs::write(&file, "alpha\nbeta\ngamma\n").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.cursor = (2, 1);

        studio.duplicate_line();
        assert_eq!(studio.doc().unwrap().text, "alpha\nbeta\nbeta\ngamma\n");
        assert_eq!(studio.cursor, (3, 1));

        studio.delete_line();
        assert_eq!(studio.doc().unwrap().text, "alpha\nbeta\ngamma\n");

        studio.cursor = (2, 1);
        studio.move_line(true);
        assert_eq!(studio.doc().unwrap().text, "alpha\ngamma\nbeta\n");
        assert_eq!(studio.cursor, (3, 1));

        studio.toggle_comment();
        assert_eq!(studio.doc().unwrap().text, "alpha\ngamma\n// beta\n");
        studio.toggle_comment();
        assert_eq!(studio.doc().unwrap().text, "alpha\ngamma\nbeta\n");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn toggle_comment_uses_xml_comments() {
        let root = scratch("xml-comment");
        let file = root.join("layout.xml");
        fs::write(&file, "<Button/>\n").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.cursor = (1, 1);

        studio.toggle_comment();
        assert_eq!(studio.doc().unwrap().text, "<!-- <Button/> -->\n");
        studio.toggle_comment();
        assert_eq!(studio.doc().unwrap().text, "<Button/>\n");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn delete_last_content_line_leaves_an_empty_line_for_the_caret() {
        let root = scratch("delete-last");
        let file = root.join("a.txt");
        fs::write(&file, "a\nb\n").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.cursor = (2, 1);

        studio.delete_line();
        assert_eq!(studio.doc().unwrap().text, "a\n");
        assert_eq!(studio.cursor, (2, 1), "caret should stay on line 2");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn toggle_comment_uncomments_lines_without_a_space() {
        let root = scratch("comment-no-space");
        let file = root.join("a.java");
        fs::write(&file, "  //plain\n").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.cursor = (1, 3);

        studio.toggle_comment();
        assert_eq!(studio.doc().unwrap().text, "  plain\n");
        studio.toggle_comment();
        assert_eq!(studio.doc().unwrap().text, "  // plain\n");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn duplicate_line_handles_a_last_line_without_newline() {
        let root = scratch("duplicate-last");
        let file = root.join("a.txt");
        fs::write(&file, "a\nb").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.cursor = (2, 1);

        studio.duplicate_line();
        assert_eq!(studio.doc().unwrap().text, "a\nb\nb\n");
        assert_eq!(studio.cursor, (3, 1));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn switching_to_an_open_tab_is_recorded_in_history() {
        let root = scratch("tab-history");
        let a = root.join("a.txt");
        let b = root.join("b.txt");
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&a);
        studio.request_file(&b);
        studio.request_file(&a);

        assert!(studio.nav_back());
        assert_eq!(studio.doc().map(|d| d.file_name()), Some("b.txt".to_string()));
        assert!(studio.nav_forward());
        assert_eq!(studio.doc().map(|d| d.file_name()), Some("a.txt".to_string()));

        let _ = fs::remove_dir_all(&root);
    }
}
