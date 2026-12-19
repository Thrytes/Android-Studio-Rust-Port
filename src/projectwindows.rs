//! Project windows: the model behind "Open project in another window" (RS-010).
//!
//! Android Studio can keep several projects open at once, each in its own
//! window with an independent root, editor session and settings. This module
//! is the pure state behind that: a [`WindowManager`] owns the open
//! [`ProjectWindow`]s, the global default [`Settings`] and the focused window.
//!
//! Opening a root that is already open focuses its window instead of
//! duplicating the project; [`WindowManager::open_in_new_window`] is the
//! explicit "Open Project in Another Window" action and always creates one.
//! Root identity is compared with [`root_key`], which folds Windows path
//! spelling (case, `\` versus `/`, `.`/`..`, repeated and trailing
//! separators).
//!
//! Settings resolve in two layers: a window's own overrides win over the
//! global defaults. Editing a setting in one window therefore never changes
//! another window, while changing a default still reaches every window that
//! has not overridden that key.
//!
//! # Format
//!
//! [`WindowManager::save_session`] writes UTF-8 text and
//! [`WindowManager::load_session`] reads it back. LF and CRLF line endings are
//! accepted, a leading byte-order mark is ignored, and blank lines and lines
//! whose first non-blank character is `#` are comments.
//!
//! ```text
//! session 1
//! default theme = dark
//! focus C:/projects/demo
//! window C:/projects/demo
//!   setting theme = light
//!   doc src/Main.kt caret=120 dirty
//!   doc src/Util.kt
//!   active src/Main.kt
//! window C:/projects/other
//!   setting font_size = 18
//! ```
//!
//! Directives:
//!
//! - `session <n>` - format version. Only `1` is understood; anything else is
//!   reported as an error and parsing continues on a best-effort basis.
//! - `default <key> = <value>` - a global default setting.
//! - `focus <root>` - the window to focus after loading. It is resolved after
//!   the whole file has been read, so it may appear before its `window`.
//! - `window <root>` - start a new window. Every directive starts a fresh
//!   window, even for a root that is already open.
//! - `setting <key> = <value>` - a per-window override; only valid inside a
//!   window.
//! - `doc <path> [caret=<n>] [dirty]` - open a document. The caret is a
//!   character offset and defaults to `0`. The trailing `dirty` flag and
//!   `caret=<n>` field are recognised from the end, so the path may contain
//!   spaces; a path that begins with `caret=` or ends with ` caret=<digits>`
//!   cannot be expressed.
//! - `active <path>` - make an already-open document active; only valid inside
//!   a window.
//!
//! Setting values, paths and roots escape `%` as `%%`, a line feed as `%0A`
//! and a carriage return as `%0D`; any other `%` sequence is kept literally,
//! so ordinary Windows paths such as `C:\100%\demo` are written unchanged.
//!
//! A malformed line never stops the load: it is collected in
//! [`SessionLoad::errors`] with its 1-based line number, and everything
//! understood before it stays. Parsing never panics, whatever the input.

use std::collections::BTreeMap;
use std::fmt;

/// Stable identifier of one project window.
///
/// Ids start at 1, are handed out once and are never reused, so the id of a
/// closed window can never name a different window later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowId(u64);

impl WindowId {
    /// Raw numeric value, useful for persistence and logs.
    pub fn value(self) -> u64 {
        self.0
    }
}

impl fmt::Display for WindowId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "window {}", self.0)
    }
}

/// Canonical comparison key for a project root path.
///
/// Windows path identity ignores case and separator style, so the key
/// lowercases the text (ASCII only), maps `\` to `/`, drops `.` segments,
/// folds `..` against the previous segment, collapses repeated separators and
/// removes a trailing separator. A drive root (`C:\` -> `c:`) and a UNC root
/// (`\\server\share` -> `//server/share`) keep their identity, and `..` above
/// a rooted path is dropped instead of escaping the root. For a relative path
/// a leading `..` is kept.
///
/// Returns `None` for an empty or whitespace-only path.
pub fn root_key(root: &str) -> Option<String> {
    let trimmed = root.trim();
    if trimmed.is_empty() {
        return None;
    }

    let unified = trimmed.replace('\\', "/");
    let unc = unified.starts_with("//");
    let rooted = unc
        || unified.starts_with('/')
        || unified.split('/').next().is_some_and(is_drive);

    let mut segments: Vec<String> = Vec::new();
    for segment in unified.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                let floor = if unc {
                    2
                } else if segments.first().is_some_and(|first| is_drive(first)) {
                    1
                } else {
                    0
                };
                let can_fold = segments.len() > floor
                    && segments.last().is_some_and(|last| last.as_str() != "..");
                if can_fold {
                    segments.pop();
                } else if !rooted {
                    segments.push("..".to_string());
                }
            }
            other => segments.push(other.to_ascii_lowercase()),
        }
    }

    let mut key = String::new();
    if unc {
        key.push_str("//");
    } else if unified.starts_with('/') {
        key.push('/');
    }
    key.push_str(&segments.join("/"));
    Some(key)
}

