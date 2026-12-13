//! State and behaviour behind the Rust Studio window.
//!
//! Free of egui types so the edit-save-run loop can be exercised headlessly. The
//! GUI renders this state; every action the window offers lives here.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::thread;

use crate::history::{Caret, EditHistory, EditKind};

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

/// Build the Android view from the synced variant: manifests, packages and
/// resource types. Files are the real files; groups are display-only.
fn build_android_nodes(variant: &crate::sync::Variant) -> Vec<AndroidNode> {
    let base = format!("android/{}", variant.module_path);
    let mut out = vec![AndroidNode {
        key: base.clone(),
        label: variant.module_name.clone(),
        depth: 0,
        is_dir: true,
        file: None,
    }];

    let manifests_key = format!("{base}/manifests");
    out.push(AndroidNode {
        key: manifests_key.clone(),
        label: "manifests".into(),
        depth: 1,
        is_dir: true,
        file: None,
    });
    for manifest in &variant.manifests {
        if manifest.is_file() {
            let label = manifest
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            out.push(AndroidNode {
                key: format!("{manifests_key}/{label}"),
                label,
                depth: 2,
                is_dir: false,
                file: Some(manifest.clone()),
            });
        }
    }

    let java_key = format!("{base}/java");
    out.push(AndroidNode {
        key: java_key.clone(),
        label: "java".into(),
        depth: 1,
        is_dir: true,
        file: None,
    });
    let mut packages: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for root in &variant.java_dirs {
        walk_android_files(root, &mut |file| {
            let ext = file
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default();
            if ext != "java" && ext != "kt" {
                return;
            }
            let relative = file.strip_prefix(root).unwrap_or(file);
            let package = relative
                .parent()
                .map(|p| {
                    p.components()
                        .map(|c| c.as_os_str().to_string_lossy().to_string())
                        .collect::<Vec<_>>()
                        .join(".")
                })
                .unwrap_or_default();
            packages.entry(package).or_default().push(file.to_path_buf());
        });
    }
    for (package, files) in packages {
        let package_key = format!("{java_key}/{package}");
        out.push(AndroidNode {
            key: package_key.clone(),
            label: if package.is_empty() {
                "(default)".into()
            } else {
                package.clone()
            },
            depth: 2,
            is_dir: true,
            file: None,
        });
        for file in files {
            let label = file
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            out.push(AndroidNode {
                key: format!("{package_key}/{label}"),
                label,
                depth: 3,
                is_dir: false,
                file: Some(file),
            });
        }
    }

    let res_key = format!("{base}/res");
    out.push(AndroidNode {
        key: res_key.clone(),
        label: "res".into(),
        depth: 1,
        is_dir: true,
        file: None,
    });
    // Highest-priority root first: a file with the same name in a flavor wins
    // over main, matching what the build packages.
    let mut types: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for root in &variant.resource_dirs {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for dir in dirs {
            let Some(kind) = dir.file_name().map(|n| n.to_string_lossy().to_string()) else {
                continue;
            };
            walk_android_files(&dir, &mut |file| {
                let Some(name) = file.file_name().map(|n| n.to_string_lossy().to_string()) else {
                    return;
                };
                if seen.insert((kind.clone(), name)) {
                    types.entry(kind.clone()).or_default().push(file.to_path_buf());
                }
            });
        }
    }
    for (kind, files) in types {
        let kind_key = format!("{res_key}/{kind}");
        out.push(AndroidNode {
            key: kind_key.clone(),
            label: kind.clone(),
            depth: 2,
            is_dir: true,
            file: None,
        });
        for file in files {
            let label = file
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            out.push(AndroidNode {
                key: format!("{kind_key}/{label}"),
                label,
                depth: 3,
                is_dir: false,
                file: Some(file),
            });
        }
    }

    out
}

fn other_summary_ambiguous(name: &str, items: &[crate::resources::Declaration]) -> String {
    format!(
        "@string/{name} has {} candidate declarations; pick one in the dialog.",
        items.len()
    )
}

fn resource_fingerprint(dirs: &[PathBuf]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for dir in dirs {
        walk_android_files(dir, &mut |file| {
            file.hash(&mut hasher);
            if let Ok(meta) = file.metadata() {
                meta.len().hash(&mut hasher);
                if let Ok(modified) = meta.modified() {
                    modified.hash(&mut hasher);
                }
            }
        });
    }
    hasher.finish()
}

fn walk_android_files(dir: &Path, visit: &mut dyn FnMut(&Path)) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            let skip = path
                .file_name()
                .map(|n| {
                    let name = n.to_string_lossy();
                    SKIP_DIRS.contains(&name.as_ref()) || name.starts_with('.')
                })
                .unwrap_or(false);
            if !skip {
                walk_android_files(&path, visit);
            }
        } else {
            visit(&path);
        }
    }
}

// ------------------------------------------------------------------ document

/// A save that could not be applied because the file changed underneath it.
/// Nothing was written; the caller has to choose how to resolve it.
#[derive(Debug)]
pub enum SaveError {
    Conflict,
    Io(std::io::Error),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SaveError::Conflict => write!(f, "the file changed on disk since it was opened"),
            SaveError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SaveError {}

#[derive(Clone, Debug)]
pub struct Document {
    pub path: PathBuf,
    pub text: String,
    /// Encoding the file was read with; saves use the same one.
    pub encoding: crate::encoding::Encoding,
    /// Exact bytes of the version last read or written successfully. Undo/redo
    /// cleanliness and conflict detection both compare against this one truth.
    saved_text: String,
    /// Text as of the last recorded edit. The next change is diffed against
    /// this so history stores only the changed region, never the whole file.
    mirror: String,
    /// This buffer's own undo/redo stack. Switching tabs never mixes them.
    pub history: EditHistory,
    /// Caret and anchor as character offsets into `text`, remembered per tab.
    pub caret: usize,
    pub anchor: usize,
    /// Folded regions as `(start_line, end_line)`, 1-based and inclusive.
    /// Display state only: `text` is never rewritten while a fold is active.
    pub folded: Vec<(usize, usize)>,
}

impl Document {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let bytes = fs::read(path)?;
        let decoded = crate::encoding::decode(&bytes);
        let text = decoded.text;
        Ok(Self {
            path: path.to_path_buf(),
            encoding: decoded.encoding,
            saved_text: text.clone(),
            mirror: text.clone(),
            text,
            history: EditHistory::new(),
            caret: 0,
            anchor: 0,
            folded: Vec::new(),
        })
    }

    pub fn dirty(&self) -> bool {
        // Compared against the saved bytes, so saving and undo always agree:
        // undoing back to the saved version is clean, redoing away from it is
        // dirty, and undoing past it is dirty too.
        self.text != self.saved_text
    }

    /// Save, but only if the disk still holds the version this buffer was last
    /// read from or written to. An external edit therefore never gets silently
    /// replaced; the caller must resolve the conflict explicitly.
    pub fn save(&mut self) -> Result<(), SaveError> {
        self.ensure_unchanged_on_disk()?;
        let bytes = crate::encoding::encode(&self.text, self.encoding);
        write_atomically(&self.path, &bytes).map_err(SaveError::Io)?;
        self.mark_saved();
        Ok(())
    }

    /// Write this buffer even though the disk changed (the user chose
    /// "Overwrite disk" after a conflict).
    pub fn overwrite_disk(&mut self) -> std::io::Result<()> {
        let bytes = crate::encoding::encode(&self.text, self.encoding);
        write_atomically(&self.path, &bytes)?;
        self.mark_saved();
        Ok(())
    }

    /// Replace the buffer with the current disk version (the user chose
    /// "Reload from disk"). Recorded as one undo step, so the editor content
    /// that was discarded can still be recovered.
    pub fn reload_from_disk(&mut self) -> std::io::Result<()> {
        let bytes = fs::read(&self.path)?;
        let decoded = crate::encoding::decode(&bytes);
        let disk = decoded.text;
        self.encoding = decoded.encoding;
        if disk != self.text {
            let before = self.caret_state();
            let old = self.text.clone();
            self.text = disk.clone();
            let max = self.text.chars().count();
            self.caret = self.caret.min(max);
            self.anchor = self.anchor.min(max);
            self.history.record(
                &old,
                &self.text,
                EditKind::Command,
                before,
                self.caret_state(),
            );
            self.refresh_mirror();
        }
        self.saved_text = disk;
        self.history.break_run();
        Ok(())
    }

    fn ensure_unchanged_on_disk(&self) -> Result<(), SaveError> {
        match fs::read(&self.path) {
            Ok(disk) if disk == crate::encoding::encode(&self.saved_text, self.encoding) => Ok(()),
            // A missing file counts as a change too: recreating it blindly
            // could overwrite something a Git operation is about to restore.
            Ok(_) => Err(SaveError::Conflict),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(SaveError::Conflict),
            Err(e) => Err(SaveError::Io(e)),
        }
    }

    fn mark_saved(&mut self) {
        self.saved_text.clear();
        self.saved_text.push_str(&self.text);
        // Saving ends the typing run: a later keystroke is a new undo step, so
        // undoing it returns to exactly the saved bytes.
        self.history.break_run();
    }

    pub fn revert(&mut self) {
        self.text = self.saved_text.clone();
        self.history.clear();
        self.refresh_mirror();
        self.caret = self.caret.min(self.text.chars().count());
        self.anchor = self.caret;
    }

    pub fn caret_state(&self) -> Caret {
        Caret {
            primary: self.caret,
            secondary: self.anchor,
        }
    }

    pub fn set_caret(&mut self, primary: usize, secondary: usize) {
        let max = self.text.chars().count();
        self.caret = primary.min(max);
        self.anchor = secondary.min(max);
    }

    /// Record a text change made through the editor widget against the text as
    /// it was before the change. Called once per changed frame.
    pub fn record_typed_change(&mut self, before: Caret, after: Caret) {
        if self.text == self.mirror {
            return;
        }
        self.history
            .record(&self.mirror, &self.text, EditKind::Typing, before, after);
        self.refresh_mirror();
    }

    /// Record an application command (duplicate line, toggle comment, ...) as a
    /// single undo step.
    pub fn record_command(&mut self, old: &str, before: Caret, after: Caret) {
        self.history
            .record(old, &self.text, EditKind::Command, before, after);
        self.refresh_mirror();
    }

    pub fn undo(&mut self) -> Option<Caret> {
        let caret = self.history.undo(&mut self.text)?;
        self.refresh_mirror();
        Some(caret)
    }

    pub fn redo(&mut self) -> Option<Caret> {
        let caret = self.history.redo(&mut self.text)?;
        self.refresh_mirror();
        Some(caret)
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    fn refresh_mirror(&mut self) {
        self.mirror.clear();
        self.mirror.push_str(&self.text);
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

// ------------------------------------------------------------------- folding

/// Normalise fold ranges so they never overlap: sorted by start line,
/// outermost range first, with ranges contained in or overlapping an earlier
/// kept range dropped. Degenerate (`start >= end`) ranges are removed too.
pub fn normalise_folds(folds: &mut Vec<(usize, usize)>) {
    folds.retain(|&(start, end)| start < end);
    folds.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    folds.dedup();
    let mut kept_end = 0usize;
    folds.retain(|&(start, end)| {
        if start <= kept_end {
            return false;
        }
        kept_end = end;
        true
    });
}

/// What the editor shows when some regions are folded: the display text, the
/// mapping back to original line numbers, and the folds that were applied.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FoldedDisplay {
    /// Text to render: each folded range's hidden lines are replaced by one
    /// placeholder line reading `… N lines folded …`.
    pub text: String,
    /// `line_map[i]` is the 1-based original line shown at 0-based display
    /// line `i`. A placeholder maps to the fold's opening line.
    pub line_map: Vec<usize>,
    /// The folds that were actually applied, normalised and non-overlapping.
    pub folds: Vec<(usize, usize)>,
    /// Placeholder rows: `(0-based display line, fold start, fold end)`.
    pub placeholders: Vec<(usize, usize, usize)>,
}

impl FoldedDisplay {
    pub fn is_folded(&self) -> bool {
        !self.folds.is_empty()
    }

    /// Original 1-based line for a 0-based display line.
    pub fn original_line(&self, display_line: usize) -> Option<usize> {
        self.line_map.get(display_line).copied()
    }

    /// Fold `(start, end)` whose placeholder sits on `display_line`, if any.
    pub fn placeholder_at(&self, display_line: usize) -> Option<(usize, usize)> {
        self.placeholders
            .iter()
            .find(|&&(index, _, _)| index == display_line)
            .map(|&(_, start, end)| (start, end))
    }
}

/// Build the folded display text and the display-line to original-line map.
///
/// `folded` is the per-document fold state and `regions` the fold regions
/// currently detected in `text`. A fold is applied only while it still matches
/// a detected region exactly, so an edit that changes the structure silently
/// discards stale folds instead of hiding unrelated lines. Overlapping folds
/// are normalised first (see [`normalise_folds`]).
///
/// Lines are split on `\n` only, so CRLF text round-trips unchanged when
/// nothing is folded, and the trailing empty line after a final newline is
/// kept - matching the editor's line numbering.
pub fn folded_display(
    text: &str,
    folded: &[(usize, usize)],
    regions: &[crate::foldregions::FoldRegion],
) -> FoldedDisplay {
    let mut folds: Vec<(usize, usize)> = folded
        .iter()
        .copied()
        .filter(|&(start, end)| {
            regions
                .iter()
                .any(|region| region.start_line == start && region.end_line == end)
        })
        .collect();
    normalise_folds(&mut folds);

    let lines: Vec<&str> = text.split('\n').collect();
    let line_count = lines.len().max(1);
    // A fold that reaches past the text (stale state) would hide nothing and
    // must not count as active.
    folds.retain(|&(start, end)| start >= 1 && start < end && end <= line_count);

    let mut out: Vec<String> = Vec::new();
    let mut line_map: Vec<usize> = Vec::new();
    let mut placeholders: Vec<(usize, usize, usize)> = Vec::new();
    let mut next_fold = 0usize;
    let mut hidden_until = 0usize;
    for (index, raw) in lines.iter().enumerate() {
        let line = index + 1;
        if line <= hidden_until {
            continue;
        }
        out.push((*raw).to_string());
        line_map.push(line);
        if next_fold < folds.len() && folds[next_fold].0 == line {
            let (start, end) = folds[next_fold];
            next_fold += 1;
            out.push(format!("… {} lines folded …", end - start));
            line_map.push(start);
            placeholders.push((out.len() - 1, start, end));
            hidden_until = end;
        }
    }

    FoldedDisplay {
        text: out.join("\n"),
        line_map,
        folds,
        placeholders,
    }
}

// -------------------------------------------------------------- run configs

/// A selectable Run configuration, produced by a project sync. There are no
/// built-in configurations: an unsynced project has none rather than a fixture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunConfig {
    /// What the toolbar shows, e.g. `mobile · demoDebug`.
    pub label: String,
    /// The exact assemble task, e.g. `:mobile:assembleDemoDebug`.
    pub task: String,
    pub module: String,
    pub variant: String,
    /// The module's real directory, which need not match the module name.
    pub module_dir: PathBuf,
    pub application_id: String,
}

impl RunConfig {
    pub fn from_variant(variant: &crate::sync::Variant) -> Self {
        Self {
            label: variant.label(),
            task: variant.task(),
            module: variant.module_path.clone(),
            variant: variant.name.clone(),
            module_dir: variant.module_dir.clone(),
            application_id: variant.application_id.clone(),
        }
    }
}


#[derive(Clone, Debug, Default)]
pub enum SyncState {
    #[default]
    Never,
    Running {
        started: std::time::Instant,
    },
    Ready {
        model: crate::sync::ProjectModel,
        at: std::time::SystemTime,
        elapsed: std::time::Duration,
    },
    Failed {
        message: String,
    },
}

impl SyncState {
    pub fn is_running(&self) -> bool {
        matches!(self, SyncState::Running { .. })
    }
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

/// Whether a logcat search query matches a line.
///
/// The query is whitespace-separated tokens and every token must match:
/// - `key:value` looks for `key=value` or `key: value` in the record's
///   `message`, case-insensitively (so `uid:1073` finds `uid=1073`);
/// - anything else is a plain case-insensitive substring of the whole line,
///   which keeps tag names and arbitrary text searchable.
///
/// A token whose value starts with `/` stays plain text, so URLs such as
/// `http://example` keep working.
pub fn logcat_text_matches(query: &str, line: &str, message: &str) -> bool {
    let line_lower = line.to_lowercase();
    let message_lower = message.to_lowercase();
    query.split_whitespace().all(|token| match token.split_once(':') {
        Some((key, value)) if !key.is_empty() && !value.is_empty() && !value.starts_with('/') => {
            let key = key.to_lowercase();
            let value = value.to_lowercase();
            message_lower.contains(&format!("{key}={value}"))
                || message_lower.contains(&format!("{key}: {value}"))
        }
        _ => line_lower.contains(&token.to_lowercase()),
    })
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
    pub fn start(
        cli: &Path,
        project: &Path,
        task: &str,
        module_dir: Option<&Path>,
        device: Option<&str>,
    ) -> std::io::Result<Self> {
        let mut command = Command::new(cli);
        command
            .arg("run")
            .arg("--project")
            .arg(project)
            .arg("--task")
            .arg(task);
        if let Some(dir) = module_dir {
            command.arg("--module-dir").arg(dir);
        }
        // Forward the explicitly selected device. The CLI refuses ambiguity,
        // and a stale selection must never silently deploy elsewhere.
        if let Some(serial) = device {
            command.arg("--device").arg(serial);
        }
        command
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
                for line in crate::lines::lossy_lines(BufReader::new(stdout)) {
                    match line {
                        Ok(line) => {
                            if tx_out.send(line).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            let _ = tx_out
                                .send(format!("[rstudio] {}", crate::lines::stream_error(&e)));
                            break;
                        }
                    }
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            let tx_err = tx;
            thread::spawn(move || {
                for line in crate::lines::lossy_lines(BufReader::new(stderr)) {
                    match line {
                        Ok(line) => {
                            if tx_err.send(line).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            let _ = tx_err
                                .send(format!("[rstudio] {}", crate::lines::stream_error(&e)));
                            break;
                        }
                    }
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
    /// Interpret the query as a regular expression (regexlite subset).
    pub regex: bool,
    pub matches: Vec<usize>,
    pub active: usize,
    /// Request keyboard focus on the next frame (set when the bar opens).
    pub focus: bool,
    /// Replace row, shown by Ctrl+R.
    pub replace: String,
    pub replace_open: bool,
    pub replace_focus: bool,
    /// Previous queries, recalled with Up/Down.
    pub history: crate::searchhistory::SearchHistory,
    /// How many steps back the field is showing; 0 is the live query.
    pub history_index: usize,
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

/// Character offset range of a 1-based line, excluding its newline.
///
/// Editor underline ranges are character offsets, so line-based findings are
/// converted through this. Returns `None` past the last line. Prefer
/// [`line_char_ranges`] when several lines of the same text are needed.
pub fn line_char_range(text: &str, line: usize) -> Option<(usize, usize)> {
    line.checked_sub(1)
        .and_then(|index| line_char_ranges(text).get(index).copied())
}

/// Character offset range of every line, indexed by 0-based line number.
///
/// One pass over the text, for callers mapping many line-based findings into
/// editor ranges in the same frame.
pub fn line_char_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut length = 0;
    for (index, c) in text.chars().enumerate() {
        length = index + 1;
        if c == '\n' {
            ranges.push((start, index));
            start = index + 1;
        }
    }
    ranges.push((start, length));
    ranges
}

/// First source location in a test failure message, from its stack frames.
///
/// Frames carry only a file name and a line, e.g. `at FooTest.kt:12`; the
/// caller resolves the name against open tabs or the project tree.
pub fn test_message_location(message: &str) -> Option<(String, usize)> {
    crate::stacktrace::parse(message)
        .into_iter()
        .flat_map(|trace| trace.frames)
        .find_map(|frame| match (frame.file, frame.line) {
            (Some(file), Some(line)) => Some((file, line as usize)),
            _ => None,
        })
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
    Todo,
    Terminal,
    DeviceFiles,
    Git,
    GitLog,
    RunningDevices,
    Preview,
    Logcat,
    Debug,
    Tests,
}

/// Which panel the Profiler window shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProfilerTab {
    #[default]
    Cpu,
    Memory,
    Frames,
    Network,
}

/// One refresh of the Profiler window, collected off the UI thread.
#[derive(Clone, Debug, Default)]
pub struct ProfilerSample {
    pub cpu: Vec<crate::profilerdata::ProcessCpu>,
    pub memory: Option<crate::profilerdata::MemorySample>,
    pub frames: Vec<crate::profilerdata::Frame>,
    /// Per-interface counters from `/proc/net/dev`.
    pub interfaces: Vec<crate::netstats::InterfaceStats>,
    /// Per-uid totals from `dumpsys netstats detail`.
    pub network: Vec<crate::netstats::UidTraffic>,
}

/// What the Find Action palette needs from the window after running an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindActionOutcome {
    /// The action ran; nothing else to do.
    Done,
    /// Open Project needs a folder from the native picker first.
    PickProject,
    /// No action with that id.
    Unknown,
}

/// Uid traffic sorted by total bytes, busiest first, capped at `limit`.
///
/// Ties keep uid order so repeated refreshes do not shuffle equal rows.
pub fn top_uid_traffic(
    traffic: &[crate::netstats::UidTraffic],
    limit: usize,
) -> Vec<crate::netstats::UidTraffic> {
    let mut sorted: Vec<crate::netstats::UidTraffic> = traffic.to_vec();
    sorted.sort_by(|left, right| {
        right
            .rx_bytes
            .saturating_add(right.tx_bytes)
            .cmp(&left.rx_bytes.saturating_add(left.tx_bytes))
            .then_with(|| left.uid.cmp(&right.uid))
    });
    sorted.truncate(limit);
    sorted
}

/// A text transformation from the editor's line commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineOperation {
    Sort,
    RemoveDuplicates,
    TrimWhitespace,
    ToggleLineEndings,
}

/// How the layout editor shows an XML layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayoutMode {
    #[default]
    Code,
    Split,
    Design,
}

/// A line the developer marked with F11.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub path: PathBuf,
    /// 1-based line.
    pub line: usize,
    pub label: String,
}

/// A TODO/FIXME-style comment found in the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodoItem {
    pub path: PathBuf,
    /// 1-based line.
    pub line: usize,
    pub marker: String,
    pub text: String,
}

/// One structural-search result: where it matched and the matched line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StructSearchHit {
    pub path: PathBuf,
    /// 1-based line of the match start.
    pub line: usize,
    /// The matched line, trimmed and shortened for the result list.
    pub preview: String,
}

/// One stored revision of a file, from Local History.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    /// Snapshot file on disk.
    pub path: PathBuf,
    /// Milliseconds since the Unix epoch.
    pub stamp: u64,
    pub bytes: usize,
}

/// A computed diff opened in the viewer.
#[derive(Clone, Debug)]
pub struct DiffView {
    pub title: String,
    pub lines: Vec<crate::diff::DiffLine>,
}

/// An APK being served to testers on the local network.
#[derive(Clone, Debug)]
pub struct ShareInfo {
    pub url: String,
    pub apk: PathBuf,
    pub sha256: String,
    pub bytes: u64,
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
    CloseProject,
    CloseTab(PathBuf),
}

/// Write through a temp file in the same directory, then swap it into place.
/// A failed write never truncates the original: the old bytes stay until the
/// replacement succeeds.
fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temp = temp_sibling(path);
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        replace_file(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn temp_sibling(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "document".to_string());
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    for attempt in 0..100u32 {
        let candidate = parent.join(format!(
            ".{name}.rstudio-{}-{attempt}.tmp",
            std::process::id()
        ));
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!(".{name}.rstudio-{}.tmp", std::process::id()))
}

#[cfg(windows)]
fn replace_file(temp: &Path, target: &Path) -> std::io::Result<()> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn ReplaceFileW(
            replaced: *const u16,
            replacement: *const u16,
            backup: *const u16,
            flags: u32,
            exclude: *mut c_void,
            reserved: *mut c_void,
        ) -> i32;
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }

    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<u16>>()
    };
    let replacement = wide(temp);
    let replaced = wide(target);

    // ReplaceFile preserves the destination's attributes; it fails (leaving the
    // destination untouched) when the file is locked or read-only.
    let ok = unsafe {
        ReplaceFileW(
            replaced.as_ptr(),
            replacement.as_ptr(),
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok != 0 {
        return Ok(());
    }

    // Fall back for destinations that do not exist yet.
    let ok = unsafe {
        MoveFileExW(
            replacement.as_ptr(),
            replaced.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        return Ok(());
    }
    Err(std::io::Error::last_os_error())
}

#[cfg(not(windows))]
fn replace_file(temp: &Path, target: &Path) -> std::io::Result<()> {
    fs::rename(temp, target)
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

/// Editor preferences stored under `editor` in the workspace settings.
fn load_editor_settings() -> crate::editorsettings::EditorSettings {
    let value = settings_json();
    let editor = value.get("editor");
    let mut settings = crate::editorsettings::EditorSettings::default();
    if let Some(font) = editor.and_then(|e| e.get("font_size")).and_then(|v| v.as_f64()) {
        settings.font_size = font as f32;
    }
    if let Some(tab) = editor.and_then(|e| e.get("tab_size")).and_then(|v| v.as_u64()) {
        settings.tab_size = tab as usize;
    }
    if let Some(wrap) = editor.and_then(|e| e.get("soft_wrap")).and_then(|v| v.as_bool()) {
        settings.soft_wrap = wrap;
    }
    if let Some(value) = editor
        .and_then(|e| e.get("format_on_save"))
        .and_then(|v| v.as_bool())
    {
        settings.format_on_save = value;
    }
    if let Some(value) = editor
        .and_then(|e| e.get("show_line_numbers"))
        .and_then(|v| v.as_bool())
    {
        settings.show_line_numbers = value;
    }
    if let Some(value) = editor
        .and_then(|e| e.get("highlight_current_line"))
        .and_then(|v| v.as_bool())
    {
        settings.highlight_current_line = value;
    }
    settings.clamped()
}

fn save_editor_settings(settings: &crate::editorsettings::EditorSettings) {
    let mut value = settings_json();
    if !value.is_object() {
        value = serde_json::json!({});
    }
    value["editor"] = serde_json::json!({
        "font_size": settings.font_size,
        "tab_size": settings.tab_size,
        "soft_wrap": settings.soft_wrap,
        "format_on_save": settings.format_on_save,
        "show_line_numbers": settings.show_line_numbers,
        "highlight_current_line": settings.highlight_current_line,
    });
    write_settings(&value);
}

/// Keymap from the workspace settings; invalid or partial JSON keeps defaults.
fn load_keymap() -> crate::keymap::Keymap {
    let mut keymap = crate::keymap::Keymap::new();
    if let Some(text) = settings_json().get("keymap").and_then(|v| v.as_str()) {
        let _ = keymap.import_json(text);
    }
    keymap
}

fn save_keymap(keymap: &crate::keymap::Keymap) {
    let mut value = settings_json();
    if !value.is_object() {
        value = serde_json::json!({});
    }
    value["keymap"] = serde_json::json!(keymap.export_json());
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

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

/// Map a lint report severity onto the Problems view's diagnostic levels.
fn lint_problem_severity(
    severity: crate::lintreport::LintSeverity,
) -> crate::lsp::Severity {
    use crate::lintreport::LintSeverity;
    match severity {
        LintSeverity::Fatal | LintSeverity::Error => crate::lsp::Severity::Error,
        LintSeverity::Warning => crate::lsp::Severity::Warning,
        LintSeverity::Information => crate::lsp::Severity::Info,
        LintSeverity::Ignore => crate::lsp::Severity::Hint,
    }
}

/// An unresolved save where the disk changed underneath the buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveConflict {
    pub path: PathBuf,
    pub file_name: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProjectView {
    #[default]
    Project,
    Android,
}

/// One row of the Android view: a group, a package, or an actual file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AndroidNode {
    pub key: String,
    pub label: String,
    pub depth: usize,
    pub is_dir: bool,
    pub file: Option<PathBuf>,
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
    /// Set when a save found a newer version on disk; the dialog must be
    /// answered before anything is written or built.
    pub save_conflict: Option<SaveConflict>,
    /// Open New Project wizard, if any.
    pub new_project: Option<crate::newproject::NewProjectWizard>,
    /// Template chosen on the wizard's first page.
    pub new_project_template: crate::newproject::TemplateKind,
    /// Startup demo helpers: show the Android view and jump to a reference
    /// once sync completes.
    pub demo_android_view: bool,
    pub demo_goto: Option<String>,
    pub demo_variant: Option<String>,
    /// Candidate declarations awaiting an explicit choice.
    pub declaration_candidates: Vec<crate::resources::Declaration>,
    pub declaration_candidates_open: bool,
    /// Filesystem view or the synced Android view.
    pub project_view: ProjectView,
    pub android_collapsed: HashSet<String>,
    android_cache: Option<(String, Vec<AndroidNode>)>,
    android_fingerprint: u64,
    android_checked: Option<std::time::Instant>,
    pub cli: PathBuf,
    /// Tool windows.
    pub show_project: bool,
    pub show_build: bool,
    pub show_structure: bool,
    pub autoscroll: bool,
    /// Build tool window tab.
    pub build_tab: BuildTab,
    /// Text filter applied to the Build output view.
    pub build_filter: String,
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
    /// Tag substring and exact PID filters, applied beside the text filter.
    pub logcat_tag: String,
    pub logcat_pid: String,
    pub logcat_error: Option<String>,
    /// Last parsed pid of each tag stream, so a process restart is visible.
    logcat_pids: HashMap<String, u32>,
    /// Find in file.
    pub find: FindState,
    /// Project-wide search dialog and its in-flight worker.
    pub find_in_files: crate::findinfiles::FindInFilesState,
    find_in_files_generation: u64,
    find_in_files_rx: Option<Receiver<crate::findinfiles::SearchOutcome>>,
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
    /// Caret and anchor to hand back to the editor after a tab switch, a
    /// Back/Forward move or an undo. Character offsets into that file.
    pub restore_editor: Option<(PathBuf, usize, usize)>,
    /// A file/line to reveal in the editor after the next frame (set by
    /// clicking a build error).
    pub goto: Option<(PathBuf, usize)>,
    /// Remembered tool-window sizes.
    pub project_width: f32,
    pub build_height: f32,
    pub structure_height: f32,
    pub restore_session: bool,
    /// Whether the Welcome screen's "More Actions" list is expanded.
    pub welcome_more_actions: bool,
    /// On-demand Gradle project discovery.
    pub sync: SyncState,
    sync_rx: Option<Receiver<Result<crate::sync::ProjectModel, String>>>,
    /// Optional Kotlin LSP: IntelliJ language intelligence without the IDE
    /// shell. Opt-in through RUSTUDIO_KOTLIN_LSP.
    pub lsp: Option<crate::lsp::LspClient>,
    pub lsp_enabled: bool,
    pub lsp_error: Option<String>,
    /// Text last sent to the language server, per document.
    lsp_sent: HashMap<PathBuf, String>,
    /// Quick documentation popup contents, when shown.
    pub hover_text: Option<String>,
    /// Find Usages results awaiting a choice.
    pub references: Vec<crate::lsp::Location>,
    pub references_open: bool,
    /// Completion candidates at the caret, when the popup is open.
    pub completions: Vec<crate::lsp::CompletionItem>,
    pub completion_open: bool,
    pub completion_index: usize,
    /// Quick fixes offered at the caret.
    pub code_actions: Vec<crate::lsp::CodeAction>,
    pub code_actions_open: bool,
    /// Rename dialog (Shift+F6).
    pub rename_open: bool,
    pub rename_query: String,
    pub rename_focus: bool,
    /// Parameter info for the call at the caret, when shown.
    pub signature_help: Option<crate::lsp::SignatureHelp>,
    /// Go to Symbol search state.
    pub symbols_open: bool,
    pub symbols_query: String,
    pub symbols_results: Vec<crate::lsp::SymbolInfo>,
    pub symbols_index: usize,
    pub symbols_focus: bool,
    /// Bookmarks (F11) in the open project.
    pub bookmarks: Vec<Bookmark>,
    pub bookmarks_open: bool,
    /// TODO/FIXME scan shown in the Build window's TODO tab.
    pub todos: Vec<TodoItem>,
    pub todos_scanned: bool,
    /// Local inspection findings for the active document, refreshed when its
    /// text changes (keyed by path and text hash).
    pub inspection_findings: Vec<crate::inspections::Finding>,
    inspection_key: Option<(PathBuf, u64)>,
    /// Structural search dialog (Ctrl+Shift+Alt+F).
    pub struct_search_open: bool,
    pub struct_search_template: String,
    pub struct_search_error: Option<String>,
    pub struct_search_results: Vec<StructSearchHit>,
    pub struct_search_focus: bool,
    /// Tests tab: parsed JUnit/Gradle results and the list controls.
    pub test_cases: Vec<crate::testrunner::TestCase>,
    /// Where the current results came from, for the tab header.
    pub test_source: String,
    pub test_error: Option<String>,
    /// Pasted Gradle test output waiting to be parsed.
    pub test_gradle_input: String,
    pub test_filter: String,
    pub test_failed_first: bool,
    /// Case selected in the list, as an index into `test_cases`.
    pub test_selected: Option<usize>,
    /// Local History revisions of the active file.
    pub local_history: Vec<HistoryEntry>,
    pub local_history_open: bool,
    local_history_root: Option<PathBuf>,
    /// Crash-recovery snapshots waiting to be restored or discarded.
    pub recovery_pending: Vec<crate::recovery::RecoveredBuffer>,
    /// Whether the recovery window is showing; Find Action reopens it after
    /// the user chooses "Later".
    pub recovery_open: bool,
    recovery_root: Option<PathBuf>,
    last_autosave: std::time::Instant,
    /// Go to Line dialog (Ctrl+G).
    pub goto_line_open: bool,
    pub goto_line_query: String,
    pub goto_line_focus: bool,
    /// Convert-selection dialog.
    pub convert_open: bool,
    /// Encoding switch dialog opened from the status bar.
    pub encoding_open: bool,
    pub encoding_error: Option<String>,
    /// Emoji picker.
    pub emojis_open: bool,
    pub emoji_query: String,
    /// Filter Lines dialog.
    pub line_filter_open: bool,
    pub line_filter_query: String,
    /// Live template chooser (Ctrl+J).
    pub templates_open: bool,
    pub templates_query: String,
    /// Interactive terminal in the Build window.
    pub terminal: Option<crate::terminal::Terminal>,
    pub terminal_input: String,
    pub terminal_focus: bool,
    /// Up/Down recall of commands typed in the Terminal tab.
    pub terminal_history: crate::terminalhistory::TerminalHistory,
    /// Ctrl+Shift+A command palette over the terminal history, while open.
    pub terminal_palette: Option<crate::commandpalette::CommandPalette>,
    pub terminal_palette_query: String,
    /// Find Action (Ctrl+Shift+A) palette, its query and open state.
    pub find_action_open: bool,
    pub find_action_query: String,
    pub find_action_palette: crate::commandpalette::CommandPalette,
    /// Recently visited file/line pairs (Ctrl+Shift+E).
    pub recent_locations: crate::recent_locations::RecentLocations,
    pub recent_locations_open: bool,
    /// Tabs closed this session, for Ctrl+Shift+T.
    closed_tabs: crate::reopen::ClosedTabs,
    /// Numbered bookmarks (Ctrl+Shift+digit sets, Ctrl+digit jumps).
    numbered_bookmarks: crate::numberedbookmarks::NumberedBookmarks,
    /// New File (Alt+Insert) and delete (Alt+Delete) dialogs.
    pub new_file_open: bool,
    pub new_file_query: String,
    pub new_file_focus: bool,
    pub delete_file_open: bool,
    /// Rename File dialog (F2).
    pub rename_file_open: bool,
    pub rename_file_query: String,
    pub rename_file_focus: bool,
    /// Files deleted this session, newest last, restored by Undo Delete.
    file_undo: Vec<crate::fileops::DeletedFile>,
    /// Surround With dialog (Ctrl+Alt+T).
    pub surround_open: bool,
    pub surround_index: usize,
    /// Alt+Enter intention menu: local refactorings plus LSP quick fixes.
    pub intentions_open: bool,
    pub intentions: Vec<Intention>,
    pub intentions_index: usize,
    /// Generate menu (Ctrl+Shift+G) and its Override/Implement chooser.
    pub generate_open: bool,
    pub generate_index: usize,
    pub generate_methods: Vec<MethodCandidate>,
    pub generate_methods_open: bool,
    pub generate_methods_index: usize,
    /// Shared name field for Extract Variable/Method and Change Signature.
    pub refactor_open: bool,
    pub refactor_kind: RefactorKind,
    pub refactor_query: String,
    pub refactor_focus: bool,
    /// Unified diff opened from Local History.
    pub diff_view: Option<DiffView>,
    /// Local Go to Class index and dialog (Ctrl+N).
    pub symbol_index: Vec<crate::symbolindex::Declaration>,
    pub symbol_index_scanned: bool,
    pub class_search_open: bool,
    pub class_search_query: String,
    pub class_search_focus: bool,
    /// Cleanup applied when saving.
    pub save_actions: crate::saveactions::SaveActions,
    /// Scratch files live outside the project.
    scratch: crate::scratch::Scratch,
    scratch_dir: PathBuf,
    /// Git blame for the active file.
    pub blame_lines: Vec<crate::gitblame::BlameLine>,
    pub blame_open: bool,
    blame_rx: Option<Receiver<Result<String, String>>>,
    /// JaCoCo coverage report window.
    pub coverage_open: bool,
    pub coverage_title: String,
    pub coverage_report: Option<crate::coverage::Report>,
    /// Layout editor: Code/Split/Design, the shared selection and the
    /// attribute panel's edit buffers.
    pub layout_mode: LayoutMode,
    pub layout_editor: crate::layout_editor::EditorState,
    pub layout_attr_text: String,
    pub layout_attr_padding: String,
    pub layout_attr_orientation: String,
    /// Java debugger state (breakpoints, threads, frames, variables).
    pub debug: crate::debugger::DebugSession,
    /// Friendly message for a debugger action that could not run, e.g.
    /// stepping before a JDWP connection is attached.
    pub debug_error: Option<String>,
    /// Expression typed in the Debug tab's evaluator / watch input.
    pub debug_expression: String,
    /// Watches panel: expressions and their last decoded results.
    pub watches: Vec<String>,
    pub watch_results: Vec<Option<String>>,
    /// Debuggee process id from the last attach, for the Memory info box.
    pub debug_pid: Option<u32>,
    /// Database Inspector: tables parsed from one app database.
    pub database_open: bool,
    pub database_package: String,
    pub database_file: String,
    pub database_tables: Vec<crate::sqlitefile::Table>,
    pub database_selected: usize,
    pub database_error: Option<String>,
    pub database_loading: bool,
    database_rx: Option<Receiver<Result<Vec<crate::sqlitefile::Table>, String>>>,
    /// Profiler window (CPU / Memory / Frames).
    pub profiler_open: bool,
    pub profiler_package: String,
    pub profiler_tab: ProfilerTab,
    pub profiler_sample: ProfilerSample,
    pub profiler_error: Option<String>,
    pub profiler_updated: Option<std::time::Instant>,
    profiler_rx: Option<Receiver<Result<ProfilerSample, String>>>,
    profiler_last: std::time::Instant,
    /// On-disk stamps of open tabs, to notice outside edits.
    disk_stamps: HashMap<PathBuf, crate::filewatch::FileStamp>,
    /// Markdown preview window.
    pub markdown_preview_open: bool,
    /// Editor settings (Settings dialog) and the clipboard ring.
    pub editor_settings: crate::editorsettings::EditorSettings,
    pub settings_open: bool,
    /// Rebindable keyboard shortcuts (Keymap dialog).
    pub keymap: crate::keymap::Keymap,
    pub keymap_open: bool,
    pub keymap_error: Option<String>,
    pub keymap_import: String,
    pub clip_history: crate::cliphistory::ClipHistory,
    pub clipboard_open: bool,
    /// Device File Explorer tab.
    pub device_path: String,
    pub device_files: Vec<crate::adbfiles::DeviceFile>,
    pub device_files_error: Option<String>,
    pub device_files_loaded: bool,
    /// Gradle tool window.
    pub gradle_tasks: Vec<crate::gradletasks::GradleTask>,
    pub gradle_tasks_open: bool,
    pub gradle_tasks_query: String,
    gradle_tasks_rx: Option<Receiver<Result<Vec<crate::gradletasks::GradleTask>, String>>>,
    /// VCS panel.
    pub git_files: Vec<crate::gitparse::GitFile>,
    pub git_error: Option<String>,
    git_rx: Option<Receiver<Result<Vec<crate::gitparse::GitFile>, String>>>,
    /// Git Log tab: the parsed `git log --graph` and the changed files of the
    /// selected commit.
    pub git_log: Vec<crate::gitgraph::GraphCommit>,
    pub git_log_error: Option<String>,
    git_log_rx: Option<Receiver<Result<Vec<crate::gitgraph::GraphCommit>, String>>>,
    pub git_log_selected: Option<usize>,
    pub git_commit_files: Vec<crate::gitgraph::FileChange>,
    pub git_commit_error: Option<String>,
    git_commit_rx: Option<Receiver<Result<Vec<crate::gitgraph::FileChange>, String>>>,
    /// Resource Manager: indexed resources plus the three cheap analyses.
    pub resource_manager_open: bool,
    pub resource_filter: String,
    pub resources: Vec<crate::resourceindex::Resource>,
    pub resource_unused: Vec<crate::resourceindex::Resource>,
    pub resource_missing_translations: Vec<String>,
    pub resource_duplicates: Vec<String>,
    /// Lint issues imported from an Android Lint XML report, merged into the
    /// Problems tab beside compile errors and local inspection findings.
    pub lint_issues: Vec<crate::lintreport::LintIssue>,
    pub lint_import_error: Option<String>,
    /// APK Analyzer window.
    pub apk_path: Option<PathBuf>,
    pub apk_entries: Vec<crate::apkentries::ApkEntry>,
    pub apk_analyzer_open: bool,
    /// Device Manager tool window.
    pub device_manager_open: bool,
    pub device_manager_filter: String,
    pub device_infos: Vec<crate::devices::DeviceInfo>,
    pub device_manager_error: Option<String>,
    pub sdk_location: Option<crate::sdk::SdkLocation>,
    pub sdk_error: Option<String>,
    /// AVDs installed in the SDK.
    pub avd_names: Vec<String>,
    /// Emulator launches owned by this session, with their processes.
    emulator_processes: Vec<(crate::emulator::EmulatorLaunch, Child)>,
    /// Throttle for boot polling.
    emulator_checked: Option<std::time::Instant>,
    /// Wireless pairing dialog.
    pub wireless_open: bool,
    pub wireless_host: String,
    pub wireless_pair_port: String,
    pub wireless_code: String,
    pub wireless_connect_port: String,
    pub wireless_state: crate::wireless::PairState,
    /// Wireless services discovered through adb mDNS.
    pub mdns_services: Vec<crate::connect::MdnsService>,
    /// QR pairing: module matrix, service name, discovery state.
    pub qr_modules: Option<Vec<Vec<bool>>>,
    pub qr_service: String,
    pub qr_ready: bool,
    qr_password: String,
    /// Text typed into the selected device from Running Devices.
    pub device_text: String,
    /// scrcpy mirror sessions owned by this session.
    mirror_processes: Vec<(crate::mirror::MirrorSession, Child)>,
    /// User-selected scrcpy executable.
    pub scrcpy_path: Option<PathBuf>,
    /// Embedded mirror stream and its newest decoded frame.
    pub mirror_stream: Option<crate::device_stream::MirrorStream>,
    pub mirror_frame: Option<crate::video_decode::VideoFrame>,
    pub mirror_generation: u64,
    /// Running APK share server and what it is serving.
    share_server: Option<crate::apkshare::ShareServer>,
    pub share_info: Option<ShareInfo>,
    /// Create Virtual Device wizard.
    pub avd_wizard_open: bool,
    pub avd_wizard_name: String,
    pub avd_wizard_ram: u32,
    pub avd_wizard_cores: u32,
    pub avd_wizard_images: Vec<crate::avd::SystemImage>,
    pub avd_wizard_image: usize,
    pub avd_wizard_profiles: Vec<crate::avd::HardwareProfile>,
    pub avd_wizard_profile: usize,
    pub avd_wizard_error: Option<String>,
    /// AVD home directory (injectable so tests never write the real one).
    avd_home: PathBuf,
}

/// Snapshot of the debuggee facts shown in the Debug tab's Memory box.
///
/// JDWP exposes no heap or register view here; these are the counters the
/// session actually knows, and `process_id` stays `None` until an attach.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DebugMemoryInfo {
    pub process_id: Option<u32>,
    pub thread_id: Option<u64>,
    pub frame_count: usize,
    pub variable_count: usize,
    pub selected_frame: usize,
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
            configs: Vec::new(),
            selected_config: 0,
            custom_task: String::new(),
            use_custom: false,
            edit_configs_open: false,
            run: None,
            banner: None,
            pending: None,
            save_conflict: None,
            new_project: None,
            new_project_template: crate::newproject::TemplateKind::EmptyActivity,
            demo_android_view: false,
            demo_goto: None,
            demo_variant: None,
            declaration_candidates: Vec::new(),
            declaration_candidates_open: false,
            project_view: ProjectView::Project,
            android_collapsed: HashSet::new(),
            android_cache: None,
            android_fingerprint: 0,
            android_checked: None,
            cli,
            show_project: true,
            show_build: false,
            show_structure: false,
            autoscroll: true,
            build_tab: BuildTab::Build,
            build_filter: String::new(),
            devices: Vec::new(),
            devices_loaded: false,
            device_error: None,
            selected_device: None,
            logcat: None,
            logcat_serial: None,
            logcat_log: LogBuffer::new(),
            logcat_filter: String::new(),
            logcat_level: crate::adb::LogLevel::default(),
            logcat_tag: String::new(),
            logcat_pid: String::new(),
            logcat_error: None,
            logcat_pids: HashMap::new(),
            find: FindState::default(),
            find_in_files: crate::findinfiles::FindInFilesState::default(),
            find_in_files_generation: 0,
            find_in_files_rx: None,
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
            restore_editor: None,
            goto: None,
            project_width,
            build_height,
            structure_height: 240.0,
            restore_session: true,
            welcome_more_actions: false,
            sync: SyncState::Never,
            sync_rx: None,
            lsp: None,
            lsp_enabled: crate::kotlin_lsp::enabled(),
            lsp_error: None,
            lsp_sent: HashMap::new(),
            hover_text: None,
            references: Vec::new(),
            references_open: false,
            completions: Vec::new(),
            completion_open: false,
            completion_index: 0,
            code_actions: Vec::new(),
            code_actions_open: false,
            rename_open: false,
            rename_query: String::new(),
            rename_focus: false,
            signature_help: None,
            symbols_open: false,
            symbols_query: String::new(),
            symbols_results: Vec::new(),
            symbols_index: 0,
            symbols_focus: false,
            bookmarks: Vec::new(),
            bookmarks_open: false,
            todos: Vec::new(),
            todos_scanned: false,
            inspection_findings: Vec::new(),
            inspection_key: None,
            struct_search_open: false,
            struct_search_template: String::new(),
            struct_search_error: None,
            struct_search_results: Vec::new(),
            struct_search_focus: false,
            test_cases: Vec::new(),
            test_source: String::new(),
            test_error: None,
            test_gradle_input: String::new(),
            test_filter: String::new(),
            test_failed_first: true,
            test_selected: None,
            local_history: Vec::new(),
            local_history_open: false,
            local_history_root: default_history_root(),
            recovery_pending: Vec::new(),
            recovery_open: false,
            recovery_root: default_recovery_root(),
            last_autosave: std::time::Instant::now(),
            goto_line_open: false,
            goto_line_query: String::new(),
            goto_line_focus: false,
            convert_open: false,
            encoding_open: false,
            encoding_error: None,
            emojis_open: false,
            emoji_query: String::new(),
            line_filter_open: false,
            line_filter_query: String::new(),
            templates_open: false,
            templates_query: String::new(),
            terminal: None,
            terminal_input: String::new(),
            terminal_focus: false,
            terminal_history: crate::terminalhistory::TerminalHistory::new(50),
            terminal_palette: None,
            terminal_palette_query: String::new(),
            find_action_open: false,
            find_action_query: String::new(),
            find_action_palette: crate::commandpalette::CommandPalette::new(),
            recent_locations: crate::recent_locations::RecentLocations::new(50),
            recent_locations_open: false,
            closed_tabs: crate::reopen::ClosedTabs::new(20),
            numbered_bookmarks: crate::numberedbookmarks::NumberedBookmarks::new(),
            new_file_open: false,
            new_file_query: String::new(),
            new_file_focus: false,
            delete_file_open: false,
            rename_file_open: false,
            rename_file_query: String::new(),
            rename_file_focus: false,
            file_undo: Vec::new(),
            surround_open: false,
            surround_index: 0,
            intentions_open: false,
            intentions: Vec::new(),
            intentions_index: 0,
            generate_open: false,
            generate_index: 0,
            generate_methods: Vec::new(),
            generate_methods_open: false,
            generate_methods_index: 0,
            refactor_open: false,
            refactor_kind: RefactorKind::ExtractVariable,
            refactor_query: String::new(),
            refactor_focus: false,
            diff_view: None,
            symbol_index: Vec::new(),
            symbol_index_scanned: false,
            class_search_open: false,
            class_search_query: String::new(),
            class_search_focus: false,
            save_actions: crate::saveactions::SaveActions::default(),
            scratch: crate::scratch::Scratch::new(),
            scratch_dir: default_scratch_dir(),
            blame_lines: Vec::new(),
            blame_open: false,
            blame_rx: None,
            coverage_open: false,
            coverage_title: String::new(),
            coverage_report: None,
            layout_mode: LayoutMode::Code,
            layout_editor: crate::layout_editor::EditorState::new(),
            layout_attr_text: String::new(),
            layout_attr_padding: String::new(),
            layout_attr_orientation: String::new(),
            debug: crate::debugger::DebugSession::new(),
            debug_error: None,
            debug_expression: String::new(),
            watches: Vec::new(),
            watch_results: Vec::new(),
            debug_pid: None,
            database_open: false,
            database_package: String::new(),
            database_file: String::new(),
            database_tables: Vec::new(),
            database_selected: 0,
            database_error: None,
            database_loading: false,
            database_rx: None,
            profiler_open: false,
            profiler_package: String::new(),
            profiler_tab: ProfilerTab::Cpu,
            profiler_sample: ProfilerSample::default(),
            profiler_error: None,
            profiler_updated: None,
            profiler_rx: None,
            profiler_last: std::time::Instant::now(),
            disk_stamps: HashMap::new(),
            markdown_preview_open: false,
            editor_settings: load_editor_settings(),
            settings_open: false,
            keymap: load_keymap(),
            keymap_open: false,
            keymap_error: None,
            keymap_import: String::new(),
            clip_history: crate::cliphistory::ClipHistory::new(30),
            clipboard_open: false,
            device_path: "/sdcard".to_string(),
            device_files: Vec::new(),
            device_files_error: None,
            device_files_loaded: false,
            gradle_tasks: Vec::new(),
            gradle_tasks_open: false,
            gradle_tasks_query: String::new(),
            gradle_tasks_rx: None,
            git_files: Vec::new(),
            git_error: None,
            git_rx: None,
            git_log: Vec::new(),
            git_log_error: None,
            git_log_rx: None,
            git_log_selected: None,
            git_commit_files: Vec::new(),
            git_commit_error: None,
            git_commit_rx: None,
            resource_manager_open: false,
            resource_filter: String::new(),
            resources: Vec::new(),
            resource_unused: Vec::new(),
            resource_missing_translations: Vec::new(),
            resource_duplicates: Vec::new(),
            lint_issues: Vec::new(),
            lint_import_error: None,
            apk_path: None,
            apk_entries: Vec::new(),
            apk_analyzer_open: false,
            device_manager_open: false,
            device_manager_filter: String::new(),
            device_infos: Vec::new(),
            device_manager_error: None,
            sdk_location: None,
            sdk_error: None,
            avd_names: Vec::new(),
            emulator_processes: Vec::new(),
            emulator_checked: None,
            wireless_open: false,
            wireless_host: String::new(),
            wireless_pair_port: String::new(),
            wireless_code: String::new(),
            wireless_connect_port: String::new(),
            wireless_state: crate::wireless::PairState::Idle,
            mdns_services: Vec::new(),
            qr_modules: None,
            qr_service: String::new(),
            qr_ready: false,
            qr_password: String::new(),
            device_text: String::new(),
            mirror_processes: Vec::new(),
            scrcpy_path: None,
            mirror_stream: None,
            mirror_frame: None,
            mirror_generation: 0,
            share_server: None,
            share_info: None,
            avd_wizard_open: false,
            avd_wizard_name: "Pixel_API".to_string(),
            avd_wizard_ram: 1024,
            avd_wizard_cores: 2,
            avd_wizard_images: Vec::new(),
            avd_wizard_image: 0,
            avd_wizard_profiles: Vec::new(),
            avd_wizard_profile: 0,
            avd_wizard_error: None,
            avd_home: avd_home(),
        }
    }

    pub fn task(&self) -> Result<String, String> {
        if self.use_custom {
            validate_task(&self.custom_task)?;
            Ok(self.custom_task.trim().to_string())
        } else {
            let config = self.configs.get(self.selected_config).ok_or_else(|| {
                "No run configuration available. Sync the project first, or enter a task manually."
                    .to_string()
            })?;
            validate_task(&config.task)?;
            Ok(config.task.clone())
        }
    }

    /// Module directory for the selected configuration, so the APK lookup does
    /// not have to guess a folder from the module name.
    pub fn module_dir(&self) -> Option<PathBuf> {
        if self.use_custom {
            None
        } else {
            self.configs
                .get(self.selected_config)
                .map(|c| c.module_dir.clone())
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
                .map(|c| c.label.clone())
                .unwrap_or_else(|| "No configurations — Sync".to_string())
        }
    }

    // -------------------------------------------------------------- sync

    /// Start project discovery on a worker thread. Browsing stays responsive;
    /// the result arrives through `poll_sync`.
    pub fn start_sync(&mut self) {
        let Some(project) = self.project.clone() else {
            self.banner = Some(Banner::Error("Open a project before syncing.".into()));
            return;
        };
        if self.sync.is_running() {
            return;
        }
        self.sync = SyncState::Running {
            started: std::time::Instant::now(),
        };
        let (tx, rx) = channel();
        thread::spawn(move || {
            let _ = tx.send(crate::sync::sync_project(&project));
        });
        self.sync_rx = Some(rx);
    }

    pub fn poll_sync(&mut self) {
        let Some(rx) = self.sync_rx.as_ref() else {
            return;
        };
        let elapsed = match &self.sync {
            SyncState::Running { started } => started.elapsed(),
            _ => std::time::Duration::ZERO,
        };
        match rx.try_recv() {
            Ok(Ok(model)) => {
                self.sync_rx = None;
                self.apply_sync_timed(model, elapsed);
                if let Some(name) = self.demo_variant.take() {
                    if let Some(position) = self.configs.iter().position(|c| c.variant == name) {
                        self.selected_config = position;
                    } else {
                        self.banner = Some(Banner::Error(format!("No synced variant {name}")));
                    }
                }
                if self.demo_android_view {
                    self.project_view = ProjectView::Android;
                }
                if let Some(name) = self.demo_goto.take() {
                    if let Err(error) = self.open_resource_reference(&name) {
                        self.banner = Some(Banner::Error(error));
                    }
                }
            }
            Ok(Err(message)) => {
                self.sync_rx = None;
                self.sync = SyncState::Failed {
                    message: message.clone(),
                };
                self.banner = Some(Banner::Error(format!("Sync failed: {message}")));
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.sync_rx = None;
                self.sync = SyncState::Failed {
                    message: "The sync worker stopped unexpectedly.".into(),
                };
            }
        }
    }

    pub fn apply_sync(&mut self, model: crate::sync::ProjectModel) {
        self.apply_sync_timed(model, std::time::Duration::ZERO);
    }

    fn apply_sync_timed(
        &mut self,
        model: crate::sync::ProjectModel,
        elapsed: std::time::Duration,
    ) {
        // Replace, never merge: a stale configuration must not survive a sync
        // that no longer produces it.
        self.configs = model
            .variants
            .iter()
            .map(RunConfig::from_variant)
            .collect();
        self.selected_config = 0;
        let summary = format!(
            "Synced {} runnable variant{} in {:.1} s (Gradle {})",
            model.variants.len(),
            if model.variants.len() == 1 { "" } else { "s" },
            elapsed.as_secs_f32(),
            model.gradle
        );
        self.android_cache = None;
        self.sync = SyncState::Ready {
            model,
            at: std::time::SystemTime::now(),
            elapsed,
        };
        self.banner = Some(Banner::Info(summary));
    }

    /// True when a build file changed after the last successful sync.
    pub fn sync_is_stale(&self) -> bool {
        let SyncState::Ready { model, at, .. } = &self.sync else {
            return false;
        };
        let Some(project) = self.project.as_ref() else {
            return false;
        };
        model.watch_files(project).iter().any(|path| {
            path.metadata()
                .and_then(|meta| meta.modified())
                .map(|modified| modified > *at)
                .unwrap_or(false)
        })
    }

    pub fn synced_summary(&self) -> Option<String> {
        match &self.sync {
            SyncState::Ready { model, .. } => {
                let agp = model.agp.clone().unwrap_or_else(|| "AGP ?".into());
                Some(format!(
                    "Gradle {} · AGP {} · {} app variant(s), {} library module(s)",
                    model.gradle,
                    agp,
                    model.variants.len(),
                    model.library_modules.len()
                ))
            }
            SyncState::Failed { message } => Some(format!("Sync failed: {message}")),
            SyncState::Running { .. } => Some("Syncing project…".into()),
            SyncState::Never => None,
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

    /// Fold or expand `start_line..=end_line` in the active tab. Folds are
    /// normalised so they never overlap; toggling a range already covered by
    /// an outer fold leaves the outer fold in place.
    pub fn toggle_fold(&mut self, start_line: usize, end_line: usize) {
        let Some(doc) = self.doc_mut() else {
            return;
        };
        if let Some(index) = doc
            .folded
            .iter()
            .position(|&(start, end)| start == start_line && end == end_line)
        {
            doc.folded.remove(index);
            return;
        }
        doc.folded.push((start_line, end_line));
        normalise_folds(&mut doc.folded);
    }

    /// Expand every fold in the active tab. Called before saving so a
    /// placeholder line can never reach the disk.
    pub fn expand_all_folds(&mut self) {
        if let Some(doc) = self.doc_mut() {
            doc.folded.clear();
        }
    }

    // ------------------------------------------------- android / resources

    /// The variant behind the selected run configuration.
    pub fn active_variant(&self) -> Option<&crate::sync::Variant> {
        let SyncState::Ready { model, .. } = &self.sync else {
            return None;
        };
        let config = self.configs.get(self.selected_config)?;
        model
            .variants
            .iter()
            .find(|v| v.module_path == config.module && v.name == config.variant)
    }

    /// Android view rows for the active variant, cached until the variant or
    /// sync result changes.
    pub fn android_nodes(&mut self) -> Vec<AndroidNode> {
        let Some(variant) = self.active_variant().cloned() else {
            return Vec::new();
        };
        let key = format!("{}|{}", variant.module_path, variant.name);
        if let Some((cached, nodes)) = &self.android_cache {
            if cached == &key {
                return nodes.clone();
            }
        }
        let nodes = build_android_nodes(&variant);
        self.android_cache = Some((key, nodes.clone()));
        nodes
    }

    /// Apply collapsed groups to the Android view.
    pub fn visible_android(&self, nodes: &[AndroidNode]) -> Vec<AndroidNode> {
        let mut hidden_until: Option<usize> = None;
        let mut out = Vec::new();
        for node in nodes {
            if let Some(depth) = hidden_until {
                if node.depth > depth {
                    continue;
                }
                hidden_until = None;
            }
            out.push(node.clone());
            if node.is_dir && self.android_collapsed.contains(&node.key) {
                hidden_until = Some(node.depth);
            }
        }
        out
    }

    pub fn toggle_android_group(&mut self, key: &str) {
        if !self.android_collapsed.remove(key) {
            self.android_collapsed.insert(key.to_string());
        }
    }

    /// Drop cached rows after a save. Ordinary typing does not clear anything:
    /// the files on disk have not changed yet.
    fn invalidate_android_view(&mut self) {
        self.android_cache = None;
    }

    /// Rebuild rows when a resource file appears, changes or disappears outside
    /// the editor. Runs at most every couple of seconds and never starts Gradle.
    pub fn maintain_android_view(&mut self) {
        if self.project_view != ProjectView::Android {
            return;
        }
        let now = std::time::Instant::now();
        if let Some(checked) = self.android_checked {
            if now.duration_since(checked) < std::time::Duration::from_secs(2) {
                return;
            }
        }
        self.android_checked = Some(now);
        let Some(variant) = self.active_variant().cloned() else {
            return;
        };
        let fingerprint = resource_fingerprint(&variant.resource_dirs);
        if fingerprint != self.android_fingerprint {
            self.android_fingerprint = fingerprint;
            self.android_cache = None;
        }
    }

    /// Resolve a local `@string/name` (XML) or `R.string.name` (Java/Kotlin) at
    /// the caret and open the winning declaration with its name selected.
    pub fn goto_declaration_at(&mut self, path: &Path, offset: usize) -> Result<(), String> {
        let Some(doc) = self.tabs.iter().find(|d| d.path == path) else {
            return Ok(());
        };
        let ext = doc.extension().to_ascii_lowercase();
        let reference = if ext == "xml" {
            crate::resources::xml_string_reference_at(&doc.text, offset)
        } else if ext == "java" || ext == "kt" {
            crate::resources::r_string_reference_at(&doc.text, offset)
        } else {
            None
        };
        let Some(name) = reference else {
            // No local resource reference: let the language server answer.
            return self.lsp_goto_definition(path, offset);
        };
        if ext == "java" || ext == "kt" {
            if let Some(other) = crate::resources::unrelated_r_import(&doc.text) {
                let message = format!(
                    "R in this file is imported from {other}, so this reference is outside the module. Local resource lookup does not follow it."
                );
                self.banner = Some(Banner::Error(message.clone()));
                return Err(message);
            }
        }

        let variant = self
            .active_variant()
            .cloned()
            .ok_or_else(|| {
                "Sync the project before using Go to Declaration.".to_string()
            })?;
        let model = match &self.sync {
            SyncState::Ready { model, .. } => model.clone(),
            _ => return Err("Sync the project before using Go to Declaration.".into()),
        };
        match crate::resources::resolve_string(&model, &variant, &name) {
            crate::resources::Resolution::Found(declaration) => {
                self.open_declaration(&declaration);
                Ok(())
            }
            crate::resources::Resolution::Ambiguous(items) => {
                let message = other_summary_ambiguous(&name, &items);
                self.declaration_candidates = items;
                self.declaration_candidates_open = true;
                self.banner = Some(Banner::Info(message));
                Err("Several declarations match; choose one in the dialog.".into())
            }
            other => {
                let message = other.summary(&name);
                self.banner = Some(Banner::Error(message.clone()));
                Err(message)
            }
        }
    }

    /// Open the first XML file in the active variant that references
    /// `@string/name`, then jump to its declaration.
    pub fn open_resource_reference(&mut self, name: &str) -> Result<(), String> {
        let Some(variant) = self.active_variant().cloned() else {
            return Err("Sync the project first.".into());
        };
        let needle = format!("@string/{name}");
        let mut reference: Option<(PathBuf, usize)> = None;
        for root in &variant.resource_dirs {
            walk_android_files(root, &mut |file| {
                if reference.is_some()
                    || file.extension().and_then(|e| e.to_str()) != Some("xml")
                {
                    return;
                }
                let Ok(text) = fs::read_to_string(file) else {
                    return;
                };
                if let Some(byte) = text.find(&needle) {
                    let offset = text[..byte].chars().count();
                    reference = Some((file.to_path_buf(), offset));
                }
            });
            if reference.is_some() {
                break;
            }
        }
        let (file, offset) = reference
            .ok_or_else(|| format!("No @string/{name} reference found in this variant"))?;
        self.request_file(&file);
        self.goto_declaration_at(&file, offset)
    }

    pub fn goto_declaration_at_caret(&mut self) -> Result<(), String> {
        let Some(doc) = self.doc() else {
            return Ok(());
        };
        let path = doc.path.clone();
        let offset = doc.caret;
        self.goto_declaration_at(&path, offset)
    }

    // ------------------------------------------------------- language server

    /// Start the Kotlin LSP on first use. A failure disables the integration
    /// for this project instead of nagging on every file open.
    fn ensure_lsp(&mut self) {
        if self.lsp.is_some() || !self.lsp_enabled {
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        match crate::kotlin_lsp::start(&project) {
            Ok(client) => {
                self.lsp = Some(client);
                self.lsp_error = None;
            }
            Err(message) => {
                self.lsp_error = Some(message);
                self.lsp_enabled = false;
            }
        }
    }

    fn lsp_did_open(&mut self, path: &Path, text: &str) {
        if !self.lsp_enabled || crate::lsp::language_id(path) != Some("kotlin") {
            return;
        }
        self.ensure_lsp();
        let Some(client) = self.lsp.as_ref() else {
            return;
        };
        if client.did_open(path, "kotlin", text).is_ok() {
            self.lsp_sent.insert(path.to_path_buf(), text.to_string());
        }
    }

    /// Push the buffer's current text to the server after an edit.
    pub fn lsp_did_change(&mut self, path: &Path) {
        if self.lsp.is_none() {
            return;
        }
        let Some(doc) = self.tabs.iter().find(|doc| doc.path == path) else {
            return;
        };
        let text = doc.text.clone();
        if self.lsp_sent.get(path).map(String::as_str) == Some(text.as_str()) {
            return;
        }
        let Some(client) = self.lsp.as_ref() else {
            return;
        };
        if client.did_change(path, &text).is_ok() {
            self.lsp_sent.insert(path.to_path_buf(), text);
        }
    }

    /// Diagnostics for one file; empty when the server is off or the file is clean.
    pub fn lsp_diagnostics(&self, path: &Path) -> Vec<crate::lsp::Diagnostic> {
        self.lsp
            .as_ref()
            .map(|client| client.diagnostics_for(path))
            .unwrap_or_default()
    }

    /// Short status for the status bar.
    pub fn lsp_status(&self) -> Option<String> {
        if self.lsp.is_some() {
            Some("Kotlin LSP".to_string())
        } else {
            self.lsp_error.clone()
        }
    }

    /// Language-server go-to-definition at a character offset.
    fn lsp_goto_definition(&mut self, path: &Path, offset: usize) -> Result<(), String> {
        if crate::lsp::language_id(path) != Some("kotlin") {
            return Ok(());
        }
        let Some(client) = self.lsp.as_ref() else {
            return Ok(());
        };
        let Some(doc) = self.tabs.iter().find(|doc| doc.path == path) else {
            return Ok(());
        };
        let (line, character) = crate::lsp::position_at(&doc.text, offset);
        let locations = client.definition(path, line, character)?;
        let Some(location) = locations.first() else {
            return Ok(());
        };
        let line = location.line + 1;
        let path = location.path.clone();
        self.open_at_line(&path, line);
        Ok(())
    }

    /// Quick documentation for the symbol at the caret (F1).
    pub fn lsp_hover_at_caret(&mut self) -> Result<(), String> {
        let hover = {
            let Some(client) = self.lsp.as_ref() else {
                return Ok(());
            };
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            if crate::lsp::language_id(&doc.path) != Some("kotlin") {
                return Ok(());
            }
            let (line, character) = crate::lsp::position_at(&doc.text, doc.caret);
            client.hover(&doc.path, line, character)?
        };
        self.hover_text = hover;
        Ok(())
    }

    /// Find Usages for the symbol at the caret (Alt+F7).
    pub fn lsp_find_usages_at_caret(&mut self) -> Result<(), String> {
        let locations = {
            let Some(client) = self.lsp.as_ref() else {
                return Ok(());
            };
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            if crate::lsp::language_id(&doc.path) != Some("kotlin") {
                return Ok(());
            }
            let (line, character) = crate::lsp::position_at(&doc.text, doc.caret);
            client.references(&doc.path, line, character, true)?
        };
        if locations.is_empty() {
            self.banner = Some(Banner::Info("No usages found.".to_string()));
            return Ok(());
        }
        self.references = locations;
        self.references_open = true;
        Ok(())
    }

    /// Open one of the Find Usages results.
    pub fn open_reference(&mut self, index: usize) {
        if let Some(location) = self.references.get(index).cloned() {
            self.open_at_line(&location.path, location.line + 1);
        }
        self.references.clear();
        self.references_open = false;
    }

    /// Reformat the active document with server edits, as one undo step
    /// (Ctrl+Alt+L).
    pub fn lsp_format_active(&mut self) -> Result<(), String> {
        // JSON and XML are formatted locally: there is no server for them.
        let extension = self.doc().map(|doc| doc.extension()).unwrap_or_default();
        if extension == "json" {
            return self.format_json_active();
        }
        if extension == "xml" {
            return self.format_xml_active();
        }
        let edits = {
            let Some(client) = self.lsp.as_ref() else {
                return Ok(());
            };
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            if crate::lsp::language_id(&doc.path) != Some("kotlin") {
                return Ok(());
            }
            client.formatting(&doc.path)?
        };
        if edits.is_empty() {
            return Ok(());
        }
        let index = self.active_tab;
        let Some(doc) = self.tabs.get_mut(index) else {
            return Ok(());
        };
        let old = doc.text.clone();
        let Some(new) = crate::lsp::apply_text_edits(&old, &edits) else {
            return Err("Language server returned an invalid edit range.".to_string());
        };
        if new == old {
            return Ok(());
        }
        let before = doc.caret_state();
        doc.text = new;
        let (caret, anchor) = (doc.caret, doc.anchor);
        doc.set_caret(caret, anchor);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
        let path = doc.path.clone();
        self.lsp_did_change(&path);
        Ok(())
    }

    /// Format the active XML buffer locally, as one undo step.
    fn format_xml_active(&mut self) -> Result<(), String> {
        let index = self.active_tab;
        let Some(doc) = self.tabs.get_mut(index) else {
            return Ok(());
        };
        let old = doc.text.clone();
        let new = crate::xmlformat::format(&old);
        if new == old {
            return Ok(());
        }
        let before = doc.caret_state();
        doc.text = new;
        let (caret, anchor) = (doc.caret, doc.anchor);
        doc.set_caret(caret, anchor);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
        Ok(())
    }

    /// Format the active JSON buffer locally, as one undo step.
    fn format_json_active(&mut self) -> Result<(), String> {
        let index = self.active_tab;
        let Some(doc) = self.tabs.get_mut(index) else {
            return Ok(());
        };
        let old = doc.text.clone();
        let new = crate::jsonformat::format(&old)?;
        if new == old {
            return Ok(());
        }
        let before = doc.caret_state();
        doc.text = new;
        let (caret, anchor) = (doc.caret, doc.anchor);
        doc.set_caret(caret, anchor);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
        Ok(())
    }

    /// Open the completion popup for the caret (Ctrl+Space).
    pub fn lsp_complete_at_caret(&mut self) -> Result<(), String> {
        let items = {
            let Some(client) = self.lsp.as_ref() else {
                return Ok(());
            };
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            if crate::lsp::language_id(&doc.path) != Some("kotlin") {
                return Ok(());
            }
            let (line, character) = crate::lsp::position_at(&doc.text, doc.caret);
            client.completion(&doc.path, line, character)?
        };
        if items.is_empty() {
            self.banner = Some(Banner::Info("No completions at the caret.".to_string()));
            return Ok(());
        }
        self.completions = items;
        self.completion_index = 0;
        self.completion_open = true;
        Ok(())
    }

    /// Move the completion selection, wrapping at both ends.
    pub fn completion_step(&mut self, delta: isize) {
        if self.completions.is_empty() {
            return;
        }
        let length = self.completions.len() as isize;
        self.completion_index =
            (self.completion_index as isize + delta).rem_euclid(length) as usize;
    }

    pub fn close_completion(&mut self) {
        self.completions.clear();
        self.completion_open = false;
        self.completion_index = 0;
    }

    pub fn apply_selected_completion(&mut self) {
        let index = self.completion_index;
        self.apply_completion(index);
    }

    /// Insert one candidate, as a single undo step.
    pub fn apply_completion(&mut self, index: usize) {
        let Some(item) = self.completions.get(index).cloned() else {
            self.close_completion();
            return;
        };
        let tab = self.active_tab;
        let path = {
            let Some(doc) = self.tabs.get_mut(tab) else {
                self.close_completion();
                return;
            };
            let old = doc.text.clone();
            let before = doc.caret_state();
            let Some((new, caret)) =
                crate::lsp::apply_completion(&old, doc.caret, &item)
            else {
                self.close_completion();
                return;
            };
            doc.text = new;
            doc.set_caret(caret, caret);
            let after = doc.caret_state();
            doc.record_command(&old, before, after);
            doc.path.clone()
        };
        self.close_completion();
        self.lsp_did_change(&path);
    }

    /// Quick fixes / intentions at the caret (Alt+Enter).
    pub fn lsp_code_actions_at_caret(&mut self) -> Result<(), String> {
        let actions = self.fetch_code_actions()?;
        if actions.is_empty() {
            self.banner = Some(Banner::Info("No quick fixes at the caret.".to_string()));
            return Ok(());
        }
        self.code_actions = actions;
        self.code_actions_open = true;
        Ok(())
    }

    /// Quick fixes from the language server, without opening the old dialog:
    /// the Alt+Enter intention menu lists them beside the local intentions.
    fn fetch_code_actions(&mut self) -> Result<Vec<crate::lsp::CodeAction>, String> {
        let Some(client) = self.lsp.as_ref() else {
            return Ok(Vec::new());
        };
        let Some(doc) = self.doc() else {
            return Ok(Vec::new());
        };
        if crate::lsp::language_id(&doc.path) != Some("kotlin") {
            return Ok(Vec::new());
        }
        let (line, character) = crate::lsp::position_at(&doc.text, doc.caret);
        let diagnostics = self.lsp_diagnostics(&doc.path);
        client.code_actions(&doc.path, line, character, &diagnostics)
    }

    /// Apply one quick fix: its workspace edit first, then its command.
    pub fn apply_code_action(&mut self, index: usize) -> Result<(), String> {
        let Some(action) = self.code_actions.get(index).cloned() else {
            return Ok(());
        };
        self.code_actions.clear();
        self.code_actions_open = false;
        if let Some(edit) = action.edit {
            self.apply_workspace_edit(&edit)?;
        }
        if let Some(command) = action.command {
            if let Some(client) = self.lsp.as_ref() {
                client.execute_command(&command.command, command.arguments)?;
            }
        }
        Ok(())
    }

    /// Apply edits to every affected file: open buffers as undoable edits,
    /// closed files atomically on disk.
    fn apply_workspace_edit(&mut self, edit: &crate::lsp::WorkspaceEdit) -> Result<(), String> {
        let mut changed = Vec::new();
        for (path, edits) in &edit.changes {
            if let Some(doc) = self.tabs.iter_mut().find(|doc| &doc.path == path) {
                let old = doc.text.clone();
                let Some(new) = crate::lsp::apply_text_edits(&old, edits) else {
                    return Err(format!("Invalid edit range for {}", path.display()));
                };
                if new == old {
                    continue;
                }
                let before = doc.caret_state();
                doc.text = new;
                let (caret, anchor) = (doc.caret, doc.anchor);
                doc.set_caret(caret, anchor);
                let after = doc.caret_state();
                doc.record_command(&old, before, after);
                changed.push(path.clone());
            } else if path.is_file() {
                let old = fs::read_to_string(path)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                let Some(new) = crate::lsp::apply_text_edits(&old, edits) else {
                    return Err(format!("Invalid edit range for {}", path.display()));
                };
                if new != old {
                    write_atomically(path, new.as_bytes())
                        .map_err(|e| format!("{}: {e}", path.display()))?;
                }
            }
        }
        for path in changed {
            self.lsp_did_change(&path);
        }
        Ok(())
    }

    /// Open the rename dialog for the symbol at the caret.
    pub fn open_rename(&mut self) {
        self.rename_open = true;
        self.rename_query.clear();
        self.rename_focus = true;
    }

    /// Request the rename with the typed name and apply the workspace edit.
    pub fn apply_rename(&mut self) -> Result<(), String> {
        let edit = {
            let Some(client) = self.lsp.as_ref() else {
                return Ok(());
            };
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            if crate::lsp::language_id(&doc.path) != Some("kotlin") {
                return Ok(());
            }
            if self.rename_query.trim().is_empty() {
                return Err("Enter a new name.".to_string());
            }
            let (line, character) = crate::lsp::position_at(&doc.text, doc.caret);
            client.rename(&doc.path, line, character, self.rename_query.trim())?
        };
        self.rename_open = false;
        if let Some(edit) = edit {
            self.apply_workspace_edit(&edit)?;
        }
        Ok(())
    }

    /// Parameter info for the call at the caret (Ctrl+P).
    pub fn lsp_signature_at_caret(&mut self) -> Result<(), String> {
        let help = {
            let Some(client) = self.lsp.as_ref() else {
                return Ok(());
            };
            let Some(doc) = self.doc() else {
                return Ok(());
            };
            if crate::lsp::language_id(&doc.path) != Some("kotlin") {
                return Ok(());
            }
            let (line, character) = crate::lsp::position_at(&doc.text, doc.caret);
            client.signature_help(&doc.path, line, character)?
        };
        if help.is_none() {
            self.banner = Some(Banner::Info("No parameter info here.".to_string()));
        }
        self.signature_help = help;
        Ok(())
    }

    /// Open one of the candidates listed by the chooser.
    pub fn choose_declaration(&mut self, index: usize) {
        if let Some(declaration) = self.declaration_candidates.get(index).cloned() {
            self.open_declaration(&declaration);
        }
        self.declaration_candidates.clear();
        self.declaration_candidates_open = false;
    }

    fn open_declaration(&mut self, declaration: &crate::resources::Declaration) {
        self.open_at_line(&declaration.path, declaration.line);
        let start_col = declaration.name_start_col;
        let end_col = declaration.name_end_col;
        if let Some(doc) = self.tabs.iter_mut().find(|d| d.path == declaration.path) {
            let text = doc.text.clone();
            let start = offset_of(&text, declaration.line, start_col);
            let end = offset_of(&text, declaration.line, end_col);
            doc.set_caret(start, end);
            self.restore_editor = Some((declaration.path.clone(), start, end));
            self.cursor = (declaration.line, start_col);
            self.caret = None;
            self.goto = None;
            // Back should return to this declaration, not the start of the line.
            if let Some((path, offset)) = self.history.last_mut() {
                if path == &declaration.path {
                    *offset = start;
                }
            }
        }
    }

    // ------------------------------------------------------- new project

    pub fn start_new_project(&mut self) {
        self.new_project = Some(crate::newproject::NewProjectWizard::new());
        self.new_project_template = crate::newproject::TemplateKind::EmptyActivity;
        self.banner = None;
    }

    /// Leave the wizard without touching the filesystem.
    pub fn cancel_new_project(&mut self) {
        self.new_project = None;
    }

    /// Validate, generate, open the project, and show the starter activity.
    /// The caller starts sync so the window is never blocked by Gradle.
    /// Nothing is written when validation fails, and a generation failure
    /// leaves the wizard open with the error.
    pub fn finish_new_project(&mut self) -> Result<PathBuf, String> {
        let Some(wizard) = self.new_project.as_ref() else {
            return Err("The New Project wizard is not open.".into());
        };
        let spec = wizard.spec()?;
        let kind = self.new_project_template;
        crate::newproject::generate_with_template(&spec, kind)?;
        self.new_project = None;
        self.load_project(&spec.destination());

        let activity_name = match (kind, spec.language) {
            (
                crate::newproject::TemplateKind::ComposeActivity,
                crate::newproject::Language::Kotlin,
            ) => "MainActivity.kt",
            _ => "MainActivity.java",
        };
        let activity = spec
            .destination()
            .join("app/src/main/java")
            .join(spec.package_path())
            .join(activity_name);
        self.open_tab(&activity);
        self.banner = Some(Banner::Info(format!(
            "Created {} in {}",
            spec.app_name,
            spec.destination().display()
        )));
        Ok(spec.destination())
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
        // Discovery is explicit per project; never carry another project's
        // configurations into this one.
        self.configs.clear();
        self.selected_config = 0;
        self.use_custom = false;
        self.sync = SyncState::Never;
        self.sync_rx = None;
        // The previous project's language server (and its index) is dropped;
        // a new one starts lazily when the first Kotlin file opens.
        self.lsp = None;
        self.lsp_error = None;
        self.lsp_sent.clear();
        self.hover_text = None;
        self.references.clear();
        self.references_open = false;
        self.close_completion();
        self.code_actions.clear();
        self.code_actions_open = false;
        self.rename_open = false;
        self.signature_help = None;
        self.symbols_open = false;
        self.symbols_results.clear();
        self.bookmarks.clear();
        self.bookmarks_open = false;
        self.todos.clear();
        self.todos_scanned = false;
        self.local_history.clear();
        self.local_history_open = false;
        self.goto_line_open = false;
        self.convert_open = false;
        self.templates_open = false;
        self.emojis_open = false;
        self.line_filter_open = false;
        self.terminal = None;
        self.terminal_input.clear();
        self.find_action_open = false;
        self.recent_locations.clear();
        self.recent_locations_open = false;
        self.new_file_open = false;
        self.delete_file_open = false;
        self.rename_file_open = false;
        self.file_undo.clear();
        self.recovery_pending.clear();
        self.surround_open = false;
        self.intentions_open = false;
        self.intentions.clear();
        self.generate_open = false;
        self.generate_methods.clear();
        self.generate_methods_open = false;
        self.refactor_open = false;
        self.diff_view = None;
        self.symbol_index.clear();
        self.symbol_index_scanned = false;
        self.class_search_open = false;
        self.disk_stamps.clear();
        self.markdown_preview_open = false;
        self.settings_open = false;
        self.clipboard_open = false;
        self.device_files.clear();
        self.device_files_loaded = false;
        self.device_files_error = None;
        self.database_open = false;
        self.database_tables.clear();
        self.database_loading = false;
        self.database_error = None;
        self.database_rx = None;
        self.profiler_open = false;
        self.profiler_sample = ProfilerSample::default();
        self.profiler_error = None;
        self.profiler_updated = None;
        self.profiler_rx = None;
        self.gradle_tasks.clear();
        self.gradle_tasks_open = false;
        self.gradle_tasks_rx = None;
        self.git_files.clear();
        self.git_error = None;
        self.git_rx = None;
        self.git_log.clear();
        self.git_log_error = None;
        self.git_log_rx = None;
        self.git_log_selected = None;
        self.git_commit_files.clear();
        self.git_commit_error = None;
        self.git_commit_rx = None;
        self.resource_manager_open = false;
        self.resource_filter.clear();
        self.resources.clear();
        self.resource_unused.clear();
        self.resource_missing_translations.clear();
        self.resource_duplicates.clear();
        self.lint_issues.clear();
        self.lint_import_error = None;
        self.apk_entries.clear();
        self.apk_path = None;
        self.apk_analyzer_open = false;
        self.layout_mode = LayoutMode::Code;
        self.layout_editor = crate::layout_editor::EditorState::new();
        self.layout_attr_text.clear();
        self.layout_attr_padding.clear();
        self.layout_attr_orientation.clear();
        self.debug = crate::debugger::DebugSession::new();
        self.debug_error = None;
        self.debug_expression.clear();
        self.watches.clear();
        self.watch_results.clear();
        self.debug_pid = None;
        self.tabs.clear();
        self.active_tab = 0;
        self.android_cache = None;
        self.android_collapsed.clear();
        self.history.clear();
        self.history_index = None;
        self.restore_editor = None;
        self.cursor = (1, 1);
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
        // Snapshots from an unclean exit are offered, never applied silently.
        if let Some(root) = self.recovery_root.as_ref() {
            let recovery_dir = root.join(crate::recovery::project_key(dir));
            self.recovery_pending = crate::recovery::load_all(&recovery_dir);
            self.recovery_open = !self.recovery_pending.is_empty();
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
        self.update_history_position();
        match Document::open(path) {
            Ok(doc) => {
                let text = doc.text.clone();
                self.tabs.push(doc);
                self.active_tab = self.tabs.len() - 1;
                self.banner = None;
                self.cursor = (1, 1);
                self.restore_editor = Some((path.to_path_buf(), 0, 0));
                self.remember_tabs();
                self.record_history(path, 0);
                self.remember_recent_file(path);
                if let Some(stamp) = crate::filewatch::FileStamp::read(path) {
                    self.disk_stamps.insert(path.to_path_buf(), stamp);
                }
                self.lsp_did_open(path, &text);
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
        self.recent_locations.record(path, line);
        // An explicit jump always lands on the requested line, even if this tab
        // was last scrolled somewhere else.
        let offset = self
            .tabs
            .iter()
            .find(|doc| doc.path == path)
            .map(|doc| offset_of(&doc.text, line, 1))
            .unwrap_or(0);
        if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == path) {
            doc.set_caret(offset, offset);
        }
        self.restore_editor = Some((path.to_path_buf(), offset, offset));
        self.goto = None;
        self.caret = None;
        self.cursor = (line, 1);
        self.record_history(path, offset);
    }

    pub fn select_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.focus_tab(index);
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
        if changed {
            self.update_history_position();
        }
        self.active_tab = index;
        let path = self.tabs[index].path.clone();
        let caret = self.tabs[index].caret;
        let anchor = self.tabs[index].anchor;
        self.cursor = line_col_at(&self.tabs[index].text, caret);
        // Returning to a tab restores its own caret and selection.
        self.restore_editor = Some((path.clone(), caret, anchor));
        self.remember_recent_file(&path);
        if changed {
            self.record_history(&path, caret);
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
        // Remember it for Ctrl+Shift+T before dropping the buffer.
        let closed = self.tabs.get(index).map(|doc| (doc.path.clone(), doc.caret));
        if let Some((path, caret)) = closed {
            self.closed_tabs.record(&path, caret);
        }
        self.tabs.remove(index);
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len().saturating_sub(1);
        }
        let caret = self.tabs.get(self.active_tab).map(|d| d.caret).unwrap_or(0);
        if let Some(doc) = self.tabs.get(self.active_tab) {
            self.cursor = line_col_at(&doc.text, caret);
        } else {
            self.cursor = (1, 1);
        }
        self.remember_tabs();
    }

    /// Reopen the most recently closed tab and restore its caret
    /// (Ctrl+Shift+T).
    pub fn reopen_closed_tab(&mut self) -> Result<(), String> {
        let Some((path, caret)) = self.closed_tabs.pop() else {
            return Ok(());
        };
        self.request_file(&path);
        if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == path) {
            let caret = caret.min(doc.text.chars().count());
            doc.set_caret(caret, caret);
            self.restore_editor = Some((path, caret, caret));
        }
        Ok(())
    }

    pub fn resolve_pending(&mut self, choice: SwitchChoice) {
        let Some(pending) = self.pending.clone() else {
            return;
        };

        if choice == SwitchChoice::Cancel {
            self.pending = None;
            return;
        }

        if choice == SwitchChoice::Save {
            // A tab close saves that one buffer; leaving a project saves every
            // dirty buffer, so the prompt covers all of them.
            let targets: Vec<usize> = match &pending {
                PendingSwitch::CloseTab(path) => self
                    .tabs
                    .iter()
                    .position(|d| &d.path == path)
                    .into_iter()
                    .collect(),
                PendingSwitch::Project(_) | PendingSwitch::CloseProject => (0..self.tabs.len())
                    .filter(|index| self.tabs[*index].dirty())
                    .collect(),
            };
            for index in targets {
                if !self.tabs.get(index).is_some_and(|doc| doc.dirty()) {
                    continue;
                }
                let path = self.tabs[index].path.clone();
                match self.tabs[index].save() {
                    Ok(()) => {}
                    Err(SaveError::Conflict) => {
                        self.raise_save_conflict(&path);
                        self.banner = Some(Banner::Error(format!(
                            "{} changed on disk, so nothing was saved. Resolve the conflict first.",
                            display_name(&path)
                        )));
                        self.pending = None;
                        return;
                    }
                    Err(SaveError::Io(e)) => {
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
                if choice == SwitchChoice::Discard {
                    for doc in self.tabs.iter_mut() {
                        doc.revert();
                    }
                }
                self.load_project(&path);
            }
            PendingSwitch::CloseProject => {
                if choice == SwitchChoice::Discard {
                    for doc in self.tabs.iter_mut() {
                        doc.revert();
                    }
                }
                self.close_project();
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
        let Some(path) = self.doc().map(|d| d.path.clone()) else {
            return Ok(());
        };
        let Some(index) = self.tabs.iter().position(|d| d.path == path) else {
            return Ok(());
        };
        if !self.tabs[index].dirty() {
            return Ok(());
        }
        // Format on save is best-effort: a missing language server or an
        // invalid document must never block writing the file.
        if self.editor_settings.format_on_save {
            if let Err(message) = self.lsp_format_active() {
                self.banner = Some(Banner::Error(format!(
                    "Format on save failed: {message}"
                )));
            }
        }
        // Local History keeps the version that is about to be replaced.
        let previous = self.tabs[index].saved_text.clone();
        self.snapshot_history(&path, &previous);
        // Save actions clean the buffer before the bytes hit disk - but never
        // when the save is going to be refused: a failed save must leave the
        // buffer exactly as the user left it.
        let can_write = !matches!(
            self.tabs[index].ensure_unchanged_on_disk(),
            Err(SaveError::Conflict)
        );
        if can_write {
            let cleaned = crate::saveactions::apply(&self.tabs[index].text, &self.save_actions);
            if cleaned != self.tabs[index].text {
                let old = self.tabs[index].text.clone();
                let before = self.tabs[index].caret_state();
                self.tabs[index].text = cleaned;
                let (caret, anchor) = (self.tabs[index].caret, self.tabs[index].anchor);
                self.tabs[index].set_caret(caret, anchor);
                let after = self.tabs[index].caret_state();
                self.tabs[index].record_command(&old, before, after);
            }
        }
        // A folded editor is display-only, but expand the folds anyway before
        // writing so a placeholder line can never be saved to disk.
        self.expand_all_folds();
        match self.tabs[index].save() {
            Ok(()) => {
                self.invalidate_android_view();
                self.refresh_disk_stamp(&path);
                // The buffer is on disk now; a stale snapshot would offer to
                // restore an older text after the next crash.
                if let Some(recovery_dir) = self.project_recovery_dir() {
                    crate::recovery::discard(&recovery_dir, &path);
                }
                Ok(())
            }
            Err(SaveError::Conflict) => {
                self.raise_save_conflict(&path);
                Err(format!(
                    "{} changed on disk, so nothing was saved. Choose Overwrite disk, Reload from disk, or Cancel.",
                    display_name(&path)
                ))
            }
            Err(SaveError::Io(e)) => Err(format!("Save failed: {e}")),
        }
    }

    /// Re-read the active file from disk and reinterpret its bytes with
    /// `encoding`. The buffer is left dirty: the new text is a normal undoable
    /// change and nothing is written until the user saves.
    pub fn switch_encoding(
        &mut self,
        encoding: crate::encoding::Encoding,
    ) -> Result<(), String> {
        let Some(doc) = self.tabs.get_mut(self.active_tab) else {
            return Err("No file is open.".to_string());
        };
        if doc.dirty() {
            return Err(
                "Save or discard your changes before switching the encoding.".to_string(),
            );
        }
        let bytes = match fs::read(&doc.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!("{} no longer exists on disk.", doc.path.display()));
            }
            Err(error) => {
                return Err(format!("Could not read {}: {error}", doc.path.display()));
            }
        };
        let text = crate::encoding::reinterpret(&bytes, encoding);
        let before = doc.caret_state();
        let old = doc.text.clone();
        doc.text = text;
        let max = doc.text.chars().count();
        doc.caret = doc.caret.min(max);
        doc.anchor = doc.anchor.min(max);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
        doc.encoding = encoding;
        Ok(())
    }

    fn raise_save_conflict(&mut self, path: &Path) {
        self.save_conflict = Some(SaveConflict {
            path: path.to_path_buf(),
            file_name: display_name(path),
        });
    }

    /// Overwrite the disk version with the buffer after a conflict.
    pub fn overwrite_save_conflict(&mut self) -> Result<(), String> {
        let Some(conflict) = self.save_conflict.take() else {
            return Ok(());
        };
        let path = conflict.path.clone();
        // Keep the version on disk before it is overwritten.
        if let Some(doc) = self.tabs.iter().find(|d| d.path == conflict.path) {
            let previous = doc.saved_text.clone();
            self.snapshot_history(&conflict.path, &previous);
        }
        let Some(doc) = self.tabs.iter_mut().find(|d| d.path == conflict.path) else {
            return Ok(());
        };
        doc.overwrite_disk()
            .map_err(|e| format!("Could not overwrite {}: {e}", conflict.file_name))?;
        self.invalidate_android_view();
        self.refresh_disk_stamp(&path);
        Ok(())
    }

    /// Take the disk version into the buffer after a conflict.
    pub fn reload_save_conflict(&mut self) -> Result<(), String> {
        let Some(conflict) = self.save_conflict.take() else {
            return Ok(());
        };
        let path = conflict.path.clone();
        // Reload discards the buffer, so keep its unsaved text first.
        if let Some(doc) = self.tabs.iter().find(|d| d.path == conflict.path) {
            let pending = doc.text.clone();
            self.snapshot_history(&conflict.path, &pending);
        }
        let Some(doc) = self.tabs.iter_mut().find(|d| d.path == conflict.path) else {
            return Ok(());
        };
        doc.reload_from_disk()
            .map_err(|e| format!("Could not reload {}: {e}", conflict.file_name))?;
        self.invalidate_android_view();
        self.refresh_disk_stamp(&path);
        Ok(())
    }

    /// Leave the buffer dirty and the disk untouched.
    pub fn cancel_save_conflict(&mut self) {
        self.save_conflict = None;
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

        for index in 0..self.tabs.len() {
            if !self.tabs[index].dirty() {
                continue;
            }
            let path = self.tabs[index].path.clone();
            match self.tabs[index].save() {
                Ok(()) => self.invalidate_android_view(),
                Err(SaveError::Conflict) => {
                    self.raise_save_conflict(&path);
                    return Err(format!(
                        "{} changed on disk, so Run did not start. Resolve the save conflict first.",
                        display_name(&path)
                    ));
                }
                Err(SaveError::Io(e)) => {
                    return Err(format!(
                        "Save failed for {}, so Run did not start: {e}",
                        display_name(&path)
                    ));
                }
            }
        }

        let module_dir = self.module_dir();
        match Run::start(
            &self.cli,
            &project,
            &task,
            module_dir.as_deref(),
            self.selected_device.as_deref(),
        ) {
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
        // Snapshot unsaved buffers on a timer; cheap enough to check per frame.
        if self.last_autosave.elapsed() >= std::time::Duration::from_secs(30) {
            self.last_autosave = std::time::Instant::now();
            self.autosave_recovery();
        }
        if let Some(run) = self.run.as_mut() {
            run.poll();
        }
        self.poll_find_in_files();
        self.poll_database();
        self.poll_profiler();
        // The Profiler refreshes itself while its window is open.
        if self.profiler_open
            && self.profiler_last.elapsed() >= std::time::Duration::from_secs(2)
        {
            self.profiler_last = std::time::Instant::now();
            self.refresh_profiler();
        }
        if let Some(terminal) = self.terminal.as_mut() {
            terminal.poll(200);
        }
        // Gradle task list and git status arrive from worker threads.
        let gradle = self.gradle_tasks_rx.as_ref().map(|rx| rx.try_recv());
        match gradle {
            Some(Ok(Ok(tasks))) => {
                self.gradle_tasks = tasks;
                self.gradle_tasks_rx = None;
            }
            Some(Ok(Err(message))) => {
                self.banner = Some(Banner::Error(message));
                self.gradle_tasks_rx = None;
            }
            Some(Err(TryRecvError::Disconnected)) => self.gradle_tasks_rx = None,
            _ => {}
        }
        let git = self.git_rx.as_ref().map(|rx| rx.try_recv());
        match git {
            Some(Ok(Ok(files))) => {
                self.git_files = files;
                self.git_rx = None;
            }
            Some(Ok(Err(message))) => {
                self.git_error = Some(message);
                self.git_rx = None;
            }
            Some(Err(TryRecvError::Disconnected)) => self.git_rx = None,
            _ => {}
        }
        let git_log = self.git_log_rx.as_ref().map(|rx| rx.try_recv());
        match git_log {
            Some(Ok(Ok(commits))) => {
                self.git_log_rx = None;
                self.install_git_log(commits);
            }
            Some(Ok(Err(message))) => {
                self.git_log_rx = None;
                self.install_git_log_error(message);
            }
            Some(Err(TryRecvError::Disconnected)) => self.git_log_rx = None,
            _ => {}
        }
        let git_commit = self.git_commit_rx.as_ref().map(|rx| rx.try_recv());
        match git_commit {
            Some(Ok(Ok(changes))) => {
                self.git_commit_rx = None;
                self.install_git_commit_files(changes);
            }
            Some(Ok(Err(message))) => {
                self.git_commit_rx = None;
                self.git_commit_error = Some(message);
            }
            Some(Err(TryRecvError::Disconnected)) => self.git_commit_rx = None,
            _ => {}
        }
        let blame = self.blame_rx.as_ref().map(|rx| rx.try_recv());
        match blame {
            Some(Ok(Ok(text))) => {
                self.blame_lines = crate::gitblame::parse_porcelain(&text);
                self.blame_rx = None;
            }
            Some(Ok(Err(message))) => {
                self.banner = Some(Banner::Error(message));
                self.blame_rx = None;
            }
            Some(Err(TryRecvError::Disconnected)) => self.blame_rx = None,
            _ => {}
        }

        // Advance IDE-launched emulators from their process and adb state.
        let online: Vec<String> = self
            .device_infos
            .iter()
            .filter(|device| device.state == crate::devices::DeviceState::Online)
            .map(|device| device.serial.clone())
            .collect();
        let serial_map: Vec<(String, String)> = self
            .device_infos
            .iter()
            .filter_map(|device| Some((device.serial.clone(), device.avd.clone()?)))
            .collect();
        for (launch, child) in self.emulator_processes.iter_mut() {
            if let Ok(Some(status)) = child.try_wait() {
                launch.apply(crate::emulator::EmulatorEvent::ProcessExited(
                    status.code().unwrap_or(-1),
                ));
                continue;
            }
            if launch.serial.is_none() {
                if let Some((serial, _)) = serial_map.iter().find(|(_, avd)| avd == &launch.avd) {
                    launch.apply(crate::emulator::EmulatorEvent::AdbAppeared(serial.clone()));
                }
            }
            if launch.state == crate::emulator::EmulatorState::WaitingForAdb {
                if let Some(serial) = launch.serial.clone() {
                    if online.contains(&serial) {
                        launch.apply(crate::emulator::EmulatorEvent::AdbAppeared(serial));
                    }
                }
            }
        }
        // Confirm Android finished booting before calling an emulator ready.
        let boot_due = self
            .emulator_checked
            .map(|at| at.elapsed() > std::time::Duration::from_secs(1))
            .unwrap_or(true);
        let booting: Vec<String> = self
            .emulator_processes
            .iter()
            .filter(|(launch, _)| launch.state == crate::emulator::EmulatorState::Booting)
            .filter_map(|(launch, _)| launch.serial.clone())
            .collect();
        if boot_due && !booting.is_empty() {
            self.emulator_checked = Some(std::time::Instant::now());
            if let Ok(adb) = crate::adb::locate(None) {
                let booted: Vec<String> = booting
                    .into_iter()
                    .filter(|serial| {
                        crate::adb::shell(&adb, serial, "getprop sys.boot_completed")
                            .map(|output| crate::emulator::boot_completed(&output))
                            .unwrap_or(false)
                    })
                    .collect();
                for (launch, _) in self.emulator_processes.iter_mut() {
                    if launch
                        .serial
                        .as_ref()
                        .map(|serial| booted.contains(serial))
                        .unwrap_or(false)
                    {
                        launch.apply(crate::emulator::EmulatorEvent::BootCompleted);
                    }
                }
            }
        }

        // Mirror processes: detect early exits and mark live ones Running.
        for (session, child) in self.mirror_processes.iter_mut() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    session.state = if status.success() {
                        crate::mirror::MirrorState::Stopped
                    } else {
                        crate::mirror::MirrorState::Failed
                    };
                }
                Ok(None) if matches!(&session.state, crate::mirror::MirrorState::Starting) => {
                    session.state = crate::mirror::MirrorState::Running;
                }
                _ => {}
            }
        }
        // The embedded mirror decodes in its own thread; take the newest frame.
        if let Some(stream) = self.mirror_stream.as_ref() {
            if let Some(frame) = stream.take_frame() {
                self.mirror_frame = Some(frame);
                self.mirror_generation += 1;
            }
        }
        // Outside edits: reload clean tabs, warn about dirty ones.
        let mut outside_changes: Vec<(PathBuf, bool)> = Vec::new();
        for doc in &self.tabs {
            let Some(stamp) = self.disk_stamps.get(&doc.path) else {
                continue;
            };
            if matches!(
                crate::filewatch::compare(stamp, &doc.path),
                crate::filewatch::DiskChange::Changed
            ) {
                outside_changes.push((doc.path.clone(), doc.dirty()));
            }
        }
        for (path, dirty) in outside_changes {
            if dirty {
                self.banner = Some(Banner::Info(format!(
                    "{} changed on disk; saving will ask before overwriting.",
                    display_name(&path)
                )));
            } else if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == path) {
                let _ = doc.reload_from_disk();
            }
            self.refresh_disk_stamp(&path);
        }
        let exited = self
            .lsp
            .as_mut()
            .map(|client| !client.is_running())
            .unwrap_or(false);
        if exited {
            self.lsp = None;
            self.lsp_error = Some("Kotlin LSP exited".to_string());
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
        // A new stream starts a new tag/pid history; never compare against the
        // previous session's last pids.
        self.logcat_pids.clear();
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
        self.logcat_pids.clear();
    }

    /// Clear the logcat transcript, its error and the restart-detection state.
    pub fn clear_logcat(&mut self) {
        self.logcat_log.clear();
        self.logcat_error = None;
        self.logcat_pids.clear();
    }

    // ---------------------------------------------------- database inspector

    pub fn open_database_inspector(&mut self) {
        self.database_open = true;
        self.database_error = None;
    }

    /// Pull the database named by the dialog fields and parse it, off the UI
    /// thread. Reads through `run-as`, so the app must be debuggable.
    pub fn load_app_database(&mut self) {
        let package = self.database_package.trim().to_string();
        let file = self.database_file.trim().to_string();
        if package.is_empty() || file.is_empty() {
            self.database_error = Some("Enter a package and a database file name.".to_string());
            return;
        }
        let Some(serial) = self.selected_device.clone() else {
            self.database_error = Some("No device selected.".to_string());
            return;
        };
        let device_path = format!("/data/data/{package}/databases/{file}");
        self.database_loading = true;
        self.database_error = None;
        let (tx, rx) = channel();
        thread::spawn(move || {
            let result = crate::adb::locate(None)
                .and_then(|adb| crate::adb::read_app_file(&adb, &serial, &package, &device_path))
                .and_then(|bytes| {
                    crate::sqlitefile::parse(&bytes).map(|database| database.tables)
                });
            let _ = tx.send(result);
        });
        self.database_rx = Some(rx);
    }

    /// Install a finished database read, or its error.
    pub fn poll_database(&mut self) {
        let Some(rx) = self.database_rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(tables)) => {
                self.database_tables = tables;
                self.database_selected = 0;
                self.database_loading = false;
                self.database_rx = None;
            }
            Ok(Err(message)) => {
                self.database_error = Some(message);
                self.database_loading = false;
                self.database_rx = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.database_error = Some("The database worker stopped.".to_string());
                self.database_loading = false;
                self.database_rx = None;
            }
        }
    }

    // ---------------------------------------------------------- find action

    /// Find Action palette entries that can run right now, in menu order.
    ///
    /// Labels are what the user searches; ids are stable so recency survives
    /// rebuilding the list. The recovery entry only exists while there are
    /// recovered buffers to review.
    pub fn find_action_commands(&self) -> Vec<crate::commandpalette::Command> {
        let command = |id: &str, label: &str| crate::commandpalette::Command {
            id: id.to_string(),
            label: label.to_string(),
        };
        let mut commands = vec![
            command("open-project", "Open Project"),
            command("new-file", "New File"),
            command("rename-file", "Rename File"),
            command("settings", "Settings"),
            command("keymap", "Keymap"),
            command("database-inspector", "Database Inspector"),
            command("profiler", "Profiler"),
            command("resource-manager", "Resource Manager"),
            command("git-log", "Git Log Graph"),
            command("find-in-files", "Find in Files"),
            command("optimize-imports", "Optimize Imports"),
            command("toggle-comment", "Toggle Comment"),
            command("format", "Format Code"),
            command("expand-all-folds", "Expand All Folds"),
            command("generate", "Generate Code"),
            command("extract-variable", "Extract Variable"),
            command("extract-method", "Extract Method"),
            command("inline", "Inline"),
            command("change-signature", "Change Signature"),
            command("structural-search", "Structural Search"),
            command("inspect-file", "Inspect Active File"),
            command("test-results", "Test Results"),
        ];
        if !self.recovery_pending.is_empty() {
            commands.push(command("recovery", "Recovery Dialog"));
        }
        commands
    }

    /// Run the Find Action entry with `id` through the matching Studio method.
    ///
    /// Open Project is the one entry that needs the window: it returns
    /// [`FindActionOutcome::PickProject`] so the caller can show the folder
    /// picker and then call [`Studio::request_project`].
    pub fn run_find_action(&mut self, id: &str) -> FindActionOutcome {
        match id {
            "open-project" => return FindActionOutcome::PickProject,
            "new-file" => self.open_new_file(),
            "rename-file" => self.open_rename_file(),
            "settings" => self.open_settings(),
            "keymap" => self.open_keymap(),
            "database-inspector" => self.open_database_inspector(),
            "profiler" => self.open_profiler(),
            "resource-manager" => self.open_resource_manager(),
            "git-log" => {
                self.show_build = true;
                self.build_tab = BuildTab::GitLog;
                self.refresh_git_log();
            }
            "find-in-files" => self.open_find_in_files(),
            "optimize-imports" => self.optimize_imports_active(),
            "toggle-comment" => self.toggle_comment(),
            "format" => {
                if let Err(message) = self.lsp_format_active() {
                    self.banner = Some(Banner::Error(message));
                }
            }
            "expand-all-folds" => self.expand_all_folds(),
            "generate" => self.open_generate(),
            "extract-variable" => self.open_refactor(RefactorKind::ExtractVariable),
            "extract-method" => self.open_refactor(RefactorKind::ExtractMethod),
            "inline" => {
                if let Err(message) = self.inline_at_caret() {
                    self.banner = Some(Banner::Error(message));
                }
            }
            "change-signature" => {
                if let Err(message) = self.open_change_signature() {
                    self.banner = Some(Banner::Error(message));
                }
            }
            "structural-search" => self.open_struct_search(),
            "inspect-file" => {
                self.reinspect();
                self.show_build = true;
                self.build_tab = BuildTab::Problems;
            }
            "test-results" => {
                self.show_build = true;
                self.build_tab = BuildTab::Tests;
            }
            "recovery" => self.recovery_open = true,
            _ => return FindActionOutcome::Unknown,
        }
        FindActionOutcome::Done
    }

    // -------------------------------------------------------------- profiler

    pub fn open_profiler(&mut self) {
        self.profiler_open = true;
        self.profiler_error = None;
        self.refresh_profiler();
    }

    /// Collect CPU, memory and frame data for the selected device, off the UI
    /// thread. One refresh at a time; the window polls while it is open.
    pub fn refresh_profiler(&mut self) {
        if self.profiler_rx.is_some() {
            return;
        }
        let Some(serial) = self.selected_device.clone() else {
            self.profiler_error = Some("No device selected.".to_string());
            return;
        };
        let package = self.profiler_package.trim().to_string();
        let (tx, rx) = channel();
        thread::spawn(move || {
            let result = (|| -> Result<ProfilerSample, String> {
                let adb = crate::adb::locate(None)?;
                let cpu_text = crate::adb::shell(&adb, &serial, "dumpsys cpuinfo")?;
                let cpu = crate::profilerdata::parse_cpuinfo(&cpu_text);
                let memory = if package.is_empty() {
                    None
                } else {
                    crate::adb::shell(&adb, &serial, &format!("dumpsys meminfo {package}"))
                        .ok()
                        .and_then(|text| crate::profilerdata::parse_meminfo(&text))
                };
                let frames = if package.is_empty() {
                    Vec::new()
                } else {
                    crate::adb::shell(
                        &adb,
                        &serial,
                        &format!("dumpsys gfxinfo {package} framestats"),
                    )
                    .map(|text| crate::profilerdata::parse_framestats(&text))
                    .unwrap_or_default()
                };
                // Network is device-wide rather than per package, so it is
                // collected even when no package is entered.
                let interfaces = crate::adb::shell(&adb, &serial, "cat /proc/net/dev")
                    .map(|text| crate::netstats::parse_proc_net_dev(&text))
                    .unwrap_or_default();
                let network = crate::adb::shell(&adb, &serial, "dumpsys netstats detail")
                    .map(|text| crate::netstats::parse_netstats(&text))
                    .unwrap_or_default();
                Ok(ProfilerSample {
                    cpu,
                    memory,
                    frames,
                    interfaces,
                    network,
                })
            })();
            let _ = tx.send(result);
        });
        self.profiler_rx = Some(rx);
    }

    /// Install a finished profiler refresh, or its error.
    pub fn poll_profiler(&mut self) {
        let Some(rx) = self.profiler_rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(sample)) => {
                self.profiler_sample = sample;
                self.profiler_error = None;
                self.profiler_updated = Some(std::time::Instant::now());
                self.profiler_rx = None;
            }
            Ok(Err(message)) => {
                self.profiler_error = Some(message);
                self.profiler_rx = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.profiler_error = Some("The profiler worker stopped.".to_string());
                self.profiler_rx = None;
            }
        }
    }

    /// True while a logcat stream is attached, so the window keeps repainting
    /// and new lines appear without waiting for the next input event.
    pub fn logcat_running(&self) -> bool {
        self.logcat.is_some()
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
            self.push_logcat_line(line);
        }
        // Keep the stream until its queued tail has been read.
        if exited && drained {
            self.logcat = None;
            self.logcat_error = Some(format!("logcat on {serial} ended"));
        }
    }

    /// Whether a logcat line passes the priority, text, tag and PID filters.
    pub fn logcat_visible(&self, line: &str) -> bool {
        if let Some(level) = crate::adb::LogLevel::of_line(line) {
            if level < self.logcat_level {
                return false;
            }
        }
        let parsed = crate::logcatfilter::parse_threadtime(line);
        let message = parsed
            .as_ref()
            .map(|record| record.message.as_str())
            .unwrap_or(line);
        if !logcat_text_matches(&self.logcat_filter, line, message) {
            return false;
        }
        let tag = self.logcat_tag.trim().to_lowercase();
        let pid = self.logcat_pid.trim();
        if tag.is_empty() && pid.is_empty() {
            return true;
        }
        match parsed {
            Some(parsed) => {
                (tag.is_empty() || parsed.tag.to_lowercase().contains(&tag))
                    && (pid.is_empty() || parsed.pid.to_string() == pid)
            }
            // A stack-trace continuation has no tag or PID to test; the text
            // filter above already decided whether it is relevant.
            None => true,
        }
    }

    /// Append one logcat line, inserting a separator first when the parsed pid
    /// of its tag stream changed - that is a process restart, not new output.
    fn push_logcat_line(&mut self, line: String) {
        if let Some(parsed) = crate::logcatfilter::parse_threadtime(&line) {
            if let Some(&pid) = self.logcat_pids.get(&parsed.tag) {
                if pid != parsed.pid {
                    self.logcat_log
                        .push(format!("--- process restarted (pid {}) ---", parsed.pid));
                }
            }
            self.logcat_pids.insert(parsed.tag, parsed.pid);
        }
        self.logcat_log.push(line);
    }

    /// Close Project with the same Save / Discard / Cancel prompt as AS.
    pub fn request_close_project(&mut self) {
        if self.project.is_none() {
            return;
        }
        if self.tabs.iter().any(Document::dirty) {
            self.pending = Some(PendingSwitch::CloseProject);
        } else {
            self.close_project();
        }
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
        self.find_action_open = false;
        self.configs.clear();
        self.selected_config = 0;
        self.use_custom = false;
        self.sync = SyncState::Never;
        self.sync_rx = None;
        self.find = FindState::default();
        self.find_in_files = crate::findinfiles::FindInFilesState::default();
        self.find_in_files_generation = 0;
        self.find_in_files_rx = None;
        self.caret = None;
        self.goto = None;
        self.structure_cache.clear();
        self.structure_key = None;
        self.file_structure_open = false;
        self.recent_files_open = false;
        self.history.clear();
        self.history_index = None;
        self.restore_editor = None;
        self.cursor = (1, 1);
    }

    // ------------------------------------------------------------- history

    /// Record a destination as a character offset into that file, so Back can
    /// return to the caret instead of the top of the file.
    fn record_history(&mut self, path: &Path, offset: usize) {
        let entry = (path.to_path_buf(), offset);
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

    /// Keep the current history entry pointing at the caret the developer is
    /// leaving, so Back returns to the exact line rather than where the file
    /// was first opened.
    fn update_history_position(&mut self) {
        let Some(index) = self.history_index else {
            return;
        };
        let Some(doc) = self.tabs.get(self.active_tab) else {
            return;
        };
        let caret = doc.caret;
        let path = doc.path.clone();
        if let Some(entry) = self.history.get_mut(index) {
            if entry.0 == path {
                entry.1 = caret;
            }
        }
    }

    /// Open a file at a character offset without creating a new history entry.
    fn reveal_without_history(&mut self, path: &Path, offset: usize) {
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
        let offset = self
            .tabs
            .get(self.active_tab)
            .map(|doc| offset.min(doc.text.chars().count()))
            .unwrap_or(0);
        if let Some(doc) = self.tabs.get_mut(self.active_tab) {
            doc.set_caret(offset, offset);
            self.cursor = line_col_at(&doc.text, offset);
        }
        self.restore_editor = Some((path.to_path_buf(), offset, offset));
        self.goto = None;
        self.caret = None;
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
        self.update_history_position();
        self.history_index = Some(index - 1);
        let (path, offset) = self.history[index - 1].clone();
        self.reveal_without_history(&path, offset);
        true
    }

    pub fn nav_forward(&mut self) -> bool {
        let Some(index) = self.history_index else {
            return false;
        };
        if index + 1 >= self.history.len() {
            return false;
        }
        self.update_history_position();
        self.history_index = Some(index + 1);
        let (path, offset) = self.history[index + 1].clone();
        self.reveal_without_history(&path, offset);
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
        self.find.replace_open = false;
        self.find.replace_focus = false;
    }

    /// Open the find bar with the replace row (Ctrl+R).
    pub fn open_replace(&mut self) {
        self.find.open = true;
        self.find.replace_open = true;
        self.find.replace_focus = true;
        self.refresh_find();
    }

    /// Replace the active match, then move to the next one.
    pub fn replace_active(&mut self) -> bool {
        let (old, target, replacement, path) = {
            let Some(doc) = self.doc() else {
                return false;
            };
            let Some(&offset) = self.find.matches.get(self.find.active) else {
                return false;
            };
            let text = doc.text.clone();
            let length = if self.find.regex {
                crate::regexlite::find_all(&self.find.query, &text, !self.find.case_sensitive)
                    .ok()
                    .and_then(|hits| hits.into_iter().find(|hit| hit.start == offset))
                    .map(|hit| hit.end - hit.start)
                    .unwrap_or(0)
            } else {
                self.find.query.chars().count()
            };
            if length == 0 {
                return false;
            }
            (
                text,
                crate::replace::Match {
                    start: offset,
                    end: offset + length,
                },
                self.find.replace.clone(),
                doc.path.clone(),
            )
        };
        let new = crate::replace::replace_one(&old, &target, &replacement);
        if new == old {
            return false;
        }
        if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == path) {
            let before = doc.caret_state();
            doc.text = new;
            doc.record_command(&old, before, before);
        }
        self.refresh_find();
        self.lsp_did_change(&path);
        self.find_step(false);
        true
    }

    /// Replace every match in the active buffer as one undo step. Returns how
    /// many replacements happened.
    pub fn replace_all_active(&mut self) -> usize {
        let (old, new, count, path) = {
            let Some(doc) = self.doc() else {
                return 0;
            };
            let old = doc.text.clone();
            let path = doc.path.clone();
            if self.find.regex {
                let hits = match crate::regexlite::find_all(
                    &self.find.query,
                    &old,
                    !self.find.case_sensitive,
                ) {
                    Ok(hits) => hits,
                    Err(message) => {
                        self.banner = Some(Banner::Error(message));
                        return 0;
                    }
                };
                if hits.is_empty() {
                    return 0;
                }
                let mut chars: Vec<char> = old.chars().collect();
                for hit in hits.iter().rev() {
                    chars.splice(hit.start..hit.end, self.find.replace.chars());
                }
                (old, chars.into_iter().collect::<String>(), hits.len(), path)
            } else {
                let (new, count) = crate::replace::replace_all(
                    &old,
                    &self.find.query,
                    &self.find.replace,
                    self.find.case_sensitive,
                );
                (old, new, count, path)
            }
        };
        if count == 0 || new == old {
            return 0;
        }
        if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == path) {
            let before = doc.caret_state();
            doc.text = new;
            doc.record_command(&old, before, before);
        }
        self.refresh_find();
        self.lsp_did_change(&path);
        count
    }

    /// Recompute matches for the active buffer, keeping the current match when
    /// it still exists.
    pub fn refresh_find(&mut self) {
        let case_sensitive = self.find.case_sensitive;
        let regex = self.find.regex;
        let matches = match self.doc() {
            Some(doc) => {
                if regex {
                    // An invalid pattern simply has no matches; the find bar
                    // stays usable while the user is still typing it.
                    crate::regexlite::find_all(&self.find.query, &doc.text, !case_sensitive)
                        .map(|hits| hits.into_iter().map(|hit| hit.start).collect())
                        .unwrap_or_default()
                } else {
                    find_all(&doc.text, &self.find.query, case_sensitive)
                }
            }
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
        // A search that actually ran is worth recalling later.
        self.find.history.push(&self.find.query);
        self.find.history_index = 0;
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

    // ------------------------------------------------------- find in files

    /// Open the project-wide search dialog and search the current query.
    pub fn open_find_in_files(&mut self) {
        self.find_in_files.open = true;
        self.find_in_files.focus = true;
        self.start_find_in_files();
    }

    /// Open the dialog with a prefilled query (used by `--find` for a
    /// reproducible screenshot of the results view).
    pub fn open_find_in_files_with(&mut self, query: &str) {
        self.find_in_files.query = query.to_string();
        self.find_in_files.open = true;
        self.find_in_files.focus = true;
        self.start_find_in_files();
    }

    pub fn close_find_in_files(&mut self) {
        self.find_in_files.open = false;
        self.find_in_files.focus = false;
        self.find_in_files_generation += 1;
        self.find_in_files_rx = None;
        self.find_in_files.searching = false;
    }

    /// Start a scan for the current query. Every query gets a new generation,
    /// and its receiver replaces the previous one, so an older scan can never
    /// install results over a newer query.
    pub fn start_find_in_files(&mut self) {
        let Some(root) = self.project.clone() else {
            return;
        };
        self.find_in_files.replace_preview.clear();
        self.find_in_files_generation += 1;
        let generation = self.find_in_files_generation;
        self.find_in_files_rx = None;
        self.find_in_files.error = None;
        let query = self.find_in_files.query.clone();
        let case_sensitive = self.find_in_files.case_sensitive;
        if query.is_empty() {
            self.find_in_files.searching = false;
            self.find_in_files.results.clear();
            self.find_in_files.selected = 0;
            self.find_in_files.truncated = false;
            return;
        }
        let buffers: Vec<(PathBuf, String)> = self
            .tabs
            .iter()
            .map(|doc| (doc.path.clone(), doc.text.clone()))
            .collect();
        self.find_in_files.searching = true;
        let (tx, rx) = channel();
        thread::spawn(move || {
            let (files, truncated) = crate::findinfiles::search_project(
                &root,
                &buffers,
                &query,
                case_sensitive,
            );
            let _ = tx.send(crate::findinfiles::SearchOutcome {
                generation,
                query,
                case_sensitive,
                files,
                truncated,
            });
        });
        self.find_in_files_rx = Some(rx);
    }

    /// Install a finished scan only when it still belongs to the query in the
    /// field. Results arriving late are dropped silently.
    pub fn poll_find_in_files(&mut self) {
        let Some(rx) = self.find_in_files_rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(outcome) => {
                self.apply_find_outcome(outcome);
                self.find_in_files_rx = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.find_in_files_rx = None;
                if self.find_in_files.searching {
                    self.find_in_files.error = Some("The search worker stopped.".into());
                    self.find_in_files.searching = false;
                }
            }
        }
    }

    fn apply_find_outcome(&mut self, outcome: crate::findinfiles::SearchOutcome) {
        if outcome.generation != self.find_in_files_generation
            || outcome.query != self.find_in_files.query
            || outcome.case_sensitive != self.find_in_files.case_sensitive
        {
            return;
        }
        // File masks filter the finished scan; the walker has already skipped
        // generated directories.
        let masks = crate::filemask::parse(&self.find_in_files.masks);
        let mut files = outcome.files;
        files.retain(|file| crate::filemask::accepts(&masks, &file.path.to_string_lossy()));
        self.find_in_files.results = files;
        self.find_in_files.truncated = outcome.truncated;
        self.find_in_files.selected = 0;
        self.find_in_files.searching = false;
    }

    pub fn step_find_in_files(&mut self, delta: isize) {
        self.find_in_files.step(delta);
    }

    /// Build the per-file preview for Replace All in Files from the current
    /// results. Open buffers are used, so unsaved edits are included.
    pub fn preview_replace_in_files(&mut self) {
        let query = self.find_in_files.query.clone();
        let replacement = self.find_in_files.replace_with.clone();
        let case_sensitive = self.find_in_files.case_sensitive;
        self.find_in_files.replace_preview.clear();
        if query.is_empty() {
            return;
        }
        let mut preview = Vec::new();
        for file in &self.find_in_files.results {
            let text = self
                .tabs
                .iter()
                .find(|doc| doc.path == file.path)
                .map(|doc| doc.text.clone())
                .or_else(|| fs::read_to_string(&file.path).ok());
            let Some(text) = text else {
                continue;
            };
            if let Some(entry) = crate::findinfiles::preview_replace(
                &file.path,
                file.relative.clone(),
                &text,
                &query,
                &replacement,
                case_sensitive,
            ) {
                preview.push(entry);
            }
        }
        self.find_in_files.replace_preview = preview;
    }

    /// Apply the previewed replacement to every file, saving open buffers
    /// through the normal save path (encoding-aware, undoable). Re-runs the
    /// search afterwards because the results are stale. Returns the number of
    /// occurrences written.
    pub fn apply_replace_in_files(&mut self) -> Result<usize, String> {
        let entries = std::mem::take(&mut self.find_in_files.replace_preview);
        let query = self.find_in_files.query.clone();
        let replacement = self.find_in_files.replace_with.clone();
        let case_sensitive = self.find_in_files.case_sensitive;
        let mut total = 0;
        let mut errors: Vec<String> = Vec::new();
        for entry in entries {
            if let Some(index) = self.tabs.iter().position(|doc| doc.path == entry.path) {
                let old = self.tabs[index].text.clone();
                let (new_text, count) = crate::findinfiles::replace_all(
                    &old,
                    &query,
                    &replacement,
                    case_sensitive,
                );
                if count == 0 {
                    continue;
                }
                let before = self.tabs[index].caret_state();
                self.tabs[index].text = new_text;
                let (caret, anchor) = (self.tabs[index].caret, self.tabs[index].anchor);
                self.tabs[index].set_caret(caret, anchor);
                let after = self.tabs[index].caret_state();
                self.tabs[index].record_command(&old, before, after);
                match self.tabs[index].save() {
                    Ok(()) => {
                        total += count;
                        self.refresh_disk_stamp(&entry.path);
                    }
                    Err(error) => errors.push(format!("{}: {error}", entry.relative)),
                }
            } else {
                let Ok(old) = fs::read_to_string(&entry.path) else {
                    errors.push(format!("{}: unreadable", entry.relative));
                    continue;
                };
                let (new_text, count) =
                    crate::findinfiles::replace_all(&old, &query, &replacement, case_sensitive);
                if count == 0 {
                    continue;
                }
                match fs::write(&entry.path, new_text) {
                    Ok(()) => total += count,
                    Err(error) => errors.push(format!("{}: {error}", entry.relative)),
                }
            }
        }
        self.start_find_in_files();
        if errors.is_empty() {
            Ok(total)
        } else {
            Err(errors.join("; "))
        }
    }

    pub fn open_find_in_files_selected(&mut self) -> Result<(), String> {
        let index = self.find_in_files.selected;
        self.open_find_in_files_hit(index)
    }

    /// Open a result and select exactly the matched text at its character
    /// offsets. Back returns to the caret the developer left.
    pub fn open_find_in_files_hit(&mut self, index: usize) -> Result<(), String> {
        let Some((path, line, column, length)) = self.find_in_files.hit_at(index) else {
            return Err("No search result selected.".into());
        };
        let previous = self.doc().map(|doc| (doc.path.clone(), doc.caret));
        self.find_in_files.open = false;
        self.find_in_files.focus = false;
        self.find_in_files_generation += 1;
        self.find_in_files_rx = None;
        self.find_in_files.searching = false;

        self.update_history_position();
        self.open_tab(&path);
        let (start, end, position) = {
            let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == path) else {
                return Err(format!("Could not open {}", path.display()));
            };
            let start = offset_of(&doc.text, line, column);
            let end = (start + length).min(doc.text.chars().count());
            doc.set_caret(end, start);
            (start, end, line_col_at(&doc.text, start))
        };
        self.cursor = position;
        self.restore_editor = Some((path.clone(), end, start));
        self.caret = None;
        self.goto = None;

        if previous.as_ref().map(|(p, _)| p) == Some(&path) {
            // A jump inside the same file must not be merged into the old
            // history entry, or Back would land on the destination again.
            if let Some((_, before)) = previous {
                let old = (path.clone(), before);
                if self.history.last() != Some(&old) {
                    self.history.truncate(
                        self.history_index.map(|i| i + 1).unwrap_or(self.history.len()),
                    );
                    self.history.push(old);
                }
            }
            self.history.push((path.clone(), start));
            if self.history.len() > 100 {
                self.history.remove(0);
            }
            self.history_index = Some(self.history.len() - 1);
        } else {
            self.record_history(&path, start);
        }
        Ok(())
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
        let Some(before) = self.doc().map(Document::caret_state) else {
            return;
        };
        let old_text = self.doc().map(|d| d.text.clone()).unwrap_or_default();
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
        let new_cursor = (line + 1, column.min(width));
        let offset = offset_of(&doc.text, new_cursor.0, new_cursor.1);
        doc.set_caret(offset, offset);
        let after = doc.caret_state();
        doc.record_command(&old_text, before, after);
        self.cursor = new_cursor;
        self.caret = None;
        self.goto = None;
    }

    /// `Ctrl+Y`: remove the caret's whole line.
    pub fn delete_line(&mut self) {
        let (line, column) = self.cursor;
        let Some(before) = self.doc().map(Document::caret_state) else {
            return;
        };
        let old_text = self.doc().map(|d| d.text.clone()).unwrap_or_default();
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
        let new_cursor = (new_line, column.min(width));
        let offset = offset_of(&doc.text, new_cursor.0, new_cursor.1);
        doc.set_caret(offset, offset);
        let after = doc.caret_state();
        doc.record_command(&old_text, before, after);
        self.cursor = new_cursor;
        self.caret = None;
        self.goto = None;
    }

    /// `Alt+Shift+Up/Down`: swap the caret's line with its neighbour.
    pub fn move_line(&mut self, down: bool) {
        let (line, column) = self.cursor;
        let Some(before) = self.doc().map(Document::caret_state) else {
            return;
        };
        let old_text = self.doc().map(|d| d.text.clone()).unwrap_or_default();
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let new_cursor;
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
            new_cursor = (line + 1, column);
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
            new_cursor = (line - 1, column);
        }
        let offset = offset_of(&doc.text, new_cursor.0, new_cursor.1);
        doc.set_caret(offset, offset);
        let after = doc.caret_state();
        doc.record_command(&old_text, before, after);
        self.cursor = new_cursor;
        self.caret = None;
        self.goto = None;
    }

    /// Insert a newline at the caret carrying the current line's indentation,
    /// plus one level after an opening bracket. Between matching brackets the
    /// closing one moves to its own line. Returns true when handled.
    pub fn smart_newline(&mut self) -> bool {
        let Some(index) = self.doc().map(|_| self.active_tab) else {
            return false;
        };
        let indent_unit = " ".repeat(self.editor_settings.tab_size.max(1));
        let doc = &mut self.tabs[index];
        let old = doc.text.clone();
        // Character offsets throughout: the caret is a char offset, and a
        // byte slice would panic on multi-byte text.
        let chars: Vec<char> = doc.text.chars().collect();
        let caret = doc.caret.min(chars.len());
        let line_start = chars[..caret]
            .iter()
            .rposition(|c| *c == '\n')
            .map(|i| i + 1)
            .unwrap_or(0);
        let line: String = chars[line_start..caret].iter().collect();
        let indent: String = line
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let opens = line
            .trim_end()
            .ends_with(['{', '(', '[']);
        let closes_next = chars
            .get(caret)
            .is_some_and(|c| matches!(c, '}' | ')' | ']'));
        let mut inserted = String::from("\n");
        inserted.push_str(&indent);
        if opens {
            inserted.push_str(&indent_unit);
        }
        if opens && closes_next {
            inserted.push('\n');
            inserted.push_str(&indent);
        }
        let caret_after = if opens && closes_next {
            // Between the brackets: stay on the indented middle line.
            caret + 1 + indent.chars().count() + indent_unit.chars().count()
        } else {
            caret + inserted.chars().count()
        };
        let byte = doc
            .text
            .char_indices()
            .nth(caret)
            .map(|(byte, _)| byte)
            .unwrap_or(doc.text.len());
        let before = doc.caret_state();
        doc.text.insert_str(byte, &inserted);
        doc.set_caret(caret_after, caret_after);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
        let path = doc.path.clone();
        self.cursor = line_col_at(&self.tabs[index].text, caret_after);
        self.restore_editor = Some((path, caret_after, caret_after));
        true
    }
    pub fn toggle_comment(&mut self) {
        let (line, column) = self.cursor;
        let Some(before) = self.doc().map(Document::caret_state) else {
            return;
        };
        let old_text = self.doc().map(|d| d.text.clone()).unwrap_or_default();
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
        let new_cursor = (line, column);
        let offset = offset_of(&doc.text, new_cursor.0, new_cursor.1);
        doc.set_caret(offset, offset);
        let after = doc.caret_state();
        doc.record_command(&old_text, before, after);
        self.cursor = new_cursor;
        self.caret = None;
        self.goto = None;
    }

    // ---------------------------------------------------------- undo / redo

    /// Undo the newest edit in the active tab. Returns false when there is
    /// nothing to undo, so the shortcut stays inert instead of swallowing the
    /// key.
    pub fn undo(&mut self) -> bool {
        let Some(index) = self.doc().map(|_| self.active_tab) else {
            return false;
        };
        let Some(caret) = self.tabs[index].undo() else {
            return false;
        };
        self.after_history_move(index, caret);
        true
    }

    /// Redo the newest undone edit in the active tab.
    pub fn redo(&mut self) -> bool {
        let Some(index) = self.doc().map(|_| self.active_tab) else {
            return false;
        };
        let Some(caret) = self.tabs[index].redo() else {
            return false;
        };
        self.after_history_move(index, caret);
        true
    }

    fn after_history_move(&mut self, index: usize, caret: Caret) {
        let (path, primary, secondary, cursor) = {
            let doc = &mut self.tabs[index];
            doc.set_caret(caret.primary, caret.secondary);
            (
                doc.path.clone(),
                doc.caret,
                doc.anchor,
                line_col_at(&doc.text, doc.caret),
            )
        };
        self.cursor = cursor;
        self.restore_editor = Some((path, primary, secondary));
        self.caret = None;
        self.goto = None;
    }

    // ------------------------------------------------------------- structure

    /// Outline of the active file. The language server wins when it is running
    /// and returns symbols; otherwise the local line-oriented parser is used.
    /// Parsed once per distinct buffer revision.
    pub fn structure(&mut self) -> &[crate::structure::Item] {
        let key = self.doc().map(|doc| (doc.path.clone(), text_hash(&doc.text)));
        if key != self.structure_key {
            let from_server = self.lsp_document_symbols();
            let parsed = match from_server {
                Some(items) if !items.is_empty() => items,
                _ => match self.doc() {
                    Some(doc) if doc.extension() == "properties" => crate::properties::parse(&doc.text)
                        .into_iter()
                        .map(|entry| crate::structure::Item {
                            label: entry.key,
                            kind: crate::structure::ItemKind::Field,
                            line: entry.line,
                            depth: 0,
                        })
                        .collect(),
                    Some(doc) if doc.extension() == "json" => crate::jsonoutline::items(&doc.text)
                        .into_iter()
                        .map(|item| crate::structure::Item {
                            label: item.label,
                            kind: crate::structure::ItemKind::Field,
                            line: item.line,
                            depth: item.depth,
                        })
                        .collect(),
                    Some(doc) if doc.extension() == "http" || doc.extension() == "rest" => {
                        crate::httpfile::parse(&doc.text)
                            .into_iter()
                            .map(|request| crate::structure::Item {
                                label: format!("{} {}", request.method, request.url),
                                kind: crate::structure::ItemKind::Element,
                                line: request.line,
                                depth: 0,
                            })
                            .collect()
                    }
                    Some(doc) => crate::structure::parse(&doc.text, &doc.extension()),
                    None => Vec::new(),
                },
            };
            self.structure_cache = parsed;
            self.structure_key = key;
        }
        &self.structure_cache
    }

    /// Outline from the language server, when it is running for a Kotlin file.
    fn lsp_document_symbols(&mut self) -> Option<Vec<crate::structure::Item>> {
        let symbols = {
            let client = self.lsp.as_ref()?;
            let doc = self.doc()?;
            if crate::lsp::language_id(&doc.path) != Some("kotlin") {
                return None;
            }
            client.document_symbols(&doc.path).ok()?
        };
        Some(crate::structure::from_lsp_symbols(&symbols))
    }

    /// Open Go to Symbol (Ctrl+Alt+Shift+N).
    pub fn open_symbol_search(&mut self) {
        self.symbols_open = true;
        self.symbols_query.clear();
        self.symbols_results.clear();
        self.symbols_index = 0;
        self.symbols_focus = true;
    }

    /// Run the project-wide symbol query for the current text.
    pub fn request_symbols(&mut self) -> Result<(), String> {
        let results = {
            let Some(client) = self.lsp.as_ref() else {
                return Ok(());
            };
            client.workspace_symbols(&self.symbols_query)?
        };
        self.symbols_results = results;
        self.symbols_index = 0;
        Ok(())
    }

    /// Move the symbol selection, wrapping at both ends.
    pub fn symbol_step(&mut self, delta: isize) {
        if self.symbols_results.is_empty() {
            return;
        }
        let length = self.symbols_results.len() as isize;
        self.symbols_index = (self.symbols_index as isize + delta).rem_euclid(length) as usize;
    }

    /// Open one symbol search hit and close the dialog.
    pub fn open_symbol_result(&mut self, index: usize) {
        if let Some(symbol) = self.symbols_results.get(index).cloned() {
            self.open_at_line(&symbol.location.path, symbol.location.line + 1);
        }
        self.symbols_open = false;
    }

    // ------------------------------------------------------------ bookmarks

    /// Add or remove a bookmark on the caret's line (F11).
    pub fn toggle_bookmark(&mut self) {
        let Some(doc) = self.doc() else {
            return;
        };
        let path = doc.path.clone();
        let (line, _) = line_col_at(&doc.text, doc.caret);
        if let Some(index) = self
            .bookmarks
            .iter()
            .position(|bookmark| bookmark.path == path && bookmark.line == line)
        {
            self.bookmarks.remove(index);
            return;
        }
        let label: String = doc
            .text
            .lines()
            .nth(line.saturating_sub(1))
            .unwrap_or("")
            .trim()
            .chars()
            .take(60)
            .collect();
        self.bookmarks.push(Bookmark { path, line, label });
        self.bookmarks
            .sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
    }

    pub fn open_bookmarks(&mut self) {
        self.bookmarks_open = true;
    }

    /// Jump to one bookmark and close the list.
    pub fn open_bookmark(&mut self, index: usize) {
        if let Some(bookmark) = self.bookmarks.get(index).cloned() {
            self.open_at_line(&bookmark.path, bookmark.line);
        }
        self.bookmarks_open = false;
    }

    // ---------------------------------------------------------------- todos

    /// Rescan the project for TODO-style comments, capped so a huge tree
    /// cannot stall a frame.
    pub fn scan_todos(&mut self) {
        self.todos.clear();
        let Some(project) = self.project.clone() else {
            return;
        };
        let tree = scan_tree(&project);
        for node in tree.iter().filter(|node| !node.is_dir).take(2000) {
            if self.todos.len() >= 500 {
                break;
            }
            let Ok(metadata) = fs::metadata(&node.path) else {
                continue;
            };
            if metadata.len() > 512 * 1024 {
                continue;
            }
            let Ok(text) = fs::read_to_string(&node.path) else {
                continue;
            };
            self.todos.extend(todo_items_in(&node.path, &text));
        }
    }

    // ----------------------------------------------------------- inspections

    /// Re-run the local inspections when the active document changed.
    ///
    /// Keyed by path and text hash, so a frame without edits costs one hash
    /// and nothing else. Findings are capped like the other background scans.
    pub fn refresh_inspections(&mut self) {
        let Some(doc) = self.doc() else {
            self.inspection_findings.clear();
            self.inspection_key = None;
            return;
        };
        let key = (doc.path.clone(), text_hash(&doc.text));
        if self.inspection_key.as_ref() == Some(&key) {
            return;
        }
        let mut findings = crate::inspections::inspect(&doc.text, &doc.extension());
        findings.truncate(500);
        self.inspection_findings = findings;
        self.inspection_key = Some(key);
    }

    /// Force the next inspection pass to run again, e.g. from the Problems
    /// tab's Re-inspect button.
    pub fn reinspect(&mut self) {
        self.inspection_key = None;
        self.refresh_inspections();
    }

    // ------------------------------------------------------- resource manager

    /// Open the Resource Manager, indexing the project on first use.
    pub fn open_resource_manager(&mut self) {
        self.resource_manager_open = true;
        if self.resources.is_empty() {
            self.rescan_resources();
        }
    }

    /// Re-index every `res/` directory and re-run the unused, translation and
    /// duplicate analyses against the current open buffers and project files.
    pub fn rescan_resources(&mut self) {
        let Some(project) = self.project.clone() else {
            self.resources.clear();
            self.resource_unused.clear();
            self.resource_missing_translations.clear();
            self.resource_duplicates.clear();
            return;
        };
        let resources = crate::resourceindex::scan(&project);
        let texts = self.resource_texts(&project);
        self.resource_unused = crate::resourceindex::unused(&resources, &texts);
        self.resource_missing_translations =
            crate::resourceindex::missing_translations(&resources, "");
        self.resource_duplicates = crate::resourceindex::duplicates(&resources);
        self.resources = resources;
    }

    /// Text searched for resource references: open buffers first (so unsaved
    /// edits count), then disk files, each file once and capped like the other
    /// project-wide scans.
    fn resource_texts(&self, project: &Path) -> Vec<(PathBuf, String)> {
        let mut files: Vec<(PathBuf, String)> = self
            .tabs
            .iter()
            .map(|tab| (tab.path.clone(), tab.text.clone()))
            .collect();
        for node in scan_tree(project).iter().filter(|node| !node.is_dir).take(2000) {
            if files.iter().any(|(path, _)| path == &node.path) {
                continue;
            }
            let Ok(metadata) = fs::metadata(&node.path) else {
                continue;
            };
            if metadata.len() > 512 * 1024 {
                continue;
            }
            if let Ok(text) = fs::read_to_string(&node.path) {
                files.push((node.path.clone(), text));
            }
        }
        files
    }

    /// Whether one resource passes the Resource Manager filter. Every
    /// whitespace-separated term must appear in the kind, name, qualifiers or
    /// path.
    pub fn resource_matches_filter(&self, resource: &crate::resourceindex::Resource) -> bool {
        let filter = self.resource_filter.trim().to_ascii_lowercase();
        if filter.is_empty() {
            return true;
        }
        let haystack = format!(
            "{} {} {} {}",
            resource.kind.as_str(),
            resource.name,
            resource.qualifiers,
            resource.path.display()
        )
        .to_ascii_lowercase();
        filter.split_whitespace().all(|term| haystack.contains(term))
    }

    pub fn filtered_resources(&self) -> Vec<&crate::resourceindex::Resource> {
        self.resources
            .iter()
            .filter(|resource| self.resource_matches_filter(resource))
            .collect()
    }

    /// Filtered resources grouped by kind, in the index's own order.
    pub fn resource_groups(
        &self,
    ) -> Vec<(&'static str, Vec<&crate::resourceindex::Resource>)> {
        let mut groups: Vec<(&'static str, Vec<&crate::resourceindex::Resource>)> = Vec::new();
        for resource in self.filtered_resources() {
            let kind = resource.kind.as_str();
            match groups.iter_mut().find(|(name, _)| *name == kind) {
                Some((_, list)) => list.push(resource),
                None => groups.push((kind, vec![resource])),
            }
        }
        groups
    }

    /// Project-relative path for display, absolute when outside the project.
    pub fn relative_display(&self, path: &Path) -> String {
        match self
            .project
            .as_deref()
            .and_then(|project| path.strip_prefix(project).ok())
        {
            Some(relative) => relative.display().to_string(),
            None => path.display().to_string(),
        }
    }

    // ----------------------------------------------------------- lint import

    /// Import an Android Lint XML report and show the merged Problems tab.
    ///
    /// Returns how many issues were new; importing the same report twice adds
    /// nothing.
    pub fn import_lint_report(&mut self, path: &Path) -> Result<usize, String> {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
        let issues = crate::lintreport::parse(&text);
        let added = self.merge_lint_issues(issues);
        self.lint_import_error = None;
        self.show_build = true;
        self.build_tab = BuildTab::Problems;
        Ok(added)
    }

    /// Merge parsed lint issues, skipping ones already imported (same rule,
    /// severity, message and location).
    pub fn merge_lint_issues(&mut self, issues: Vec<crate::lintreport::LintIssue>) -> usize {
        let mut added = 0;
        for issue in issues {
            let duplicate = self.lint_issues.iter().any(|existing| {
                existing.id == issue.id
                    && existing.severity == issue.severity
                    && existing.message == issue.message
                    && existing.file == issue.file
                    && existing.line == issue.line
                    && existing.column == issue.column
            });
            if duplicate {
                continue;
            }
            self.lint_issues.push(issue);
            added += 1;
        }
        added
    }

    pub fn clear_lint_issues(&mut self) {
        self.lint_issues.clear();
        self.lint_import_error = None;
    }

    /// Imported issues as Problems rows: resolved path, 1-based line, text and
    /// severity. Issues without a location cannot be jumped to and are skipped.
    pub fn lint_problem_rows(&self) -> Vec<(PathBuf, usize, String, crate::lsp::Severity)> {
        self.lint_issues
            .iter()
            .filter_map(|issue| {
                let file = issue.file.as_deref()?;
                let path = self.resolve_problem_path(file);
                let line = issue.line.map(|line| line as usize).unwrap_or(1);
                let message = if issue.id.is_empty() {
                    issue.message.clone()
                } else {
                    format!("{} [{}]", issue.message, issue.id)
                };
                Some((path, line, message, lint_problem_severity(issue.severity)))
            })
            .collect()
    }

    /// Absolute lint paths stay as written; relative ones resolve against the
    /// project, like build-log locations.
    fn resolve_problem_path(&self, file: &Path) -> PathBuf {
        if file.is_absolute() {
            return file.to_path_buf();
        }
        match self.project.as_deref() {
            Some(project) => project.join(file),
            None => file.to_path_buf(),
        }
    }

    // ------------------------------------------------------ structural search

    /// Open the structural search dialog (Ctrl+Shift+Alt+F).
    pub fn open_struct_search(&mut self) {
        self.struct_search_open = true;
        self.struct_search_focus = true;
    }

    /// Compile the template and search open buffers plus the project tree.
    ///
    /// The tree scan is capped like the TODO scan so a huge project cannot
    /// stall a frame; open buffers are searched first so unsaved edits are
    /// included and each file is searched once.
    pub fn run_struct_search(&mut self) {
        self.struct_search_results.clear();
        let pattern = match crate::structsearch::compile(&self.struct_search_template) {
            Ok(pattern) => {
                self.struct_search_error = None;
                pattern
            }
            Err(message) => {
                self.struct_search_error = Some(message);
                return;
            }
        };
        let mut files: Vec<(PathBuf, String)> = self
            .tabs
            .iter()
            .map(|tab| (tab.path.clone(), tab.text.clone()))
            .collect();
        if let Some(project) = self.project.clone() {
            for node in scan_tree(&project).iter().filter(|node| !node.is_dir).take(2000) {
                if files.iter().any(|(path, _)| path == &node.path) {
                    continue;
                }
                let Ok(metadata) = fs::metadata(&node.path) else {
                    continue;
                };
                if metadata.len() > 512 * 1024 {
                    continue;
                }
                if let Ok(text) = fs::read_to_string(&node.path) {
                    files.push((node.path.clone(), text));
                }
            }
        }
        'files: for (path, text) in files {
            for found in crate::structsearch::find_all(&pattern, &text) {
                let line = line_col_at(&text, found.start).0;
                if self
                    .struct_search_results
                    .last()
                    .is_some_and(|hit| hit.path == path && hit.line == line)
                {
                    continue;
                }
                let preview: String = text
                    .lines()
                    .nth(line.saturating_sub(1))
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(120)
                    .collect();
                self.struct_search_results.push(StructSearchHit {
                    path: path.clone(),
                    line,
                    preview,
                });
                if self.struct_search_results.len() >= 500 {
                    break 'files;
                }
            }
        }
    }

    /// Jump to one structural search hit.
    pub fn open_struct_search_hit(&mut self, index: usize) {
        if let Some(hit) = self.struct_search_results.get(index) {
            let (path, line) = (hit.path.clone(), hit.line);
            self.open_at_line(&path, line);
        }
    }

    // ---------------------------------------------------------- test results

    /// Read a JUnit XML report from disk into the Tests tab.
    pub fn load_junit_report(&mut self, path: &Path) -> Result<(), String> {
        let xml = fs::read_to_string(path)
            .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
        self.install_junit_xml(&xml);
        self.test_source = format!("JUnit XML: {}", path.display());
        Ok(())
    }

    /// Parse JUnit XML text into the Tests tab.
    pub fn install_junit_xml(&mut self, xml: &str) {
        let mut cases = Vec::new();
        for suite in crate::testrunner::parse_junit_xml(xml) {
            cases.extend(suite.cases);
        }
        self.test_cases = cases;
        self.test_selected = None;
        self.test_error = None;
    }

    /// Parse the Gradle output pasted into the Tests tab.
    pub fn parse_gradle_tests(&mut self) {
        let cases = crate::testrunner::parse_gradle_test_output(&self.test_gradle_input);
        if cases.is_empty() {
            self.test_cases.clear();
            self.test_source.clear();
            self.test_error = Some("No Gradle test result lines found.".to_string());
        } else {
            self.test_cases = cases;
            self.test_source = "Gradle output".to_string();
            self.test_error = None;
        }
        self.test_selected = None;
    }

    /// Indices of the cases shown in the Tests list, filtered and ordered.
    ///
    /// `test_filter` matches the class or method name; failed and errored
    /// cases come first when `test_failed_first` is set, and input order is
    /// kept inside each group so the list is stable.
    pub fn visible_test_cases(&self) -> Vec<usize> {
        let needle = self.test_filter.trim().to_lowercase();
        let mut indices: Vec<usize> = self
            .test_cases
            .iter()
            .enumerate()
            .filter(|(_, case)| {
                needle.is_empty()
                    || case.name.to_lowercase().contains(&needle)
                    || case.class.to_lowercase().contains(&needle)
            })
            .map(|(index, _)| index)
            .collect();
        if self.test_failed_first {
            indices.sort_by_key(|&index| {
                let failed = matches!(
                    self.test_cases[index].status,
                    crate::testrunner::TestStatus::Failed | crate::testrunner::TestStatus::Errored
                );
                (!failed, index)
            });
        }
        indices
    }

    /// Open the source file named by a test failure's stack frame.
    ///
    /// Frames only carry a file name, so an open tab is preferred and the
    /// project tree is searched by name otherwise.
    pub fn open_test_source(&mut self, file: &str, line: usize) -> Result<(), String> {
        if let Some(path) = self
            .tabs
            .iter()
            .find(|tab| tab.file_name() == file)
            .map(|tab| tab.path.clone())
        {
            self.open_at_line(&path, line);
            return Ok(());
        }
        if let Some(project) = self.project.clone() {
            if let Some(path) = scan_tree(&project)
                .iter()
                .find(|node| !node.is_dir && node.name == file)
                .map(|node| node.path.clone())
            {
                self.open_at_line(&path, line);
                return Ok(());
            }
        }
        Err(format!("Could not find {file} in the project."))
    }

    // -------------------------------------------------------- local history

    /// Show the stored revisions of the active file (Ctrl+Alt+H).
    pub fn open_local_history(&mut self) {
        let Some(root) = self.local_history_root.as_ref() else {
            return;
        };
        let Some(path) = self.doc().map(|doc| doc.path.clone()) else {
            return;
        };
        self.local_history = list_history(root, &path);
        self.local_history_open = true;
    }

    /// Put a stored revision back into the buffer as one undo step.
    pub fn restore_history(&mut self, index: usize) -> Result<(), String> {
        let Some(entry) = self.local_history.get(index).cloned() else {
            return Ok(());
        };
        let text = fs::read_to_string(&entry.path)
            .map_err(|e| format!("Could not read revision: {e}"))?;
        let tab = self.active_tab;
        let changed = {
            let Some(doc) = self.tabs.get_mut(tab) else {
                return Ok(());
            };
            let old = doc.text.clone();
            if old == text {
                false
            } else {
                let before = doc.caret_state();
                doc.text = text;
                let (caret, anchor) = (doc.caret, doc.anchor);
                doc.set_caret(caret, anchor);
                let after = doc.caret_state();
                doc.record_command(&old, before, after);
                true
            }
        };
        self.local_history_open = false;
        if changed {
            if let Some(path) = self.doc().map(|doc| doc.path.clone()) {
                self.lsp_did_change(&path);
            }
        }
        Ok(())
    }

    fn snapshot_history(&self, path: &Path, text: &str) {
        if let Some(root) = self.local_history_root.as_ref() {
            snapshot_file(root, path, text);
        }
    }

    // ------------------------------------------------------------ go to line

    pub fn open_goto_line(&mut self) {
        self.goto_line_open = true;
        self.goto_line_query.clear();
        self.goto_line_focus = true;
    }

    /// Jump to the typed line in the active file (Ctrl+G).
    pub fn apply_goto_line(&mut self) -> Result<(), String> {
        let line: usize = self
            .goto_line_query
            .trim()
            .parse()
            .map_err(|_| "Enter a line number.".to_string())?;
        let Some(path) = self.doc().map(|doc| doc.path.clone()) else {
            return Ok(());
        };
        let max = self
            .doc()
            .map(|doc| doc.text.lines().count().max(1))
            .unwrap_or(1);
        self.goto_line_open = false;
        self.open_at_line(&path, line.clamp(1, max));
        Ok(())
    }

    /// Send one Android key event to the selected device.
    pub fn device_key(&mut self, code: &str) -> Result<(), String> {
        let (adb, serial) = self.device_target()?;
        crate::adb::shell(&adb, &serial, &format!("input keyevent {code}"))?;
        Ok(())
    }

    /// Capture a PNG screenshot of the selected device into the project's
    /// `screenshots/` folder and return its path.
    pub fn device_screenshot(&mut self) -> Result<PathBuf, String> {
        let (adb, serial) = self.device_target()?;
        let args = crate::capture::screencap_args(&serial);
        let output = Command::new(&adb)
            .args(&args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("could not run adb: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "screencap failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let directory = self
            .project
            .clone()
            .unwrap_or_else(std::env::temp_dir)
            .join("screenshots");
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis().to_string())
            .unwrap_or_else(|_| "0".to_string());
        crate::capture::write_screenshot(&directory, &stamp, &output.stdout)
    }

    // ------------------------------------------------------------- terminal

    /// Start the shell for the Terminal tab on first use.
    pub fn ensure_terminal(&mut self) {
        if self.terminal.is_some() {
            return;
        }
        let directory = self
            .project
            .clone()
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
        let command = if cfg!(windows) {
            let mut command = Command::new("cmd.exe");
            command.arg("/Q");
            command
        } else {
            Command::new(std::env::var("SHELL").unwrap_or_else(|_| "sh".to_string()))
        };
        match crate::terminal::Terminal::start(command, &directory) {
            Ok(terminal) => self.terminal = Some(terminal),
            Err(message) => self.banner = Some(Banner::Error(message)),
        }
    }

    /// Run the line typed in the Terminal tab.
    pub fn send_terminal_line(&mut self) -> Result<(), String> {
        self.ensure_terminal();
        let line = std::mem::take(&mut self.terminal_input);
        if line.trim().is_empty() {
            return Ok(());
        }
        let Some(terminal) = self.terminal.as_mut() else {
            return Ok(());
        };
        terminal.send(&line)?;
        self.terminal_history.push(&line);
        self.terminal_focus = true;
        Ok(())
    }

    /// Convert the selection (or the whole document) in place as one undo step.
    pub fn convert_selection(
        &mut self,
        conversion: crate::textconvert::Conversion,
    ) -> Result<(), String> {
        let Some(doc) = self.doc_mut() else {
            return Ok(());
        };
        let old = doc.text.clone();
        let start = doc.caret.min(doc.anchor);
        let end = doc.caret.max(doc.anchor);
        let (from, to) = if start == end {
            (0, old.chars().count())
        } else {
            (start, end)
        };
        let selected: String = old.chars().skip(from).take(to - from).collect();
        let converted = crate::textconvert::convert(&selected, conversion)?;
        if converted == selected {
            return Ok(());
        }
        let mut new: String = old.chars().take(from).collect();
        new.push_str(&converted);
        new.extend(old.chars().skip(to));

        let before = doc.caret_state();
        doc.text = new;
        let caret = from + converted.chars().count();
        doc.set_caret(caret, caret);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
        Ok(())
    }

    /// Insert the chosen live template at the caret as one undo step.
    pub fn insert_live_template(&mut self, index: usize) {
        let Some(template) = crate::livetemplates::templates().get(index) else {
            return;
        };
        let body = template.body;
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let old = doc.text.clone();
        let indent: String = {
            let (line, _) = line_col_at(&old, doc.caret);
            let line_start = offset_of(&old, line, 1);
            old.chars()
                .skip(line_start)
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect()
        };
        let (expanded, caret_in_body) = crate::livetemplates::expand(body, &indent);
        let caret = doc.caret;
        let mut new: String = old.chars().take(caret).collect();
        new.push_str(&expanded);
        new.extend(old.chars().skip(caret));

        let before = doc.caret_state();
        doc.text = new;
        let new_caret = caret + caret_in_body;
        doc.set_caret(new_caret, new_caret);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
        self.templates_open = false;
    }

    /// Insert a picked emoji at the caret as one undo step.
    pub fn insert_emoji(&mut self, glyph: &str) {
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let old = doc.text.clone();
        let caret = doc.caret;
        let mut new: String = old.chars().take(caret).collect();
        new.push_str(glyph);
        new.extend(old.chars().skip(caret));

        let before = doc.caret_state();
        doc.text = new;
        let new_caret = caret + glyph.chars().count();
        doc.set_caret(new_caret, new_caret);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
        self.emojis_open = false;
    }

    // ---------------------------------------------------- recent locations

    pub fn open_recent_locations(&mut self) {
        self.recent_locations_open = true;
    }

    /// Jump to one recently visited location and close the list.
    pub fn open_recent_location(&mut self, index: usize) {
        if let Some((path, line)) = self.recent_locations.entries().get(index).cloned() {
            self.open_at_line(&path, line);
        }
        self.recent_locations_open = false;
    }

    // ------------------------------------------------------ line operations

    /// Apply a line command to the selection, or to the whole document when
    /// there is no selection. Recorded as one undo step.
    pub fn apply_line_operation(&mut self, operation: LineOperation) {
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let old = doc.text.clone();
        let start = doc.caret.min(doc.anchor);
        let end = doc.caret.max(doc.anchor);
        let (from, to) = if start == end {
            (0, old.chars().count())
        } else {
            (start, end)
        };
        let selected: String = old.chars().skip(from).take(to - from).collect();
        let changed = match operation {
            LineOperation::Sort => crate::lineops::sort_lines(&selected, true),
            LineOperation::RemoveDuplicates => {
                crate::lineops::remove_duplicate_lines(&selected)
            }
            LineOperation::TrimWhitespace => {
                crate::lineops::trim_trailing_whitespace(&selected)
            }
            LineOperation::ToggleLineEndings => {
                if old.contains("\r\n") {
                    crate::lineops::convert_line_endings(&selected, false)
                } else {
                    crate::lineops::convert_line_endings(&selected, true)
                }
            }
        };
        if changed == selected {
            return;
        }
        let mut new: String = old.chars().take(from).collect();
        new.push_str(&changed);
        new.extend(old.chars().skip(to));

        let before = doc.caret_state();
        doc.text = new;
        let (caret, anchor) = (doc.caret, doc.anchor);
        doc.set_caret(caret, anchor);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
        let path = doc.path.clone();
        self.lsp_did_change(&path);
    }

    /// Toggle the case of the selection, or of the whole document.
    pub fn toggle_case_selection(&mut self) {
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let old = doc.text.clone();
        let start = doc.caret.min(doc.anchor);
        let end = doc.caret.max(doc.anchor);
        let (from, to) = if start == end {
            (0, old.chars().count())
        } else {
            (start, end)
        };
        let selected: String = old.chars().skip(from).take(to - from).collect();
        let changed = crate::caseconv::toggle_case(&selected);
        if changed == selected {
            return;
        }
        let mut new: String = old.chars().take(from).collect();
        new.push_str(&changed);
        new.extend(old.chars().skip(to));

        let before = doc.caret_state();
        doc.text = new;
        let (caret, anchor) = (doc.caret, doc.anchor);
        doc.set_caret(caret, anchor);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
    }

    // --------------------------------------------------------- file actions

    pub fn open_new_file(&mut self) {
        self.new_file_open = true;
        self.new_file_query.clear();
        self.new_file_focus = true;
    }

    /// Create the typed relative path inside the project and open it, with the
    /// starter content the file template gives that extension.
    pub fn create_new_file(&mut self) -> Result<(), String> {
        let Some(project) = self.project.clone() else {
            return Err("Open a project first.".to_string());
        };
        let relative = self.new_file_query.trim().to_string();
        let future = crate::fileops::validate_new_path(&project, &relative)?;
        let content = crate::filetemplate::template_for(&future, &project);
        let path = crate::fileops::create_file(&project, &relative, &content)?;
        self.new_file_open = false;
        self.tree = scan_tree(&project);
        self.request_file(&path);
        Ok(())
    }

    pub fn open_delete_file(&mut self) {
        if self.doc().is_some() {
            self.delete_file_open = true;
        }
    }

    /// Open the Rename File dialog with the current project-relative path.
    pub fn open_rename_file(&mut self) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let Some(doc) = self.doc() else {
            return;
        };
        self.rename_file_query = doc
            .path
            .strip_prefix(&project)
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| doc.file_name());
        self.rename_file_open = true;
        self.rename_file_focus = true;
    }

    /// Rename the active file inside the project and keep its tab, history and
    /// caret under the new path.
    pub fn rename_active_file(&mut self, new_relative: &str) -> Result<(), String> {
        let Some(project) = self.project.clone() else {
            return Err("Open a project first.".to_string());
        };
        let Some(doc) = self.doc() else {
            return Ok(());
        };
        if doc.dirty() {
            return Err("Save the file before renaming it.".to_string());
        }
        let old = doc.path.clone();
        let target = crate::fileops::rename_file(&project, &old, new_relative)?;
        if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == old) {
            doc.path = target.clone();
        }
        self.disk_stamps.remove(&old);
        if let Some(stamp) = crate::filewatch::FileStamp::read(&target) {
            self.disk_stamps.insert(target.clone(), stamp);
        }
        self.tree = scan_tree(&project);
        self.rename_file_open = false;
        self.remember_tabs();
        self.request_file(&target);
        Ok(())
    }

    /// Delete the active file after confirmation, then close its tab.
    pub fn delete_active_file(&mut self) -> Result<(), String> {
        let Some(project) = self.project.clone() else {
            return Err("Open a project first.".to_string());
        };
        let Some(doc) = self.doc() else {
            return Ok(());
        };
        if doc.dirty() {
            return Err("Save or revert the file before deleting it.".to_string());
        }
        let path = doc.path.clone();
        let deleted = crate::fileops::delete_file_with_backup(&project, &path)?;
        self.file_undo.push(deleted);
        self.delete_file_open = false;
        self.tabs.retain(|doc| doc.path != path);
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len().saturating_sub(1);
        }
        self.tree = scan_tree(&project);
        Ok(())
    }

    /// Numbered-bookmark slots on `path`, as (slot, line) pairs.
    pub fn bookmarks_for(&self, path: &Path) -> Vec<(u8, usize)> {
        self.numbered_bookmarks
            .entries()
            .into_iter()
            .filter(|(_, entry_path, _)| entry_path == path)
            .map(|(slot, _, line)| (slot, line))
            .collect()
    }

    /// Restore the newest deleted file and reopen it (Ctrl+Alt+Z). Returns
    /// false when there is nothing to restore.
    pub fn undo_file_delete(&mut self) -> Result<bool, String> {
        let Some(deleted) = self.file_undo.last().cloned() else {
            return Ok(false);
        };
        let Some(project) = self.project.clone() else {
            return Err("Open a project first.".to_string());
        };
        crate::fileops::restore_deleted_file(&project, &deleted)?;
        self.file_undo.pop();
        self.tree = scan_tree(&project);
        self.request_file(&deleted.path);
        Ok(true)
    }

    // ------------------------------------------------------- crash recovery

    fn project_recovery_dir(&self) -> Option<PathBuf> {
        let project = self.project.as_ref()?;
        let root = self.recovery_root.as_ref()?;
        Some(root.join(crate::recovery::project_key(project)))
    }

    /// Snapshot every dirty buffer, and drop snapshots of clean ones, so a
    /// crash cannot lose unsaved edits. Runs on a timer from [`Self::poll`].
    pub fn autosave_recovery(&mut self) {
        let Some(dir) = self.project_recovery_dir() else {
            return;
        };
        for doc in &self.tabs {
            if doc.dirty() {
                let _ = crate::recovery::save(&dir, &doc.path, &doc.text);
            } else {
                crate::recovery::discard(&dir, &doc.path);
            }
        }
    }

    /// Apply the snapshots offered after a crash: each file reopens with the
    /// recovered text, left dirty so it is saved deliberately.
    pub fn restore_recovered(&mut self) {
        let pending = std::mem::take(&mut self.recovery_pending);
        self.recovery_open = false;
        for buffer in pending {
            // A snapshot whose file is gone stays on disk: there is no tab to
            // save it back to, and silently dropping it would lose the text.
            if !buffer.path.is_file() {
                continue;
            }
            self.request_file(&buffer.path);
            if let Some(doc) = self.tabs.iter_mut().find(|doc| doc.path == buffer.path) {
                doc.text = buffer.text;
            }
        }
    }

    /// Throw the recovered snapshots away and stop offering them.
    pub fn discard_recovered(&mut self) {
        self.recovery_pending.clear();
        self.recovery_open = false;
        if let Some(dir) = self.project_recovery_dir() {
            crate::recovery::clear(&dir);
        }
    }

    // --------------------------------------------------------------- surround

    pub fn open_surround(&mut self) {
        if self.doc().is_some() {
            self.surround_open = true;
            self.surround_index = 0;
        }
    }

    /// Wrap the selection (or the caret) in the chosen template.
    pub fn apply_surround(&mut self, index: usize) {
        let Some(template) = crate::surround::templates().get(index) else {
            return;
        };
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let old = doc.text.clone();
        let start = doc.caret.min(doc.anchor);
        let end = doc.caret.max(doc.anchor);
        let new = crate::surround::apply(&old, start, end, template, "    ");
        if new == old {
            return;
        }
        let before = doc.caret_state();
        doc.text = new;
        let (caret, anchor) = (doc.caret, doc.anchor);
        doc.set_caret(caret, anchor);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
        let path = doc.path.clone();
        self.surround_open = false;
        self.lsp_did_change(&path);
    }

    /// Compare a Local History revision with the current buffer.
    pub fn open_history_diff(&mut self, index: usize) -> Result<(), String> {
        let Some(entry) = self.local_history.get(index).cloned() else {
            return Ok(());
        };
        let old = fs::read_to_string(&entry.path)
            .map_err(|e| format!("Could not read revision: {e}"))?;
        let Some(doc) = self.doc() else {
            return Ok(());
        };
        let name = doc.file_name();
        let new = doc.text.clone();
        let lines = crate::diff::diff_lines(&old, &new);
        self.diff_view = Some(DiffView {
            title: format!(
                "{} - {name} revision vs current",
                format_timestamp(entry.stamp)
            ),
            lines,
        });
        Ok(())
    }

    // ------------------------------------------------------------ go to class

    /// Open Go to Class (Ctrl+N), indexing the project once.
    pub fn open_class_search(&mut self) {
        if !self.symbol_index_scanned {
            self.scan_symbols();
            self.symbol_index_scanned = true;
        }
        self.class_search_open = true;
        self.class_search_query.clear();
        self.class_search_focus = true;
    }

    /// Index declarations from the project tree, capped like the TODO scan.
    fn scan_symbols(&mut self) {
        self.symbol_index.clear();
        let Some(project) = self.project.clone() else {
            return;
        };
        let tree = scan_tree(&project);
        for node in tree.iter().filter(|node| !node.is_dir).take(2000) {
            if self.symbol_index.len() >= 5000 {
                break;
            }
            let Ok(metadata) = fs::metadata(&node.path) else {
                continue;
            };
            if metadata.len() > 512 * 1024 {
                continue;
            }
            let Ok(text) = fs::read_to_string(&node.path) else {
                continue;
            };
            self.symbol_index
                .extend(crate::symbolindex::declarations_in(&node.path, &text));
        }
    }

    /// Rebuild the index after files change.
    pub fn invalidate_symbol_index(&mut self) {
        self.symbol_index_scanned = false;
    }

    /// Filtered hits for the current query, capped for the list view.
    pub fn class_search_results(&self) -> Vec<crate::symbolindex::Declaration> {
        crate::symbolindex::matching(&self.symbol_index, &self.class_search_query)
            .into_iter()
            .take(200)
            .cloned()
            .collect()
    }

    /// Open one Go to Class hit.
    pub fn open_class_search_result(&mut self, index: usize) {
        if let Some(declaration) = self.class_search_results().get(index).cloned() {
            self.open_at_line(&declaration.path, declaration.line);
        }
        self.class_search_open = false;
    }

    /// Set or clear a numbered bookmark (Ctrl+Shift+digit).
    pub fn toggle_numbered_bookmark(&mut self, slot: u8, path: &Path, line: usize) {
        self.numbered_bookmarks.toggle(slot, path, line);
    }

    /// Jump to a numbered bookmark (Ctrl+digit).
    pub fn goto_numbered_bookmark(&mut self, slot: u8) {
        if let Some((path, line)) = self.numbered_bookmarks.get(slot).cloned() {
            self.open_at_line(&path, line);
        }
    }

    /// Show the Markdown preview for the active file (Ctrl+Shift+M).
    pub fn open_markdown_preview(&mut self) {
        if self
            .doc()
            .map(|doc| doc.extension() == "md")
            .unwrap_or(false)
        {
            self.markdown_preview_open = true;
        } else {
            self.banner = Some(Banner::Info(
                "Open a Markdown file to preview it.".to_string(),
            ));
        }
    }

    /// Re-read a file's on-disk stamp after we wrote it ourselves.
    fn refresh_disk_stamp(&mut self, path: &Path) {
        match crate::filewatch::FileStamp::read(path) {
            Some(stamp) => {
                self.disk_stamps.insert(path.to_path_buf(), stamp);
            }
            None => {
                self.disk_stamps.remove(path);
            }
        }
    }

    // ------------------------------------------------------------- mirroring

    /// Start an external scrcpy mirror for the selected device.
    pub fn start_mirror(&mut self) -> Result<(), String> {
        let serial = self
            .selected_device
            .clone()
            .ok_or_else(|| "Select a device first.".to_string())?;
        if self.mirror_running(&serial) {
            return Err(format!("Already mirroring {serial}"));
        }
        let binary = crate::mirror::locate(self.scrcpy_path.as_deref()).ok_or_else(|| {
            "scrcpy was not found; set RUSTUDIO_SCRCPY to its path".to_string()
        })?;
        let options = crate::mirror::MirrorOptions::default();
        let args = crate::mirror::launch_args(&serial, &options);
        let mut command = Command::new(&binary);
        command
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // The scrcpy window is separate; hide only the console.
            command.creation_flags(0x0800_0000);
        }
        let child = command
            .spawn()
            .map_err(|e| format!("could not launch scrcpy: {e}"))?;
        let session = crate::mirror::MirrorSession {
            serial,
            state: crate::mirror::MirrorState::Starting,
            args,
        };
        self.mirror_processes.push((session, child));
        Ok(())
    }

    /// Stop and reap one mirror process.
    pub fn stop_mirror(&mut self, serial: &str) -> Result<(), String> {
        let Some(index) = self
            .mirror_processes
            .iter()
            .position(|(session, _)| session.serial == serial)
        else {
            return Err(format!("No mirror session for {serial}"));
        };
        let (_, mut child) = self.mirror_processes.remove(index);
        let _ = child.kill();
        let _ = child.wait();
        Ok(())
    }

    /// Whether a mirror session for this serial is active.
    pub fn mirror_running(&self, serial: &str) -> bool {
        self.mirror_processes.iter().any(|(session, _)| {
            session.serial == serial
                && matches!(
                    &session.state,
                    crate::mirror::MirrorState::Starting | crate::mirror::MirrorState::Running
                )
        })
    }

    /// State of the mirror session for a serial, if any.
    pub fn mirror_state(&self, serial: &str) -> Option<crate::mirror::MirrorState> {
        self.mirror_processes
            .iter()
            .find(|(session, _)| session.serial == serial)
            .map(|(session, _)| session.state.clone())
    }

    /// Start the embedded mirror for the selected device.
    pub fn start_embedded_mirror(&mut self) -> Result<(), String> {
        let serial = self
            .selected_device
            .clone()
            .ok_or_else(|| "Select a device first.".to_string())?;
        if self.mirror_stream.is_some() {
            return Err("Embedded mirror already running.".to_string());
        }
        let adb = self.wireless_adb()?;
        let scrcpy = crate::mirror::locate(self.scrcpy_path.as_deref())
            .ok_or_else(|| "scrcpy not found; set RUSTUDIO_SCRCPY".to_string())?;
        let stream = crate::device_stream::MirrorStream::start(&adb, &serial, &scrcpy)?;
        self.mirror_stream = Some(stream);
        Ok(())
    }

    pub fn stop_embedded_mirror(&mut self) {
        if let Some(mut stream) = self.mirror_stream.take() {
            stream.stop();
        }
        self.mirror_frame = None;
    }

    /// Discover wireless debugging services through adb mDNS and prefill the
    /// pairing dialog when a pairing service is found.
    pub fn discover_wireless(&mut self) -> Result<(), String> {
        let adb = self.wireless_adb()?;
        let output = Command::new(&adb)
            .args(["mdns", "services"])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("could not run adb mdns: {e}"))?;
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        self.mdns_services = crate::connect::mdns_services(&text);
        let pairing = crate::connect::pairing_services(&text);
        if let Some(service) = pairing.first() {
            if let Some((host, port)) = service.address.rsplit_once(':') {
                self.wireless_host = host.to_string();
                self.wireless_pair_port = port.to_string();
            }
        }
        // QR flow: only claim readiness when the discovered service belongs
        // to the credentials we generated.
        self.qr_ready = !self.qr_service.is_empty()
            && pairing
                .iter()
                .any(|service| service.name.starts_with(self.qr_service.as_str()));
        Ok(())
    }

    /// Generate fresh QR pairing credentials and their QR matrix. The payload
    /// is Android's `WIFI:T:ADB;S:<service>;P:<password>;;` descriptor.
    pub fn start_qr_pairing(&mut self) -> Result<(), String> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0);
        let seed = now ^ ((std::process::id() as u64) << 32);
        let password = crate::apkshare::token(seed);
        let service = format!("adb-{}", &password[..8]);
        let payload = format!("WIFI:T:ADB;S:{service};P:{password};;");
        let code = qrcode::QrCode::new(payload.as_bytes())
            .map_err(|e| format!("QR generation failed: {e}"))?;
        let rendered = code
            .render::<char>()
            .quiet_zone(false)
            .dark_color('#')
            .light_color(' ')
            .build();
        let modules: Vec<Vec<bool>> = rendered
            .lines()
            .map(|line| line.chars().map(|ch| ch == '#').collect())
            .collect();
        self.qr_modules = Some(modules);
        self.qr_service = service;
        self.qr_password = password;
        self.qr_ready = false;
        Ok(())
    }

    /// Pair using the QR credentials once discovery matched the service.
    pub fn pair_with_qr(&mut self) -> Result<(), String> {
        if !self.qr_ready {
            return Err("The pairing service has not been discovered yet.".to_string());
        }
        let port: u16 = self
            .wireless_pair_port
            .trim()
            .parse()
            .map_err(|_| "Pairing port must be a number.".to_string())?;
        let host = self.wireless_host.trim().to_string();
        crate::wireless::validate_connect(&host, port)?;
        let adb = self.wireless_adb()?;
        let output = crate::adb::pair(&adb, &host, port, &self.qr_password)?;
        self.wireless_state = crate::wireless::parse_pair_output(&output);
        Ok(())
    }

    /// Type text into the selected device from the IDE.
    pub fn send_device_text(&mut self) -> Result<(), String> {
        let (adb, serial) = self.device_target()?;
        let text = std::mem::take(&mut self.device_text);
        if text.is_empty() {
            return Ok(());
        }
        crate::adb::shell(&adb, &serial, &crate::device_input::key_text(&text))?;
        Ok(())
    }

    // ------------------------------------------------------------ apk sharing

    /// Serve one APK over the local network and remember its URL.
    pub fn share_apk(&mut self, apk: &Path) -> Result<(), String> {
        self.stop_share();
        let bytes =
            fs::read(apk).map_err(|e| format!("Could not read {}: {e}", apk.display()))?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        let seed = now ^ ((std::process::id() as u64) << 32) ^ bytes.len() as u64;
        let token = crate::apkshare::token(seed);
        let sha256 = crate::apkshare::sha256_hex(&bytes);
        let session = crate::apkshare::ShareSession {
            token: token.clone(),
            apk: apk.to_path_buf(),
            sha256: sha256.clone(),
            expires_at: now + 600,
            single_use: false,
            downloads: 0,
        };
        let server = crate::apkshare::ShareServer::start(session)?;
        self.share_info = Some(ShareInfo {
            url: crate::apkshare::share_url(&server.base_url(), &token),
            apk: apk.to_path_buf(),
            sha256,
            bytes: bytes.len() as u64,
        });
        self.share_server = Some(server);
        Ok(())
    }

    pub fn stop_share(&mut self) {
        if let Some(mut server) = self.share_server.take() {
            server.stop();
        }
        self.share_info = None;
    }

    /// Downloads counted by the running share server.
    pub fn share_downloads(&self) -> u32 {
        self.share_server
            .as_ref()
            .map(|server| server.downloads())
            .unwrap_or(0)
    }

    /// Open the Settings dialog (Ctrl+Alt+S).
    pub fn open_settings(&mut self) {
        self.settings_open = true;
    }

    /// Clamp and persist the editor settings (Apply/Close).
    pub fn apply_editor_settings(&mut self) {
        self.editor_settings = self.editor_settings.clone().clamped();
        save_editor_settings(&self.editor_settings);
    }

    /// Open the Keymap dialog.
    pub fn open_keymap(&mut self) {
        self.keymap_open = true;
        self.keymap_error = None;
        self.keymap_import.clear();
    }

    /// Persist the current bindings to the workspace settings.
    pub fn apply_keymap(&mut self) {
        save_keymap(&self.keymap);
    }

    /// Keep the selection in the clipboard ring when the editor copies/cuts.
    pub fn remember_selection_in_clipboard(&mut self) {
        let Some(doc) = self.doc() else {
            return;
        };
        let start = doc.caret.min(doc.anchor);
        let end = doc.caret.max(doc.anchor);
        if start == end {
            return;
        }
        let selected: String = doc.text.chars().skip(start).take(end - start).collect();
        self.clip_history.push(&selected);
    }

    /// Insert a clipboard-ring entry over the selection as one undo step.
    pub fn paste_clipboard_entry(&mut self, index: usize) {
        let Some(text) = self.clip_history.entries().get(index).cloned() else {
            return;
        };
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let old = doc.text.clone();
        let start = doc.caret.min(doc.anchor);
        let end = doc.caret.max(doc.anchor);
        let mut new: String = old.chars().take(start).collect();
        new.push_str(&text);
        new.extend(old.chars().skip(end));
        let before = doc.caret_state();
        doc.text = new;
        let caret = start + text.chars().count();
        doc.set_caret(caret, caret);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
        self.clipboard_open = false;
    }

    /// Remove unused imports from the active file (Ctrl+Alt+O).
    pub fn optimize_imports_active(&mut self) {
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let extension = doc.extension();
        let old = doc.text.clone();
        let unused = crate::imports::unused_imports(&old, &extension);
        if unused.is_empty() {
            return;
        }
        let lines: Vec<usize> = unused.iter().map(|import| import.line).collect();
        let new = crate::imports::remove_lines(&old, &lines);
        if new == old {
            return;
        }
        let before = doc.caret_state();
        doc.text = new;
        let (caret, anchor) = (doc.caret, doc.anchor);
        doc.set_caret(caret, anchor);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
    }

    // --------------------------------------------------------- device files

    fn device_target(&self) -> Result<(PathBuf, String), String> {
        let adb = crate::adb::locate(None)?;
        let serial = self
            .selected_device
            .clone()
            .ok_or_else(|| "Select a device first.".to_string())?;
        Ok((adb, serial))
    }

    /// Re-read the current device directory (Device Files tab).
    pub fn refresh_device_files(&mut self) {
        self.device_files.clear();
        self.device_files_error = None;
        self.device_files_loaded = true;
        let path = self.device_path.clone();
        let target = self.device_target();
        let (adb, serial) = match target {
            Ok(target) => target,
            Err(message) => {
                self.device_files_error = Some(message);
                return;
            }
        };
        let command = format!("ls -la {}", shell_quote(&path));
        match crate::adb::shell(&adb, &serial, &command) {
            Ok(output) => self.device_files = crate::adbfiles::parse_ls(&output),
            Err(message) => self.device_files_error = Some(message),
        }
    }

    pub fn device_up(&mut self) {
        self.device_path = crate::adbfiles::parent_path(&self.device_path);
        self.refresh_device_files();
    }

    /// Enter a directory or pull a file from the device listing.
    pub fn open_device_entry(&mut self, index: usize) {
        let Some(entry) = self.device_files.get(index).cloned() else {
            return;
        };
        if entry.directory {
            self.device_path = crate::adbfiles::join_path(&self.device_path, &entry.name);
            self.refresh_device_files();
            return;
        }
        let Ok((adb, serial)) = self.device_target() else {
            return;
        };
        let remote = crate::adbfiles::join_path(&self.device_path, &entry.name);
        let local = std::env::temp_dir()
            .join("rstudio-device")
            .join(&entry.name);
        if let Some(parent) = local.parent() {
            let _ = fs::create_dir_all(parent);
        }
        match crate::adb::pull(&adb, &serial, &remote, &local) {
            Ok(()) => self.request_file(&local),
            Err(message) => self.device_files_error = Some(message),
        }
    }

    // --------------------------------------------------------- gradle tasks

    /// Load `gradlew tasks --all` in the background and open the chooser.
    pub fn open_gradle_tasks(&mut self) {
        if self.gradle_tasks_rx.is_some() {
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        let wrapper = if cfg!(windows) {
            project.join("gradlew.bat")
        } else {
            project.join("gradlew")
        };
        if !wrapper.is_file() {
            self.banner = Some(Banner::Error(
                "No Gradle wrapper in this project.".to_string(),
            ));
            return;
        }
        let mut command = if cfg!(windows) {
            let mut command = Command::new("cmd.exe");
            command.arg("/C").arg(&wrapper);
            command
        } else {
            Command::new(&wrapper)
        };
        command.arg("tasks").arg("--all");
        self.gradle_tasks_rx = Some(spawn_output(project, command, |text| {
            Ok(crate::gradletasks::parse_tasks(&text))
        }));
        self.gradle_tasks_open = true;
        self.gradle_tasks_query.clear();
    }

    /// Run a task chosen in the Gradle tool window.
    pub fn run_gradle_task(&mut self, name: &str) -> Result<(), String> {
        self.gradle_tasks_open = false;
        self.custom_task = name.to_string();
        self.use_custom = true;
        self.run_active()
    }

    // ------------------------------------------------------------------ git

    /// Refresh the changed-file list in the background.
    pub fn refresh_git_status(&mut self) {
        if self.git_rx.is_some() {
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        let mut command = Command::new("git");
        command.arg("status").arg("--porcelain=v1");
        self.git_rx = Some(spawn_output(project, command, |text| {
            Ok(crate::gitparse::parse_status(&text))
        }));
    }

    /// Load the commit graph for the Git Log tab in the background.
    pub fn refresh_git_log(&mut self) {
        if self.git_log_rx.is_some() {
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        self.git_log_error = None;
        let mut command = Command::new("git");
        command.args(["log", "--graph", "--oneline", "--decorate", "-n", "200"]);
        self.git_log_rx = Some(spawn_output(project, command, |text| {
            Ok(crate::gitgraph::parse_log(&text))
        }));
    }

    /// Whether a `git log` is still running.
    pub fn git_log_loading(&self) -> bool {
        self.git_log_rx.is_some()
    }

    /// Whether the changed files of the selected commit are still loading.
    pub fn git_commit_loading(&self) -> bool {
        self.git_commit_rx.is_some()
    }

    /// Install a finished commit graph and reset the selection.
    pub fn install_git_log(&mut self, commits: Vec<crate::gitgraph::GraphCommit>) {
        self.git_log = commits;
        self.git_log_error = None;
        self.git_log_selected = None;
        self.git_commit_files.clear();
        self.git_commit_error = None;
    }

    /// Install a failed `git log` (not a repository, git missing, ...).
    pub fn install_git_log_error(&mut self, message: String) {
        self.git_log.clear();
        self.git_log_selected = None;
        self.git_commit_files.clear();
        self.git_log_error = Some(message);
    }

    /// Show the changed files of one commit, loaded in the background.
    pub fn select_git_commit(&mut self, index: usize) {
        let Some(commit) = self.git_log.get(index) else {
            return;
        };
        let hash = commit.hash.clone();
        self.git_log_selected = Some(index);
        self.git_commit_files.clear();
        self.git_commit_error = None;
        self.git_commit_rx = None;
        let Some(project) = self.project.clone() else {
            return;
        };
        let mut command = Command::new("git");
        command
            .arg("show")
            .arg("--name-status")
            .arg("--format=")
            .arg(&hash);
        self.git_commit_rx = Some(spawn_output(project, command, |text| {
            Ok(crate::gitgraph::parse_name_status(&text))
        }));
    }

    /// Install the changed files of the selected commit.
    pub fn install_git_commit_files(&mut self, changes: Vec<crate::gitgraph::FileChange>) {
        self.git_commit_files = changes;
        self.git_commit_error = None;
    }

    /// Open a path from the commit's file list, relative to the project.
    pub fn open_git_change(&mut self, path: &str) -> Result<(), String> {
        let full = match self.project.clone() {
            Some(project) => project.join(path),
            None => PathBuf::from(path),
        };
        if !full.exists() {
            return Err(format!("{} is not on disk (deleted or renamed)", path));
        }
        self.open_at_line(&full, 1);
        Ok(())
    }

    // --------------------------------------------------------- apk analyzer

    /// Parse a picked APK/AAB/ZIP and open the analyzer.
    pub fn load_apk(&mut self, path: &Path) {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) => {
                self.banner = Some(Banner::Error(format!(
                    "Could not read {}: {e}",
                    path.display()
                )));
                return;
            }
        };
        match crate::apkentries::entries(&bytes) {
            Ok(entries) => {
                self.apk_entries = entries;
                self.apk_path = Some(path.to_path_buf());
                self.apk_analyzer_open = true;
            }
            Err(message) => self.banner = Some(Banner::Error(message)),
        }
    }

    pub fn gradle_tasks_loading(&self) -> bool {
        self.gradle_tasks_rx.is_some()
    }

    pub fn reload_gradle_tasks(&mut self) {
        self.gradle_tasks_rx = None;
        self.open_gradle_tasks();
    }

    // ------------------------------------------------------- device manager

    /// Re-read SDK, devices and AVDs for the Device Manager.
    pub fn refresh_device_manager(&mut self) {
        self.device_manager_error = None;
        match crate::sdk::discover(None) {
            Ok(location) => {
                self.sdk_location = Some(location);
                self.sdk_error = None;
            }
            Err(message) => {
                self.sdk_location = None;
                self.sdk_error = Some(message);
                return;
            }
        }
        let Some(sdk) = self.sdk_location.clone() else {
            self.device_manager_error =
                Some("Android SDK location not configured".to_string());
            return;
        };
        if let Some(adb) = sdk.adb.clone() {
            match crate::adb::devices_long(&adb) {
                Ok(output) => {
                    self.device_infos = crate::devices::parse_devices(&output);
                    self.devices = self
                        .device_infos
                        .iter()
                        .map(|info| crate::adb::Device {
                            serial: info.serial.clone(),
                            state: match info.state {
                                crate::devices::DeviceState::Online => "device",
                                crate::devices::DeviceState::Unauthorized => "unauthorized",
                                crate::devices::DeviceState::Offline => "offline",
                                _ => "offline",
                            }
                            .to_string(),
                        })
                        .collect();
                    self.devices_loaded = true;
                    self.device_error = None;
                }
                Err(message) => self.device_error = Some(message),
            }
            // Resolve the AVD behind each emulator serial instead of assuming
            // the first emulator is emulator-5554.
            for index in 0..self.device_infos.len() {
                if self.device_infos[index].kind != crate::devices::DeviceKind::Emulator {
                    continue;
                }
                let serial = self.device_infos[index].serial.clone();
                if let Ok(output) = crate::adb::avd_name(&adb, &serial) {
                    self.device_infos[index].avd = crate::devices::avd_name_from_console(&output);
                }
            }
        }
        if let Some(emulator) = sdk.emulator.as_deref() {
            match list_avds(emulator) {
                Ok(names) => self.avd_names = names,
                Err(message) => self.device_manager_error = Some(message),
            }
        }
    }

    /// Launch one AVD in an external emulator window.
    pub fn launch_avd(&mut self, avd: &str) -> Result<(), String> {
        if self.emulator_running(avd) {
            return Err(format!("{avd} is already running"));
        }
        let sdk = self
            .sdk_location
            .as_ref()
            .ok_or("No Android SDK configured")?;
        let emulator = sdk
            .emulator
            .as_ref()
            .ok_or("emulator.exe was not found in the SDK")?;
        let args = crate::emulator::launch_args(avd, false);
        let mut command = Command::new(emulator);
        command
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // Hide the console; the emulator draws its own window.
            command.creation_flags(0x0800_0000);
        }
        let child = command
            .spawn()
            .map_err(|e| format!("could not launch emulator: {e}"))?;
        let mut launch = crate::emulator::EmulatorLaunch::new(avd);
        launch.apply(crate::emulator::EmulatorEvent::ProcessStarted);
        self.emulator_processes.push((launch, child));
        Ok(())
    }

    /// Whether an AVD is running, launched here or already attached.
    pub fn emulator_running(&self, avd: &str) -> bool {
        self.emulator_processes
            .iter()
            .any(|(launch, _)| launch.avd == avd && launch.is_busy())
            || self
                .device_infos
                .iter()
                .any(|device| device.avd.as_deref() == Some(avd))
    }

    /// State of one AVD launch, if this session launched it.
    pub fn emulator_state(&self, avd: &str) -> Option<crate::emulator::EmulatorState> {
        self.emulator_processes
            .iter()
            .find(|(launch, _)| launch.avd == avd)
            .map(|(launch, _)| launch.state)
    }

    /// Stop one emulator through its adb serial.
    pub fn stop_avd(&mut self, avd: &str) -> Result<(), String> {
        let serial = self
            .device_infos
            .iter()
            .find(|device| {
                device.avd.as_deref() == Some(avd)
                    && device.kind == crate::devices::DeviceKind::Emulator
            })
            .map(|device| device.serial.clone())
            .or_else(|| {
                self.emulator_processes
                    .iter()
                    .find(|(launch, _)| launch.avd == avd)
                    .and_then(|(launch, _)| launch.serial.clone())
            })
            .ok_or_else(|| format!("No running emulator for {avd}"))?;
        let sdk = self
            .sdk_location
            .as_ref()
            .ok_or("No Android SDK configured")?;
        let adb = sdk.adb.as_ref().ok_or("adb.exe was not found in the SDK")?;
        crate::adb::emu_kill(adb, &serial)?;
        if let Some((launch, _)) = self
            .emulator_processes
            .iter_mut()
            .find(|(launch, _)| launch.avd == avd)
        {
            launch.apply(crate::emulator::EmulatorEvent::StopRequested);
        }
        Ok(())
    }

    // ----------------------------------------------------------- wireless

    pub fn open_wireless_pairing(&mut self) {
        self.wireless_open = true;
        self.wireless_state = crate::wireless::PairState::Idle;
    }

    /// Pair over Wi-Fi. The code goes to adb's stdin and is never logged.
    pub fn pair_wireless(&mut self) -> Result<(), String> {
        let port: u16 = self
            .wireless_pair_port
            .trim()
            .parse()
            .map_err(|_| "Pairing port must be a number.".to_string())?;
        let input = crate::wireless::PairingInput {
            host: self.wireless_host.trim().to_string(),
            port,
            code: self.wireless_code.trim().to_string(),
        };
        crate::wireless::validate_pairing(&input)?;
        let adb = self.wireless_adb()?;
        self.wireless_state = crate::wireless::PairState::Pairing;
        let output = crate::adb::pair(&adb, &input.host, input.port, &input.code)?;
        self.wireless_state = crate::wireless::parse_pair_output(&output);
        Ok(())
    }

    /// Connect to the paired device on the connection port.
    pub fn connect_wireless(&mut self) -> Result<(), String> {
        let port: u16 = self
            .wireless_connect_port
            .trim()
            .parse()
            .map_err(|_| "Connection port must be a number.".to_string())?;
        let host = self.wireless_host.trim().to_string();
        crate::wireless::validate_connect(&host, port)?;
        let adb = self.wireless_adb()?;
        let output = crate::adb::connect(&adb, &format!("{host}:{port}"))?;
        self.wireless_state = crate::wireless::parse_connect_output(&output);
        Ok(())
    }

    fn wireless_adb(&self) -> Result<PathBuf, String> {
        self.sdk_location
            .as_ref()
            .and_then(|sdk| sdk.adb.clone())
            .or_else(|| crate::adb::locate(None).ok())
            .ok_or_else(|| "adb.exe not found".to_string())
    }

    // ------------------------------------------------------------ avd wizard

    /// Open the Create Virtual Device wizard with the installed images.
    pub fn open_avd_wizard(&mut self) {
        self.avd_wizard_error = None;
        self.avd_wizard_images = self
            .sdk_location
            .as_ref()
            .map(|sdk| crate::avd::system_images(&sdk.root))
            .unwrap_or_default();
        if self.avd_wizard_profiles.is_empty() {
            self.avd_wizard_profiles =
                crate::avd::parse_hardware_profiles(DEFAULT_HARDWARE_PROFILES);
        }
        self.avd_wizard_image = 0;
        self.avd_wizard_profile = 0;
        self.avd_wizard_open = true;
    }

    /// Write the new AVD from the wizard values. Never overwrites one.
    pub fn create_avd(&mut self) -> Result<(), String> {
        let name = self.avd_wizard_name.trim().to_string();
        crate::avd::validate_name(&name)?;
        crate::avd::validate_ram(self.avd_wizard_ram)?;
        let image = self
            .avd_wizard_images
            .get(self.avd_wizard_image)
            .cloned()
            .ok_or_else(|| "Choose a system image.".to_string())?;
        let profile = self
            .avd_wizard_profiles
            .get(self.avd_wizard_profile)
            .cloned()
            .ok_or_else(|| "Choose a hardware profile.".to_string())?;
        let avd_dir = self.avd_home.join(format!("{name}.avd"));
        let ini_path = self.avd_home.join(format!("{name}.ini"));
        if avd_dir.exists() || ini_path.exists() {
            return Err(format!("An AVD named {name} already exists."));
        }
        fs::create_dir_all(&avd_dir)
            .map_err(|e| format!("Could not create {}: {e}", avd_dir.display()))?;
        let config = crate::avd::config_ini(
            &name,
            &image,
            self.avd_wizard_ram,
            self.avd_wizard_cores,
            &profile,
        );
        fs::write(avd_dir.join("config.ini"), config)
            .map_err(|e| format!("Could not write config.ini: {e}"))?;
        let ini = format!(
            "avd.ini.encoding=UTF-8\npath={}\npath.rel=avd\\{name}.avd\ntarget={}\n",
            avd_dir.display(),
            image.api
        );
        fs::write(&ini_path, ini).map_err(|e| format!("Could not write {name}.ini: {e}"))?;
        self.avd_wizard_open = false;
        // Only re-read devices when an SDK session already exists; a headless
        // test never touches the real one.
        if self.sdk_location.is_some() {
            self.refresh_device_manager();
        }
        Ok(())
    }

    // --------------------------------------------------------- scratch files

    /// Create a scratch file outside the project and open it.
    pub fn new_scratch_file(&mut self, extension: &str) -> Result<(), String> {
        let name = self.scratch.create("scratch", extension);
        fs::create_dir_all(&self.scratch_dir)
            .map_err(|e| format!("Could not create scratch folder: {e}"))?;
        let path = self.scratch_dir.join(&name);
        fs::write(&path, "").map_err(|e| format!("Could not write {name}: {e}"))?;
        self.request_file(&path);
        Ok(())
    }

    // --------------------------------------------------------------- blame

    /// Load git blame for the active file in the background.
    pub fn open_blame(&mut self) {
        if self.blame_rx.is_some() {
            return;
        }
        let Some(project) = self.project.clone() else {
            self.banner = Some(Banner::Error("Open a project first.".to_string()));
            return;
        };
        let Some(path) = self.doc().map(|doc| doc.path.clone()) else {
            return;
        };
        let mut command = Command::new("git");
        command.arg("blame").arg("--line-porcelain").arg(&path);
        self.blame_rx = Some(spawn_output(project, command, |text| Ok(text)));
        self.blame_open = true;
        self.blame_lines.clear();
    }

    /// Parse a JaCoCo XML report and open the Coverage window.
    pub fn load_coverage(&mut self, path: &Path) {
        match fs::read_to_string(path) {
            Ok(xml) => {
                self.coverage_report = Some(crate::coverage::parse_jacoco(&xml));
                self.coverage_title = path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                self.coverage_open = true;
            }
            Err(e) => {
                self.banner = Some(Banner::Error(format!(
                    "Could not read coverage report: {e}"
                )));
            }
        }
    }

    /// Keep or remove lines matching the filter query (selection or file).
    pub fn filter_lines(&mut self, keep: bool) {
        let query = self.line_filter_query.clone();
        if query.trim().is_empty() {
            return;
        }
        {
            let Some(doc) = self.doc_mut() else {
                return;
            };
            let old = doc.text.clone();
            let start = doc.caret.min(doc.anchor);
            let end = doc.caret.max(doc.anchor);
            let (from, to) = if start == end {
                (0, old.chars().count())
            } else {
                (start, end)
            };
            let selected: String = old.chars().skip(from).take(to - from).collect();
            let changed = if keep {
                crate::linefilter::keep_lines_containing(&selected, &query, false)
            } else {
                crate::linefilter::remove_lines_containing(&selected, &query, false)
            };
            if changed != selected {
                let mut new: String = old.chars().take(from).collect();
                new.push_str(&changed);
                new.extend(old.chars().skip(to));

                let before = doc.caret_state();
                doc.text = new;
                let (caret, anchor) = (doc.caret, doc.anchor);
                doc.set_caret(caret, anchor);
                let after = doc.caret_state();
                doc.record_command(&old, before, after);
            }
        }
        self.line_filter_open = false;
    }

    /// Export the active Markdown file to HTML beside it and open the result.
    pub fn export_markdown_html(&mut self) -> Result<PathBuf, String> {
        let Some(doc) = self.doc() else {
            return Err("Open a Markdown file first.".to_string());
        };
        if doc.extension() != "md" {
            return Err("Open a Markdown file first.".to_string());
        }
        let source = doc.path.clone();
        let html = crate::markdownexport::to_html(&doc.text);
        let target = source.with_extension("html");
        fs::write(&target, html)
            .map_err(|e| format!("Could not write {}: {e}", target.display()))?;
        self.request_file(&target);
        Ok(target)
    }

    // ------------------------------------------------------- layout editor

    /// Select one element from the layout tree/preview and load its attributes.
    pub fn select_layout_element(&mut self, index: usize) {
        self.layout_editor.select(index);
        self.sync_layout_attributes();
    }

    fn sync_layout_attributes(&mut self) {
        let element = self.layout_editor.selected().cloned();
        let text = self.doc().map(|doc| doc.text.clone());
        let (Some(element), Some(text)) = (element, text) else {
            self.layout_attr_text.clear();
            self.layout_attr_padding.clear();
            self.layout_attr_orientation.clear();
            return;
        };
        let value = |name: &str| {
            crate::xmlattr::attribute(&text, element.start, name)
                .map(|attribute| attribute.value)
                .unwrap_or_default()
        };
        self.layout_attr_text = value("android:text");
        self.layout_attr_padding = value("android:padding");
        self.layout_attr_orientation = value("android:orientation");
    }

    /// Replace one attribute of the selected element as one undo step.
    pub fn apply_layout_attribute(&mut self, name: &str, value: &str) -> Result<(), String> {
        crate::layout_props::validate(name, value)?;
        let Some(element) = self.layout_editor.selected().cloned() else {
            return Err("Select an element first.".to_string());
        };
        let Some(doc) = self.doc_mut() else {
            return Ok(());
        };
        let old = doc.text.clone();
        let Some(new) = crate::xmlattr::set_attribute(&old, element.start, name, value) else {
            return Err("Could not edit that element.".to_string());
        };
        if new == old {
            return Ok(());
        }
        let before = doc.caret_state();
        doc.text = new;
        let (caret, anchor) = (doc.caret, doc.anchor);
        doc.set_caret(caret, anchor);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
        Ok(())
    }

    /// Re-map the layout selection onto the current XML document.
    pub fn refresh_layout_elements(&mut self) {
        let Some(text) = self.doc().map(|doc| doc.text.clone()) else {
            return;
        };
        let elements: Vec<crate::layout_editor::ElementRef> = crate::xmlattr::elements(&text)
            .into_iter()
            .map(|element| crate::layout_editor::ElementRef {
                tag: element.tag,
                id: element.id,
                start: element.start,
                end: element.end,
            })
            .collect();
        if elements.is_empty() {
            return;
        }
        if self.layout_editor.elements().is_empty() {
            self.layout_editor.refresh(elements);
        } else {
            self.layout_editor.after_edit(elements);
        }
    }

    // ------------------------------------------------------------ debugger

    /// Toggle a breakpoint on the active file's line (gutter click).
    pub fn toggle_breakpoint_at_line(&mut self, line: usize) {
        let Some(path) = self.doc().map(|doc| doc.path.clone()) else {
            return;
        };
        self.debug.toggle_breakpoint(&path, line);
    }

    /// Breakpoint lines for one file, for the gutter.
    pub fn breakpoints_for(&self, path: &Path) -> Vec<usize> {
        self.debug
            .breakpoints
            .iter()
            .filter(|breakpoint| breakpoint.path == path)
            .map(|breakpoint| breakpoint.line)
            .collect()
    }

    /// Attach to the running app's JVM over JDWP and report the VM identity.
    /// This is the working attach slice: the session stack (client, values,
    /// model) is in place; breakpoint delivery and stepping are the next
    /// increment.
    pub fn start_debug(&mut self) -> Result<String, String> {
        let serial = self
            .selected_device
            .clone()
            .ok_or_else(|| "Select a device first.".to_string())?;
        let config = self
            .configs
            .get(self.selected_config)
            .cloned()
            .ok_or_else(|| "Sync the project and pick a run configuration first.".to_string())?;
        let adb = crate::adb::locate(None)?;
        let pid = crate::adb::pid_of(&adb, &serial, &config.application_id)?.ok_or_else(|| {
            format!(
                "{} is not running on {serial}. Launch it first.",
                config.application_id
            )
        })?;
        self.debug_pid = Some(pid);
        let port = 27183u16;
        crate::adb::forward(&adb, &serial, port, &format!("jdwp:{pid}"))?;
        let result = (|| -> Result<String, String> {
            let transport =
                crate::jdwp_transport::TcpTransport::connect(&format!("127.0.0.1:{port}"))?;
            let mut client = crate::debugger_client::DebuggerClient::new(transport);
            client.handshake()?;
            let version = client.execute(1, 1, &[])?;
            let mut reader = crate::jdwp::Reader::new(&version);
            let description = reader.string()?;
            let _major = reader.u4()?;
            let _minor = reader.u4()?;
            let vm_version = reader.string()?;
            let vm_name = reader.string()?;
            Ok(format!(
                "{vm_name} {vm_version} ({description}) - attached to pid {pid}"
            ))
        })();
        let _ = crate::adb::forward_remove(&adb, &serial, port);
        result
    }

    /// ART reports 8-byte ids over JDWP; the attach flow does not negotiate
    /// `IDSizes` yet, so the command builders use this default.
    const DEBUG_ID_SIZE: usize = 8;

    /// True while the debug session holds a JDWP conversation worth talking to.
    fn debug_connected(&self) -> bool {
        matches!(
            self.debug.state,
            crate::debugger::SessionState::Attaching
                | crate::debugger::SessionState::WaitingForVm
                | crate::debugger::SessionState::Running
                | crate::debugger::SessionState::Paused
                | crate::debugger::SessionState::Suspended
        )
    }

    /// Set a friendly error when no debugger is attached.
    ///
    /// Returns `true` when the action must stop: the debug actions never
    /// panic just because the user pressed them too early.
    fn debug_blocked(&mut self, action: &str) -> bool {
        if self.debug_connected() {
            return false;
        }
        self.debug_error = Some(format!(
            "{action} needs a running debugger: launch the app and press Debug first."
        ));
        true
    }

    /// Run one single-step action and report why it could not be sent.
    fn debug_step(
        &mut self,
        action: &str,
        step: fn(&crate::debugger::DebugSession, usize) -> Option<crate::debugger::JdwpCommand>,
    ) {
        if self.debug_blocked(action) {
            return;
        }
        if step(&self.debug, Self::DEBUG_ID_SIZE).is_some() {
            self.debug_error = None;
        } else {
            self.debug_error = Some(format!("{action} needs a paused thread."));
        }
    }

    /// Step one line over the current call.
    pub fn debug_step_over(&mut self) {
        self.debug_step("Step Over", crate::debugger::DebugSession::step_over);
    }

    /// Step one line into the next call.
    pub fn debug_step_into(&mut self) {
        self.debug_step("Step Into", crate::debugger::DebugSession::step_into);
    }

    /// Step out of the current method.
    pub fn debug_step_out(&mut self) {
        self.debug_step("Step Out", crate::debugger::DebugSession::step_out);
    }

    /// Resume the paused thread.
    pub fn debug_resume(&mut self) {
        if self.debug_blocked("Resume") {
            return;
        }
        if self.debug.resume(Self::DEBUG_ID_SIZE).is_some() {
            self.debug_error = None;
        } else {
            self.debug_error = Some("Resume needs a paused thread.".to_string());
        }
    }

    /// End the debug session and clear its event requests.
    pub fn debug_stop(&mut self) {
        if self.debug_blocked("Stop") {
            return;
        }
        self.debug.stop();
        self.debug_error = None;
    }

    /// Select a call-stack frame, clamped to the frames that exist.
    ///
    /// Returns `false` when the stack is empty, because there is nothing to
    /// select and the command would be meaningless.
    pub fn select_debug_frame(&mut self, index: usize) -> bool {
        if self.debug.frames.is_empty() {
            self.debug_error = Some("No stack frames: pause on a breakpoint first.".to_string());
            return false;
        }
        let index = index.min(self.debug.frames.len() - 1);
        let selected = self.debug.select_frame(index);
        if selected {
            self.debug_error = None;
        }
        selected
    }

    /// Request the selected frame's locals from the debugger.
    pub fn debug_refresh_locals(&mut self) {
        if self.debug_blocked("Refresh Locals") {
            return;
        }
        match self.debug.request_locals(&[], Self::DEBUG_ID_SIZE) {
            // The request is built; its reply fills the view through
            // DebugSession::store_locals once the event loop is wired.
            Some(_) => self.debug_error = None,
            None => {
                self.debug_error =
                    Some("Select a paused frame to refresh its variables.".to_string())
            }
        }
    }

    /// Evaluate the expression input against the selected frame.
    ///
    /// The command is built here; its reply is fed back through
    /// `DebugSession::store_evaluation`. Without a connection or a paused
    /// thread this reports a friendly error instead of panicking.
    pub fn debug_evaluate(&mut self) {
        let expression = self.debug_expression.trim().to_string();
        if expression.is_empty() {
            self.debug_error = Some("Type an expression to evaluate.".to_string());
            return;
        }
        if self.debug_blocked("Evaluate") {
            return;
        }
        let Some(thread) = self.debug.paused_thread else {
            self.debug_error = Some("Evaluate needs a paused thread.".to_string());
            return;
        };
        match self
            .debug
            .evaluate(self.debug.selected_frame, thread, &expression, Self::DEBUG_ID_SIZE)
        {
            Some(_) => self.debug_error = None,
            None => {
                self.debug_error =
                    Some("Select a paused frame to evaluate an expression.".to_string())
            }
        }
    }

    /// Add the expression input to the watches list.
    ///
    /// Returns `false` for an empty or duplicate expression, with the reason
    /// in `debug_error`.
    pub fn debug_add_watch(&mut self) -> bool {
        let expression = self.debug_expression.trim().to_string();
        if expression.is_empty() {
            self.debug_error = Some("Type an expression to add as a watch.".to_string());
            return false;
        }
        if self.watches.iter().any(|watch| watch == &expression) {
            self.debug_error = Some(format!("Watch already exists: {expression}"));
            return false;
        }
        self.watches.push(expression);
        self.watch_results.push(None);
        self.debug_error = None;
        true
    }

    /// Remove one watch and its stored result. Out-of-range indexes are a
    /// no-op so a stale UI row cannot panic the app.
    pub fn debug_remove_watch(&mut self, index: usize) -> bool {
        if index >= self.watches.len() {
            return false;
        }
        self.watches.remove(index);
        self.watch_results.remove(index);
        true
    }

    /// Re-evaluate every watch against the selected frame.
    ///
    /// Returns the JDWP commands to send; each reply is stored through
    /// [`Self::store_watch_result`]. Without a paused frame this reports a
    /// friendly error and returns no commands.
    pub fn debug_evaluate_watches(&mut self) -> Vec<crate::debugger::JdwpCommand> {
        self.watch_results = vec![None; self.watches.len()];
        if self.watches.is_empty() {
            self.debug_error = Some("Add a watch first.".to_string());
            return Vec::new();
        }
        if self.debug_blocked("Evaluate Watches") {
            return Vec::new();
        }
        let Some(thread) = self.debug.paused_thread else {
            self.debug_error = Some("Evaluate Watches needs a paused thread.".to_string());
            return Vec::new();
        };
        let mut commands = Vec::new();
        for watch in &self.watches {
            if let Some(command) =
                self.debug
                    .evaluate(self.debug.selected_frame, thread, watch, Self::DEBUG_ID_SIZE)
            {
                commands.push(command);
            }
        }
        if commands.is_empty() {
            self.debug_error =
                Some("Select a paused frame to evaluate watches.".to_string());
        } else {
            self.debug_error = None;
        }
        commands
    }

    /// Store the decoded `StackFrame.Evaluate` reply of one watch.
    pub fn store_watch_result(
        &mut self,
        index: usize,
        payload: &[u8],
        id_size: usize,
    ) -> Result<(), String> {
        if index >= self.watches.len() {
            return Err(format!("watch index {index} is out of range"));
        }
        let value = crate::debugger::parse_evaluation(payload, id_size)?;
        self.watch_results[index] = Some(value);
        Ok(())
    }

    /// Record a JDWP error string for one watch.
    pub fn store_watch_error(&mut self, index: usize, error: String) -> bool {
        match self.watch_results.get_mut(index) {
            Some(result) => {
                *result = Some(error);
                true
            }
            None => false,
        }
    }

    /// Facts for the Debug tab's Memory box.
    ///
    /// The JDWP client does not query `VirtualMachine.Capabilities`, so no
    /// capability string is shown; the process id is only known after an
    /// attach and the rest comes from the suspended stack.
    pub fn debug_memory_info(&self) -> DebugMemoryInfo {
        DebugMemoryInfo {
            process_id: self.debug_pid,
            thread_id: self.debug.paused_thread,
            frame_count: self.debug.frames.len(),
            variable_count: self.debug.variables.len(),
            selected_frame: self.debug.selected_frame,
        }
    }
}

/// AVD names installed in the SDK, from `emulator -list-avds`.
fn list_avds(emulator: &Path) -> Result<Vec<String>, String> {
    let output = Command::new(emulator)
        .arg("-list-avds")
        .output()
        .map_err(|e| format!("could not run emulator: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "emulator -list-avds failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('[') && !line.contains("INFO"))
        .map(str::to_string)
        .collect())
}

/// A few built-in hardware profiles, in the emulator's devices XML shape.
const DEFAULT_HARDWARE_PROFILES: &str = r#"<devices>
  <device id="pixel_10a" name="Pixel 10a" width="1080" height="2424" density="420"></device>
  <device id="medium_phone" name="Medium Phone"><skin width="1080" height="2400" density="420"></skin></device>
  <device id="tablet" name="Tablet" width="1600" height="2560" density="320"></device>
</devices>"#;

/// Where AVDs live; `ANDROID_AVD_HOME` wins over the user default.
fn avd_home() -> PathBuf {
    std::env::var_os("ANDROID_AVD_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(|home| PathBuf::from(home).join(".android").join("avd"))
        })
        .unwrap_or_else(|| PathBuf::from(".android").join("avd"))
}

/// Scratch files live in the app data folder, never in the project.
fn default_scratch_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(|base| PathBuf::from(base).join("RustStudio").join("scratch"))
        .unwrap_or_else(|| std::env::temp_dir().join("rstudio-scratch"))
}

// ------------------------------------------------------------ local history

fn default_history_root() -> Option<PathBuf> {
    let base = std::env::var("APPDATA").ok()?;
    Some(PathBuf::from(base).join("RustStudio").join("local-history"))
}

/// Crash-recovery snapshots live beside the workspace settings, split per
/// project so opening another project never offers the wrong files.
fn default_recovery_root() -> Option<PathBuf> {
    let base = std::env::var("APPDATA").ok()?;
    Some(PathBuf::from(base).join("RustStudio").join("recovery"))
}

/// Stable per-file directory name: readable prefix plus a path hash.
fn history_key(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{name}-{:016x}", text_hash(&path.display().to_string()))
}

/// Copy `text` into the history store before the file is overwritten.
fn snapshot_file(root: &Path, path: &Path, text: &str) -> Option<PathBuf> {
    let dir = root.join(history_key(path));
    fs::create_dir_all(&dir).ok()?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as u64;
    let mut file = dir.join(format!("{stamp}.txt"));
    let mut counter = 0;
    while file.exists() {
        counter += 1;
        file = dir.join(format!("{stamp}-{counter}.txt"));
    }
    fs::write(&file, text).ok()?;
    prune_history(&dir, 50);
    Some(file)
}

/// Keep only the newest `keep` revisions in one history directory.
fn prune_history(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(u64, PathBuf)> = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            if !path.is_file() {
                return None;
            }
            let stamp = entry
                .file_name()
                .to_string_lossy()
                .split(['-', '.'])
                .next()?
                .parse()
                .ok()?;
            Some((stamp, path))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in files.into_iter().skip(keep) {
        let _ = fs::remove_file(path);
    }
}

/// Stored revisions of `path`, newest first.
fn list_history(root: &Path, path: &Path) -> Vec<HistoryEntry> {
    let dir = root.join(history_key(path));
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<HistoryEntry> = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let file = entry.path();
            if !file.is_file() {
                return None;
            }
            let stamp = entry
                .file_name()
                .to_string_lossy()
                .split(['-', '.'])
                .next()?
                .parse()
                .ok()?;
            let bytes = entry.metadata().ok()?.len() as usize;
            Some(HistoryEntry {
                path: file,
                stamp,
                bytes,
            })
        })
        .collect();
    out.sort_by(|a, b| b.stamp.cmp(&a.stamp));
    out
}

/// UTC timestamp for the history list, without a date-time dependency.
pub fn format_timestamp(millis: u64) -> String {
    let seconds = millis / 1000;
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    let (hour, minute, second) = (rest / 3600, (rest % 3600) / 60, rest % 60);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

/// The first char index where a line starts a comment, ignoring markers that
/// only appear inside string literals (a URL's `//`, for example).
fn comment_start(line: &str) -> Option<usize> {
    let chars: Vec<char> = line.chars().collect();
    let mut index = 0;
    let mut quote: Option<char> = None;
    while index < chars.len() {
        let ch = chars[index];
        if let Some(q) = quote {
            if ch == '\\' {
                index += 2;
                continue;
            }
            if ch == q {
                quote = None;
            }
            index += 1;
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            index += 1;
            continue;
        }
        if ch == '/' && matches!(chars.get(index + 1), Some('/') | Some('*')) {
            return Some(index);
        }
        if ch == '#' {
            return Some(index);
        }
        if ch == '<' && chars.get(index + 1) == Some(&'!') && chars.get(index + 2) == Some(&'-') {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// TODO-style markers that appear inside a comment, with their line numbers.
pub fn todo_items_in(path: &Path, text: &str) -> Vec<TodoItem> {
    const MARKERS: &[&str] = &["TODO", "FIXME", "HACK", "XXX"];
    let mut items = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let upper = line.to_ascii_uppercase();
        let Some((byte_position, marker)) = MARKERS
            .iter()
            .filter_map(|marker| upper.find(marker).map(|position| (position, *marker)))
            .min_by_key(|(position, _)| *position)
        else {
            continue;
        };
        let marker_column = line[..byte_position].chars().count();
        let in_comment = match comment_start(line) {
            Some(comment) => comment < marker_column,
            // Continuation lines of a block comment start with `*`.
            None => line.trim_start().starts_with('*'),
        };
        if !in_comment {
            continue;
        }
        items.push(TodoItem {
            path: path.to_path_buf(),
            line: index + 1,
            marker: marker.to_string(),
            text: line.trim().chars().take(120).collect(),
        });
    }
    items
}

/// Quote one value for a POSIX shell command line (adb shell runs one).
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Run `command` in `directory` on a worker thread, then map its combined
/// output text through `parse`. Used by the Gradle task list and the git status
/// panel so the window never blocks on either tool.
fn spawn_output<T: Send + 'static>(
    directory: PathBuf,
    mut command: Command,
    parse: impl FnOnce(String) -> Result<T, String> + Send + 'static,
) -> Receiver<Result<T, String>> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        let result = command
            .current_dir(&directory)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("could not run command: {e}"))
            .and_then(|output| {
                let mut text = String::from_utf8_lossy(&output.stdout).to_string();
                text.push_str(&String::from_utf8_lossy(&output.stderr));
                if output.status.success() {
                    parse(text)
                } else {
                    Err(format!(
                        "command failed: {}",
                        text.lines().last().unwrap_or("unknown error")
                    ))
                }
            });
        let _ = tx.send(result);
    });
    rx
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

// ------------------------------------------------- refactors and generation

/// One entry of the Alt+Enter intention menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intention {
    Generate,
    ExtractVariable,
    ExtractMethod,
    Inline,
    ChangeSignature,
}

impl Intention {
    pub fn label(self) -> &'static str {
        match self {
            Intention::Generate => "Generate…",
            Intention::ExtractVariable => "Extract Variable…",
            Intention::ExtractMethod => "Extract Method…",
            Intention::Inline => "Inline",
            Intention::ChangeSignature => "Change Signature…",
        }
    }
}

/// One entry of the Generate menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenerateAction {
    Constructor,
    GettersAndSetters,
    Getters,
    Setters,
    OverrideMethods,
    ImplementMethods,
}

impl GenerateAction {
    pub const ALL: [GenerateAction; 6] = [
        GenerateAction::Constructor,
        GenerateAction::GettersAndSetters,
        GenerateAction::Getters,
        GenerateAction::Setters,
        GenerateAction::OverrideMethods,
        GenerateAction::ImplementMethods,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GenerateAction::Constructor => "Constructor",
            GenerateAction::GettersAndSetters => "Getters and Setters",
            GenerateAction::Getters => "Getters",
            GenerateAction::Setters => "Setters",
            GenerateAction::OverrideMethods => "Override Methods…",
            GenerateAction::ImplementMethods => "Implement Methods…",
        }
    }
}

/// Which refactoring the shared name dialog runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefactorKind {
    ExtractVariable,
    ExtractMethod,
    ChangeSignature,
}

/// A method offered by Override/Implement Methods.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MethodCandidate {
    pub name: String,
    /// Parameter name and type, in declaration order.
    pub params: Vec<(String, String)>,
    pub return_type: Option<String>,
    /// Interface or abstract member: the stub has no `super` call.
    pub implement: bool,
    /// The supertype this came from, shown beside the signature.
    pub origin: String,
}

impl MethodCandidate {
    /// Signature shown in the chooser, e.g. `onCreate(savedInstanceState: Bundle?)`.
    pub fn label(&self) -> String {
        let params: Vec<String> = self
            .params
            .iter()
            .map(|(name, ty)| format!("{name}: {ty}"))
            .collect();
        match &self.return_type {
            Some(ret) => format!("{}({}): {ret}", self.name, params.join(", ")),
            None => format!("{}({})", self.name, params.join(", ")),
        }
    }
}

/// The languages the refactorings understand. Everything else is refused
/// rather than given half-parsed code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CodeLanguage {
    Kotlin,
    Java,
}

impl CodeLanguage {
    fn is_kotlin(self) -> bool {
        matches!(self, CodeLanguage::Kotlin)
    }
}

fn code_language(extension: &str) -> Option<CodeLanguage> {
    match extension {
        "kt" | "kts" => Some(CodeLanguage::Kotlin),
        "java" => Some(CodeLanguage::Java),
        _ => None,
    }
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

/// Whether `name` is usable as an identifier.
pub fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first == '_' || first.is_alphabetic() => {}
        _ => return false,
    }
    chars.all(is_word_char)
}

/// Byte offset of a character offset.
fn byte_of_char(text: &str, offset: usize) -> usize {
    text.char_indices()
        .nth(offset)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
}

/// Character offset of a byte offset.
fn char_of_byte(text: &str, byte: usize) -> usize {
    text[..byte.min(text.len())].chars().count()
}

/// The characters in `start..end` (character offsets).
fn char_range(text: &str, start: usize, end: usize) -> String {
    text.chars()
        .skip(start)
        .take(end.saturating_sub(start))
        .collect()
}

/// Replace the characters in `start..end` (character offsets).
fn replace_chars(text: &str, start: usize, end: usize, insert: &str) -> String {
    let mut out: String = text.chars().take(start).collect();
    out.push_str(insert);
    out.extend(text.chars().skip(end));
    out
}

/// Character offset of the first character of every line.
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (index, ch) in text.chars().enumerate() {
        if ch == '\n' {
            starts.push(index + 1);
        }
    }
    starts
}

/// 0-based line containing a character offset.
fn line_at(starts: &[usize], offset: usize) -> usize {
    match starts.binary_search(&offset) {
        Ok(index) => index,
        Err(index) => index.saturating_sub(1),
    }
}

fn leading_whitespace(line: &str) -> String {
    line.chars().take_while(|c| *c == ' ' || *c == '\t').collect()
}

/// The line without a trailing `//` comment (string-aware).
fn strip_line_comment(line: &str) -> &str {
    let chars: Vec<char> = line.chars().collect();
    let mut quote: Option<char> = None;
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if let Some(q) = quote {
            if ch == '\\' {
                index += 2;
                continue;
            }
            if ch == q {
                quote = None;
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch == '/' && chars.get(index + 1) == Some(&'/') {
            let byte = line
                .char_indices()
                .nth(index)
                .map(|(byte, _)| byte)
                .unwrap_or(line.len());
            return &line[..byte];
        }
        index += 1;
    }
    line
}

/// Net `{`/`}` count of a line, ignoring braces in strings and line comments.
fn brace_delta(line: &str) -> i32 {
    let chars: Vec<char> = line.chars().collect();
    let mut delta = 0;
    let mut quote: Option<char> = None;
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if let Some(q) = quote {
            if ch == '\\' {
                index += 2;
                continue;
            }
            if ch == q {
                quote = None;
            }
            index += 1;
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '/' if chars.get(index + 1) == Some(&'/') => break,
            '{' => delta += 1,
            '}' => delta -= 1,
            _ => {}
        }
        index += 1;
    }
    delta
}

/// Line where the brace block opened on `open` closes (or `open` itself when
/// it opens and closes on one line).
fn block_end(lines: &[&str], open: usize) -> Option<usize> {
    let mut depth = 0;
    for (index, line) in lines.iter().enumerate().skip(open) {
        depth += brace_delta(line);
        if depth <= 0 {
            return Some(index);
        }
    }
    None
}

/// Split on `separator` at nesting depth zero. Parentheses, brackets, braces
/// and angle brackets all count as nesting.
fn split_top_level(text: &str, separator: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            current.push(ch);
            if ch == '\\' {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
                continue;
            }
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                current.push(ch);
            }
            '(' | '[' | '{' | '<' => {
                depth += 1;
                current.push(ch);
            }
            ')' | ']' | '}' | '>' => {
                depth -= 1;
                current.push(ch);
            }
            _ if ch == separator && depth == 0 => {
                out.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    if !current.trim().is_empty() {
        out.push(current.trim().to_string());
    }
    out
}

/// Byte position of the first `target` at nesting depth zero.
fn top_level_position(text: &str, target: char) -> Option<usize> {
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut chars = text.char_indices().peekable();
    while let Some((byte, ch)) = chars.next() {
        if let Some(q) = quote {
            if ch == '\\' {
                chars.next();
                continue;
            }
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth -= 1,
            _ if ch == target && depth == 0 => return Some(byte),
            _ => {}
        }
    }
    None
}

/// Index of the `)` matching the `(` at `open`.
fn matching_paren_chars(chars: &[char], open: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut index = open;
    while index < chars.len() {
        let ch = chars[index];
        if let Some(q) = quote {
            if ch == '\\' {
                index += 2;
                continue;
            }
            if ch == q {
                quote = None;
            }
            index += 1;
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

/// Whole-word occurrences of `word`, skipping string/char literals and
/// comments. Returned as character offset ranges.
fn word_ranges_outside_literals(text: &str, word: &str) -> Vec<(usize, usize)> {
    let target: Vec<char> = word.chars().collect();
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    if target.is_empty() {
        return out;
    }
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '"' | '\'' => {
                let quote = chars[index];
                index += 1;
                while index < chars.len() {
                    if chars[index] == '\\' {
                        index += 2;
                        continue;
                    }
                    if chars[index] == quote {
                        index += 1;
                        break;
                    }
                    index += 1;
                }
            }
            '/' if chars.get(index + 1) == Some(&'/') => {
                while index < chars.len() && chars[index] != '\n' {
                    index += 1;
                }
            }
            '/' if chars.get(index + 1) == Some(&'*') => {
                index += 2;
                while index + 1 < chars.len() && !(chars[index] == '*' && chars[index + 1] == '/') {
                    index += 1;
                }
                index = (index + 2).min(chars.len());
            }
            ch if is_word_char(ch) => {
                let start = index;
                while index < chars.len() && is_word_char(chars[index]) {
                    index += 1;
                }
                if chars[start..index] == target[..] {
                    out.push((start, index));
                }
            }
            _ => index += 1,
        }
    }
    out
}

/// Whole-word position of `word` in `chars` at or after `from`, respecting
/// word boundaries.
fn find_word_chars(chars: &[char], word: &[char], from: usize) -> Option<usize> {
    if word.is_empty() {
        return None;
    }
    let mut index = from;
    while index + word.len() <= chars.len() {
        let hit = chars[index..index + word.len()] == *word;
        let before_ok = index == 0 || !is_word_char(chars[index - 1]);
        let after_ok =
            index + word.len() == chars.len() || !is_word_char(chars[index + word.len()]);
        if hit && before_ok && after_ok {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Whether an expression has a top-level operator and must be parenthesised
/// when substituted into a larger expression.
fn needs_parentheses(expr: &str) -> bool {
    const OPERATORS: &[char] = &[
        '+', '-', '*', '/', '%', '?', ':', '&', '|', '^', '<', '>', '=', '!',
    ];
    let chars: Vec<char> = expr.chars().collect();
    let mut depth = 0i32;
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '"' | '\'' => {
                let quote = chars[index];
                index += 1;
                while index < chars.len() {
                    if chars[index] == '\\' {
                        index += 2;
                        continue;
                    }
                    if chars[index] == quote {
                        index += 1;
                        break;
                    }
                    index += 1;
                }
            }
            '(' | '[' | '{' => {
                depth += 1;
                index += 1;
            }
            ')' | ']' | '}' => {
                depth -= 1;
                index += 1;
            }
            ch if depth == 0 && OPERATORS.contains(&ch) => return true,
            _ => index += 1,
        }
    }
    false
}

fn capitalize(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// A class-level type guessed from an initializer, when the declaration has no
/// explicit type. Only the obvious literals are claimed.
fn infer_type(initializer: &str) -> Option<String> {
    let text = initializer.trim().trim_end_matches(';').trim();
    if text.starts_with('"') {
        return Some("String".into());
    }
    if text == "true" || text == "false" {
        return Some("Boolean".into());
    }
    if text.parse::<i64>().is_ok() {
        return Some("Int".into());
    }
    if text.ends_with('L') && text[..text.len() - 1].parse::<i64>().is_ok() {
        return Some("Long".into());
    }
    if text.ends_with('f') && text[..text.len() - 1].parse::<f64>().is_ok() {
        return Some("Float".into());
    }
    if text.parse::<f64>().is_ok() {
        return Some("Double".into());
    }
    if text.starts_with("listOf(") || text.starts_with("mutableListOf(") {
        return Some("List<Any>".into());
    }
    None
}

/// Parameter name of one parameter declaration (`a: Int`, `int a`, `a = 1`).
fn param_name(param: &str) -> String {
    let param = param.split('=').next().unwrap_or(param).trim();
    if let Some((name, _)) = param.split_once(':') {
        return name.split_whitespace().last().unwrap_or("").to_string();
    }
    param
        .split_whitespace()
        .last()
        .unwrap_or("")
        .trim_end_matches("[]")
        .to_string()
}

/// Parse `(name, type)` pairs out of one parameter list.
fn parse_params(text: &str, is_kotlin: bool) -> Vec<(String, String)> {
    split_top_level(text, ',')
        .into_iter()
        .filter_map(|param| {
            let param = param.trim();
            if param.is_empty() {
                return None;
            }
            if is_kotlin {
                let (name, ty) = param.split_once(':')?;
                let name = name.trim();
                let ty = ty.split('=').next().unwrap_or(ty).trim();
                if name.is_empty() || ty.is_empty() {
                    return None;
                }
                Some((name.to_string(), ty.to_string()))
            } else {
                let no_default = param.split('=').next().unwrap_or(param).trim();
                let mut tokens: Vec<&str> = no_default.split_whitespace().collect();
                let name = tokens.pop()?.trim_end_matches("[]").to_string();
                while tokens.first().map(|t| t.starts_with('@')).unwrap_or(false) {
                    tokens.remove(0);
                }
                let ty = tokens.join(" ");
                if ty.is_empty() || name.is_empty() {
                    return None;
                }
                Some((name, ty))
            }
        })
        .collect()
}

/// The last identifier before a `(`: the method name of a declaration prefix.
fn method_name(prefix: &str) -> String {
    let mut name = String::new();
    for ch in prefix.trim_end().chars().rev() {
        if is_word_char(ch) {
            name.insert(0, ch);
        } else {
            break;
        }
    }
    name
}

/// The common leading whitespace (in characters) of the non-blank lines.
fn common_indent(lines: &[&str]) -> usize {
    lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            line.chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .count()
        })
        .min()
        .unwrap_or(0)
}

/// A method declaration line: has a parameter list and a name in front of it.
fn looks_like_method(line: &str) -> bool {
    let code = strip_line_comment(line).trim();
    if code.is_empty() || code.starts_with('*') || code.starts_with('@') {
        return false;
    }
    if !code.contains('(') || !code.contains(')') {
        return false;
    }
    let head = code.split('(').next().unwrap_or("").trim();
    let words: Vec<&str> = head.split_whitespace().collect();
    let Some(last) = words.last() else {
        return false;
    };
    const NOT_METHODS: &[&str] = &[
        "if", "for", "while", "when", "switch", "catch", "return", "new", "else",
    ];
    if NOT_METHODS.contains(last) {
        return false;
    }
    if words.iter().any(|word| NOT_METHODS.contains(word)) {
        return false;
    }
    code.contains("fun ") || words.len() >= 2
}

/// The innermost method declaration whose block contains `target`.
fn enclosing_method(lines: &[&str], target: usize) -> Option<(usize, usize)> {
    let mut index = target.min(lines.len().saturating_sub(1));
    loop {
        if looks_like_method(lines[index]) {
            let mut open = None;
            let mut depth = 0;
            for (probe, line) in lines.iter().enumerate().skip(index) {
                depth += brace_delta(line);
                if depth > 0 {
                    open = Some(probe);
                    break;
                }
            }
            if let Some(open) = open {
                if let Some(close) = block_end(lines, open) {
                    if close >= target {
                        return Some((index, close));
                    }
                }
            }
        }
        if index == 0 {
            return None;
        }
        index -= 1;
    }
}

/// Parameters declared by a method signature line, with their types.
fn method_params(line: &str, is_kotlin: bool) -> Vec<(String, Option<String>)> {
    let chars: Vec<char> = line.chars().collect();
    let Some(open) = chars.iter().position(|c| *c == '(') else {
        return Vec::new();
    };
    let Some(close) = matching_paren_chars(&chars, open) else {
        return Vec::new();
    };
    let text: String = chars[open + 1..close].iter().collect();
    parse_params(&text, is_kotlin)
        .into_iter()
        .map(|(name, ty)| (name, Some(ty)))
        .collect()
}

/// Local declarations on lines `from..to`, as (name, type).
fn locals_before(lines: &[&str], from: usize, to: usize) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    for raw in lines.iter().take(to).skip(from) {
        let code = strip_line_comment(raw).trim();
        if code.is_empty() {
            continue;
        }
        if let Some(rest) = code.strip_prefix("val ").or_else(|| code.strip_prefix("var ")) {
            let name: String = rest.chars().take_while(|c| is_word_char(*c)).collect();
            if name.is_empty() {
                continue;
            }
            let tail = &rest[name.len()..];
            let ty = tail
                .strip_prefix(':')
                .map(|t| t.split('=').next().unwrap_or("").trim().to_string())
                .filter(|t| !t.is_empty());
            out.push((name, ty));
            continue;
        }
        if code.ends_with(';') {
            let Some((lhs, _)) = code.split_once('=') else {
                continue;
            };
            if lhs.contains('(') {
                continue;
            }
            let mut tokens: Vec<&str> = lhs.split_whitespace().collect();
            if tokens.len() < 2 {
                continue;
            }
            let name = tokens.pop().unwrap().trim_end_matches("[]").to_string();
            if is_identifier(&name) {
                out.push((name, Some(tokens.join(" "))));
            }
        }
    }
    out
}

/// A `class`/`interface`/`object` body located in a document.
#[derive(Clone, Debug)]
struct ClassBody {
    /// Line index of the declaration.
    header: usize,
    /// Line index where the body opens (`{`).
    open: usize,
    /// Line index of the matching closing brace.
    close: usize,
    name: String,
    indent: String,
    is_kotlin: bool,
}

/// Byte position of the `class`/`interface`/`object` keyword on a line.
fn declaration_keyword(line: &str) -> Option<(usize, &'static str)> {
    for keyword in ["class", "interface", "object"] {
        let mut from = 0;
        while let Some(found) = line[from..].find(keyword) {
            let start = from + found;
            let end = start + keyword.len();
            let before_ok = start == 0
                || !is_word_char(line[..start].chars().last().unwrap_or(' '));
            let after_ok =
                end == line.len() || !is_word_char(line[end..].chars().next().unwrap_or(' '));
            if before_ok && after_ok {
                return Some((start, keyword));
            }
            from = end;
        }
    }
    None
}

fn name_after(text: &str, byte: usize) -> String {
    text.get(byte..)
        .unwrap_or("")
        .chars()
        .skip_while(|c| c.is_whitespace())
        .take_while(|c| is_word_char(*c))
        .collect()
}

fn class_body_at(lines: &[&str], index: usize, is_kotlin: bool) -> Option<ClassBody> {
    let raw = lines.get(index)?;
    let code = strip_line_comment(raw);
    let (position, keyword) = declaration_keyword(code)?;
    let name = name_after(code, position + keyword.len());
    if name.is_empty() {
        return None;
    }
    let mut open = None;
    let mut depth = 0;
    for (probe, line) in lines.iter().enumerate().skip(index) {
        depth += brace_delta(line);
        if depth > 0 {
            open = Some(probe);
            break;
        }
    }
    let open = open?;
    let close = block_end(lines, open)?;
    Some(ClassBody {
        header: index,
        open,
        close,
        name,
        indent: leading_whitespace(raw),
        is_kotlin,
    })
}

fn class_body(lines: &[&str], is_kotlin: bool) -> Option<ClassBody> {
    (0..lines.len()).find_map(|index| class_body_at(lines, index, is_kotlin))
}

/// The innermost class whose body contains `target`, falling back to the
/// first class in the file.
fn class_body_near(lines: &[&str], target: usize, is_kotlin: bool) -> Option<ClassBody> {
    let mut found: Option<ClassBody> = None;
    for index in 0..lines.len() {
        if let Some(body) = class_body_at(lines, index, is_kotlin) {
            if body.header <= target && target <= body.close {
                found = Some(body);
            }
        }
    }
    found.or_else(|| class_body(lines, is_kotlin))
}

fn find_class_body(lines: &[&str], name: &str, is_kotlin: bool) -> Option<ClassBody> {
    (0..lines.len()).find_map(|index| {
        let body = class_body_at(lines, index, is_kotlin)?;
        (body.name == name).then_some(body)
    })
}

/// Supertype simple names from a Kotlin class header (`class A : B(), C`).
fn kotlin_supertypes(header: &str) -> Vec<String> {
    let Some(colon) = top_level_position(header, ':') else {
        return Vec::new();
    };
    let tail = &header[colon + 1..];
    let tail = tail.split('{').next().unwrap_or(tail);
    split_top_level(tail, ',')
        .into_iter()
        .map(|item| simple_type_name(&item))
        .filter(|name| !name.is_empty())
        .collect()
}

/// Supertype simple names from a Java class header.
fn java_supertypes(header: &str) -> Vec<String> {
    let header = header.split('{').next().unwrap_or(header);
    let mut out = Vec::new();
    if let Some(position) = header.find("extends ") {
        let tail = &header[position + "extends ".len()..];
        let tail = tail.split("implements ").next().unwrap_or(tail);
        out.extend(
            split_top_level(tail, ',')
                .into_iter()
                .map(|item| simple_type_name(&item)),
        );
    }
    if let Some(position) = header.find("implements ") {
        let tail = &header[position + "implements ".len()..];
        out.extend(
            split_top_level(tail, ',')
                .into_iter()
                .map(|item| simple_type_name(&item)),
        );
    }
    out.into_iter().filter(|name| !name.is_empty()).collect()
}

/// Last segment of a type, without generics, parentheses or array marks.
fn simple_type_name(text: &str) -> String {
    let text = text.trim();
    let text = text.split('<').next().unwrap_or(text);
    let text = text.trim().trim_end_matches("()").trim();
    text.rsplit('.')
        .next()
        .unwrap_or(text)
        .trim_matches(|c: char| !is_word_char(c))
        .to_string()
}

fn kotlin_method(code: &str, interface: bool) -> Option<MethodCandidate> {
    if code.starts_with("private ") || !code.contains("fun ") {
        return None;
    }
    let open = code.find("fun ")?;
    let after = &code[open + 4..];
    let name: String = after.chars().take_while(|c| is_word_char(*c)).collect();
    if name.is_empty() || name == "constructor" {
        return None;
    }
    let chars: Vec<char> = after.chars().collect();
    let params_start = chars.iter().position(|c| *c == '(')?;
    let params_end = matching_paren_chars(&chars, params_start)?;
    let params_text: String = chars[params_start + 1..params_end].iter().collect();
    let rest: String = chars[params_end + 1..].iter().collect();
    let rest = rest.trim();
    let declared = code.contains("open ") || code.contains("abstract ") || interface;
    if !declared {
        return None;
    }
    let return_type = rest.strip_prefix(':').and_then(|tail| {
        let ret = tail.split(|c| c == '{' || c == '=').next().unwrap_or("").trim();
        if ret.is_empty() || ret == "Unit" {
            None
        } else {
            Some(ret.to_string())
        }
    });
    Some(MethodCandidate {
        name,
        params: parse_params(&params_text, true),
        return_type,
        implement: interface,
        origin: String::new(),
    })
}

fn java_method(code: &str, interface: bool, class_name: &str) -> Option<MethodCandidate> {
    if !code.contains('(') {
        return None;
    }
    let open = code.find('(')?;
    let head = code[..open].trim();
    let name = head.split_whitespace().last()?.to_string();
    if name == class_name {
        return None;
    }
    const NOT_METHODS: &[&str] = &[
        "if", "for", "while", "switch", "catch", "return", "new", "else",
    ];
    if NOT_METHODS.contains(&name.as_str()) {
        return None;
    }
    let abstract_member = interface || code.contains("abstract ");
    if !abstract_member {
        return None;
    }
    let chars: Vec<char> = code.chars().collect();
    let open_char = code[..open].chars().count();
    let close_char = matching_paren_chars(&chars, open_char)?;
    let params_text: String = chars[open_char + 1..close_char].iter().collect();
    let mut tokens: Vec<&str> = head.split_whitespace().collect();
    tokens.pop();
    const MODIFIERS: &[&str] = &[
        "public",
        "private",
        "protected",
        "static",
        "final",
        "abstract",
        "default",
        "synchronized",
        "native",
        "strictfp",
    ];
    let ret_tokens: Vec<&str> = tokens
        .into_iter()
        .filter(|token| !MODIFIERS.contains(token) && !token.starts_with('@'))
        .collect();
    let ret = ret_tokens.join(" ");
    let return_type = if ret.is_empty() || ret == "void" {
        None
    } else {
        Some(ret)
    };
    Some(MethodCandidate {
        name,
        params: parse_params(&params_text, false),
        return_type,
        implement: interface,
        origin: String::new(),
    })
}

fn methods_in_block(
    lines: &[&str],
    body: &ClassBody,
    interface: bool,
) -> Vec<MethodCandidate> {
    let mut out = Vec::new();
    let mut depth = 0;
    for index in body.open + 1..body.close {
        let raw = lines[index];
        let code = strip_line_comment(raw).trim();
        if depth == 0 && !code.is_empty() {
            let candidate = if body.is_kotlin {
                kotlin_method(code, interface)
            } else {
                java_method(code, interface, &body.name)
            };
            if let Some(candidate) = candidate {
                out.push(candidate);
            }
        }
        depth += brace_delta(raw);
        if depth < 0 {
            depth = 0;
        }
    }
    out
}

/// Methods a well-known framework supertype declares, so Override/Implement
/// works before any index of the SDK exists.
fn known_super_methods(base: &str, is_kotlin: bool) -> Vec<MethodCandidate> {
    let build = |name: &str, params: Vec<(&str, &str)>, ret: Option<&str>, implement: bool| {
        MethodCandidate {
            name: name.to_string(),
            params: params
                .into_iter()
                .map(|(param, ty)| (param.to_string(), ty.to_string()))
                .collect(),
            return_type: ret.map(str::to_string),
            implement,
            origin: base.to_string(),
        }
    };
    match base {
        "AppCompatActivity" | "Activity" | "ComponentActivity" | "FragmentActivity" => vec![
            build(
                "onCreate",
                vec![(
                    "savedInstanceState",
                    if is_kotlin { "Bundle?" } else { "Bundle" },
                )],
                None,
                false,
            ),
            build("onStart", vec![], None, false),
            build("onResume", vec![], None, false),
            build("onPause", vec![], None, false),
            build("onStop", vec![], None, false),
            build("onDestroy", vec![], None, false),
            build("onBackPressed", vec![], None, false),
        ],
        "Runnable" => vec![build("run", vec![], None, true)],
        "OnClickListener" => vec![build(
            "onClick",
            vec![("v", if is_kotlin { "View?" } else { "View" })],
            None,
            true,
        )],
        _ => Vec::new(),
    }
}

/// The `Object`/`Any` methods every class can override.
fn object_methods(is_kotlin: bool) -> Vec<MethodCandidate> {
    let candidate = |name: &str, params: Vec<(&str, &str)>, ret: &str| MethodCandidate {
        name: name.to_string(),
        params: params
            .into_iter()
            .map(|(param, ty)| (param.to_string(), ty.to_string()))
            .collect(),
        return_type: Some(ret.to_string()),
        implement: false,
        origin: if is_kotlin { "Any".into() } else { "Object".into() },
    };
    vec![
        candidate(
            "equals",
            vec![("other", if is_kotlin { "Any?" } else { "Object" })],
            if is_kotlin { "Boolean" } else { "boolean" },
        ),
        candidate(
            "hashCode",
            vec![],
            if is_kotlin { "Int" } else { "int" },
        ),
        candidate("toString", vec![], "String"),
    ]
}

/// Names of the members declared directly in a class body.
fn declared_members(lines: &[&str], body: &ClassBody) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0;
    for index in body.open + 1..body.close {
        let raw = lines[index];
        let code = strip_line_comment(raw).trim();
        if depth == 0 && !code.is_empty() {
            let name = if let Some(position) = code.find("fun ") {
                code[position + 4..]
                    .chars()
                    .take_while(|c| is_word_char(*c))
                    .collect::<String>()
            } else if let Some(open) = code.find('(') {
                code[..open]
                    .split_whitespace()
                    .last()
                    .unwrap_or("")
                    .to_string()
            } else {
                String::new()
            };
            if !name.is_empty() {
                out.push(name);
            }
        }
        depth += brace_delta(raw);
        if depth < 0 {
            depth = 0;
        }
    }
    out
}

/// One field declaration found at class-body depth.
#[derive(Clone, Debug)]
struct FieldDecl {
    name: String,
    ty: Option<String>,
    initializer: Option<String>,
    line: usize,
    keyword: Option<&'static str>,
    is_static: bool,
    is_final: bool,
}

fn parse_field(text: &str, line: usize, is_kotlin: bool) -> Option<FieldDecl> {
    if is_kotlin {
        let mut rest = text;
        loop {
            let Some(position) = rest.find(char::is_whitespace) else {
                break;
            };
            let first = &rest[..position];
            let tail = rest[position..].trim_start();
            if first.starts_with('@')
                || matches!(
                    first,
                    "private"
                        | "public"
                        | "protected"
                        | "internal"
                        | "open"
                        | "override"
                        | "final"
                        | "lateinit"
                        | "const"
                        | "abstract"
                )
            {
                rest = tail;
            } else {
                break;
            }
        }
        let (keyword, after) = if let Some(after) = rest.strip_prefix("val ") {
            ("val", after)
        } else if let Some(after) = rest.strip_prefix("var ") {
            ("var", after)
        } else {
            return None;
        };
        let name: String = after.chars().take_while(|c| is_word_char(*c)).collect();
        if name.is_empty() {
            return None;
        }
        let tail = &after[name.len()..];
        let (ty, initializer) = match tail.split_once('=') {
            Some((head, init)) => (
                head.trim().strip_prefix(':').map(|t| t.trim().to_string()),
                Some(init.trim().to_string()),
            ),
            None => (
                tail.trim().strip_prefix(':').map(|t| t.trim().to_string()),
                None,
            ),
        };
        Some(FieldDecl {
            name,
            ty,
            initializer,
            line,
            keyword: Some(keyword),
            is_static: false,
            is_final: keyword == "val",
        })
    } else {
        let code = text.trim_end_matches(';').trim();
        if !text.trim_end().ends_with(';') {
            return None;
        }
        let (lhs, initializer) = match top_level_position(code, '=') {
            Some(position) => (
                code[..position].trim(),
                Some(code[position + 1..].trim().to_string()),
            ),
            None => (code, None),
        };
        if lhs.contains('(') || lhs.contains(')') || lhs.contains('{') || lhs.contains(',') {
            return None;
        }
        let mut tokens: Vec<&str> = lhs.split_whitespace().collect();
        if tokens.len() < 2 {
            return None;
        }
        let mut is_static = false;
        let mut is_final = false;
        const MODIFIERS: &[&str] = &[
            "public",
            "private",
            "protected",
            "static",
            "final",
            "transient",
            "volatile",
            "synchronized",
            "abstract",
            "native",
            "strictfp",
            "default",
        ];
        while let Some(first) = tokens.first() {
            if first.starts_with('@') {
                tokens.remove(0);
            } else if MODIFIERS.contains(first) {
                if *first == "static" {
                    is_static = true;
                }
                if *first == "final" {
                    is_final = true;
                }
                tokens.remove(0);
            } else {
                break;
            }
        }
        if tokens.len() < 2 {
            return None;
        }
        let name = tokens.pop()?.trim_end_matches("[]").to_string();
        let ty = tokens.join(" ");
        if ty.is_empty() || !is_identifier(&name) {
            return None;
        }
        Some(FieldDecl {
            name,
            ty: Some(ty),
            initializer,
            line,
            keyword: None,
            is_static,
            is_final,
        })
    }
}

fn collect_fields(lines: &[&str], body: &ClassBody) -> Vec<FieldDecl> {
    let mut out = Vec::new();
    let mut depth = 0;
    for index in body.open + 1..body.close {
        let raw = lines[index];
        let code = strip_line_comment(raw);
        let trimmed = code.trim();
        if !trimmed.is_empty() && depth == 0 {
            if let Some(field) = parse_field(trimmed, index, body.is_kotlin) {
                out.push(field);
            }
        }
        depth += brace_delta(raw);
        if depth < 0 {
            depth = 0;
        }
    }
    out
}

/// Insert class members before `close`, each prefixed with `indent` and one
/// blank line apart. Returns the 0-based line of the first member.
fn insert_members(
    lines: &mut Vec<String>,
    close: usize,
    indent: &str,
    members: &[String],
) -> usize {
    let mut block: Vec<String> = Vec::new();
    for member in members {
        block.push(String::new());
        for line in member.split('\n') {
            if line.is_empty() {
                block.push(String::new());
            } else {
                block.push(format!("{indent}{line}"));
            }
        }
    }
    let first = close + 1;
    for (offset, line) in block.into_iter().enumerate() {
        lines.insert(close + offset, line);
    }
    first
}

impl Studio {
    /// Language of the active buffer, when a refactoring can run on it.
    fn refactor_language(&self) -> Result<CodeLanguage, String> {
        self.doc()
            .and_then(|doc| code_language(&doc.extension()))
            .ok_or_else(|| "This action supports Java and Kotlin files.".to_string())
    }

    /// Apply an edit to the active tab: one undo step, caret handed back to
    /// the widget as character offsets.
    fn apply_edit(
        &mut self,
        index: usize,
        old: String,
        new: String,
        before: Caret,
        primary: usize,
        secondary: usize,
    ) {
        let Some(doc) = self.tabs.get_mut(index) else {
            return;
        };
        let max = new.chars().count();
        let primary = primary.min(max);
        let secondary = secondary.min(max);
        doc.text = new;
        doc.set_caret(primary, secondary);
        let after = doc.caret_state();
        doc.record_command(&old, before, after);
        let path = doc.path.clone();
        let cursor = line_col_at(&doc.text, primary);
        self.cursor = cursor;
        self.restore_editor = Some((path.clone(), primary, secondary));
        self.caret = None;
        self.goto = None;
        self.lsp_did_change(&path);
    }

    // ------------------------------------------------------- intention menu

    /// Intentions offered at the caret right now.
    pub fn local_intentions(&self) -> Vec<Intention> {
        let Some(doc) = self.doc() else {
            return Vec::new();
        };
        if doc.text.trim().is_empty() {
            return Vec::new();
        }
        let mut out = vec![Intention::Generate];
        let (start, end) = (doc.caret.min(doc.anchor), doc.caret.max(doc.anchor));
        if start != end {
            out.push(Intention::ExtractVariable);
            out.push(Intention::ExtractMethod);
        }
        let lines: Vec<&str> = doc.text.split('\n').collect();
        let line = line_at(&line_starts(&doc.text), doc.caret);
        if inline_target(&lines, line).is_some() {
            out.push(Intention::Inline);
        }
        if enclosing_method(&lines, line).is_some() {
            out.push(Intention::ChangeSignature);
        }
        out
    }

    /// Alt+Enter: collect local intentions and LSP quick fixes into one menu.
    pub fn open_intentions(&mut self) {
        self.intentions = self.local_intentions();
        self.intentions_index = 0;
        self.code_actions.clear();
        match self.fetch_code_actions() {
            Ok(actions) => self.code_actions = actions,
            Err(message) => self.banner = Some(Banner::Error(message)),
        }
        if self.intentions.is_empty() && self.code_actions.is_empty() {
            self.intentions_open = false;
            self.banner = Some(Banner::Info("No intention actions at the caret.".into()));
        } else {
            self.intentions_open = true;
        }
    }

    /// Run one row of the intention menu: local intentions first, then the
    /// language server's quick fixes.
    pub fn run_intention_entry(&mut self, index: usize) {
        let local = self.intentions.len();
        if index < local {
            self.run_intention(index);
        } else {
            self.intentions_open = false;
            if let Err(message) = self.apply_code_action(index - local) {
                self.banner = Some(Banner::Error(message));
            }
        }
    }

    pub fn run_intention(&mut self, index: usize) {
        let Some(intention) = self.intentions.get(index).copied() else {
            return;
        };
        self.intentions_open = false;
        match intention {
            Intention::Generate => self.open_generate(),
            Intention::ExtractVariable => self.open_refactor(RefactorKind::ExtractVariable),
            Intention::ExtractMethod => self.open_refactor(RefactorKind::ExtractMethod),
            Intention::Inline => {
                if let Err(message) = self.inline_at_caret() {
                    self.banner = Some(Banner::Error(message));
                }
            }
            Intention::ChangeSignature => {
                if let Err(message) = self.open_change_signature() {
                    self.banner = Some(Banner::Error(message));
                }
            }
        }
    }

    // ------------------------------------------------------ shared name dialog

    /// Open the name field for Extract Variable/Method. Change Signature has
    /// its own prefill via [`Self::open_change_signature`].
    pub fn open_refactor(&mut self, kind: RefactorKind) {
        let Some(doc) = self.doc() else {
            return;
        };
        if kind != RefactorKind::ChangeSignature && doc.caret == doc.anchor {
            self.banner = Some(Banner::Info(
                "Select an expression or a block of code first.".into(),
            ));
            return;
        }
        self.refactor_kind = kind;
        self.refactor_query = match kind {
            RefactorKind::ExtractVariable => "extracted".to_string(),
            RefactorKind::ExtractMethod => "extractedMethod".to_string(),
            RefactorKind::ChangeSignature => String::new(),
        };
        self.refactor_open = true;
        self.refactor_focus = true;
    }

    /// Apply the dialog's text through the refactoring it was opened for.
    pub fn apply_refactor(&mut self) -> Result<(), String> {
        let query = self.refactor_query.clone();
        let result = match self.refactor_kind {
            RefactorKind::ExtractVariable => self.extract_variable(&query),
            RefactorKind::ExtractMethod => self.extract_method(&query),
            RefactorKind::ChangeSignature => self.apply_change_signature(&query),
        };
        if result.is_ok() {
            self.refactor_open = false;
        }
        result
    }

    // ------------------------------------------------------ extract variable

    /// Replace the selected expression with a local variable declared above
    /// its line. The new name is selected in the declaration.
    pub fn extract_variable(&mut self, name: &str) -> Result<(), String> {
        let name = name.trim();
        if !is_identifier(name) {
            return Err(format!("`{name}` is not a valid variable name."));
        }
        let language = self.refactor_language()?;
        let index = self.active_tab;
        let Some(doc) = self.tabs.get(index) else {
            return Err("Open a file first.".into());
        };
        let (start, end) = (doc.caret.min(doc.anchor), doc.caret.max(doc.anchor));
        if start == end {
            return Err("Select an expression to extract.".into());
        }
        let old = doc.text.clone();
        let before = doc.caret_state();
        let selected = char_range(&old, start, end);
        let trimmed = selected.trim();
        if trimmed.is_empty() {
            return Err("The selection is empty.".into());
        }
        let lead = selected.chars().take_while(|c| c.is_whitespace()).count();
        let start = start + lead;
        let end = start + trimmed.chars().count();
        let start_byte = byte_of_char(&old, start);
        let end_byte = byte_of_char(&old, end);
        let line_start = old[..start_byte].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let indent_len: usize = old[line_start..]
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .map(char::len_utf8)
            .sum();
        let indent_end = line_start + indent_len;
        let indent = old[line_start..indent_end].to_string();
        let keyword = match language {
            CodeLanguage::Kotlin => "val",
            CodeLanguage::Java => "var",
        };
        let declaration = format!("{keyword} {name} = {trimmed}\n{indent}");
        let mut new = String::new();
        new.push_str(&old[..start_byte]);
        new.push_str(name);
        new.push_str(&old[end_byte..]);
        new.insert_str(indent_end, &declaration);
        let name_start = char_of_byte(&new, indent_end) + keyword.chars().count() + 1;
        let primary = name_start + name.chars().count();
        self.apply_edit(index, old, new, before, primary, name_start);
        Ok(())
    }

    // -------------------------------------------------------- extract method

    /// Move the selected lines into a new private method placed after the
    /// enclosing method, and leave a call in their place.
    pub fn extract_method(&mut self, name: &str) -> Result<(), String> {
        let name = name.trim();
        if !is_identifier(name) {
            return Err(format!("`{name}` is not a valid method name."));
        }
        let language = self.refactor_language()?;
        let is_kotlin = language.is_kotlin();
        let index = self.active_tab;
        let Some(doc) = self.tabs.get(index) else {
            return Err("Open a file first.".into());
        };
        let (start, end) = (doc.caret.min(doc.anchor), doc.caret.max(doc.anchor));
        if start == end {
            return Err("Select code to extract.".into());
        }
        let old = doc.text.clone();
        let before = doc.caret_state();
        let starts = line_starts(&old);
        let first = line_at(&starts, start);
        let mut last = line_at(&starts, end);
        if end > start && last > first && starts.get(last) == Some(&end) {
            last -= 1;
        }
        let sel_start = starts[first];
        let sel_end = starts.get(last + 1).copied().unwrap_or(old.chars().count());
        let selected = char_range(&old, sel_start, sel_end);
        if selected.trim().is_empty() {
            return Err("The selection is empty.".into());
        }
        let lines: Vec<&str> = old.split('\n').collect();
        let body_lines: Vec<&str> = lines[first..=last].to_vec();
        let common = common_indent(&body_lines);
        let body: Vec<String> = body_lines
            .iter()
            .map(|line| {
                if line.trim().is_empty() {
                    String::new()
                } else {
                    line.chars().skip(common).collect()
                }
            })
            .collect();
        let body_text = body.join("\n");

        // Parameters: method parameters and locals declared before the
        // selection that the extracted body still uses.
        let method = enclosing_method(&lines, first);
        let mut available: Vec<(String, Option<String>)> = Vec::new();
        if let Some((decl, _)) = method {
            available.extend(method_params(lines[decl], is_kotlin));
        }
        let scope_start = method.map(|(decl, _)| decl).unwrap_or(0);
        available.extend(locals_before(&lines, scope_start, first));
        let mut seen = HashSet::new();
        let params: Vec<(String, Option<String>)> = available
            .into_iter()
            .filter(|(local, _)| seen.insert(local.clone()))
            .filter(|(local, _)| !word_ranges_outside_literals(&body_text, local).is_empty())
            .collect();

        let param_text: Vec<String> = params
            .iter()
            .map(|(local, ty)| {
                if is_kotlin {
                    format!("{local}: {}", ty.clone().unwrap_or_else(|| "Any".into()))
                } else {
                    format!("{} {local}", ty.clone().unwrap_or_else(|| "Object".into()))
                }
            })
            .collect();
        let args: Vec<&str> = params.iter().map(|(local, _)| local.as_str()).collect();
        let call = format!("{name}({})", args.join(", "));
        let signature = if is_kotlin {
            format!("private fun {name}({}): Unit {{", param_text.join(", "))
        } else {
            format!("private void {name}({}) {{", param_text.join(", "))
        };
        let member_indent = method
            .map(|(decl, _)| leading_whitespace(lines[decl]))
            .unwrap_or_default();
        let body_indent = format!("{member_indent}    ");
        let mut method_text = String::from("\n");
        method_text.push_str(&member_indent);
        method_text.push_str(&signature);
        for line in &body {
            method_text.push('\n');
            if !line.trim().is_empty() {
                method_text.push_str(&body_indent);
                method_text.push_str(line);
            }
        }
        method_text.push('\n');
        method_text.push_str(&member_indent);
        method_text.push_str("}\n");

        // Place the method after the enclosing method, or before the class's
        // closing brace when the selection is not inside one.
        let insert_at = if let Some((_, close)) = method {
            starts.get(close + 1).copied().unwrap_or(old.chars().count())
        } else if let Some(class) = class_body(&lines, is_kotlin) {
            starts[class.close]
        } else {
            old.chars().count()
        };
        let mut new = replace_chars(&old, insert_at, insert_at, &method_text);
        new = replace_chars(&new, sel_start, sel_end, &call);
        let caret = sel_start + call.chars().count();
        self.apply_edit(index, old, new, before, caret, caret);
        Ok(())
    }

    // ------------------------------------------------------------------ inline

    /// Inline the variable declared on the caret's line: every later use is
    /// replaced by its initializer and the declaration is removed.
    pub fn inline_at_caret(&mut self) -> Result<(), String> {
        self.refactor_language()?;
        let index = self.active_tab;
        let Some(doc) = self.tabs.get(index) else {
            return Err("Open a file first.".into());
        };
        let old = doc.text.clone();
        let before = doc.caret_state();
        let starts = line_starts(&old);
        let line = line_at(&starts, doc.caret);
        let lines: Vec<&str> = old.split('\n').collect();
        let Some(target) = inline_target(&lines, line) else {
            return Err("Place the caret on a variable declaration with an initializer.".into());
        };
        let line_start = starts[line];
        let line_end = starts.get(line + 1).copied().unwrap_or(old.chars().count());
        let ranges: Vec<(usize, usize)> = word_ranges_outside_literals(&old, &target.name)
            .into_iter()
            .filter(|(start, _)| *start >= line_end)
            .collect();
        let replacement = if needs_parentheses(&target.initializer) {
            format!("({})", target.initializer)
        } else {
            target.initializer.clone()
        };
        let mut edits: Vec<(usize, usize, String)> = ranges
            .iter()
            .map(|(start, end)| (*start, *end, replacement.clone()))
            .collect();
        // `line_end` is the start of the next line, so it already includes
        // this line's newline; removing up to it leaves the rest intact.
        let (remove_start, remove_end) = (line_start, line_end);
        let removed = remove_end - remove_start;
        edits.push((remove_start, remove_end, String::new()));
        edits.sort_by(|a, b| b.0.cmp(&a.0));
        let mut new = old.clone();
        for (start, end, insert) in edits {
            new = replace_chars(&new, start, end, &insert);
        }
        let caret = ranges
            .first()
            .map(|(start, _)| start.saturating_sub(removed))
            .unwrap_or(remove_start);
        self.apply_edit(index, old, new, before, caret, caret);
        Ok(())
    }

    // -------------------------------------------------------- change signature

    /// Open the signature field with the caret's method parameter list.
    pub fn open_change_signature(&mut self) -> Result<(), String> {
        self.refactor_language()?;
        let Some(doc) = self.doc() else {
            return Err("Open a file first.".into());
        };
        let old = doc.text.clone();
        let (line, _) = line_col_at(&old, doc.caret);
        let lines: Vec<&str> = old.split('\n').collect();
        let Some((decl, _)) = enclosing_method(&lines, line.saturating_sub(1)) else {
            return Err("Place the caret inside a method.".into());
        };
        let Some(open) = lines[decl].find('(') else {
            return Err("This method has no parameter list.".into());
        };
        let Some(close) = lines[decl].rfind(')') else {
            return Err("Multi-line signatures are not supported yet.".into());
        };
        if close < open {
            return Err("This method has no parameter list.".into());
        }
        self.refactor_kind = RefactorKind::ChangeSignature;
        self.refactor_query = lines[decl][open + 1..close].trim().to_string();
        self.refactor_open = true;
        self.refactor_focus = true;
        Ok(())
    }

    /// Rewrite the caret method's parameter list and update call sites on the
    /// same line-shape: renamed and reordered parameters keep their arguments,
    /// removed ones drop them, and added ones must carry a default value.
    pub fn apply_change_signature(&mut self, params: &str) -> Result<(), String> {
        let params = params.trim();
        if params.contains('\n') {
            return Err("The parameter list must stay on one line.".into());
        }
        self.refactor_language()?;
        let index = self.active_tab;
        let Some(doc) = self.tabs.get(index) else {
            return Err("Open a file first.".into());
        };
        let old = doc.text.clone();
        let before = doc.caret_state();
        let (line, _) = line_col_at(&old, doc.caret);
        let lines: Vec<&str> = old.split('\n').collect();
        let Some((decl, _)) = enclosing_method(&lines, line.saturating_sub(1)) else {
            return Err("Place the caret inside a method.".into());
        };
        let starts = line_starts(&old);
        let decl_start = starts[decl];
        let chars_all: Vec<char> = old.chars().collect();
        let open_in_line = lines[decl].find('(').ok_or("This method has no parameter list.")?;
        let open = decl_start + lines[decl][..open_in_line].chars().count();
        let close = matching_paren_chars(&chars_all, open)
            .ok_or("The method's parameter list is not balanced.")?;
        let prefix: String = chars_all[..open].iter().collect();
        let name = method_name(&prefix);
        if name.is_empty() {
            return Err("Could not find the method name.".into());
        }
        let old_params_text: String = chars_all[open + 1..close].iter().collect();
        let old_params = split_top_level(&old_params_text, ',');
        let old_names: Vec<String> = old_params.iter().map(|p| param_name(p)).collect();
        let new_params = split_top_level(params, ',');
        let new_names: Vec<String> = new_params.iter().map(|p| param_name(p)).collect();
        let mut new: String = chars_all[..open + 1].iter().collect();
        new.push_str(params);
        new.extend(chars_all[close..].iter());

        let mut lines: Vec<String> = new.split('\n').map(str::to_string).collect();
        let name_chars: Vec<char> = name.chars().collect();
        let mut skipped = 0usize;
        for (line_no, text) in lines.iter_mut().enumerate() {
            if line_no == decl {
                continue;
            }
            let snapshot: Vec<char> = text.chars().collect();
            let mut edits: Vec<(usize, usize, String)> = Vec::new();
            let mut position = 0;
            while position < snapshot.len() {
                let Some(found) = find_word_chars(&snapshot, &name_chars, position) else {
                    break;
                };
                let after = found + name_chars.len();
                let mut open_at = after;
                while open_at < snapshot.len() && snapshot[open_at] == ' ' {
                    open_at += 1;
                }
                if snapshot.get(open_at) != Some(&'(') {
                    position = after;
                    continue;
                }
                let Some(close_at) = matching_paren_chars(&snapshot, open_at) else {
                    break;
                };
                let args_text: String = snapshot[open_at + 1..close_at].iter().collect();
                let args = split_top_level(&args_text, ',');
                if args.len() == old_params.len() {
                    let mut new_args: Vec<String> = Vec::new();
                    let mut consumed = vec![false; old_params.len()];
                    let mut ok = true;
                    for (new_index, param) in new_params.iter().enumerate() {
                        if let Some(old_index) = old_names
                            .iter()
                            .enumerate()
                            .position(|(i, n)| n == &new_names[new_index] && !consumed[i])
                        {
                            consumed[old_index] = true;
                            new_args.push(args[old_index].clone());
                        } else if new_index < old_params.len() && !consumed[new_index] {
                            // A rename in place: the argument keeps its slot.
                            consumed[new_index] = true;
                            new_args.push(args[new_index].clone());
                        } else if top_level_position(param, '=').is_some() {
                            // A default value fills the new parameter.
                        } else {
                            ok = false;
                            break;
                        }
                    }
                    if ok {
                        let replacement = format!("{}({})", name, new_args.join(", "));
                        edits.push((found, close_at + 1, replacement));
                    } else {
                        skipped += 1;
                    }
                }
                position = close_at + 1;
            }
            if edits.is_empty() {
                continue;
            }
            let mut result = String::new();
            let mut cursor = 0;
            for (start, end, replacement) in edits {
                result.extend(snapshot[cursor..start].iter());
                result.push_str(&replacement);
                cursor = end;
            }
            result.extend(snapshot[cursor..].iter());
            *text = result;
        }
        let new = lines.join("\n");
        if new == old {
            return Err("The signature did not change.".into());
        }
        let caret = open + 1;
        self.apply_edit(index, old, new, before, caret, caret);
        if skipped > 0 {
            self.banner = Some(Banner::Info(format!(
                "{skipped} call(s) left unchanged: no argument matched the new parameters."
            )));
        }
        Ok(())
    }

    // -------------------------------------------------------------- generate

    pub fn open_generate(&mut self) {
        self.generate_index = 0;
        self.generate_open = true;
    }

    pub fn run_generate_action(&mut self, index: usize) {
        let Some(action) = GenerateAction::ALL.get(index).copied() else {
            return;
        };
        self.generate_open = false;
        let result = match action {
            GenerateAction::Constructor => self.generate_constructor(),
            GenerateAction::GettersAndSetters => self.generate_accessors(true, true),
            GenerateAction::Getters => self.generate_accessors(true, false),
            GenerateAction::Setters => self.generate_accessors(false, true),
            GenerateAction::OverrideMethods => self.open_generate_methods(false),
            GenerateAction::ImplementMethods => self.open_generate_methods(true),
        };
        if let Err(message) = result {
            self.banner = Some(Banner::Error(message));
        }
    }

    fn open_generate_methods(&mut self, implement: bool) -> Result<(), String> {
        let candidates = self.generate_candidates(implement);
        if candidates.is_empty() {
            return Err(if implement {
                "No interface or abstract methods to implement.".into()
            } else {
                "No methods to override.".into()
            });
        }
        self.generate_methods = candidates;
        self.generate_methods_index = 0;
        self.generate_methods_open = true;
        Ok(())
    }

    /// Fields of the active class as (class body, fields).
    fn active_class_fields(&self) -> Result<(CodeLanguage, Vec<String>, ClassBody, Vec<FieldDecl>), String> {
        let language = self.refactor_language()?;
        let Some(doc) = self.doc() else {
            return Err("Open a file first.".into());
        };
        let lines: Vec<String> = doc.text.split('\n').map(str::to_string).collect();
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let target = line_at(&line_starts(&doc.text), doc.caret);
        let body = class_body_near(&refs, target, language.is_kotlin())
            .ok_or_else(|| "Place the caret in a class with a body.".to_string())?;
        let fields = collect_fields(&refs, &body);
        Ok((language, lines, body, fields))
    }

    /// Generate a constructor from the class's fields.
    pub fn generate_constructor(&mut self) -> Result<(), String> {
        let (language, mut lines, body, fields) = self.active_class_fields()?;
        if fields.is_empty() {
            return Err("No fields found in the class.".into());
        }
        let index = self.active_tab;
        let old = lines.join("\n");
        let before = self.doc().map(Document::caret_state).unwrap_or_default();
        let indent = format!("{}    ", body.indent);
        if language.is_kotlin() {
            let movable: Vec<&FieldDecl> = fields.iter().filter(|f| f.ty.is_some()).collect();
            if movable.is_empty() {
                return Err(
                    "No fields with an explicit type to move into the constructor.".into(),
                );
            }
            let params: Vec<String> = movable
                .iter()
                .map(|field| {
                    let mut declaration = format!(
                        "{} {}",
                        field.keyword.unwrap_or("val"),
                        field.name
                    );
                    if let Some(ty) = &field.ty {
                        declaration.push_str(&format!(": {ty}"));
                    }
                    if let Some(init) = &field.initializer {
                        declaration.push_str(&format!(" = {init}"));
                    }
                    declaration
                })
                .collect();
            let mut delete: Vec<usize> = movable.iter().map(|f| f.line).collect();
            delete.sort_unstable_by(|a, b| b.cmp(a));
            for line in delete {
                lines.remove(line);
            }
            let header = body.header;
            let header_text = lines[header].clone();
            let chars: Vec<char> = header_text.chars().collect();
            let (updated, column) = if let Some(open) = chars.iter().position(|c| *c == '(') {
                let close = matching_paren_chars(&chars, open).ok_or(
                    "The constructor is split across lines; keep it on the class line.",
                )?;
                let inner: String = chars[open + 1..close].iter().collect();
                let addition = if inner.trim().is_empty() {
                    params.join(", ")
                } else {
                    format!(", {}", params.join(", "))
                };
                let mut updated: String = chars[..close].iter().collect();
                updated.push_str(&addition);
                updated.extend(chars[close..].iter());
                let column = close + addition.chars().count() + 1;
                (updated, column)
            } else if let Some(brace) = chars.iter().position(|c| *c == '{') {
                let addition = format!("({})", params.join(", "));
                let head: String = chars[..brace].iter().collect();
                let head = head.trim_end().to_string();
                let column = head.chars().count() + addition.chars().count() + 1;
                let mut updated = head;
                updated.push_str(&addition);
                updated.push(' ');
                updated.extend(chars[brace..].iter());
                (updated, column)
            } else {
                return Err("The class declaration has no body on its first line.".into());
            };
            lines[header] = updated;
            let new = lines.join("\n");
            let caret = offset_of(&new, header + 1, column);
            self.apply_edit(index, old, new, before, caret, caret);
            Ok(())
        } else {
            let name = body.name.clone();
            let instance: Vec<&FieldDecl> = fields
                .iter()
                .filter(|f| !f.is_static && !(f.is_final && f.initializer.is_some()))
                .collect();
            if instance.is_empty() {
                return Err("No instance fields to build a constructor from.".into());
            }
            let params: Vec<String> = instance
                .iter()
                .map(|f| format!("{} {}", f.ty.clone().unwrap_or_else(|| "Object".into()), f.name))
                .collect();
            let mut member = vec![format!("public {name}({}) {{", params.join(", "))];
            for field in &instance {
                member.push(format!("    this.{} = {};", field.name, field.name));
            }
            member.push("}".to_string());
            let first = insert_members(&mut lines, body.close, &indent, &[member.join("\n")]);
            let new = lines.join("\n");
            let caret = offset_of(&new, first + 1, indent.chars().count() + 1);
            self.apply_edit(index, old, new, before, caret, caret);
            Ok(())
        }
    }

    /// Generate getters and/or setters for the class's fields.
    pub fn generate_accessors(&mut self, getters: bool, setters: bool) -> Result<(), String> {
        let (language, mut lines, body, fields) = self.active_class_fields()?;
        if fields.is_empty() {
            return Err("No fields found in the class.".into());
        }
        let index = self.active_tab;
        let old = lines.join("\n");
        let before = self.doc().map(Document::caret_state).unwrap_or_default();
        let indent = format!("{}    ", body.indent);
        let mut members: Vec<String> = Vec::new();
        let mut missing_type = 0usize;
        for field in &fields {
            let ty = field
                .ty
                .clone()
                .or_else(|| field.initializer.as_deref().and_then(infer_type));
            let getter = format!("get{}", capitalize(&field.name));
            let setter = format!("set{}", capitalize(&field.name));
            if getters {
                members.push(match (&ty, language) {
                    (Some(ty), CodeLanguage::Kotlin) => {
                        format!("fun {getter}(): {ty} = {}", field.name)
                    }
                    (None, CodeLanguage::Kotlin) => {
                        format!("fun {getter}() = {}", field.name)
                    }
                    (Some(ty), CodeLanguage::Java) => format!(
                        "public {ty} {getter}() {{\n    return {};\n}}",
                        field.name
                    ),
                    (None, CodeLanguage::Java) => {
                        missing_type += 1;
                        continue;
                    }
                });
            }
            if setters {
                match (&ty, language) {
                    (Some(ty), CodeLanguage::Kotlin) => members.push(format!(
                        "fun {setter}(value: {ty}) {{\n    {} = value\n}}",
                        field.name
                    )),
                    (Some(ty), CodeLanguage::Java) => members.push(format!(
                        "public void {setter}({ty} value) {{\n    this.{} = value;\n}}",
                        field.name
                    )),
                    _ => missing_type += 1,
                }
            }
        }
        if members.is_empty() {
            return Err("No field had a type, so nothing could be generated.".into());
        }
        let first = insert_members(&mut lines, body.close, &indent, &members);
        let new = lines.join("\n");
        let caret = offset_of(&new, first + 1, indent.chars().count() + 1);
        self.apply_edit(index, old, new, before, caret, caret);
        if missing_type > 0 {
            self.banner = Some(Banner::Info(format!(
                "{missing_type} accessor(s) skipped: the field's type could not be inferred."
            )));
        }
        Ok(())
    }

    /// Override (or, for interfaces, implement) candidates for the class at
    /// the caret, from supertypes declared in this file and well-known bases.
    pub fn generate_candidates(&self, implement: bool) -> Vec<MethodCandidate> {
        let Some(doc) = self.doc() else {
            return Vec::new();
        };
        let Some(language) = code_language(&doc.extension()) else {
            return Vec::new();
        };
        let is_kotlin = language.is_kotlin();
        let lines: Vec<&str> = doc.text.split('\n').collect();
        let target = line_at(&line_starts(&doc.text), doc.caret);
        let Some(body) = class_body_near(&lines, target, is_kotlin) else {
            return Vec::new();
        };
        let header = lines[body.header];
        let supers = if is_kotlin {
            kotlin_supertypes(header)
        } else {
            java_supertypes(header)
        };
        let mut out: Vec<MethodCandidate> = Vec::new();
        for sup in supers {
            if let Some(super_body) = find_class_body(&lines, &sup, is_kotlin) {
                let interface = lines[super_body.header].contains("interface ");
                if implement != interface {
                    continue;
                }
                for mut candidate in methods_in_block(&lines, &super_body, interface) {
                    candidate.origin = sup.clone();
                    out.push(candidate);
                }
            } else {
                for mut candidate in known_super_methods(&sup, is_kotlin) {
                    if implement != candidate.implement {
                        continue;
                    }
                    candidate.origin = sup.clone();
                    out.push(candidate);
                }
            }
        }
        if !implement {
            out.extend(object_methods(is_kotlin));
        }
        let existing = declared_members(&lines, &body);
        let mut seen = HashSet::new();
        out.retain(|candidate| {
            let key = format!(
                "{}({})",
                candidate.name,
                candidate
                    .params
                    .iter()
                    .map(|(_, ty)| ty.clone())
                    .collect::<Vec<_>>()
                    .join(",")
            );
            !existing.contains(&candidate.name) && seen.insert(key)
        });
        out
    }

    /// Insert the selected override/implementation as a stub.
    pub fn generate_method(&mut self, index: usize) -> Result<(), String> {
        let Some(candidate) = self.generate_methods.get(index).cloned() else {
            return Ok(());
        };
        let (language, mut lines, body, _fields) = self.active_class_fields()?;
        let is_kotlin = language.is_kotlin();
        let index_tab = self.active_tab;
        let old = lines.join("\n");
        let before = self.doc().map(Document::caret_state).unwrap_or_default();
        let indent = format!("{}    ", body.indent);
        let stub = method_stub(&candidate, is_kotlin);
        let first = insert_members(&mut lines, body.close, &indent, &[stub]);
        let new = lines.join("\n");
        let caret = offset_of(&new, first + 1, indent.chars().count() + 1);
        self.generate_methods_open = false;
        self.apply_edit(index_tab, old, new, before, caret, caret);
        Ok(())
    }
}

/// Stub source for one override/implement candidate.
fn method_stub(candidate: &MethodCandidate, is_kotlin: bool) -> String {
    if is_kotlin {
        let params: Vec<String> = candidate
            .params
            .iter()
            .map(|(name, ty)| format!("{name}: {ty}"))
            .collect();
        let return_type = candidate
            .return_type
            .as_ref()
            .map(|ty| format!(": {ty}"))
            .unwrap_or_default();
        let body = if candidate.implement || candidate.return_type.is_some() {
            "    TODO()".to_string()
        } else {
            let args: Vec<&str> = candidate.params.iter().map(|(name, _)| name.as_str()).collect();
            format!("    super.{}({})", candidate.name, args.join(", "))
        };
        format!(
            "override fun {}({}){} {{\n{}\n}}",
            candidate.name,
            params.join(", "),
            return_type,
            body
        )
    } else {
        let params: Vec<String> = candidate
            .params
            .iter()
            .map(|(name, ty)| format!("{ty} {name}"))
            .collect();
        let return_type = candidate.return_type.clone().unwrap_or_else(|| "void".into());
        let body = if candidate.implement || candidate.return_type.is_some() {
            match return_type.as_str() {
                "void" => "    // TODO".to_string(),
                "boolean" => "    return false; // TODO".to_string(),
                "int" | "long" | "short" | "byte" => "    return 0; // TODO".to_string(),
                "float" | "double" => "    return 0.0; // TODO".to_string(),
                _ => "    return null; // TODO".to_string(),
            }
        } else {
            let args: Vec<&str> = candidate.params.iter().map(|(name, _)| name.as_str()).collect();
            format!("    super.{}({});", candidate.name, args.join(", "))
        };
        format!(
            "@Override\npublic {} {}({}) {{\n{}\n}}",
            return_type,
            candidate.name,
            params.join(", "),
            body
        )
    }
}

/// A variable declaration under the caret that Inline can expand.
#[derive(Clone, Debug, PartialEq, Eq)]
struct InlineTarget {
    name: String,
    initializer: String,
}

fn inline_target(lines: &[&str], line: usize) -> Option<InlineTarget> {
    let code = strip_line_comment(lines.get(line)?).trim();
    if let Some(rest) = code.strip_prefix("val ").or_else(|| code.strip_prefix("var ")) {
        let name: String = rest.chars().take_while(|c| is_word_char(*c)).collect();
        if name.is_empty() {
            return None;
        }
        let tail = &rest[name.len()..];
        let position = top_level_position(tail, '=')?;
        let initializer = tail[position + 1..].trim().to_string();
        if initializer.is_empty() {
            return None;
        }
        return Some(InlineTarget { name, initializer });
    }
    if code.ends_with(';') && code.contains('=') {
        let position = top_level_position(code, '=')?;
        let lhs = code[..position].trim();
        if lhs.is_empty() || lhs.contains('(') {
            return None;
        }
        let name = lhs.split_whitespace().last()?.trim_end_matches("[]").to_string();
        if !is_identifier(&name) {
            return None;
        }
        let initializer = code[position + 1..]
            .trim_end_matches(';')
            .trim()
            .to_string();
        if initializer.is_empty() {
            return None;
        }
        return Some(InlineTarget { name, initializer });
    }
    None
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
        // Tests never write Local History into the real %APPDATA%.
        studio.local_history_root = None;
        // ...nor crash-recovery snapshots.
        studio.recovery_root = None;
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
        // Run needs a synced configuration before it can try to save.
        studio.configs = vec![RunConfig {
            label: "app · debug".into(),
            task: ":app:assembleDebug".into(),
            module: ":app".into(),
            variant: "debug".into(),
            module_dir: root.join("app"),
            application_id: "example.app".into(),
        }];
        // An I/O failure during the replacement (not a conflict): the file is
        // still there, but Windows refuses to swap it while it is locked.
        #[cfg(windows)]
        let _lock = {
            use std::os::windows::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&file)
                .unwrap()
        };
        #[cfg(not(windows))]
        fs::remove_dir_all(&dir).unwrap();

        let err = studio.run_active().unwrap_err();
        assert!(err.contains("Save failed for"), "{err}");
        assert!(err.contains("did not start"), "{err}");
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
        let offset = offset_of("one\ntwo\nthree\n", 3, 1);
        assert_eq!(studio.restore_editor, Some((file.clone(), offset, offset)));
        assert_eq!(studio.doc().unwrap().caret, offset);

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
    fn bookmark_toggles_on_the_caret_line() {
        let root = scratch("bookmarks");
        let file = root.join("Main.kt");
        fs::write(&file, "class A {\n  fun b() {}\n}\n").unwrap();

        let mut studio = studio_for(&root);
        studio.open_at_line(&file, 2);
        studio.toggle_bookmark();
        assert_eq!(studio.bookmarks.len(), 1);
        assert_eq!(studio.bookmarks[0].line, 2);
        assert!(studio.bookmarks[0].label.contains("fun b"));

        studio.toggle_bookmark();
        assert!(studio.bookmarks.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn todo_scan_finds_commented_markers_only() {
        let text = "\
// TODO: wire the toolbar
fun x() { val TODO = 1 }
/* FIXME: race */
val url = \"https://example.com/XXX\"
# HACK: gradle workaround
 * XXX continuation
";
        let items = todo_items_in(Path::new("a.kt"), text);
        let markers: Vec<&str> = items.iter().map(|item| item.marker.as_str()).collect();
        assert_eq!(markers, vec!["TODO", "FIXME", "HACK", "XXX"]);
        assert_eq!(items[0].line, 1);
        assert_eq!(items[1].line, 3);
        assert_eq!(items[2].line, 5);
        assert_eq!(items[3].line, 6);
    }

    #[test]
    fn history_snapshots_are_listed_newest_first_and_pruned() {
        let root = scratch("history");
        let file = Path::new("D:\\work\\Main.kt");
        snapshot_file(&root, file, "one").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(25));
        snapshot_file(&root, file, "two").unwrap();
        let entries = list_history(&root, file);
        assert_eq!(entries.len(), 2);
        assert_eq!(fs::read_to_string(&entries[0].path).unwrap(), "two");
        assert!(list_history(&root, Path::new("D:\\work\\Other.kt")).is_empty());

        for index in 0..55 {
            snapshot_file(&root, file, &format!("v{index}"));
        }
        assert_eq!(list_history(&root, file).len(), 50);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn timestamps_render_utc() {
        assert_eq!(format_timestamp(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(
            format_timestamp(1_767_225_600_000),
            "2026-01-01 00:00:00 UTC"
        );
    }

    #[test]
    fn goto_line_clamps_to_the_file() {
        let root = scratch("gotoline");
        let file = root.join("Main.kt");
        fs::write(&file, "one\ntwo\nthree\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.open_goto_line();
        studio.goto_line_query = "2".to_string();
        studio.apply_goto_line().unwrap();
        assert_eq!(studio.cursor, (2, 1));

        studio.open_goto_line();
        studio.goto_line_query = "99".to_string();
        studio.apply_goto_line().unwrap();
        assert_eq!(studio.cursor.0, 3);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn recent_locations_record_navigation() {
        let root = scratch("recent");
        let a = root.join("A.kt");
        fs::write(&a, "one\ntwo\n").unwrap();
        let b = root.join("B.kt");
        fs::write(&b, "x\ny\n").unwrap();

        let mut studio = studio_for(&root);
        studio.open_at_line(&a, 2);
        studio.open_at_line(&b, 1);
        studio.open_at_line(&a, 2);
        let entries = studio.recent_locations.entries();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0], (a.clone(), 2));
        assert_eq!(entries[1], (b.clone(), 1));

        studio.open_recent_location(1);
        assert_eq!(studio.doc().unwrap().path, b);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn line_operations_edit_the_whole_document() {
        let root = scratch("lineops");
        let file = root.join("a.txt");
        fs::write(&file, "b\na\nb\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.apply_line_operation(LineOperation::Sort);
        assert_eq!(studio.doc().unwrap().text, "a\nb\nb\n");
        studio.apply_line_operation(LineOperation::RemoveDuplicates);
        assert_eq!(studio.doc().unwrap().text, "a\nb\n");
        studio.apply_line_operation(LineOperation::ToggleLineEndings);
        assert_eq!(studio.doc().unwrap().text, "a\r\nb\r\n");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn replace_active_and_all_edit_the_buffer() {
        let root = scratch("replace");
        let file = root.join("a.txt");
        fs::write(&file, "alpha beta alpha\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.find.open = true;
        studio.find.query = "alpha".to_string();
        studio.find.replace = "gamma".to_string();
        studio.refresh_find();

        assert!(studio.replace_active());
        assert_eq!(studio.doc().unwrap().text, "gamma beta alpha\n");

        let count = studio.replace_all_active();
        assert_eq!(count, 1);
        assert_eq!(studio.doc().unwrap().text, "gamma beta gamma\n");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn surround_wraps_the_caret_line() {
        let root = scratch("surround");
        let file = root.join("a.kt");
        fs::write(&file, "val x = 1\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        // Select the whole line so the block template keeps it intact.
        studio.doc_mut().unwrap().set_caret(9, 0);
        let index = crate::surround::templates()
            .iter()
            .position(|template| template.label == "if")
            .unwrap();
        studio.apply_surround(index);
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains("if"));
        assert!(text.contains("val x = 1"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn class_search_indexes_project_declarations() {
        let root = scratch("symbols");
        let package = root.join("app/src/main/java/com/example");
        fs::create_dir_all(&package).unwrap();
        fs::write(
            package.join("MainActivity.kt"),
            "package com.example\n\nclass MainActivity {\n  fun onCreate() {}\n}\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.open_class_search();
        let results = studio.class_search_results();
        assert!(results
            .iter()
            .any(|declaration| declaration.name == "MainActivity"));
        assert!(results.iter().any(|declaration| declaration.name == "onCreate"));

        studio.class_search_query = "mainact".to_string();
        let results = studio.class_search_results();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].name, "MainActivity");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn toggle_case_flips_the_whole_document() {
        let root = scratch("casetoggle");
        let file = root.join("a.txt");
        fs::write(&file, "AbC").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.toggle_case_selection();
        assert_eq!(studio.doc().unwrap().text, "aBc");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn properties_files_get_an_outline() {
        let root = scratch("properties");
        let file = root.join("gradle.properties");
        fs::write(
            &file,
            "# comment\norg.gradle.jvmargs=-Xmx2g\nandroid.useAndroidX=true\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        let labels: Vec<String> = studio
            .structure()
            .iter()
            .map(|item| item.label.clone())
            .collect();
        assert_eq!(labels, vec!["org.gradle.jvmargs", "android.useAndroidX"]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn closed_tabs_reopen_with_their_caret() {
        let root = scratch("reopen");
        let file = root.join("a.txt");
        fs::write(&file, "one\ntwo\n").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.doc_mut().unwrap().set_caret(5, 5);
        studio.request_close_tab(0);
        assert!(studio.tabs.is_empty());

        studio.reopen_closed_tab().unwrap();
        assert_eq!(studio.tabs.len(), 1);
        assert_eq!(studio.doc().unwrap().caret, 5);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn utf16_files_open_and_save_in_their_encoding() {
        let root = scratch("encoding");
        let file = root.join("notes.txt");
        let bytes = crate::encoding::encode("héllo\n", crate::encoding::Encoding::Utf16Le);
        fs::write(&file, &bytes).unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        assert_eq!(studio.doc().unwrap().text, "héllo\n");
        assert_eq!(
            studio.doc().unwrap().encoding,
            crate::encoding::Encoding::Utf16Le
        );
        // The default save action would add a newline; keep this about encoding.
        studio.save_actions.ensure_final_newline = false;
        studio.doc_mut().unwrap().text.push('!');
        studio.save_active().unwrap();
        let saved = fs::read(&file).unwrap();
        assert_eq!(crate::encoding::decode(&saved).text, "héllo\n!");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn switch_encoding_refuses_a_dirty_buffer() {
        let root = scratch("switch-encoding-dirty");
        let file = root.join("a.txt");
        fs::write(&file, "hello").unwrap();
        let mut studio = studio_for(&root);
        studio.open_tab(&file);
        studio.doc_mut().unwrap().text.push('!');

        let error = studio
            .switch_encoding(crate::encoding::Encoding::Utf16Le)
            .unwrap_err();
        assert!(error.to_lowercase().contains("save"), "{error}");
        assert_eq!(
            studio.doc().unwrap().encoding,
            crate::encoding::Encoding::Utf8,
            "a refused switch must not touch the encoding"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "hello");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn switch_encoding_refuses_a_missing_file() {
        let root = scratch("switch-encoding-missing");
        let file = root.join("gone.txt");
        fs::write(&file, "hello").unwrap();
        let mut studio = studio_for(&root);
        studio.open_tab(&file);
        fs::remove_file(&file).unwrap();

        let error = studio
            .switch_encoding(crate::encoding::Encoding::Utf8Bom)
            .unwrap_err();
        assert!(error.contains("no longer exists"), "{error}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn switch_encoding_reinterprets_the_disk_bytes_as_one_undo_step() {
        let root = scratch("switch-encoding");
        let file = root.join("utf16.txt");
        let text = "héllo\n";
        let bytes = crate::encoding::encode(text, crate::encoding::Encoding::Utf16Le);
        fs::write(&file, &bytes).unwrap();

        let mut studio = studio_for(&root);
        studio.open_tab(&file);
        assert_eq!(studio.doc().unwrap().text, text);
        assert!(!studio.doc().unwrap().dirty());

        // The bytes are UTF-16 LE, but the user asserts they are UTF-8.
        studio
            .switch_encoding(crate::encoding::Encoding::Utf8)
            .unwrap();
        let doc = studio.doc().unwrap();
        assert_eq!(doc.encoding, crate::encoding::Encoding::Utf8);
        assert_eq!(doc.text, crate::encoding::reinterpret(&bytes, crate::encoding::Encoding::Utf8));
        assert_ne!(doc.text, text);
        assert!(doc.dirty(), "the reinterpreted buffer must stay dirty");
        assert_eq!(doc.history.depth(), 1, "one undo step");
        assert_eq!(
            fs::read(&file).unwrap(),
            bytes,
            "switching encoding must not save"
        );

        // Undo restores the text the buffer had before the switch.
        assert!(studio.doc_mut().unwrap().undo().is_some());
        assert_eq!(studio.doc().unwrap().text, text);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn layout_attribute_edit_changes_only_the_selected_element() {
        let root = scratch("layoutedit");
        let file = root.join("activity_main.xml");
        fs::write(
            &file,
            "<LinearLayout android:orientation=\"vertical\">\n  <Button android:text=\"A\" />\n  <Button android:text=\"B\" />\n</LinearLayout>\n",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&file);
        studio.refresh_layout_elements();
        // Elements in document order: LinearLayout, Button, Button.
        studio.select_layout_element(2);
        assert_eq!(studio.layout_attr_text, "B");
        studio.apply_layout_attribute("android:text", "Save").unwrap();
        let text = studio.doc().unwrap().text.clone();
        assert!(
            text.contains("android:text=\"A\""),
            "first button changed: {text}"
        );
        assert!(text.contains("android:text=\"Save\""));
        assert!(!text.contains("android:text=\"B\""));

        // One undo step puts the old value back.
        studio.undo();
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains("android:text=\"B\""), "undo failed: {text}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn qr_pairing_generates_a_square_matrix_and_service() {
        let root = scratch("qr");
        let mut studio = studio_for(&root);
        studio.start_qr_pairing().unwrap();
        let modules = studio.qr_modules.as_ref().unwrap();
        assert!(!modules.is_empty());
        assert!(modules.iter().all(|row| row.len() == modules.len()));
        assert!(studio.qr_service.starts_with("adb-"));
        assert_eq!(studio.qr_password.len(), 32);
        assert!(!studio.qr_ready);
        assert!(studio.pair_with_qr().is_err());

        let first = studio.qr_password.clone();
        std::thread::sleep(std::time::Duration::from_millis(2));
        studio.start_qr_pairing().unwrap();
        assert_ne!(first, studio.qr_password);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn avd_wizard_creates_and_refuses_duplicates() {
        let root = scratch("avdhome");
        let mut studio = studio_for(&root);
        studio.avd_home = root.clone();
        studio.avd_wizard_images = vec![crate::avd::SystemImage {
            api: "android-37.0".to_string(),
            variant: "google_apis_playstore".to_string(),
            abi: "x86_64".to_string(),
            path: root.join("system-images"),
        }];
        studio.avd_wizard_profiles =
            crate::avd::parse_hardware_profiles(DEFAULT_HARDWARE_PROFILES);
        studio.avd_wizard_name = "Test_AVD".to_string();
        studio.avd_wizard_ram = 1024;

        studio.create_avd().unwrap();
        assert!(root.join("Test_AVD.avd").join("config.ini").is_file());
        assert!(root.join("Test_AVD.ini").is_file());
        assert!(studio.create_avd().is_err());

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
    fn logcat_tag_and_pid_filters_narrow_the_stream() {
        let root = scratch("logcat-tag-pid");
        let mut studio = studio_for(&root);
        let activity = "12-11 14:23:45.678  1234  5678 I ActivityManager: Start proc";
        let other_pid = "12-11 14:23:46.678  4321  5678 E ActivityManager: crash";
        let other_tag = "12-11 14:23:47.678  1234  5678 W Choreographer: skipped";
        let stack = "\tat android.app.ActivityThread.performLaunchActivity(ActivityThread.java:3449)";

        // Tag is a case-insensitive substring of the parsed tag.
        studio.logcat_tag = "activity".to_string();
        assert!(studio.logcat_visible(activity));
        assert!(!studio.logcat_visible(other_tag));
        // Continuation lines have no tag or PID to test: the text filter decides.
        assert!(studio.logcat_visible(stack));

        // PID must match exactly, and combines with the tag by AND.
        studio.logcat_tag.clear();
        studio.logcat_pid = "1234".to_string();
        assert!(studio.logcat_visible(activity));
        assert!(!studio.logcat_visible(other_pid));
        studio.logcat_tag = "manager".to_string();
        assert!(studio.logcat_visible(activity));
        assert!(!studio.logcat_visible(other_pid), "tag and PID combine with AND");

        // The text filter still applies on top; unmatched stack traces hide.
        studio.logcat_tag.clear();
        studio.logcat_pid.clear();
        studio.logcat_filter = "skipped".to_string();
        assert!(studio.logcat_visible(other_tag));
        assert!(!studio.logcat_visible(stack));
        assert!(!studio.logcat_visible(activity));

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

    #[test]
    fn non_ascii_selection_replacement_undoes_in_one_step() {
        let root = scratch("unicode-selection");
        let path = root.join("unicode.txt");
        fs::write(&path, "héllo 🌍 café").unwrap();
        let mut doc = Document::open(&path).unwrap();
        let original = doc.text.clone();
        let byte = doc.text.find("🌍").unwrap();
        let char_index = doc.text[..byte].chars().count();
        let selection_end = char_index + 1;

        doc.caret = selection_end;
        doc.anchor = char_index;
        doc.text.replace_range(byte..byte + "🌍".len(), "wörld");
        doc.record_typed_change(
            Caret {
                primary: selection_end,
                secondary: char_index,
            },
            Caret::at(char_index + 5),
        );
        assert_eq!(doc.text, "héllo wörld café");
        assert!(doc.dirty());
        assert_eq!(doc.history.depth(), 1);

        let caret = doc.undo().unwrap();
        assert_eq!(doc.text, original, "undo must restore the emoji exactly");
        assert_eq!(caret.primary, selection_end);
        assert_eq!(caret.secondary, char_index);
        assert!(!doc.dirty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn each_line_command_is_a_single_undo_step() {
        let root = scratch("line-command-undo");
        fs::write(root.join("a.txt"), "alpha\nbeta\n").unwrap();
        let mut studio = studio_for(&root);
        studio.open_tab(&root.join("a.txt"));
        studio.cursor = (1, 1);
        studio.tabs[0].set_caret(0, 0);

        studio.duplicate_line();
        assert_eq!(studio.doc().unwrap().text, "alpha\nalpha\nbeta\n");
        // Back to the first line before commenting it.
        studio.cursor = (1, 1);
        studio.doc_mut().unwrap().set_caret(0, 0);
        studio.toggle_comment();
        assert_eq!(studio.doc().unwrap().text, "// alpha\nalpha\nbeta\n");

        assert!(studio.undo());
        assert_eq!(
            studio.doc().unwrap().text,
            "alpha\nalpha\nbeta\n",
            "one undo must remove the comment, not half of it"
        );
        assert!(studio.undo());
        assert_eq!(studio.doc().unwrap().text, "alpha\nbeta\n");
        assert!(!studio.doc().unwrap().dirty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn closing_a_project_is_prompted_when_a_tab_is_dirty() {
        let root = scratch("close-project-prompt");
        fs::write(root.join("a.txt"), "alpha").unwrap();
        let mut studio = studio_for(&root);
        studio.open_tab(&root.join("a.txt"));
        studio.doc_mut().unwrap().text.push('!');

        studio.request_close_project();
        assert_eq!(studio.pending, Some(PendingSwitch::CloseProject));
        studio.resolve_pending(SwitchChoice::Cancel);
        assert!(studio.project.is_some());
        assert!(studio.pending.is_none());

        studio.request_close_project();
        studio.resolve_pending(SwitchChoice::Save);
        assert!(studio.project.is_none());
        assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "alpha!");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn new_project_generates_opens_and_shows_the_starter_activity() {
        let root = scratch("new-project");
        let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
        studio.restore_session = false;
        studio.start_new_project();
        {
            let wizard = studio.new_project.as_mut().unwrap();
            wizard.app_name = "Hello & Co".into();
            wizard.package = "com.example.hello".into();
            wizard.location = root.display().to_string();
        }

        let destination = studio.finish_new_project().unwrap();
        assert_eq!(destination, root.join("Hello & Co"));
        assert_eq!(studio.project.as_deref(), Some(destination.as_path()));
        assert!(studio.new_project.is_none(), "the wizard closes after Finish");
        assert_eq!(
            studio.doc().map(|d| d.file_name()),
            Some("MainActivity.java".to_string()),
            "the starter activity should be open"
        );
        assert!(studio.doc().unwrap().path.ends_with(Path::new(
            "app/src/main/java/com/example/hello/MainActivity.java"
        )));
        // The window starts discovery itself; the model never blocks on it.
        assert!(matches!(studio.sync, SyncState::Never));
        assert!(studio.configs.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cancelling_the_new_project_wizard_writes_nothing() {
        let root = scratch("new-cancel");
        let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
        studio.restore_session = false;
        studio.start_new_project();
        let wizard = studio.new_project.as_mut().unwrap();
        wizard.app_name = "Never Written".into();
        wizard.location = root.display().to_string();

        studio.cancel_new_project();
        assert!(studio.new_project.is_none());
        assert!(!root.join("Never Written").exists());
        assert!(studio.project.is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_invalid_new_project_destination_keeps_the_wizard_and_writes_nothing() {
        let root = scratch("new-invalid");
        let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
        studio.restore_session = false;
        studio.start_new_project();
        let wizard = studio.new_project.as_mut().unwrap();
        wizard.location = root.join("missing parent").display().to_string();

        let error = studio.finish_new_project().unwrap_err();
        assert!(error.contains("does not exist"), "{error}");
        assert!(studio.new_project.is_some(), "wizard must stay open");
        assert!(studio.project.is_none());
        assert!(!root.join("missing parent/My Application").exists());

        let _ = fs::remove_dir_all(&root);
    }

    fn variants_fixture_model() -> (crate::sync::ProjectModel, PathBuf) {
        use crate::sync::{ProjectModel, Variant};
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/variants-app");
        let dir = project.join("products/client");
        let make = |name: &str, flavor: &str, id: &str| Variant {
            module_path: ":mobile".into(),
            module_name: "mobile".into(),
            module_dir: dir.clone(),
            name: name.into(),
            build_type: "debug".into(),
            flavors: vec![flavor.into()],
            application_id: id.into(),
            resource_dirs: vec![
                dir.join("src/debug/res"),
                dir.join(format!("src/{flavor}/res")),
                dir.join("src/main/res"),
            ],
            java_dirs: vec![dir.join("src/main/java")],
            manifests: vec![dir.join("src/main/AndroidManifest.xml")],
        };
        let model = ProjectModel {
            gradle: "9.5.0".into(),
            agp: Some("9.3.1".into()),
            variants: vec![
                make("freeDebug", "free", "com.example.variants.free"),
                make("proDebug", "pro", "com.example.variants.pro"),
            ],
            library_modules: vec![],
        };
        (model, project)
    }

    fn selected_text(doc: &Document) -> String {
        let start = doc.caret.min(doc.anchor);
        let end = doc.caret.max(doc.anchor);
        doc.text.chars().skip(start).take(end - start).collect()
    }

    #[test]
    fn android_view_uses_the_remapped_module_and_opens_real_files() {
        let (model, project) = variants_fixture_model();
        let mut studio = studio_for(&project);
        studio.apply_sync(model);

        let nodes = studio.android_nodes();
        assert!(nodes.iter().any(|n| n.label == "mobile"), "module row");
        assert!(nodes.iter().any(|n| n.label == "manifests"));
        assert!(nodes.iter().any(|n| n.label == "layout"));
        assert!(nodes.iter().any(|n| n.label == "values"));
        assert!(
            nodes
                .iter()
                .any(|n| n.label == "activity_main.xml"
                    && n.file.as_ref().is_some_and(|p| p.ends_with(Path::new("src/main/res/layout/activity_main.xml")))),
            "layout row should point at the real file"
        );
        assert!(
            nodes
                .iter()
                .filter(|n| n.label == "AndroidManifest.xml")
                .all(|n| n.file.as_ref().is_some_and(|p| p.is_file())),
            "every manifest row must be a real file"
        );

        // Collapsing a group hides its files.
        let res_key = nodes
            .iter()
            .find(|n| n.label == "res")
            .map(|n| n.key.clone())
            .unwrap();
        studio.toggle_android_group(&res_key);
        let nodes = studio.android_nodes();
        let visible = studio.visible_android(&nodes);
        assert!(visible.iter().any(|n| n.label == "res"));
        assert!(
            !visible.iter().any(|n| n.label == "activity_main.xml"),
            "collapsed res still showed files"
        );
    }

    #[test]
    fn declaration_jump_follows_the_variant_and_back_returns() {
        let (model, project) = variants_fixture_model();
        let mut studio = studio_for(&project);
        studio.apply_sync(model);

        let layout = project.join("products/client/src/main/res/layout/activity_main.xml");
        studio.request_file(&layout);
        let offset = studio
            .doc()
            .unwrap()
            .text
            .find("@string/app_name")
            .unwrap()
            + 3;
        studio.goto_declaration_at(&layout, offset).unwrap();
        let doc = studio.doc().unwrap();
        assert!(
            doc.path.ends_with(Path::new("src/free/res/values/overlay.xml")),
            "freeDebug must open the free declaration: {:?}",
            doc.path
        );
        assert_eq!(selected_text(doc), "app_name", "the name must be selected");

        studio.nav_back();
        assert_eq!(
            studio.doc().map(|d| d.path.clone()),
            Some(layout.clone()),
            "Back must return to the reference"
        );

        // Switch variant without touching the layout buffer.
        studio.selected_config = 1;
        studio.request_file(&layout);
        studio.goto_declaration_at(&layout, offset).unwrap();
        assert!(
            studio
                .doc()
                .unwrap()
                .path
                .ends_with(Path::new("src/pro/res/values/overlay.xml")),
            "proDebug must open the pro declaration"
        );
    }

    #[test]
    fn switching_variants_refreshes_the_tree_but_keeps_unsaved_edits() {
        let (model, project) = variants_fixture_model();
        let mut studio = studio_for(&project);
        studio.apply_sync(model);
        let layout = project.join("products/client/src/main/res/layout/activity_main.xml");
        studio.request_file(&layout);
        studio.doc_mut().unwrap().text.push_str("<!-- edit -->");
        assert!(studio.doc().unwrap().dirty());

        studio.selected_config = 1;
        let nodes = studio.android_nodes();
        assert_eq!(
            studio.android_cache.as_ref().map(|(key, _)| key.as_str()),
            Some(":mobile|proDebug"),
            "switching variants must rebuild the Android roots"
        );
        assert!(
            nodes.iter().any(|n| n.label == "activity_main.xml"),
            "tree should still list the layout"
        );
        let doc = studio.doc().unwrap();
        assert!(doc.dirty(), "variant switch dropped the unsaved edit");
        assert!(doc.text.ends_with("<!-- edit -->"));
    }

    #[test]
    fn java_r_string_references_resolve_or_refuse_a_foreign_r() {
        let (model, project) = variants_fixture_model();
        let mut studio = studio_for(&project);
        studio.apply_sync(model);

        let activity = project.join("products/client/src/main/java/com/example/variants/MainActivity.java");
        studio.request_file(&activity);
        let offset = studio
            .doc()
            .unwrap()
            .text
            .find("R.string.only_main")
            .unwrap()
            + 3;
        studio.goto_declaration_at(&activity, offset).unwrap();
        let doc = studio.doc().unwrap();
        assert!(doc.path.ends_with(Path::new("src/main/res/values/strings.xml")));
        assert_eq!(selected_text(doc), "only_main");

        // The same Java reference follows the selected variant too.
        studio.request_file(&activity);
        let text = studio.doc().unwrap().text.clone();
        studio.doc_mut().unwrap().text = text.replace("R.string.only_main", "R.string.app_name");
        let offset = studio.doc().unwrap().text.find("R.string.app_name").unwrap() + 3;
        studio.goto_declaration_at(&activity, offset).unwrap();
        assert!(studio
            .doc()
            .unwrap()
            .path
            .ends_with(Path::new("src/free/res/values/overlay.xml")));
        studio.selected_config = 1;
        studio.request_file(&activity);
        let offset = studio.doc().unwrap().text.find("R.string.app_name").unwrap() + 3;
        studio.goto_declaration_at(&activity, offset).unwrap();
        assert!(
            studio
                .doc()
                .unwrap()
                .path
                .ends_with(Path::new("src/pro/res/values/overlay.xml")),
            "R.string.app_name must follow the variant"
        );

        studio.request_file(&activity);
        let text = studio.doc().unwrap().text.clone();
        let missing = text.find("R.string.app_name").unwrap() + 3;
        studio.doc_mut().unwrap().text = text.replace("R.string.app_name", "R.string.does_not_exist");
        let error = studio.goto_declaration_at(&activity, missing).unwrap_err();
        assert!(error.contains("No declaration"), "{error}");

        // A file whose R is another module's must not claim a local match.
        let foreign = project.join("products/client/src/main/java/com/example/variants/Foreign.java");
        fs::write(
            &foreign,
            "package com.example.variants;\nimport com.other.R;\nclass Foreign { int x = R.string.app_name; }\n",
        )
        .unwrap();
        studio.request_file(&foreign);
        let offset = studio.doc().unwrap().text.find("R.string").unwrap() + 2;
        let error = studio.goto_declaration_at(&foreign, offset).unwrap_err();
        assert!(error.contains("imported from com.other"), "{error}");
        fs::remove_file(&foreign).unwrap();
    }

    #[test]
    fn find_in_files_searches_saved_and_unsaved_files_and_excludes_build() {
        let root = scratch("find-files");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("build")).unwrap();
        fs::write(
            root.join("src/Saved.java"),
            "// needleSaved\nclass Saved {}\n",
        )
        .unwrap();
        let buffer = root.join("src/Buffer.java");
        fs::write(&buffer, "// needleOnDisk\n").unwrap();
        fs::write(root.join("build/Generated.java"), "// needleBuild\n").unwrap();
        fs::write(root.join("src/blob.bin"), b"needle\0binary").unwrap();

        let mut studio = studio_for(&root);
        studio.request_file(&buffer);
        studio.doc_mut().unwrap().text = "// héllo 🌍 needleUnsaved\n".into();
        studio.find_in_files.query = "needle".into();
        studio.find_in_files.case_sensitive = true;
        studio.open_find_in_files();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while studio.find_in_files.searching && std::time::Instant::now() < deadline {
            studio.poll_find_in_files();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!studio.find_in_files.searching, "search did not finish");
        let relatives: Vec<&str> = studio
            .find_in_files
            .results
            .iter()
            .map(|f| f.relative.as_str())
            .collect();
        assert_eq!(relatives, vec!["src/Buffer.java", "src/Saved.java"]);
        let buffer_hits = &studio.find_in_files.results[0].matches;
        assert_eq!(buffer_hits.len(), 1, "fresh and disk copies must not duplicate");
        assert!(buffer_hits[0].preview.contains("needleUnsaved"));
        assert!(!buffer_hits[0].preview.contains("needleOnDisk"));

        // Selection lands on the exact characters after the Unicode prefix.
        studio.open_find_in_files_hit(0).unwrap();
        let doc = studio.doc().unwrap();
        let start = doc.caret.min(doc.anchor);
        let end = doc.caret.max(doc.anchor);
        let selected: String = doc.text.chars().skip(start).take(end - start).collect();
        assert_eq!(selected, "needle", "Enter must select exactly the match");
        assert_eq!(studio.cursor, (1, 12), "selection starts after the emoji");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn find_in_files_enter_jump_is_backed_out_to_the_original_caret() {
        let root = scratch("find-back");
        fs::write(root.join("a.txt"), "alpha beta gamma\n").unwrap();
        fs::write(root.join("b.txt"), "delta needle epsilon\n").unwrap();
        let mut studio = studio_for(&root);
        let a = root.join("a.txt");
        studio.request_file(&a);
        studio.doc_mut().unwrap().set_caret(7, 7);
        studio.update_history_position();

        studio.find_in_files.query = "needle".into();
        studio.open_find_in_files();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while studio.find_in_files.searching && std::time::Instant::now() < deadline {
            studio.poll_find_in_files();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        studio.open_find_in_files_hit(0).unwrap();
        assert_eq!(studio.doc().map(|d| d.file_name()), Some("b.txt".into()));
        assert!(studio.nav_back());
        assert_eq!(studio.doc().map(|d| d.file_name()), Some("a.txt".into()));
        assert_eq!(studio.doc().unwrap().caret, 7, "Back must restore the original caret");

        // A hit in the file already open must also leave a separate history
        // entry; otherwise Back would stay on the match.
        studio.find_in_files.query = "beta".into();
        studio.start_find_in_files();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while studio.find_in_files.searching && std::time::Instant::now() < deadline {
            studio.poll_find_in_files();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        studio.open_find_in_files_hit(0).unwrap();
        assert_eq!(studio.doc().map(|d| d.file_name()), Some("a.txt".into()));
        assert_eq!(studio.cursor, (1, 7));
        assert!(studio.nav_back());
        assert_eq!(
            studio.doc().unwrap().caret,
            7,
            "same-file Back must return to the pre-search caret"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stale_find_results_never_replace_a_newer_query() {
        use crate::findinfiles::{FindInFilesState, SearchOutcome};
        let mut studio = studio_for(&scratch("find-stale"));
        studio.find_in_files = FindInFilesState {
            query: "new".into(),
            ..FindInFilesState::default()
        };
        studio.find_in_files_generation = 5;
        studio.apply_find_outcome(SearchOutcome {
            generation: 4,
            query: "old".into(),
            case_sensitive: false,
            files: vec![],
            truncated: false,
        });
        assert!(
            studio.find_in_files.results.is_empty(),
            "an older generation replaced the newest query"
        );
        studio.apply_find_outcome(SearchOutcome {
            generation: 5,
            query: "new".into(),
            case_sensitive: false,
            files: vec![],
            truncated: false,
        });
        assert!(!studio.find_in_files.searching);
    }

    #[test]
    fn ambiguous_qualified_declarations_open_a_chooser_instead_of_guessing() {
        use crate::sync::{ProjectModel, Variant};
        let root = scratch("qualified");
        let res = root.join("values-fr");
        fs::create_dir_all(&res).unwrap();
        let declared = res.join("strings.xml");
        fs::write(
            &declared,
            "<resources>\n    <string name=\"app_name\">Bonjour</string>\n</resources>\n",
        )
        .unwrap();
        let layout = root.join("activity_main.xml");
        fs::write(&layout, "<TextView android:text=\"@string/app_name\"/>\n").unwrap();

        let variant = Variant {
            module_path: ":app".into(),
            module_name: "app".into(),
            module_dir: root.clone(),
            name: "debug".into(),
            build_type: "debug".into(),
            flavors: vec![],
            application_id: "com.example.qualified".into(),
            resource_dirs: vec![root.clone()],
            java_dirs: vec![],
            manifests: vec![],
        };
        let model = ProjectModel {
            gradle: "9.5.0".into(),
            agp: Some("9.3.1".into()),
            variants: vec![variant],
            library_modules: vec![],
        };
        let mut studio = studio_for(&root);
        studio.apply_sync(model);
        studio.request_file(&layout);
        let offset = studio.doc().unwrap().text.find("app_name").unwrap();
        let error = studio.goto_declaration_at(&layout, offset).unwrap_err();
        assert!(error.contains("choose one"));
        assert_eq!(studio.declaration_candidates.len(), 1);
        assert!(studio.declaration_candidates_open);
        assert_eq!(
            studio.doc().map(|d| d.path.clone()),
            Some(layout.clone()),
            "ambiguity must not move the editor"
        );

        studio.choose_declaration(0);
        assert!(!studio.declaration_candidates_open);
        assert_eq!(studio.doc().map(|d| d.path.clone()), Some(declared));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resource_view_refreshes_on_save_and_external_change_but_not_typing() {
        let (model, project) = variants_fixture_model();
        let mut studio = studio_for(&project);
        studio.apply_sync(model);
        studio.project_view = ProjectView::Android;
        let _ = studio.android_nodes();
        assert!(studio.android_cache.is_some());

        let strings = project.join("products/client/src/main/res/values/strings.xml");
        studio.request_file(&strings);
        studio.doc_mut().unwrap().text.push(' ');
        assert!(studio.doc().unwrap().dirty());
        assert!(
            matches!(studio.sync, SyncState::Ready { .. }),
            "typing must not start Gradle"
        );
        assert!(studio.android_cache.is_some(), "typing should not rebuild the tree");

        studio.save_active().unwrap();
        assert!(studio.android_cache.is_none(), "saving a resource should refresh rows");

        let _ = studio.android_nodes();
        let added = project.join("products/client/src/free/res/values/extra.xml");
        fs::write(&added, "<resources><string name=\"extra\">Extra</string></resources>\n").unwrap();
        studio.android_checked = Some(
            std::time::Instant::now() - std::time::Duration::from_secs(10),
        );
        studio.maintain_android_view();
        assert!(
            studio.android_cache.is_none(),
            "an external resource file must refresh the Android view"
        );
        assert!(
            matches!(studio.sync, SyncState::Ready { .. }),
            "refresh must not start Gradle sync"
        );
        fs::remove_file(&added).unwrap();
    }

    #[test]
    fn a_normal_save_writes_the_buffer_and_cleans_it() {
        let root = scratch("save-normal");
        let file = root.join("notes.txt");
        fs::write(&file, "A").unwrap();
        let mut doc = Document::open(&file).unwrap();
        doc.text = "B".to_string();
        assert!(doc.dirty());

        doc.save().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "B");
        assert!(!doc.dirty());
        assert!(!doc.can_undo());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn save_refuses_to_overwrite_a_newer_version_on_disk() {
        let root = scratch("save-conflict");
        let file = root.join("notes.txt");
        fs::write(&file, "A").unwrap();
        let mut doc = Document::open(&file).unwrap();
        doc.text = "B".to_string();

        // Another editor or a Git operation writes C after open.
        fs::write(&file, "C").unwrap();

        let error = doc.save().unwrap_err();
        assert!(matches!(error, SaveError::Conflict), "{error}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "C", "C must stay on disk");
        assert_eq!(doc.text, "B", "B must stay in the editor");
        assert!(doc.dirty());

        // The explicit overwrite is the only way the disk version is replaced.
        doc.overwrite_disk().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "B");
        assert!(!doc.dirty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reload_takes_the_disk_version_and_can_be_undone() {
        let root = scratch("save-reload");
        let file = root.join("notes.txt");
        fs::write(&file, "A").unwrap();
        let mut doc = Document::open(&file).unwrap();
        doc.text = "B".to_string();
        fs::write(&file, "C").unwrap();
        assert!(doc.save().is_err());

        doc.reload_from_disk().unwrap();
        assert_eq!(doc.text, "C");
        assert!(!doc.dirty());
        assert_eq!(fs::read_to_string(&file).unwrap(), "C");

        // The discarded buffer is still recoverable through undo.
        doc.undo().expect("reload is undoable");
        assert_eq!(doc.text, "B");
        assert!(doc.dirty());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn failed_replacement_keeps_the_original_file() {
        use std::os::windows::fs::OpenOptionsExt;

        let root = scratch("save-locked");
        let file = root.join("notes.txt");
        fs::write(&file, "A").unwrap();
        let mut doc = Document::open(&file).unwrap();
        doc.text = "B".to_string();

        // Hold the destination without sharing so the replacement must fail.
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&file)
            .unwrap();

        let error = doc.save().unwrap_err();
        assert!(matches!(error, SaveError::Io(_)), "{error}");
        drop(lock);

        assert_eq!(fs::read_to_string(&file).unwrap(), "A", "original was damaged");
        assert_eq!(doc.text, "B");
        assert!(doc.dirty());
        let leftovers = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".rstudio-"))
            .count();
        assert_eq!(leftovers, 0, "a failed save left a temp file behind");

        // With the lock gone the same save succeeds.
        doc.save().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "B");
        assert!(!doc.dirty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_conflicted_save_blocks_run_and_keeps_the_buffer_dirty() {
        let root = scratch("run-conflict");
        fs::write(root.join("settings.gradle.kts"), "").unwrap();
        let file = root.join("notes.txt");
        fs::write(&file, "A").unwrap();
        let mut studio = studio_for(&root);
        studio.open_tab(&file);
        studio.configs = vec![RunConfig {
            label: "app · debug".into(),
            task: ":app:assembleDebug".into(),
            module: ":app".into(),
            variant: "debug".into(),
            module_dir: root.join("app"),
            application_id: "example.app".into(),
        }];
        studio.doc_mut().unwrap().text = "B".to_string();
        fs::write(&file, "C").unwrap();

        let error = studio.run_active().unwrap_err();
        assert!(error.contains("did not start"), "{error}");
        assert!(studio.run.is_none(), "the build must not start");
        assert!(studio.save_conflict.is_some(), "the conflict dialog must open");
        assert_eq!(fs::read_to_string(&file).unwrap(), "C");
        assert_eq!(studio.doc().unwrap().text, "B");
        assert!(studio.doc().unwrap().dirty());

        // Cancelling keeps the buffer dirty, and Run still refuses.
        studio.cancel_save_conflict();
        assert!(studio.run_active().is_err());
        assert!(studio.run.is_none());
        assert!(studio.doc().unwrap().dirty());

        // Overwriting from the dialog is an explicit resolution.
        assert!(studio.save_active().is_err());
        studio.overwrite_save_conflict().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "B");
        assert!(!studio.doc().unwrap().dirty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_deleted_file_can_be_restored() {
        let root = scratch("delete-undo");
        let file = root.join("notes.txt");
        fs::write(&file, "keep me").unwrap();
        let mut studio = studio_for(&root);
        studio.open_tab(&file);

        studio.delete_active_file().unwrap();
        assert!(!file.exists());

        assert!(studio.undo_file_delete().unwrap());
        assert_eq!(fs::read_to_string(&file).unwrap(), "keep me");

        // Nothing left to restore.
        assert!(!studio.undo_file_delete().unwrap());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unsaved_edits_are_snapshotted_and_offered_after_a_restart() {
        let root = scratch("recovery");
        let recovery_root = scratch("recovery-store");
        let file = root.join("Main.kt");
        fs::write(&file, "fun main() {}").unwrap();

        let mut studio = studio_for(&root);
        studio.recovery_root = Some(recovery_root.clone());
        studio.open_tab(&file);
        studio.doc_mut().unwrap().text = "fun main() { changed }".to_string();
        studio.autosave_recovery();

        // A new session on the same project finds the snapshot...
        let mut restarted = studio_for(&root);
        restarted.recovery_root = Some(recovery_root.clone());
        restarted.load_project(&root);
        assert_eq!(restarted.recovery_pending.len(), 1);
        assert_eq!(restarted.recovery_pending[0].path, file);
        assert!(restarted.recovery_open, "pending snapshots open the dialog");

        // ...and restoring applies it as an unsaved buffer.
        restarted.restore_recovered();
        assert!(restarted.recovery_pending.is_empty());
        assert!(!restarted.recovery_open);
        assert_eq!(restarted.doc().unwrap().text, "fun main() { changed }");
        assert!(restarted.doc().unwrap().dirty());

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&recovery_root);
    }

    #[test]
    fn discarding_recovered_files_clears_the_snapshots() {
        let root = scratch("recovery-discard");
        let recovery_root = scratch("recovery-discard-store");
        let file = root.join("Main.kt");
        fs::write(&file, "original").unwrap();

        let mut studio = studio_for(&root);
        studio.recovery_root = Some(recovery_root.clone());
        studio.open_tab(&file);
        studio.doc_mut().unwrap().text = "unsaved".to_string();
        studio.autosave_recovery();

        let mut restarted = studio_for(&root);
        restarted.recovery_root = Some(recovery_root.clone());
        restarted.load_project(&root);
        assert_eq!(restarted.recovery_pending.len(), 1);

        restarted.discard_recovered();
        assert!(restarted.recovery_pending.is_empty());
        let store = recovery_root.join(crate::recovery::project_key(&root));
        assert!(crate::recovery::load_all(&store).is_empty());

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&recovery_root);
    }

    #[test]
    fn project_wide_replace_rewrites_files_on_disk() {
        let root = scratch("replace-project");
        fs::write(root.join("a.txt"), "needle one\n").unwrap();
        fs::write(root.join("b.txt"), "two needle\n").unwrap();
        let mut studio = studio_for(&root);
        studio.find_in_files.query = "needle".into();
        studio.find_in_files.replace_with = "pin".into();
        studio.open_find_in_files();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while studio.find_in_files.searching && std::time::Instant::now() < deadline {
            studio.poll_find_in_files();
        }
        assert!(!studio.find_in_files.searching, "search did not finish");

        studio.preview_replace_in_files();
        assert_eq!(studio.find_in_files.replace_preview.len(), 2);

        let total = studio.apply_replace_in_files().unwrap();
        assert_eq!(total, 2);
        assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "pin one\n");
        assert_eq!(fs::read_to_string(root.join("b.txt")).unwrap(), "two pin\n");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn smart_newline_carries_indentation_and_opens_a_block() {
        let root = scratch("smart-newline");
        let file = root.join("Main.kt");
        fs::write(&file, "    if (x) {").unwrap();
        let mut studio = studio_for(&root);
        studio.open_tab(&file);
        {
            let doc = studio.doc_mut().unwrap();
            let end = doc.text.chars().count();
            doc.set_caret(end, end);
        }

        assert!(studio.smart_newline());
        assert_eq!(studio.doc().unwrap().text, "    if (x) {\n        ");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn smart_newline_between_braces_moves_the_closing_brace_down() {
        let root = scratch("smart-newline-braces");
        let file = root.join("Main.kt");
        fs::write(&file, "fun f() {}").unwrap();
        let mut studio = studio_for(&root);
        studio.open_tab(&file);
        {
            let doc = studio.doc_mut().unwrap();
            // Caret right before the closing brace.
            doc.set_caret(9, 9);
        }

        assert!(studio.smart_newline());
        assert_eq!(studio.doc().unwrap().text, "fun f() {\n    \n}");
        let _ = fs::remove_dir_all(&root);
    }

    // ------------------------------------------------------------- folding

    fn fold_region(start_line: usize, end_line: usize) -> crate::foldregions::FoldRegion {
        crate::foldregions::FoldRegion {
            start_line,
            end_line,
        }
    }

    #[test]
    fn normalising_folds_keeps_the_outermost_range() {
        // Nested: the outer range survives, the inner one is dropped.
        let mut folds = vec![(2, 5), (1, 6)];
        normalise_folds(&mut folds);
        assert_eq!(folds, vec![(1, 6)]);

        // Partial overlap: the first range wins, the overlapping one is out.
        let mut folds = vec![(3, 6), (1, 4)];
        normalise_folds(&mut folds);
        assert_eq!(folds, vec![(1, 4)]);

        // Adjacent ranges do not overlap and both survive.
        let mut folds = vec![(4, 6), (1, 3)];
        normalise_folds(&mut folds);
        assert_eq!(folds, vec![(1, 3), (4, 6)]);

        // Degenerate and duplicate ranges are removed.
        let mut folds = vec![(2, 2), (1, 3), (1, 3)];
        normalise_folds(&mut folds);
        assert_eq!(folds, vec![(1, 3)]);
    }

    #[test]
    fn toggling_a_fold_adds_and_removes_it() {
        let root = scratch("fold-toggle");
        let file = root.join("A.java");
        fs::write(&file, "class A {\n    void f() {\n    }\n}\n").unwrap();
        let mut studio = studio_for(&root);
        studio.open_tab(&file);

        studio.toggle_fold(1, 4);
        assert_eq!(studio.doc().unwrap().folded, vec![(1, 4)]);

        // A nested fold must not overlap the outer one.
        studio.toggle_fold(2, 3);
        assert_eq!(studio.doc().unwrap().folded, vec![(1, 4)]);

        // Toggling the same range again expands it.
        studio.toggle_fold(1, 4);
        assert!(studio.doc().unwrap().folded.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn folded_display_hides_lines_and_maps_display_to_original() {
        let text = "one\ntwo\nthree\nfour\nfive";
        let regions = vec![fold_region(2, 4)];
        let view = folded_display(text, &[(2, 4)], &regions);
        assert!(view.is_folded());
        assert_eq!(view.text, "one\ntwo\n… 2 lines folded …\nfive");
        assert_eq!(view.line_map, vec![1, 2, 2, 5]);
        assert_eq!(view.original_line(3), Some(5));
        assert_eq!(view.placeholder_at(2), Some((2, 4)));

        // A fold with no matching region is stale: nothing is hidden.
        let stale = folded_display(text, &[(2, 4)], &[]);
        assert!(!stale.is_folded());
        assert_eq!(stale.text, text);
        assert_eq!(stale.line_map, vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn folded_display_keeps_crlf_and_normalises_overlaps() {
        let text = "a\r\nb\r\nc\r\nd";
        let regions = vec![fold_region(2, 3), fold_region(1, 4)];
        // Two overlapping folds normalise to the outer one.
        let view = folded_display(text, &[(2, 3), (1, 4)], &regions);
        assert_eq!(view.text, "a\r\n… 3 lines folded …");
        assert_eq!(view.line_map, vec![1, 1]);

        // Nothing folded: the text round-trips exactly, CRLF included.
        let plain = folded_display(text, &[], &regions);
        assert_eq!(plain.text, text);
        assert_eq!(plain.line_map, vec![1, 2, 3, 4]);
    }

    #[test]
    fn expand_all_folds_clears_every_fold() {
        let root = scratch("fold-expand");
        let file = root.join("A.java");
        fs::write(&file, "class A {\n}\n\nclass B {\n}\n").unwrap();
        let mut studio = studio_for(&root);
        studio.open_tab(&file);
        studio.toggle_fold(1, 2);
        studio.toggle_fold(4, 5);
        assert_eq!(studio.doc().unwrap().folded.len(), 2);

        studio.expand_all_folds();
        assert!(studio.doc().unwrap().folded.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn saving_expands_folds_before_writing() {
        let root = scratch("fold-save");
        let file = root.join("A.java");
        fs::write(&file, "class A {\n    int x;\n}\n").unwrap();
        let mut studio = studio_for(&root);
        studio.open_tab(&file);
        studio.toggle_fold(1, 3);
        assert_eq!(studio.doc().unwrap().folded, vec![(1, 3)]);

        studio.doc_mut().unwrap().text = "class A {\n    int y;\n}\n".into();
        studio.save_active().unwrap();

        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "class A {\n    int y;\n}\n"
        );
        assert!(studio.doc().unwrap().folded.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    // ------------------------------------------------------------ debugger UI

    /// A `ThreadReference.Frames` reply for `(frame id, class id, method id)`.
    fn frames_reply(frames: &[(u32, u32, u32)]) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&(frames.len() as u32).to_be_bytes());
        for &(frame_id, class_id, method_id) in frames {
            payload.extend_from_slice(&frame_id.to_be_bytes());
            payload.push(1); // class type tag
            payload.extend_from_slice(&class_id.to_be_bytes());
            payload.extend_from_slice(&method_id.to_be_bytes());
            payload.extend_from_slice(&0u64.to_be_bytes()); // bytecode index
        }
        payload
    }

    /// Drive the session into a paused state with two frames, headless.
    fn studio_paused_on_breakpoint(name: &str) -> (Studio, PathBuf) {
        let root = scratch(name);
        let mut studio = studio_for(&root);
        studio
            .debug
            .set_state(crate::debugger::SessionState::Running);
        let commands = studio.debug.on_event(
            &crate::debugger_client::DebugEvent::BreakpointHit {
                thread: 0x1122_3344,
                location: crate::debugger_client::Location {
                    type_tag: 1,
                    class_id: 10,
                    method_id: 20,
                    index: 30,
                },
            },
            4,
        );
        assert!(!commands.is_empty(), "a breakpoint hit requests frames");
        assert_eq!(
            studio
                .debug
                .load_frames(&frames_reply(&[(7, 10, 20), (8, 11, 21)]), 4),
            2
        );
        (studio, root)
    }

    #[test]
    fn debug_actions_without_a_connection_report_an_error_instead_of_panicking() {
        let root = scratch("debug-no-connection");
        let mut studio = studio_for(&root);

        studio.debug_step_over();
        assert!(studio.debug_error.is_some());
        studio.debug_step_into();
        assert!(studio.debug_error.is_some());
        studio.debug_step_out();
        assert!(studio.debug_error.is_some());
        studio.debug_resume();
        assert!(studio.debug_error.is_some());
        studio.debug_refresh_locals();
        assert!(studio.debug_error.is_some());
        studio.debug_stop();
        assert!(studio.debug_error.is_some());
        // Without a connection the stop button must not fake a stopped session.
        assert_eq!(
            studio.debug.state,
            crate::debugger::SessionState::Disconnected
        );
        assert!(!studio.select_debug_frame(0));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn debug_frame_selection_clamps_to_the_stack() {
        let (mut studio, root) = studio_paused_on_breakpoint("debug-clamp");

        assert!(studio.select_debug_frame(1));
        assert_eq!(studio.debug.selected_frame, 1);
        assert_eq!(studio.debug.frames[1].id, 8);

        // Out of range lands on the last frame instead of panicking.
        assert!(studio.select_debug_frame(99));
        assert_eq!(studio.debug.selected_frame, 1);
        assert!(studio.debug_error.is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn debug_step_and_resume_work_on_a_paused_session() {
        let (mut studio, root) = studio_paused_on_breakpoint("debug-step");

        studio.debug_step_over();
        assert!(studio.debug_error.is_none());
        studio.debug_step_into();
        assert!(studio.debug_error.is_none());
        studio.debug_step_out();
        assert!(studio.debug_error.is_none());
        studio.debug_refresh_locals();
        assert!(studio.debug_error.is_none());

        studio.debug_resume();
        assert!(studio.debug_error.is_none());
        assert_eq!(studio.debug.state, crate::debugger::SessionState::Running);
        assert_eq!(studio.debug.paused_thread, None);

        // Stepping again has no paused thread to target.
        studio.debug_step_over();
        assert!(studio.debug_error.is_some());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn debug_stop_ends_a_paused_session() {
        let (mut studio, root) = studio_paused_on_breakpoint("debug-stop");

        studio.debug_stop();

        assert!(studio.debug_error.is_none());
        assert_eq!(studio.debug.state, crate::debugger::SessionState::Stopped);
        assert!(studio.debug.frames.is_empty());
        assert_eq!(studio.debug.paused_thread, None);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn debug_watches_add_and_remove() {
        let root = scratch("debug-watches");
        let mut studio = studio_for(&root);

        studio.debug_expression = "  count + 1  ".to_string();
        assert!(studio.debug_add_watch());
        assert_eq!(studio.watches, vec!["count + 1"]);
        assert_eq!(studio.watch_results, vec![None]);

        // The same expression is not added twice.
        assert!(!studio.debug_add_watch());
        assert_eq!(studio.watches.len(), 1);
        assert!(studio.debug_error.is_some());

        studio.debug_expression = "name".to_string();
        assert!(studio.debug_add_watch());
        assert_eq!(studio.watches, vec!["count + 1", "name"]);

        assert!(studio.debug_remove_watch(0));
        assert_eq!(studio.watches, vec!["name"]);
        assert_eq!(studio.watch_results.len(), 1);
        assert!(!studio.debug_remove_watch(9));

        studio.debug_expression.clear();
        assert!(!studio.debug_add_watch());
        assert!(studio.debug_error.is_some());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn debug_evaluate_without_a_paused_session_reports_a_friendly_error() {
        let root = scratch("debug-eval-no-session");
        let mut studio = studio_for(&root);

        studio.debug_expression = "1 + 1".to_string();
        studio.debug_evaluate();
        assert!(studio.debug_error.as_deref().unwrap_or("").contains("debugger"));
        assert!(studio.debug.evaluation.is_none());

        // A running session is connected but still has no paused thread.
        studio
            .debug
            .set_state(crate::debugger::SessionState::Running);
        studio.debug_evaluate();
        assert!(studio
            .debug_error
            .as_deref()
            .unwrap_or("")
            .contains("paused thread"));

        studio.debug_expression = "x".to_string();
        assert!(studio.debug_add_watch());
        assert!(studio.debug_evaluate_watches().is_empty());
        assert!(studio.debug_error.is_some());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn debug_watches_evaluate_on_a_paused_frame() {
        let (mut studio, root) = studio_paused_on_breakpoint("debug-watches-eval");
        studio.debug_expression = "count".to_string();
        assert!(studio.debug_add_watch());
        studio.debug_expression = "name".to_string();
        assert!(studio.debug_add_watch());

        let commands = studio.debug_evaluate_watches();
        assert_eq!(commands.len(), 2);
        assert!(commands
            .iter()
            .all(|command| (command.command_set, command.command) == (16, 1)));
        assert!(studio.debug_error.is_none());

        assert!(studio
            .store_watch_result(0, &[b'I', 0, 0, 0, 7], 4)
            .is_ok());
        assert_eq!(studio.watch_results[0].as_deref(), Some("7"));
        assert!(!studio.store_watch_error(9, "JDWP error code 21".to_string()));
        assert!(studio.store_watch_error(1, "JDWP error code 21".to_string()));
        assert_eq!(studio.watch_results[1].as_deref(), Some("JDWP error code 21"));

        // Selecting another frame re-targets the next evaluation.
        assert!(studio.select_debug_frame(1));
        let commands = studio.debug_evaluate_watches();
        assert_eq!(commands.len(), 2);
        // Old results are cleared until the new replies arrive.
        assert_eq!(studio.watch_results, vec![None, None]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn debug_memory_info_reports_real_session_counts() {
        let (mut studio, root) = studio_paused_on_breakpoint("debug-memory-info");

        let info = studio.debug_memory_info();
        assert_eq!(info.process_id, None);
        assert_eq!(info.thread_id, Some(0x1122_3344));
        assert_eq!(info.frame_count, 2);
        assert_eq!(info.variable_count, 0);
        assert_eq!(info.selected_frame, 0);

        studio.debug_pid = Some(4242);
        studio.debug.variables.push(crate::debugger::LocalVariable {
            name: "x".to_string(),
            value: "1".to_string(),
        });
        let info = studio.debug_memory_info();
        assert_eq!(info.process_id, Some(4242));
        assert_eq!(info.variable_count, 1);

        let _ = fs::remove_dir_all(&root);
    }

    // ------------------------------------------------------------ find action

    #[test]
    fn find_action_lists_every_wired_action() {
        let root = scratch("find-action-list");
        let studio = studio_for(&root);
        let ids: Vec<String> = studio
            .find_action_commands()
            .into_iter()
            .map(|command| command.id)
            .collect();
        for expected in [
            "open-project",
            "new-file",
            "rename-file",
            "settings",
            "keymap",
            "database-inspector",
            "profiler",
            "resource-manager",
            "git-log",
            "find-in-files",
            "optimize-imports",
            "toggle-comment",
            "format",
            "expand-all-folds",
        ] {
            assert!(
                ids.iter().any(|id| id == expected),
                "missing {expected}: {ids:?}"
            );
        }
        assert!(
            !ids.iter().any(|id| id == "recovery"),
            "no pending buffers, no recovery entry: {ids:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn find_action_runs_the_real_studio_methods() {
        let root = scratch("find-action-run");
        let file = root.join("Main.kt");
        fs::write(&file, "fun main() {}\n").unwrap();
        let mut studio = studio_for(&root);
        studio.open_tab(&file);

        assert_eq!(studio.run_find_action("settings"), FindActionOutcome::Done);
        assert!(studio.settings_open);
        assert_eq!(studio.run_find_action("keymap"), FindActionOutcome::Done);
        assert!(studio.keymap_open);
        assert_eq!(
            studio.run_find_action("database-inspector"),
            FindActionOutcome::Done
        );
        assert!(studio.database_open);
        assert_eq!(studio.run_find_action("profiler"), FindActionOutcome::Done);
        assert!(studio.profiler_open);
        assert_eq!(
            studio.run_find_action("resource-manager"),
            FindActionOutcome::Done
        );
        assert!(studio.resource_manager_open);
        assert_eq!(studio.run_find_action("git-log"), FindActionOutcome::Done);
        assert_eq!(studio.build_tab, BuildTab::GitLog);
        assert!(studio.show_build);
        assert_eq!(studio.run_find_action("new-file"), FindActionOutcome::Done);
        assert!(studio.new_file_open);
        assert_eq!(studio.run_find_action("rename-file"), FindActionOutcome::Done);
        assert!(studio.rename_file_open);
        assert_eq!(
            studio.run_find_action("find-in-files"),
            FindActionOutcome::Done
        );
        assert!(studio.find_in_files.open);
        assert_eq!(
            studio.run_find_action("toggle-comment"),
            FindActionOutcome::Done
        );
        assert!(
            studio.doc().unwrap().text.contains("//"),
            "toggle-comment did not touch the open buffer"
        );
        // The one entry that needs the window: it asks for a folder first.
        assert_eq!(
            studio.run_find_action("open-project"),
            FindActionOutcome::PickProject
        );
        assert_eq!(
            studio.run_find_action("no-such-action"),
            FindActionOutcome::Unknown
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn find_action_offers_recovery_only_while_buffers_are_pending() {
        let root = scratch("find-action-recovery");
        let file = root.join("a.txt");
        fs::write(&file, "alpha").unwrap();
        let mut studio = studio_for(&root);
        studio
            .recovery_pending
            .push(crate::recovery::RecoveredBuffer {
                path: file,
                text: "unsaved".to_string(),
            });
        let ids: Vec<String> = studio
            .find_action_commands()
            .into_iter()
            .map(|command| command.id)
            .collect();
        assert!(ids.iter().any(|id| id == "recovery"), "{ids:?}");

        studio.recovery_open = false;
        assert_eq!(studio.run_find_action("recovery"), FindActionOutcome::Done);
        assert!(studio.recovery_open);

        studio.discard_recovered();
        assert!(studio.recovery_pending.is_empty());
        assert!(!studio.recovery_open);

        let _ = fs::remove_dir_all(&root);
    }

    // ---------------------------------------------------------------- logcat

    #[test]
    fn logcat_search_understands_key_value_tokens() {
        let line = "12-11 14:23:45.678  1234  5678 I TrafficStats: uid=1073 rxBytes=18342";
        let message = "uid=1073 rxBytes=18342";
        // key:value finds key=value and key: value, case-insensitively.
        assert!(logcat_text_matches("uid:1073", line, message));
        assert!(logcat_text_matches("UID:1073", line, message));
        assert!(logcat_text_matches(
            "note: hello",
            "I Tag: note: hello",
            "note: hello"
        ));
        // Plain text stays a case-insensitive substring of the whole line.
        assert!(logcat_text_matches("trafficstats", line, message));
        assert!(logcat_text_matches("18342", line, message));
        // Every token must match.
        assert!(!logcat_text_matches("uid:1073 missing", line, message));
        // A URL stays plain text instead of becoming key:value.
        assert!(logcat_text_matches(
            "http://example",
            "GET http://example 200",
            "GET http://example 200"
        ));
    }

    #[test]
    fn logcat_search_filters_through_studio_state() {
        let root = scratch("logcat-search");
        let mut studio = studio_for(&root);
        studio.logcat_filter = "uid:1073".to_string();
        assert!(studio
            .logcat_visible("12-11 14:23:45.678  1234  5678 I TrafficStats: uid=1073 rxBytes=1"));
        assert!(!studio
            .logcat_visible("12-11 14:23:45.678  1234  5678 I TrafficStats: uid=1000 rxBytes=1"));
        // Continuation lines have no message, so the raw line is searched.
        assert!(studio.logcat_visible("\tat uid=1073 (Foo.java:1)"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn logcat_pid_changes_insert_a_restart_separator_per_tag() {
        let root = scratch("logcat-restart");
        let mut studio = studio_for(&root);
        let line = |pid: u32, tag: &str, message: &str| {
            format!("12-11 14:23:45.678  {pid}  99 I {tag}: {message}")
        };

        studio.push_logcat_line(line(100, "App", "start"));
        studio.push_logcat_line(line(100, "App", "still"));
        studio.push_logcat_line(line(200, "Other", "unrelated"));
        // Same tag, new pid: one separator before the new line.
        studio.push_logcat_line(line(300, "App", "restarted"));
        let lines: Vec<String> = studio.logcat_log.iter().cloned().collect();
        assert_eq!(
            lines,
            vec![
                line(100, "App", "start"),
                line(100, "App", "still"),
                line(200, "Other", "unrelated"),
                "--- process restarted (pid 300) ---".to_string(),
                line(300, "App", "restarted"),
            ]
        );
        // A continuation line never changes the pid map.
        studio.push_logcat_line("\tat Foo.bar(Foo.java:1)".to_string());
        assert_eq!(studio.logcat_pids.get("App"), Some(&300));

        studio.clear_logcat();
        assert!(studio.logcat_log.is_empty());
        assert!(studio.logcat_pids.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    // -------------------------------------------------------------- profiler

    #[test]
    fn top_uid_traffic_orders_by_total_and_caps() {
        let traffic = vec![
            crate::netstats::UidTraffic {
                uid: 1,
                rx_bytes: 10,
                tx_bytes: 10,
            },
            crate::netstats::UidTraffic {
                uid: 2,
                rx_bytes: 1000,
                tx_bytes: 0,
            },
            crate::netstats::UidTraffic {
                uid: 3,
                rx_bytes: 0,
                tx_bytes: 500,
            },
            crate::netstats::UidTraffic {
                uid: 4,
                rx_bytes: 5,
                tx_bytes: 5,
            },
        ];
        let top = top_uid_traffic(&traffic, 2);
        assert_eq!(
            top.iter().map(|entry| entry.uid).collect::<Vec<_>>(),
            vec![2, 3]
        );
        assert_eq!(top_uid_traffic(&traffic, 10).len(), 4);
        // Equal totals keep uid order.
        let tied = vec![
            crate::netstats::UidTraffic {
                uid: 9,
                rx_bytes: 1,
                tx_bytes: 1,
            },
            crate::netstats::UidTraffic {
                uid: 7,
                rx_bytes: 2,
                tx_bytes: 0,
            },
        ];
        assert_eq!(
            top_uid_traffic(&tied, 2)
                .iter()
                .map(|entry| entry.uid)
                .collect::<Vec<_>>(),
            vec![7, 9]
        );
    }

    #[test]
    fn profiler_sample_carries_network_data_and_a_network_tab() {
        let sample = ProfilerSample::default();
        assert!(sample.interfaces.is_empty());
        assert!(sample.network.is_empty());
        assert_ne!(ProfilerTab::Network, ProfilerTab::Cpu);
    }

    // -------------------------------------------------- refactors / generate

    fn studio_with_file(root: &Path, name: &str, text: &str) -> Studio {
        let file = root.join(name);
        fs::write(&file, text).unwrap();
        let mut studio = studio_for(root);
        studio.request_file(&file);
        studio
    }

    /// Select the first occurrence of `needle` in the active buffer.
    fn select(studio: &mut Studio, needle: &str) -> (usize, usize) {
        let text = studio.doc().unwrap().text.clone();
        let byte = text.find(needle).expect("needle in buffer");
        let start = text[..byte].chars().count();
        let end = start + needle.chars().count();
        studio.doc_mut().unwrap().set_caret(end, start);
        (start, end)
    }

    #[test]
    fn extract_variable_replaces_the_selection_and_declares_above_the_line() {
        let root = scratch("extract-variable");
        let original = "fun f() {\n    val total = 1 + 2\n}\n";
        let mut studio = studio_with_file(&root, "a.kt", original);
        select(&mut studio, "1 + 2");

        studio.extract_variable("sum").unwrap();
        let doc = studio.doc().unwrap();
        assert_eq!(
            doc.text,
            "fun f() {\n    val sum = 1 + 2\n    val total = sum\n}\n"
        );
        assert_eq!(selected_text(doc), "sum", "the new name is selected");
        assert_eq!(doc.history.depth(), 1, "one undo step");

        assert!(studio.undo());
        assert_eq!(studio.doc().unwrap().text, original);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn extract_variable_rejects_an_invalid_name_and_a_missing_selection() {
        let root = scratch("extract-variable-bad");
        let mut studio = studio_with_file(&root, "a.kt", "val x = 1 + 2\n");
        select(&mut studio, "1 + 2");
        assert!(studio.extract_variable("not a name").is_err());
        assert_eq!(studio.doc().unwrap().text, "val x = 1 + 2\n");

        studio.doc_mut().unwrap().set_caret(0, 0);
        assert!(studio.extract_variable("sum").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn extract_method_moves_the_selection_into_a_parameterised_method() {
        let root = scratch("extract-method");
        let original =
            "fun compute(a: Int, b: Int) {\n    val sum: Int = a + b\n    println(sum)\n}\n";
        let mut studio = studio_with_file(&root, "a.kt", original);
        select(&mut studio, "println(sum)");

        studio.extract_method("printSum").unwrap();
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains("printSum(sum)"), "{text}");
        assert!(
            text.contains("private fun printSum(sum: Int): Unit {"),
            "{text}"
        );
        assert_eq!(text.matches("println(sum)").count(), 1, "{text}");
        let call = text.find("printSum(sum)").unwrap();
        let body = text.find("println(sum)").unwrap();
        assert!(call < body, "the call replaces the moved code: {text}");

        assert!(studio.undo());
        assert_eq!(studio.doc().unwrap().text, original);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn inline_replaces_uses_and_removes_the_declaration() {
        let root = scratch("inline");
        let original = "val x = 1 + 2\nprintln(x * 3)\n";
        let mut studio = studio_with_file(&root, "a.kt", original);
        studio.doc_mut().unwrap().set_caret(0, 0);

        studio.inline_at_caret().unwrap();
        assert_eq!(studio.doc().unwrap().text, "println((1 + 2) * 3)\n");
        assert!(studio.undo());
        assert_eq!(studio.doc().unwrap().text, original);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn inline_skips_occurrences_inside_string_literals() {
        let root = scratch("inline-strings");
        let original = "val greeting = \"hi\"\nprintln(\"greeting\")\nprintln(greeting)\n";
        let mut studio = studio_with_file(&root, "a.kt", original);
        studio.doc_mut().unwrap().set_caret(0, 0);

        studio.inline_at_caret().unwrap();
        assert_eq!(
            studio.doc().unwrap().text,
            "println(\"greeting\")\nprintln(\"hi\")\n"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn inline_refuses_a_line_that_is_not_a_declaration() {
        let root = scratch("inline-refuse");
        let mut studio = studio_with_file(&root, "a.kt", "println(1)\n");
        studio.doc_mut().unwrap().set_caret(0, 0);
        assert!(studio.inline_at_caret().is_err());
        assert_eq!(studio.doc().unwrap().text, "println(1)\n");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn change_signature_reorders_parameters_and_updates_calls() {
        let root = scratch("change-signature");
        let mut studio = studio_with_file(
            &root,
            "a.kt",
            "fun add(a: Int, b: Int): Int {\n    return a + b\n}\nval total = add(1, 2)\n",
        );
        studio.doc_mut().unwrap().set_caret(4, 4);

        studio.open_change_signature().unwrap();
        assert_eq!(studio.refactor_query, "a: Int, b: Int");
        studio.apply_change_signature("b: Int, a: Int").unwrap();
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains("fun add(b: Int, a: Int): Int {"), "{text}");
        assert!(text.contains("val total = add(2, 1)"), "{text}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn change_signature_renames_in_place_and_adds_a_defaulted_parameter() {
        let root = scratch("change-signature-rename");
        let mut studio = studio_with_file(
            &root,
            "a.kt",
            "fun add(a: Int, b: Int): Int {\n    return a + b\n}\nval total = add(1, 2)\n",
        );
        studio.doc_mut().unwrap().set_caret(4, 4);

        studio.apply_change_signature("x: Int, b: Int").unwrap();
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains("fun add(x: Int, b: Int): Int {"), "{text}");
        assert!(
            text.contains("val total = add(1, 2)"),
            "a positional call stays valid after a rename: {text}"
        );

        studio.apply_change_signature("x: Int, b: Int, c: Int = 0").unwrap();
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains("c: Int = 0"), "{text}");
        assert!(
            text.contains("val total = add(1, 2)"),
            "a defaulted parameter needs no call-site change: {text}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn generate_constructor_moves_typed_kotlin_fields_into_the_header() {
        let root = scratch("generate-constructor-kt");
        let mut studio = studio_with_file(
            &root,
            "Person.kt",
            "class Person {\n    val name: String = \"\"\n    var age: Int = 0\n    fun greet() {}\n}\n",
        );

        studio.generate_constructor().unwrap();
        let text = studio.doc().unwrap().text.clone();
        assert!(
            text.starts_with("class Person(val name: String = \"\", var age: Int = 0) {"),
            "{text}"
        );
        assert!(
            !text.contains("    val name: String"),
            "the field line must move into the header: {text}"
        );
        assert!(text.contains("fun greet() {}"), "{text}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn generate_constructor_assigns_java_fields() {
        let root = scratch("generate-constructor-java");
        let mut studio = studio_with_file(
            &root,
            "Person.java",
            "public class Person {\n    private String name;\n    private int age = 0;\n}\n",
        );

        studio.generate_constructor().unwrap();
        let text = studio.doc().unwrap().text.clone();
        assert!(
            text.contains("public Person(String name, int age) {"),
            "{text}"
        );
        assert!(text.contains("this.name = name;"), "{text}");
        assert!(text.contains("this.age = age;"), "{text}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn generate_accessors_emits_getters_and_setters() {
        let root = scratch("generate-accessors");
        let mut studio = studio_with_file(&root, "Counter.kt", "class Counter {\n    var count: Int = 0\n}\n");

        studio.generate_accessors(true, true).unwrap();
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains("fun getCount(): Int = count"), "{text}");
        assert!(text.contains("fun setCount(value: Int) {"), "{text}");
        assert!(text.contains("count = value"), "{text}");

        studio.generate_accessors(true, false).unwrap();
        let text = studio.doc().unwrap().text.clone();
        assert_eq!(
            text.matches("fun getCount(): Int = count").count(),
            2,
            "a second getter is appended: {text}"
        );
        assert_eq!(
            text.matches("fun setCount(value: Int)").count(),
            1,
            "a getters-only run must not add another setter: {text}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn generate_override_lists_open_methods_from_the_same_file() {
        let root = scratch("generate-override");
        let source = "open class Base {\n    open fun ping(): String {\n        return \"pong\"\n    }\n}\n\nclass Child : Base() {\n}\n";
        let mut studio = studio_with_file(&root, "Child.kt", source);
        let offset = offset_of(source, 8, 1);
        studio.doc_mut().unwrap().set_caret(offset, offset);

        let candidates = studio.generate_candidates(false);
        assert!(
            candidates.iter().any(|c| c.name == "ping"),
            "{candidates:?}"
        );
        studio.generate_methods = candidates;
        let index = studio
            .generate_methods
            .iter()
            .position(|c| c.name == "ping")
            .unwrap();
        studio.generate_method(index).unwrap();
        let text = studio.doc().unwrap().text.clone();
        assert!(text.contains("override fun ping(): String {"), "{text}");
        assert!(text.contains("TODO()"), "{text}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn generate_implement_lists_interface_methods() {
        let root = scratch("generate-implement");
        let source = "interface Greeter {\n    fun greet(name: String): String\n}\n\nclass English : Greeter {\n}\n";
        let mut studio = studio_with_file(&root, "English.kt", source);
        let offset = offset_of(source, 6, 1);
        studio.doc_mut().unwrap().set_caret(offset, offset);

        let candidates = studio.generate_candidates(true);
        assert!(
            candidates
                .iter()
                .any(|c| c.name == "greet" && c.return_type.as_deref() == Some("String")),
            "{candidates:?}"
        );
        assert!(
            !candidates.iter().any(|c| c.name == "toString"),
            "implement must not offer Object overrides: {candidates:?}"
        );
        studio.generate_methods = candidates;
        let index = studio
            .generate_methods
            .iter()
            .position(|c| c.name == "greet")
            .unwrap();
        studio.generate_method(index).unwrap();
        let text = studio.doc().unwrap().text.clone();
        assert!(
            text.contains("override fun greet(name: String): String {"),
            "{text}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn intention_menu_offers_the_actions_valid_at_the_caret() {
        let root = scratch("intentions");
        let mut studio = studio_with_file(
            &root,
            "a.kt",
            "fun f() {\n    val x = 1 + 2\n    println(x)\n}\n",
        );
        studio.doc_mut().unwrap().set_caret(0, 0);
        let plain = studio.local_intentions();
        assert!(plain.contains(&Intention::Generate), "{plain:?}");
        assert!(!plain.contains(&Intention::ExtractVariable), "{plain:?}");

        select(&mut studio, "1 + 2");
        let selected = studio.local_intentions();
        assert!(selected.contains(&Intention::ExtractVariable), "{selected:?}");
        assert!(selected.contains(&Intention::ExtractMethod), "{selected:?}");

        // Inline appears on the variable declaration line.
        let text = studio.doc().unwrap().text.clone();
        let offset = offset_of(&text, 2, 5);
        studio.doc_mut().unwrap().set_caret(offset, offset);
        assert!(studio.local_intentions().contains(&Intention::Inline));

        // Change Signature appears inside a method.
        studio.doc_mut().unwrap().set_caret(0, 0);
        assert!(studio
            .local_intentions()
            .contains(&Intention::ChangeSignature));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn line_char_range_counts_characters_not_bytes() {
        let text = "ab\ncdé\n";
        assert_eq!(line_char_range(text, 1), Some((0, 2)));
        assert_eq!(line_char_range(text, 2), Some((3, 6)));
        // The text ends with a newline, so the last line is empty.
        assert_eq!(line_char_range(text, 3), Some((7, 7)));
        assert_eq!(line_char_range(text, 4), None);
        assert_eq!(line_char_range("", 1), Some((0, 0)));
        assert_eq!(line_char_range("x", 0), None);
    }

    #[test]
    fn refresh_inspections_follows_the_active_document() {
        let root = scratch("inspections");
        let path = root.join("Main.kt");
        fs::write(&path, "val a = 1  \n").unwrap();
        let mut studio = studio_for(&root);
        studio.request_file(&path);

        studio.refresh_inspections();
        assert!(
            studio
                .inspection_findings
                .iter()
                .any(|finding| finding.rule == "trailing-whitespace"),
            "{:?}",
            studio.inspection_findings
        );

        // Editing the buffer and refreshing re-runs on the new text.
        studio.doc_mut().unwrap().text = "val a = 1\n".to_string();
        studio.refresh_inspections();
        assert!(!studio
            .inspection_findings
            .iter()
            .any(|finding| finding.rule == "trailing-whitespace"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn structural_search_lists_matches_with_lines() {
        let root = scratch("structsearch");
        fs::write(root.join("A.kt"), "fun one() {}\nfun two() {}\n").unwrap();
        let mut studio = studio_for(&root);
        // The regex keeps $name$ on one line: placeholders are greedy and may
        // otherwise span the newline between two functions.
        studio.struct_search_template = "fun $name:regex=\\w+$() {}".to_string();

        studio.run_struct_search();

        assert_eq!(studio.struct_search_error, None);
        let lines: Vec<usize> = studio
            .struct_search_results
            .iter()
            .map(|hit| hit.line)
            .collect();
        assert_eq!(lines, vec![1, 2]);
        assert!(studio.struct_search_results[0].path.ends_with("A.kt"));
        assert!(studio.struct_search_results[0]
            .preview
            .contains("fun one()"));

        // A malformed template reports the compile error and clears results.
        studio.struct_search_template = "$unclosed".to_string();
        studio.run_struct_search();
        assert!(studio.struct_search_error.is_some());
        assert!(studio.struct_search_results.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_results_parse_and_order_failed_first() {
        let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
        studio.restore_session = false;
        studio.test_failed_first = false;
        studio.test_gradle_input = "pkg.FooTest > testA PASSED\n\
             pkg.FooTest > testB FAILED\n\
             pkg.FooTest > testC PASSED\n"
            .to_string();

        studio.parse_gradle_tests();

        assert_eq!(studio.test_cases.len(), 3);
        assert_eq!(studio.visible_test_cases(), vec![0, 1, 2]);
        studio.test_failed_first = true;
        assert_eq!(studio.visible_test_cases(), vec![1, 0, 2]);
        studio.test_filter = "testC".to_string();
        assert_eq!(studio.visible_test_cases(), vec![2]);

        // Empty output is an error, not a silent empty list.
        studio.test_gradle_input = "BUILD SUCCESSFUL".to_string();
        studio.parse_gradle_tests();
        assert!(studio.test_cases.is_empty());
        assert!(studio.test_error.is_some());
    }

    #[test]
    fn junit_report_loads_into_the_tests_tab() {
        let root = scratch("junit");
        let path = root.join("report.xml");
        fs::write(
            &path,
            "<testsuite name='S'>\
             <testcase name='a'/>\
             <testcase name='b'><failure message='boom'>at B.kt:3</failure></testcase>\
             </testsuite>",
        )
        .unwrap();
        let mut studio = studio_for(&root);

        studio.load_junit_report(&path).unwrap();

        assert_eq!(studio.test_cases.len(), 2);
        assert_eq!(studio.test_cases[1].message.as_deref(), Some("boom"));
        assert!(studio.test_source.contains("report.xml"));

        let _ = fs::remove_dir_all(&root);
    }

    // -------------------------------------------------- resource manager / git

    #[test]
    fn resource_manager_scan_installs_the_index_and_analyses() {
        let root = scratch("resource-manager");
        let layout = root.join("app/src/main/res/layout/activity_main.xml");
        fs::create_dir_all(layout.parent().unwrap()).unwrap();
        fs::write(&layout, "<TextView android:text=\"@string/app_name\"/>").unwrap();
        fs::create_dir_all(root.join("app/src/main/res/values")).unwrap();
        fs::write(
            root.join("app/src/main/res/values/strings.xml"),
            "<resources>\
             <string name=\"app_name\">Demo</string>\
             <string name=\"unused_label\">Unused</string>\
             <string name=\"dup\">A</string>\
             </resources>",
        )
        .unwrap();
        fs::write(
            root.join("app/src/main/res/values/extra.xml"),
            "<resources><string name=\"dup\">B</string></resources>",
        )
        .unwrap();
        fs::create_dir_all(root.join("app/src/main/res/values-fr")).unwrap();
        fs::write(
            root.join("app/src/main/res/values-fr/strings.xml"),
            "<resources><string name=\"app_name\">Demo FR</string></resources>",
        )
        .unwrap();

        let mut studio = studio_for(&root);
        studio.open_resource_manager();
        assert!(studio.resource_manager_open);
        assert!(!studio.resources.is_empty());

        // The layout is referenced from nowhere; app_name is used by it.
        assert!(studio.resource_unused.iter().any(|r| r.name == "activity_main"));
        assert!(studio.resource_unused.iter().any(|r| r.name == "unused_label"));
        assert!(!studio.resource_unused.iter().any(|r| r.name == "app_name"));
        assert_eq!(
            studio.resource_missing_translations,
            vec!["dup".to_string(), "unused_label".to_string()]
        );
        assert_eq!(studio.resource_duplicates, vec!["string/dup".to_string()]);

        // The filter narrows by name, qualifiers or path.
        studio.resource_filter = "unused_label".to_string();
        assert_eq!(studio.filtered_resources().len(), 1);
        studio.resource_filter.clear();
        let groups = studio.resource_groups();
        assert!(groups.iter().any(|(kind, _)| *kind == "layout"), "{groups:?}");
        assert!(groups.iter().any(|(kind, _)| *kind == "string"), "{groups:?}");

        // An unsaved buffer reference counts on the next rescan.
        studio.request_file(&layout);
        studio.doc_mut().unwrap().text =
            "<TextView android:text=\"@string/unused_label\"/>".to_string();
        studio.rescan_resources();
        assert!(!studio.resource_unused.iter().any(|r| r.name == "unused_label"));

        // Paths are shown relative to the project.
        let shown = studio.relative_display(&root.join("app/src/main/res/values/strings.xml"));
        assert!(!shown.contains(&root.display().to_string()), "{shown}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn git_log_install_parses_commits_and_changed_files() {
        let root = scratch("git-log-install");
        let mut studio = studio_for(&root);
        let log = "*   d1e2f3a (HEAD -> main) Merge branch 'feature'\n\
                   |\\\n\
                   | * 9a8b7c6 (feature) Feature commit\n\
                   * | 1f2e3d4 Mainline commit\n\
                   |/\n\
                   * 0a1b2c3 (tag: v0.9) Base commit\n";
        let commits = crate::gitgraph::parse_log(log);
        assert_eq!(commits.len(), 4);

        studio.git_log_selected = Some(2);
        studio.install_git_log(commits);
        assert_eq!(studio.git_log.len(), 4);
        assert_eq!(studio.git_log[0].subject, "Merge branch 'feature'");
        assert_eq!(
            crate::gitgraph::pretty_refs(&studio.git_log[0]),
            "HEAD -> main"
        );
        assert_eq!(studio.git_log_selected, None);

        let changes = crate::gitgraph::parse_name_status(
            "M\tsrc/main.rs\nA\tsrc/new.rs\nR100\tsrc/old.rs\tsrc/new_name.rs\n",
        );
        studio.install_git_commit_files(changes);
        assert_eq!(studio.git_commit_files.len(), 3);
        assert_eq!(studio.git_commit_files[2].path, "src/new_name.rs");
        assert!(studio.git_commit_error.is_none());

        // Opening a changed file resolves it against the project.
        fs::write(root.join("Main.kt"), "fun main() {}\n").unwrap();
        studio.open_git_change("Main.kt").unwrap();
        assert_eq!(
            studio.doc().map(|doc| doc.file_name()),
            Some("Main.kt".to_string())
        );
        assert!(studio.open_git_change("gone.kt").is_err());

        studio.install_git_log_error("not a git repository".to_string());
        assert!(studio.git_log.is_empty());
        assert_eq!(studio.git_log_error.as_deref(), Some("not a git repository"));
        assert!(studio.git_commit_files.is_empty());
        // No commit to select: the click is a no-op instead of a panic.
        studio.select_git_commit(0);
        assert_eq!(studio.git_log_selected, None);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn lint_report_import_merges_and_maps_severities() {
        let root = scratch("lint-import");
        let absolute = root.join("app/build.gradle.kts");
        let report = root.join("lint-results.xml");
        fs::write(
            &report,
            format!(
                r#"<issues>
                <issue id="HardcodedText" severity="Error" message="Hardcoded string" category="I18n">
                    <location file="app/src/main/res/layout/activity_main.xml" line="12" column="9"/>
                </issue>
                <issue id="GradleDependency" severity="Warning" message="Newer version available">
                    <location file="{absolute}" line="42"/>
                </issue>
                <issue id="NoPlace" severity="Information" message="no location"/>
            </issues>"#,
                absolute = absolute.display()
            ),
        )
        .unwrap();

        let mut studio = studio_for(&root);
        assert_eq!(studio.import_lint_report(&report).unwrap(), 3);
        assert_eq!(studio.lint_issues.len(), 3);
        assert_eq!(studio.build_tab, BuildTab::Problems);
        assert!(studio.show_build);

        // Re-importing the same report merges nothing.
        assert_eq!(studio.import_lint_report(&report).unwrap(), 0);
        assert_eq!(studio.lint_issues.len(), 3);

        let rows = studio.lint_problem_rows();
        assert_eq!(rows.len(), 2, "unlocated issues cannot be jumped to");
        assert_eq!(
            rows[0].0,
            root.join("app/src/main/res/layout/activity_main.xml")
        );
        assert_eq!(rows[0].1, 12);
        assert!(rows[0].2.contains("[HardcodedText]"));
        assert_eq!(rows[0].3, crate::lsp::Severity::Error);
        assert_eq!(rows[1].0, absolute);
        assert_eq!(rows[1].3, crate::lsp::Severity::Warning);

        // A bad path reports instead of panicking.
        let missing = root.join("missing.xml");
        assert!(studio.import_lint_report(&missing).is_err());

        studio.clear_lint_issues();
        assert!(studio.lint_issues.is_empty());
        assert!(studio.lint_problem_rows().is_empty());

        let _ = fs::remove_dir_all(&root);
    }
}