/// Whether two roots name the same project, ignoring Windows spelling.
///
/// Two empty paths do not match: there is no project to open.
pub fn same_root(a: &str, b: &str) -> bool {
    match (root_key(a), root_key(b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// `true` for a Windows drive segment such as `C:`.
fn is_drive(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Named string settings, the unit of configuration shared by windows.
///
/// Keys are unique and iteration is sorted, so two equal setting sets always
/// serialize in the same order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    values: BTreeMap<String, String>,
}

impl Settings {
    /// An empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// The value stored for `key`.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    /// Store `value` under `key`, returning the previous value.
    ///
    /// An empty key is ignored and returns `None`: the session format cannot
    /// represent it.
    pub fn set(&mut self, key: &str, value: &str) -> Option<String> {
        if key.is_empty() {
            return None;
        }
        self.values.insert(key.to_string(), value.to_string())
    }

    /// Remove `key`, returning its value.
    pub fn remove(&mut self, key: &str) -> Option<String> {
        self.values.remove(key)
    }

    /// Whether `key` has a value.
    pub fn contains(&self, key: &str) -> bool {
        self.values.contains_key(key)
    }

    /// Number of stored settings.
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// Whether no setting is stored.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Iterate `(key, value)` pairs in sorted key order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.values.iter().map(|(key, value)| (key.as_str(), value.as_str()))
    }

    /// A copy of `base` with this set applied on top: keys here win.
    pub fn over(&self, base: &Settings) -> Settings {
        let mut merged = base.clone();
        for (key, value) in &self.values {
            merged.values.insert(key.clone(), value.clone());
        }
        merged
    }
}

/// One open document inside a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    /// Path exactly as the window stores it.
    pub path: String,
    /// Caret position as a character offset.
    pub caret: usize,
    /// Whether the buffer has unsaved changes.
    pub dirty: bool,
}

impl Document {
    /// A clean document with the caret at offset 0.
    pub fn new(path: &str) -> Self {
        Self {
            path: path.to_string(),
            caret: 0,
            dirty: false,
        }
    }
}

/// One project window: a root, its settings overrides and its open documents.
///
/// Windows are created by [`WindowManager`], which owns the ids; the methods
/// here keep the document session consistent (the active document is always
/// open, and closing it selects a neighbour).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectWindow {
    id: WindowId,
    root: String,
    settings: Settings,
    documents: Vec<Document>,
    active: Option<String>,
}

impl ProjectWindow {
    /// Id of this window.
    pub fn id(&self) -> WindowId {
        self.id
    }

    /// Project root as it was entered (trimmed).
    pub fn root(&self) -> &str {
        &self.root
    }

    /// Whether `root` names this window's project, ignoring spelling.
    pub fn matches_root(&self, root: &str) -> bool {
        same_root(&self.root, root)
    }

    /// This window's own setting overrides.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Override one setting for this window only.
    pub fn set_setting(&mut self, key: &str, value: &str) -> Option<String> {
        self.settings.set(key, value)
    }

    /// Drop an override so the window inherits the default again.
    pub fn remove_setting(&mut self, key: &str) -> Option<String> {
        self.settings.remove(key)
    }

    /// Open documents, in the order they were opened.
    pub fn documents(&self) -> &[Document] {
        &self.documents
    }

    /// The open document at `path`, compared exactly.
    pub fn document(&self, path: &str) -> Option<&Document> {
        self.documents.iter().find(|document| document.path == path)
    }

    /// Open `path` and make it active when it is the first document.
    ///
    /// Returns `false` for an empty path or one that is already open.
    pub fn open_document(&mut self, path: &str) -> bool {
        if path.is_empty() || self.document(path).is_some() {
            return false;
        }
        self.documents.push(Document::new(path));
        if self.active.is_none() {
            self.active = Some(path.to_string());
        }
        true
    }

    /// Close `path`, returning the document.
    ///
    /// When the closed document was active, a neighbour becomes active: the
    /// document before it, or the first remaining one when it was at the
    /// start.
    pub fn close_document(&mut self, path: &str) -> Option<Document> {
        let index = self.documents.iter().position(|document| document.path == path)?;
        let document = self.documents.remove(index);
        if self.active.as_deref() == Some(path) {
            self.active = if self.documents.is_empty() {
                None
            } else {
                let neighbour = index.saturating_sub(1).min(self.documents.len() - 1);
                Some(self.documents[neighbour].path.clone())
            };
        }
        Some(document)
    }

    /// Make an already-open document active.
    pub fn set_active(&mut self, path: &str) -> bool {
        if self.document(path).is_none() {
            return false;
        }
        self.active = Some(path.to_string());
        true
    }

    /// Path of the active document.
    pub fn active(&self) -> Option<&str> {
        self.active.as_deref()
    }

    /// The active document.
    pub fn active_document(&self) -> Option<&Document> {
        let path = self.active.as_deref()?;
        self.document(path)
    }

    /// Move the caret of an open document. Carets are character offsets.
    pub fn update_caret(&mut self, path: &str, caret: usize) -> bool {
        match self.documents.iter_mut().find(|document| document.path == path) {
            Some(document) => {
                document.caret = caret;
                true
            }
            None => false,
        }
    }

    /// Mark an open document clean or dirty.
    pub fn set_dirty(&mut self, path: &str, dirty: bool) -> bool {
        match self.documents.iter_mut().find(|document| document.path == path) {
            Some(document) => {
                document.dirty = dirty;
                true
            }
            None => false,
        }
    }

    /// Documents with unsaved changes, in open order.
    pub fn dirty_documents(&self) -> Vec<&Document> {
        self.documents.iter().filter(|document| document.dirty).collect()
    }
}

/// What [`WindowManager::open_project`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenOutcome {
    /// The root was already open; that window is now focused.
    Existing(WindowId),
    /// A window was created for the root and is now focused.
    Created(WindowId),
}

impl OpenOutcome {
    /// The window that now holds the project.
    pub fn id(self) -> WindowId {
        match self {
            Self::Existing(id) | Self::Created(id) => id,
        }
    }
}

/// How to treat unsaved documents when closing a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseDecision {
    /// Close and report the dirty documents so the caller saves them.
    Save,
    /// Close and drop the unsaved changes.
    Discard,
    /// Never close.
    Cancel,
}

/// Outcome of [`WindowManager::close_window`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseResult {
    /// The window is gone. `dirty` lists its unsaved documents: the caller
    /// must still write them for [`CloseDecision::Save`], or they were dropped
    /// for [`CloseDecision::Discard`].
    Closed { dirty: Vec<String> },
    /// Cancel was chosen; nothing changed.
    Cancelled { dirty: Vec<String> },
    /// No window had that id.
    NotFound,
}

/// Errors from multi-window operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowError {
    /// A project root was empty or whitespace only.
    EmptyRoot,
    /// The window id is not open.
    UnknownWindow,
    /// Source and target of a move are the same window.
    SameWindow,
    /// The document is not open in the source window.
    DocumentNotFound,
    /// The target window already has a document at that path.
    DocumentAlreadyOpen,
}

impl fmt::Display for WindowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyRoot => write!(f, "a project window needs a root path"),
            Self::UnknownWindow => write!(f, "no such project window"),
            Self::SameWindow => write!(f, "source and target are the same window"),
            Self::DocumentNotFound => write!(f, "the document is not open in that window"),
            Self::DocumentAlreadyOpen => {
                write!(f, "the document is already open in the target window")
            }
        }
    }
}

impl std::error::Error for WindowError {}

/// One problem found while loading a session file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionError {
    /// 1-based line number the problem was found on.
    pub line: usize,
    /// Human-readable description.
    pub message: String,
}

impl SessionError {
    /// Build an error for `line`.
    pub fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

/// Everything understood from a saved session plus the lines that failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLoad {
    /// The windows, settings and documents that were understood.
    pub manager: WindowManager,
    /// Problems found while reading, in line order.
    pub errors: Vec<SessionError>,
}

impl SessionLoad {
    /// Whether every line was understood.
    pub fn is_clean(&self) -> bool {
        self.errors.is_empty()
    }
}

/// All open project windows, the global defaults and the focused window.
///
/// This is a pure model: it never touches the file system, spawns a process or
/// depends on the GUI. The window shell drives it and renders one
/// [`ProjectWindow`] per top-level frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowManager {
    windows: Vec<ProjectWindow>,
    defaults: Settings,
    active: Option<WindowId>,
    next_id: u64,
}

impl WindowManager {
    /// An empty manager with no defaults.
    pub fn new() -> Self {
        Self {
            windows: Vec::new(),
            defaults: Settings::new(),
            active: None,
            next_id: 1,
        }
    }

    /// An empty manager with global defaults already set.
    pub fn with_defaults(defaults: Settings) -> Self {
        Self {
            defaults,
            ..Self::new()
        }
    }

    /// Global default settings.
    pub fn defaults(&self) -> &Settings {
        &self.defaults
    }

    /// One global default.
    pub fn default(&self, key: &str) -> Option<&str> {
        self.defaults.get(key)
    }

    /// Set a global default, returning its previous value.
    pub fn set_default(&mut self, key: &str, value: &str) -> Option<String> {
        self.defaults.set(key, value)
    }

    /// Remove a global default.
    pub fn remove_default(&mut self, key: &str) -> Option<String> {
        self.defaults.remove(key)
    }

    /// Open windows in creation order.
    pub fn windows(&self) -> &[ProjectWindow] {
        &self.windows
    }

    /// Number of open windows.
    pub fn len(&self) -> usize {
        self.windows.len()
    }

    /// Whether no window is open.
    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    /// The window with `id`.
    pub fn window(&self, id: WindowId) -> Option<&ProjectWindow> {
        self.windows.iter().find(|window| window.id == id)
    }

    /// Mutable access to the window with `id`.
    ///
    /// The window keeps its own invariants (active document, ids), so callers
    /// may edit documents and settings freely.
    pub fn window_mut(&mut self, id: WindowId) -> Option<&mut ProjectWindow> {
        self.windows.iter_mut().find(|window| window.id == id)
    }

    /// Id of the focused window.
    pub fn active_window_id(&self) -> Option<WindowId> {
        self.active
    }

    /// The focused window.
    pub fn active_window(&self) -> Option<&ProjectWindow> {
        let id = self.active?;
        self.window(id)
    }

    /// Focus `id`, returning `false` when it is not open.
    pub fn focus(&mut self, id: WindowId) -> bool {
        if self.window(id).is_none() {
            return false;
        }
        self.active = Some(id);
        true
    }

    /// The window holding `root`, if any.
    ///
    /// With duplicate windows for one root the first created one is returned.
    pub fn window_for_root(&self, root: &str) -> Option<WindowId> {
        self.windows
            .iter()
            .find(|window| window.matches_root(root))
            .map(|window| window.id)
    }

    /// Open `root`, focusing it when it is already open.
    ///
    /// This is the ordinary "Open Project" action. Use
    /// [`Self::open_in_new_window`] for the explicit multi-window variant.
    pub fn open_project(&mut self, root: &str) -> Result<OpenOutcome, WindowError> {
        if root_key(root).is_none() {
            return Err(WindowError::EmptyRoot);
        }
        if let Some(id) = self.window_for_root(root) {
            self.focus(id);
            return Ok(OpenOutcome::Existing(id));
        }
        Ok(OpenOutcome::Created(self.create(root)))
    }

    /// Open `root` in a new window even when it is already open elsewhere.
    pub fn open_in_new_window(&mut self, root: &str) -> Result<WindowId, WindowError> {
        if root_key(root).is_none() {
            return Err(WindowError::EmptyRoot);
        }
        Ok(self.create(root))
    }

    /// Allocate an id and append a window, then focus it.
    fn create(&mut self, root: &str) -> WindowId {
        let id = WindowId(self.next_id);
        self.next_id += 1;
        self.windows.push(ProjectWindow {
            id,
            root: root.trim().to_string(),
            settings: Settings::new(),
            documents: Vec::new(),
            active: None,
        });
        self.active = Some(id);
        id
    }

    /// Override one setting in one window, returning `false` for an unknown id.
    ///
    /// Other windows are untouched.
    pub fn set_setting(&mut self, id: WindowId, key: &str, value: &str) -> bool {
        match self.window_mut(id) {
            Some(window) => {
                window.set_setting(key, value);
                true
            }
            None => false,
        }
    }

    /// Effective settings of `id`: global defaults overridden by the window.
    pub fn resolved_settings(&self, id: WindowId) -> Option<Settings> {
        self.window(id)
            .map(|window| window.settings().over(&self.defaults))
    }

    /// Close `id` following `decision`.
    ///
    /// `Cancel` always keeps the window. Otherwise it is removed and the dirty
    /// documents it held are returned: with `Save` the caller must write them,
    /// with `Discard` their changes are dropped. Focus moves to the window
    /// before the closed one, or to the last remaining one.
    pub fn close_window(&mut self, id: WindowId, decision: CloseDecision) -> CloseResult {
        let Some(index) = self.windows.iter().position(|window| window.id == id) else {
            return CloseResult::NotFound;
        };
        let dirty: Vec<String> = self.windows[index]
            .dirty_documents()
            .into_iter()
            .map(|document| document.path.clone())
            .collect();
        if decision == CloseDecision::Cancel {
            return CloseResult::Cancelled { dirty };
        }

        let was_active = self.active == Some(id);
        self.windows.remove(index);
        if was_active {
            self.active = if self.windows.is_empty() {
                None
            } else {
                let neighbour = index.saturating_sub(1).min(self.windows.len() - 1);
                Some(self.windows[neighbour].id)
            };
        }
        CloseResult::Closed { dirty }
    }

    /// Move one open document from `from` to `to`, keeping caret and dirty
    /// state.
    ///
    /// The source window stays open even when it ends up empty.
    pub fn move_document(
        &mut self,
        from: WindowId,
        to: WindowId,
        path: &str,
    ) -> Result<(), WindowError> {
        if from == to {
            return Err(WindowError::SameWindow);
        }
        let from_index = self
            .windows
            .iter()
            .position(|window| window.id == from)
            .ok_or(WindowError::UnknownWindow)?;
        let to_index = self
            .windows
            .iter()
            .position(|window| window.id == to)
            .ok_or(WindowError::UnknownWindow)?;
        if self.windows[to_index].document(path).is_some() {
            return Err(WindowError::DocumentAlreadyOpen);
        }
        let document = self.windows[from_index]
            .close_document(path)
            .ok_or(WindowError::DocumentNotFound)?;
        let target = &mut self.windows[to_index];
        target.open_document(&document.path);
        target.update_caret(&document.path, document.caret);
        target.set_dirty(&document.path, document.dirty);
        Ok(())
    }

    /// Serialize the whole workspace as a session file.
    ///
    /// The output is deterministic: defaults and per-window settings are
    /// written in sorted key order, windows and documents in their current
    /// order. See the module documentation for the format.
    pub fn save_session(&self) -> String {
        let mut out = String::from("session 1\n");
        for (key, value) in self.defaults.iter() {
            out.push_str("default ");
            out.push_str(key);
            out.push_str(" = ");
            out.push_str(&escape_value(value));
            out.push('\n');
        }
        if let Some(window) = self.active_window() {
            out.push_str("focus ");
            out.push_str(&escape_value(window.root()));
            out.push('\n');
        }
        for window in &self.windows {
            out.push_str("window ");
            out.push_str(&escape_value(window.root()));
            out.push('\n');
            for (key, value) in window.settings.iter() {
                out.push_str("  setting ");
                out.push_str(key);
                out.push_str(" = ");
                out.push_str(&escape_value(value));
                out.push('\n');
            }
            for document in window.documents() {
                out.push_str("  doc ");
                out.push_str(&escape_value(&document.path));
                out.push_str(" caret=");
                out.push_str(&document.caret.to_string());
                if document.dirty {
                    out.push_str(" dirty");
                }
                out.push('\n');
            }
            if let Some(active) = window.active() {
                out.push_str("  active ");
                out.push_str(&escape_value(active));
                out.push('\n');
            }
        }
        out
    }

    /// Parse a session file written by [`Self::save_session`].
    ///
    /// Malformed lines are reported in [`SessionLoad::errors`] and skipped.
    /// After loading, the `focus` window (or the first window when there is
    /// no `focus` directive) is active.
    pub fn load_session(text: &str) -> SessionLoad {
        let mut manager = WindowManager::new();
        let mut errors = Vec::new();
        let mut current: Option<WindowId> = None;
        let mut header_seen = false;
        let mut focus: Option<(usize, String)> = None;

        for (index, raw) in text.lines().enumerate() {
            let line_no = index + 1;
            let raw = if line_no == 1 {
                raw.strip_prefix('\u{feff}').unwrap_or(raw)
            } else {
                raw
            };
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (keyword, rest) = match line.split_once(char::is_whitespace) {
                Some((keyword, rest)) => (keyword, rest.trim()),
                None => (line, ""),
            };

            match keyword {
                "session" => {
                    if header_seen {
                        errors.push(SessionError::new(line_no, "duplicate `session` header"));
                        continue;
                    }
                    header_seen = true;
                    match rest.parse::<u32>() {
                        Ok(1) => {}
                        Ok(other) => errors.push(SessionError::new(
                            line_no,
                            format!("session format {other} is not supported; reading as format 1"),
                        )),
                        Err(_) => errors.push(SessionError::new(
                            line_no,
                            format!("invalid session format `{rest}`"),
                        )),
                    }
                }
                "default" => match parse_assignment(rest) {
                    Some((key, value)) => {
                        manager.set_default(key, &unescape_value(value));
                    }
                    None => errors.push(SessionError::new(
                        line_no,
                        "expected `key = value` after `default`",
                    )),
                },
                "focus" => {
                    let root = unescape_value(rest);
                    if root_key(&root).is_none() {
                        errors.push(SessionError::new(line_no, "`focus` needs a window root"));
                    } else {
                        focus = Some((line_no, root));
                    }
                }
                "window" => {
                    let root = unescape_value(rest);
                    match manager.open_in_new_window(&root) {
                        Ok(id) => current = Some(id),
                        Err(_) => {
                            current = None;
                            errors.push(SessionError::new(line_no, "`window` needs a root path"));
                        }
                    }
                }
                "setting" => {
                    let Some(id) = current else {
                        errors.push(SessionError::new(line_no, "`setting` outside a window"));
                        continue;
                    };
                    match parse_assignment(rest) {
                        Some((key, value)) => {
                            manager.set_setting(id, key, &unescape_value(value));
                        }
                        None => errors.push(SessionError::new(
                            line_no,
                            "expected `key = value` after `setting`",
                        )),
                    }
                }
                "doc" => {
                    let Some(id) = current else {
                        errors.push(SessionError::new(line_no, "`doc` outside a window"));
                        continue;
                    };
                    match parse_doc(rest) {
                        Ok((path, caret, dirty)) => {
                            let path = unescape_value(&path);
                            let Some(window) = manager.window_mut(id) else {
                                continue;
                            };
                            if window.open_document(&path) {
                                window.update_caret(&path, caret);
                                window.set_dirty(&path, dirty);
                            } else {
                                errors.push(SessionError::new(
                                    line_no,
                                    format!("document `{path}` is already open"),
                                ));
                            }
                        }
                        Err(message) => errors.push(SessionError::new(line_no, message)),
                    }
                }
                "active" => {
                    let Some(id) = current else {
                        errors.push(SessionError::new(line_no, "`active` outside a window"));
                        continue;
                    };
                    let path = unescape_value(rest);
                    let selected = manager
                        .window_mut(id)
                        .map(|window| window.set_active(&path))
                        .unwrap_or(false);
                    if !selected {
                        errors.push(SessionError::new(
                            line_no,
                            format!("active document `{path}` is not open"),
                        ));
                    }
                }
                other => errors.push(SessionError::new(
                    line_no,
                    format!("unknown directive `{other}`"),
                )),
            }
        }

        match focus {
            Some((line, root)) => match manager.window_for_root(&root) {
                Some(id) => {
                    manager.focus(id);
                }
                None => errors.push(SessionError::new(
                    line,
                    format!("`focus` names `{root}`, which is not open"),
                )),
            },
            None => {
                if let Some(first) = manager.windows().first() {
                    let id = first.id();
                    manager.focus(id);
                }
            }
        }

        SessionLoad { manager, errors }
    }
}

impl Default for WindowManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Escape `%`, line feeds and carriage returns for one line of the format.
fn escape_value(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '%' => out.push_str("%%"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            other => out.push(other),
        }
    }
    out
}

/// Undo [`escape_value`]. Unknown `%` sequences stay exactly as written.
fn unescape_value(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            out.push(ch);
            continue;
        }
        let first = chars.peek().copied();
        let second = {
            let mut rest = chars.clone();
            rest.next();
            rest.next()
        };
        match (first, second) {
            (Some('0'), Some('A' | 'a')) => {
                chars.next();
                chars.next();
                out.push('\n');
            }
            (Some('0'), Some('D' | 'd')) => {
                chars.next();
                chars.next();
                out.push('\r');
            }
            (Some('%'), _) => {
                chars.next();
                out.push('%');
            }
            _ => out.push('%'),
        }
    }
    out
}

/// Split `key = value` once, trimming both sides. The key must not be empty.
fn parse_assignment(text: &str) -> Option<(&str, &str)> {
    let (key, value) = text.split_once('=')?;
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    Some((key, value.trim()))
}

/// Parse `doc` arguments: `<path> [caret=<n>] [dirty]`.
fn parse_doc(text: &str) -> Result<(String, usize, bool), String> {
    let mut rest = text.trim();
    if rest.is_empty() {
        return Err("`doc` needs a path".to_string());
    }

    let mut dirty = false;
    if let Some(stripped) = rest.strip_suffix("dirty") {
        if stripped.is_empty() || stripped.ends_with(char::is_whitespace) {
            dirty = true;
            rest = stripped.trim_end();
        }
    }

    let (path, caret) = match rest.rfind(" caret=") {
        Some(index) => {
            let raw = rest[index + " caret=".len()..].trim();
            let caret = raw
                .parse::<usize>()
                .map_err(|_| format!("invalid caret `{raw}`"))?;
            (&rest[..index], caret)
        }
        // A bare `caret=` has no path in front of it. Validate the number so
        // `caret=abc` still reports the caret, not the missing path.
        None if rest.starts_with("caret=") => {
            let raw = rest["caret=".len()..].trim();
            raw.parse::<usize>()
                .map_err(|_| format!("invalid caret `{raw}`"))?;
            return Err("`doc` needs a path".to_string());
        }
        None => (rest, 0),
    };

    let path = path.trim();
    if path.is_empty() {
        return Err("`doc` needs a path".to_string());
    }
    Ok((path.to_string(), caret, dirty))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manager() -> WindowManager {
        WindowManager::new()
    }

    #[test]
    fn root_key_rejects_empty_paths() {
        assert_eq!(root_key(""), None);
        assert_eq!(root_key("   \t "), None);
    }

    #[test]
    fn root_key_folds_windows_spelling() {
        assert_eq!(
            root_key("C:\\Users\\Dev\\App").as_deref(),
            Some("c:/users/dev/app")
        );
        assert_eq!(root_key("C:\\Users\\Dev\\App"), root_key("c:/users/dev/app/"));
    }

    #[test]
    fn root_key_resolves_dot_segments() {
        assert_eq!(root_key("C:/a/./b/../c").as_deref(), Some("c:/a/c"));
    }

    #[test]
    fn root_key_keeps_drive_root() {
        assert_eq!(root_key("C:\\").as_deref(), Some("c:"));
        assert_eq!(root_key("C:/..").as_deref(), Some("c:"));
    }

    #[test]
    fn root_key_preserves_unc_prefix() {
        assert_eq!(
            root_key("\\\\Server\\Share\\proj").as_deref(),
            Some("//server/share/proj")
        );
        assert_eq!(
            root_key("\\\\Server\\Share\\..").as_deref(),
            Some("//server/share")
        );
    }

    #[test]
    fn root_key_keeps_relative_leading_parent() {
        assert_eq!(root_key("../x").as_deref(), Some("../x"));
        assert_eq!(root_key("a/../../b").as_deref(), Some("../b"));
    }

    #[test]
    fn root_key_drops_parent_above_root() {
        assert_eq!(root_key("/../x").as_deref(), Some("/x"));
    }

    #[test]
    fn same_root_compares_normalized() {
        assert!(same_root("C:\\demo", "c:/demo/"));
        assert!(!same_root("C:\\demo", "C:\\other"));
        assert!(!same_root("", ""));
    }

    #[test]
    fn settings_store_and_remove() {
        let mut settings = Settings::new();
        assert!(settings.is_empty());
        assert_eq!(settings.set("theme", "dark"), None);
        assert_eq!(settings.set("font", "14"), None);
        assert_eq!(settings.set("theme", "light").as_deref(), Some("dark"));
        assert_eq!(settings.get("theme"), Some("light"));
        assert_eq!(settings.len(), 2);
        let keys: Vec<&str> = settings.iter().map(|(key, _)| key).collect();
        assert_eq!(keys, vec!["font", "theme"]);
        assert_eq!(settings.remove("font").as_deref(), Some("14"));
        assert!(!settings.contains("font"));
    }

    #[test]
    fn settings_ignore_empty_keys() {
        let mut settings = Settings::new();
        assert_eq!(settings.set("", "x"), None);
        assert!(settings.is_empty());
    }

    #[test]
    fn settings_merge_prefers_overrides() {
        let mut base = Settings::new();
        base.set("theme", "dark");
        base.set("font", "14");
        let mut over = Settings::new();
        over.set("theme", "light");
        let merged = over.over(&base);
        assert_eq!(merged.get("theme"), Some("light"));
        assert_eq!(merged.get("font"), Some("14"));
        // Neither input changed.
        assert_eq!(base.get("theme"), Some("dark"));
        assert_eq!(over.len(), 1);
    }

    #[test]
    fn open_project_creates_then_focuses() {
        let mut manager = manager();
        assert_eq!(
            manager.open_project("C:\\demo"),
            Ok(OpenOutcome::Created(WindowId(1)))
        );
        assert_eq!(
            manager.open_project("c:/demo/"),
            Ok(OpenOutcome::Existing(WindowId(1)))
        );
        assert_eq!(manager.len(), 1);
        assert_eq!(manager.active_window_id(), Some(WindowId(1)));
    }

    #[test]
    fn open_in_new_window_keeps_duplicate_roots_independent() {
        let mut manager = manager();
        let a = manager.open_in_new_window("C:\\demo").unwrap();
        let b = manager.open_in_new_window("C:\\demo").unwrap();
        assert_ne!(a, b);
        assert_eq!(manager.len(), 2);
        manager.set_setting(a, "theme", "light");
        assert_eq!(
            manager.resolved_settings(a).unwrap().get("theme"),
            Some("light")
        );
        assert_eq!(manager.resolved_settings(b).unwrap().get("theme"), None);
    }

    #[test]
    fn open_project_rejects_empty_root() {
        let mut manager = manager();
        assert_eq!(manager.open_project("  "), Err(WindowError::EmptyRoot));
        assert_eq!(
            manager.open_in_new_window(""),
            Err(WindowError::EmptyRoot)
        );
    }

    #[test]
    fn defaults_reach_only_windows_without_overrides() {
        let mut manager = manager();
        manager.set_default("theme", "dark");
        let a = manager.open_in_new_window("C:\\a").unwrap();
        let b = manager.open_in_new_window("C:\\b").unwrap();
        manager.set_setting(a, "theme", "light");
        assert_eq!(
            manager.resolved_settings(a).unwrap().get("theme"),
            Some("light")
        );
        assert_eq!(
            manager.resolved_settings(b).unwrap().get("theme"),
            Some("dark")
        );
        manager.set_default("theme", "solarized");
        assert_eq!(
            manager.resolved_settings(a).unwrap().get("theme"),
            Some("light")
        );
        assert_eq!(
            manager.resolved_settings(b).unwrap().get("theme"),
            Some("solarized")
        );
        manager.remove_default("theme");
        assert_eq!(manager.resolved_settings(b).unwrap().get("theme"), None);
    }

    #[test]
    fn focus_tracks_the_active_window() {
        let mut manager = manager();
        let a = manager.open_in_new_window("C:\\a").unwrap();
        let b = manager.open_in_new_window("C:\\b").unwrap();
        assert_eq!(manager.active_window_id(), Some(b));
        assert!(manager.focus(a));
        assert_eq!(manager.active_window_id(), Some(a));
        assert_eq!(manager.active_window().unwrap().root(), "C:\\a");
        assert!(!manager.focus(WindowId(99)));
    }

    #[test]
    fn documents_open_and_track_state() {
        let mut manager = manager();
        let id = manager.open_in_new_window("C:\\demo").unwrap();
        let window = manager.window_mut(id).unwrap();
        assert!(window.open_document("src/Main.kt"));
        assert!(!window.open_document("src/Main.kt"));
        assert!(!window.open_document(""));
        window.open_document("src/Util.kt");
        assert_eq!(window.active(), Some("src/Main.kt"));
        assert!(window.set_active("src/Util.kt"));
        assert!(!window.set_active("src/Missing.kt"));
        assert!(window.update_caret("src/Util.kt", 42));
        assert!(window.set_dirty("src/Util.kt", true));
        assert_eq!(window.active_document().unwrap().caret, 42);
        assert_eq!(window.dirty_documents().len(), 1);
        assert_eq!(window.documents().len(), 2);
    }

    #[test]
    fn closing_the_active_document_picks_a_neighbour() {
        let mut manager = manager();
        let id = manager.open_in_new_window("C:\\demo").unwrap();
        let window = manager.window_mut(id).unwrap();
        window.open_document("a.kt");
        window.open_document("b.kt");
        window.open_document("c.kt");
        window.set_active("b.kt");
        assert_eq!(window.close_document("b.kt").unwrap().path, "b.kt");
        assert_eq!(window.active(), Some("a.kt"));
        window.close_document("a.kt");
        window.close_document("c.kt");
        assert_eq!(window.active(), None);
        assert!(window.close_document("c.kt").is_none());
    }

    #[test]
    fn close_clean_window_moves_focus() {
        let mut manager = manager();
        let a = manager.open_in_new_window("C:\\a").unwrap();
        let b = manager.open_in_new_window("C:\\b").unwrap();
        manager.focus(b);
        assert_eq!(
            manager.close_window(b, CloseDecision::Discard),
            CloseResult::Closed { dirty: vec![] }
        );
        assert_eq!(manager.active_window_id(), Some(a));
        assert_eq!(manager.len(), 1);
    }

    #[test]
    fn close_dirty_window_needs_a_decision() {
        let mut manager = manager();
        let id = manager.open_in_new_window("C:\\demo").unwrap();
        let window = manager.window_mut(id).unwrap();
        window.open_document("Main.kt");
        window.set_dirty("Main.kt", true);

        assert_eq!(
            manager.close_window(id, CloseDecision::Cancel),
            CloseResult::Cancelled {
                dirty: vec!["Main.kt".to_string()]
            }
        );
        assert_eq!(manager.len(), 1);

        assert_eq!(
            manager.close_window(id, CloseDecision::Save),
            CloseResult::Closed {
                dirty: vec!["Main.kt".to_string()]
            }
        );
        assert!(manager.is_empty());
        assert_eq!(manager.active_window_id(), None);
    }

    #[test]
    fn close_unknown_window_is_reported() {
        let mut manager = manager();
        assert_eq!(
            manager.close_window(WindowId(7), CloseDecision::Discard),
            CloseResult::NotFound
        );
    }

    #[test]
    fn move_document_between_windows() {
        let mut manager = manager();
        let a = manager.open_in_new_window("C:\\a").unwrap();
        let b = manager.open_in_new_window("C:\\b").unwrap();
        manager.window_mut(a).unwrap().open_document("Test.kt");
        manager.window_mut(a).unwrap().set_dirty("Test.kt", true);
        assert_eq!(manager.move_document(a, b, "Test.kt"), Ok(()));
        assert!(manager.window(a).unwrap().documents().is_empty());
        assert!(manager.window(b).unwrap().document("Test.kt").unwrap().dirty);
    }

    #[test]
    fn move_document_errors() {
        let mut manager = manager();
        let a = manager.open_in_new_window("C:\\a").unwrap();
        let b = manager.open_in_new_window("C:\\b").unwrap();
        manager.window_mut(a).unwrap().open_document("Test.kt");
        manager.window_mut(b).unwrap().open_document("Other.kt");
        assert_eq!(
            manager.move_document(a, a, "Test.kt"),
            Err(WindowError::SameWindow)
        );
        assert_eq!(
            manager.move_document(a, b, "Missing.kt"),
            Err(WindowError::DocumentNotFound)
        );
        assert_eq!(manager.move_document(a, b, "Test.kt"), Ok(()));
        manager.window_mut(a).unwrap().open_document("Dup.kt");
        manager.window_mut(b).unwrap().open_document("Dup.kt");
        assert_eq!(
            manager.move_document(b, a, "Dup.kt"),
            Err(WindowError::DocumentAlreadyOpen)
        );
        assert_eq!(
            manager.move_document(a, WindowId(99), "Test.kt"),
            Err(WindowError::UnknownWindow)
        );
    }

    #[test]
    fn session_round_trips() {
        let mut manager = manager();
        manager.set_default("theme", "dark");
        let a = manager.open_in_new_window("C:\\projects\\demo").unwrap();
        manager.set_setting(a, "font_size", "18");
        {
            let window = manager.window_mut(a).unwrap();
            window.open_document("src/Main.kt");
            window.update_caret("src/Main.kt", 120);
            window.set_dirty("src/Main.kt", true);
            window.open_document("src/Util.kt");
            window.set_active("src/Main.kt");
        }
        let b = manager.open_in_new_window("C:/projects/other").unwrap();
        manager.window_mut(b).unwrap().open_document("Other.kt");
        manager.focus(b);

        let saved = manager.save_session();
        let loaded = WindowManager::load_session(&saved);
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        assert_eq!(loaded.manager, manager);
    }

    #[test]
    fn session_parses_a_realistic_file() {
        let text = "\u{feff}# Rust Studio window session\r\n\
                    session 1\r\n\
                    default theme = dark\r\n\
                    focus C:/projects/demo\r\n\
                    window C:/projects/demo\r\n\
                    \x20 setting theme = light\r\n\
                    \x20 doc src/Main.kt caret=120 dirty\r\n\
                    \x20 doc src/Util.kt\r\n\
                    \x20 active src/Main.kt\r\n\
                    window C:/projects/other\r\n\
                    \x20 setting font_size = 18\r\n";
        let load = WindowManager::load_session(text);
        assert!(load.errors.is_empty(), "{:?}", load.errors);
        let manager = load.manager;
        assert_eq!(manager.len(), 2);
        assert_eq!(manager.default("theme"), Some("dark"));
        let demo = manager.window(WindowId(1)).unwrap();
        assert_eq!(demo.root(), "C:/projects/demo");
        assert_eq!(demo.settings().get("theme"), Some("light"));
        let main = demo.document("src/Main.kt").unwrap();
        assert_eq!(main.caret, 120);
        assert!(main.dirty);
        assert_eq!(demo.active(), Some("src/Main.kt"));
        assert_eq!(manager.active_window_id(), Some(WindowId(1)));
    }

    #[test]
    fn session_reports_malformed_lines_and_keeps_going() {
        let text = "session 2
setting theme = light
window
window C:/ok
  doc broken caret=abc
  doc ok.kt caret=999999999999999999999999
  doc dup.kt
  doc dup.kt
  active missing.kt
  active dup.kt
mystery x
";
        let load = WindowManager::load_session(text);
        assert_eq!(load.manager.len(), 1);
        assert_eq!(load.errors.len(), 8, "{:?}", load.errors);
        assert_eq!(load.errors[0].line, 1);
        assert!(load.errors.iter().all(|error| !error.message.is_empty()));
        assert_eq!(load.manager.window(WindowId(1)).unwrap().active(), Some("dup.kt"));
    }

    #[test]
    fn session_accepts_documents_with_spaces_and_defaults() {
        let load = WindowManager::load_session(
            "window C:/p\n  doc my notes/todo.txt\n  doc report final.md caret=7 dirty\n",
        );
        assert!(load.errors.is_empty(), "{:?}", load.errors);
        let window = load.manager.window(WindowId(1)).unwrap();
        assert_eq!(window.document("my notes/todo.txt").unwrap().caret, 0);
        let report = window.document("report final.md").unwrap();
        assert_eq!(report.caret, 7);
        assert!(report.dirty);
    }

    #[test]
    fn session_rejects_a_doc_with_no_path() {
        let load = WindowManager::load_session("window C:/p\n  doc dirty\n  doc caret=3\n");
        assert_eq!(load.errors.len(), 2, "{:?}", load.errors);
        assert!(load
            .manager
            .window(WindowId(1))
            .unwrap()
            .documents()
            .is_empty());
    }

    #[test]
    fn a_path_ending_in_dirty_is_not_the_flag() {
        let load = WindowManager::load_session("window C:/p\n  doc notes.dirty\n");
        assert!(load.errors.is_empty());
        let window = load.manager.window(WindowId(1)).unwrap();
        assert!(!window.document("notes.dirty").unwrap().dirty);
    }

    #[test]
    fn session_focus_must_name_an_open_window() {
        let load = WindowManager::load_session("focus C:/missing\nwindow C:/present\n");
        assert_eq!(load.errors.len(), 1);
        assert_eq!(load.manager.active_window_id(), Some(WindowId(1)));
    }

    #[test]
    fn session_without_focus_activates_the_first_window() {
        let load = WindowManager::load_session("window C:/a\nwindow C:/b\n");
        assert!(load.errors.is_empty());
        assert_eq!(load.manager.active_window_id(), Some(WindowId(1)));
    }

    #[test]
    fn session_round_trips_escaped_values() {
        let mut manager = manager();
        let id = manager.open_in_new_window("C:\\100%\\demo").unwrap();
        manager.set_setting(id, "commit_template", "line one\nline two\r\n100% done");
        let saved = manager.save_session();
        assert!(saved.contains("%%"));
        assert!(saved.contains("%0A"));
        let loaded = WindowManager::load_session(&saved);
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        assert_eq!(loaded.manager, manager);
    }

    #[test]
    fn unknown_percent_sequences_stay_literal() {
        let load = WindowManager::load_session("window C:/p\n  setting path = C:\\100%\\x\n");
        let window = load.manager.window(WindowId(1)).unwrap();
        assert_eq!(window.settings().get("path"), Some("C:\\100%\\x"));
    }

    #[test]
    fn session_handles_empty_input() {
        let load = WindowManager::load_session("");
        assert!(load.manager.is_empty());
        assert!(load.errors.is_empty());
        assert_eq!(load.manager.active_window_id(), None);
        assert!(load.is_clean());
    }

    #[test]
    fn session_keeps_duplicate_roots_as_separate_windows() {
        let load = WindowManager::load_session("window C:/same\nwindow c:\\same\\\n");
        assert!(load.errors.is_empty());
        assert_eq!(load.manager.len(), 2);
        assert_eq!(load.manager.window_for_root("C:/SAME"), Some(WindowId(1)));
    }

    #[test]
    fn saved_session_is_sorted_and_stable() {
        let mut manager = manager();
        manager.set_default("z", "1");
        manager.set_default("a", "2");
        let id = manager.open_in_new_window("C:/p").unwrap();
        manager.set_setting(id, "z", "9");
        manager.set_setting(id, "a", "8");
        let saved = manager.save_session();
        assert!(saved.find("default a").unwrap() < saved.find("default z").unwrap());
        assert!(saved.find("setting a").unwrap() < saved.find("setting z").unwrap());
        assert_eq!(saved, WindowManager::load_session(&saved).manager.save_session());
    }

    #[test]
    fn window_ids_are_never_reused() {
        let mut manager = manager();
        let a = manager.open_in_new_window("C:/a").unwrap();
        manager.close_window(a, CloseDecision::Discard);
        let b = manager.open_in_new_window("C:/b").unwrap();
        assert_eq!(a.value(), 1);
        assert_eq!(b.value(), 2);
    }

    #[test]
    fn every_prefix_of_a_session_parses_without_panicking() {
        let text = "session 1\ndefault theme = dark\nfocus C:/p\nwindow C:/p\n  setting x = y\n  doc a.kt caret=3 dirty\n  active a.kt\n";
        for end in 0..=text.len() {
            if text.is_char_boundary(end) {
                let _ = WindowManager::load_session(&text[..end]);
            }
        }
    }

    #[test]
    fn display_and_error_messages_are_readable() {
        assert_eq!(WindowId(3).to_string(), "window 3");
        assert!(WindowError::EmptyRoot.to_string().contains("root"));
        assert_eq!(SessionError::new(4, "bad").to_string(), "line 4: bad");
    }
}
